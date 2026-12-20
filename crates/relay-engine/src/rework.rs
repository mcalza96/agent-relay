//! REWORK-POR-MOTOR: un `Devuelto` de la revisión o del supervisor relanza un
//! dev nuevo con el rework armado; a la tercera ronda escala en vez de
//! relanzar.
//!
//! La ronda es la cuenta de `Devuelto` del pedido, derivada de los eventos
//! (nunca un campo nuevo). El intento nuevo hereda el pedido: `Reintentado`
//! fija su base (I1) y el lanzamiento entra a la cola de siempre con el mismo
//! id, así que el cupo de máquina lo decide el tick del lanzador y un pedido
//! sin cupo espera encolado, sin perderse. El prompt suma las devoluciones
//! previas del ticket (`devolucion::previas`), los hallazgos `blocking` del
//! último `Revisado` por lente y el motivo del supervisor.

use relay_core::entorno::{Reloj, Sistema};
use relay_core::estado::EscalationClass;
use relay_core::evento::{Actor, Evento, Instante, ReturnCause};
use relay_core::ids::{IntentoId, PedidoId, Sha};
use relay_core::json::texto;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::lanzador::prompt::{armar, Contexto, Devolucion};
use crate::lanzador::tick::qdir;

/// Rondas antes de escalar: la tercera devolución ya no relanza.
pub const TOPE_RONDAS: usize = 3;
/// Actor de los hechos que escribe el motor.
const ACTOR: &str = "motor";

/// Lo que el motor hizo con una devolución.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Obra {
    /// No era una devolución de rework (causa ausente, rojo de merge, …).
    Ignorado,
    /// Intento nuevo del mismo pedido y su lanzamiento encolado.
    Relanzado {
        intento: String,
        prompt: PathBuf,
        request: String,
    },
    /// Tercera ronda sin converger: el pedido queda para el supervisor.
    Escalado,
}

/// Una devolución registrada del pedido, leída de su evento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Devuelto {
    pub motivo: String,
    pub actor: String,
    pub fecha: String,
    pub causa: Option<ReturnCause>,
}

/// Un hallazgo `blocking` de un revisor, con su lente y su ubicación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hallazgo {
    pub lente: String,
    /// `archivo:línea` (o solo `archivo` si el revisor no dio línea).
    pub ubicacion: String,
    pub evidencia: String,
}

/// El último `Revisado` de una lente.
struct UltimoRevisado {
    lente: String,
    n_blocking: u32,
}

fn ahora() -> Instante {
    Sistema.ahora()
}

fn actor() -> Result<Actor, String> {
    Actor::nuevo(ACTOR).map_err(|e| e.to_string())
}

/// Eventos `tipo` del pedido, del más viejo al más nuevo, con el cuerpo
/// deserializado.
fn hechos(root: &Path, pedido: &str, tipo: &str) -> Result<Vec<Value>, String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let mut consulta = base
        .prepare("SELECT datos FROM eventos WHERE pedido = ?1 AND tipo = ?2 ORDER BY id")
        .map_err(|e| e.to_string())?;
    let filas = consulta
        .query_map([pedido, tipo], |f| f.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    let mut salida = Vec::new();
    for fila in filas {
        let texto = fila.map_err(|e| e.to_string())?;
        let valor: Value = serde_json::from_str(&texto).map_err(|e| e.to_string())?;
        if let Some(cuerpo) = valor.get(tipo) {
            salida.push(cuerpo.clone());
        }
    }
    Ok(salida)
}

fn causa_de(v: Option<&Value>) -> Option<ReturnCause> {
    match v?.as_str()? {
        "review" => Some(ReturnCause::Review),
        "supervisor" => Some(ReturnCause::Supervisor),
        _ => None,
    }
}

