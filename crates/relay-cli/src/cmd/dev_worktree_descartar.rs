//! `relay dev_worktree descartar <root> --pedido ID --causa CAUSA [--detener]`
//! (RUST-66 step 2, MD-4; RELANZAR-MOTIVO): retires a request that will not be integrated.
//! Port of `worktree/close.py::descartar`, `_descartar_pendiente`,
//! `retirar_si_huerfana` and `worktree/delivery.py::abort`:
//!
//! - never launched (`.json`/`.json.blocked` pending or blocked) → renamed
//!   `.json.discarded` with its cause, projected so the cause lands in the
//!   transition event;
//! - launched without a delivery (or a stub without commit) → the line's
//!   integra is reverted, the worktree and branch are retired and the
//!   receipt is written `descartado` with its cause;
//! - delivered or superseded → same retirement over the delivered commit,
//!   with the preview worktree too.
//!
//! The cause comes from the closed relaunch list only
//! (`relay_log::relaunch_cause`): no free text. The receipt keeps the cause
//! under both `causa` (the accounting key the per-day reader counts) and
//! `motivo` (the legacy key summaries display).
//!
//! Then an open line left without live requests nor an open PR is discarded.
//! `--detener` first stops the dev: its turn is interrupted through the
//! harness and its `opencode run` tree is terminated, then the discard runs.

use crate::args::flag;
use crate::dev_worktree_cerrar_pasos::{
    borrar_rama_si_libre, leer_recibo, preview_extra, retirar_worktree,
};
use crate::dev_worktree_integrar::{bloqueo_revert, exigir_idle, harness_propio};
use crate::dev_worktree_integrar_pr::sigue_abierta;
use relay_core::entorno::Sistema;
use relay_core::json::texto;
use relay_engine::cierre_git::marker_coincide;
use relay_engine::consumidor::ahora_iso;
use relay_engine::delivery::{live_entry, resolve};
use relay_engine::lanzamiento::entrada;
use relay_engine::proyeccion::recibos::vivos_por_linea;
use relay_engine::stuck::{self, DISCARDED_STATUS};
use relay_git::arbol::{Git, GitCli};
use relay_harness::sesion::ObservarSesion;
use relay_request::integrar_reglas::IDENTIDAD;
use relay_request::lineas::{self, GitCliLinea};
use relay_request::lineas_descarte::{candado_lanzar, descartar_linea};
use relay_request::lineas_integra::revertir_integra;
use relay_request::lineas_sync::metadata;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::retiro::{motivo_pedido_vivo, PedidoVivo};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

const SIN_LANZAMIENTO: &str = "pedido sin lanzamiento único registrado";
/// Receipts that no longer hold anything (`records.SIN_ENTREGA`).
const TERMINALES: [&str; 3] = ["discarded", "superseded", "dropped"];
const STUBS: [&str; 4] = ["lanzado", "encolado", "blocked", "sin_entrega"];

fn recibo(root: &Path, id: &str) -> PathBuf {
    relay_log::live_receipt_path(root, id)
}

/// Queue stage suffix of a state, resolved by `relay-log` (callers here
/// never spell a queue suffix themselves, FUENTE-UNICA-S2 item 4a).
fn sufijo_de(estado: relay_core::estado::Estado) -> &'static str {
    relay_log::proyectar_recibo::sufijo(&estado)
}

/// A queue-stage leftover (never delivered, no commit) never counts as a
/// delivery: the table keeps it until the discard projects it, the live
/// file until it is retired. The discard decides abort vs retire on the
/// live file, but reads the content through the table.
fn es_stub(d: &Value) -> bool {
    STUBS.contains(&relay_log::consultas::normalizar(texto(d, "status")))
        && texto(d, "commit").is_empty()
}

/// Ends a running gate owner and its whole tree (`gate/queue.py::_matar`):
/// the owner is a harness whose children (a background `cargo test`, the test
/// binary, the `relay` it spawns) outlive a bare PID kill.
fn matar(pid: i64) {
    if let Ok(pid) = i32::try_from(pid) {
        relay_core::proceso::terminar_arbol(pid);
    }
}

