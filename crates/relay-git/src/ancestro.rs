//! Ancestry primitives (CONS-PRIMITIVAS): the single
//! `merge-base --is-ancestor` definitions every crate used to copy, plus
//! the two semantic variants callers actually differed on, and the single
//! "work of a head" base (BASE-DE-TRABAJO-UNICA): `merge-base main head`.

use std::path::Path;

use crate::arbol::Git;
use crate::Error;

/// The remote main ref every `en_main` read resolves against.
pub const MAIN_REF: &str = "refs/remotes/origin/main";

/// `merge-base --is-ancestor a b`: `Ok(false)` on rc 1 (git says nothing,
/// empty detail), `Err` on any other failure.
pub fn ancestro(git: &dyn Git, repo: &Path, a: &str, b: &str) -> Result<bool, Error> {
    match git.correr(repo, &["merge-base", "--is-ancestor", a, b]) {
        Ok(_) => Ok(true),
        Err(Error::Git { detalle, .. }) if detalle.is_empty() => Ok(false),
        Err(e) => Err(e),
    }
}

/// `commit` is in `origin/main`; anything git cannot answer is "no".
#[must_use]
pub fn en_main(git: &dyn Git, repo: &Path, commit: &str) -> bool {
    git.correr(repo, &["rev-parse", MAIN_REF])
        .ok()
        .is_some_and(|main| ancestro(git, repo, commit, main.trim()).unwrap_or(false))
}

/// `commit` reaches `origin/main` or any other remote ref: the only tips a
/// retire may delete. Anything git cannot answer is "no" (the branch stays).
#[must_use]
pub fn punta_a_salvo(git: &dyn Git, repo: &Path, commit: &str) -> bool {
    if en_main(git, repo, commit) {
        return true;
    }
    git.correr(repo, &["branch", "--remotes", "--contains", commit])
        .is_ok_and(|salida| !salida.trim().is_empty())
}

/// Commits in `base..head` without paying a process for the empty range.
///
/// `rev-list --count A..A` is always zero (the freshness gate reads it twice
/// per run while the skill is current), so equal endpoints answer `0`
/// without calling git. Anything else runs the count.
pub fn contar_rango(git: &impl Git, repo: &Path, base: &str, head: &str) -> Result<u64, Error> {
    if base == head {
        return Ok(0);
    }
    let salida = git.correr(repo, &["rev-list", "--count", &format!("{base}..{head}")])?;
    salida.trim().parse().map_err(|_| Error::Git {
        args: format!("rev-list --count {base}..{head}"),
        detalle: "la cuenta no es un número".to_string(),
    })
}

/// Where the work of `head` starts against `main`: their merge base, so a
/// head synced with main is not charged main's own files. `None` when git
/// cannot answer; each caller keeps its own fallback.
#[must_use]
pub fn base_de_trabajo<G: Git + ?Sized>(
    git: &G,
    repo: &Path,
    main: &str,
    head: &str,
) -> Option<String> {
    let salida = git.correr(repo, &["merge-base", main, head]).ok()?;
    Some(crate::arbol::primera_linea(&salida).trim().to_string()).filter(|b| !b.is_empty())
}

