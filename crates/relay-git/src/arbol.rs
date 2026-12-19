#![forbid(unsafe_code)]
//! Typed runs of the `git` CLI: tree ids and merge bases (D4).
//!
//! [`Git`] is the injected seam: production runs the CLI ([`GitCli`]),
//! tests use [`FalsoGit`] or the fixture repos in
//! `relay_core::testkit::git`. No `std::env` here.

use relay_core::ids::{ArbolId, Sha};
use std::collections::HashMap;
use std::path::Path;

use crate::Error;

/// How git is invoked, injectable for tests.
pub trait Git {
    /// Run `git -C <repo> <args>`; stdout stripped on rc 0.
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, Error>;

    /// Run with extra environment (`GIT_INDEX_FILE` for conserve).
    /// Defaults to plain `correr`: doubles that never set env keep working.
    fn correr_con_env(
        &self,
        repo: &Path,
        args: &[&str],
        _env: &[(&str, &str)],
    ) -> Result<String, Error> {
        self.correr(repo, args)
    }

    /// Run and return stdout as raw bytes: file contents are not trimmed and
    /// not forced through UTF-8 (`git cat-file blob`). Defaults to `correr`
    /// for doubles; the real CLI keeps the exact bytes.
    fn correr_bytes(&self, repo: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
        self.correr(repo, args).map(String::into_bytes)
    }
}

/// The real CLI.
pub struct GitCli;

impl Git for GitCli {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, Error> {
        self.correr_con_env(repo, args, &[])
    }

    fn correr_bytes(&self, repo: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
        let inicio = std::time::Instant::now();
        let salida = relay_core::entorno::entorno_git()
            .arg("-C")
            .arg(repo)
            .args(args)
            .envs(relay_core::entorno::SESSION_NO_EDITOR)
            .output();
        relay_core::medida::externo("git", args, inicio.elapsed());
        let salida = salida.map_err(|e| Error::Git {
            args: args.join(" "),
            detalle: e.to_string(),
        })?;
        if !salida.status.success() {
            return Err(Error::Git {
                args: args.join(" "),
                detalle: String::from_utf8_lossy(&salida.stderr).trim().to_string(),
            });
        }
        Ok(salida.stdout)
    }

    fn correr_con_env(
        &self,
        repo: &Path,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Result<String, Error> {
        // No git the core spawns can open an editor: the pinned session
        // editor wins over any caller-provided value, generalizing the old
        // per-call `-c core.editor=true`.
        let inicio = std::time::Instant::now();
        let salida = relay_core::entorno::entorno_git()
            .arg("-C")
            .arg(repo)
            .args(args)
            .envs(env.iter().copied())
            .envs(relay_core::entorno::SESSION_NO_EDITOR)
            .output();
        relay_core::medida::externo("git", args, inicio.elapsed());
        let salida = salida.map_err(|e| Error::Git {
            args: args.join(" "),
            detalle: e.to_string(),
        })?;
        if !salida.status.success() {
            return Err(Error::Git {
                args: args.join(" "),
                detalle: String::from_utf8_lossy(&salida.stderr).trim().to_string(),
            });
        }
        Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string())
    }
}

/// Scripted double for unit tests: `respuestas` keys are `"a b c"` joins.
///
/// Unknown commands fail closed, like a broken repo.
#[derive(Default)]
pub struct FalsoGit {
    /// Command text to stdout (or `Err` text on failure).
    pub respuestas: HashMap<String, Result<String, String>>,
}

impl FalsoGit {
    /// One scripted answer.
    pub fn con(mut self, args: &str, salida: Result<&str, &str>) -> Self {
        self.respuestas.insert(
            args.to_string(),
            salida.map(str::to_string).map_err(str::to_string),
        );
        self
    }
}

impl Git for FalsoGit {
    fn correr(&self, _repo: &Path, args: &[&str]) -> Result<String, Error> {
        self.correr_con_env(_repo, args, &[])
    }

