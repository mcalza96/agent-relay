//! REWORK-POR-MOTOR: un `Devuelto` de la revisión o del supervisor relanza un
//! dev nuevo con el rework armado; a la tercera ronda escala en vez de
//! relanzar.
//!
//! ROJO-MERGE-A-DEV suma las otras dos vueltas: un rojo del gate de merge
//! (`GateTerminado` en rojo, que devuelve el pedido sin un `Devuelto` propio)
//! y un conflicto de texto al prechequear. Si el rojo es solo mecánico y sus
//! fases están en `[retoque] fases`, el motor corre `retoque::aplicar` y
//! reentrega; si no, el prompt del dev nuevo lleva la cola del log del gate,
//! las fases rojas, los tests fallidos y el head sobre F (o los archivos del
//! conflicto, con la orden de fusionar `origin/main`).
//!
//! La ronda es la cuenta de vueltas del pedido, derivada de los eventos
//! (nunca un campo nuevo): `Devuelto` más cada rojo de merge. El intento
//! nuevo hereda el pedido: `Reintentado` fija su base (I1) y el lanzamiento
//! entra a la cola de siempre con el mismo id, así que el cupo de máquina lo
//! decide el tick del lanzador y un pedido sin cupo espera encolado, sin
//! perderse. El prompt suma las devoluciones previas del ticket
//! (`devolucion::previas`), los hallazgos `blocking` del último `Revisado`
//! por lente y el motivo del supervisor.

use relay_core::entorno::{Reloj, Sistema};
use relay_core::estado::EscalationClass;
use relay_core::evento::{Actor, Evento, ReturnCause};
use relay_core::ids::{IntentoId, PedidoId, Sha};
use relay_core::json::texto;
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::lanzador::prompt::{armar, Contexto, Devolucion};
use crate::lanzador::tick::qdir;
use crate::retoque;

/// Rondas antes de escalar: la tercera vuelta ya no relanza.
pub const TOPE_RONDAS: usize = 3;
/// Actor de los hechos que escribe el motor.
const ACTOR: &str = "motor";

/// Lo que el motor hizo con una devolución.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Obra {
    /// No era una devolución de rework (causa ausente, rojo de base, …).
    Ignorado,
    /// Intento nuevo del mismo pedido y su lanzamiento encolado.
    Relanzado {
        intento: String,
        prompt: PathBuf,
        request: String,
    },
    /// Rojo solo mecánico: el retoque dejó un head nuevo y se reentregó.
    Retocado {
        commit: String,
        /// Exit code of the re-delivery command (`0` = delivered).
        entregado: i32,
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

fn actor() -> Result<Actor, String> {
    Actor::nuevo(ACTOR).map_err(|e| e.to_string())
}

/// Eventos `tipo` del pedido, del más viejo al más nuevo, con el cuerpo
/// deserializado.
fn hechos(root: &Path, pedido: &str, tipo: &str) -> Result<Vec<Value>, String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    relay_log::consultas::cuerpos_de_tipo(&base, pedido, tipo).map_err(|e| e.to_string())
}

fn causa_de(v: Option<&Value>) -> Option<ReturnCause> {
    match v?.as_str()? {
        "review" => Some(ReturnCause::Review),
        "supervisor" => Some(ReturnCause::Supervisor),
        "merge_red" => Some(ReturnCause::MergeRed),
        "conflict" => Some(ReturnCause::Conflict),
        _ => None,
    }
}

/// One `Devuelto` event body as the value the readers use.
fn devuelto_de(c: &Value) -> Devuelto {
    Devuelto {
        motivo: texto(c, "motivo").to_string(),
        actor: texto(c, "actor").to_string(),
        fecha: texto(c, "en").to_string(),
        causa: causa_de(c.get("cause")),
    }
}

/// Las devoluciones registradas del pedido (incluida la que dispara esto).
pub fn devoluciones(root: &Path, pedido: &str) -> Result<Vec<Devuelto>, String> {
    Ok(hechos(root, pedido, "Devuelto")?
        .iter()
        .map(devuelto_de)
        .collect())
}

