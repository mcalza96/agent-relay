//! Native `dist build` (RUST-92-DIST, part A): parity port of `dist/build.py`.
//!
//! The packaged set is the same the Python zipapp carries: `scripts/` Python
//! under the layer dirs (plus the legacy `dw/` slot and the root entries)
//! and `adapters/` below its first level, no tests shadowing, no dotfiles.
//! `--seco` prints that manifest without writing anything (criterion 1).
//!
//! `git ls-files` enumerates the tree instead of `git archive`: `prepara`
//! rejects a dirty tree first, so tracked worktree bytes equal `HEAD`.
//! The zip is stored (no compression), like `zipapp` without `-c`.
//!
//! A repo without `adapters/` still yields a closed package: `respaldo`
//! (the checkout running the build) backfills them from its commit,
//! exactly like `build.vuelca_commit`.

use relay_git::Git;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Interpreter line of the packaged entry point (parity with `build.py`).
pub const INTERPRETE: &str = "/usr/bin/env python3";

/// `__main__.py` of the packaged app (byte parity with `build.py`).
pub const MAIN_SHIM: &str = "import sys as _sys\nimport relay as _relay\nif __name__ == \"__main__\":\n    _sys.exit(_relay.main())\n";

/// Layer dirs that travel in the package (mirrors `core.layout.LAYERS`).
pub const CAPAS: &[&str] = &[
    "core",
    "board",
    "messaging",
    "harness",
    "worktree",
    "gate",
    "wakeup",
    "launcher",
    "sweep",
    "observe",
    "cli",
    "dist",
];

/// Legacy slot the filter still honours (no `dw/` ships anymore).
pub const EXTRA_PERMITIDAS: &[&str] = &["dw"];

/// What can fail while preparing, listing or writing the package.
#[derive(Debug, Error)]
pub enum Error {
    /// Not a checkout, or git refused an inspection.
    #[error("build: {detalle}")]
    Git {
        /// Human detail (same words as the Python it replaces).
        detalle: String,
    },
    /// A filesystem step failed.
    #[error("build {paso}: {detalle}")]
    Fs {
        /// Step being performed (`listar`, `construir`).
        paso: &'static str,
        /// OS detail.
        detalle: String,
    },
    /// Owner-absolute paths leaked into the staged tree.
    #[error("rutas fijas del dueño en: {archivos}")]
    RutasFijas {
        /// Offending staged names.
        archivos: String,
    },
}

pub(crate) fn git_falla(git: relay_git::Error) -> Error {
    Error::Git {
        detalle: git.to_string(),
    }
}

/// Short version plus full head of the exact commit being packaged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// `rev-parse --short HEAD`.
    pub corta: String,
    /// Full `HEAD`.
    pub larga: String,
}

/// The built artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Salida {
    /// Staged `relay.pyz`.
    pub pyz: PathBuf,
    /// Its `.sha256` sidecar.
    pub sha: PathBuf,
    /// Short version.
    pub version: String,
    /// Full head.
    pub head: String,
}

/// Checks the exact commit is packaged, failing on a dirty tree.
///
/// Mirrors `build.prepara`: the version comes from the commit, never from a
/// hand number, and a dirty tree is refused (the binary must describe
/// exactly one commit).
pub fn prepara(git: &impl Git, repo: &Path) -> Result<Version, Error> {
    if !repo.join("Cargo.toml").is_file()
        && !repo.join(".agent-relay").join("proyecto.toml").is_file()
    {
        return Err(Error::Git {
            detalle: format!(
                "{} no es el checkout (falta Cargo.toml o .agent-relay/proyecto.toml)",
                repo.display()
            ),
        });
    }
    let sucio = git
        .correr(repo, &["status", "--porcelain", "--untracked-files=no"])
        .map_err(git_falla)?;
    if !sucio.trim().is_empty() {
        return Err(Error::Git {
            detalle: format!(
                "árbol sucio en {}: commitea antes de construir",
                repo.display()
            ),
        });
    }
    let corta = git
        .correr(repo, &["rev-parse", "--short", "HEAD"])
        .map_err(git_falla)?;
    let larga = git
        .correr(repo, &["rev-parse", "HEAD"])
        .map_err(git_falla)?;
    Ok(Version {
        corta: corta.lines().next().unwrap_or("").to_string(),
        larga: larga.lines().next().unwrap_or("").to_string(),
    })
}

