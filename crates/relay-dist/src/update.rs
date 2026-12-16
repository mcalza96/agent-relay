//! Native `dist update` (RUST-92-DIST, part A; RELEASE-V02).
//!
//! Downloads the platform binary plus its `.sha256` from `mcalza96/agent-relay`
//! (over `gh`, or over the API with a fine-grained read-only token when
//! `gh` is missing), verifies the digest before touching anything
//! installed, swaps atomically keeping `<destino>.anterior`, and rolls
//! back without the network. Rollback without a saved copy is refused.

use std::path::{Path, PathBuf};
use thiserror::Error;

/// Release repo (RELEASE-V02: the public repo; the private
/// `agent-relay-releases` is archived). The effective repo still comes
/// from config (`releases` in `proyecto.toml`) or `--releases`: this is
/// only the fallback when neither declares one.
pub const RELEASES: &str = "mcalza96/agent-relay";

/// Env var with the read-only fallback token (parity).
pub const TOKEN_ENV: &str = "AGENT_RELAY_RELEASES_TOKEN";

/// Forge API root (parity).
pub const API: &str = "https://api.github.com";

/// Binary asset for an (`os`, `arch`) pair: the `lipo` universal binary
/// on macOS (any arch), the x86_64 build on Linux, nothing elsewhere
/// (Windows waits for epic-windows). Pure so the table is testable.
#[must_use]
pub fn activo_para(os: &str, arch: &str) -> Option<&'static str> {
    if os == "macos" {
        Some("relay-macos-universal")
    } else if os == "linux" && arch == "x86_64" {
        Some("relay-linux-x86_64")
    } else {
        None
    }
}

/// Binary asset of this platform; fails on platforms with no published
/// binary (Linux aarch64, Windows) before touching the disk.
pub fn activo_objetivo() -> Result<&'static str, Error> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    activo_para(os, arch).ok_or_else(|| Error::Release {
        detalle: format!("sin binario publicado para {os}-{arch}; sin cambios"),
    })
}

/// `.sha256` sidecar of [`activo_objetivo`].
pub fn sha_objetivo() -> Result<String, Error> {
    Ok(format!("{}.sha256", activo_objetivo()?))
}

/// What can fail while updating.
#[derive(Debug, Error)]
pub enum Error {
    /// A download, verification or install precondition failed (Spanish, parity).
    #[error("{detalle}")]
    Release {
        /// Human detail (same words as the Python it replaces).
        detalle: String,
    },
}

/// Sibling of `destino` with `sufijo` appended to the full file name.
///
/// `relay` plus `.nuevo` is `relay.nuevo`, not a stem swap.
fn junto(destino: &Path, sufijo: &str) -> PathBuf {
    let mut nombre = destino
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    nombre.push_str(sufijo);
    destino.with_file_name(nombre)
}

/// Backup of an installed binary.
#[must_use]
pub fn anterior_de(destino: &Path) -> PathBuf {
    junto(destino, ".anterior")
}

/// Expected digest from a `.sha256` sidecar (`<hex>  <asset>`).
pub fn esperado_sha(sha: &Path) -> Result<String, Error> {
    let texto = std::fs::read_to_string(sha).map_err(|_| Error::Release {
        detalle: format!(
            "el .sha256 {} viene vacío o ilegible; sin cambios",
            sha.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
    })?;
    let primero = texto.split_whitespace().next().unwrap_or("");
    if primero.len() != 64 || !primero.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Release {
            detalle: format!(
                "el .sha256 {} no trae un sha256 válido; sin cambios",
                sha.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
        });
    }
    Ok(primero.to_lowercase())
}

/// Fails closed when the digest does not match; touches nothing installed.
pub fn verifica(binario: &[u8], sha: &Path) -> Result<(), Error> {
    use sha2::Digest;
    let esperado = esperado_sha(sha)?;
    let mut h = sha2::Sha256::new();
    h.update(binario);
    let real: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if real != esperado {
        return Err(Error::Release {
            detalle: format!(
                "sha256 no coincide (esperado {esperado}, real {real}): no se instala nada"
            ),
        });
    }
    Ok(())
}

#[cfg(unix)]
fn marca_ejecutable(ruta: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(m) = std::fs::metadata(ruta) {
        let mut permisos = m.permissions();
        permisos.set_mode(permisos.mode() | 0o111);
        let _ = std::fs::set_permissions(ruta, permisos);
    }
}

#[cfg(not(unix))]
fn marca_ejecutable(_ruta: &Path) {}

