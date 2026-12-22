//! Steps of `relay dev_worktree cerrar --pedido` (RUST-66 step 2, MD-4):
//! ports of `close._ya_cerrado`, `_releer_ya_cerrado`, `_preview_extra`,
//! `state.cabeza_o_huerfano`, `retire_with`, `_manual`
//! and `branch_guard.delete_branch_if_free` (porcelain guard only, as `close`
//! called it).

use relay_core::json::texto;
use relay_engine::delivery::dirty;
use relay_engine::recursos::{terminate_inside, ProcessTable, SystemProcesses};
use relay_engine_base::lanzamiento::ubicacion;
use relay_git::arbol::Git;
use relay_request::close::verificar_cierre;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::retiro::{guardia_porcelana, PedidoVivo};
use relay_request::worktree_marca::{gitdir, metadata};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A `closed` receipt: success untouched when its `verified` is in `sha`.
pub fn ya_cerrado(git: &dyn Git, project: &Path, data: Value, sha: &str) -> Result<Value, String> {
    let verificado = Some(texto(&data, "verified")).filter(|v| !v.is_empty());
    let en_main = match verificado {
        Some(v) => relay_git::ancestro(git, project, v, sha).map_err(|e| e.to_string())?,
        None => false,
    };
    verificar_cierre(verificado, sha, en_main).map_err(|e| e.to_string())?;
    Ok(data)
}

/// Re-read before each final transition: another close that won returns its receipt.
pub fn releer_ya_cerrado(
    git: &dyn Git,
    root: &Path,
    id: &str,
    project: &Path,
    sha: &str,
) -> Result<Option<Value>, String> {
    match relay_log::receipt_at(root, id) {
        Some(actual) if texto(&actual, "status") == "closed" => {
            ya_cerrado(git, project, actual, sha).map(Some)
        }
        _ => Ok(None),
    }
}

/// Moves the receipt to `a`, merging `datos`; `esperado` is the CAS photo.
pub fn transicionar(
    root: &Path,
    id: &str,
    a: &str,
    datos: Map<String, Value>,
    esperado: Option<Value>,
) -> Result<Value, String> {
    let cambio = Cambio {
        a: Some(a.to_string()),
        datos,
        esperado,
        ..Cambio::default()
    };
    recibo_escritor::actualizar(root, id, &cambio, "cerrar")
}

/// Whether the merge of `id` is already recorded, by its receipt or by its
/// stored projection.
fn merge_registrado(root: &Path, id: &str, foto: &Value) -> bool {
    crate::reconciliar::mergeado(foto)
        || relay_core::ids::PedidoId::nuevo(id)
            .ok()
            .zip(relay_log::connect_if_present(&relay_log::ruta_db(root)))
            .and_then(|(pid, base)| relay_log::proyeccion::leer(&base, &pid).ok().flatten())
            .is_some_and(|p| matches!(p.estado(), relay_core::estado::Estado::Mergeado))
}

/// Moves the receipt to `verified` over the photo `foto`; an order already
/// merged stays `mergeado` (the table never takes it back to review) and only
/// gains the fields. When the photo no longer holds because another close
/// already won, answers that close's receipt instead of failing; any other
/// collision stays an error.
pub fn verificar_o_releer(
    git: &dyn Git,
    root: &Path,
    id: &str,
    project: &Path,
    sha: &str,
    cambios: Map<String, Value>,
    foto: Value,
) -> Result<Option<Value>, String> {
    let destino = if merge_registrado(root, id, &foto) {
        "mergeado"
    } else {
        "verified"
    };
    match transicionar(root, id, destino, cambios, Some(foto)) {
        Ok(_) => Ok(None),
        Err(e) => releer_ya_cerrado(git, root, id, project, sha)?
            .map(Some)
            .ok_or(e),
    }
}

/// The worktree's HEAD, or an orphan (HEAD on a missing ref) when `permitir`.
/// When `permitir` the delivered tip is already in main, so merge-step
/// residue must not block the close: merged implies integrado and the
/// forced retire below discards the dirt.
pub fn cabeza_o_huerfano(
    git: &dyn Git,
    dir: &Path,
    permitir: bool,
) -> Result<(Option<String>, bool), String> {
    let Ok(cabeza) = git.correr(dir, &["rev-parse", "HEAD"]) else {
        if !permitir {
            return Err("el worktree tiene cambios sin commit o archivos sin seguimiento".into());
        }
        return Ok((None, true));
    };
    if let Err(e) = dirty(git, dir) {
        if !permitir {
            return Err(e);
        }
    }
    Ok((Some(cabeza.trim().to_string()), false))
}

