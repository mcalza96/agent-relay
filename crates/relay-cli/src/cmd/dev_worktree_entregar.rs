//! `relay dev_worktree entregar <root> --pedido ID --commit SHA [--regate MOTIVO] [--revisar] [--probar] [--completo]`
//! (RUST-ENTREGAR-NATIVO): native port of `worktree/delivery.py::deliver`
//! (+ `completar`, + the `base_red` red-base lane). Every check runs
//! in-process through relay-engine/gate/request; nothing shells to Python.
//!
//! Intentional deviations from the Python step (also listed in the ticket
//! report): the AST frontera reconcile (`_conciliar_frontera`) has no native
//! counterpart (`gate/boundary.py` stays Python until RUST-94), so the
//! `inherited` receipt annotation is always empty and a new AST violation is
//! caught one step later, at `registrar-pr` (`checks_registro` still runs
//! `pr_boundary`). Usage errors answer in the native `uso:` style; the exit
//! code stays 2 with the same «No retires manualmente» trailer.

#![forbid(unsafe_code)]

use crate::args::flag;
use relay_engine::delivery::{self};
use relay_engine::delivery_check::{quick, reglas, Reglas};
use relay_engine_base::lanzamiento::entrada;
use relay_git::arbol::{Git, GitCli};

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use crate::dev_worktree_entregar_pasos::{self as pasos, SUFIJO};
use relay_core::json::texto;

pub const USO: &str = "uso: relay dev_worktree entregar <root> --pedido ID --commit SHA \
     [--regate MOTIVO] [--revisar] [--probar] [--completo]";

fn falla(motivo: &str) -> i32 {
    // ENTREGAR-UNA-VEZ: el trailer repite la regla, así `| tail` sigue
    // mostrando la causa en vez de una línea genérica.
    let regla = crate::tiempos::regla_de(motivo);
    crate::tiempos::anotar_fallo(motivo);
    match regla {
        Some(r) => eprintln!(
            "error: {motivo}\nNo retires manualmente la entrega [regla:{r}]. Usa el inbox registrado y conserva el error completo (sin ocultarlo con tail)."
        ),
        None => eprintln!("error: {motivo}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR),
    }
    2
}

/// The refusal for an order whose projected state is `Escalated`
/// (ENTREGAR-RECHAZA-ESCALADO): the state machine never admits a delivery
/// from that state, so queueing the gate would only burn a full gate run
/// on an order that ends in `error`. The refusal names the supervisor's
/// exits (`resolve return|discard`) and the retry launch that keeps the
/// commit in a new order. Without a projection (or an unreadable one) the
/// delivery proceeds exactly as before.
fn escalated_refusal(root: &Path, id: &str, commit: &str) -> Option<String> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root))?;
    let pid = relay_core::ids::PedidoId::nuevo(id).ok()?;
    let pedido = relay_log::proyeccion::leer(&base, &pid).ok()??;
    if !matches!(
        pedido.estado(),
        relay_core::estado::Estado::Escalated { .. }
    ) {
        return None;
    }
    let ticket = pedido.ticket().as_str();
    let raiz = root.display();
    Some(format!(
        "[regla:pedido-escalado] el pedido {id} está en estado Escalated: una entrega no se \
         puede registrar desde ese estado y no se encoló nada. \
         Decide la salida con `relay resolve {raiz} {id} return \"<motivo>\"` o \
         `relay resolve {raiz} {id} discard \"<motivo>\"`; para conservar el commit {commit} \
         en un pedido nuevo: `relay inbox lanzar {raiz} --ticket {ticket} --prompt <prompt> \
         --retry {commit} --causa <causa>`"
    ))
}