/// Atomic swap keeping the previous copy; returns whether one existed.
///
/// Intentional gap: the backup copies data but not the mtime (no filetime
/// crate in the workspace); the installed bytes are identical.
pub fn instala(pyz_nuevo: &Path, destino: &Path) -> Result<bool, Error> {
    if let Some(padre) = destino.parent() {
        if !padre.as_os_str().is_empty() {
            std::fs::create_dir_all(padre).map_err(|e| Error::Release {
                detalle: format!(
                    "no se puede escribir {} ({e}); sin cambios",
                    destino.display()
                ),
            })?;
        }
    }
    let aparte = junto(destino, ".nuevo");
    std::fs::copy(pyz_nuevo, &aparte).map_err(|e| Error::Release {
        detalle: format!(
            "no se puede escribir {} ({e}); sin cambios",
            destino.display()
        ),
    })?;
    marca_ejecutable(&aparte);
    let previo = destino.is_file();
    if previo {
        std::fs::copy(destino, anterior_de(destino)).map_err(|e| Error::Release {
            detalle: format!(
                "no se puede respaldar {} ({e}); sin cambios",
                destino.display()
            ),
        })?;
    }
    std::fs::rename(&aparte, destino).map_err(|e| Error::Release {
        detalle: format!(
            "no se puede escribir {} ({e}); sin cambios",
            destino.display()
        ),
    })?;
    let _ = std::fs::remove_file(&aparte);
    Ok(previo)
}

/// Atomic rollback: swaps `destino` and `.anterior` back, offline.
pub fn restaura(destino: &Path) -> Result<(), Error> {
    let anterior = anterior_de(destino);
    if !anterior.is_file() {
        return Err(Error::Release {
            detalle: format!(
                "no hay versión anterior guardada en {}: nada que revertir",
                anterior.display()
            ),
        });
    }
    let aparte = junto(destino, ".nuevo");
    let actual = junto(destino, ".actual");
    let falla = |porque: &str| Error::Release {
        detalle: format!(
            "no se puede revertir {} ({porque}); sin cambios",
            destino.display()
        ),
    };
    std::fs::copy(&anterior, &aparte).map_err(|e| falla(&e.to_string()))?;
    marca_ejecutable(&aparte);
    if std::fs::rename(destino, &actual).is_err() {
        let _ = std::fs::remove_file(&aparte);
        return Err(falla("medio swap"));
    }
    if std::fs::rename(&aparte, destino).is_err() {
        let _ = std::fs::rename(&actual, destino);
        let _ = std::fs::remove_file(&aparte);
        return Err(falla("medio swap"));
    }
    if std::fs::rename(&actual, &anterior).is_err() {
        let _ = std::fs::remove_file(&actual);
        return Err(falla("medio swap"));
    }
    Ok(())
}

/// Whether `gh` output smells like an access problem (parity markers).
#[must_use]
pub fn es_falta_acceso(salida: &str) -> bool {
    let texto = salida.to_lowercase();
    [
        "auth",
        "login",
        "401",
        "403",
        "404",
        "not found",
        "sin acceso",
        "denied",
        "could not resolve",
        "no se pudo resolver",
    ]
    .iter()
    .any(|m| texto.contains(m))
}

/// Downloads, verifies and installs; returns the tag. No network on rollback.
///
/// Intentional gap (listed in the PR): the merge-driver registration
/// (`receipt_contract.asegurar_driver_registros`) stays in Python for the
/// receipts ticket; the installed bytes and backup are identical.
pub fn actualizar(
    forge: &impl super::forge::Forge,
    destino: &Path,
    gh: &str,
    releases: &str,
    token: Option<&str>,
    api: &str,
) -> Result<String, String> {
    // Fail first on platforms with no published binary: nothing on disk
    // is created, moved or removed past this point.
    let objetivo = activo_objetivo().map_err(|e| e.to_string())?;
    let padre = destino
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf);
    if let Some(ref padre) = padre {
        std::fs::create_dir_all(padre).map_err(|e| {
            format!(
                "no se puede escribir {} ({e}); sin cambios",
                destino.display()
            )
        })?;
    }
    let base = padre
        .as_deref()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(
            "{}.descarga",
            destino
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| objetivo.to_string())
        ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base)
        .map_err(|e| format!("no hay temporal para descargar ({e}); sin cambios"))?;
    let resultado = actualizar_en(forge, &base, destino, gh, releases, token, api, objetivo);
    let _ = std::fs::remove_dir_all(&base);
    resultado
}

