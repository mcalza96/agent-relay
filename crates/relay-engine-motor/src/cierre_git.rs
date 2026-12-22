//! Git checks of the per-request close: `_commit` and `_clean` are
//! `delivery::resolve` and `delivery::dirty`.

use relay_engine::delivery::resolve;
use relay_git::arbol::Git;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// Managed marker keys: a retry carrying extra keys still matches.
pub const CAMPOS_MARKER: [&str; 6] = ["id", "project", "branch", "base", "gestion", "directory"];

/// The marker agrees with the launch on the managed keys only. Path keys
/// compare as resolved PathBufs, never as text: a marker written before
/// the canonical migration spells `gestion` with the Windows verbatim
/// prefix the launch record no longer carries.
#[must_use]
pub fn marker_coincide(marker: Option<&Value>, entry: &Value) -> bool {
    marker.is_some_and(|m| {
        CAMPOS_MARKER.iter().all(|k| {
            let (a, b) = (
                m.get(*k).unwrap_or(&Value::Null),
                entry.get(*k).unwrap_or(&Value::Null),
            );
            match (a.as_str(), b.as_str()) {
                (Some(a), Some(b)) if matches!(*k, "project" | "gestion" | "directory") => {
                    relay_core::fs::misma_ruta(Path::new(a), Path::new(b))
                }
                _ => a == b,
            }
        })
    })
}

/// The delivered `tip` is in `sha`: an ancestor, or every one of its commits
/// since `base` has an equivalent patch there (a rebase merge), or `sha`
/// carries the whole `base..tip` change (a squash merge: it descends from
/// `base` and its tree matches `tip`'s over every delivered path).
///
/// # Errors
/// «todavía no está integrado» when a commit is missing; «no se pudo
/// comprobar» when git cannot answer.
pub fn integrado(
    git: &dyn Git,
    project: &Path,
    sha: &str,
    tip: &str,
    base: &str,
) -> Result<(), String> {
    match relay_git::ancestro(git, project, tip, sha) {
        Ok(true) => return Ok(()),
        // rc 1 says nothing on stderr; any other failure explains itself.
        Ok(false) => {}
        Err(_) => return Err("no se pudo comprobar la integración".into()),
    }
    let cherry = git
        .correr(project, &["cherry", sha, tip, base])
        .map_err(|e| e.to_string())?;
    let lineas: Vec<&str> = cherry.lines().filter(|l| !l.trim().is_empty()).collect();
    if !lineas.is_empty() && lineas.iter().all(|l| l.starts_with("- ")) {
        return Ok(());
    }
    if squash_integrado(git, project, sha, tip, base) {
        return Ok(());
    }
    // Its content landed under another commit (a reubicar onto main after a
    // squash): merging it into main changes nothing (#1435's rule).
    if relay_engine_base::cierre_main::fusion_vacia(git, project, tip) {
        return Ok(());
    }
    Err("el commit entregado todavía no está integrado en main".into())
}

/// A squash of the request merged as one commit: `sha` descends from `base`
/// and its tree matches `tip`'s over every path delivered in `base..tip`.
/// Anything git cannot answer (or a commit missing a hunk) is `false`.
fn squash_integrado(git: &dyn Git, project: &Path, sha: &str, tip: &str, base: &str) -> bool {
    if !relay_git::ancestro(git, project, base, sha).unwrap_or(false) {
        return false;
    }
    let Ok(nombres) = git.correr(project, &["diff", "--name-only", base, tip]) else {
        return false;
    };
    let rutas: Vec<&str> = nombres
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if rutas.is_empty() {
        return false;
    }
    let mut args = vec!["diff", tip, sha, "--"];
    args.extend(rutas);
    git.correr(project, &args)
        .is_ok_and(|salida| salida.trim().is_empty())
}

