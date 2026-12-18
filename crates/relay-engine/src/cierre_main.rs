//! `origin/main` reads of the per-request close. Only `origin/main` proves
//! integration; the local main only fast-forwards.

use relay_git::arbol::Git;
use std::path::Path;

const REF: &str = relay_git::MAIN_REF;
const LOCAL: &str = "refs/heads/main";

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

/// Outcome of [`sincronizar`]: one line for the caller, no second reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sincronizacion {
    /// Local main already holds `origin/main` (or is ahead of it).
    AlDia,
    /// Fast-forwarded; carries the new head.
    Avanzo(String),
    /// The checkout holding main could not fast-forward (local changes in
    /// the way): it was left alone and the notice says why.
    SinSincronizar(String),
}

impl Sincronizacion {
    /// The unsynced notice, for a report's `sin-sincronizar` field.
    #[must_use]
    pub fn aviso(&self) -> Option<&str> {
        match self {
            Self::SinSincronizar(aviso) => Some(aviso),
            Self::AlDia | Self::Avanzo(_) => None,
        }
    }

    /// One human line: the same text every caller prints.
    #[must_use]
    pub fn linea(&self) -> String {
        match self {
            Self::AlDia => "checkout principal al día".to_string(),
            Self::Avanzo(cabeza) => format!(
                "checkout principal avanzó a {}",
                cabeza.get(..12).unwrap_or(cabeza)
            ),
            Self::SinSincronizar(aviso) => aviso.clone(),
        }
    }
}

/// Fetch `origin/main` (a concurrent fetch's `cannot lock ref` retries up to
/// three times) and fast-forward the checkout holding main to it.
///
/// The fast-forward runs even when that checkout has uncommitted changes:
/// git keeps the ones the incoming diff does not touch and refuses, leaving
/// everything intact, when it does. A refusal is `SinSincronizar(aviso)`
/// with git's own reason on one line: the caller goes on, unsynced, and says
/// so. Nothing is ever reset, stashed or checked out: the shared checkout
/// keeps its changes.
///
/// # Errors
/// The fetch failed for another reason, or the local main diverged.
pub fn sincronizar(git: &dyn Git, project: &Path) -> Result<Sincronizacion, String> {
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

fn avanzar(git: &dyn Git, project: &Path, remoto: &str) -> Result<Sincronizacion, String> {
    let viejo = git
        .correr(project, &["rev-parse", LOCAL])
        .map_err(|e| e.to_string())?;
    let viejo = viejo.trim();
    if viejo == remoto
        || relay_git::ancestro(git, project, remoto, viejo).map_err(|e| e.to_string())?
    {
        return Ok(Sincronizacion::AlDia);
    }
    if !relay_git::ancestro(git, project, viejo, remoto)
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
        // The fast-forward itself decides about uncommitted changes: git keeps
        // the ones outside the incoming diff and refuses, changing nothing,
        // when they collide. Its reason is the notice; the shared checkout is
        // never reset, stashed or checked out.
        return match git.correr(Path::new(checkout), &["merge", "--ff-only", remoto]) {
            Ok(_) => Ok(Sincronizacion::Avanzo(remoto.to_string())),
            Err(e) => Ok(Sincronizacion::SinSincronizar(format!(
                "checkout {checkout} sin sincronizar: {}",
                una_linea(&e.to_string())
            ))),
        };
    }
    Ok(Sincronizacion::SinSincronizar(format!(
        "checkout {} sin sincronizar: no está en main",
        project.display()
    )))
}

/// One line for a notice: git errors arrive wrapped over several lines.
fn una_linea(texto: &str) -> String {
    texto.split_whitespace().collect::<Vec<_>>().join(" ")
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
    fn a_main_not_checked_out_is_a_notice_and_moves_nothing() {
        let git = base()
            .con(&format!("merge-base --is-ancestor {VIEJO} {NUEVO}"), Ok(""))
            .con(
                "worktree list --porcelain",
                Ok("worktree /wt\nbranch refs/heads/dev/x"),
            );
        assert!(sincronizar(&git, Path::new("/p"))
            .is_ok_and(|s| s.aviso().is_some_and(|t| t.contains("no está en main"))));
    }

    #[test]
    fn a_main_already_ahead_stays_and_moves_nothing() {
        let git = base()
            .con(&format!("merge-base --is-ancestor {VIEJO} {NUEVO}"), Ok(""))
            .con(&format!("merge-base --is-ancestor {NUEVO} {VIEJO}"), Ok(""));
        assert_eq!(
            sincronizar(&git, Path::new("/p")),
            Ok(Sincronizacion::AlDia)
        );
    }

    #[test]
    fn a_main_checkout_with_kept_local_changes_still_advances() {
        let git = base()
            .con(&format!("merge-base --is-ancestor {VIEJO} {NUEVO}"), Ok(""))
            .con(
                "worktree list --porcelain",
                Ok("worktree /repo\nbranch refs/heads/main"),
            )
            .con(&format!("merge --ff-only {NUEVO}"), Ok(""));
        assert_eq!(
            sincronizar(&git, Path::new("/p")),
            Ok(Sincronizacion::Avanzo(NUEVO.to_string()))
        );
    }

    #[test]
    fn a_colliding_local_change_is_a_notice_not_an_error() {
        let git = base()
            .con(&format!("merge-base --is-ancestor {VIEJO} {NUEVO}"), Ok(""))
            .con(
                "worktree list --porcelain",
                Ok("worktree /repo\nbranch refs/heads/main"),
            )
            .con(
                &format!("merge --ff-only {NUEVO}"),
                Err("error: Your local changes to the following files would be \
                     overwritten by merge:\n\ta.txt\nAborting"),
            );
        assert!(sincronizar(&git, Path::new("/p")).is_ok_and(|s| s
            .aviso()
            .is_some_and(|t| t.contains("checkout /repo sin sincronizar")
                && t.contains("a.txt")
                && !t.contains('\n'))));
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
                    Ok("worktree /wt\nbranch refs/heads/main"),
                )
                .con(&format!("merge --ff-only {NUEVO}"), Ok("")),
            std::cell::Cell::new(0),
        );
        assert_eq!(
            sincronizar(&git, Path::new("/p")),
            Ok(Sincronizacion::Avanzo(NUEVO.to_string()))
        );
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
        assert!(relay_git::en_main(&git, Path::new("/p"), VIEJO));
        let ciego = FalsoGit::default();
        assert!(!relay_git::en_main(&ciego, Path::new("/p"), VIEJO));
    }
}
