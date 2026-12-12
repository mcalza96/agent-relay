//! One pass over the notice outbox and the open commitments.
//!
//! `pasar` delivers every pending `Avisar` row to its mailbox, then runs
//! `pasar_encargos`: commitments whose outcome happened close, the rest
//! record progress, and the quiet ones climb the ladder (holder, technical
//! role, owner), once per quiet stretch. Writes go through `relay-notify`,
//! whose idempotency keys turn a resend into a no-op: running the pass N
//! times still leaves exactly one message per key. Nothing here writes to
//! `eventos.db`; that base keeps its single writer (`relay-log`).

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;

use relay_core::estado::{Fase, Pedido};
use relay_notify::mailbox::{Mailbox, SendRequest};

use crate::Error;

/// What one pass did, for the sweep log.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reporte {
    /// `Avisar` rows delivered (resends excluded).
    pub entregados: usize,
    /// Commitment reminders and escalations (resends excluded).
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
    /// Where `ticket` stands (board, receipts, main), for the commitments
    /// owed on it. Without a reader nothing is done or in flight: the
    /// holder's quiet clock runs.
    fn situacion_ticket(&self, ticket: &str) -> crate::encargos::Situacion {
        let _ = ticket;
        crate::encargos::Situacion::Espera
    }
    /// Ladder terms of the project (`[compromiso]`, COMPROMISO C3).
    /// Default: today's values (30 min, 2 dev pushes).
    fn compromiso(&self) -> crate::encargos::Compromiso {
        crate::encargos::Compromiso::default()
    }
    /// Whether the holder `buzon` can still be reached (COMPROMISO C3).
    /// Default: every holder exists, so legacy doubles keep the ladder.
    fn titular(&self, _buzon: &str) -> crate::encargos::Titular {
        crate::encargos::Titular::Existe
    }
    /// PM that owns the board row of `ticket`, if any (COMPROMISO C3):
    /// when a holder is gone, the ticket's debt moves to this PM instead
    /// of being lost.
    fn pm_del_ticket(&self, _ticket: &str) -> Option<String> {
        None
    }
}

/// Mailbox for a recipient role. `pm` resolves through the order branch
/// (`dev/<ticket>--<PM-line>...`); without a PM segment it falls back to
/// `PO`, fail-closed (never drop a notice; the owner sees it).
fn mailbox_for(role: &str, branch: &str) -> String {
    match role {
        "po" => "PO".to_string(),
        "pm-urgencias" => "PM-urgencias".to_string(),
        "pm" => pm_mailbox_from_branch(branch).unwrap_or_else(|| "PO".to_string()),
        other => other.to_string(),
    }
}

/// `PM-<line>` from a branch segment, or `None` without one.
fn pm_mailbox_from_branch(branch: &str) -> Option<String> {
    branch
        .split("--")
        .find_map(|seg| seg.strip_prefix("PM-").filter(|r| !r.is_empty()))
        .map(|r| format!("PM-{r}"))
}