/// The preview's cwd when it is an extra detached worktree, checked.
pub fn preview_extra(
    git: &dyn Git,
    entry: &Value,
    data: &Value,
) -> Result<Option<PathBuf>, String> {
    let Some(preview) = data.get("preview").filter(|p| p.is_object()) else {
        return Ok(None);
    };
    let cwd = texto(preview, "cwd");
    if cwd == texto(entry, "directory") || !Path::new(cwd).exists() {
        return Ok(None);
    }
    let dir = Path::new(cwd);
    let leer = |args: &[&str]| git.correr(dir, args).map(|s| s.trim().to_string()).ok();
    if gitdir(dir).is_none()
        || metadata(dir).map_or(true, |m| m.is_some())
        || leer(&["rev-parse", "--abbrev-ref", "HEAD"]).as_deref() != Some("HEAD")
        || leer(&["rev-parse", "HEAD"]).as_deref() != Some(texto(preview, "sha"))
    {
        return Err("el worktree de preview cambió; se conserva".into());
    }
    Ok(Some(dir.to_path_buf()))
}

/// Removes the worktree (and its own `target/`); `forzado` removes it dirty.
/// A refused plain remove locks it «cierre incompleto» and fails. Processes
/// living under `dir` are ended first, best-effort
/// (`retire_with`).
pub fn retirar_worktree(
    git: &dyn Git,
    project: &Path,
    dir: &Path,
    forzado: bool,
) -> Result<(), String> {
    retire_with(git, project, dir, forzado, &SystemProcesses)
}

/// Deletes `referencia` at `tip` unless another checkout holds it. A tip
/// that lives only locally (outside `origin/main` and every other remote
/// ref) is never deleted: the branch stays with one line saying why.
/// Returns whether the branch was deleted.
pub fn borrar_rama_si_libre(
    git: &dyn Git,
    project: &Path,
    referencia: &str,
    tip: &str,
    excluir: &Path,
) -> Result<bool, String> {
    let porcelana = git
        .correr(project, &["worktree", "list", "--porcelain"])
        .map_err(|e| e.to_string())?;
    let excluir = excluir.to_string_lossy();
    if let Some(ajeno) = guardia_porcelana(&porcelana, referencia, Some(&excluir)) {
        eprintln!("no se borra {referencia}: sigue en checkout en {ajeno}");
        return Ok(false);
    }
    // The recorded tip may be stale (the branch moved since it was read):
    // what would actually be deleted is the current head.
    let actual = git
        .correr(project, &["rev-parse", "--verify", referencia])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if actual.is_empty() {
        return Ok(true);
    }
    let movida = actual != tip;
    if !relay_git::punta_a_salvo(git, project, &actual) {
        if movida {
            eprintln!(
                "no se borra {referencia} (tip {actual}, avanzó de {tip}): el tip no está en \
                 origin/main ni en ninguna rama remota; se conserva la rama"
            );
        } else {
            eprintln!(
                "no se borra {referencia} (tip {tip}): el tip no está en origin/main ni en \
                 ninguna rama remota; se conserva la rama"
            );
        }
        return Ok(false);
    }
    git.correr(project, &["update-ref", "-d", referencia, &actual])
        .map(|_| true)
        .map_err(|e| e.to_string())
}

/// Receipts that no longer hold anything, for [`pedidos_vivos`].
const TERMINALES: [&str; 3] = ["discarded", "superseded", "dropped"];

