//! Release forge seam for `publish` and `update` (RUST-92-DIST, part A).
//!
//! The pure decisions live in [`super::publish`] and [`super::update`]; every
//! `gh` or HTTPS effect goes through [`Forge`] so tests script
//! [`FakeForge`] instead of touching the network. [`super::forge_cli::ForgeCli`] shells out
//! to the `gh` CLI and to `curl`, like `relay-git::GhCli` does.
//!
//! The trait lives here and not in `relay-core` on purpose: the release
//! surface is dist-only, and the shared crates are frozen for this ticket.

use std::collections::HashMap;
use std::path::Path;

/// Release forge behind `dist publish` (owner-gated, over `gh`) and
/// `dist update` (public package download, over unauthenticated HTTPS:
/// no `gh` and no token on that path, UPDATE-COMPLETO).
pub trait Forge {
    /// Is `gh` on the PATH (like Python `shutil.which`)? Kept as the
    /// one PATH lookup SETUP-GUIADO reuses for any program name.
    fn hay_gh(&self, gh: &str) -> bool;

    /// Does `gh release view <tag> --repo <releases>` exit 0?
    fn tag_existe(&self, gh: &str, releases: &str, tag: &str) -> Result<bool, String>;

    /// `gh release create <tag> <assets...> --repo <releases> ...`.
    fn crear_release(
        &self,
        gh: &str,
        releases: &str,
        tag: &str,
        binario: &Path,
        sha: &Path,
        notas: &str,
    ) -> Result<(), String>;

    /// `GET <url>` with `Accept: <accept>` (and `Bearer` when `token` is set).
    fn http_get(&self, url: &str, token: Option<&str>, accept: &str) -> Result<Vec<u8>, String>;
}

/// Latest release plus its package asset URLs, from
/// `GET <api>/repos/<r>/releases/latest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ultimo {
    /// Release tag.
    pub tag: String,
    /// Platform package asset URL.
    pub paquete_url: String,
    /// Package `.sha256` asset URL.
    pub sha_url: String,
}

/// Parses the `releases/latest` body into the package assets.
pub fn ultimo_de(cuerpo: &[u8], releases: &str) -> Result<Ultimo, super::update::Error> {
    let esperado = super::update::paquete_objetivo()?;
    let sha_esperado = super::update::paquete_sha_objetivo()?;
    let sin_assets = |extra: String| super::update::Error::Release {
        detalle: format!(
            "the release does not carry {esperado} + .sha256 (no access to \
             {releases}?): {extra}; nothing changed"
        ),
    };
    let valor: serde_json::Value =
        serde_json::from_slice(cuerpo).map_err(|e| sin_assets(e.to_string()))?;
    let tag = valor
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| sin_assets("no tag".to_string()))?
        .to_string();
    let mut paquete_url = None;
    let mut sha_url = None;
    if let Some(activos) = valor.get("assets").and_then(|v| v.as_array()) {
        for activo in activos {
            let nombre = activo.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let url = activo.get("url").and_then(|v| v.as_str()).unwrap_or("");
            if nombre == esperado {
                paquete_url = Some(url.to_string());
            } else if nombre == sha_esperado {
                sha_url = Some(url.to_string());
            }
        }
    }
    match (paquete_url, sha_url) {
        (Some(paquete_url), Some(sha_url)) => Ok(Ultimo {
            tag,
            paquete_url,
            sha_url,
        }),
        _ => Err(sin_assets("missing assets".to_string())),
    }
}

/// Scripted forge double: the single `Forge` fake of the workspace.
///
/// Keys mirror the `gh` invocation after the binary (`"existe <releases>
/// <tag>"`, `"crear"`); unknown calls fail closed, like a broken network.
#[derive(Default)]
pub struct FakeForge {
    /// Whether `gh` is on the PATH.
    pub con_gh: bool,
    /// Scripted answers (`Ok` body or `Err` detail).
    pub respuestas: HashMap<String, Result<String, String>>,
    /// Scripted `http_get` bodies by `(url, accept)`.
    pub http: HashMap<(String, String), Vec<u8>>,
    /// Scripted `http_get` failure.
    pub http_falla: Option<String>,
    /// Created releases, in order (`releases`, `tag`, `notas`).
    pub creados: std::cell::RefCell<Vec<(String, String, String)>>,
}

impl FakeForge {
    /// A scripted answer for `clave`.
    pub fn con(mut self, clave: &str, salida: Result<&str, &str>) -> Self {
        self.respuestas.insert(
            clave.to_string(),
            salida.map(str::to_string).map_err(str::to_string),
        );
        self
    }

    /// A scripted `http_get` body.
    pub fn con_http(mut self, url: &str, accept: &str, cuerpo: &[u8]) -> Self {
        self.http
            .insert((url.to_string(), accept.to_string()), cuerpo.to_vec());
        self
    }

    fn buscar(&self, clave: &str) -> Result<String, String> {
        match self.respuestas.get(clave) {
            Some(Ok(salida)) => Ok(salida.clone()),
            Some(Err(detalle)) => Err(detalle.clone()),
            None => Err(format!("sin respuesta del doble: {clave}")),
        }
    }
}

impl Forge for FakeForge {
    fn hay_gh(&self, _gh: &str) -> bool {
        self.con_gh
    }

    fn tag_existe(&self, _gh: &str, releases: &str, tag: &str) -> Result<bool, String> {
        Ok(self.buscar(&format!("existe {releases} {tag}"))? == "si")
    }

    fn crear_release(
        &self,
        _gh: &str,
        releases: &str,
        tag: &str,
        _binario: &Path,
        _sha: &Path,
        notas: &str,
    ) -> Result<(), String> {
        self.buscar("crear")?;
        self.creados
            .borrow_mut()
            .push((releases.to_string(), tag.to_string(), notas.to_string()));
        Ok(())
    }

    fn http_get(&self, url: &str, _token: Option<&str>, accept: &str) -> Result<Vec<u8>, String> {
        if let Some(detalle) = &self.http_falla {
            return Err(detalle.clone());
        }
        self.http
            .get(&(url.to_string(), accept.to_string()))
            .cloned()
            .ok_or_else(|| format!("sin respuesta del doble: http {url}"))
    }
}
