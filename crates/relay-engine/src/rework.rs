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
//! The round count is derived from the events (never a new field): every
//! `Devuelto` except a conflict return, plus each merge-gate red. A
//! conflict return has its own cap: the third clash with main escalates
//! instead of relaunching. El intento
//! nuevo hereda el pedido: `Reintentado` fija su base (I1) y el lanzamiento
//! entra a la cola de siempre con el mismo id, así que el cupo de máquina lo
//! decide el tick del lanzador y un pedido sin cupo espera encolado, sin
//! perderse. El prompt suma las devoluciones previas del ticket
//! (`devolucion::previas`), los hallazgos `blocking` del último `Revisado`
//! por lente y el motivo del supervisor.

use relay_core::entorno::{Reloj, Sistema};
use relay_core::estado::EscalationClass;
use relay_core::evento::{Actor, Evento, ReturnCause};
use relay_core::ids::{IntentoId, NumeroPr, PedidoId, Sha};
use relay_core::json::texto;
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use relay_engine_base::lanzador::prompt::{armar, Contexto, Devolucion};
use relay_engine_base::lanzador::tick::qdir;
use relay_engine_base::retoque;

/// Rondas antes de escalar: la tercera vuelta ya no relanza.
pub const TOPE_RONDAS: usize = 3;
/// Actor de los hechos que escribe el motor.
const ACTOR: &str = "motor";

/// What a merge-red re-queue needs from the order: the same head back
/// through the one merge point. The queue lives in
/// `relay_engine_entrega::merge_encolar`, which this crate cannot depend
/// on, so the caller supplies the effect (see [`reaccionar_al_rojo_con`]).
/// The re-queue effect [`reaccionar_al_rojo_con`] needs from its caller.
pub type ReencolarFn = dyn Fn(&Path, &str, &Reencolo, &Path) -> Result<String, String>;

pub struct Reencolo {
    pub project: PathBuf,
    pub ticket: String,
    pub pm: String,
    pub pr: u64,
    pub head: String,
}

/// What the motor did with a return.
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
    /// Tercera ronda sin converger: el pedido queda para el supervisor.
    Escalado,
}

/// What the motor did with a gate red: the rework every return gets, or one
/// of the two answers only a red has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reaccion {
    Rework(Obra),
    /// Mechanical red only: the retouch left a new head and delivered it.
    Retocado {
        commit: String,
        /// Exit code of the re-delivery command (`0` = delivered).
        entregado: i32,
    },
    /// Foreign or base red: the same head went back to the merge queue.
    Reencolado {
        gate: String,
    },
}

/// A pending return: already answered, or due a new attempt.
enum Paso {
    Hecho(Obra),
    Relanzar(Box<Relanzamiento>),
}