/// Requests whose receipts still hold a branch (`branch_guard._motivo_pedido_vivo`):
/// every receipt but the terminal ones. The one gather every retire path
/// consults before deleting a branch.
pub fn pedidos_vivos(root: &Path) -> Vec<PedidoVivo> {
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

/// Projects this inbox already knows: launches, receipts, queue and lines.
/// Receipts come from the table first (`recibos_con_ruta`, live file or
/// archived only when the row is missing) and the queue stubs from the
/// relay-log walk; only the line files stay a local read (step 8 owns the
/// lines, like the launch log).
fn proyectos(root: &Path) -> Vec<String> {
    let mut vistos: Vec<String> = Vec::new();
    let agrega = |vistos: &mut Vec<String>, proyecto: &str| {
        if !proyecto.is_empty() && !vistos.iter().any(|x| x == proyecto) {
            vistos.push(proyecto.to_string());
        }
    };
    for v in relay_log::launches_at(root) {
        agrega(&mut vistos, texto(&v, "project"));
    }
    for (_, _, datos) in relay_log::receipts_with_path_at(root) {
        agrega(&mut vistos, texto(&datos, "project"));
    }
    for proyecto in relay_log::proyectos_cola(root) {
        agrega(&mut vistos, &proyecto);
    }
    vistos
}

/// The entry of a managed worktree with no launch nor receipt (DREAM-R1,
/// D-12): only its marker brings project, base and directory.
pub fn manual(root: &Path, id: &str) -> Option<Value> {
    proyectos(root).into_iter().find_map(|project| {
        let (dir, rama) = ubicacion(Path::new(&project), id);
        let meta = metadata(&dir).ok().flatten()?;
        let d = dir.to_string_lossy();
        let coincide = [
            ("id", id),
            ("project", &project),
            ("branch", &rama),
            ("directory", &d),
        ]
        .iter()
        .all(|(k, v)| texto(&meta, k) == *v);
        (coincide && !texto(&meta, "base").is_empty()).then(|| {
            serde_json::json!({"id": id, "project": project, "branch": rama,
                "base": texto(&meta, "base"), "gestion": meta.get("gestion"),
                "directory": d})
        })
    })
}

/// Whether `dir` may be taken directly after a failed `worktree remove`:
/// no `.git`, under this project's managed worktrees root, and absent from
/// `git worktree list`. Fail-closed on any doubt (unknown root, unlistable
/// worktrees): a failed remove must never delete an arbitrary directory.
fn es_resto_sin_registro(git: &dyn Git, project: &Path, dir: &Path) -> bool {
    if dir.join(".git").exists() {
        return false;
    }
    let canon = |p: &Path| relay_core::fs::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    let dir_c = canon(dir);
    // Both roots count while the legacy one drains (the list is owned
    // by `relay_core::fs`): a leftover may stand in either folder.
    let bajo_raiz = relay_core::fs::worktrees_roots(project)
        .iter()
        .map(|r| canon(r))
        .any(|raiz| dir_c != raiz && dir_c.starts_with(&raiz));
    if !bajo_raiz {
        return false;
    }
    match git.correr(project, &["worktree", "list", "--porcelain"]) {
        Ok(out) => !out
            .lines()
            .filter_map(|l| l.strip_prefix("worktree "))
            .any(|l| canon(Path::new(l)) == dir_c),
        Err(_) => false,
    }
}

/// Removes the worktree (and its own `target/`); `forzado` removes it dirty.
/// A refused plain remove locks it and fails. Processes under `dir` die first.
pub fn retire_with(
    git: &dyn Git,
    project: &Path,
    dir: &Path,
    forzado: bool,
    ps: &dyn ProcessTable,
) -> Result<(), String> {
    terminate_inside(dir, ps, Duration::from_millis(250));
    // Hand seeded dependency folders back to the deposit before the tree
    // goes (best-effort: a folder that does not verify stays and is
    // deleted with the worktree below).
    let devs_maquina = relay_engine_base::cupo::cupo_maquina(
        relay_core::entorno::agent_relay_dir().as_deref(),
        relay_engine_base::cupo::Tipo::Dev,
    );
    relay_gate::tree::return_worktree_dependencies(project, dir, devs_maquina);
    let _ = std::fs::remove_dir_all(dir.join("target"));
    if !dir.exists() {
        return Ok(());
    }
    let d = dir.to_string_lossy();
    let _ = git.correr(project, &["worktree", "unlock", &d]);
    let mut args = vec!["worktree", "remove"];
    if forzado {
        args.push("--force");
    }
    args.push(&d);
    match git.correr(project, &args) {
        Ok(_) => Ok(()),
        Err(e) => {
            // A leftover plain directory (no `.git`, never a registered
            // worktree) is not git's to remove: take it directly and prune
            // stale registrations (CAUSAS-Y-DESCARTE: one retire path, with
            // or without a dev marker). Only a managed worktree of this
            // project qualifies; anything else keeps lock-and-fail below.
            if es_resto_sin_registro(git, project, dir) {
                std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
                let _ = git.correr(project, &["worktree", "prune"]);
                return Ok(());
            }
            let lock = ["worktree", "lock", "--reason", "cierre incompleto", &d];
            let _ = git.correr(project, &lock);
            Err(e.to_string())
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use relay_git::arbol::FalsoGit;

    #[test]
    fn an_orphan_head_only_passes_when_the_tip_is_in_main() {
        let git = FalsoGit::default();
        assert_eq!(
            cabeza_o_huerfano(&git, Path::new("/wt"), true),
            Ok((None, true))
        );
        assert!(cabeza_o_huerfano(&git, Path::new("/wt"), false)
            .is_err_and(|e| e.contains("cambios sin commit")));
    }

    #[test]
    fn merged_tip_ignores_merge_step_residue() {
        let dirty_wt = || {
            FalsoGit::default()
                .con("rev-parse HEAD", Ok("abc1234\n"))
                .con(
                    "status --porcelain --untracked-files=all :!target/",
                    Ok(" M crates/relay-request/src/lineas.rs\n"),
                )
        };
        assert!(cabeza_o_huerfano(&dirty_wt(), Path::new("/wt"), false)
            .is_err_and(|e| e.contains("[regla:limpio]")));
        assert_eq!(
            cabeza_o_huerfano(&dirty_wt(), Path::new("/wt"), true),
            Ok((Some("abc1234".to_string()), false))
        );
    }

    #[test]
    fn a_closed_receipt_needs_its_verified_inside_the_integrated_sha() {
        let git = FalsoGit::default().con("merge-base --is-ancestor v1 s1", Ok(""));
        let data = serde_json::json!({"status": "closed", "verified": "v1"});
        assert!(ya_cerrado(&git, Path::new("/p"), data.clone(), "s1").is_ok());
        let sin = serde_json::json!({"status": "closed"});
        assert!(ya_cerrado(&git, Path::new("/p"), sin, "s1")
            .is_err_and(|e| e.contains("el recibo sigue verified")));
    }

    #[test]
    fn the_branch_stays_while_another_checkout_holds_it() {
        let git = FalsoGit::default().con(
            "worktree list --porcelain",
            Ok("worktree /otro\nHEAD t\nbranch refs/heads/dev/x\n"),
        );
        assert_eq!(
            borrar_rama_si_libre(
                &git,
                Path::new("/p"),
                "refs/heads/dev/x",
                "t",
                Path::new("/wt")
            ),
            Ok(false)
        );
        let libre = FalsoGit::default()
            .con(
                "worktree list --porcelain",
                Ok("worktree /p\nbranch refs/heads/main\n"),
            )
            .con("rev-parse --verify refs/heads/dev/x", Ok("t\n"))
            .con("rev-parse refs/remotes/origin/main", Ok("m\n"))
            .con("merge-base --is-ancestor t m", Ok(""))
            .con("update-ref -d refs/heads/dev/x t", Ok(""));
        assert_eq!(
            borrar_rama_si_libre(
                &libre,
                Path::new("/p"),
                "refs/heads/dev/x",
                "t",
                Path::new("/wt")
            ),
            Ok(true)
        );
    }

    #[test]
    fn a_local_only_tip_stays_with_its_reason() {
        let git = FalsoGit::default()
            .con(
                "worktree list --porcelain",
                Ok("worktree /p\nbranch refs/heads/main\n"),
            )
            .con("rev-parse --verify refs/heads/dev/x", Ok("t\n"))
            .con("rev-parse refs/remotes/origin/main", Ok("m\n"))
            .con("merge-base --is-ancestor t m", Err(""))
            .con("branch --remotes --contains t", Ok(""));
        assert_eq!(
            borrar_rama_si_libre(
                &git,
                Path::new("/p"),
                "refs/heads/dev/x",
                "t",
                Path::new("/wt")
            ),
            Ok(false)
        );
    }

    #[test]
    fn a_branch_that_moved_goes_only_when_a_remote_has_its_new_head() {
        let base = || {
            FalsoGit::default()
                .con(
                    "worktree list --porcelain",
                    Ok("worktree /p\nbranch refs/heads/main\n"),
                )
                .con("rev-parse --verify refs/heads/dev/x", Ok("n\n"))
                .con("rev-parse refs/remotes/origin/main", Ok("m\n"))
        };
        let integrada = base()
            .con("merge-base --is-ancestor n m", Ok(""))
            .con("update-ref -d refs/heads/dev/x n", Ok(""));
        let borrar = |g: &FalsoGit| {
            borrar_rama_si_libre(
                g,
                Path::new("/p"),
                "refs/heads/dev/x",
                "t",
                Path::new("/wt"),
            )
        };
        assert_eq!(borrar(&integrada), Ok(true));
        // A new head no remote has is kept instead of failing the retire.
        let fuera = base()
            .con("merge-base --is-ancestor n m", Err(""))
            .con("branch --remotes --contains n", Ok(""));
        assert_eq!(borrar(&fuera), Ok(false));
    }

    #[test]
    fn a_close_that_lost_the_race_returns_the_winner_receipt() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let lanzar = dir.path().join(".lanzar");
        std::fs::create_dir(&lanzar).map_err(|e| e.to_string())?;
        let ruta = lanzar.join("p.delivery");
        let git = FalsoGit::default().con("merge-base --is-ancestor v1 s1", Ok(""));
        std::fs::write(&ruta, r#"{"status": "verified", "verified": "v1"}"#)
            .map_err(|e| e.to_string())?;
        assert_eq!(
            releer_ya_cerrado(&git, dir.path(), "p", Path::new("/p"), "s1"),
            Ok(None)
        );
        let ganador = serde_json::json!({"status": "closed", "verified": "v1"});
        std::fs::write(&ruta, ganador.to_string()).map_err(|e| e.to_string())?;
        assert_eq!(
            releer_ya_cerrado(&git, dir.path(), "p", Path::new("/p"), "s1"),
            Ok(Some(ganador))
        );
        Ok(())
    }

    #[test]
    fn a_preview_in_the_request_worktree_is_not_an_extra() {
        let git = FalsoGit::default();
        let entry = serde_json::json!({"directory": "/wt"});
        let data = serde_json::json!({"preview": {"cwd": "/wt", "sha": "s"}});
        assert_eq!(preview_extra(&git, &entry, &data), Ok(None));
        assert_eq!(
            preview_extra(&git, &entry, &serde_json::json!({})),
            Ok(None)
        );
    }

    /// FUENTE-UNICA-R2: known projects come from the table first, files
    /// fill the gaps. A row without any file still names its project; the
    /// archived receipt answers like the live one (the old local walk only
    /// saw live files).
    #[test]
    fn known_projects_come_from_the_table_first() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = dir.path();
        let lanzar = root.join(".lanzar");
        std::fs::create_dir(&lanzar).map_err(|e| e.to_string())?;
        std::fs::write(
            lanzar.join("a.delivery"),
            r#"{"id": "a", "project": "/pa"}"#,
        )
        .map_err(|e| e.to_string())?;
        let archivo = lanzar.join("archivo").join("2026");
        std::fs::create_dir_all(&archivo).map_err(|e| e.to_string())?;
        std::fs::write(
            archivo.join("b.delivery"),
            r#"{"id": "b", "project": "/pb"}"#,
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(lanzar.join("c.json"), r#"{"id": "c", "project": "/pc"}"#)
            .map_err(|e| e.to_string())?;
        let mut vistos = proyectos(root);
        vistos.sort();
        assert_eq!(vistos, ["/pa", "/pb", "/pc"]);
        // A table row without any file still names its project.
        let db = relay_log::ruta_db(root);
        let base = relay_log::conectar(&db).map_err(|e| e.to_string())?;
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('d', '{\"id\": \"d\", \"project\": \"/pd\"}', 'h', '.delivery', '2026-12-01T00:00:00Z')",
            [],
        )
        .map_err(|e| e.to_string())?;
        drop(base);
        let mut vistos = proyectos(root);
        vistos.sort();
        assert_eq!(vistos, ["/pa", "/pb", "/pc", "/pd"]);
        Ok(())
    }

    use {relay_git::arbol::FalsoGit as Falso, std::cell::RefCell};
    /// Rows, signals seen, `[stubborn, deaf, blind]`: ignores SIGTERM, fails signals, fails to list.
    type Rows = Vec<(u32, PathBuf)>;
    struct Fake(RefCell<Rows>, RefCell<Vec<(u32, bool)>>, [bool; 3]);
    impl ProcessTable for Fake {
        fn list(&self) -> Option<Rows> {
            (!self.2[2]).then(|| self.0.borrow().clone())
        }
        fn signal(&self, pid: u32, kill: bool) -> bool {
            self.1.borrow_mut().push((pid, kill));
            (kill || !self.2[0]).then(|| self.0.borrow_mut().retain(|r| r.0 != pid));
            !self.2[1]
        }
    }
    fn fake(rows: &[(u32, &str)], flags: [bool; 3]) -> Fake {
        let rows = rows.iter().map(|(p, c)| (*p, c.into()));
        Fake(RefCell::new(rows.collect()), RefCell::default(), flags)
    }
    fn retire(remove: Result<&str, &str>, flags: [bool; 3]) -> (Result<(), String>, Fake) {
        // Never `std::env::temp_dir()` itself: retire removes its `target/`
        // and, on a failed remove, may take the directory directly.
        let tmp = tempfile::tempdir().unwrap();
        let top = relay_core::fs::canonical(tmp.path()).unwrap();
        let ps = fake(&[(7, top.to_str().unwrap())], flags);
        let git = Falso::default().con(&format!("worktree remove {}", top.display()), remove);
        let out = retire_with(&git, Path::new("/p"), &top, false, &ps);
        (out, ps)
    }
    #[test]
    fn a_plain_dir_outside_the_worktrees_root_survives_a_failing_remove() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("repo");
        let dir = tmp.path().join("fuera");
        std::fs::create_dir_all(&dir).unwrap();
        let git = Falso::default()
            .con(&format!("worktree remove {}", dir.display()), Err("busy"))
            .con(
                "worktree list --porcelain",
                Ok(&format!("worktree {}\n", project.display())),
            );
        let ps = fake(&[], [false; 3]);
        assert!(retire_with(&git, &project, &dir, false, &ps).is_err());
        assert!(dir.exists());
    }
    #[test]
    fn a_plain_dir_inside_the_worktrees_root_is_taken_directly() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("repo");
        let dir = relay_core::fs::worktrees_root(&project).join("pedido-x");
        std::fs::create_dir_all(&dir).unwrap();
        let git = Falso::default()
            .con(&format!("worktree remove {}", dir.display()), Err("busy"))
            .con(
                "worktree list --porcelain",
                Ok(&format!("worktree {}\n", project.display())),
            )
            .con("worktree prune", Ok(""));
        let ps = fake(&[], [false; 3]);
        assert!(retire_with(&git, &project, &dir, false, &ps).is_ok());
        assert!(!dir.exists());
    }
    #[test]
    fn a_plain_dir_inside_either_worktrees_root_is_taken_directly() {
        // A leftover may stand in the new registry root or in the
        // legacy one beside the repo; both qualify while both drain.
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        let previo = std::env::var_os("AGENT_RELAY_DIR");
        std::env::set_var("AGENT_RELAY_DIR", &casa);
        let project = tmp.path().join("repo");
        let dirs = [
            casa.join("worktrees/repo/pedido-nuevo"),
            tmp.path().join(".scrum-worktrees/repo/pedido-viejo"),
        ];
        for dir in &dirs {
            std::fs::create_dir_all(dir).unwrap();
            let git = Falso::default()
                .con(&format!("worktree remove {}", dir.display()), Err("busy"))
                .con(
                    "worktree list --porcelain",
                    Ok(&format!("worktree {}\n", project.display())),
                )
                .con("worktree prune", Ok(""));
            let ps = fake(&[], [false; 3]);
            assert!(
                retire_with(&git, &project, dir, false, &ps).is_ok(),
                "plain leftover taken from {}",
                dir.display()
            );
            assert!(!dir.exists());
        }
        match previo {
            Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
            None => std::env::remove_var("AGENT_RELAY_DIR"),
        }
    }
    #[test]
    fn inside_dies_before_a_failing_remove() {
        let (out, ps) = retire(Err("busy"), [false; 3]);
        assert!(out.is_err() && *ps.1.borrow() == [(7, false)]);
    }
    #[test]
    fn outside_and_lookalike_get_nothing_and_term_survivors_get_sigkill() {
        let rows = [(11, "/wt-dev2"), (12, "/o"), (13, "/wt-dev/i")];
        for stubborn in [false, true] {
            let ps = fake(&rows, [stubborn, false, false]);
            terminate_inside(Path::new("/wt-dev"), &ps, Duration::ZERO);
            assert_eq!(ps.1.borrow().len(), 1 + stubborn as usize);
            assert_eq!(ps.1.borrow().last(), Some(&(13, stubborn)));
        }
    }
    #[test]
    fn own_process_is_never_listed() {
        let rows = SystemProcesses.list().unwrap_or_default();
        assert!(rows.iter().all(|r| r.0 != std::process::id()));
    }
    #[test]
    fn signal_or_listing_failures_and_a_missing_lock_never_block_the_retirement() {
        for flags in [[false, true, false], [false, false, true]] {
            assert!(retire(Ok(""), flags).0.is_ok());
        }
    }
}
