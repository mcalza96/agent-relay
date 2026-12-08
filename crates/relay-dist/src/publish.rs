//! Native `dist publish` (RUST-92-DIST, part A): parity port of `dist/publish.py`.
//!
//! Only the owner publishes releases in `agent-relay-releases`: any relay
//! session marker (dev worktree, PM/PO mailbox) is rejected before `gh`
//! runs. The build itself is [`super::build`]; the release only needs the
//! tag, the two assets and the owner gate.

use relay_git::Git;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Release repo (parity).
pub const RELEASES: &str = "mcalza96/agent-relay-releases";

/// Remote ref the head must already sit on.
pub const REMOTO: &str = "origin/main";

/// What can fail while publishing.
#[derive(Debug, Error)]
pub enum Error {
    /// The owner gate or a release precondition failed (Spanish, parity).
    #[error("{detalle}")]
    Rechazo {
        /// Human detail (same words as the Python it replaces).
        detalle: String,
    },
    /// A build or filesystem step failed.
    #[error("{detalle}")]
    Falla {
        /// Human detail.
        detalle: String,
    },
}

/// Who the session looks like: `None` is the interactive owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sesion {
    /// Interactive owner: the only one allowed to publish.
    Dueno,
    /// A relay session marker (`dev`, `pm`, `po`) plus where it came from.
    Marcada {
        /// `dev`, `pm` or `po`.
        rol: String,
        /// `worktree-dev` or `AGENT_RELAY_BUZON`.
        detalle: String,
    },
}

/// Resolves the session identity like `publish.rol_sesion`.
///
/// A dev-worktree checkout (or an inconsistent marker) counts as `dev`; a
/// managed mailbox counts as its role; anything else is the owner. `po` is
/// the PO mailbox of the repo, `es_pm` whether the mailbox is managed.
#[must_use]
pub fn sesion_de(
    buzon: Option<&str>,
    po: &str,
    es_pm: bool,
    dev_repo: bool,
    dev_cwd: bool,
) -> Sesion {
    if dev_repo || dev_cwd {
        return Sesion::Marcada {
            rol: "dev".to_string(),
            detalle: "worktree-dev".to_string(),
        };
    }
    let buzon = buzon.unwrap_or("").trim();
    if !buzon.is_empty() {
        if buzon == po {
            return Sesion::Marcada {
                rol: "po".to_string(),
                detalle: "AGENT_RELAY_BUZON".to_string(),
            };
        }
        if es_pm {
            return Sesion::Marcada {
                rol: "pm".to_string(),
                detalle: "AGENT_RELAY_BUZON".to_string(),
            };
        }
    }
    Sesion::Dueno
}

/// The owner gate: only the interactive owner publishes.
pub fn exigir_dueno(sesion: &Sesion) -> Result<(), Error> {
    match sesion {
        Sesion::Dueno => Ok(()),
        Sesion::Marcada { rol, detalle } => Err(Error::Rechazo {
            detalle: format!(
                "bloqueado: publicar-solo-dueno ({rol}, {detalle}). \
                 Solo el dueño publica releases en agent-relay-releases."
            ),
        }),
    }
}

/// Is `head` already on `origin/main` (like `publish.esta_en_main`)?
///
/// `merge-base <head> <remoto>` prints `head` itself exactly when `head`
/// is an ancestor of the remote, so the answer is an output comparison
/// instead of an exit-code read.
pub fn esta_en_main(git: &impl Git, repo: &Path, head: &str) -> Result<bool, Error> {
    match git.correr(repo, &["merge-base", head, REMOTO]) {
        Ok(base) => Ok(base.lines().next() == Some(head)),
        Err(e) => {
            let texto = e.to_string();
            if texto.contains(REMOTO) || texto.contains("no merge base") {
                return Ok(false);
            }
            Err(Error::Falla { detalle: texto })
        }
    }
}

/// The published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hecho {
    /// Release tag (the short version).
    pub tag: String,
    /// Built `relay.pyz`.
    pub pyz: PathBuf,
    /// Its `.sha256` sidecar.
    pub sha: PathBuf,
}

