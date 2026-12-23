//! Release forge seam for `update` (RUST-92-DIST, part A).
//!
//! The pure decisions live in [`super::update`]; every HTTPS effect goes
//! through [`Forge`] so tests script [`FakeForge`] instead of touching the
//! network. [`super::forge_cli::ForgeCli`] shells out to `curl`.
//!
//! The trait lives here and not in `relay-core` on purpose: the release
//! surface is dist-only, and the shared crates are frozen for this ticket.

use std::collections::HashMap;

/// Release forge behind `dist update` (public package download, over
/// unauthenticated HTTPS: no `gh` and no token, UPDATE-COMPLETO).
pub trait Forge {
    /// Is `gh` on the PATH (like Python `shutil.which`)? Kept as the
    /// one PATH lookup SETUP-GUIADO reuses for any program name.
    fn hay_gh(&self, gh: &str) -> bool;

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
/// Unknown calls fail closed, like a broken network.
#[derive(Default)]
pub struct FakeForge {
    /// Whether `gh` is on the PATH.
    pub con_gh: bool,
    /// Scripted `http_get` bodies by `(url, accept)`.
    pub http: HashMap<(String, String), Vec<u8>>,
    /// Scripted `http_get` failure.
    pub http_falla: Option<String>,
}

impl FakeForge {
    /// A scripted `http_get` body.
    pub fn con_http(mut self, url: &str, accept: &str, cuerpo: &[u8]) -> Self {
        self.http
            .insert((url.to_string(), accept.to_string()), cuerpo.to_vec());
        self
    }
}

impl Forge for FakeForge {
    fn hay_gh(&self, _gh: &str) -> bool {
        self.con_gh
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