/// The kept-branch list every discard JSON carries (possibly empty): the
/// branches `retirar_restos` left standing instead of deleting.
fn con_ramas(hecho: Value, ramas: &[String]) -> Value {
    let mut hecho = hecho;
    if let Some(mapa) = hecho.as_object_mut() {
        mapa.insert(
            "ramas_conservadas".into(),
            Value::Array(ramas.iter().cloned().map(Value::String).collect()),
        );
    }
    hecho
}

/// The request's live gate rows leave the queue (`retirar_pedido`).
fn sacar_de_la_cola(root: &Path, id: &str) -> Result<(), String> {
    let gestion = root.parent().unwrap_or(root);
    let hecho = relay_gate::cola_io::withdraw(gestion, Some(&root.to_string_lossy()), id)
        .map_err(|e| e.to_string())?;
    hecho.duenos.into_iter().filter(|p| *p > 0).for_each(matar);
    Ok(())
}

/// A never-launched request leaves the launch queue (`_descartar_pendiente`)
/// with its closed cause (RELANZAR-MOTIVO): the stub receipt goes terminal
/// first through the shared discard, then the discarded marker is written
/// through the receipt writer carrying both `motivo` (display) and `causa`,
/// so the projection lands the cause in the transition event. The consumed
/// queue file is retired after.
fn descartar_pendiente(root: &Path, id: &str, motivo: &str, cause: &str) -> Result<Value, String> {
    // FUENTE-UNICA-S2 item 4a: the queue stage comes from `relay-log`
    // (table rows plus live files, resolved there); this command never
    // reads the queue files itself any more.
    let entrada = relay_log::queue_entry_at(root, id);
    let pendiente = sufijo_de(relay_core::estado::Estado::Alta);
    let bloqueado = sufijo_de(relay_core::estado::Estado::Detenido);
    let descartado = sufijo_de(relay_core::estado::Estado::Descartado);
    let en_cola = entrada
        .as_ref()
        .filter(|e| e.suffix == pendiente || e.suffix == bloqueado);
    let Some(entrada_cola) = en_cola else {
        if let Some(actual) = leer_recibo(root, id) {
            return descartar_huerfano(root, id, cause, actual);
        }
        return entrada
            .filter(|e| e.suffix == descartado)
            .map(|e| e.data)
            .ok_or_else(|| SIN_LANZAMIENTO.into());
    };
    let data = entrada_cola.data.clone();
    if texto(&data, "id") != id {
        return Err("el pedido en cola no corresponde".into());
    }
    // Writers spell the stopped state «bloqueado» or «blocked»: compare
    // the normalized state (12-12: NR-ENGINE-DESPERTAR stuck in queue). An
    // «encolado» request never launched either: only its queue row is
    // retired, like pending or blocked.
    let estado = relay_log::consultas::normalizar(texto(&data, "status"));
    if !matches!(estado, "pending" | "blocked" | "encolado") {
        return Err(format!(
            "el pedido en cola está en «{estado}»; solo pending, blocked o encolado se descarta sin lanzar"
        ));
    }
    let mut datos: Map<String, Value> = data.as_object().cloned().unwrap_or_default();
    datos.remove("status");
    datos.insert("causa".into(), cause.into());
    datos.insert("motivo".into(), motivo.into());
    datos.insert("fecha".into(), ahora_iso().into());
    let cambio = Cambio {
        a: Some("discarded".into()),
        datos,
        ruta: Some(root.join(".lanzar").join(format!("{id}{descartado}"))),
        ..Cambio::default()
    };
    // The stub goes terminal before the marker is projected: the writer
    // never reopens a terminal row, so the stub file is converged while the
    // row is still its own (the old hand-write ran before `terminalizar`).
    terminalizar_recibo(root, id, cause)?;
    let hecho = recibo_escritor::actualizar(root, id, &cambio, "descartar")?;
    if entrada_cola.path.is_file() {
        std::fs::remove_file(&entrada_cola.path).map_err(|e| e.to_string())?;
    }
    Ok(hecho)
}