/// Whether a repo-relative path (`scripts/...`, `adapters/...`) is packaged.
///
/// Same filter as `build.vuelca_commit`: only `.py`, no dotfiles, no
/// `__pycache__`, layer dirs (plus `dw/`) below `scripts/`, anything below
/// the first `adapters/` level.
#[must_use]
pub fn es_empaquetable(ruta: &str) -> bool {
    if let Some(base) = ruta.strip_prefix("scripts/") {
        if !base.ends_with(".py") {
            return false;
        }
        let partes: Vec<&str> = base.split('/').collect();
        if partes[1..]
            .iter()
            .any(|p| p.starts_with('.') || *p == "__pycache__")
        {
            return false;
        }
        if partes.len() > 1 && !CAPAS.contains(&partes[0]) && !EXTRA_PERMITIDAS.contains(&partes[0])
        {
            return false;
        }
        return true;
    }
    if let Some(base) = ruta.strip_prefix("adapters/") {
        if !base.ends_with(".py") {
            return false;
        }
        let partes: Vec<&str> = base.split('/').collect();
        if partes
            .iter()
            .any(|p| p.starts_with('.') || *p == "__pycache__")
        {
            return false;
        }
        return partes.len() >= 2;
    }
    false
}

/// Repo-relative packaged paths, sorted (no fallback: exactly `repo`).
pub fn listar(git: &impl Git, repo: &Path) -> Result<Vec<String>, Error> {
    let crudo = git.correr(repo, &["ls-files"]).map_err(git_falla)?;
    let mut rutas: Vec<String> = crudo
        .lines()
        .map(str::trim)
        .filter(|l| es_empaquetable(l))
        .map(str::to_string)
        .collect();
    rutas.sort();
    rutas.dedup();
    Ok(rutas)
}

/// Staged name inside the package: `scripts/` is flattened, `adapters/` kept.
fn destino_de(ruta: &str) -> String {
    if let Some(base) = ruta.strip_prefix("scripts/") {
        return base.to_string();
    }
    ruta.to_string()
}

/// Owner-absolute paths leaked into the staged top level (parity check).
#[must_use]
pub fn rutas_fijas(archivos: &[(String, Vec<u8>)]) -> Vec<String> {
    let patrones = ["/Users/", "/home/"];
    let mut mal = Vec::new();
    for (nombre, contenido) in archivos {
        let primero = nombre.split('/').next().unwrap_or("");
        let en_raiz = !nombre.contains('/') || primero == "dw";
        if !en_raiz {
            continue;
        }
        let texto = String::from_utf8_lossy(contenido);
        if patrones.iter().any(|p| texto.contains(p)) {
            mal.push(nombre.clone());
        }
    }
    mal.sort();
    mal
}

/// Reads the packaged bytes: `repo` from its (clean) worktree, fallback
/// `adapters/` from the owning commit (`git show HEAD:<ruta>`).
fn leer_paquete(
    git: &impl Git,
    repo: &Path,
    respaldo: Option<&Path>,
) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let rutas = super::respaldo::listar_con_respaldo(git, repo, respaldo)?;
    let fuente = super::respaldo::fuente(repo, respaldo);
    let ajena = |ruta: &str| matches!(&fuente, Some(origen) if origen.as_path() != repo && ruta.starts_with("adapters/"));
    let mut archivos = Vec::with_capacity(rutas.len());
    for ruta in rutas {
        let contenido = if ajena(&ruta) {
            match &fuente {
                Some(origen) => super::respaldo::mostrar(git, origen, &ruta)?,
                None => {
                    return Err(Error::Fs {
                        paso: "construir",
                        detalle: format!("sin fuente para {ruta}"),
                    })
                }
            }
        } else {
            std::fs::read(repo.join(&ruta)).map_err(|e| Error::Fs {
                paso: "construir",
                detalle: e.to_string(),
            })?
        };
        archivos.push((destino_de(&ruta), contenido));
    }
    Ok(archivos)
}

/// `.sha256` sidecar name for a short version (parity).
#[must_use]
pub fn nombre_sha(version: &str) -> String {
    format!("relay-{version}-macos.sha256")
}