struct Relanzamiento {
    pid: PedidoId,
    datos: Datos,
    retorno: Retorno,
    ronda: usize,
    extra: bool,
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
    head: String,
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

/// The round: how many turns the order has taken. One turn is each recorded
/// `Devuelto` or each red verdict of the merge gate (which returns without
/// writing a `Devuelto` of its own): both share the same cap. A `Devuelto`
/// with cause `Conflict` is not a turn: a text clash with main is not the
/// dev's defect, and the clashes have their own cap ([`choques`]). Every
/// other cause, a return without cause and the gate reds count as before.
pub fn ronda(root: &Path, pedido: &str) -> Result<usize, String> {
    let cuenta = devoluciones(root, pedido)?
        .iter()
        .filter(|d| d.causa != Some(ReturnCause::Conflict))
        .count();
    Ok(cuenta + rojos_de_merge(root, pedido)?)
}

/// Text clashes with main of the order, counted from its `Devuelto` events
/// with cause `Conflict` — no new state. The third clash escalates instead
/// of relaunching, on the same path as the round cap.
fn choques(root: &Path, pedido: &str) -> Result<usize, String> {
    Ok(devoluciones(root, pedido)?
        .iter()
        .filter(|d| d.causa == Some(ReturnCause::Conflict))
        .count())
}

/// Whether the pending return answers an escalation: the newest `Devuelto`
/// is a supervisor return and, walking back from it, the first of
/// `Escalated` / `Devuelto` / `Reintentado` is `Escalated`. Every other
/// type is skipped: a late lens verdict (`Revisado`, `RevisionCaida`,
/// `RoundDecided`) can land between the escalation and the return.
/// Deduced from the order's events alone, never from a parameter or a saved
/// state, so exactly one extra round follows each answered escalation.
fn answers_an_escalation(root: &Path, pedido: &str, retorno: &Retorno) -> Result<bool, String> {
    if !matches!(retorno, Retorno::Supervisor(_)) {
        return Ok(false);
    }
    let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let tipos = relay_log::consultas::tipos_de_eventos(&base, pedido).map_err(|e| e.to_string())?;
    let Some(p) = tipos.iter().rposition(|t| t == "Devuelto") else {
        return Ok(false);
    };
    for tipo in tipos[..p].iter().rev() {
        match tipo.as_str() {
            "Escalated" => return Ok(true),
            "Devuelto" | "Reintentado" => return Ok(false),
            _ => {}
        }
    }
    Ok(false)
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
                head: texto(&c, "head").to_string(),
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

/// Los hallazgos `blocking` de una lente leídos del archivo de veredicto
/// que la ronda escribió (`REV-<pedido>--<head12>--<lente>.json`, por el
/// lector único de `revisores`): la lente ya dio `archivo:línea` y
/// evidencia ahí, así que el rework los lleva aunque la devolución que
/// disparó la vuelta sea un texto libre del supervisor. `None` cuando el
/// archivo no está o no trae ningún `blocking` de esa lente.
fn hallazgos_del_archivo(root: &Path, pedido: &str, r: &UltimoRevisado) -> Option<Vec<Hallazgo>> {
    let v = crate::revisores::veredicto_de(&crate::revisores::dir(root), pedido, &r.head, &r.lente)
        .ok()?;
    let hallazgos: Vec<Hallazgo> = v
        .hallazgos
        .iter()
        .filter(|h| h.blocking)
        .map(|h| Hallazgo {
            lente: r.lente.clone(),
            ubicacion: h.location(),
            evidencia: h.evidence.clone(),
        })
        .collect();
    (!hallazgos.is_empty()).then_some(hallazgos)
}

/// Los hallazgos `blocking` del último `Revisado` por lente, con
/// `archivo:línea` y evidencia: primero el archivo de veredicto de la lente
/// sobre el head devuelto; solo sin archivo, el detalle parseado del
/// `motivo` de las devoluciones (el evento `Revisado` no lo guarda).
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
        if let Some(lista) = hallazgos_del_archivo(root, pedido, r) {
            salida.extend(lista);
            continue;
        }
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
    /// PR registrada del pedido, cuando el recibo la trae.
    pr: Option<u64>,
    /// PR del propio PO (`pedido_propio`): sin dev al que volver.
    propio: bool,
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

/// Whether a receipt marks the order as the PO's own: the boolean `propio`
/// or the mailbox text written today (`"PO"`). `false`, `0`, null and empty
/// text are not own (they used to read as own).
pub fn propio_de(recibo: Option<&Value>) -> bool {
    match recibo.and_then(|v| v.get("propio")) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.trim().is_empty(),
        _ => false,
    }
}

fn datos(root: &Path, pedido: &str) -> Result<Datos, String> {
    let entrada = relay_log::launches_at(root)
        .into_iter()
        .find(|e| e.get("id").and_then(Value::as_str) == Some(pedido))
        .unwrap_or(Value::Null);
    let recibo = relay_engine_base::receipt_base::show(root, pedido);
    let r = recibo.as_ref();
    let ticket = campo(Some(&entrada), "ticket")
        .or_else(|| campo(r, "ticket"))
        .ok_or_else(|| format!("{pedido}: sin ticket para armar el rework"))?;
    // A request with no `pm` field of its own (the field stays as
    // historical data, never minted again) belongs to the supervisor:
    // its rework is asked for by the resolved PO mailbox, never by a
    // role name, which has no registered session and refused every such
    // rework (Caido falso, RETIRO-PMS-CODIGO).
    let pm = campo(Some(&entrada), "pm")
        .or_else(|| campo(r, "pm"))
        .unwrap_or_else(|| relay_config::rutas::po_de_en(root));
    let project = campo(Some(&entrada), "project")
        .or_else(|| campo(r, "project"))
        .ok_or_else(|| format!("{pedido}: sin proyecto para armar el rework"))?;
    let rama = campo(r, "branch")
        .or_else(|| campo(Some(&entrada), "branch"))
        .unwrap_or_else(|| format!("dev/{pedido}"));
    let pr = relay_log::registered_pr_at(root, pedido)
        .map_err(|e| e.to_string())?
        .pr
        .map(NumeroPr::get)
        .or_else(|| entrada.get("pr").and_then(Value::as_u64));
    let propio = propio_de(r);
    Ok(Datos {
        ticket,
        pm,
        base: base_sha(Path::new(&project), r)?,
        project: PathBuf::from(project),
        rama,
        intento: siguiente_intento(root, pedido)?,
        pr,
        propio,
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
    /// Path of the gate log the run left, when it named one.
    log_ruta: String,
    /// The red was inherited from main (`rojo-base`): not the PR's.
    heredado: bool,
    /// The red came from the delivery gate (`entrega`), not the merge
    /// gate: the same reaction, without the same-head re-queue dictamen.
    entrega: bool,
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
            Self::MergeRed(r) if r.entrega => {
                format!("rojo del gate de entrega sobre {}: {}", r.head, r.detalle)
            }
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
/// rework. A merge red is only one of the reaction's inputs: the pure
/// dictamen ([`relay_engine_servicio::reencolar::decidir`]) chooses between re-queueing the
/// head and reworking it.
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
            // The delivery gate records its red as this `Devuelto`, with no
            // `GateTerminado`. A merge gate only runs after a green
            // delivery, so a red last delivery is the pending return, and
            // the last `GateTerminado` is then an earlier round's.
            match rojo_entrega(root, pedido)? {
                Some(entrega) => Some(Retorno::MergeRed(entrega)),
                None => {
                    match relay_log::ultimo_gate_terminado(&base, pedido)
                        .map_err(|e| e.to_string())?
                    {
                        Some((head, false)) => rojo(root, &head)?.map(Retorno::MergeRed),
                        _ => None,
                    }
                }
            }
        }
        None => None,
    })
}

