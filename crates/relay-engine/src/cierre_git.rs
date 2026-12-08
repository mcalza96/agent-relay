//! Git checks of the per-request close (RUST-66 step 2, MD-4): ports of
//! `worktree.state._integrated`, `marker_coincide` and
//! `worktree.merged_pr._esperados_cierre`. `_commit` and `_clean` are
//! `delivery::resolve` and `delivery::dirty`.

use crate::delivery::resolve;
use relay_git::arbol::Git;
use serde_json::Value;
use sha2::{Digest, Sha256};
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
/// since `base` has an equivalent patch there (a rebase merge), or `sha`
/// carries the whole `base..tip` change in one commit (a squash merge:
/// same stable patch-id as `base..tip`, or same trees over the delivered
/// paths while descending from `base`).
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
    if !lineas.is_empty() && lineas.iter().all(|l| l.starts_with("- ")) {
        return Ok(());
    }
    if squash_integrado(git, project, sha, tip, base) {
        return Ok(());
    }
    Err("el commit entregado todavía no está integrado en main".into())
}

/// A squash of the request merged as one commit: `sha` descends from `base`
/// and either its single-commit diff has the same stable patch-id as
/// `base..tip`, or its tree matches `tip`'s over every delivered path.
/// Anything git cannot answer (or a commit missing a hunk) is `false`.
fn squash_integrado(git: &dyn Git, project: &Path, sha: &str, tip: &str, base: &str) -> bool {
    if git
        .correr(project, &["merge-base", "--is-ancestor", base, sha])
        .is_err()
    {
        return false;
    }
    let (Ok(entregado), Ok(squash)) = (
        git.correr(project, &["diff", base, tip]),
        git.correr(project, &["diff", &format!("{sha}^"), sha]),
    ) else {
        return false;
    };
    if entregado.trim().is_empty() {
        return false;
    }
    if patch_id_estable(&entregado) == patch_id_estable(&squash) {
        return true;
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

/// Stable patch-id of a unified diff, following `git patch-id --stable`:
/// hunk headers and `index` lines are skipped, every other line feeds the
/// hash whitespace-stripped, and each file section accumulates into the
/// total with a carrying byte sum (so file order does not matter). The
/// digest is SHA-256 instead of git's SHA-1: only equality between two
/// diffs computed here is ever compared, never git's output.
fn patch_id_estable(diff: &str) -> [u8; 32] {
    let mut total = [0u8; 32];
    let mut seccion = Sha256::new();
    let mut antes: i64 = -1;
    let mut despues: i64 = -1;
    let mut binario = false;
    let mut previo = String::new();
    let mut posterior = String::new();
    let mut entregado = 0usize;

    let descarta = |resultado: &mut [u8; 32], ctx: &mut Sha256| {
        let hash = ctx.finalize_reset();
        let mut acarreo: u16 = 0;
        for (r, h) in resultado.iter_mut().zip(hash.iter()) {
            acarreo += u16::from(*r) + u16::from(*h);
            *r = acarreo as u8;
            acarreo >>= 8;
        }
    };

    for linea in diff.lines() {
        if !linea.starts_with("commit ")
            && !linea.starts_with("From ")
            && linea.starts_with("\\ ")
            && linea.len() > 12
        {
            continue;
        }
        let resto = linea
            .strip_prefix("commit ")
            .or_else(|| linea.strip_prefix("From "))
            .unwrap_or(linea);
        if resto.len() >= 40 && resto.bytes().all(|b| b.is_ascii_hexdigit()) {
            break;
        }
        if entregado == 0 && !linea.starts_with("diff ") {
            continue;
        }
        if antes == -1 {
            if linea.starts_with("GIT binary patch") || linea.starts_with("Binary files") {
                binario = true;
                antes = 0;
                seccion.update(previo.as_bytes());
                seccion.update(posterior.as_bytes());
                descarta(&mut total, &mut seccion);
                continue;
            }
            if let Some(indices) = linea.strip_prefix("index ") {
                if let Some((a, b)) = indices.split_once("..") {
                    let b = b.split(' ').next().unwrap_or(b);
                    previo = a.to_string();
                    posterior = b.to_string();
                }
                continue;
            }
            if linea.starts_with("--- ") {
                antes = 1;
                despues = 1;
            } else if !linea
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
            {
                break;
            }
        }
        if binario {
            if linea.starts_with("diff ") {
                binario = false;
                antes = -1;
            }
            continue;
        }
        if antes == 0 && despues == 0 {
            if linea.starts_with("@@ -") {
                (antes, despues) = limites_hunk(linea);
                continue;
            }
            if !linea.starts_with("diff ") {
                break;
            }
            descarta(&mut total, &mut seccion);
            antes = -1;
        }
        if linea.starts_with('-') || linea.starts_with(' ') {
            antes -= 1;
        }
        if linea.starts_with('+') || linea.starts_with(' ') {
            despues -= 1;
        }
        let compacta: Vec<u8> = linea
            .bytes()
            .filter(|b| !b.is_ascii_whitespace() && *b != b'\x0b')
            .collect();
        entregado += compacta.len();
        seccion.update(&compacta);
    }
    descarta(&mut total, &mut seccion);
    total
}

/// Hunk line counts of `@@ -a[,b] +c[,d] @@`, ignoring the numbers' values
/// just like `patch-id` does (only the shape matters for the state machine).
fn limites_hunk(linea: &str) -> (i64, i64) {
    fn cuenta(rest: &str) -> (&str, i64) {
        let digitos = rest.bytes().take_while(u8::is_ascii_digit).count();
        if rest.as_bytes().get(digitos) == Some(&b',') {
            let cola = &rest[digitos + 1..];
            let mas = cola.bytes().take_while(u8::is_ascii_digit).count();
            (&cola[mas..], cola[..mas].parse().unwrap_or(1))
        } else {
            (&rest[digitos..], 1)
        }
    }
    let rest = linea.strip_prefix("@@ -").unwrap_or(linea);
    let (rest, antes) = cuenta(rest);
    let rest = rest
        .strip_prefix(' ')
        .and_then(|r| r.strip_prefix('+'))
        .unwrap_or(rest);
    let (_, despues) = cuenta(rest);
    (antes, despues)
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
    fn a_squashed_tip_is_integrated_when_the_single_commit_carries_everything() {
        let diff = "diff --git a/f.txt b/f.txt\nindex 1111111..2222222 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -1 +1 @@\n-a\n+b\n";
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111\n+ 2222"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Ok(""))
            .con(&format!("diff {BASE} {TIP}"), Ok(diff))
            .con(&format!("diff {MAIN}^ {MAIN}"), Ok(diff));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
    }

    #[test]
    fn a_squashed_tip_is_integrated_when_trees_match_over_the_delivered_paths() {
        let entregado = "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n";
        // Same change squashed together with an unrelated file: the
        // single-commit patch-id differs, but the trees agree on every
        // delivered path.
        let junto = "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/z.txt b/z.txt\nnew file mode 100644\nindex 0000000..5555555\n--- /dev/null\n+++ b/z.txt\n@@ -0,0 +1 @@\n+extra\n";
        assert_ne!(patch_id_estable(entregado), patch_id_estable(junto));
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Ok(""))
            .con(&format!("diff {BASE} {TIP}"), Ok(entregado))
            .con(&format!("diff {MAIN}^ {MAIN}"), Ok(junto))
            .con(&format!("diff --name-only {BASE} {TIP}"), Ok("a.txt"))
            .con(&format!("diff {TIP} {MAIN} -- a.txt"), Ok(""));
        assert_eq!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE), Ok(()));
    }

    #[test]
    fn a_squash_missing_one_hunk_is_still_refused() {
        let entregado = "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/b.txt b/b.txt\nnew file mode 100644\nindex 0000000..3333333\n--- /dev/null\n+++ b/b.txt\n@@ -0,0 +1 @@\n+nuevo\n";
        let parcial = "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n";
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Ok(""))
            .con(&format!("diff {BASE} {TIP}"), Ok(entregado))
            .con(&format!("diff {MAIN}^ {MAIN}"), Ok(parcial))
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
    fn a_commit_off_the_base_line_is_not_a_squash() {
        let git = FalsoGit::default()
            .con(&format!("merge-base --is-ancestor {TIP} {MAIN}"), Err(""))
            .con(&format!("cherry {MAIN} {TIP} {BASE}"), Ok("+ 1111"))
            .con(&format!("merge-base --is-ancestor {BASE} {MAIN}"), Err(""));
        assert!(integrado(&git, Path::new("/p"), MAIN, TIP, BASE)
            .is_err_and(|e| e.contains("todavía no está integrado")));
    }

    #[test]
    fn the_stable_patch_id_ignores_line_numbers_but_not_content() {
        let antes = "diff --git a/f.txt b/f.txt\nindex 1111111..2222222 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,3 @@\n ctx\n-a\n+b\n ctx\n";
        let movido = "diff --git a/f.txt b/f.txt\nindex 9999999..8888888 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -40,3 +40,3 @@\n ctx\n-a\n+b\n ctx\n";
        let distinto = "diff --git a/f.txt b/f.txt\nindex 1111111..2222222 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,3 @@\n ctx\n-a\n+c\n ctx\n";
        assert_eq!(patch_id_estable(antes), patch_id_estable(movido));
        assert_ne!(patch_id_estable(antes), patch_id_estable(distinto));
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