/// A receipt with neither a launch entry nor a queue stage (its launch log
/// aged out, its worktree is gone): nothing to revert or retire, so a live
/// one is terminalized as is. Before this it was returned unchanged and the
/// discard reported success without discarding (12-12: RUST-70-STATUS
/// …14919 stuck `en_gate` since 12-06 kept its ticket `in progress`).
fn descartar_huerfano(root: &Path, id: &str, cause: &str, actual: Value) -> Result<Value, String> {
    let estado = relay_log::consultas::normalizar(texto(&actual, "status"));
    if relay_log::consultas::es_final(estado) {
        return Ok(actual);
    }
    match estado {
        "verified" => Err("entrega verificada sin lanzamiento: ciérrala con cerrar".into()),
        "en_gate" if gate_vivo(root, id) => {
            Err("su gate corre o está en cola; espera el veredicto".into())
        }
        _ => escribir_descartado(root, id, cause, Map::new(), Some(actual)),
    }
}

/// The shared discard through the receipt writer: the closed cause every
/// discard path carries, plus this path's clock stamp. Already-terminal
/// receipts stay untouched (idempotent); missing ones are not invented here.
pub(crate) fn terminalizar_recibo(root: &Path, id: &str, cause: &str) -> Result<(), String> {
    let terminal = relay_log::receipt_at(root, id).is_none_or(|r| {
        relay_log::consultas::es_final(r.get("status").and_then(Value::as_str).unwrap_or(""))
    });
    if terminal {
        return Ok(());
    }
    escribir_descartado(root, id, cause, Map::new(), None)?;
    Ok(())
}

/// Reverts the request's integra in its open line (`revertir_integra`); a
/// conflict tells the PM and stops with the line intact. The new line head
/// when an integra was reverted.
pub(crate) fn revertir(root: &Path, entry: &Value) -> Result<Option<String>, String> {
    let (nombre, id) = (texto(entry, "linea"), texto(entry, "id"));
    if nombre.is_empty() {
        return Ok(None);
    }
    let hecho = revertir_integra(
        root,
        nombre,
        id,
        texto(entry, "ticket"),
        "cerrado sin merge",
    )?;
    let Some(conflicto) = hecho.get("conflicto").and_then(Value::as_array) else {
        return Ok(hecho
            .get("head")
            .and_then(Value::as_str)
            .map(str::to_string));
    };
    let archivos: Vec<&str> = conflicto.iter().filter_map(Value::as_str).collect();
    let lista = if archivos.is_empty() {
        "sin archivos listados".to_string()
    } else {
        archivos.join(", ")
    };
    let ln = lineas::leer(root, nombre).unwrap_or_default();
    bloqueo_revert(root, entry, &ln, &lista, &format!("revert de Integra {id}"));
    Err(format!(
        "conflicto al revertir Integra {id} en {} ({lista}): revert abortado, línea intacta, \
         PM avisado con [bloqueo]",
        texto(&ln, "branch")
    ))
}

/// Requests whose receipts still hold a branch (`branch_guard._motivo_pedido_vivo`):
/// every receipt but the terminal ones.
fn pedidos_vivos(root: &Path) -> Vec<PedidoVivo> {
    let campo = |d: &Value, k: &str| d.get(k).and_then(Value::as_str).map(str::to_string);
    relay_log::receipts_with_path_at(root)
        .into_iter()
        .filter(|(_, _, d)| {
            !TERMINALES.contains(&relay_log::consultas::normalizar(texto(d, "status")))
        })
        .map(|(pid, _, d)| PedidoVivo {
            pid,
            branch: campo(&d, "branch"),
            rama_pr: campo(&d, "rama_pr"),
            pr: d
                .get("pr")
                .and_then(Value::as_u64)
                .or_else(|| d.get("pr_abierta").and_then(Value::as_u64)),
            rama_de_pr: ["pr_branch", "pr_abierta_rama", "branch"]
                .iter()
                .find_map(|k| campo(&d, k).filter(|v| !v.is_empty())),
        })
        .collect()
}

