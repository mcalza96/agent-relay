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
use std::path::{Path, PathBuf};

/// What a release download leaves in the staging dir.
pub struct Descarga {
    /// The downloaded binary.
    pub binario: PathBuf,
    /// Its `.sha256` sidecar.
    pub sha: PathBuf,
}

/// Release forge behind `dist publish` and `dist update`.
pub trait Forge {
    /// Is `gh` on the PATH (like Python `shutil.which`)?
    fn hay_gh(&self, gh: &str) -> bool;

    /// Does `gh release view <tag> --repo <releases>` exit 0?
    fn tag_existe(&self, gh: &str, releases: &str, tag: &str) -> Result<bool, String>;

    /// The latest tag (`gh release view --json tagName -q .tagName`).
    fn ultimo_tag(&self, gh: &str, releases: &str) -> Result<String, String>;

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

    /// `gh release download <tag> ... --dir <destino>`; returns what landed.
    fn descargar(
        &self,
        gh: &str,
        releases: &str,
        tag: &str,
        destino: &Path,
    ) -> Result<Descarga, String>;

    /// `GET <url>` with `Accept: <accept>` (and `Bearer` when `token` is set).
    fn http_get(&self, url: &str, token: Option<&str>, accept: &str) -> Result<Vec<u8>, String>;
}

/// Latest release plus its asset URLs, from `GET <api>/repos/<r>/releases/latest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ultimo {
    /// Release tag.
    pub tag: String,
    /// Platform binary asset URL.
    pub binario_url: String,
    /// `.sha256` asset URL.
    pub sha_url: String,
}

/// Parses the `releases/latest` body; mirrors `update.descarga_token` errors.
pub fn ultimo_de(cuerpo: &[u8], releases: &str) -> Result<Ultimo, super::update::Error> {
    let esperado = super::update::activo_objetivo()?;
    let sha_esperado = super::update::sha_objetivo()?;
    let valor: serde_json::Value =
        serde_json::from_slice(cuerpo).map_err(|e| super::update::Error::Release {
            detalle: format!(
                "el release no trae {esperado} + .sha256 (¿token sin acceso a {releases}?): {e}; sin cambios"
            ),
        })?;
    let tag = valor
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| super::update::Error::Release {
            detalle: format!(
                "el release no trae {esperado} + .sha256 (¿token sin acceso a {releases}?): sin tag; sin cambios"
            ),
        })?
        .to_string();
    let mut binario_url = None;
    let mut sha_url = None;
    if let Some(activos) = valor.get("assets").and_then(|v| v.as_array()) {
        for activo in activos {
            let nombre = activo.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let url = activo.get("url").and_then(|v| v.as_str()).unwrap_or("");
            if nombre == esperado {
                binario_url = Some(url.to_string());
            } else if nombre == sha_esperado.as_str() {
                sha_url = Some(url.to_string());
            }
        }
    }
    match (binario_url, sha_url) {
        (Some(binario_url), Some(sha_url)) => Ok(Ultimo {
            tag,
            binario_url,
            sha_url,
        }),
        _ => Err(super::update::Error::Release {
            detalle: format!(
                "el release no trae {esperado} + .sha256 (¿token sin acceso a {releases}?): sin assets; sin cambios"
            ),
        }),
    }
}

/// Scripted forge double: the single `Forge` fake of the workspace.
///
/// Keys mirror the `gh` invocation after the binary (`"existe <releases>
/// <tag>"`, `"ultimo <releases>"`, `"crear"`, `"descargar <releases>
/// <tag>"`); unknown calls fail closed, like a broken network.
#[derive(Default)]
pub struct FakeForge {
    /// Whether `gh` is on the PATH.
    pub con_gh: bool,
    /// Scripted answers (`Ok` body or `Err` detail).
    pub respuestas: HashMap<String, Result<String, String>>,
    /// Bytes the download drops as the platform binary.
    pub descarga_binario: Vec<u8>,
    /// Text the download drops as the `.sha256` sidecar.
    pub descarga_sha: String,
    /// Scripted `http_get` bodies by `(url, accept)`.
    pub http: HashMap<(String, String), Vec<u8>>,
    /// Scripted `http_get` failure.
    pub http_falla: Option<String>,
    /// Created releases, in order (`releases`, `tag`, `notas`).
    pub creados: std::cell::RefCell<Vec<(String, String, String)>>,
    /// Downloads served, in order (`releases`, `tag`).
    pub descargados: std::cell::RefCell<Vec<(String, String)>>,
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

    /// The happy download: these bytes plus their `.sha256` text.
    pub fn con_descarga(mut self, binario: &[u8], sha: &str) -> Self {
        self.descarga_binario = binario.to_vec();
        self.descarga_sha = sha.to_string();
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

    fn ultimo_tag(&self, _gh: &str, releases: &str) -> Result<String, String> {
        self.buscar(&format!("ultimo {releases}"))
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

    fn descargar(
        &self,
        _gh: &str,
        releases: &str,
        tag: &str,
        destino: &Path,
    ) -> Result<Descarga, String> {
        self.buscar(&format!("descargar {releases} {tag}"))?;
        self.descargados
            .borrow_mut()
            .push((releases.to_string(), tag.to_string()));
        let Ok(objetivo) = super::update::activo_objetivo() else {
            return Err("sin binario publicado para esta plataforma; sin cambios".to_string());
        };
        let Ok(sha_nombre) = super::update::sha_objetivo() else {
            return Err("sin binario publicado para esta plataforma; sin cambios".to_string());
        };
        let binario = destino.join(objetivo);
        let sha = destino.join(sha_nombre);
        std::fs::write(&binario, &self.descarga_binario)
            .map_err(|e| format!("el doble no escribe: {e}"))?;
        std::fs::write(&sha, &self.descarga_sha)
            .map_err(|e| format!("el doble no escribe: {e}"))?;
        Ok(Descarga { binario, sha })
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