/// The delivery itself (`deliver`): every rule at once, then the cached
/// green, the gate record, or the queued gate.
fn entregar(
    root: &Path,
    id: &str,
    commit: &str,
    regate: Option<&str>,
    revisar: bool,
    probar: bool,
) -> Result<Value, String> {
    // ENTREGAR-RECHAZA-ESCALADO: before the rules and before any gate
    // enqueue (both lanes share this entry), an escalated order refuses.
    if let Some(rechazo) = escalated_refusal(root, id, commit) {
        return Err(rechazo);
    }
    let git = GitCli;
    let entry = match entrada(root, id, &git) {
        Ok(e) => delivery::live_entry(e)?,
        // RETRY-CON-DEV-VIVO: a queued request has no launch record and no
        // worktree yet, but the commit already exists on a branch of the
        // ticket. Route only when the order actually sits in the launcher
        // queue (pending `.json` file); unknown ids keep the refusal the
        // worktree lane always gave.
        Err(e)
            if e == "pedido sin lanzamiento único registrado"
                || e == "pedido sin worktree administrado verificable" =>
        {
            if probar {
                return Err("[regla:probar-worktree] --probar corre en el worktree del dev: no hay worktree que probar para este pedido".to_string());
            }
            if relay_log::queue_entry_at(root, id).is_some_and(|q| q.suffix == ".json") {
                return crate::dev_worktree_entregar_encolado::entregar_encolado(
                    root, id, commit, regate, revisar,
                );
            }
            return Err(format!("[regla:pedido-vivo] {e}"));
        }
        Err(e) => return Err(format!("[regla:pedido-vivo] {e}")),
    };
    let project = PathBuf::from(texto(&entry, "project"));
    let dir = PathBuf::from(texto(&entry, "directory"));
    let casa = relay_core::entorno::casa();
    let actual = std::env::current_dir().map_err(|e| format!("entregar: no hay cwd ({e})"))?;
    let (entry, sha, errores, avisos) =
        delivery::validate(&git, entry, commit, &actual, casa.as_deref())?;
    for aviso in &avisos {
        println!("{aviso}");
    }
    if !errores.is_empty() {
        return Err(errores.join("\n"));
    }
    // ENTREGAR-UNA-VEZ: un veredicto por commit. El árbol identifica el
    // contenido (nunca el tiempo): un `--revisar` verde previo sobre el
    // mismo árbol salta las reglas y va directo a encolar.
    let tree = relay_engine_servicio::delivery_veredicto::arbol(&git, &project, &sha)
        .map_err(|e| format!("[regla:veredicto] no se pudo leer el árbol del commit ({e})"))?;
    let veredicto = !revisar && relay_engine_servicio::delivery_veredicto::vigente(root, id, &tree);
    // RETRY-TRAE-DEVOLUCION: entregar el mismo HEAD que una devolución
    // previa del ticket se rechaza nombrando esa devolución.
    let ticket_pedido = relay_engine::launch_check::ticket_of(
        id,
        Some(texto(&entry, "ticket")).filter(|t| !t.is_empty()),
    );
    if let Some(rechazo) =
        relay_engine_base::lanzador::devolucion::rechazo_sha(root, &ticket_pedido, id, &sha)
    {
        return Err(rechazo);
    }
    // Cheap checks first (ENTREGA-SIN-REPETIR-SUITE): rules (prefirma,
    // gate_reglas) before any test, so a cheap rejection answers in seconds.
    let base = texto(&entry, "base").to_string();
    let dir_texto = texto(&entry, "directory").to_string();
    let dir_ref = if dir_texto.is_empty() {
        &project
    } else {
        Path::new(&dir_texto)
    };
    let reglas = if veredicto {
        Reglas::Pasa { avisos: Vec::new() }
    } else {
        reglas(&project, &base, &sha, Some(dir_ref))?
    };
    let (avisos, rechazo) = match reglas {
        Reglas::Pasa { avisos } => (avisos, None),
        Reglas::Expiro { avisos, tope_s } => {
            for aviso in &avisos {
                println!("{aviso}");
            }
            // FLUJO-ENTREGA-UN-PROCESO: a timeout is not a verdict and
            // nothing else re-runs the rules (the motor is opt-in per
            // project): the dev repeats, like the queued-request lane.
            return Err(format!(
                "[regla:gate-reglas] entrega no verificada: reglas excedieron el tope de {tope_s} s bajo carga; \
                 repite `entregar --pedido {id} --commit {sha}`"
            ));
        }
        Reglas::Rechazo {
            motivo,
            fallos,
            avisos,
        } => (avisos, Some((motivo, fallos))),
    };
    for aviso in &avisos {
        println!("{aviso}");
    }
    if let Some((refusal, fallos)) = rechazo {
        if revisar || fallos.is_empty() {
            return Err(refusal);
        }
        if let Some(recibo) = pasos::rojo_de_base(root, id, &entry, &sha, &refusal, &fallos)? {
            return Ok(recibo);
        }
        return Err(refusal);
    }
    // CAUSAS-Y-DESCARTE (Agregado 2026-12-20): an analysis-only order
    // delivers an empty commit whose report lives in the gestion. With no
    // diff there is nothing to gate or to PR: register the delivery marked
    // `sin_diff` and return it. The close is the motor's, once this dev
    // session has ended: `cerrar` demands an idle session and `entregar`
    // runs inside the live dev's own turn, so closing here always failed.
    // The motor's reconciler closes marked receipts and its registrar
    // rule skips them, so no PR ever opens for one.
    let sin_diff = !revisar
        && !probar
        && git
            .correr(
                &project,
                &["diff", "--name-only", &format!("{base}..{sha}")],
            )
            .is_ok_and(|o| o.trim().is_empty());
    if sin_diff {
        return pasos::completar(root, id, &sha, "sin-diff");
    }
    if !veredicto {
        let rapidas = quick(&project, &dir)?;
        if !rapidas.ok {
            return Err(pasos::fase_rapida_roja(
                &rapidas,
                "entrega rechazada",
                SUFIJO,
            ));
        }
    }
    if let Some(nota) = pasos::verificar_mapas(&project, &entry, &sha)? {
        println!("mapas: {nota}");
    }
    if revisar {
        relay_engine_servicio::delivery_veredicto::guardar(root, id, &tree, &sha)?;
        if !probar {
            return Ok(json!({"id": id, "sha": sha, "status": "listo-para-entregar"}));
        }
    } else if !veredicto {
        // BUROCRACIA-DEV: the rules and the quick phase passed on this tree;
        // a retry of the same tree (an expired gate, a report fix in the
        // gestión) skips them. Best effort: a lost stamp only repeats them.
        if let Err(e) = relay_engine_servicio::delivery_veredicto::guardar(root, id, &tree, &sha) {
            eprintln!("entregar: el veredicto del árbol no quedó guardado ({e})");
        }
    }
    if probar {
        return crate::dev_worktree_entregar_probar::probar(id, &entry, &sha, &tree);
    }
    pasos::remate_entrega(root, id, &entry, &sha, regate, &|puerta| {
        pasos::completar(root, id, &sha, puerta)
    })
}