/// Best-effort: the declared build output goes even when the worktree is
/// kept (live session, kept branch, removal error), plus always Rust's own
/// `target/`, which needs no declaration (DESCARTE-LIBERA-TARGET). Never
/// fails the caller: build output is regenerable, keeping it is never
/// needed to rescue work. Returns the freed `target/` bytes.
fn free_kept_build_dirs(project: &Path, dir: &Path) -> u64 {
    let dirs = relay_config::leer(project)
        .map(|c| relay_engine::recursos::build_dirs(&c))
        .unwrap_or_default();
    let _ = relay_engine::recursos::remove_build_dirs(dir, &dirs);
    relay_engine::recursos::liberar_target(dir)
}

/// Retires the worktree (and the preview one) and the branch at `tip`; the
/// branch stays while another checkout or live request holds it, or while
/// its tip lives only locally (DESCARTAR-RAMA-CON-PR, RETIRO-SIN-PERDER-COMMITS).
/// Returns the kept branch refs (empty when the branch went).
pub(crate) fn retirar_restos(
    root: &Path,
    git: &dyn Git,
    entry: &Value,
    tip: Option<&str>,
    extra: Option<&Path>,
) -> Result<Vec<String>, String> {
    let project = Path::new(texto(entry, "project"));
    let dir = Path::new(texto(entry, "directory"));
    free_kept_build_dirs(project, dir);
    retirar_worktree(git, project, dir, true)?;
    if let Some(x) = extra {
        retirar_worktree(git, project, x, true)?;
    }
    let rama = format!("refs/heads/{}", texto(entry, "branch"));
    match tip {
        Some(t)
            if git
                .correr(project, &["rev-parse", "--verify", &rama])
                .is_ok() =>
        {
            match motivo_pedido_vivo(&rama, texto(entry, "id"), &pedidos_vivos(root)) {
                Some(motivo) => {
                    eprintln!("{motivo}");
                    Ok(vec![rama])
                }
                None => match borrar_rama_si_libre(git, project, &rama, t, dir)? {
                    true => Ok(vec![]),
                    false => Ok(vec![rama]),
                },
            }
        }
        _ => Ok(vec![]),
    }
}

/// The terminal receipt write every discard path shares: status and closed
/// cause from [`stuck::discard_fields`], plus this path's clock stamp and any
/// extra identity fields the caller carries. `causa` is the accounting key
/// the per-day reader counts; `motivo` mirrors it for legacy display.
fn escribir_descartado(
    root: &Path,
    id: &str,
    cause: &str,
    extra: Map<String, Value>,
    esperado: Option<Value>,
) -> Result<Value, String> {
    let mut datos = stuck::discard_fields(cause);
    datos.remove("status");
    datos.insert("causa".into(), cause.into());
    datos.insert("fecha".into(), ahora_iso().into());
    datos.extend(extra);
    let cambio = Cambio {
        a: Some(DISCARDED_STATUS.into()),
        datos,
        esperado,
        ..Cambio::default()
    };
    recibo_escritor::actualizar(root, id, &cambio, "descartar")
}

/// LINEA-HUERFANA: the open line left without live requests nor an open PR
/// is discarded (`retirar_si_huerfana`).
fn retirar_si_huerfana(root: &Path, entry: &Value, hecho: Value) -> Result<Value, String> {
    let nombre = texto(entry, "linea");
    if nombre.is_empty() || !lineas::registro_vivo(root, nombre, &GitCliLinea) {
        return Ok(hecho);
    }
    if vivos_por_linea(root, None)
        .get(nombre)
        .is_some_and(|v| !v.is_empty())
    {
        return Ok(hecho);
    }
    if let Some(pr) = lineas::pr_abierta_de_linea(root, nombre) {
        if sigue_abierta(Path::new(texto(entry, "project")), pr) != Some(false) {
            return Ok(hecho);
        }
    }
    descartar_linea(root, nombre, "sin pedidos vivos", &ahora_iso())?;
    Ok(hecho)
}