/// Las devoluciones registradas del pedido (incluida la que dispara esto).
pub fn devoluciones(root: &Path, pedido: &str) -> Result<Vec<Devuelto>, String> {
    Ok(hechos(root, pedido, "Devuelto")?
        .iter()
        .map(|c| Devuelto {
            motivo: texto(c, "motivo").to_string(),
            actor: texto(c, "actor").to_string(),
            fecha: texto(c, "en").to_string(),
            causa: causa_de(c.get("cause")),
        })
        .collect())
}

/// La ronda: cuántas veces se devolvió el pedido.
pub fn ronda(root: &Path, pedido: &str) -> Result<usize, String> {
    Ok(devoluciones(root, pedido)?.len())
}

/// El último `Revisado` por lente, en orden de lente.
fn ultimos_revisados(root: &Path, pedido: &str) -> Result<Vec<UltimoRevisado>, String> {
    let mut por_lente: BTreeMap<String, UltimoRevisado> = BTreeMap::new();
    for c in hechos(root, pedido, "Revisado")? {
        let lente = texto(&c, "lente").to_string();
        if lente.is_empty() {
            continue;
        }
        por_lente.insert(
            lente.clone(),
            UltimoRevisado {
                lente,
                n_blocking: u32::try_from(c.get("n_blocking").and_then(Value::as_u64).unwrap_or(0))
                    .unwrap_or(u32::MAX),
            },
        );
    }
    Ok(por_lente.into_values().collect())
}

/// Hallazgos de una devolución: cada línea `- <lente> <archivo>:<línea>: <evidencia>`.
fn lineas_de_hallazgo(motivo: &str) -> Vec<Hallazgo> {
    let mut salida = Vec::new();
    for linea in motivo.lines() {
        let Some(resto) = linea.trim().strip_prefix("- ") else {
            continue;
        };
        let Some((lente, cuerpo)) = resto.split_once(' ') else {
            continue;
        };
        let (ubicacion, evidencia) = cuerpo.split_once(": ").unwrap_or((cuerpo, ""));
        if ubicacion.is_empty() {
            continue;
        }
        salida.push(Hallazgo {
            lente: lente.to_string(),
            ubicacion: ubicacion.to_string(),
            evidencia: evidencia.to_string(),
        });
    }
    salida
}

/// Los hallazgos `blocking` del último `Revisado` por lente, con
/// `archivo:línea` y evidencia: la lente decide, la devolución aporta el
/// detalle que su evento no guarda.
pub fn hallazgos(root: &Path, pedido: &str) -> Result<Vec<Hallazgo>, String> {
    let bloqueantes: Vec<UltimoRevisado> = ultimos_revisados(root, pedido)?
        .into_iter()
        .filter(|r| r.n_blocking > 0)
        .collect();
    let mut por_lente: BTreeMap<String, Vec<Hallazgo>> = BTreeMap::new();
    for devuelto in devoluciones(root, pedido)? {
        for h in lineas_de_hallazgo(&devuelto.motivo) {
            if !bloqueantes.iter().any(|r| r.lente == h.lente) {
                continue;
            }
            let lista = por_lente.entry(h.lente.clone()).or_default();
            match lista.iter_mut().find(|p| p.ubicacion == h.ubicacion) {
                Some(previo) => *previo = h,
                None => lista.push(h),
            }
        }
    }
    let mut salida: Vec<Hallazgo> = Vec::new();
    for r in &bloqueantes {
        match por_lente.remove(&r.lente) {
            Some(lista) => salida.extend(lista),
            None => salida.push(Hallazgo {
                lente: r.lente.clone(),
                ubicacion: String::new(),
                evidencia: format!(
                    "{} blocking sin archivo:línea en la devolución",
                    r.n_blocking
                ),
            }),
        }
    }
    Ok(salida)
}

/// Lo que un rework necesita del pedido y de su lanzamiento.
struct Datos {
    ticket: String,
    pm: String,
    project: PathBuf,
    rama: String,
    base: String,
    intento: String,
}

