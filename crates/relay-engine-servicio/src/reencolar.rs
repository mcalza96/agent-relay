//! UNA-REACCION-AL-ROJO (before: MERGE-REENCOLAR-MISMO-HEAD): one reaction to
//! a merge red, one decision.
//!
//! A red `GateTerminado` has exactly one follow-up ([`relay_engine::rework::reaccionar_al_rojo`]):
//! re-queue the same head when the red is flaky or main's own, or relaunch a
//! dev when the red is the PR's. That choice is [`decidir`], a pure function
//! of [`Hechos`]; [`hechos`] reads them once and [`dictamen`] is the merge
//! guard (a manual `mergear` over a returned order only re-queues when the
//! same decision says so).
//!
//! The facts, fail-closed:
//! - the last verdict is the red gate over the current head (`origen_merge`);
//! - the head is approved ([`relay_log::aprobada_cubre`]) and its delivery is
//!   green with the selection the gate already computed over it;
//! - the red is not the PR's: no judged results (JUnit missing), main moved
//!   past the judged fusion, or every failing test is outside that selection
//!   (identity is the gate's own, never the test's name);
//! - at most [`TOPE_REENCOLADOS`] re-queues per head;
//! - the invoker (when it has identity) is the order's PM or the PO.

use relay_core::texto::corto;
use serde_json::Value;
use std::path::Path;

/// Requisitions per head before closing the way: the third red is the dev's.
pub const TOPE_REENCOLADOS: u64 = 2;

/// Facts the red reaction decides on: read once from the order's events,
/// the gate's queue and book, and git.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hechos {
    /// The last return is the red gate over the current head.
    pub origen_merge: bool,
    /// The red was inherited from main (`rojo-base`).
    pub heredado: bool,
    /// `origin/main` moved past the base of the judged fusion.
    pub main_avanzo: bool,
    /// The run left no judged results (JUnit missing, invalid or empty).
    pub sin_resultados: bool,
    /// Failed tests the run named.
    pub fallos: Vec<String>,
    /// Delivery selection over the head (`None`: no green delivery).
    pub seleccion: Option<Vec<String>>,
    /// An `Approved` covers the head.
    pub aprobada: bool,
    /// Reds already spent on this head.
    pub rojos: u64,
    /// The invoker may act: no identity, or the order's PM/PO.
    pub autorizado: bool,
}

/// What the reaction to a merge red does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Flaky or base red: queue the same head again.
    Reencolar,
    /// The PR's own red: relaunch a dev with the red as prompt.
    Rework,
    /// Nothing to react to, with the reason.
    Nada(String),
}

/// The pure dictamen: same facts, same decision, whoever asks.
#[must_use]
pub fn decidir(h: &Hechos) -> Decision {
    if !h.origen_merge {
        return Decision::Nada("la devolución no vino del gate de merge".into());
    }
    if !h.autorizado {
        return Decision::Nada("solo el PM del pedido o el PO reaccionan a este rojo".into());
    }
    if h.rojos > TOPE_REENCOLADOS {
        return if h.heredado {
            Decision::Nada("rojo de base tras el tope de reencolados".into())
        } else {
            Decision::Rework
        };
    }
    if !h.aprobada {
        // An unsigned head cannot re-enter the queue: the dev signs again.
        return Decision::Rework;
    }
    // A green delivery over the head comes before any re-queue: without it
    // there is no selection to attribute the red to, and the base refused
    // the re-queue too (`entrega_verde` was required up front).
    let Some(seleccion) = &h.seleccion else {
        return Decision::Rework;
    };
    if h.heredado {
        // Main's own red is not the PR's: the same head goes back while the
        // tope lasts.
        return Decision::Reencolar;
    }
    if h.sin_resultados || h.main_avanzo {
        return Decision::Reencolar;
    }
    if relay_gate::reencolable::solo_ajenos(seleccion, true, &h.fallos) {
        Decision::Reencolar
    } else {
        Decision::Rework
    }
}

/// What the dictamen reads: the order, its head, and who asks.
pub struct Criterio<'a> {
    pub root: &'a Path,
    pub gestion: &'a Path,
    pub pedido: &'a str,
    pub head: &'a str,
    pub pm: Option<&'a str>,
    /// `AGENT_RELAY_BUZON` of the invoker, if it brings one.
    pub actor: Option<&'a str>,
}