/// Pre-delivery exit (`delivery.abort`) and the `descartado` receipt. The
/// launch lock covers the receipt check, the retirement and the `descartado`
/// write, so a concurrent delivery cannot slip between the check and the
/// write; it drops before `retirar_si_huerfana`, which takes the lock again
/// to discard the line.
fn sin_entrega(root: &Path, id: &str, cause: &str, git: &dyn Git) -> Result<Value, String> {
    let (target_liberado, conservadas) = {
        let _candado = candado_lanzar(root)?;
        let entry = entrada(root, id, git)?;
        // FUENTE-UNICA-R4: a delivery is a non-stub receipt (row first),
        // not the legacy file the projector no longer writes.
        if leer_recibo(root, id).is_some_and(|d| !es_stub(&d)) {
            return Err(
                "el pedido ya tiene una entrega con commit; no se aborta: usa descartar o cerrar"
                    .into(),
            );
        }
        let project = PathBuf::from(texto(&entry, "project"));
        let liberado = free_kept_build_dirs(&project, Path::new(texto(&entry, "directory")));
        exigir_idle(root, &entry, None, &harness_propio(&project))?;
        if !Path::new(texto(&entry, "directory")).exists() {
            return Err("el pedido no tiene worktree: nada que abortar".into());
        }
        let entry = live_entry(entry)?;
        let rama = format!("refs/heads/{}^{{commit}}", texto(&entry, "branch"));
        let tip = git.correr(&project, &["rev-parse", &rama]).ok();
        let conservadas = retirar_restos(root, git, &entry, tip.as_deref().map(str::trim), None)?;
        (liberado, conservadas)
    };
    let entry = entrada(root, id, git)?;
    if let Some(data) = leer_recibo(root, id).filter(|d| !es_stub(d)) {
        if relay_log::consultas::normalizar(texto(&data, "status")) == "discarded" {
            return Ok(con_ramas(data, &[]));
        }
        return Err(format!(
            "el pedido {id} entregó durante el retiro: repite descartar o cierra la entrega"
        ));
    }
    let mut campos = Map::new();
    for k in [
        "project",
        "branch",
        "base",
        "gestion",
        "directory",
        "session",
    ] {
        if let Some(v) = entry.get(k) {
            campos.insert(k.into(), v.clone());
        }
    }
    if !texto(&entry, "linea").is_empty() {
        campos.insert("linea".into(), entry["linea"].clone());
    }
    campos.insert("target_liberado".into(), target_liberado.into());
    let hecho = escribir_descartado(root, id, cause, campos, None)?;
    retirar_si_huerfana(root, &entry, con_ramas(hecho, &conservadas))
}
/// A green gate leaves en_gate until signed: only a live queue row runs.
fn gate_vivo(root: &Path, id: &str) -> bool {
    relay_engine::vida_lecturas::en_gate(root.parent().unwrap_or(root), Some(id), None)
}

/// Another live receipt also names `id`, by map key or inner `id`: the
/// legacy discard accepts only the sole live delivery of the request, so an
/// absent identity never picks between two deliveries.
fn otra_entrega_viva(root: &Path, id: &str) -> bool {
    let vivas: Vec<String> = relay_log::receipts_with_path_at(root)
        .into_iter()
        .filter(|(pid, _, d)| {
            (pid.as_str() == id || texto(d, "id") == id)
                && !relay_log::consultas::es_final(texto(d, "status"))
        })
        .map(|(pid, _, _)| pid)
        .collect();
    vivas.len() > 1 || vivas.iter().any(|p| p.as_str() != id)
}

