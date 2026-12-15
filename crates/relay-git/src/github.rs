#![forbid(unsafe_code)]
//! Typed runs of the `gh` CLI behind [`relay_core::GitHub`] (D4, RUST-62).
//!
//! [`GitHub`] is the injected seam: production shells out ([`GhCli`]),
//! tests use [`relay_core::entorno::testkit::FalsoGitHub`]. The checks in
//! [`validar_identidad`] and [`filtrar_abiertas`] are the byte-identical
//! port of `pr_watch.pull_identity` / `_pulls`: every rejection keeps the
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
    let salida = Command::new("gh").current_dir(repo).args(args).output();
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

/// Forty lowercase hex digits, like `pr_watch.SHA`.
#[must_use]
pub fn es_sha40(texto: &str) -> bool {
    texto.len() == 40
        && texto
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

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
