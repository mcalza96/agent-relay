//! One pass over the notice outbox and the obligations (RUST-32).
//!
//! `pasar` delivers every pending `Avisar` row to its mailbox and escalates
//! every due obligation that is still current to its owner; a PM duty left
//! unanswered for a second term escalates to the technical role. Writes go through
//! `relay-notify`, whose idempotency keys turn a resend into a no-op: running
//! the pass N times still leaves exactly one message per key. Nothing here
//! writes to `eventos.db`; that base keeps its single writer (`relay-log`).

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;

use relay_core::estado::{Fase, Pedido};
use relay_notify::mailbox::{Mailbox, SendRequest};

use crate::obligaciones::{buzon_para, fmt_cuando, Obligacion};
use crate::Error;

/// What one pass did, for the sweep log.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reporte {
    /// `Avisar` rows delivered (resends excluded).
    pub entregados: usize,
    /// Due obligations escalated (resends excluded).
    pub escalados: usize,
    /// Rows skipped (unknown term or unreadable projection).
    pub omitidas: usize,
    /// Human lines, one per delivery plus a summary.
    pub lineas: Vec<String>,
    /// Mailboxes that got a new message this pass: each is woken once at
    /// the end, so a reminder reaches a PM that was busy at the original.
    pub despertar: std::collections::BTreeSet<String>,
}

/// One undelivered `outbox` row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Aviso {
    pedido: String,
    clave: String,
    destinatario: String,
    tipo: String,
    cuerpo: serde_json::Value,
}

/// The effects a mailbox cannot run: role mailboxes from the registry and the
/// GitHub commit status. The engine implements it.
pub trait Ejecutor {
    /// Mailbox that holds `rol` today, from the project registry.
    fn buzon_de_rol(&self, rol: &str) -> Option<String>;
    /// Publishes the `agent-relay/gate` status of `head` for `pedido`.
    fn publicar_estado(&self, pedido: &str, head: &str, verde: bool) -> Result<(), String>;
    /// Wakes the session of `buzon` after a new message lands there. A
    /// message written without a wake waits for the next one: a PM that was
    /// busy when the original arrived never sees its reminder.
    fn despertar(&self, buzon: &str);
    /// Free GB where `raiz` lives. Behind the trait so a test pass never
    /// reads the machine's disk (a full laptop turned unrelated tests red).
    fn libre_gb(&self, raiz: &Path) -> f64;
}

/// Mailbox of a recipient: the PM by branch, any other role by registry.
fn buzon_de(destinatario: &str, rama: &str, ejecutor: &dyn Ejecutor) -> String {
    if destinatario == "pm" {
        return buzon_para(destinatario, rama);
    }
    ejecutor
        .buzon_de_rol(destinatario)
        .unwrap_or_else(|| buzon_para(destinatario, rama))
}

/// Statuses already published, one outbox key per line (`eventos.db` keeps
/// its single writer, so the ledger lives beside it).
fn ledger(raiz: &Path) -> std::path::PathBuf {
    raiz.join(".relay").join("estados_publicados")
}

/// Publish one commit status once; a failure leaves it for the next pass.
fn publicar(raiz: &Path, aviso: &Aviso, ejecutor: &dyn Ejecutor, reporte: &mut Reporte) {
    use std::io::Write;
    let ruta = ledger(raiz);
    let hechos = std::fs::read_to_string(&ruta).unwrap_or_default();
    let head = aviso
        .cuerpo
        .get("head")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let verde = aviso
        .cuerpo
        .get("verde")
        .and_then(serde_json::Value::as_bool);
    let (Some(verde), false) = (
        verde,
        head.is_empty() || hechos.lines().any(|l| l == aviso.clave),
    ) else {
        return;
    };
    let hecho = ejecutor
        .publicar_estado(&aviso.pedido, head, verde)
        .and_then(|()| {
            let abrir = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&ruta);
            let escrito = abrir.and_then(|mut f| writeln!(f, "{}", aviso.clave));
            escrito.map_err(|e| e.to_string())
        });
    let linea = match hecho {
        Ok(()) => {
            reporte.entregados += 1;
            format!("github: {} {head}", aviso.pedido)
        }
        Err(e) => {
            reporte.omitidas += 1;
            format!("github: {} sin publicar ({e})", aviso.pedido)
        }
    };
    reporte.lineas.push(linea);
}