/// A pending or superseded delivery is retired over its commit.
fn con_entrega(root: &Path, id: &str, cause: &str, git: &dyn Git) -> Result<Value, String> {
    let entry = entrada(root, id, git)?;
    let data = leer_recibo(root, id).ok_or("falta una entrega con commit")?;
    // Legacy damage: an identity field absent from the receipt is not a
    // mismatch; a field present in both and different still refuses. Any
    // absent field makes the receipt legacy, and legacy acceptance also
    // requires the receipt to name no other project (covered by the
    // present-and-different rule) and to be the sole live delivery.
    let legacy = IDENTIDAD.iter().any(|k| data.get(*k).is_none());
    let mismatch = IDENTIDAD.iter().any(|k| {
        data.get(*k)
            .is_some_and(|v| entry.get(*k).is_some_and(|e| v != e))
    });
    if mismatch {
        return Err("la entrega no corresponde al lanzamiento".into());
    }
    let estado = relay_log::consultas::normalizar(texto(&data, "status"));
    match estado {
        "discarded" => return Ok(con_ramas(data, &[])),
        "closed" => return Err("la entrega ya está cerrada; no se descarta".into()),
        "verified" => {
            let v = texto(&data, "verified");
            return Err(format!(
                "entrega verificada en {v}: termina el cierre con cerrar --pedido {id} \
                 --integrado {v} (relay dev_worktree cerrar {} --pedido {id} --integrado {v} \
                 --sincronizar)",
                root.display()
            ));
        }
        "delivered" | "superseded" => {}
        "en_gate" if !gate_vivo(root, id) => {}
        "en_gate" => return Err("su gate corre o está en cola; espera el veredicto".into()),
        _ => return Err("solo una entrega pendiente o superada se descarta".into()),
    }
    if legacy && otra_entrega_viva(root, id) {
        return Err("la entrega no corresponde al lanzamiento".into());
    }
    if legacy
        && (data.get("directory").is_none() || !Path::new(texto(&entry, "directory")).exists())
    {
        // Legacy route without a worktree: nothing to resolve, revert or
        // retire, and a commit already in main does not block. Terminalize
        // the receipt only; a repeat sees `discarded` above and is a no-op.
        return escribir_descartado(root, id, cause, Map::new(), Some(data))
            .map(|hecho| con_ramas(hecho, &[]));
    }
    let project = PathBuf::from(texto(&entry, "project"));
    let target_liberado = free_kept_build_dirs(&project, Path::new(texto(&entry, "directory")));
    let tip = resolve(git, &project, texto(&data, "commit"))?;
    if estado != "superseded" && relay_git::en_main(git, &project, &tip) {
        return Err("el commit entregado ya está integrado en main: usa cerrar".into());
    }
    exigir_idle(root, &entry, Some(&data), &harness_propio(&project))?;
    revertir(root, &entry)?;
    let dir = Path::new(texto(&entry, "directory"));
    if dir.exists() && !marker_coincide(metadata(dir)?.as_ref(), &entry) {
        return Err("metadata no coincide".into());
    }
    let extra = preview_extra(git, &entry, &data)?;
    let conservadas = retirar_restos(root, git, &entry, Some(&tip), extra.as_deref())?;
    let mut extra_campos = Map::new();
    extra_campos.insert("target_liberado".into(), target_liberado.into());
    let hecho = escribir_descartado(root, id, cause, extra_campos, Some(data))?;
    retirar_si_huerfana(root, &entry, con_ramas(hecho, &conservadas))
}