/// Mailbox of a recipient: the PM by branch, any other role by registry.
fn buzon_de(destinatario: &str, rama: &str, ejecutor: &dyn Ejecutor) -> String {
    if destinatario == "pm" {
        return mailbox_for(destinatario, rama);
    }
    ejecutor
        .buzon_de_rol(destinatario)
        .unwrap_or_else(|| mailbox_for(destinatario, rama))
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

/// Drain the outbox, run the commitments ladder and the finished-dev and
/// disk notices (see the module docs), with the engine's [`Ejecutor`] for
/// registry roles and GitHub statuses. `terminado` tells whether a `dev-`
/// requester is gone (nobody can answer it): the caller owns that predicate
/// (`relay-avisos` must not depend on the engine that owns the launch log),
/// so a question from a finished dev closes instead of reminding forever.
pub fn pasar(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    ejecutor: &dyn Ejecutor,
    terminado: &dyn Fn(&str) -> bool,
) -> Result<Reporte, Error> {
    let mut reporte = Reporte::default();
    let cuando = relay_core::fmt_cuando(ahora);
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

/// COMPROMISO C1: close the commitments whose outcome happened, record the
/// progress of the rest, and push the quiet ones up the ladder (holder,
/// technical role, owner), once per quiet stretch.
fn pasar_encargos(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    cuando: &str,
    ejecutor: &dyn Ejecutor,
    terminado: &dyn Fn(&str) -> bool,
    reporte: &mut Reporte,
) -> Result<(), Error> {
    use crate::encargos::{
        clave, escalamiento, escalamiento_al_dueno, paso, ticket_de, Paso, Situacion, Titular,
    };
    use crate::ruteo::es_sistema;
    use relay_log::encargos::Movimiento;
    let inbox = raiz.to_string_lossy();
    let cfg = ejecutor.compromiso();
    let plazo = if cfg.plazo_secs > 0 {
        cfg.plazo_secs
    } else {
        crate::encargos::PLAZO_SECS
    };
    // The PO mailbox is the one the project declares for the `po`
    // role (same resolver as `inbox send` and `al-dueño`).
    let po = buzon_de("po", "", ejecutor);
    for e in relay_log::encargos::abiertos(base)? {
        match relay_log::encargos::movimiento(base, &e)? {
            Movimiento::Hecho(cierre) => {
                relay_log::encargos::cerrar(base, &e.para, &e.id, &cierre, cuando)?;
                reporte
                    .lineas
                    .push(format!("encargo {} de {}: {cierre}", e.id, e.para));
                continue;
            }
            Movimiento::Avance(evento, nota) => {
                relay_log::encargos::avanzar(base, &e, evento, cuando)?;
                reporte
                    .lineas
                    .push(format!("encargo {} de {}: avance, {nota}", e.id, e.para));
                continue;
            }
            Movimiento::Quieto => {}
        }
        // COMPROMISO C3: a holder nobody can reach closes instead of
        // climbing to the owner in vain. The ticket's debt is not lost:
        // the PM that owns its board row takes a commitment on it.
        let titular = ejecutor.titular(&e.para);
        if titular == Titular::Terminado {
            relay_log::encargos::cerrar(base, &e.para, &e.id, "titular terminado", cuando)?;
            reporte
                .lineas
                .push(format!("encargo {} de {}: titular terminado", e.id, e.para));
            if let Some(ticket) = ticket_de(&e) {
                asegurar_pm(base, &e, ticket, cuando, ejecutor, false)?;
            }
            continue;
        }
        if let Some(ticket) = ticket_de(&e) {
            let es_dev = e.para.starts_with("dev-");
            match ejecutor.situacion_ticket(ticket) {
                Situacion::Hecho(nota) => {
                    let cierre = format!("ticket {ticket} {nota}");
                    relay_log::encargos::cerrar(base, &e.para, &e.id, &cierre, cuando)?;
                    reporte
                        .lineas
                        .push(format!("encargo {} de {}: {cierre}", e.id, e.para));
                    continue;
                }
                // A live attempt holds the holder's clock — except the dev
                // rung: a launched-but-idle dev is exactly what it pushes.
                Situacion::Fuera if !(es_dev && titular == Titular::IdleSinEntrega) => {
                    continue;
                }
                Situacion::Fuera | Situacion::Espera => {}
            }
            if es_dev {
                // The dev rung of the ladder (COMPROMISO C3): push the idle
                // dev up to `n_dev` times, one term apart; past that the
                // dev's commitment closes and the PM's takes the progress
                // and the push. A busy or merely queued dev waits here.
                if titular != Titular::IdleSinEntrega {
                    continue;
                }
                let Some(quieto) = relay_core::epoch_of(e.quieto_desde()) else {
                    reporte.omitidas += 1;
                    continue;
                };
                if ahora.saturating_sub(quieto) < plazo {
                    continue;
                }
                if e.empujes >= i64::try_from(cfg.n_dev).unwrap_or(i64::MAX) {
                    relay_log::encargos::cerrar(base, &e.para, &e.id, "titular terminado", cuando)?;
                    reporte.lineas.push(format!(
                        "encargo {} de {}: titular terminado tras {} empujes",
                        e.id, e.para, e.empujes
                    ));
                    asegurar_pm(base, &e, ticket, cuando, ejecutor, true)?;
                    continue;
                }
                let antes = reporte.lineas.len();
                let mut hechos_dev = crate::siguiente::hechos_de(&e);
                hechos_dev.dev_idle_push = Some(crate::siguiente::DevIdlePush {
                    done: e.empujes + 1,
                    of: cfg.n_dev,
                });
                let accion_dev = crate::siguiente::siguiente(e.objeto.as_deref(), &hechos_dev);
                let texto = crate::siguiente::texto(&accion_dev, &e, &inbox, &po);
                let clave_dev = format!("{}:dev{}", clave(&e, ""), e.empujes + 1);
                enviar(raiz, &e.para, &texto, cuando, ticket, &clave_dev, reporte)?;
                relay_log::encargos::empujar(base, &e, cuando)?;
                reporte.escalados += reporte.lineas.len() - antes;
                continue;
            }
        } else if terminado(&e.de) {
            // OBLIGACION-DEV-TERMINADO: a question from a dev that is gone
            // has nobody to answer; what it owed on its ticket is the
            // ticket's commitment, which stays.
            relay_log::encargos::cerrar(base, &e.para, &e.id, "solicitante terminado", cuando)?;
            reporte.lineas.push(format!(
                "encargo {} de {}: solicitante terminado",
                e.id, e.para
            ));
            continue;
        }
        // A system sender takes no reply, so a row it opened without an
        // object stays silent; with one (a PR or a ticket) it is a
        // commitment like any other.
        if es_sistema(&e.de) && e.objeto.is_none() {
            continue;
        }
        let Some(quieto) = relay_core::epoch_of(e.quieto_desde()) else {
            reporte.omitidas += 1;
            continue;
        };
        let paso = paso(quieto, ahora, plazo);
        if paso == Paso::Nada {
            continue;
        }
        let antes = reporte.lineas.len();
        // COMPROMISO C4: the pass pushes the action `siguiente` derives
        // from the merged producer facts, never a per-producer text.
        let hechos = crate::siguiente::hechos_de(&e);
        let accion = crate::siguiente::siguiente(e.objeto.as_deref(), &hechos);
        let texto = crate::siguiente::texto(&accion, &e, &inbox, &po);
        enviar(raiz, &e.para, &texto, cuando, "", &clave(&e, ""), reporte)?;
        // Fingerprint climb (COMPROMISO C4): the same fingerprint
        // (object + action + state) counted `n_arriba` times with no
        // progress climbs one rung instead of repeating. One count per
        // term; the rung's own idempotency key keeps the climb to once
        // per quiet stretch even when the time ladder below also fires.
        let estado = format!("{}|{}", e.desde, e.quieto_desde());
        let hu = crate::siguiente::huella(e.objeto.as_deref(), &accion, &estado);
        let ultimo = e.huella_ts.as_deref().and_then(relay_core::epoch_of);
        let toca_contar = e.huella.as_deref() != Some(hu.as_str())
            || ultimo.is_none_or(|ts| ahora.saturating_sub(ts) >= plazo);
        let n_huella = if toca_contar {
            relay_log::encargos::registrar_huella(base, &e, &hu, cuando)?
        } else {
            e.huella_n
        };
        let sube =
            cfg.n_arriba > 0 && u64::try_from(n_huella.max(0)).unwrap_or(u64::MAX) >= cfg.n_arriba;
        if sube {
            let tecnica = buzon_de("tecnica", "", ejecutor);
            if e.para == tecnica {
                let texto_dueno = escalamiento_al_dueno(&e);
                enviar(
                    raiz,
                    &tecnica,
                    &texto_dueno,
                    cuando,
                    "",
                    &clave(&e, "dueno"),
                    reporte,
                )?;
            } else {
                let texto_tec = escalamiento(&e, plazo, &texto);
                enviar(
                    raiz,
                    &tecnica,
                    &texto_tec,
                    cuando,
                    "",
                    &clave(&e, "tecnica"),
                    reporte,
                )?;
            }
            relay_log::encargos::reiniciar_huella(base, &e)?;
        }
        if paso != Paso::Recordar {
            let tecnica = buzon_de("tecnica", "", ejecutor);
            if e.para == tecnica {
                // The technical role's own obligation goes to the owner.
                let texto = escalamiento_al_dueno(&e);
                enviar(
                    raiz,
                    &tecnica,
                    &texto,
                    cuando,
                    "",
                    &clave(&e, "dueno"),
                    reporte,
                )?;
            } else {
                let texto = escalamiento(&e, plazo, &texto);
                enviar(
                    raiz,
                    &tecnica,
                    &texto,
                    cuando,
                    "",
                    &clave(&e, "tecnica"),
                    reporte,
                )?;
                if paso == Paso::AlDueno {
                    let texto = escalamiento_al_dueno(&e);
                    enviar(
                        raiz,
                        &tecnica,
                        &texto,
                        cuando,
                        "",
                        &clave(&e, "dueno"),
                        reporte,
                    )?;
                }
            }
        }
        reporte.escalados += reporte.lineas.len() - antes;
    }
    Ok(())
}

/// COMPROMISO C3: keep the ticket owed when its holder is gone. The PM
/// that owns the board row (else the PM that asked, `e.de`) takes an open
/// `ticket:` commitment if it has none; with `progreso` the row also
/// records progress now (the dev rung ran out), restarting its quiet
/// clock so its own push comes a term later, once.
fn asegurar_pm(
    base: &Connection,
    e: &relay_log::encargos::Encargo,
    ticket: &str,
    cuando: &str,
    ejecutor: &dyn Ejecutor,
    progreso: bool,
) -> Result<(), Error> {
    let pm = ejecutor
        .pm_del_ticket(ticket)
        .or_else(|| e.de.starts_with("PM-").then(|| e.de.clone()));
    let Some(pm) = pm else {
        return Ok(());
    };
    if pm == e.para {
        return Ok(());
    }
    let objeto = format!("ticket:{ticket}");
    let de = if e.de.starts_with("PM-") {
        e.de.clone()
    } else {
        REMITENTE.to_string()
    };
    let id = format!("{}:{}", e.id, e.para);
    // COMPROMISO C4: through the single ensure point — if the PM already
    // owes the ticket (a producer ensured it), its facts merge instead of
    // opening a second row.
    let hechos = crate::siguiente::hechos_de(e);
    let asegurado = crate::encargos::asegurar_compromiso(
        base,
        &crate::encargos::EnsureRequest {
            holder: &pm,
            message_id: &id,
            sender: &de,
            when: cuando,
            object: &objeto,
            origin: "asegurar-pm",
            facts: &hechos,
        },
    )?;
    if progreso {
        let maximo: i64 =
            base.query_row("SELECT COALESCE(MAX(id), 0) FROM eventos", [], |f| f.get(0))?;
        relay_log::encargos::avanzar(base, &asegurado.encargo, maximo, cuando)?;
    }
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::mailbox_for;

    #[test]
    fn pm_branch_resolves_pm_mailbox() {
        assert_eq!(
            mailbox_for("pm", "dev/RUST-32-x--PM-rust--20261204-1"),
            "PM-rust"
        );
        assert_eq!(mailbox_for("po", "dev/whatever"), "PO");
        assert_eq!(mailbox_for("pm-urgencias", "dev/whatever"), "PM-urgencias");
        assert_eq!(mailbox_for("pm", "dev/sem"), "PO");
    }
}