    fn correr_con_env(
        &self,
        _repo: &Path,
        args: &[&str],
        _env: &[(&str, &str)],
    ) -> Result<String, Error> {
        let clave = args.join(" ");
        match self.respuestas.get(&clave) {
            Some(Ok(salida)) => Ok(salida.clone()),
            Some(Err(detalle)) => Err(Error::Git {
                args: clave,
                detalle: detalle.clone(),
            }),
            None => Err(Error::Git {
                args: clave,
                detalle: "sin respuesta del doble".to_string(),
            }),
        }
    }
}

/// Tree of `rev` (`rev-parse <rev>^{tree}`).
pub fn arbol_de(git: &impl Git, repo: &Path, rev: &str) -> Result<ArbolId, Error> {
    let arbol = git.correr(repo, &["rev-parse", &format!("{rev}^{{tree}}")])?;
    ArbolId::nuevo(primera_linea(&arbol)).map_err(Error::Id)
}

/// Merge base of `a` and `b` (`merge-base`).
pub fn base(git: &impl Git, repo: &Path, a: &str, b: &str) -> Result<Sha, Error> {
    let sha = git.correr(repo, &["merge-base", a, b])?;
    Sha::nuevo(primera_linea(&sha)).map_err(Error::Id)
}

/// Tree of the `main`+`head` fusion without touching index or worktree.
///
/// `Err(Conflicto)` when the fusion has text conflicts (rc 1 of the
/// temporary `merge-tree`); any other failure is `Err(Git)`.
pub fn arbol_fusion<G: Git + ?Sized>(
    git: &G,
    repo: &Path,
    main: &str,
    head: &str,
) -> Result<ArbolId, Error> {
    match git.correr(
        repo,
        &["merge-tree", "--write-tree", "--no-messages", main, head],
    ) {
        Ok(salida) => ArbolId::nuevo(primera_linea(&salida)).map_err(Error::Id),
        Err(Error::Git { detalle, .. }) if conflicto(&detalle) => Err(Error::Conflicto {
            main: main.to_string(),
            head: head.to_string(),
        }),
        Err(e) => Err(e),
    }
}

/// First line: `merge-tree` and friends may print one line per result.
#[must_use]
pub fn primera_linea(salida: &str) -> &str {
    salida.lines().next().unwrap_or("")
}

/// `docs/MAQUINA.md` del commit validado (`{sha}:docs/MAQUINA.md`), `None`
/// cuando el commit no trae ese archivo o git falla: el llamador usa entonces
/// el catálogo compilado. Un archivo presente pero imposible de parsear no cae
/// aquí: falla cerrado en la validación.
pub fn maquina_del_commit(git: &dyn Git, project: &Path, sha: &str) -> Option<String> {
    if sha.is_empty() {
        return None;
    }
    git.correr(
        project,
        &["show", &format!("{sha}:{}", relay_core::maquina::DOC_PATH)],
    )
    .ok()
}

/// The temporary `merge-tree` reports conflicts on stdout, not via rc alone.
fn conflicto(detalle: &str) -> bool {
    detalle.is_empty() || detalle.contains("conflict") || detalle.contains("error: ")
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::path::PathBuf;

    fn repo() -> PathBuf {
        PathBuf::from("/tmp/no-existe-rust-42")
    }

    #[test]
    fn arbol_toma_la_primera_linea() {
        let git = FalsoGit::default().con("rev-parse a^{tree}", Ok("a1234567\nextra"));
        let arbol = arbol_de(&git, &repo(), "a");
        assert!(matches!(&arbol, Ok(a) if a.as_str() == "a1234567"));
    }

    #[test]
    fn arbol_invalido_es_error_de_id() {
        let git = FalsoGit::default().con("rev-parse a^{tree}", Ok("no-es-hex!!"));
        assert!(matches!(arbol_de(&git, &repo(), "a"), Err(Error::Id(_))));
    }

    #[test]
    fn sin_respuesta_falla_cerrado() {
        let git = FalsoGit::default();
        assert!(matches!(
            arbol_de(&git, &repo(), "a"),
            Err(Error::Git { .. })
        ));
    }

    #[test]
    fn fusion_sin_salida_es_conflicto() {
        let git = FalsoGit::default().con("merge-tree --write-tree --no-messages m h", Err(""));
        assert!(matches!(
            arbol_fusion(&git, &repo(), "m", "h"),
            Err(Error::Conflicto { .. })
        ));
    }
}