/// Retires request `id` with `motivo`; idempotent.
/// `--detener` (`state._detener`): interrupts the dev's session tree through
/// its harness and terminates its `opencode run` tree. A request never
/// launched has nothing to stop. Only opencode is supported; another harness
/// fails with a message instead of signalling a guessed PID.
///
/// The receipt's session is what stops the dev: service devs
/// (`opencode-real serve --service`) leave no `opencode run` process of
/// their own, so an empty process table no longer ends this early. Children
/// and grandchildren (by `parent_id`) are interrupted with it, through the
/// shared [`relay_harness::sesion::detener_arbol`] primitive; the run tree
/// kill below only covers `opencode run` mode on top.
pub(crate) fn detener(root: &Path, id: &str, git: &dyn Git) -> Result<(), String> {
    let entry = match entrada(root, id, git) {
        Err(e) if e == SIN_LANZAMIENTO => return Ok(()),
        r => r?,
    };
    let project = PathBuf::from(texto(&entry, "project"));
    let harness = match texto(&entry, "harness") {
        "" => harness_propio(&project),
        h => h.to_string(),
    };
    let sesion = texto(&entry, "session").to_string();
    let pids = relay_harness::sesion::pids_corrida(id);
    // Another harness has no session interrupt: only its run processes can
    // stop it, so an idle stub retires like before (M-11150 keeps passing).
    if !(harness.is_empty() || harness == "opencode") {
        if pids.is_empty() {
            return Ok(());
        }
        return Err(format!(
            "no se pudo detener el pedido {id}: el harness {harness} no soporta interrumpir"
        ));
    }
    // Nothing running and no session: nothing to stop.
    if sesion.is_empty() && pids.is_empty() {
        return Ok(());
    }
    if !sesion.is_empty() {
        let binario = relay_harness::lanzar_opencode::binario();
        match relay_harness::sesion::Opencode::del_entorno(&Sistema) {
            Some(tienda) => {
                // The store half: still running per the harness store.
                relay_harness::sesion::detener_arbol(
                    &tienda,
                    &sesion,
                    &|s| relay_harness::sesion::interrumpir_opencode(&binario, s),
                    &|s| matches!(tienda.estado(s), Ok(relay_harness::sesion::Estado::Ocupada)),
                )?;
                // The service half, read after the interrupts: still
                // reported running by the service itself (service devs leave
                // no `opencode run` behind, so the store half cannot see
                // them).
                let objetivos = relay_harness::sesion::arbol_sesiones(&tienda, &sesion);
                if let Some(activas) = relay_harness::sesion::activas_opencode(&binario) {
                    let vivas: Vec<String> = objetivos
                        .into_iter()
                        .filter(|s| activas.contains(s))
                        .collect();
                    if !vivas.is_empty() {
                        return Err(format!(
                            "no se pudo detener el pedido {id}: siguen {vivas:?}; repite"
                        ));
                    }
                }
            }
            // Without a store the tree cannot be listed: the receipt's
            // session is still interrupted, best effort.
            None => {
                let _ = relay_harness::sesion::interrumpir_opencode(&binario, &sesion);
            }
        }
    }
    relay_harness::sesion::pids_corrida(id)
        .into_iter()
        .for_each(relay_core::proceso::terminar_arbol);
    let quedan = relay_harness::sesion::pids_corrida(id);
    if quedan.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "no se pudo detener el pedido {id}: siguen vivos {quedan:?}; repite"
        ))
    }
}