/// Files the work of `head` touches since [`base_de_trabajo`]
/// (`diff --name-only --no-renames base..head`), narrowed by an optional
/// `--diff-filter=...`. No merge base is an error, never "nothing changed".
pub fn archivos_de_trabajo<G: Git + ?Sized>(
    git: &G,
    repo: &Path,
    main: &str,
    head: &str,
    filtro: Option<&str>,
) -> Result<Vec<String>, Error> {
    let base = base_de_trabajo(git, repo, main, head).ok_or_else(|| Error::Git {
        args: format!("merge-base {main} {head}"),
        detalle: "sin base común".to_string(),
    })?;
    let rango = format!("{base}..{head}");
    let mut args = vec!["diff", "--name-only", "--no-renames"];
    args.extend(filtro);
    args.push(&rango);
    Ok(git
        .correr(repo, &args)?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Direct parents of `commit`, in git's order (empty for a root); a git
/// failure is `None`, never a partial answer.
#[must_use]
pub fn padres(git: &dyn Git, repo: &Path, commit: &str) -> Option<Vec<String>> {
    let salida = git
        .correr(repo, &["rev-list", "--parents", "-n", "1", commit])
        .ok()?;
    let mut tokens = salida.split_whitespace();
    // The first token is the commit itself; the rest are its parents.
    tokens.next()?;
    Some(tokens.map(str::to_string).collect())
}

/// [`ancestro`] variant that verifies both commits exist before answering
/// "no": an unknown commit is an error, not a plain `false`.
pub fn ancestro_verified(
    git: &dyn Git,
    repo: &Path,
    older: &str,
    newer: &str,
) -> Result<bool, String> {
    if matches!(ancestro(git, repo, older, newer), Ok(true)) {
        return Ok(true);
    }
    for c in [older, newer] {
        git.correr(repo, &["cat-file", "-e", &format!("{c}^{{commit}}")])
            .map_err(|_| "no se pudo comprobar la ascendencia".to_string())?;
    }
    Ok(false)
}

/// [`ancestro`] variant over the real CLI with the exit-code split callers
/// relied on: rc 0 yes, rc 1 no, anything else fails with git's stderr.
pub fn ancestro_cli(repo: &Path, a: &str, b: &str) -> Result<bool, String> {
    let out = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(repo)
        .args(["merge-base", "--is-ancestor", a, b])
        .envs(relay_core::entorno::SESSION_NO_EDITOR)
        .output()
        .map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::arbol::FalsoGit;
    use std::path::PathBuf;

    fn repo() -> PathBuf {
        PathBuf::from("/tmp/no-existe-rust-42")
    }

    #[test]
    fn rango_vacio_no_llama_a_git() {
        // Sin respuestas: cualquier llamada real fallaría; `Ok(0)` prueba
        // que no se llamó a git.
        let git = FalsoGit::default();
        assert!(matches!(
            contar_rango(&git, &repo(), "abc123", "abc123"),
            Ok(0)
        ));
    }

    #[test]
    fn rango_distinto_corre_la_cuenta() {
        let git = FalsoGit::default().con("rev-list --count a..b", Ok("3\n"));
        assert!(matches!(contar_rango(&git, &repo(), "a", "b"), Ok(3)));
    }

    #[test]
    fn rango_distinto_sin_respuesta_falla() {
        let git = FalsoGit::default();
        assert!(contar_rango(&git, &repo(), "a", "b").is_err());
    }

    #[test]
    fn cuenta_ilegible_falla() {
        let git = FalsoGit::default().con("rev-list --count a..b", Ok("muchos\n"));
        assert!(contar_rango(&git, &repo(), "a", "b").is_err());
    }

    #[test]
    fn base_de_trabajo_es_la_base_comun() {
        let git = FalsoGit::default().con("merge-base m h", Ok("b\n"));
        assert_eq!(
            base_de_trabajo(&git, &repo(), "m", "h").as_deref(),
            Some("b")
        );
        assert_eq!(
            base_de_trabajo(&FalsoGit::default(), &repo(), "m", "h"),
            None
        );
    }

    #[test]
    fn archivos_de_trabajo_desde_la_base_comun() {
        let git = FalsoGit::default().con("merge-base m h", Ok("b\n")).con(
            "diff --name-only --no-renames --diff-filter=A b..h",
            Ok("src/a.rs\n\nsrc/b.rs\n"),
        );
        assert_eq!(
            archivos_de_trabajo(&git, &repo(), "m", "h", Some("--diff-filter=A")).ok(),
            Some(vec!["src/a.rs".to_string(), "src/b.rs".to_string()])
        );
        assert!(archivos_de_trabajo(&FalsoGit::default(), &repo(), "m", "h", None).is_err());
    }

    #[test]
    fn punta_en_main_a_salvo() {
        let git = FalsoGit::default()
            .con("rev-parse refs/remotes/origin/main", Ok("m\n"))
            .con("merge-base --is-ancestor t m", Ok(""));
        assert!(punta_a_salvo(&git, Path::new("/p"), "t"));
    }

    #[test]
    fn punta_solo_en_otro_remoto_a_salvo() {
        let git = FalsoGit::default()
            .con("rev-parse refs/remotes/origin/main", Ok("m\n"))
            .con("merge-base --is-ancestor t m", Err(""))
            .con("branch --remotes --contains t", Ok("  origin/otra\n"));
        assert!(punta_a_salvo(&git, Path::new("/p"), "t"));
    }

    #[test]
    fn punta_solo_local_no_a_salvo() {
        let git = FalsoGit::default()
            .con("rev-parse refs/remotes/origin/main", Ok("m\n"))
            .con("merge-base --is-ancestor t m", Err(""))
            .con("branch --remotes --contains t", Ok(""));
        assert!(!punta_a_salvo(&git, Path::new("/p"), "t"));
        assert!(!punta_a_salvo(&FalsoGit::default(), Path::new("/p"), "t"));
    }
}