/// Everything `publicar` needs besides the seams (nine params became one).
pub struct Parametros<'a> {
    /// Checkout to package and release.
    pub repo: &'a Path,
    /// Where the built `relay.pyz` and `.sha256` land.
    pub salida: &'a Path,
    /// `gh` binary (tests pass a double).
    pub gh: &'a str,
    /// Release repo (`mcalza96/agent-relay-releases`).
    pub releases: &'a str,
    /// Release notes; empty falls back to the default text.
    pub notas: Option<&'a str>,
    /// Checkout running the build: backfills `adapters/` when `repo`
    /// carries none (see [`super::build::construye`]).
    pub respaldo: Option<&'a Path>,
    /// Session identity: only [`Sesion::Dueno`] publishes.
    pub sesion: &'a Sesion,
}

/// Builds and creates the release.
pub fn publicar(
    git: &impl Git,
    forge: &impl super::forge::Forge,
    p: &Parametros<'_>,
) -> Result<Hecho, Error> {
    exigir_dueno(p.sesion)?;
    let version = super::build::prepara(git, p.repo).map_err(|e| Error::Rechazo {
        detalle: e.to_string(),
    })?;
    if !esta_en_main(git, p.repo, &version.larga)? {
        return Err(Error::Rechazo {
            detalle: format!(
                "commit {} no está en origin/main: mergea antes de publicar",
                version.larga
            ),
        });
    }
    let existe = forge
        .tag_existe(p.gh, p.releases, &version.corta)
        .map_err(|detalle| Error::Rechazo { detalle })?;
    if existe {
        return Err(Error::Rechazo {
            detalle: format!(
                "tag {} ya existe en {}: nada que publicar",
                version.corta, p.releases
            ),
        });
    }
    let hecho =
        super::build::construye(git, p.repo, p.salida, p.respaldo).map_err(|e| Error::Falla {
            detalle: e.to_string(),
        })?;
    if hecho.version != version.corta {
        return Err(Error::Falla {
            detalle: format!("la versión cambió a mitad del build: {}", hecho.version),
        });
    }
    let notas = p.notas.unwrap_or("").trim();
    let notas = if notas.is_empty() {
        format!("relay {} (commit {})", version.corta, version.larga)
    } else {
        notas.to_string()
    };
    forge
        .crear_release(
            p.gh,
            p.releases,
            &version.corta,
            &hecho.pyz,
            &hecho.sha,
            &notas,
        )
        .map_err(|detalle| Error::Rechazo {
            detalle: format!("gh release create falló: {detalle}"),
        })?;
    Ok(Hecho {
        tag: version.corta,
        pyz: hecho.pyz,
        sha: hecho.sha,
    })
}

/// The `release: / repo: / assets:` report (one place, parity).
#[must_use]
pub fn informe(tag: &str, releases: &str, pyz: &Path, sha: &Path) -> String {
    format!(
        "release: {tag}\nrepo: {releases}\nassets: {} {}\n",
        pyz.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        sha.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

/// Serves the `dist publish` bridge calls; `Err` is a usage error.
///
/// `path` is the injected `PATH` the `gh` lookup runs over.
pub fn atender(payload: &serde_json::Value, path: &str) -> Result<serde_json::Value, String> {
    let op = payload
        .get("op")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "dist: la carga trae {\"op\": …}".to_string())?;
    match op {
        "dist.publish" => {
            let texto = |k: &str| {
                payload
                    .get(k)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
            };
            let repo = Path::new(texto("repo"));
            let salida_txt = texto("salida");
            let salida = if salida_txt.is_empty() {
                return Err("dist.publish: falta {\"salida\"}".to_string());
            } else {
                PathBuf::from(salida_txt)
            };
            let rol = texto("rol");
            let sesion = if rol.is_empty() {
                Sesion::Dueno
            } else {
                Sesion::Marcada {
                    rol: rol.to_string(),
                    detalle: texto("detalle").to_string(),
                }
            };
            let git = relay_git::GitCli;
            let respaldo_txt = texto("respaldo");
            let parametros = Parametros {
                repo,
                salida: &salida,
                gh: texto("gh"),
                releases: texto("releases"),
                notas: Some(texto("notas")).filter(|n| !n.is_empty()),
                respaldo: (!respaldo_txt.is_empty()).then(|| Path::new(respaldo_txt)),
                sesion: &sesion,
            };
            let hecho = publicar(
                &git,
                &super::forge_cli::ForgeCli::con_path(path.to_string()),
                &parametros,
            )
            .map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "tag": hecho.tag,
                "pyz": hecho.pyz.to_string_lossy(),
                "sha": hecho.sha.to_string_lossy(),
            }))
        }
        _ => Err(format!("dist: op desconocida ({op})")),
    }
}