/// Current phase and branch of every order in the projection.
fn fases(base: &Connection) -> Result<HashMap<String, (Fase, String)>, Error> {
    let mut stmt = base.prepare("SELECT id, datos FROM pedidos")?;
    let filas = stmt.query_map([], |fila| {
        let id: String = fila.get(0)?;
        let datos: String = fila.get(1)?;
        Ok((id, datos))
    })?;
    let mut mapa = HashMap::new();
    for fila in filas {
        let (id, datos) = fila?;
        let pedido: Pedido =
            serde_json::from_str(&datos).map_err(|e| Error::Drenaje(e.to_string()))?;
        mapa.insert(id, (pedido.estado().fase(), pedido.rama().to_string()));
    }
    Ok(mapa)
}

/// Undelivered `Avisar` rows, oldest first.
fn avisos_pendientes(base: &Connection) -> Result<Vec<Aviso>, Error> {
    let mut stmt = base.prepare(
        "SELECT clave, destinatario, cuerpo FROM outbox
         WHERE entregado_ts IS NULL ORDER BY rowid",
    )?;
    let filas = stmt.query_map([], |fila| {
        let clave: String = fila.get(0)?;
        let destinatario: String = fila.get(1)?;
        let cuerpo: String = fila.get(2)?;
        Ok((clave, destinatario, cuerpo))
    })?;
    let mut avisos = Vec::new();
    for fila in filas {
        let (clave, destinatario, cuerpo) = fila?;
        let tipo: String = serde_json::from_str::<serde_json::Value>(&cuerpo)
            .ok()
            .and_then(|v| v.get("tipo")?.as_str().map(str::to_string))
            .unwrap_or_default();
        let valor = serde_json::from_str::<serde_json::Value>(&cuerpo).unwrap_or_default();
        let pedido: String = valor
            .get("pedido")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        avisos.push(Aviso {
            pedido,
            clave,
            destinatario,
            tipo,
            cuerpo: valor,
        });
    }
    Ok(avisos)
}

/// Obligations joined with the current phase and branch of their order.
fn obligaciones(base: &Connection) -> Result<Vec<(Obligacion, String, Fase)>, Error> {
    let mapa = fases(base)?;
    let mut stmt = base.prepare("SELECT pedido, dueno, nominal, abierta_ts FROM obligaciones")?;
    let filas = stmt.query_map([], |fila| {
        let pedido: String = fila.get(0)?;
        let dueno: String = fila.get(1)?;
        let nominal: String = fila.get(2)?;
        let abierta_ts: String = fila.get(3)?;
        Ok((pedido, dueno, nominal, abierta_ts))
    })?;
    let mut lista = Vec::new();
    for fila in filas {
        let (pedido, dueno, nominal, abierta_ts) = fila?;
        let Some((fase, rama)) = mapa.get(&pedido).cloned() else {
            continue;
        };
        let Some(ts) = crate::obligaciones::epoch_of(&abierta_ts) else {
            continue;
        };
        lista.push((
            Obligacion {
                pedido,
                dueno,
                nominal,
                abierta_ts: ts,
            },
            rama,
            fase,
        ));
    }
    Ok(lista)
}

/// Sender of pass messages: a system sender never escalates and gets no reply.
const REMITENTE: &str = "motor";

/// Deliver one message through the mailbox, counting only new rows.
fn enviar(
    raiz: &Path,
    buzon: &str,
    texto: &str,
    cuando: &str,
    pedido: &str,
    clave: &str,
    reporte: &mut Reporte,
) -> Result<(), Error> {
    let destino = Mailbox::new(raiz, buzon)?;
    let texto = crate::ruteo::marcado(texto);
    let resultado = destino.send(&SendRequest {
        sender: REMITENTE,
        text: &texto,
        when: cuando,
        ticket: pedido,
        event: Some(clave),
    })?;
    if resultado.duplicated {
        return Ok(());
    }
    reporte.lineas.push(format!("{buzon}: {}", resultado.id));
    reporte.despertar.insert(buzon.to_string());
    Ok(())
}

