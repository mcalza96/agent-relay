//! Git checks of the per-request close (RUST-66 step 2, MD-4): ports of
//! `worktree.state._integrated`, `marker_coincide` and
//! `worktree.merged_pr._esperados_cierre`. `_commit` and `_clean` are
//! `delivery::resolve` and `delivery::dirty`.

use crate::delivery::resolve;
use relay_git::arbol::Git;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// Managed marker keys: a retry carrying extra keys still matches.
pub const CAMPOS_MARKER: [&str; 6] = ["id", "project", "branch", "base", "gestion", "directory"];

/// The marker agrees with the launch on the managed keys only.
#[must_use]
pub fn marker_coincide(marker: Option<&Value>, entry: &Value) -> bool {
    marker.is_some_and(|m| {
        CAMPOS_MARKER
            .iter()
            .all(|k| m.get(*k).unwrap_or(&Value::Null) == entry.get(*k).unwrap_or(&Value::Null))
    })
}

/// The delivered `tip` is in `sha`: an ancestor, or every one of its commits
/// since `base` has an equivalent patch there (a squash or rebase merge).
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
    match git.correr(project, &["merge-base", "--is-ancestor", tip, sha]) {
        Ok(_) => return Ok(()),
        // rc 1 says nothing on stderr; any other failure explains itself.
        Err(relay_git::Error::Git { detalle, .. }) if detalle.is_empty() => {}
        Err(_) => return Err("no se pudo comprobar la integración".into()),
    }
    let cherry = git
        .correr(project, &["cherry", sha, tip, base])
        .map_err(|e| e.to_string())?;
    let lineas: Vec<&str> = cherry.lines().filter(|l| !l.trim().is_empty()).collect();
    if lineas.is_empty() || lineas.iter().any(|l| !l.starts_with("- ")) {
        return Err("el commit entregado todavía no está integrado en main".into());
    }
    Ok(())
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

    fn ancestro(salida: Result<&str, &str>) -> FalsoGit {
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
    fn an_ancestor_tip_is_integrated() {
        let git = ancestro(Ok(""));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
    }

    #[test]
    fn a_squashed_tip_is_integrated_only_when_every_commit_has_its_patch() {
        let cherry = format!("cherry {MAIN} {TIP} {BASE}");
        let git = ancestro(Err("")).con(&cherry, Ok("- 1111\n- 2222"));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
        let git = ancestro(Err("")).con(&cherry, Ok("- 1111\n+ 2222"));
        assert!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE)
            .is_err_and(|e| e.contains("todavía no está integrado")));
        let git = ancestro(Err("")).con(&cherry, Ok(""));
        assert!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE).is_err());
    }

    #[test]
    fn git_failing_on_the_ancestry_check_is_not_a_verdict() {
        let git = ancestro(Err("fatal: Not a valid commit name"));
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