/// Rojos del gate de merge del pedido, contados de sus eventos.
fn rojos_de_merge(root: &Path, pedido: &str) -> Result<usize, String> {
    Ok(hechos(root, pedido, "GateTerminado")?
        .iter()
        .filter(|c| c.get("verde").and_then(Value::as_bool) == Some(false))
        .count())
}

/// La ronda: cuántas vueltas lleva el pedido. Una vuelta es cada `Devuelto`
/// registrado o cada veredicto rojo del gate de merge (que devuelve sin
/// escribir un `Devuelto` propio): las dos causas comparten el mismo tope.
pub fn ronda(root: &Path, pedido: &str) -> Result<usize, String> {
    Ok(devoluciones(root, pedido)?.len() + rojos_de_merge(root, pedido)?)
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
    // A role name is never a mailbox: the pm comes from the order, else from
    // the `po` role's resolved mailbox (the resolver always answers for `po`).
    let pm = campo(Some(&entrada), "pm")
        .or_else(|| campo(r, "pm"))
        .unwrap_or_else(|| relay_config::po_de_en(root));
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

/// One red of the merge gate, read from the queue row the gate left.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Rojo {
    head: String,
    /// F: the fusion the gate judged.
    fusion: String,
    /// Phases that stopped the run (`[fase-roja]` in its log).
    fases: Vec<String>,
    /// Failed test names the run left.
    fallos: Vec<String>,
    detalle: String,
    /// Bounded tail of the gate log.
    log: String,
}

/// What returned the order this rework answers.
enum Retorno {
    Review(Devuelto),
    Supervisor(Devuelto),
    Conflict(Devuelto),
    MergeRed(Rojo),
}

impl Retorno {
    /// The literal motive the escalation repeats.
    fn motivo(&self) -> String {
        match self {
            Self::Review(d) | Self::Supervisor(d) | Self::Conflict(d) => format!(
                "última devolución de {} el {}: {}",
                d.actor, d.fecha, d.motivo
            ),
            Self::MergeRed(r) => format!(
                "rojo del gate de merge sobre {} (F {}): {}",
                r.head, r.fusion, r.detalle
            ),
        }
    }
}

/// The pending return of the order, newest first: a `Devuelto` with its
/// cause, or the merge gate's red `GateTerminado` (which returns without a
/// `Devuelto` of its own). A green gate or a return without cause is not a
/// rework.
fn retorno(root: &Path, pedido: &str) -> Result<Option<Retorno>, String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let Some((tipo, datos)) =
        relay_log::consultas::ultimo_retorno(&base, pedido).map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    if tipo == "GateTerminado" {
        let head = datos["GateTerminado"].get("head").and_then(Value::as_str);
        let verde = datos["GateTerminado"].get("verde").and_then(Value::as_bool);
        return match (head, verde) {
            (Some(head), Some(false)) => Ok(rojo(root, head)?.map(Retorno::MergeRed)),
            _ => Ok(None),
        };
    }
    let dev = devuelto_de(&datos["Devuelto"]);
    Ok(match dev.causa {
        Some(ReturnCause::Review) => Some(Retorno::Review(dev)),
        Some(ReturnCause::Supervisor) => Some(Retorno::Supervisor(dev)),
        Some(ReturnCause::Conflict) => Some(Retorno::Conflict(dev)),
        Some(ReturnCause::MergeRed) => {
            match relay_log::ultimo_gate_terminado(&base, pedido).map_err(|e| e.to_string())? {
                Some((head, false)) => rojo(root, &head)?.map(Retorno::MergeRed),
                _ => None,
            }
        }
        None => None,
    })
}