/// The last red merge row of `head` and what its verdict and the gate book
/// say. One reader for the dictamen and the rework: the row is located once.
pub struct RojoLeido {
    pub fila: relay_gate::cola::Entrada,
    /// Book row of the run (matched by fusion and PR).
    pub juez: Option<Value>,
    pub heredado: bool,
    pub detalle: String,
    pub fallos: Vec<String>,
    pub fusion: Option<String>,
    /// The red row is the delivery gate's (`entrega`), not a merge row's:
    /// the reaction sends it straight to the dev, with no same-head
    /// re-queue dictamen (there is no PR fusion to re-queue yet).
    pub entrega: bool,
}

/// Reads the last merge row of `head`, with its verdict, its failed tests
/// and whether its red was inherited from main. The row may read `rojo`,
/// `rojo-base` or `error` (a conflict is an error with a red verdict): the
/// red gate that returned the order is the one that points at it.
pub fn rojo_de(gestion: &Path, head: &str) -> Option<RojoLeido> {
    let filas = relay_gate::cola_io::leer(gestion).ok()?;
    let mut del_head: Vec<relay_gate::cola::Entrada> = filas
        .into_iter()
        .rev()
        .filter(|f| f.tipo == "merge" && f.head.as_deref().filter(|h| !h.is_empty()) == Some(head))
        .collect();
    // No merge row of this head: there is no red of it to read (the base
    // `find_map` answered the same). Indexing an empty list panicked.
    if del_head.is_empty() {
        return None;
    }
    // A row already re-queued for the same head carries no verdict yet: the
    // red is the newest row that has one (else the newest row).
    let pos = del_head
        .iter()
        .position(|f| f.veredicto.is_some())
        .unwrap_or(0);
    let fila = del_head.swap_remove(pos);
    Some(armar_rojo(gestion, fila))
}

/// The last finished delivery row of `pedido` (`tipo` `entrega`), when it is
/// red: the delivery gate's own red over the delivered commit, with no
/// `GateTerminado` of its own. A later green delivery answers `None`, and
/// `rojo-base` (main's red, the row state after classification) never
/// matches: only a red the gate attributed to the delivered tree is read.
pub fn rojo_entrega(gestion: &Path, pedido: &str) -> Option<RojoLeido> {
    let filas = relay_gate::cola_io::leer(gestion).ok()?;
    let fila = filas.into_iter().rev().find(|f| {
        f.tipo == "entrega"
            && f.resto
                .get("request_id")
                .and_then(Value::as_str)
                .is_some_and(|r| r == pedido)
            && !relay_gate::cola::VIVOS.contains(&f.estado.as_str())
    })?;
    let rojo = fila.estado == "rojo" && fila.veredicto.as_ref().is_none_or(|v| v.estado == "rojo");
    rojo.then(|| armar_rojo(gestion, fila))
}

/// One located red row as [`RojoLeido`]: the book row of its run (matched
/// by the tested tree and PR), its inherited flag, detail and failed tests.
/// The one reader for both gate lanes.
fn armar_rojo(gestion: &Path, fila: relay_gate::cola::Entrada) -> RojoLeido {
    let entrega = fila.tipo == "entrega";
    // The book keys its rows by the tested tree: a merge row's fusion, not
    // the PR head its `sha` carries (`Entrada::arbol_probado`).
    let probado = fila.arbol_probado().map(str::to_string);
    let juez = probado.as_deref().and_then(|sha| {
        relay_log::gate::rows_for(gestion)
            .into_iter()
            .rev()
            .find(|r| {
                r.get("sha").and_then(Value::as_str) == Some(sha)
                    && r.get("pr").and_then(Value::as_u64) == fila.pr
            })
    });
    let veredicto = fila.veredicto.as_ref();
    let estado_veredicto = veredicto.map(|v| v.estado.as_str()).unwrap_or("");
    let del_libro = |k: &str| juez.as_ref().and_then(|r| r.get(k));
    let heredado = fila.estado == "rojo-base"
        || estado_veredicto == "rojo-base"
        || fila.resto.contains_key("fase_heredada")
        || del_libro("fase_heredada").is_some();
    let detalle = veredicto.map(|v| v.detalle.clone()).unwrap_or_default();
    let fallos = del_libro("fallos")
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
    RojoLeido {
        fusion: probado,
        fila,
        juez,
        heredado,
        detalle,
        fallos,
        entrega,
    }
}