/// Builds `relay.pyz` plus its `.sha256` in `salida`.
///
/// `respaldo` is the checkout running the build: when `repo` carries no
/// `adapters/`, they are backfilled from its commit (parity with
/// `build.vuelca_commit`), so the package stays closed.
pub fn construye(
    git: &impl Git,
    repo: &Path,
    salida: &Path,
    respaldo: Option<&Path>,
) -> Result<Salida, Error> {
    let version = prepara(git, repo)?;
    let mut archivos = leer_paquete(git, repo, respaldo)?;
    archivos.push(("__main__.py".to_string(), MAIN_SHIM.as_bytes().to_vec()));
    let mal = rutas_fijas(&archivos);
    if !mal.is_empty() {
        return Err(Error::RutasFijas {
            archivos: mal.join(", "),
        });
    }
    std::fs::create_dir_all(salida).map_err(|e| Error::Fs {
        paso: "construir",
        detalle: e.to_string(),
    })?;
    let pyz = salida.join("relay.pyz");
    let datos = super::stored_zip::escribir(&archivos).map_err(|detalle| Error::Fs {
        paso: "construir",
        detalle,
    })?;
    std::fs::write(&pyz, &datos).map_err(|e| Error::Fs {
        paso: "construir",
        detalle: e.to_string(),
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permisos = std::fs::metadata(&pyz)
            .map(|m| m.permissions())
            .map_err(|e| Error::Fs {
                paso: "construir",
                detalle: e.to_string(),
            })?;
        permisos.set_mode(permisos.mode() | 0o111);
        std::fs::set_permissions(&pyz, permisos).map_err(|e| Error::Fs {
            paso: "construir",
            detalle: e.to_string(),
        })?;
    }
    let digest = super::stored_zip::sha256_hex(&datos);
    let sha = salida.join(nombre_sha(&version.corta));
    std::fs::write(&sha, format!("{digest}  relay.pyz\n")).map_err(|e| Error::Fs {
        paso: "construir",
        detalle: e.to_string(),
    })?;
    Ok(Salida {
        pyz,
        sha,
        version: version.corta,
        head: version.larga,
    })
}

/// The three `relay dist build` report lines (parity with `build.main`).
#[must_use]
pub fn informe(salida: &Salida) -> String {
    format!(
        "relay.pyz: {}\nsha256: {}\nversión: {} (commit {})\n",
        salida.pyz.display(),
        salida.sha.display(),
        salida.version,
        salida.head
    )
}

/// The `--seco` manifest: what `construye` would package (criterion 1).
#[must_use]
pub fn manifiesto(archivos: &[String], version: &Version) -> String {
    let mut texto = format!(
        "paquete: relay.pyz {} (commit {})\n",
        version.corta, version.larga
    );
    for ruta in archivos {
        texto.push_str(&format!("  {ruta}\n"));
    }
    texto
}

/// Serves the `dist build` bridge calls; `Err` is a usage error.
///
/// `{"repo"}` is packaged; `{"respaldo"}` (the checkout running the
/// bridge) backfills `adapters/` when `repo` carries none.
pub fn atender(payload: &serde_json::Value) -> Result<serde_json::Value, String> {
    let op = payload
        .get("op")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "dist: la carga trae {\"op\": …}".to_string())?;
    let texto = |k: &str| {
        payload
            .get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
    };
    let respaldo_txt = texto("respaldo");
    let respaldo = (!respaldo_txt.is_empty()).then(|| Path::new(respaldo_txt));
    match op {
        "dist.manifiesto" => {
            let repo = Path::new(texto("repo"));
            let git = relay_git::GitCli;
            let version = prepara(&git, repo).map_err(|e| e.to_string())?;
            let archivos = super::respaldo::listar_con_respaldo(&git, repo, respaldo)
                .map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "manifiesto": manifiesto(&archivos, &version),
                "version": version.corta,
                "head": version.larga,
            }))
        }
        "dist.build" => {
            let repo = Path::new(texto("repo"));
            let salida_txt = texto("salida");
            let salida = if salida_txt.is_empty() {
                Path::new(repo).join("dist")
            } else {
                PathBuf::from(salida_txt)
            };
            let git = relay_git::GitCli;
            let res = construye(&git, repo, &salida, respaldo).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "pyz": res.pyz.to_string_lossy(),
                "sha": res.sha.to_string_lossy(),
                "version": res.version,
                "head": res.head,
            }))
        }
        _ => Err(format!("dist: op desconocida ({op})")),
    }
}