/// Drain the outbox and expire due obligations (see the module docs), with
/// the engine's [`Ejecutor`] for registry roles and GitHub statuses.
/// `terminado` tells whether a `dev-` requester is gone (nobody can answer
/// it): the caller owns that predicate (`relay-avisos` must not depend on
/// the engine that owns the launch log), so each due obligation of a
/// finished dev closes instead of reminding forever.
pub fn pasar(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    ejecutor: &dyn Ejecutor,
    terminado: &dyn Fn(&str) -> bool,
) -> Result<Reporte, Error> {
    let mut reporte = Reporte::default();
    let cuando = fmt_cuando(ahora);
    let mapa = fases(base)?;
    for aviso in avisos_pendientes(base)? {
        let Some((_, rama)) = mapa.get(&aviso.pedido).cloned() else {
            reporte.omitidas += 1;
            continue;
        };
        if aviso.destinatario == relay_core::efecto::DESTINO_GITHUB {
            publicar(raiz, &aviso, ejecutor, &mut reporte);
            continue;
        }
        let buzon = buzon_de(&aviso.destinatario, &rama, ejecutor);
        let texto = format!(
            "[aviso] pedido {}: {} para {}",
            aviso.pedido, aviso.tipo, aviso.destinatario
        );
        let antes = reporte.lineas.len();
        enviar(
            raiz,
            &buzon,
            &texto,
            &cuando,
            &aviso.pedido,
            &aviso.clave,
            &mut reporte,
        )?;
        if reporte.lineas.len() > antes {
            reporte.entregados += 1;
        }
    }
    for (obligacion, rama, fase) in obligaciones(base)? {
        if !obligacion.vencida(ahora) {
            continue;
        }
        if !crate::obligaciones::vigente(&obligacion.dueno, &obligacion.nominal, fase) {
            reporte.omitidas += 1;
            continue;
        }
        let buzon = buzon_de(&obligacion.dueno, &rama, ejecutor);
        let texto = format!(
            "[bloqueo] obligacion vencida: {} esperaba a {} ({})",
            obligacion.pedido, obligacion.dueno, obligacion.nominal
        );
        let antes = reporte.lineas.len();
        enviar(
            raiz,
            &buzon,
            &texto,
            &cuando,
            &obligacion.pedido,
            &obligacion.clave(),
            &mut reporte,
        )?;
        if reporte.lineas.len() > antes {
            reporte.escalados += 1;
        }
        let Some(rol) =
            crate::obligaciones::escala_a(&obligacion.dueno).filter(|_| obligacion.escalada(ahora))
        else {
            continue;
        };
        let texto = format!(
            "[bloqueo] obligacion sin atender: {} esperaba a {} ({}) desde {}; escalada a {rol}",
            obligacion.pedido,
            obligacion.dueno,
            obligacion.nominal,
            fmt_cuando(obligacion.abierta_ts)
        );
        let antes = reporte.lineas.len();
        let buzon = buzon_de(rol, &rama, ejecutor);
        let clave = format!("{}:{rol}", obligacion.clave());
        enviar(
            raiz,
            &buzon,
            &texto,
            &cuando,
            &obligacion.pedido,
            &clave,
            &mut reporte,
        )?;
        if reporte.lineas.len() > antes {
            reporte.escalados += 1;
        }
    }
    pasar_encargos(
        base,
        raiz,
        ahora,
        &cuando,
        ejecutor,
        terminado,
        &mut reporte,
    )?;
    for linea in crate::terminados::pasar_si_toca(base, raiz, ahora) {
        if let Some(pm) = crate::terminados::avisado(&linea) {
            reporte.despertar.insert(pm.to_string());
        }
        reporte.lineas.push(linea);
    }
    let dia = cuando.get(..10).unwrap_or(&cuando);
    let libre = ejecutor.libre_gb(raiz);
    if let Some((texto, clave)) = crate::disco::aviso(libre, crate::disco::DISCO_MIN_GB, dia) {
        let buzon = buzon_de("tecnica", "", ejecutor);
        enviar(raiz, &buzon, &texto, &cuando, "", &clave, &mut reporte)?;
    }
    reporte.lineas.push(format!(
        "avisos: {} entregados, {} escalados, {} omitidos",
        reporte.entregados, reporte.escalados, reporte.omitidas
    ));
    for buzon in &reporte.despertar {
        ejecutor.despertar(buzon);
    }
    Ok(reporte)
}