/// Commits that authorize closing the worktree: the delivered tip and, when a
/// PR was registered, its (possibly rebased) `pr_head`.
///
/// # Errors
/// A `pr_head` that is not a commit of `project`.
pub fn esperados(
    git: &dyn Git,
    project: &Path,
    tip: &str,
    data: &Value,
) -> Result<BTreeSet<String>, String> {
    let mut esperados = BTreeSet::from([tip.to_string()]);
    if let Some(head) = data
        .get("pr_head")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty())
    {
        esperados.insert(resolve(git, project, head)?);
    }
    Ok(esperados)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_git::arbol::FalsoGit;
    use serde_json::json;

    const TIP: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const MAIN: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";

    fn git_with_ancestor(salida: Result<&str, &str>) -> FalsoGit {
        FalsoGit::default().con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), salida)
    }

    #[test]
    fn the_marker_matches_on_managed_keys_and_ignores_extra_ones() {
        let entry = json!({"id": "R", "project": "/p", "branch": "dev/R", "base": "b",
            "gestion": "/g", "directory": "/wt", "session": "s"});
        let mut marker = entry.clone();
        marker["rama_pr"] = json!("pr/R");
        assert!(marker_coincide(Some(&marker), &entry));
        marker["base"] = json!("otra");
        assert!(!marker_coincide(Some(&marker), &entry));
        assert!(!marker_coincide(None, &entry));
    }

    #[test]
    fn a_tip_whose_merge_leaves_main_tree_is_integrated() {
        const ARBOL: &str = "dddddddddddddddddddddddddddddddddddddddd";
        let main = "refs/remotes/origin/main";
        let git = git_with_ancestor(Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111"))
            .con(&format!("merge-tree --write-tree {main} {TIP}"), Ok(ARBOL))
            .con(&format!("rev-parse {main}^{{tree}}"), Ok(ARBOL));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
    }

    #[test]
    fn an_ancestor_tip_is_integrated() {
        let git = git_with_ancestor(Ok(""));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
    }

    #[test]
    fn a_squashed_tip_is_integrated_only_when_every_commit_has_its_patch() {
        let cherry = format!("cherry {MAIN} {TIP} {BASE}");
        let git = git_with_ancestor(Err("")).con(&cherry, Ok("- 1111\n- 2222"));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
        let git = git_with_ancestor(Err("")).con(&cherry, Ok("- 1111\n+ 2222"));
        assert!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE)
            .is_err_and(|e| e.contains("todavía no está integrado")));
        let git = git_with_ancestor(Err("")).con(&cherry, Ok(""));
        assert!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE).is_err());
    }

    #[test]
    fn a_squashed_tip_is_integrated_when_the_single_commit_carries_everything() {
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111\n+ 2222"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Ok(""))
            .con(&format!("diff --name-only {BASE} {TIP}"), Ok("f.txt"))
            .con(&format!("diff {TIP} {MAIN} -- f.txt"), Ok(""));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
    }

    #[test]
    fn a_squash_with_extra_files_is_integrated_when_delivered_paths_match() {
        // Same change squashed together with an unrelated file: the trees
        // still agree on every delivered path.
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Ok(""))
            .con(&format!("diff --name-only {BASE} {TIP}"), Ok("a.txt"))
            .con(&format!("diff {TIP} {MAIN} -- a.txt"), Ok(""));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
    }

    #[test]
    fn a_squash_missing_one_hunk_is_still_refused() {
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Ok(""))
            .con(
                &format!("diff --name-only {BASE} {TIP}"),
                Ok("a.txt\nb.txt"),
            )
            .con(
                &format!("diff {TIP} {MAIN} -- a.txt b.txt"),
                Ok("diff --git a/b.txt b/b.txt"),
            );
        assert!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE)
            .is_err_and(|e| e.contains("todavía no está integrado")));
    }

    #[test]
    fn an_empty_delivery_is_not_a_squash() {
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Ok(""))
            .con(&format!("diff --name-only {BASE} {TIP}"), Ok(""));
        assert!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE)
            .is_err_and(|e| e.contains("todavía no está integrado")));
    }

    #[test]
    fn a_commit_off_the_base_line_is_not_a_squash() {
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Err(""));
        assert!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE)
            .is_err_and(|e| e.contains("todavía no está integrado")));
    }

    #[test]
    fn git_failing_on_the_ancestry_check_is_not_a_verdict() {
        let git = git_with_ancestor(Err("fatal: Not a valid commit name"));
        assert_eq!(
            integrado(&git, Path::new("/p"), MAIN, TIP, BASE),
            Err("no se pudo comprobar la integración".into())
        );
    }

    #[test]
    fn the_pr_head_joins_the_delivered_tip() {
        let git = FalsoGit::default().con(&format!("rev-parse {MAIN}^{{commit}}"), Ok(MAIN));
        let sin = esperados(&git, Path::new("/p"), TIP, &json!({})).unwrap_or_default();
        assert_eq!(sin, BTreeSet::from([TIP.to_string()]));
        let con =
            esperados(&git, Path::new("/p"), TIP, &json!({"pr_head": MAIN})).unwrap_or_default();
        assert_eq!(con, BTreeSet::from([TIP.to_string(), MAIN.to_string()]));
        assert!(esperados(&git, Path::new("/p"), TIP, &json!({"pr_head": "zz"})).is_err());
    }
}