/// The last merge row of `head`, read as the red the gate left: red phases
/// from the run log, failed tests, detail, bounded log tail and F.
///
/// `None` only when the row is missing. An inherited red (`rojo-base`) comes
/// with `heredado`: the reaction decides on it, the rework of a dev never
/// takes it (an order is not sent to a dev for main's own red). The row and
/// the book match come from the one red reader
/// ([`relay_engine_servicio::reencolar::rojo_de`]).
fn rojo(root: &Path, head: &str) -> Result<Option<Rojo>, String> {
    let gestion = root.parent().unwrap_or(root);
    let Some(leido) = relay_engine_servicio::reencolar::rojo_de(gestion, head) else {
        return Ok(None);
    };
    Ok(Some(rojo_desde(leido, head)))
}

/// The delivery gate's red of `pedido`, read as the same [`Rojo`] the
/// merge red builds: red phases from its log, failed tests, detail,
/// bounded log tail and log path.
fn rojo_entrega(root: &Path, pedido: &str) -> Result<Option<Rojo>, String> {
    let gestion = root.parent().unwrap_or(root);
    let Some(leido) = relay_engine_servicio::reencolar::rojo_entrega(gestion, pedido) else {
        return Ok(None);
    };
    let head = leido
        .fila
        .sha
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| leido.fila.head.clone())
        .unwrap_or_default();
    Ok(Some(rojo_desde(leido, &head)))
}

