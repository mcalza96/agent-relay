//! `relay dev_worktree descartar <root> --pedido ID --causa CAUSA [--detener]`
//! (RUST-66 step 2, MD-4; RELANZAR-MOTIVO): retires a request that will not be integrated.
//! Port of `worktree/close.py::descartar`, `_descartar_pendiente`,
//! and `worktree/delivery.py::abort`:
//!
//! - never launched (`.json`/`.json.blocked` pending or blocked) → renamed
//!   `.json.discarded` with its cause, projected so the cause lands in the
//!   transition event;
//! - launched without a delivery (or a stub without commit) → the worktree
//!   and branch are retired and the receipt is written `descartado` with its
//!   cause;
//! - delivered or superseded → same retirement over the delivered commit,
//!   with the preview worktree too.
//!
//! The cause comes from the closed relaunch list only
//! (`relay_log::relaunch_cause`): no free text. The receipt keeps the cause
//! under both `causa` (the accounting key the per-day reader counts) and
//! `motivo` (the legacy key summaries display).
//!
//! `--detener` first stops the dev through its harness; the discard runs
//! only with proof of exit.

use crate::args::flag;
use relay_core::json::texto;
use relay_core::proceso::{Detencion, Fuente};
use relay_engine::cierre_git::marker_coincide;
use relay_engine::cierre_pasos::{borrar_rama_si_libre, preview_extra, retirar_worktree};
use relay_engine::consumidor::ahora_iso;
use relay_engine::delivery::{live_entry, resolve};
use relay_engine::lanzamiento::entrada;
use relay_engine::sesion_dev::{exigir_idle, harness_propio};
use relay_engine::stuck::{self, DISCARDED_STATUS};
use relay_git::arbol::{Git, GitCli};
use relay_request::candado::candado_lanzar;
use relay_request::identidad::IDENTIDAD;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::retiro::{motivo_pedido_vivo, PedidoVivo};
use relay_request::worktree_marca::metadata;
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
fn matar(pid: i64) -> Detencion {
    match i32::try_from(pid) {
        Ok(pid) => relay_core::proceso::terminar_arbol(pid),
        // Out of i32 range is no live process (`viva_i64` reads it dead).
        Err(_) => Detencion::Probada(Fuente::Ausente),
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
    let sin_prueba: Vec<String> = hecho
        .duenos
        .into_iter()
        .filter(|p| *p > 0)
        .filter_map(|pid| match matar(pid) {
            Detencion::Probada(_) => None,
            Detencion::SinPrueba(razon) => Some(format!("{pid}: {razon}")),
        })
        .collect();
    if sin_prueba.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "los dueños de la cola no murieron con prueba: {}",
            sin_prueba.join("; ")
        ))
    }
}