/// EVENTOS-T1e: remind each PM of its unanswered `[encargo]` after one term
/// and escalate to the technical role after two, each once; T1f closes first
/// the ones whose declared object already moved.
fn pasar_encargos(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    cuando: &str,
    ejecutor: &dyn Ejecutor,
    terminado: &dyn Fn(&str) -> bool,
    reporte: &mut Reporte,
) -> Result<(), Error> {
    use crate::encargos::{clave, escalamiento, escalamiento_al_dueno, paso, recordatorio, Paso};
    use crate::ruteo::es_sistema;
    let inbox = raiz.to_string_lossy();
    for e in relay_log::encargos::abiertos(base)? {
        if let Some(cierre) = relay_log::encargos::cumplido(base, &e)? {
            relay_log::encargos::cerrar(base, &e.para, &e.id, &cierre, cuando)?;
            reporte
                .lineas
                .push(format!("encargo {} de {}: {cierre}", e.id, e.para));
            continue;
        }
        // OBLIGACION-DEV-TERMINADO: the requester is gone (the caller says
        // so, from the launch log the motor owns): close instead of
        // reminding forever; a dead dev never answers, so nothing escalates.
        if terminado(&e.de) {
            relay_log::encargos::cerrar(base, &e.para, &e.id, "solicitante terminado", cuando)?;
            reporte.lineas.push(format!(
                "encargo {} de {}: solicitante terminado",
                e.id, e.para
            ));
            continue;
        }
        // A system sender takes no reply (`inbox send --to <sistema>` is
        // refused), so its rows stay silent unless they are PR obligations
        // the system opened for the PM (PR-AVISO-OBLIGACION, object
        // `pr:...`): those remind and escalate like any other, and close
        // when their fact resolves above. Any other system row (no object,
        // or a non-PR object such as `ticket:...`) never reminds.
        if es_sistema(&e.de)
            && !e
                .objeto
                .as_deref()
                .is_some_and(|o| relay_log::encargos::pr_de_objeto(o).is_some())
        {
            continue;
        }
        let Some(abierta) = crate::obligaciones::epoch_of(&e.abierta_ts) else {
            reporte.omitidas += 1;
            continue;
        };
        let paso = paso(abierta, ahora);
        if paso == Paso::Nada {
            continue;
        }
        let antes = reporte.lineas.len();
        // The PO mailbox is the one the project declares for the `po`
        // role (same resolver as `inbox send` and `al-dueño`), never a
        // literal `PO.md` nobody reads.
        let po = buzon_de("po", "", ejecutor);
        let texto = recordatorio(&e, &inbox, &po);
        enviar(raiz, &e.para, &texto, cuando, "", &clave(&e, ""), reporte)?;
        if paso == Paso::Escalar {
            let buzon = buzon_de("tecnica", "", ejecutor);
            // The technical role's own obligation goes to the owner.
            let (texto, clave) = if e.para == buzon {
                (escalamiento_al_dueno(&e), clave(&e, "dueno"))
            } else {
                (escalamiento(&e), clave(&e, "tecnica"))
            };
            enviar(raiz, &buzon, &texto, cuando, "", &clave, reporte)?;
        }
        reporte.escalados += reporte.lineas.len() - antes;
    }
    Ok(())
}