/// The last merge row of `head`, read as the red the gate left: red phases
/// from the run log, failed tests, detail, bounded log tail and F.
///
/// `None` when the row is missing or its red was inherited from main: the
/// merge accepts a base red (an order is not sent to a dev for main's own
/// red).
fn rojo(root: &Path, head: &str) -> Result<Option<Rojo>, String> {
    let gestion = root.parent().unwrap_or(root);
    let filas = relay_gate::cola_io::leer(gestion).map_err(|e| e.to_string())?;
    let Some(fila) = filas
        .into_iter()
        .rev()
        .find(|f| f.tipo == "merge" && f.head.as_deref() == Some(head))
    else {
        return Ok(None);
    };
    let (estado_veredicto, detalle): (String, String) = fila
        .veredicto
        .as_ref()
        .map(|v| (v.estado.clone(), v.detalle.clone()))
        .unwrap_or_default();
    // The run row of the gate book carries what the queue row does not:
    // the log path, the failed tests and the phase timings. Matched by PR
    // and by F (the tree the gate judged).
    let libro = relay_log::gate::rows_for(gestion);
    let juez = fila.sha.as_deref().and_then(|sha| {
        libro.iter().rev().find(|r| {
            r.get("sha").and_then(Value::as_str) == Some(sha)
                && r.get("pr").and_then(Value::as_u64) == fila.pr
        })
    });
    let del_libro = |k: &str| juez.and_then(|r| r.get(k));
    let heredado = fila.estado == "rojo-base"
        || estado_veredicto == "rojo-base"
        || fila.resto.contains_key("fase_heredada")
        || del_libro("fase_heredada").is_some();
    if heredado {
        return Ok(None);
    }
    let log_completo = del_libro("log")
        .or_else(|| fila.resto.get("log"))
        .and_then(Value::as_str)
        .and_then(|ruta| std::fs::read_to_string(ruta).ok())
        .unwrap_or_default();
    let fases = fases_rojas(&log_completo, &detalle);
    let fallos: Vec<String> = del_libro("fallos")
        .or_else(|| fila.resto.get("fallos"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| relay_gate::atribucion::tests_del_detalle(&detalle));
    Ok(Some(Rojo {
        head: head.to_string(),
        fusion: fila.sha.unwrap_or_default(),
        fases,
        fallos,
        detalle,
        log: cola_del_log(&log_completo),
    }))
}

/// Red phases of a gate run: every `[fase-roja]` marker in its log, else the
/// verdict's `fase roja:` line. Empty when neither names one (never treated
/// as mechanical).
fn fases_rojas(log: &str, detalle: &str) -> Vec<String> {
    let mut fases: Vec<String> = log
        .lines()
        .filter_map(|l| l.trim().strip_prefix("[fase-roja] "))
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
        .collect();
    if fases.is_empty() {
        if let Some((_, resto)) = detalle.split_once("fase roja: ") {
            let fase = resto.lines().next().unwrap_or("").trim();
            if !fase.is_empty() {
                fases.push(fase.to_string());
            }
        }
    }
    fases.dedup();
    fases
}

/// Tail of the gate log for the prompt, bounded by the same rule as the
/// reviewer diff: the red lives at the end, the head of a long log does not.
fn cola_del_log(log: &str) -> String {
    const LINEAS: usize = 200;
    let lineas: Vec<&str> = log.lines().collect();
    let desde = lineas.len().saturating_sub(LINEAS);
    crate::revisores::acotar_con(
        &lineas[desde..].join("\n"),
        LINEAS,
        40_000,
        "\n[… recortado: el log completo está en la ruta que cita el veredicto]\n",
    )
}

/// The prompt for the rework attempt: what returned the order (previous
/// returns, the blocking findings of the last `Revisado` per lens, the
/// supervisor's motive, the merge red or the conflict), followed by the
/// shared delivery block.
fn escribir_prompt(
    root: &Path,
    pedido: &str,
    ronda: usize,
    d: &Datos,
    retorno: &Retorno,
) -> Result<PathBuf, String> {
    let vuelta = match retorno {
        Retorno::Review(_) => "volvió de revisión",
        Retorno::Supervisor(_) => "volvió del supervisor",
        Retorno::MergeRed(_) => "volvió del gate de merge",
        Retorno::Conflict(_) => "no pudo fusionarse con origin/main",
    };
    let mut crudo = format!(
        "TO: dev-{}\n\n\
         Sesión nueva de rework, un solo encargo. El pedido {pedido} {vuelta} \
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
                ReturnCause::MergeRed => "merge_red",
                ReturnCause::Conflict => "conflict",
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
    match retorno {
        Retorno::MergeRed(r) => {
            crudo.push_str(&format!(
                "\n## Rojo del gate de merge\nEl gate juzgó el head {} sobre F {}.\n",
                r.head, r.fusion
            ));
            if !r.fases.is_empty() {
                crudo.push_str(&format!("Fases rojas: {}\n", r.fases.join(", ")));
            }
            if !r.fallos.is_empty() {
                crudo.push_str(&format!("Tests fallidos: {}\n", r.fallos.join(", ")));
            }
            if !r.detalle.is_empty() {
                crudo.push_str(&format!("Detalle: {}\n", r.detalle));
            }
            if !r.log.is_empty() {
                crudo.push_str("\nCola del log del gate:\n");
                crudo.push_str(&r.log);
            }
        }
        Retorno::Conflict(d) => {
            crudo.push_str(
                "\n## Conflicto con main\nLa PR no puede fusionarse con origin/main. \
                 Fusiona origin/main en tu rama (`git merge origin/main`), resuelve los \
                 conflictos y entrega el árbol resuelto.\n",
            );
            crudo.push_str(&format!("Motivo literal:\n{}\n", d.motivo));
        }
        Retorno::Review(_) | Retorno::Supervisor(_) => {}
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

fn escalar(root: &Path, pedido: &PedidoId, ronda: usize, motivo: &str) -> Result<(), String> {
    let evento = Evento::Escalated {
        pedido: pedido.clone(),
        class: EscalationClass::ReworkNotConverging,
        detail: format!("ronda {ronda}/{TOPE_RONDAS} sin converger; {motivo}"),
        actor: actor()?,
        en: Sistema.ahora(),
    };
    registrar(root, &evento, "rework")
}

/// El efecto de un retorno ya registrado: `Devuelto{review | supervisor |
/// conflict}` o un `GateTerminado` en rojo (rojo de merge). Ronda 1–2
/// relanza el pedido como intento nuevo y lo encola; la tercera escala. Un
/// rojo de merge con todas sus fases rojas en `[retoque] fases` corre el
/// retoque mecánico y reentrega, sin lanzar dev. Un retorno sin causa o un
/// rojo heredado de main no entran.
pub fn tras_devuelto(root: &Path, pedido: &str) -> Result<Obra, String> {
    let exe = std::env::current_exe().map_err(|e| format!("sin binario actual: {e}"))?;
    tras_devuelto_con(root, pedido, &exe)
}

/// [`tras_devuelto`] with the binary the re-delivery of a retouch runs:
/// production passes the running `relay`, a test passes a double.
pub fn tras_devuelto_con(root: &Path, pedido: &str, exe: &Path) -> Result<Obra, String> {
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
    let Some(retorno) = retorno(root, pedido)? else {
        return Ok(Obra::Ignorado);
    };
    let ronda = ronda(root, pedido)?;
    let fallos = actual
        .as_ref()
        .map_or(0, relay_core::estado::Pedido::fallos);
    if ronda >= TOPE_RONDAS || fallos >= relay_core::transicion::TOPE_FALLOS {
        escalar(root, &pid, ronda, &retorno.motivo())?;
        return Ok(Obra::Escalado);
    }
    let d = datos(root, pedido)?;
    if let Retorno::MergeRed(r) = &retorno {
        let fases = retoque::read_phases(&d.project)?;
        if !r.fases.is_empty() && r.fases.iter().all(|f| fases.contains(f)) {
            return retocar(root, pedido, exe);
        }
    }
    relanzar(root, pedido, &pid, &d, &retorno, ronda)
}

/// Rojo solo mecánico: corre el retoque en el worktree, commitea el arreglo y
/// reentrega el head nuevo por el comando propio del pedido. No lanza dev.
fn retocar(root: &Path, pedido: &str, exe: &Path) -> Result<Obra, String> {
    let v = retoque::aplicar(root, pedido, &GitCli)?;
    let commit = texto(&v, "commit").to_string();
    let dir = v
        .get("directory")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .ok_or_else(|| "el retoque no dejó worktree".to_string())?;
    let entregado = retoque::entregar_con(exe, root, pedido, &commit, &dir);
    Ok(Obra::Retocado { commit, entregado })
}

/// The common relaunch: `Reintentado` on the same order plus its queued
/// launch, with the rework prompt.
fn relanzar(
    root: &Path,
    pedido: &str,
    pid: &PedidoId,
    d: &Datos,
    retorno: &Retorno,
    ronda: usize,
) -> Result<Obra, String> {
    let intento_txt = d.intento.clone();
    // The prompt first: a write that fails leaves the order untouched, never
    // an `Encolado` ghost without its launch.
    let prompt = escribir_prompt(root, pedido, ronda, d, retorno)?;
    let evento = Evento::Reintentado {
        pedido: pid.clone(),
        intento: IntentoId::nuevo(intento_txt.clone()).map_err(|e| e.to_string())?,
        base: Sha::nuevo(d.base.clone()).map_err(|e| e.to_string())?,
        actor: actor()?,
        en: Sistema.ahora(),
    };
    registrar(root, &evento, "rework")?;
    let prompt_txt = prompt.to_string_lossy().to_string();
    let project_txt = d.project.to_string_lossy().to_string();
    let q = crate::lanzador::encolar::Pedido {
        root,
        pm: Some(d.pm.as_str()).filter(|p| !p.is_empty()),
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
                en: Sistema.ahora(),
                causa: None,
            };
            let _ = registrar(root, &caido, "rework");
            let escalado = Evento::Escalated {
                pedido: pid.clone(),
                class: EscalationClass::UnclassifiedFailure,
                detail: motivo.clone(),
                actor: actor()?,
                en: Sistema.ahora(),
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
    fn el_pm_del_rework_sale_del_buzon_del_rol_y_nunca_del_nombre_del_rol() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
        std::fs::create_dir_all(root.join(".agent-relay")).expect("config dir");
        std::fs::write(
            root.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"claude\"\n",
        )
        .expect("config");
        let pedido = "T-1--PM-x--1";
        std::fs::write(
            root.join(".lanzar/log"),
            format!(
                "{}\n",
                serde_json::json!({
                    "id": pedido, "ticket": "T-1",
                    "project": root.to_string_lossy(),
                })
            ),
        )
        .expect("launch log");
        std::fs::write(
            root.join(".lanzar").join(format!("{pedido}.delivery")),
            serde_json::json!({"base": "a".repeat(40)}).to_string(),
        )
        .expect("receipt");
        let d = datos(root, pedido).expect("datos");
        assert_eq!(
            d.pm, "claude",
            "the po role resolves to its mailbox, never to its name"
        );
    }

    /// Without `[roles.po]` the resolver still answers the historic `PO`, and
    /// the rework takes that mailbox: the fallback is not left untested.
    #[test]
    fn sin_config_el_pm_del_rework_cae_al_po_historico() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
        let pedido = "T-2--PM-x--1";
        std::fs::write(
            root.join(".lanzar/log"),
            format!(
                "{}\n",
                serde_json::json!({
                    "id": pedido, "ticket": "T-2",
                    "project": root.to_string_lossy(),
                })
            ),
        )
        .expect("launch log");
        std::fs::write(
            root.join(".lanzar").join(format!("{pedido}.delivery")),
            serde_json::json!({"base": "b".repeat(40)}).to_string(),
        )
        .expect("receipt");
        let d = datos(root, pedido).expect("datos");
        assert_eq!(d.pm, "PO", "no [roles.po]: the historic PO mailbox");
    }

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