#[allow(clippy::too_many_arguments)]
fn actualizar_en(
    forge: &impl super::forge::Forge,
    base: &Path,
    destino: &Path,
    gh: &str,
    releases: &str,
    token: Option<&str>,
    api: &str,
    objetivo: &str,
) -> Result<String, String> {
    if forge.hay_gh(gh) {
        let tag = ultimo_tag_gh(forge, gh, releases)?;
        let descarga = forge.descargar(gh, releases, &tag, base).map_err(|detalle| {
            if es_falta_acceso(&detalle) {
                format!(
                    "sin acceso al repo {releases} con gh ({detalle}): corre `gh auth login` \
                     con una cuenta colaboradora de solo lectura, o pide acceso al dueño; sin cambios"
                )
            } else {
                format!("gh release download falló: {detalle}; sin cambios")
            }
        })?;
        let binario = std::fs::read(&descarga.binario)
            .map_err(|e| format!("la descarga quedó ilegible ({e}); sin cambios"))?;
        verifica(&binario, &descarga.sha).map_err(|e| e.to_string())?;
        instala(&descarga.binario, destino).map_err(|e| e.to_string())?;
        return Ok(tag);
    }
    if let Some(token) = token {
        let (tag, binario, sha_nombre, sha_cuerpo) =
            descarga_token(forge, releases, token, api, objetivo)?;
        let pyz = base.join(objetivo);
        let sha = base.join(&sha_nombre);
        std::fs::write(&pyz, &binario)
            .map_err(|e| format!("la descarga quedó ilegible ({e}); sin cambios"))?;
        std::fs::write(&sha, &sha_cuerpo)
            .map_err(|e| format!("la descarga quedó ilegible ({e}); sin cambios"))?;
        verifica(&binario, &sha).map_err(|e| e.to_string())?;
        instala(&pyz, destino).map_err(|e| e.to_string())?;
        return Ok(tag);
    }
    Err(format!(
        "sin gh en el PATH ni {TOKEN_ENV}: instala gh con sesión (`gh auth login`) o exporta {TOKEN_ENV} \
         con un token fine-grained de solo lectura del repo {releases}; sin cambios"
    ))
}

fn ultimo_tag_gh(
    forge: &impl super::forge::Forge,
    gh: &str,
    releases: &str,
) -> Result<String, String> {
    match forge.ultimo_tag(gh, releases) {
        Ok(tag) => {
            if tag.trim().is_empty() {
                return Err(format!(
                    "gh no devolvió ningún tag en {releases} (¿hay releases?); sin cambios"
                ));
            }
            Ok(tag.trim().to_string())
        }
        Err(detalle) => {
            if es_falta_acceso(&detalle) {
                return Err(format!(
                    "sin acceso al repo {releases} con gh ({detalle}): corre `gh auth login` \
                     con una cuenta colaboradora de solo lectura, o pide acceso al dueño; sin cambios"
                ));
            }
            Err(format!("gh release view falló: {detalle}; sin cambios"))
        }
    }
}

fn descarga_token(
    forge: &impl super::forge::Forge,
    releases: &str,
    token: &str,
    api: &str,
    objetivo: &str,
) -> Result<(String, Vec<u8>, String, Vec<u8>), String> {
    let cuerpo = forge
        .http_get(
            &format!("{api}/repos/{releases}/releases/latest"),
            Some(token),
            "application/vnd.github+json",
        )
        .map_err(|detalle| format!("descarga con token falló ({detalle}); sin cambios"))?;
    let ultimo = super::forge::ultimo_de(&cuerpo, releases).map_err(|e| e.to_string())?;
    let binario = forge
        .http_get(&ultimo.binario_url, Some(token), "application/octet-stream")
        .map_err(|detalle| format!("descarga con token falló ({detalle}); sin cambios"))?;
    let sha_cuerpo = forge
        .http_get(&ultimo.sha_url, Some(token), "application/octet-stream")
        .map_err(|detalle| format!("descarga con token falló ({detalle}); sin cambios"))?;
    let sha_nombre = ultimo
        .sha_url
        .rsplit('/')
        .next()
        .filter(|n| n.ends_with(".sha256"))
        .unwrap_or(&format!("{objetivo}.sha256"))
        .to_string();
    Ok((ultimo.tag, binario, sha_nombre, sha_cuerpo))
}

/// Serves the `dist update` bridge calls; `Err` is a usage error.
///
/// `path` is the injected `PATH` the `gh` lookup runs over.
pub fn atender(payload: &serde_json::Value, path: &str) -> Result<serde_json::Value, String> {
    let op = payload
        .get("op")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "dist: la carga trae {\"op\": …}".to_string())?;
    match op {
        "dist.update" => {
            let texto = |k: &str| {
                payload
                    .get(k)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
            };
            let destino_txt = texto("destino");
            if destino_txt.is_empty() {
                return Err("dist.update: falta {\"destino\"}".to_string());
            }
            let destino = Path::new(destino_txt);
            if payload
                .get("rollback")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            {
                restaura(destino).map_err(|e| e.to_string())?;
                return Ok(serde_json::json!({"rollback": true}));
            }
            let token = payload.get("token").and_then(serde_json::Value::as_str);
            let releases = texto("releases");
            let releases = if releases.is_empty() {
                RELEASES
            } else {
                releases
            };
            let tag = actualizar(
                &super::forge_cli::ForgeCli::con_path(path.to_string()),
                destino,
                texto("gh"),
                releases,
                token,
                if texto("api").is_empty() {
                    API
                } else {
                    texto("api")
                },
            )?;
            Ok(serde_json::json!({"tag": tag}))
        }
        _ => Err(format!("dist: op desconocida ({op})")),
    }
}