/// Checkout of the order's project, per its launch (the queue row keeps only
/// the short name).
fn proyecto_del_pedido(root: &Path, pedido: &str) -> Option<std::path::PathBuf> {
    relay_log::launches_at(root)
        .into_iter()
        .rev()
        .find(|v| v.get("id").and_then(|i| i.as_str()) == Some(pedido))
        .and_then(|v| v.get("project")?.as_str().map(std::path::PathBuf::from))
}

/// `origin/main` moved past the base of the red fusion (its first parent).
/// Without fusion, project or git: `false` (fail-closed).
pub fn main_avanzo(git: &dyn relay_git::Git, proyecto: &Path, fusion: &str) -> bool {
    let leer = |rev: &str| {
        git.correr(proyecto, &["rev-parse", "--verify", rev])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match (leer(&format!("{fusion}^1")), leer("origin/main")) {
        (Some(base), Some(main)) => base != main,
        _ => false,
    }
}

/// Red without results: the gate never judged a test (JUnit absent, invalid
/// or empty). No failure is attributed; the tope returns it as today.
fn sin_resultados(detalle: &str) -> bool {
    let d = detalle.trim_start();
    d.starts_with(relay_gate::delivery::NO_RESULTS_FULL)
        || d.starts_with(relay_gate::delivery::NO_RESULTS)
}

/// Delivery green over `head` with the selection it ran: the one the gate
/// already computed (`tests` of the `entrega` row). `None` without one.
fn entrega_verde(gestion: &Path, head: &str) -> Option<Vec<String>> {
    relay_gate::reencolable::seleccion_entrega_verde(&relay_log::gate::rows_for(gestion), head)
}

/// Reads every fact of [`Hechos`] once.
///
/// # Errors
/// An unreadable event log.
pub fn hechos(c: &Criterio) -> Result<Hechos, String> {
    let ruta = relay_log::ruta_db(c.root);
    let base = relay_log::conectar(&ruta).map_err(|e| e.to_string())?;
    let gate = relay_log::ultimo_gate_terminado(&base, c.pedido).map_err(|e| e.to_string())?;
    let origen_merge = matches!(&gate, Some((head, false)) if head == c.head);
    let aprobada = relay_log::aprobada_cubre(&base, c.pedido, c.head).map_err(|e| e.to_string())?;
    let rojos = relay_log::rojos_merge(&base, c.pedido, c.head).map_err(|e| e.to_string())?;
    let autorizado = match c.actor.map(str::trim).filter(|a| !a.is_empty()) {
        None => true,
        Some(actor) => {
            let po = relay_config::buzon_de_rol_en(c.root, "po").unwrap_or_default();
            c.pm.is_some_and(|pm| pm == actor) || actor == po
        }
    };
    let (heredado, detalle, fallos_fila, fusion) = match rojo_de(c.gestion, c.head) {
        Some(r) => (r.heredado, r.detalle, r.fallos, r.fusion),
        None => (false, String::new(), Vec::new(), None),
    };
    let seleccion = entrega_verde(c.gestion, c.head);
    let main_avanzo = match (fusion.as_deref(), proyecto_del_pedido(c.root, c.pedido)) {
        (Some(f), Some(proyecto)) => main_avanzo(&relay_git::arbol::GitCli, &proyecto, f),
        _ => false,
    };
    Ok(Hechos {
        origen_merge,
        heredado,
        main_avanzo,
        sin_resultados: sin_resultados(&detalle),
        fallos: fallos_fila,
        seleccion,
        aprobada,
        rojos,
        autorizado,
    })
}

/// The merge guard: `Ok` only when the reaction's decision is to re-queue the
/// same head; `Err` names why not (a manual merge never decides on its own).
pub fn dictamen(c: &Criterio) -> Result<(), String> {
    let h = hechos(c)?;
    match decidir(&h) {
        Decision::Reencolar => Ok(()),
        Decision::Rework => {
            let motivo = if h.rojos > TOPE_REENCOLADOS {
                format!(
                    "tercer rojo sobre {} (tope de {} reencolados)",
                    corto(c.head),
                    TOPE_REENCOLADOS
                )
            } else if h.seleccion.is_none() {
                format!(
                    "sin gate de entrega verde sobre {}; reencola solo un head firmado y verde en entrega",
                    corto(c.head)
                )
            } else if h.fallos.is_empty() {
                "el rojo no nombra tests fallidos".to_string()
            } else {
                format!("el rojo toca tests de la PR ({})", h.fallos[0])
            };
            Err(format!(
                "{}: {motivo}; va al rework del dev, sin reencolado",
                c.pedido
            ))
        }
        Decision::Nada(motivo) => Err(motivo),
    }
}