fn campo(v: Option<&Value>, k: &str) -> Option<String> {
    v?.get(k)
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn siguiente_intento(root: &Path, pedido: &str) -> Result<String, String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let pid = PedidoId::nuevo(pedido).map_err(|e| e.to_string())?;
    let max = relay_log::proyeccion::leer(&base, &pid)
        .map_err(|e| e.to_string())?
        .map(|p| {
            p.intentos()
                .iter()
                .filter_map(|i| i.id().as_str().strip_prefix("I-"))
                .filter_map(|n| n.parse::<u32>().ok())
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    Ok(format!("I-{}", max + 1))
}

/// Base del intento nuevo: `origin/main` al nacer (I1); sin remoto, el
/// `main` local y, por último, la base que el recibo ya registra.
fn base_sha(project: &Path, recibo: Option<&Value>) -> Result<String, String> {
    use relay_git::arbol::{Git, GitCli};
    for rev in ["origin/main", "main"] {
        if let Ok(salida) = GitCli.correr(project, &["rev-parse", "--verify", rev]) {
            let sha = salida.trim().to_string();
            if Sha::nuevo(sha.clone()).is_ok() {
                return Ok(sha);
            }
        }
    }
    for k in ["base", "pr_head", "commit"] {
        if let Some(sha) = campo(recibo, k) {
            if Sha::nuevo(sha.clone()).is_ok() {
                return Ok(sha);
            }
        }
    }
    Err(format!(
        "{}: sin base para el intento nuevo (no hay origin/main, main ni base en el recibo)",
        project.display()
    ))
}

fn datos(root: &Path, pedido: &str) -> Result<Datos, String> {
    let entrada = relay_log::launches_at(root)
        .into_iter()
        .find(|e| e.get("id").and_then(Value::as_str) == Some(pedido))
        .unwrap_or(Value::Null);
    let recibo = crate::receipt_base::show(root, pedido);
    let r = recibo.as_ref();
    let ticket = campo(Some(&entrada), "ticket")
        .or_else(|| campo(r, "ticket"))
        .ok_or_else(|| format!("{pedido}: sin ticket para armar el rework"))?;
    let pm = campo(Some(&entrada), "pm")
        .or_else(|| campo(r, "pm"))
        .unwrap_or_else(|| "po".to_string());
    let project = campo(Some(&entrada), "project")
        .or_else(|| campo(r, "project"))
        .ok_or_else(|| format!("{pedido}: sin proyecto para armar el rework"))?;
    let rama = campo(r, "branch")
        .or_else(|| campo(Some(&entrada), "branch"))
        .unwrap_or_else(|| format!("dev/{pedido}"));
    Ok(Datos {
        ticket,
        pm,
        base: base_sha(Path::new(&project), r)?,
        project: PathBuf::from(project),
        rama,
        intento: siguiente_intento(root, pedido)?,
    })
}

/// The prompt for the rework attempt: previous returns, the blocking findings
/// of the last `Revisado` per lens and the supervisor's motive, followed by
/// the shared delivery block.
fn escribir_prompt(root: &Path, pedido: &str, ronda: usize, d: &Datos) -> Result<PathBuf, String> {
    let mut crudo = format!(
        "TO: dev-{}\n\n\
         Sesión nueva de rework, un solo encargo. El pedido {pedido} volvió de revisión \
         (ronda {ronda} de {TOPE_RONDAS}): corrige lo que sigue y vuelve a entregar.\n",
        d.ticket
    );
    let propias = devoluciones(root, pedido)?;
    if !propias.is_empty() {
        crudo.push_str("\n## Devoluciones de este pedido\n");
        for (n, dev) in propias.iter().enumerate() {
            let causa = dev.causa.map_or("sin causa", |c| match c {
                ReturnCause::Review => "review",
                ReturnCause::Supervisor => "supervisor",
            });
            let actual = if n + 1 == propias.len() {
                " (la que corriges)"
            } else {
                ""
            };
            crudo.push_str(&format!(
                "\n### ronda {} — {} el {} ({causa}){actual}\nMotivo literal:\n{}\n",
                n + 1,
                dev.actor,
                dev.fecha,
                dev.motivo
            ));
        }
    }
    let hallazgos = hallazgos(root, pedido)?;
    if !hallazgos.is_empty() {
        crudo.push_str("\n## Hallazgos blocking de la última revisión\n");
        for h in hallazgos {
            if h.ubicacion.is_empty() {
                crudo.push_str(&format!("- {}: {}\n", h.lente, h.evidencia));
            } else {
                crudo.push_str(&format!("- {} {}: {}\n", h.lente, h.ubicacion, h.evidencia));
            }
        }
    }
    let supervisor = propias
        .iter()
        .rev()
        .find(|d| d.causa == Some(ReturnCause::Supervisor));
    if let Some(dev) = supervisor {
        crudo.push_str(&format!("\n## Motivo del supervisor\n{}\n", dev.motivo));
    }
    let gestion = root.parent().unwrap_or(root);
    let (directorio, _) = crate::lanzamiento::ubicacion(&d.project, pedido);
    let helper = format!(
        "{} dev_worktree",
        crate::lanzador::real::relay_para(&d.project)
    );
    let previas = crate::lanzador::devolucion::previas(root, &d.ticket, Some(pedido));
    let vistas: Vec<Devolucion<'_>> = previas
        .iter()
        .map(|p| Devolucion {
            pedido: &p.pedido,
            por: &p.por,
            causa: &p.causa,
            fecha: &p.fecha,
            motivo: &p.motivo,
            sha: &p.sha,
        })
        .collect();
    let (root_txt, project_txt, gestion_txt, dir_txt) = (
        root.to_string_lossy().to_string(),
        d.project.to_string_lossy().to_string(),
        gestion.to_string_lossy().to_string(),
        directorio.to_string_lossy().to_string(),
    );
    let texto = armar(
        &crudo,
        &Contexto {
            id: pedido,
            ticket: &d.ticket,
            pm: &d.pm,
            root: &root_txt,
            project: &project_txt,
            gestion: &gestion_txt,
            directorio: &dir_txt,
            rama: &d.rama,
            base: &d.base,
            helper: &helper,
            mapa: None,
            area: None,
            puntos: None,
            solo_lectura: None,
            devoluciones: &vistas,
        },
    );
    let dir = qdir(root).join("prompts-rework");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let ruta = dir.join(format!("{pedido}-r{ronda}.md"));
    std::fs::write(&ruta, texto).map_err(|e| format!("{}: {e}", ruta.display()))?;
    Ok(ruta)
}

fn registrar(root: &Path, evento: &Evento, origen: &str) -> Result<(), String> {
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let n = relay_log::next_event_id(&base).map_err(|e| e.to_string())?;
    relay_log::registrar(&mut base, evento, &format!("{origen}#{n}"), None)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn escalar(root: &Path, pedido: &PedidoId, ronda: usize, ultima: &Devuelto) -> Result<(), String> {
    let evento = Evento::Escalated {
        pedido: pedido.clone(),
        class: EscalationClass::ReworkNotConverging,
        detail: format!(
            "ronda {ronda}/{TOPE_RONDAS} sin converger; última devolución de {} el {}: {}",
            ultima.actor, ultima.fecha, ultima.motivo
        ),
        actor: actor()?,
        en: ahora(),
    };
    registrar(root, &evento, "rework")
}

/// El efecto de un `Devuelto{cause: review | supervisor}` ya registrado:
/// ronda 1–2 relanza el pedido como intento nuevo y lo encola; la tercera
/// escala. Otras causas (rojo de merge, devolución sin causa) no entran.
pub fn tras_devuelto(root: &Path, pedido: &str) -> Result<Obra, String> {
    let pid = PedidoId::nuevo(pedido).map_err(|e| e.to_string())?;
    let actual = {
        let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
        relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?
    };
    match actual.as_ref().map(relay_core::estado::Pedido::estado) {
        Some(relay_core::estado::Estado::Devuelto) => {}
        Some(relay_core::estado::Estado::Escalated { .. }) => return Ok(Obra::Escalado),
        _ => return Ok(Obra::Ignorado),
    }
    let devueltos = devoluciones(root, pedido)?;
    let Some(ultima) = devueltos.last().cloned() else {
        return Ok(Obra::Ignorado);
    };
    if !matches!(
        ultima.causa,
        Some(ReturnCause::Review | ReturnCause::Supervisor)
    ) {
        return Ok(Obra::Ignorado);
    }
    let ronda = devueltos.len();
    let fallos = actual
        .as_ref()
        .map_or(0, relay_core::estado::Pedido::fallos);
    if ronda >= TOPE_RONDAS || fallos >= relay_core::transicion::TOPE_FALLOS {
        escalar(root, &pid, ronda, &ultima)?;
        return Ok(Obra::Escalado);
    }
    let d = datos(root, pedido)?;
    let intento_txt = d.intento.clone();
    // The prompt first: a write that fails leaves the order untouched, never
    // an `Encolado` ghost without its launch.
    let prompt = escribir_prompt(root, pedido, ronda, &d)?;
    let evento = Evento::Reintentado {
        pedido: pid.clone(),
        intento: IntentoId::nuevo(intento_txt.clone()).map_err(|e| e.to_string())?,
        base: Sha::nuevo(d.base.clone()).map_err(|e| e.to_string())?,
        actor: actor()?,
        en: ahora(),
    };
    registrar(root, &evento, "rework")?;
    let prompt_txt = prompt.to_string_lossy().to_string();
    let project_txt = d.project.to_string_lossy().to_string();
    let q = crate::lanzador::encolar::Pedido {
        root,
        pm: &d.pm,
        ticket: &d.ticket,
        prompt: &prompt_txt,
        sender: Some(ACTOR),
        retry: true,
        cause: None,
        retry_sha: None,
        project: Some(&project_txt),
        harness: None,
        modelo: None,
        rework: Some(pedido),
    };
    let puerto = crate::recursos::puerto_real(root);
    match crate::lanzador::encolar::encolar(&q, &puerto) {
        Ok(request) => Ok(Obra::Relanzado {
            intento: intento_txt,
            prompt,
            request,
        }),
        Err(e) => {
            // The attempt was born but its launch never reached the queue:
            // fall it and park it instead of leaving an Encolado ghost.
            let motivo = format!("el rework {intento_txt} no entró a la cola: {e}");
            let caido = Evento::Caido {
                pedido: pid.clone(),
                intento: IntentoId::nuevo(intento_txt.clone()).map_err(|x| x.to_string())?,
                motivo: motivo.clone(),
                actor: actor()?,
                en: ahora(),
                causa: None,
            };
            let _ = registrar(root, &caido, "rework");
            let escalado = Evento::Escalated {
                pedido: pid,
                class: EscalationClass::UnclassifiedFailure,
                detail: motivo.clone(),
                actor: actor()?,
                en: ahora(),
            };
            let _ = registrar(root, &escalado, "rework");
            Err(motivo)
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn un_motivo_de_revision_se_parte_en_lente_ubicacion_y_evidencia() {
        let h = lineas_de_hallazgo(
            "los revisores devuelven el head abc:\n\
             - inverso src/a.rs:12: borra sin reemplazo\n\
             - comportamiento src/b.rs: sin test\n\
             - ruido",
        );
        assert_eq!(
            h,
            [
                Hallazgo {
                    lente: "inverso".into(),
                    ubicacion: "src/a.rs:12".into(),
                    evidencia: "borra sin reemplazo".into(),
                },
                Hallazgo {
                    lente: "comportamiento".into(),
                    ubicacion: "src/b.rs".into(),
                    evidencia: "sin test".into(),
                },
            ]
        );
    }
}