pub fn descartar(root: &Path, id: &str, cause: &str, git: &dyn Git) -> Result<Value, String> {
    let cause =
        relay_log::parse_relaunch_cause(cause.trim()).ok_or_else(relay_log::discard_usage)?;
    sacar_de_la_cola(root, id)?;
    // C6: the discard is already logged (`.json.discarded`) but the receipt
    // is not terminal: the event is the single source of truth, so project
    // the receipt before following the normal path (which then sees it).
    // The logged file's own closed cause wins over a new one: the first
    // discard accounts, a retry stays idempotent.
    {
        // The already-logged discard comes from the queue entry
        // `relay-log` resolves (FUENTE-UNICA-S2 item 4a), never from a
        // direct file read here.
        let descartado = sufijo_de(relay_core::estado::Estado::Descartado);
        if let Some(entry) = relay_log::queue_entry_at(root, id).filter(|e| e.suffix == descartado)
        {
            let stored = entry
                .data
                .get("causa")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|c| relay_log::parse_relaunch_cause(c).is_some());
            terminalizar_recibo(root, id, stored.as_deref().unwrap_or(cause))?;
        }
    }
    // Pending queue is a marker (`None`): `descartar_pendiente` runs AFTER
    // the guard drops. Calling it under the lock would deadlock: it ends in
    // `recibo_escritor::actualizar`, which takes `candado_lanzar` again
    // (M-93571).
    let sin_recibo: Option<bool> = {
        let _candado = candado_lanzar(root)?;
        match entrada(root, id, git) {
            Err(e) if e == SIN_LANZAMIENTO => None,
            Err(e) => return Err(e),
            Ok(entry) => {
                let ruta = recibo(root, id);
                // FUENTE-UNICA-R4: presence is the receipt (row first via
                // `leer_recibo`), not the legacy file: since the write cut
                // a terminalized receipt lives only in the table, and a
                // retry must still see it (idempotent discard).
                let actual = leer_recibo(root, id);
                let stub = actual.as_ref().is_some_and(es_stub);
                if stub && ruta.exists() {
                    std::fs::remove_file(&ruta).map_err(|e| e.to_string())?;
                }
                let sin = actual.is_none_or(|d| es_stub(&d));
                if sin {
                    revertir(root, &entry)?;
                }
                Some(sin)
            }
        }
    };
    let Some(sin_recibo) = sin_recibo else {
        let hecho = descartar_pendiente(root, id, cause, cause)?;
        // TABLERO-AL-DIA: el descarte pone al día la fila del ticket con la
        // misma derivación de `status sincronizar`. Fail-open.
        crate::status::refrescar_ticket(
            &relay_config::gestion_de(root),
            &crate::status::ticket_de(root, id),
        );
        return Ok(hecho);
    };
    let hecho = if sin_recibo {
        sin_entrega(root, id, cause, git)?
    } else {
        con_entrega(root, id, cause, git)?
    };
    crate::status::refrescar_ticket(
        &relay_config::gestion_de(root),
        &crate::status::ticket_de(root, id),
    );
    Ok(hecho)
}

/// `args` start at `descartar`.
pub fn run(args: &[String]) -> i32 {
    let con_valor = ["--pedido", "--causa"];
    let root = args.iter().enumerate().skip(1).find_map(|(i, a)| {
        (!a.starts_with("--") && !con_valor.contains(&args[i - 1].as_str())).then_some(a)
    });
    let (Some(root), Some(id), Some(cause)) = (root, flag(args, "--pedido"), flag(args, "--causa"))
    else {
        eprintln!("{}", relay_log::discard_usage());
        return 2;
    };
    if relay_log::parse_relaunch_cause(cause).is_none() {
        eprintln!("{}", relay_log::discard_usage());
        return 2;
    }
    let root = match relay_core::inbox::require_inbox(std::path::Path::new(root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            return 2;
        }
    };
    if args.iter().any(|a| a == "--detener") {
        if let Err(e) = detener(&root, id, &GitCli) {
            eprintln!("error: {e}");
            return 2;
        }
    }
    match descartar(&root, id, cause, &GitCli) {
        Ok(v) => {
            if args.iter().any(|a| a == "--completo") {
                println!("{v}");
            } else {
                println!("{}", crate::dev_worktree::resumir(v, &root));
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            2
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn buzon() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join(".lanzar")).expect("cola");
        dir
    }

    fn encolar(dir: &std::path::Path, id: &str, estado: &str) {
        let datos = serde_json::json!({
            "id": id,
            "ticket": "T-1",
            "pm": "PM-x",
            "status": estado,
            "project": "/repo",
            "prompt": "/tmp/p.md",
        });
        std::fs::write(
            dir.join(".lanzar").join(format!("{id}.json")),
            datos.to_string(),
        )
        .expect("pedido");
    }

    /// Un pedido «encolado» nunca lanzó: se descarta igual que pending o
    /// blocked y no deja fila en la cola.
    #[test]
    fn descartar_encolado_retira_solo_la_fila() {
        let dir = buzon();
        let root = dir.path();
        encolar(root, "P-1", "encolado");
        descartar_pendiente(root, "P-1", "ya no va", "duplicado").expect("descarta");
        assert!(
            !root.join(".lanzar").join("P-1.json").exists(),
            "la fila encolada se retira"
        );
        let entrada = relay_log::queue_entry_at(root, "P-1");
        assert!(
            entrada.is_none_or(|e| e.suffix == ".json.discarded"),
            "no queda fila viva en la cola"
        );
    }
}
