//! `origin/main` reads of the per-request close: ports of
//! `worktree.close._en_main`, `_traer_main_con_aviso` and
//! `worktree.state._traer_main` / `_avanzar_main`. Only `origin/main` proves
//! integration; the local main only fast-forwards.

use relay_git::arbol::Git;
use std::path::Path;

const REF: &str = "refs/remotes/origin/main";
const LOCAL: &str = "refs/heads/main";

/// `merge-base --is-ancestor a b`: `Ok(false)` on rc 1 (git says nothing),
/// `Err` on any other failure.
///
/// # Errors
/// git could not answer.
pub fn ancestro(git: &dyn Git, project: &Path, a: &str, b: &str) -> Result<bool, String> {
    match git.correr(project, &["merge-base", "--is-ancestor", a, b]) {
        Ok(_) => Ok(true),
        Err(relay_git::Error::Git { detalle, .. }) if detalle.is_empty() => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

/// `commit` is in `origin/main`; anything git cannot answer is «no».
#[must_use]
pub fn en_main(git: &dyn Git, project: &Path, commit: &str) -> bool {
    git.correr(project, &["rev-parse", REF])
        .ok()
        .is_some_and(|main| ancestro(git, project, commit, main.trim()).unwrap_or(false))
}

/// Merging `commit` into `origin/main` changes nothing: its content already
/// landed under another commit (a squash, a reubicar onto main). The board
/// derivation and `cerrar` read integration through this one rule.
#[must_use]
pub fn fusion_vacia(git: &dyn Git, project: &Path, commit: &str) -> bool {
    if commit.is_empty() || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    let fusion = git.correr(project, &["merge-tree", "--write-tree", REF, commit]);
    let main = git.correr(project, &["rev-parse", &format!("{REF}^{{tree}}")]);
    match (fusion, main) {
        (Ok(f), Ok(m)) => {
            let arbol = f.split('\n').next().unwrap_or("").trim();
            !arbol.is_empty() && arbol == m.trim()
        }
        _ => false,
    }
}

/// Fetch `origin/main` (a concurrent fetch's `cannot lock ref` retries up to
/// three times) and fast-forward the local main to it.
///
/// `Ok(Some(aviso))` when the checkout holding main has tracked changes: the
/// close goes on, unsynced, and says so.
///
/// # Errors
/// The fetch failed for another reason, or the local main diverged.
pub fn sincronizar(git: &dyn Git, project: &Path) -> Result<Option<String>, String> {
    let mut intento = 0;
    loop {
        match git.correr(project, &["fetch", "origin", "main"]) {
            Ok(_) => break,
            Err(e) if e.to_string().contains("cannot lock ref") && intento < 2 => intento += 1,
            Err(e) => return Err(e.to_string()),
        }
    }
    let remoto = git
        .correr(project, &["rev-parse", REF])
        .map_err(|e| e.to_string())?;
    avanzar(git, project, remoto.trim())
}

fn avanzar(git: &dyn Git, project: &Path, remoto: &str) -> Result<Option<String>, String> {
    let viejo = git
        .correr(project, &["rev-parse", LOCAL])
        .map_err(|e| e.to_string())?;
    let viejo = viejo.trim();
    if viejo == remoto || ancestro(git, project, remoto, viejo)? {
        return Ok(None);
    }
    if !ancestro(git, project, viejo, remoto)
        .map_err(|_| "no se pudo comprobar el avance directo de main".to_string())?
    {
        return Err(
            "main local diverge de origin/main; se conserva la historia y se requiere \
                    revisión antes de sincronizar"
                .into(),
        );
    }
    let porcelana = git
        .correr(project, &["worktree", "list", "--porcelain"])
        .map_err(|e| e.to_string())?;
    let rama = format!("branch {LOCAL}");
    for bloque in porcelana.split("\n\n") {
        let mut lineas = bloque.lines();
        let Some(checkout) = lineas.next().and_then(|l| l.strip_prefix("worktree ")) else {
            continue;
        };
        if !bloque.lines().any(|l| l == rama) {
            continue;
        }
        let dir = Path::new(checkout);
        let cambios = git
            .correr(dir, &["status", "--porcelain", "--untracked-files=no"])
            .map_err(|e| e.to_string())?;
        if !cambios.trim().is_empty() {
            return Ok(Some(format!(
                "checkout {checkout} sin sincronizar: tiene cambios rastreados; sincronízalo \
                 allí sin descartarlos"
            )));
        }
        git.correr(dir, &["merge", "--ff-only", remoto])
            .map_err(|e| e.to_string())?;
        return Ok(None);
    }
    git.correr(project, &["update-ref", LOCAL, remoto, viejo])
        .map_err(|e| e.to_string())?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_git::arbol::FalsoGit;

    const VIEJO: &str = "1111111111111111111111111111111111111111";
    const NUEVO: &str = "2222222222222222222222222222222222222222";

    fn base() -> FalsoGit {
        FalsoGit::default()
            .con("fetch origin main", Ok(""))
            .con(&format!("rev-parse {REF}"), Ok(NUEVO))
            .con(&format!("rev-parse {LOCAL}"), Ok(VIEJO))
            .con(
                &format!("merge-base --is-ancestor {NUEVO} {VIEJO}"),
                Err(""),
            )
    }

    #[test]
    fn a_commit_whose_merge_leaves_main_tree_is_integrated() {
        const ARBOL: &str = "3333333333333333333333333333333333333333";
        let git = FalsoGit::default()
            .con(&format!("merge-tree --write-tree {REF} {VIEJO}"), Ok(ARBOL))
            .con(&format!("rev-parse {REF}^{{tree}}"), Ok(ARBOL));
        assert!(fusion_vacia(&git, Path::new("/p"), VIEJO));
        let aporta = FalsoGit::default()
            .con(&format!("merge-tree --write-tree {REF} {VIEJO}"), Ok(NUEVO))
            .con(&format!("rev-parse {REF}^{{tree}}"), Ok(ARBOL));
        assert!(!fusion_vacia(&aporta, Path::new("/p"), VIEJO));
        assert!(!fusion_vacia(&git, Path::new("/p"), "no-sha"));
    }

    #[test]
    fn a_main_behind_without_checkout_moves_its_ref() {
        let git = base()
            .con(&format!("merge-base --is-ancestor {VIEJO} {NUEVO}"), Ok(""))
            .con(
                "worktree list --porcelain",
                Ok("worktree /wt\nbranch refs/heads/dev/x"),
            )
            .con(&format!("update-ref {LOCAL} {NUEVO} {VIEJO}"), Ok(""));
        assert_eq!(sincronizar(&git, Path::new("/p")), Ok(None));
    }

    #[test]
    fn a_dirty_main_checkout_is_a_notice_not_an_error() {
        let git = base()
            .con(&format!("merge-base --is-ancestor {VIEJO} {NUEVO}"), Ok(""))
            .con(
                "worktree list --porcelain",
                Ok("worktree /repo\nbranch refs/heads/main"),
            )
            .con("status --porcelain --untracked-files=no", Ok(" M a.txt"));
        assert!(sincronizar(&git, Path::new("/p"))
            .is_ok_and(|a| a.is_some_and(|t| t.contains("checkout /repo sin sincronizar"))));
    }

    /// Fails the first `fetch` with `cannot lock ref`, then answers as `base()`.
    struct LockUnaVez(FalsoGit, std::cell::Cell<u32>);

    impl Git for LockUnaVez {
        fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
            if args.first() == Some(&"fetch") && self.1.replace(self.1.get() + 1) == 0 {
                return self
                    .0
                    .correr(repo, &["fetch-con-lock"])
                    .and(Ok(String::new()));
            }
            self.0.correr(repo, args)
        }
    }

    #[test]
    fn a_concurrent_fetch_lock_is_retried_once_and_main_moves() {
        let git = LockUnaVez(
            base()
                .con(
                    "fetch-con-lock",
                    Err("error: cannot lock ref 'refs/remotes/origin/main'"),
                )
                .con(&format!("merge-base --is-ancestor {VIEJO} {NUEVO}"), Ok(""))
                .con(
                    "worktree list --porcelain",
                    Ok("worktree /wt\nbranch refs/heads/dev/x"),
                )
                .con(&format!("update-ref {LOCAL} {NUEVO} {VIEJO}"), Ok("")),
            std::cell::Cell::new(0),
        );
        assert_eq!(sincronizar(&git, Path::new("/p")), Ok(None));
        assert_eq!(git.1.get(), 2, "one retry");
    }

    #[test]
    fn a_diverged_local_main_is_refused() {
        let git = base().con(
            &format!("merge-base --is-ancestor {VIEJO} {NUEVO}"),
            Err(""),
        );
        assert!(sincronizar(&git, Path::new("/p")).is_err_and(|e| e.contains("diverge")));
    }

    #[test]
    fn only_origin_main_proves_integration() {
        let git = FalsoGit::default()
            .con(&format!("rev-parse {REF}"), Ok(NUEVO))
            .con(&format!("merge-base --is-ancestor {VIEJO} {NUEVO}"), Ok(""));
        assert!(en_main(&git, Path::new("/p"), VIEJO));
        let ciego = FalsoGit::default();
        assert!(!en_main(&ciego, Path::new("/p"), VIEJO));
    }
}
