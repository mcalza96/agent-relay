#![forbid(unsafe_code)]
//! Typed runs of the `gh` CLI behind [`relay_core::GitHub`] (D4, RUST-62).
//!
//! [`GitHub`] is the injected seam: production shells out ([`GhCli`]),
//! tests use [`relay_core::entorno::testkit::FakeGitHub`]. The checks in
//! [`validar_identidad`] and [`filtrar_abiertas`] are the byte-identical
//! port of the former Python PR-watch `pull_identity` / `_pulls`: every rejection keeps the
//! exact Spanish wording, like `relay-rules` does for its rules.

use relay_core::ids::NumeroPr;
use relay_core::GitHub;
use serde_json::Value;
use std::process::Command;

use crate::Error;

/// The real forge: the `gh` CLI, like the Python port under test.
pub struct GhCli;

fn correr(repo: &str, args: &[&str]) -> Result<String, Error> {
    let inicio = std::time::Instant::now();
    // On Windows the resolved PATH hit, so a `gh.cmd` first on PATH (a
    // wrapper or a test double) wins over a later `gh.exe`:
    // `Command::new("gh")` alone only finds `.exe` spellings (the same
    // rule `entorno_git` applies to `git`). Without it the full-gate PR
    // cutoff never sees a `.cmd` double (WIN-TESTS-ENTORNO).
    let programa =
        relay_core::fs::resolve_program("gh").unwrap_or_else(|| std::path::PathBuf::from("gh"));
    let salida = Command::new(programa).current_dir(repo).args(args).output();
    relay_core::medida::externo("gh", args, inicio.elapsed());
    let salida = salida.map_err(|e| Error::Forja {
        args: args.join(" "),
        detalle: e.to_string(),
    })?;
    if !salida.status.success() {
        return Err(Error::Forja {
            args: args.join(" "),
            detalle: String::from_utf8_lossy(&salida.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

impl GitHub for GhCli {
    fn repo_visto(&self, repo: &str) -> Result<String, String> {
        let salida = relay_core::entorno::entorno_git()
            .arg("-C")
            .arg(repo)
            .args(["config", "--get", "remote.origin.url"])
            .output()
            .map_err(|e| format!("no se pudo verificar origin: {e}"))?;
        if !salida.status.success() {
            return Err("no se pudo verificar origin".to_string());
        }
        let url = String::from_utf8_lossy(&salida.stdout).trim().to_string();
        nombre_origen(&url)
            .ok_or_else(|| "origin no identifica un repositorio owner/name".to_string())
    }

    fn nombre_forja(&self, repo: &str) -> Result<String, String> {
        // A github.com origin already names the repo: no `gh repo view` (GraphQL quota).
        if let Some(nombre) = origen_url(repo).as_deref().and_then(nombre_de_github) {
            return Ok(nombre);
        }
        correr(
            repo,
            &[
                "repo",
                "view",
                "--json",
                "nameWithOwner",
                "--jq",
                ".nameWithOwner",
            ],
        )
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
    }

    fn api(&self, repo: &str, ruta: &str) -> Result<String, String> {
        correr(repo, &["api", ruta]).map_err(|e| e.to_string())
    }

    fn pr_view(&self, repo: &str, number: u64) -> Result<String, String> {
        correr(
            repo,
            &[
                "pr",
                "view",
                &number.to_string(),
                "--json",
                "state,mergeCommit",
            ],
        )
        .map_err(|e| e.to_string())
    }

    fn api_paginada(&self, repo: &str, ruta: &str) -> Result<String, String> {
        correr(repo, &["api", "--paginate", "--slurp", ruta]).map_err(|e| e.to_string())
    }

    fn crear_pr(
        &mut self,
        repo: &str,
        base: &str,
        head: &str,
        titulo: &str,
        cuerpo: &str,
    ) -> Result<u64, String> {
        let salida = correr(
            repo,
            &[
                "pr", "create", "--base", base, "--head", head, "--title", titulo, "--body", cuerpo,
            ],
        )
        .map_err(|e| e.to_string())?;
        let numero = salida
            .trim()
            .rsplit('/')
            .next()
            .unwrap_or("")
            .parse::<u64>()
            .map_err(|_| format!("gh no devolvió el número de la PR creada: {salida:?}"))?;
        NumeroPr::nuevo(numero)
            .map(|n| n.get())
            .map_err(|e| e.to_string())
    }

    fn cerrar_pr(&mut self, repo: &str, numero: u64, comentario: &str) -> Result<(), String> {
        correr(
            repo,
            &["pr", "close", &numero.to_string(), "--comment", comentario],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    fn comentar(&self, repo: &str, numero: u64, texto: &str) -> Result<(), String> {
        correr(
            repo,
            &["pr", "comment", &numero.to_string(), "--body", texto],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }
}

/// PR state as the forge reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    /// Open against its base.
    Open,
    /// Merged into its base.
    Merged,
    /// Closed without merge.
    Closed,
}

impl PrState {
    /// Parses the `state` of `gh pr view` (`OPEN`, `MERGED`, `CLOSED`);
    /// anything else is doubt (`None`).
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "OPEN" => Some(Self::Open),
            "MERGED" => Some(Self::Merged),
            "CLOSED" => Some(Self::Closed),
            _ => None,
        }
    }

    /// The forge already finished the PR (merged or closed): closing it,
    /// commenting or warning about it would be noise.
    #[must_use]
    pub fn hecha(self) -> bool {
        matches!(self, Self::Merged | Self::Closed)
    }
}

/// State of a PR from the raw body of `GitHub::pr_view`; `None` on a read
/// failure or an odd shape (doubt: the caller goes on).
#[must_use]
pub fn estado_pr(crudo: Result<String, String>) -> Option<PrState> {
    let vista: Value = serde_json::from_str(&crudo.ok()?).ok()?;
    PrState::parse(vista.get("state")?.as_str()?)
}

/// Closes the PR with a comment once: a PR the forge already has `MERGED`
/// or `CLOSED` is done, so it is neither closed nor commented (the open
/// listing can be stale). `Ok(false)` when there was nothing to do,
/// `Ok(true)` when this call closed it, `Err` when it is still open and
/// the close failed.
pub fn retirar_pr(
    gh: &mut dyn GitHub,
    repo: &str,
    numero: u64,
    comentario: &str,
) -> Result<bool, String> {
    if estado_pr(gh.pr_view(repo, numero)).is_some_and(PrState::hecha) {
        return Ok(false);
    }
    match gh.cerrar_pr(repo, numero, comentario) {
        Ok(()) => Ok(true),
        Err(e) => {
            if estado_pr(gh.pr_view(repo, numero)).is_some_and(PrState::hecha) {
                Ok(false)
            } else {
                Err(e)
            }
        }
    }
}

fn origen_url(repo: &str) -> Option<String> {
    let salida = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(repo)
        .args(["config", "--get", "remote.origin.url"])
        .output()
        .ok()?;
    salida
        .status
        .success()
        .then(|| String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

/// `owner/name` of an origin URL whose host is GitHub; `None` for any other
/// forge (port of `_nombre_de_github`).
#[must_use]
pub fn nombre_de_github(url: &str) -> Option<String> {
    let host = match url.split_once("://") {
        Some((_, resto)) => {
            let autoridad = resto.split('/').next().unwrap_or("");
            let sin_usuario = autoridad.rsplit('@').next().unwrap_or("");
            sin_usuario.split(':').next().unwrap_or("").to_string()
        }
        None => {
            let (antes, _) = url.split_once(':')?;
            antes.rsplit('@').next().unwrap_or("").to_string()
        }
    };
    let host = host.to_lowercase();
    if host != "github.com" && host != "www.github.com" {
        return None;
    }
    nombre_origen(url)
}

/// `owner/name`: the two checks are the port of `_origin_name`.
#[must_use]
pub fn es_repositorio(nombre: &str) -> bool {
    let (dueno, repo) = match nombre.split_once('/') {
        Some(partes) => partes,
        None => return false,
    };
    !dueno.is_empty()
        && !repo.is_empty()
        && !dueno.contains('/')
        && parte_repo(dueno)
        && parte_repo(repo)
}

fn parte_repo(parte: &str) -> bool {
    let mut letras = parte.chars();
    match letras.next() {
        Some(c) if c.is_ascii_alphanumeric() => (),
        _ => return false,
    }
    letras.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

/// `owner/name` from an origin URL (port of `_origin_name`).
#[must_use]
pub fn nombre_origen(url: &str) -> Option<String> {
    let sin_esquema = match url.split_once("://") {
        Some((_, resto)) => resto.split_at(resto.find('/').unwrap_or(resto.len())).1,
        None => match url.split_once(':') {
            Some((_, ruta)) => ruta,
            None => return None,
        },
    };
    let nombre = sin_esquema
        .trim_matches('/')
        .strip_suffix(".git")
        .unwrap_or_else(|| sin_esquema.trim_matches('/'));
    let nombre = nombre.trim_matches('/');
    es_repositorio(nombre).then(|| nombre.to_string())
}

/// Forty lowercase hex digits (a commit SHA).
#[must_use]
pub fn es_sha40(texto: &str) -> bool {
    texto.len() == 40
        && texto
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub mod chequeos;
pub mod estado;
pub mod pulls;

fn texto(valor: Option<&Value>) -> Option<&str> {
    valor.and_then(Value::as_str)
}

#[cfg(test)]
mod pruebas_nombre {
    use super::nombre_de_github;

    #[test]
    fn nombre_de_github_sale_del_remoto_y_otra_forja_es_none() {
        for url in [
            "git@github.com:o/r.git",
            "https://github.com/o/r",
            "https://x@www.github.com/o/r.git",
        ] {
            assert_eq!(nombre_de_github(url).as_deref(), Some("o/r"), "{url}");
        }
        for url in [
            "git@gitlab.com:o/r.git",
            "https://example.org/o/r",
            "sin-forma",
        ] {
            assert_eq!(nombre_de_github(url), None, "{url}");
        }
    }
}

#[cfg(test)]
mod pruebas_retiro {
    use super::{retirar_pr, PrState};
    use relay_core::testkit::github::FakeGitHub;
    use relay_core::GitHub;
    use std::cell::Cell;

    const ABIERTA: &str = r#"{"state":"OPEN","mergeCommit":null}"#;
    const MERGEADA: &str = r#"{"state":"MERGED","mergeCommit":{"oid":"abc"}}"#;

    #[test]
    fn estado_pr_lee_la_vista_y_la_duda_es_none() {
        assert_eq!(super::estado_pr(Ok(ABIERTA.into())), Some(PrState::Open));
        assert_eq!(super::estado_pr(Ok(MERGEADA.into())), Some(PrState::Merged));
        assert_eq!(super::estado_pr(Err("gh caído".into())), None);
        assert_eq!(super::estado_pr(Ok("{}".into())), None);
    }

    #[test]
    fn una_pr_mergeada_o_cerrada_no_se_cierra_ni_se_comenta() {
        for (numero, vista) in [
            (7, MERGEADA),
            (8, r#"{"state":"CLOSED","mergeCommit":null}"#),
        ] {
            let clave = format!("pr view {numero}");
            let mut gh = FakeGitHub::default().with(&clave, Ok(vista));
            assert_eq!(retirar_pr(&mut gh, "/p", numero, "listo"), Ok(false));
            assert!(gh.closed.is_empty() && gh.comments.is_empty());
        }
    }

    #[test]
    fn una_pr_abierta_se_cierra_una_vez_con_su_comentario() {
        let mut gh = FakeGitHub::default().with("pr view 7", Ok(ABIERTA));
        assert_eq!(retirar_pr(&mut gh, "/p", 7, "listo"), Ok(true));
        assert_eq!(gh.closed, [7]);
        assert_eq!(gh.comments, [(7, "listo".to_string())]);
    }

    #[test]
    fn un_fallo_real_con_la_pr_abierta_se_conserva() {
        let mut gh = FakeGitHub::default()
            .with("pr view 7", Ok(ABIERTA))
            .with("pr close 7", Err("GH 503"));
        assert!(retirar_pr(&mut gh, "/p", 7, "listo").is_err());
        assert!(gh.closed.is_empty());
    }

    /// The merge wins the race after the close-time pre-check: the failed
    /// close re-reads the forge, sees it merged and reports nothing.
    #[test]
    fn la_carrera_con_el_merge_no_genera_aviso() {
        struct Carrera {
            vistas: Cell<u32>,
        }
        impl GitHub for Carrera {
            fn repo_visto(&self, _repo: &str) -> Result<String, String> {
                unreachable!("not used")
            }
            fn nombre_forja(&self, _repo: &str) -> Result<String, String> {
                unreachable!("not used")
            }
            fn api(&self, _repo: &str, _ruta: &str) -> Result<String, String> {
                unreachable!("not used")
            }
            fn pr_view(&self, _repo: &str, _numero: u64) -> Result<String, String> {
                let n = self.vistas.get();
                self.vistas.set(n + 1);
                Ok(if n == 0 { ABIERTA } else { MERGEADA }.to_string())
            }
            fn crear_pr(
                &mut self,
                _repo: &str,
                _base: &str,
                _head: &str,
                _titulo: &str,
                _cuerpo: &str,
            ) -> Result<u64, String> {
                unreachable!("not used")
            }
            fn cerrar_pr(
                &mut self,
                _repo: &str,
                _numero: u64,
                _comentario: &str,
            ) -> Result<(), String> {
                Err("Pull request can't be closed because it was already merged".into())
            }
            fn comentar(&self, _repo: &str, _numero: u64, _texto: &str) -> Result<(), String> {
                unreachable!("not used")
            }
        }

        let mut gh = Carrera {
            vistas: Cell::new(0),
        };
        assert_eq!(retirar_pr(&mut gh, "/p", 7, "listo"), Ok(false));
        assert_eq!(gh.vistas.get(), 2, "the failed close re-checks the forge");
    }
}