/// One located red row (either gate lane) as the [`Rojo`] the rework
/// prompt and the mechanical-retouch check consume.
fn rojo_desde(leido: relay_engine_servicio::reencolar::RojoLeido, head: &str) -> Rojo {
    let log_ruta = leido
        .juez
        .as_ref()
        .and_then(|r| r.get("log"))
        .or_else(|| leido.fila.resto.get("log"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let log_completo = (!log_ruta.is_empty())
        .then(|| std::fs::read_to_string(&log_ruta).ok())
        .flatten()
        .unwrap_or_default();
    let fases = fases_rojas(&log_completo, &leido.detalle);
    Rojo {
        head: head.to_string(),
        fusion: leido.fusion.unwrap_or_default(),
        fases,
        fallos: leido.fallos,
        detalle: leido.detalle,
        log: cola_del_log(&log_completo),
        log_ruta,
        heredado: leido.heredado,
        entrega: leido.entrega,
    }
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
    extra: bool,
) -> Result<PathBuf, String> {
    let vuelta = match retorno {
        Retorno::Review(_) => "volvió de revisión",
        Retorno::Supervisor(_) => "volvió del supervisor",
        Retorno::MergeRed(r) if r.entrega => "volvió del gate de entrega",
        Retorno::MergeRed(_) => "volvió del gate de merge",
        Retorno::Conflict(_) => "no pudo fusionarse con origin/main",
    };
    // A round past the cap is the supervisor's extra round: the prompt never
    // says "ronda 4 de 3".
    let segmento = if extra {
        "(vuelta extra pedida por el supervisor)".to_string()
    } else {
        format!("(ronda {ronda} de {TOPE_RONDAS})")
    };
    let mut crudo = format!(
        "TO: dev-{}\n\n\
         Sesión nueva de rework, un solo encargo. El pedido {pedido} {vuelta} \
         {segmento}: corrige lo que sigue y vuelve a entregar.\n",
        d.ticket
    );
    let propias = devoluciones(root, pedido)?;
    if !propias.is_empty() {
        crudo.push_str("\n## Devoluciones de este pedido\n");
        // Headings carry the new round count: a clash with main is listed
        // as such and takes no round number.
        let mut n_ronda = 0;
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
            let titulo = if dev.causa == Some(ReturnCause::Conflict) {
                "choque con main".to_string()
            } else {
                n_ronda += 1;
                format!("ronda {n_ronda}")
            };
            crudo.push_str(&format!(
                "\n### {titulo} — {} el {} ({causa}){actual}\nMotivo literal:\n{}\n",
                dev.actor, dev.fecha, dev.motivo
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
            if r.entrega {
                crudo.push_str(&format!(
                    "\n## Rojo del gate de entrega\nEl gate juzgó el head {}.\n",
                    r.head
                ));
            } else {
                crudo.push_str(&format!(
                    "\n## Rojo del gate de merge\nEl gate juzgó el head {} sobre F {}.\n",
                    r.head, r.fusion
                ));
            }
            if !r.fases.is_empty() {
                crudo.push_str(&format!("Fases rojas: {}\n", r.fases.join(", ")));
            }
            if !r.fallos.is_empty() {
                crudo.push_str(&format!("Tests fallidos: {}\n", r.fallos.join(", ")));
            }
            if !r.detalle.is_empty() {
                crudo.push_str(&format!("Detalle: {}\n", r.detalle));
            }
            if !r.log_ruta.is_empty() {
                crudo.push_str(&format!("Ruta del log del gate: {}\n", r.log_ruta));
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
    let (directorio, _) = relay_engine_base::lanzamiento::ubicacion(&d.project, pedido);
    let helper = format!("{} dev_worktree", crate::lanzador::real::relay_para());
    let previas = relay_engine_base::lanzador::devolucion::previas(root, &d.ticket, Some(pedido));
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
    // A rework's report already exists, filled by the previous delivery:
    // name it (via `report_of`, its single path owner) so the prompt
    // orders updating what changed instead of writing from scratch.
    let reporte = crate::delivery_check::report_of(gestion, &d.ticket)
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string());
    // ENCARGO-PIDE-MAPAS: a relaunched encargo asks for the maps too,
    // with the project's `[entrega.mapas]` commands.
    let config = relay_config::leer(&d.project).ok();
    let mapas = config
        .as_ref()
        .and_then(|c| c.entrega.as_ref())
        .and_then(|e| e.mapas.as_ref());
    // DICE-RESULTADO: a correction encargo carries the same literal
    // epic results, read now from the epic's `## Resultados`.
    let resultados_epica = crate::launch_check::resultados_para_prompt(gestion, &d.ticket);
    // DUDAS-ANTES-DE-ENTREGAR: a correction launch asks for the doubts
    // too, from the same `[entrega] dudas` key (absent reads as `0`).
    let dudas = config
        .as_ref()
        .and_then(|c| c.entrega.as_ref())
        .map_or(0, relay_config::proyecto::EntregaCfg::dudas_efectivas);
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
            area: None,
            puntos: None,
            resultados: resultados_epica.as_deref(),
            maqueta: crate::launch_check::maqueta_aprobada(gestion, &d.ticket).as_deref(),
            solo_lectura: None,
            report_path: reporte.as_deref(),
            report_is_filled: true,
            mapas,
            dudas,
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
    relay_log::registrar(&mut base, evento, relay_log::Origen::numerado(origen), None)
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
/// rojo de merge pasa primero por el dictamen único
/// ([`relay_engine_servicio::reencolar::decidir`]): si la corrida no juzgó, main avanzó o el rojo es de base,
/// el mismo head vuelve a la cola; si es del código, sigue el rework (con
/// retoque mecánico cuando todas sus fases rojas están en `[retoque]
/// fases`, [`reaccionar_al_rojo_con`]). Un retorno sin causa o un rojo heredado de main no entran. A
/// conflict return spends no round; the third clash with main of the order
/// escalates on this same path, naming the clashes with main. A
/// supervisor return that answers an escalation relaunches one extra round
/// past the cap ([`answers_an_escalation`]); the failure circuit
/// (`TOPE_FALLOS`) is never bypassed.
pub fn tras_devuelto(root: &Path, pedido: &str) -> Result<Obra, String> {
    match paso(root, pedido)? {
        Paso::Hecho(obra) => Ok(obra),
        Paso::Relanzar(r) => relanzar(root, pedido, &r),
    }
}

/// What a pending return needs, decided without writing anything: the
/// pure reading of [`paso`], shared with [`devuelto_con_rework_en_camino`]
/// so the launch never invents a second answer for the same return.
enum Destino {
    /// Nothing to do: not a return, no cause, main's own red, an own PR.
    Ignorado,
    /// Already parked for the supervisor.
    YaEscalado,
    /// Past the caps: [`paso`] escalates it.
    Escalar {
        pid: PedidoId,
        ronda: usize,
        motivo: String,
    },
    /// A new attempt is due.
    Relanzar(Box<Relanzamiento>),
}

/// Whether the order's `Devuelto` is on its way to a new attempt (or to
/// the escalation that parks it): the motor will move it, so its ticket
/// is not free while the rework is armed. A return nobody relaunches —
/// no cause, main's own red, an own PR, or one without the data to arm
/// it — answers `false` and never holds the ticket.
#[must_use]
pub fn devuelto_con_rework_en_camino(root: &Path, pedido: &str) -> bool {
    matches!(
        destino(root, pedido),
        Ok(Destino::Relanzar(_) | Destino::Escalar { .. })
    )
}

/// Reads the pending return and answers what needs no new attempt: nothing
/// to do, or the escalation past the caps.
fn paso(root: &Path, pedido: &str) -> Result<Paso, String> {
    match destino(root, pedido)? {
        Destino::Ignorado => Ok(Paso::Hecho(Obra::Ignorado)),
        Destino::YaEscalado => Ok(Paso::Hecho(Obra::Escalado)),
        Destino::Escalar { pid, ronda, motivo } => {
            escalar(root, &pid, ronda, &motivo)?;
            Ok(Paso::Hecho(Obra::Escalado))
        }
        Destino::Relanzar(r) => Ok(Paso::Relanzar(r)),
    }
}

/// The decision of [`paso`] without its write: an order past the caps
/// comes back [`Destino::Escalar`] and only [`paso`] registers it.
fn destino(root: &Path, pedido: &str) -> Result<Destino, String> {
    let pid = PedidoId::nuevo(pedido).map_err(|e| e.to_string())?;
    let actual = {
        let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
        relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?
    };
    match actual.as_ref().map(relay_core::estado::Pedido::estado) {
        Some(relay_core::estado::Estado::Devuelto) => {}
        Some(relay_core::estado::Estado::Escalated { .. }) => return Ok(Destino::YaEscalado),
        _ => return Ok(Destino::Ignorado),
    }
    let Some(retorno) = retorno(root, pedido)? else {
        return Ok(Destino::Ignorado);
    };
    // Main's own red never reaches the dev: the one reaction may re-queue
    // it, this rework does not relaunch for it.
    if let Retorno::MergeRed(r) = &retorno {
        if r.heredado {
            return Ok(Destino::Ignorado);
        }
    }
    let ronda = ronda(root, pedido)?;
    let choques = choques(root, pedido)?;
    let fallos = actual
        .as_ref()
        .map_or(0, relay_core::estado::Pedido::fallos);
    // A clash with main spends no round (see [`ronda`]): the clashes have
    // their own cap, counted from the events with no new state, and the
    // third one escalates on this same path.
    let tercer_choque = matches!(retorno, Retorno::Conflict(_)) && choques >= TOPE_RONDAS;
    // A supervisor return answering an escalation earns one extra round past
    // the cap; the next return or red escalates again, and the failure
    // circuit is checked before the bypass so it is never skipped.
    let extra = ronda >= TOPE_RONDAS && answers_an_escalation(root, pedido, &retorno)?;
    if fallos >= relay_core::transicion::TOPE_FALLOS
        || (ronda >= TOPE_RONDAS && !extra)
        || tercer_choque
    {
        let motivo = if tercer_choque {
            format!(
                "fueron choques con main ({choques} conflictos de texto con origin/main); {}",
                retorno.motivo()
            )
        } else {
            retorno.motivo()
        };
        return Ok(Destino::Escalar { pid, ronda, motivo });
    }
    let d = datos(root, pedido)?;
    if d.propio {
        // An own PR (the PO's) has no dev to relaunch: its next attempt is
        // created when the head changes (`pedido_propio`), so the return is
        // recorded and nothing is re-launched here.
        return Ok(Destino::Ignorado);
    }
    Ok(Destino::Relanzar(Box::new(Relanzamiento {
        pid,
        datos: d,
        retorno,
        ronda,
        extra,
    })))
}

/// The one reaction to a gate red: reads the pending return, asks the pure
/// dictamen once and executes its output. `Reencolar` queues the same head;
/// `Rework` retouches a red that is only mechanical (every red phase is in
/// `[retoque] fases`) and otherwise relaunches like [`tras_devuelto`]; `Nada`
/// does nothing.
/// A delivery-gate red (`entrega`) takes the same reaction minus the
/// dictamen: no PR fusion exists to re-queue, so the dev answers directly.
///
/// The gate red is its production entry. It is separate from
/// [`tras_devuelto`] so the review step's static path never reaches the
/// merge queue (`mcview.toml` lock: reviewing records the verdict, it does
/// not enqueue the merge).
pub fn reaccionar_al_rojo(
    root: &Path,
    pedido: &str,
    reencolar: &ReencolarFn,
) -> Result<Reaccion, String> {
    let exe = relay_core::entorno::exe_actual().ok_or_else(|| "sin binario actual".to_string())?;
    reaccionar_al_rojo_con(root, pedido, &exe, reencolar)
}

/// [`reaccionar_al_rojo`] with the binary the re-queue wakes the drainer with
/// and the re-delivery of a retouch runs.
pub fn reaccionar_al_rojo_con(
    root: &Path,
    pedido: &str,
    exe: &Path,
    reencolar: &ReencolarFn,
) -> Result<Reaccion, String> {
    let pid = PedidoId::nuevo(pedido).map_err(|e| e.to_string())?;
    let actual = {
        let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
        relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?
    };
    match actual.as_ref().map(relay_core::estado::Pedido::estado) {
        Some(relay_core::estado::Estado::Devuelto) => {}
        Some(relay_core::estado::Estado::Escalated { .. }) => {
            return Ok(Reaccion::Rework(Obra::Escalado))
        }
        _ => return Ok(Reaccion::Rework(Obra::Ignorado)),
    }
    let Some(Retorno::MergeRed(r)) = retorno(root, pedido)? else {
        return Ok(Reaccion::Rework(Obra::Ignorado));
    };
    let d = datos(root, pedido)?;
    // A delivery-gate red is the delivered tree's own red: there is no
    // PR fusion to re-queue, so the same-head dictamen never sees it and
    // the rework below answers it directly.
    if !r.entrega {
        if let Some(pr) = d.pr {
            let gestion = root.parent().unwrap_or(root);
            let criterio = relay_engine_servicio::reencolar::Criterio {
                root,
                gestion,
                pedido,
                head: &r.head,
                pm: Some(d.pm.as_str()),
                // The motor acts without a mailbox identity; the actor check
                // is the manual `mergear` guard's, not the reaction's.
                actor: None,
            };
            match relay_engine_servicio::reencolar::decidir(
                &relay_engine_servicio::reencolar::hechos(&criterio)?,
            ) {
                relay_engine_servicio::reencolar::Decision::Reencolar => {
                    let juntos = Reencolo {
                        project: d.project.clone(),
                        ticket: d.ticket.clone(),
                        pm: d.pm.clone(),
                        pr,
                        head: r.head.clone(),
                    };
                    match reencolar(root, pedido, &juntos, exe) {
                        Ok(gate) => return Ok(Reaccion::Reencolado { gate }),
                        // The queue refused the same head (no approval in force,
                        // precheck): the red still needs an answer, so the dev
                        // takes it instead of leaving the order parked.
                        Err(e) => eprintln!("rework: el reencolado no procede ({e}); va al dev"),
                    }
                }
                relay_engine_servicio::reencolar::Decision::Rework => {}
                relay_engine_servicio::reencolar::Decision::Nada(_) => {
                    return Ok(Reaccion::Rework(Obra::Ignorado))
                }
            }
        }
    }
    match paso(root, pedido)? {
        Paso::Hecho(obra) => Ok(Reaccion::Rework(obra)),
        Paso::Relanzar(p) => {
            if let Retorno::MergeRed(r) = &p.retorno {
                let fases = retoque::read_phases(&p.datos.project)?;
                if !r.fases.is_empty() && r.fases.iter().all(|f| fases.contains(f)) {
                    return retocar(root, pedido, exe);
                }
            }
            relanzar(root, pedido, &p).map(Reaccion::Rework)
        }
    }
}

/// Rojo solo mecánico: corre el retoque en el worktree, commitea el arreglo y
/// reentrega el head nuevo por el comando propio del pedido. No lanza dev.
fn retocar(root: &Path, pedido: &str, exe: &Path) -> Result<Reaccion, String> {
    let v = retoque::aplicar(root, pedido, &GitCli)?;
    let commit = texto(&v, "commit").to_string();
    let dir = v
        .get("directory")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .ok_or_else(|| "el retoque no dejó worktree".to_string())?;
    let entregado = retoque::entregar_con(exe, root, pedido, &commit, &dir);
    Ok(Reaccion::Retocado { commit, entregado })
}

/// The common relaunch: `Reintentado` on the same order plus its queued
/// launch, with the rework prompt.
fn relanzar(root: &Path, pedido: &str, r: &Relanzamiento) -> Result<Obra, String> {
    let Relanzamiento {
        pid,
        datos: d,
        retorno,
        ronda,
        extra,
    } = r;
    let intento_txt = d.intento.clone();
    // The prompt first: a write that fails leaves the order untouched, never
    // an `Encolado` ghost without its launch.
    let prompt = escribir_prompt(root, pedido, *ronda, d, retorno, *extra)?;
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

    /// ENCARGO-PIDE-MAPAS: a relaunched (rework) encargo asks for the
    /// maps once too, with the project's own `[entrega.mapas]`
    /// commands (invented here, so no tool name can be hardcoded).
    #[test]
    fn el_prompt_de_rework_pide_el_mapa_con_los_comandos_del_proyecto() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("inbox");
        let project = dir.path().join("app");
        std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
        std::fs::create_dir_all(project.join(".agent-relay")).expect("config dir");
        std::fs::write(
            project.join(".agent-relay/proyecto.toml"),
            "[entrega.mapas]\n\
             orientar = [\"herramienta-sintetica --orientar\"]\n\
             diff = [\"herramienta-sintetica --diff main\"]\n",
        )
        .expect("config");
        let d = Datos {
            ticket: "T-1".into(),
            pm: "PM-x".into(),
            project,
            rama: "dev/T-1".into(),
            base: "a".repeat(40),
            intento: "I-2".into(),
            pr: None,
            propio: false,
        };
        let retorno = Retorno::Supervisor(Devuelto {
            motivo: "motivo de prueba".into(),
            actor: "PO".into(),
            fecha: "2026-12-23T00:00:00+00:00".into(),
            causa: Some(ReturnCause::Supervisor),
        });
        let ruta = escribir_prompt(&root, "T-1--PM-x--1", 1, &d, &retorno, false).expect("prompt");
        let texto = std::fs::read_to_string(&ruta).expect("prompt reads");
        assert_eq!(
            texto
                .matches("herramienta-sintetica --orientar <archivo>")
                .count(),
            1,
            "{texto}"
        );
        assert_eq!(
            texto.matches("herramienta-sintetica --diff main").count(),
            1,
            "{texto}"
        );
        assert!(texto.contains("solo de texto"), "{texto}");
        assert!(texto.contains("nadie pide pegar las salidas"), "{texto}");
    }

    /// DUDAS-ANTES-DE-ENTREGAR: a correction (rework) prompt carries
    /// the doubt instruction once too, from `[entrega] dudas`.
    #[test]
    fn el_prompt_de_rework_pide_anotar_y_probar_las_dudas_una_sola_vez() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("inbox");
        let project = dir.path().join("app");
        std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
        std::fs::create_dir_all(project.join(".agent-relay")).expect("config dir");
        std::fs::write(
            project.join(".agent-relay/proyecto.toml"),
            "[entrega]\ndudas = 3\n",
        )
        .expect("config");
        let d = Datos {
            ticket: "T-1".into(),
            pm: "PM-x".into(),
            project,
            rama: "dev/T-1".into(),
            base: "a".repeat(40),
            intento: "I-2".into(),
            pr: None,
            propio: false,
        };
        let retorno = Retorno::Supervisor(Devuelto {
            motivo: "motivo de prueba".into(),
            actor: "PO".into(),
            fecha: "2026-12-23T00:00:00+00:00".into(),
            causa: Some(ReturnCause::Supervisor),
        });
        let ruta = escribir_prompt(&root, "T-1--PM-x--1", 1, &d, &retorno, false).expect("prompt");
        let texto = std::fs::read_to_string(&ruta).expect("prompt reads");
        assert_eq!(
            texto.matches("hasta 3 situaciones concretas").count(),
            1,
            "{texto}"
        );
        assert!(texto.contains("`## Dudas`"), "{texto}");
        assert!(texto.contains("no se reprodujo"), "{texto}");
    }

    /// DICE-RESULTADO: a correction (rework/dev­olución) encargo also
    /// carries the literal epic results the ticket declares.
    #[test]
    fn el_prompt_de_rework_trae_los_resultados_de_la_epica() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("inbox");
        let project = dir.path().join("app");
        let gestion = dir.path();
        let epica = gestion.join("epic-sintetica");
        std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
        std::fs::create_dir_all(epica.join("tickets")).expect("tickets");
        std::fs::write(
            epica.join("EPIC.md"),
            "# Épica sintética\n\n## Resultados\n\n\
             | Id | Resultado | Estado | Evidencia |\n\
             |---|---|---|---|\n\
             | SINT-R1 | Condición sintética del rework | no cumple | — |\n",
        )
        .expect("epic");
        std::fs::write(
            epica.join("tickets/T-1.md"),
            "# T-1\n\n**Aporta a:** SINT-R1\n",
        )
        .expect("ticket");
        let d = Datos {
            ticket: "T-1".into(),
            pm: "PM-x".into(),
            project,
            rama: "dev/T-1".into(),
            base: "a".repeat(40),
            intento: "I-2".into(),
            pr: None,
            propio: false,
        };
        let retorno = Retorno::Supervisor(Devuelto {
            motivo: "motivo de prueba".into(),
            actor: "PO".into(),
            fecha: "2026-12-23T00:00:00+00:00".into(),
            causa: Some(ReturnCause::Supervisor),
        });
        let ruta = escribir_prompt(&root, "T-1--PM-x--1", 1, &d, &retorno, false).expect("prompt");
        let texto = std::fs::read_to_string(&ruta).expect("prompt reads");
        assert!(
            texto.contains("## Resultados de la épica que cubre este ticket"),
            "{texto}"
        );
        assert!(
            texto.contains("- SINT-R1: Condición sintética del rework"),
            "{texto}"
        );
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

    /// The lens's verdict file carries the blocking finding (`x.rs:10` +
    /// evidence) even though the return that triggered the rework is free
    /// text; without the file there is nothing to read (`None`), so the
    /// caller falls back to parsing the motive.
    #[test]
    fn los_hallazgos_del_archivo_de_la_lente_llevan_ubicacion_y_evidencia() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let head = "a".repeat(40);
        let dir_rev = crate::revisores::dir(root);
        std::fs::create_dir_all(&dir_rev).expect("revisiones dir");
        let archivo = dir_rev.join(format!(
            "{}.json",
            crate::revisores::id("T-1", &head, "comportamiento")
        ));
        std::fs::write(
            &archivo,
            serde_json::json!({
                "pedido": "T-1",
                "head_revisado": head,
                "lente": "comportamiento",
                "veredicto": "devuelve",
                "hallazgos": [{
                    "archivo": "x.rs", "linea": 10,
                    "evidencia": "evidencia sintetica de la lente",
                    "severity": "blocking",
                }, {
                    "archivo": "y.rs", "linea": 3,
                    "evidencia": "hallazgo menor que no entra",
                    "severity": "minor",
                }],
            })
            .to_string(),
        )
        .expect("verdict file");
        let r = UltimoRevisado {
            lente: "comportamiento".to_string(),
            head: head.clone(),
            n_blocking: 1,
        };
        assert_eq!(
            hallazgos_del_archivo(root, "T-1", &r),
            Some(vec![Hallazgo {
                lente: "comportamiento".to_string(),
                ubicacion: "x.rs:10".to_string(),
                evidencia: "evidencia sintetica de la lente".to_string(),
            }])
        );
        // Without the file: nothing to read, the motive parse is the fallback.
        let sin_archivo = UltimoRevisado {
            lente: "inverso".to_string(),
            head,
            n_blocking: 1,
        };
        assert_eq!(hallazgos_del_archivo(root, "T-1", &sin_archivo), None);
    }

    fn base() -> relay_engine_servicio::reencolar::Hechos {
        relay_engine_servicio::reencolar::Hechos {
            origen_merge: true,
            aprobada: true,
            entrega_verde: true,
            fallos: vec!["pagos.Cobro.test_cobra".into()],
            autorizado: true,
            ..relay_engine_servicio::reencolar::Hechos::default()
        }
    }

    #[test]
    fn a_red_by_tests_goes_to_the_rework() {
        use relay_engine_servicio::reencolar::{decidir, Decision};
        assert_eq!(decidir(&base()), Decision::Rework);
    }

    #[test]
    fn sin_firma_o_al_tercer_rojo_va_al_rework() {
        use relay_engine_servicio::reencolar::{decidir, Decision, Hechos, TOPE_REENCOLADOS};
        assert_eq!(
            decidir(&Hechos {
                main_avanzo: true,
                aprobada: false,
                ..base()
            }),
            Decision::Rework
        );
        assert_eq!(
            decidir(&Hechos {
                main_avanzo: true,
                rojos: TOPE_REENCOLADOS + 1,
                ..base()
            }),
            Decision::Rework
        );
    }

    #[test]
    fn sin_resultados_o_main_nuevo_reencolan_sin_atribuir() {
        use relay_engine_servicio::reencolar::{decidir, Decision, Hechos};
        assert_eq!(
            decidir(&Hechos {
                sin_resultados: true,
                fallos: Vec::new(),
                ..base()
            }),
            Decision::Reencolar
        );
        assert_eq!(
            decidir(&Hechos {
                main_avanzo: true,
                ..base()
            }),
            Decision::Reencolar
        );
    }

    #[test]
    fn un_rojo_de_base_reencola_hasta_el_tope_y_luego_no() {
        use relay_engine_servicio::reencolar::{decidir, Decision, Hechos, TOPE_REENCOLADOS};
        let h = Hechos {
            heredado: true,
            ..base()
        };
        assert_eq!(decidir(&h), Decision::Reencolar);
        assert_eq!(
            decidir(&Hechos {
                rojos: TOPE_REENCOLADOS + 1,
                ..h
            }),
            Decision::Nada("rojo de base tras el tope de reencolados".into())
        );
    }

    #[test]
    fn sin_entrega_verde_no_reencola_ni_sin_resultados_ni_con_main_nuevo() {
        use relay_engine_servicio::reencolar::{decidir, Decision, Hechos};
        for h in [
            Hechos {
                sin_resultados: true,
                entrega_verde: false,
                ..base()
            },
            Hechos {
                main_avanzo: true,
                entrega_verde: false,
                ..base()
            },
        ] {
            assert_eq!(decidir(&h), Decision::Rework, "{h:?}");
        }
    }

    #[test]
    fn propio_solo_con_true_o_un_buzon_con_texto() {
        let propio = |p: Value| propio_de(Some(&serde_json::json!({"propio": p})));
        assert!(propio(Value::Bool(true)));
        assert!(propio(serde_json::json!("PO")));
        assert!(!propio(Value::Bool(false)));
        assert!(!propio(serde_json::json!(0)));
        assert!(!propio(Value::Null));
        assert!(!propio_de(Some(&serde_json::json!({}))));
        assert!(!propio_de(None));
    }

    #[test]
    fn una_devolucion_que_no_vino_del_merge_no_reacciona() {
        use relay_engine_servicio::reencolar::{decidir, Decision, Hechos};
        assert_eq!(
            decidir(&Hechos {
                origen_merge: false,
                ..base()
            }),
            Decision::Nada("la devolución no vino del gate de merge".into())
        );
    }

    #[test]
    fn un_tercero_no_reacciona() {
        use relay_engine_servicio::reencolar::{decidir, Decision, Hechos};
        assert_eq!(
            decidir(&Hechos {
                autorizado: false,
                ..base()
            }),
            Decision::Nada(
                "solo el dueño del pedido o el supervisor reaccionan a este rojo".into()
            )
        );
    }
}