/// `args` start at `entregar`.
pub fn run(args: &[String]) -> i32 {
    let positional: Vec<&String> = args
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(i, a)| {
            !a.starts_with("--")
                && !matches!(args[i - 1].as_str(), "--pedido" | "--commit" | "--regate")
        })
        .map(|(_, a)| a)
        .collect();
    let (root, pedido, commit) = match positional[..] {
        [root] => (
            root.as_str(),
            flag(args, "--pedido"),
            flag(args, "--commit"),
        ),
        _ => {
            eprintln!("{USO}");
            return 2;
        }
    };
    let (Some(id), Some(sha)) = (pedido, commit) else {
        eprintln!("{USO}");
        return 2;
    };
    if root.trim().is_empty() || id.trim().is_empty() || sha.trim().is_empty() {
        eprintln!("{USO}");
        return 2;
    }
    let root = match relay_core::inbox::require_inbox(Path::new(root)) {
        Ok(buzon) => buzon,
        Err(e) => return falla(&e),
    };
    let revisar = args.iter().any(|a| a == "--revisar");
    let probar = args.iter().any(|a| a == "--probar");
    match entregar(&root, id, sha, flag(args, "--regate"), revisar, probar) {
        Ok(valor) => {
            if args.iter().any(|a| a == "--completo") {
                println!("{valor}");
            } else {
                println!("{}", crate::dev_worktree::resumir(valor, &root));
            }
            // A finished dev may free a machine slot: the projects refused
            // for quota wake at once instead of waiting for their deadline.
            // `--revisar`/`--probar` end nothing, so they wake nobody.
            if !revisar && !probar {
                relay_engine_base::lanzador::reintento::despertar_rechazados(
                    relay_core::entorno::agent_relay_dir().as_deref(),
                );
            }
            0
        }
        Err(e) => {
            // REWORK-BASE-MAIN: a refused delivery pages its PM (rule,
            // pedido, commit, expected base) instead of ending silent.
            // `--revisar`/`--probar` are the dev iterating, not a delivery,
            // so they stay quiet.
            if !revisar && !probar {
                pasos::avisar_rechazo(&root, id, sha, &e);
            }
            falla(&e)
        }
    }
}