/// A never-launched request leaves the launch queue (`_descartar_pendiente`)
/// with its closed cause (RELANZAR-MOTIVO): the stub receipt goes terminal
/// first through the shared discard, then the discarded marker is written
/// through the receipt writer carrying both `motivo` (display) and `causa`,
/// so the projection lands the cause in the transition event. The consumed
/// queue file is retired after.
fn descartar_pendiente(
    root: &Path,
    id: &str,
    motivo: &str,
    cause: &str,
    nota: Option<&str>,
) -> Result<Value, String> {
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
        if let Some(actual) = relay_log::receipt_at(root, id) {
            return descartar_huerfano(root, id, cause, nota, actual);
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
    if let Some(nota) = nota {
        datos.insert("nota".into(), nota.into());
    }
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
fn descartar_huerfano(
    root: &Path,
    id: &str,
    cause: &str,
    nota: Option<&str>,
    actual: Value,
) -> Result<Value, String> {
    let estado = relay_log::consultas::normalizar(texto(&actual, "status"));
    if relay_log::consultas::es_final(estado) {
        // Already terminal: no-op with its receipt, but the remains still
        // retire (CAUSAS-Y-DESCARTE 19:00/19:30).
        return retirar_terminal(root, &GitCli, id, &actual);
    }
    match estado {
        "verified" => Err("entrega verificada sin lanzamiento: ciérrala con cerrar".into()),
        "en_gate" if gate_vivo(root, id) => {
            Err("su gate corre o está en cola; espera el veredicto".into())
        }
        _ => escribir_descartado(root, id, cause, nota, Map::new(), Some(actual)),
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
    escribir_descartado(root, id, cause, None, Map::new(), None)?;
    Ok(())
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

/// The one retire path of an already-terminal receipt (CAUSAS-Y-DESCARTE
/// 19:00/19:30): a repeated `descartar`/`cerrar` on a closed, discarded or
/// superseded order retires its directory and branch instead of returning
/// success without effect. The branch goes only when its tip is safe
/// ([`retirar_restos`]); a marker that names another order still refuses,
/// a missing marker does not. Returns the receipt with any kept branches.
pub(crate) fn retirar_terminal(
    root: &Path,
    git: &dyn Git,
    id: &str,
    data: &Value,
) -> Result<Value, String> {
    // The launch entry carries every identity field the marker check
    // reads; the receipt's own fields fill whatever it lacks.
    let mut map = entrada(root, id, git)
        .ok()
        .and_then(|e| e.as_object().cloned())
        .unwrap_or_default();
    map.entry("id".to_string())
        .or_insert_with(|| Value::String(id.to_string()));
    for k in ["project", "branch", "directory"] {
        if let Some(v) = data.get(k).filter(|v| !v.is_null()) {
            map.insert(k.into(), v.clone());
        }
    }
    let entry = Value::Object(map);
    let dir = Path::new(texto(&entry, "directory"));
    let project = PathBuf::from(texto(&entry, "project"));
    if dir.as_os_str().is_empty() || project.as_os_str().is_empty() {
        return Ok(con_ramas(data.clone(), &[]));
    }
    if dir.exists() {
        if let Some(marca) = metadata(dir)? {
            if !marker_coincide(Some(&marca), &entry) {
                return Err("metadata no coincide".into());
            }
        }
    }
    let tip = resolve(git, &project, texto(data, "commit"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            git.correr(
                &project,
                &[
                    "rev-parse",
                    &format!("refs/heads/{}^{{commit}}", texto(&entry, "branch")),
                ],
            )
            .ok()
            .map(|s| s.trim().to_string())
        });
    let extra = preview_extra(git, &entry, data).ok().flatten();
    let conservadas = retirar_restos(root, git, &entry, tip.as_deref(), extra.as_deref())?;
    Ok(con_ramas(data.clone(), &conservadas))
}

/// The terminal receipt write every discard path shares: status and closed
/// cause from [`stuck::discard_fields`], plus this path's clock stamp and any
/// extra identity fields the caller carries. `causa` is the accounting key
/// the per-day reader counts; `motivo` mirrors it for legacy display.
fn escribir_descartado(
    root: &Path,
    id: &str,
    cause: &str,
    nota: Option<&str>,
    extra: Map<String, Value>,
    esperado: Option<Value>,
) -> Result<Value, String> {
    let mut datos = stuck::discard_fields(cause);
    datos.remove("status");
    datos.insert("causa".into(), cause.into());
    // The PM's text is a note, never the cause: the cause was derived from
    // the recorded fact (CAUSA-DERIVADA).
    if let Some(nota) = nota {
        datos.insert("nota".into(), nota.into());
    }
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

/// Pre-delivery exit (`delivery.abort`) and the `descartado` receipt. The
/// launch lock covers the receipt check, the retirement and the `descartado`
/// write, so a concurrent delivery cannot slip between the check and the
/// write.
fn sin_entrega(
    root: &Path,
    id: &str,
    cause: &str,
    nota: Option<&str>,
    git: &dyn Git,
) -> Result<Value, String> {
    let (target_liberado, conservadas) = {
        let _candado = candado_lanzar(root)?;
        let entry = entrada(root, id, git)?;
        // FUENTE-UNICA-R4: a delivery is a non-stub receipt (row first),
        // not the legacy file the projector no longer writes.
        if relay_log::receipt_at(root, id).is_some_and(|d| !es_stub(&d)) {
            return Err(
                "el pedido ya tiene una entrega con commit; no se aborta: usa descartar o cerrar"
                    .into(),
            );
        }
        let project = PathBuf::from(texto(&entry, "project"));
        let liberado = free_kept_build_dirs(&project, Path::new(texto(&entry, "directory")));
        exigir_idle(root, &entry, None, &harness_propio(&project))?;
        if !Path::new(texto(&entry, "directory")).exists() {
            // ENCOLADO-HUERFANO: an `encolado` stub that never got its
            // worktree has no dev to stop and nothing to retire. Neither
            // has a launched request whose worktree is gone and whose dev
            // is idle (checked above): a descartar killed after removing
            // the worktree left it `lanzado` for good, blocking every
            // retry of its ticket (DESCARTAR-IDEMPOTENTE, 2026-12-17).
            // Both go terminal below; the branch is kept.
            (liberado, Vec::new())
        } else {
            let entry = live_entry(entry)?;
            let rama = format!("refs/heads/{}^{{commit}}", texto(&entry, "branch"));
            let tip = git.correr(&project, &["rev-parse", &rama]).ok();
            let conservadas =
                retirar_restos(root, git, &entry, tip.as_deref().map(str::trim), None)?;
            (liberado, conservadas)
        }
    };
    let entry = entrada(root, id, git)?;
    if let Some(data) = relay_log::receipt_at(root, id).filter(|d| !es_stub(d)) {
        if relay_log::consultas::normalizar(texto(&data, "status")) == "discarded" {
            return retirar_terminal(root, git, id, &data);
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
    campos.insert("target_liberado".into(), target_liberado.into());
    let hecho = escribir_descartado(root, id, cause, nota, campos, None)?;
    Ok(con_ramas(hecho, &conservadas))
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
fn con_entrega(
    root: &Path,
    id: &str,
    cause: &str,
    nota: Option<&str>,
    git: &dyn Git,
) -> Result<Value, String> {
    let entry = entrada(root, id, git)?;
    let data = relay_log::receipt_at(root, id).ok_or("falta una entrega con commit")?;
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
        // Terminal states are a no-op with their receipt — and the remains
        // retire through the one path instead of surviving a success
        // (CAUSAS-Y-DESCARTE 19:00/19:30). `discarded` already landed its
        // cause; `closed` keeps its own receipt untouched.
        "discarded" | "closed" => return retirar_terminal(root, git, id, &data),
        "verified" => {
            let v = texto(&data, "verified");
            return Err(format!(
                "entrega verificada en {v}: termina el cierre con cerrar --pedido {id} \
                 --integrado {v} (relay dev_worktree cerrar {} --pedido {id} --integrado {v} \
                 --sincronizar)",
                root.display()
            ));
        }
        "delivered" => {}
        "superseded" => {}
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
        return escribir_descartado(root, id, cause, nota, Map::new(), Some(data))
            .map(|hecho| con_ramas(hecho, &[]));
    }
    let project = PathBuf::from(texto(&entry, "project"));
    let target_liberado = free_kept_build_dirs(&project, Path::new(texto(&entry, "directory")));
    let tip = resolve(git, &project, texto(&data, "commit"))?;
    if estado != "superseded" && relay_git::en_main(git, &project, &tip) {
        return Err("el commit entregado ya está integrado en main: usa cerrar".into());
    }
    exigir_idle(root, &entry, Some(&data), &harness_propio(&project))?;
    let dir = Path::new(texto(&entry, "directory"));
    if dir.exists() {
        let marca = metadata(dir)?;
        if marca.is_some() && !marker_coincide(marca.as_ref(), &entry) {
            return Err("metadata no coincide".into());
        }
        if marca.is_none() {
            // A failed preparation can leave an empty dir (no `.git`, no
            // marker): it is not someone else's worktree, so it is removed
            // instead of blocking the discard forever.
            let vacio = std::fs::read_dir(dir)
                .map(|mut d| d.next().is_none())
                .unwrap_or(false);
            if !vacio {
                return Err("metadata no coincide".into());
            }
            std::fs::remove_dir(dir).map_err(|e| e.to_string())?;
        }
    }
    let extra = preview_extra(git, &entry, &data)?;
    let conservadas = retirar_restos(root, git, &entry, Some(&tip), extra.as_deref())?;
    let mut extra_campos = Map::new();
    extra_campos.insert("target_liberado".into(), target_liberado.into());
    let hecho = escribir_descartado(root, id, cause, nota, extra_campos, Some(data))?;
    Ok(con_ramas(hecho, &conservadas))
}

/// Retires request `id` with `motivo`; idempotent.
/// `--detener` (`state._detener`): stops the dev through the one harness
/// door ([`relay_harness::fabrica::detener_de_recibo`]) and records the
/// durable stop state on the receipt: `deteniendo` before the attempt,
/// `detenido` only with proof, `detencion_incierta` with the reason when
/// there is none. A request never launched has nothing to stop.
///
/// The receipt's session is what stops the dev: service devs leave no run
/// process of their own, so an empty process table never ends this early.
/// Children and grandchildren are interrupted with it inside the harness.
pub(crate) fn detener(root: &Path, id: &str, git: &dyn Git) -> Detencion {
    let entry = match entrada(root, id, git) {
        Err(e) if e == SIN_LANZAMIENTO => return Detencion::Probada(Fuente::Ausente),
        Err(e) => return Detencion::SinPrueba(e),
        Ok(entry) => entry,
    };
    let project = PathBuf::from(texto(&entry, "project"));
    let propio = harness_propio(&project);
    let harness = relay_engine::sesion_dev::harness_de(&entry, &propio).to_string();
    let sesion = texto(&entry, "session").to_string();
    // The one stop door, shared with the motor's effect.
    relay_engine::detencion::detener(root, id, &harness, &sesion, &entry)
}

pub fn descartar(root: &Path, id: &str, cause: &str, git: &dyn Git) -> Result<Value, String> {
    descartar_con(root, id, Some(cause), false, git)
}

/// `args` start at `detener`: stops the request's dev through the one stop
/// door and keeps its delivery (no discard). The receipt only gains the
/// stop state (`detencion`), never a new status.
pub fn run_detener(args: &[String]) -> i32 {
    let root = args
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(i, a)| (!a.starts_with("--") && args[i - 1] != "--pedido").then_some(a));
    let (Some(root), Some(id)) = (root, flag(args, "--pedido")) else {
        eprintln!("uso: relay dev_worktree detener <root> --pedido ID");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(std::path::Path::new(root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            return 2;
        }
    };
    match detener(&root, id, &GitCli) {
        Detencion::Probada(_) => {
            println!("{}", serde_json::json!({"id": id, "detencion": "detenido"}));
            0
        }
        Detencion::SinPrueba(razon) => {
            eprintln!("error: detención sin prueba del pedido {id}: {razon}");
            2
        }
    }
}

/// The session of the request, receipt first then launch record: the watcher
/// log is keyed by it.
fn sesion_del_pedido(root: &Path, id: &str, git: &dyn Git) -> String {
    let del_recibo = relay_log::receipt_at(root, id)
        .and_then(|r| r.get("session").and_then(Value::as_str).map(str::to_string));
    del_recibo
        .or_else(|| {
            entrada(root, id, git)
                .ok()
                .and_then(|e| e.get("session").and_then(Value::as_str).map(str::to_string))
        })
        .unwrap_or_default()
}

/// Discards `id`, deriving the cause from the recorded fact
/// (CAUSA-DERIVADA): a watcher cut, the provider error text, a stuck sweep
/// or a requested stop wins over the PM's text, which lands as `nota`. With
/// no recorded fact the legacy PM cause is kept, and without one either the
/// discard refuses with the usage.
pub fn descartar_con(
    root: &Path,
    id: &str,
    causa_pm: Option<&str>,
    detener: bool,
    git: &dyn Git,
) -> Result<Value, String> {
    let explicita = match causa_pm.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => Some(
            relay_log::parse_revision_cause(c)
                .ok_or_else(relay_log::discard_usage)?
                .to_string(),
        ),
        None => None,
    };
    let recibo_actual = relay_log::receipt_at(root, id);
    // A receipt pointing at its successor was replaced, not lost.
    let reemplazo = recibo_actual
        .as_ref()
        .is_some_and(|r| r.get("superseded_by").is_some());
    let hechos = relay_log::causa_derivada::hechos(
        recibo_actual.as_ref(),
        relay_log::causa_derivada::corte_del_vigia(root, &sesion_del_pedido(root, id, git)),
        detener,
        reemplazo,
    );
    let derivada = relay_log::causa_derivada::derivar(&hechos).map(|c| c.nombre().to_string());
    // The cause already recorded on the receipt (a `Caido` event, a swept
    // discard) is a fact too: a repeated discard reuses it instead of asking
    // the PM to type one by hand.
    let guardada = recibo_actual
        .as_ref()
        .and_then(|r| r.get("causa"))
        .and_then(Value::as_str)
        .filter(|c| {
            relay_log::parse_revision_cause(c).is_some()
                || relay_log::causa_derivada::es_derivada(c)
        })
        .map(str::to_string);
    let (cause, nota) = match (derivada, explicita) {
        (Some(derivada), Some(pm)) => (derivada, Some(pm)),
        (Some(derivada), None) => (derivada, None),
        (None, Some(pm)) => (pm, None),
        (None, None) => match guardada {
            Some(guardada) => (guardada, None),
            None => return Err(relay_log::discard_usage()),
        },
    };
    let cause = cause.as_str();
    let nota = nota.as_deref();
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
                .filter(|c| {
                    relay_log::parse_revision_cause(c).is_some()
                        || relay_log::causa_derivada::es_derivada(c)
                });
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
            Ok(_) => {
                let ruta = recibo(root, id);
                // FUENTE-UNICA-R4: presence is the receipt (row first via
                // `leer_recibo`), not the legacy file: since the write cut
                // a terminalized receipt lives only in the table, and a
                // retry must still see it (idempotent discard).
                let actual = relay_log::receipt_at(root, id);
                let stub = actual.as_ref().is_some_and(es_stub);
                if stub && ruta.exists() {
                    std::fs::remove_file(&ruta).map_err(|e| e.to_string())?;
                }
                Some(actual.is_none_or(|d| es_stub(&d)))
            }
        }
    };
    let Some(sin_recibo) = sin_recibo else {
        let hecho = descartar_pendiente(root, id, cause, cause, nota)?;
        // TABLERO-AL-DIA: el descarte pone al día la fila del ticket con la
        // misma derivación de `status sincronizar`. Fail-open.
        crate::status::refrescar_ticket(
            &relay_config::gestion_de(root),
            &crate::status::ticket_de(root, id),
        );
        return Ok(hecho);
    };
    let hecho = if sin_recibo {
        sin_entrega(root, id, cause, nota, git)?
    } else {
        con_entrega(root, id, cause, nota, git)?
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
    let (Some(root), Some(id)) = (root, flag(args, "--pedido")) else {
        eprintln!("{}", relay_log::discard_usage());
        return 2;
    };
    // The cause is optional now: the engine derives it from the recorded
    // fact. An explicit text is still validated (a typo must not pass).
    let causa = flag(args, "--causa");
    if causa.is_some_and(|c| relay_log::parse_revision_cause(c).is_none()) {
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
    let detener_pedido = args.iter().any(|a| a == "--detener");
    if detener_pedido {
        if let Detencion::SinPrueba(razon) = detener(&root, id, &GitCli) {
            eprintln!(
                "error: detención sin prueba del pedido {id}: {razon}\n\
                 no se descarta: el cupo y el worktree siguen tomados hasta resolverlo"
            );
            return 2;
        }
    }
    match descartar_con(&root, id, causa, detener_pedido, &GitCli) {
        Ok(v) => {
            if args.iter().any(|a| a == "--completo") {
                println!("{v}");
            } else {
                println!("{}", crate::dev_worktree::resumir(v, &root));
            }
            0
        }
        // A usage refusal (no cause and no recorded fact to derive one)
        // answers the exact usage alone, like every other bad invocation.
        Err(e) if e == relay_log::discard_usage() => {
            eprintln!("{e}");
            2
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

    /// The CLI never names a harness: the factory owns the name map.
    #[test]
    fn la_cli_no_nombra_harness() {
        let fuente = include_str!("dev_worktree_descartar.rs");
        let prohibido = ["open", "code"].concat();
        assert!(
            !fuente.contains(&prohibido),
            "la CLI vuelve a nombrar un harness; usa fabrica::detener_con"
        );
    }

    /// Ratchet de `SinPrueba` (DETENER-CON-PRUEBA): un llamador que acepta la
    /// detención sin prueba se anota con la marca de abajo y entra a esta
    /// lista, que solo baja. Cada entrada es un motivo, uno por línea anotada.
    const ACEPTAN_SINPRUEBA: &[&str] = &[
        "consumidor: el evento ya terminó y nadie reintenta desde ahí",
        "vigia: el plazo ya se cortó y nadie reintenta desde ahí",
        "merge_encolar: el dueño reemplazado ya no es de este pedido (encolar)",
        "merge_encolar: el dueño reemplazado ya no es de este pedido (firmar)",
        "gate runner: hijo propio del gate que ya pasó su tope",
    ];

    #[test]
    fn los_llamadores_que_aceptan_sinprueba_solo_bajan() {
        let fuentes = [
            (
                "crates/relay-cli/src/cmd/dev_worktree_descartar.rs",
                include_str!("dev_worktree_descartar.rs"),
            ),
            (
                "crates/relay-cli/src/cmd/dev_worktree_entregar_pasos.rs",
                include_str!("dev_worktree_entregar_pasos.rs"),
            ),
            (
                "crates/relay-engine/src/efectos_motor.rs",
                include_str!("../../../relay-engine/src/efectos_motor.rs"),
            ),
            (
                "crates/relay-engine/src/consumidor.rs",
                include_str!("../../../relay-engine/src/consumidor.rs"),
            ),
            (
                "crates/relay-engine/src/lanzador/vigia.rs",
                include_str!("../../../relay-engine/src/lanzador/vigia.rs"),
            ),
            (
                "crates/relay-engine/src/merge_encolar.rs",
                include_str!("../../../relay-engine/src/merge_encolar.rs"),
            ),
            (
                "crates/relay-gate/src/runner.rs",
                include_str!("../../../relay-gate/src/runner.rs"),
            ),
            (
                "crates/relay-harness/src/sesion.rs",
                include_str!("../../../relay-harness/src/sesion.rs"),
            ),
            (
                "crates/relay-avisos/src/limpieza.rs",
                include_str!("../../../relay-avisos/src/limpieza.rs"),
            ),
            (
                "crates/relay-dist/src/firma.rs",
                include_str!("../../../relay-dist/src/firma.rs"),
            ),
        ];
        let mut anotados = Vec::new();
        let marca = ["candado-detencion", "acepta-sin-prueba"].join(": ");
        for (ruta, fuente) in fuentes {
            for _ in fuente.lines().filter(|l| l.contains(&marca)) {
                anotados.push(ruta);
            }
        }
        assert!(
            anotados.len() <= ACEPTAN_SINPRUEBA.len(),
            "un llamador nuevo acepta SinPrueba sin bajar la lista: {anotados:?}"
        );
    }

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
        descartar_pendiente(root, "P-1", "ya no va", "duplicado", None).expect("descarta");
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

    /// CAUSAS-Y-DESCARTE: the cause of a review return is a discard cause
    /// too, so a request returned by `revision-calidad` is discarded with its
    /// real cause instead of forcing a different one.
    #[test]
    fn descartar_acepta_la_causa_de_revision() {
        let dir = buzon();
        let root = dir.path();
        encolar(root, "P-2", "encolado");
        let hecho = descartar_con(
            root,
            "P-2",
            Some("revision-calidad"),
            false,
            &relay_git::arbol::FalsoGit::default(),
        )
        .expect("la causa de revisión se acepta");
        assert_eq!(hecho["causa"], "revision-calidad");
    }
}
