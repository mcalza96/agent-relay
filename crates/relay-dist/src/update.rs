//! Native `relay update` (UPDATE-COMPLETO): the whole installed folder
//! (binary, skill and plugins) changes in one move.
//!
//! Downloads the platform package (`relay-<platform>.tar.gz` plus its
//! `.sha256`) from the latest public release over unauthenticated
//! HTTPS — no `gh`, no token — verifies the digest, extracts beside the
//! installed folder and swaps folders whole, keeping the previous tree
//! at `<skill>.anterior` for an offline rollback. Already up to date is
//! reported, not touched. A development clone is refused outright:
//! `skill_al_dia` keeps those current. Rollback refuses when an
//! `eventos.db` schema newer than the previous package's schema is
//! present, instead of opening the store with the older program.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Release repo (the public repo). The effective repo still comes from
/// config (`releases` in `proyecto.toml`) or `--releases`: this is only
/// the fallback when neither declares one.
pub const RELEASES: &str = "mcalza96/agent-relay";

/// Forge API root.
pub const API: &str = "https://api.github.com";

/// Schema-version stamp written inside the previous tree at update
/// time (the schema the replaced program owned), read back by rollback.
pub const ESQUEMA_MARCA: &str = ".relay-esquema";

/// Version reading/comparison lives in [`super::versiones`]; re-exported
/// here so `update::version_instalada` stays the one call site.
pub use super::versiones::{compara_versiones, version_de_tag, version_instalada};

/// Loose binary asset for an (`os`, `arch`) pair (publish/platform
/// naming): the `lipo` universal binary on macOS (any arch), the
/// x86_64 build on Linux, the experimental x86_64 build on Windows,
/// nothing elsewhere. Pure so the table is testable.
#[must_use]
pub fn activo_para(os: &str, arch: &str) -> Option<&'static str> {
    if os == "macos" {
        Some("relay-macos-universal")
    } else if os == "linux" && arch == "x86_64" {
        Some("relay-linux-x86_64")
    } else if os == "windows" && arch == "x86_64" {
        Some("relay-windows-x86_64")
    } else {
        None
    }
}

/// Why an in-place update on `os` is refused, when it is: on Windows
/// the running program cannot replace itself, so the update exits
/// before writing anything and names the Windows installer command
/// instead. `--check` never reaches this refusal. Pure over `os` so
/// the Windows arm is testable on any host.
#[must_use]
pub fn actualizacion_rechazada_para(os: &str) -> Option<String> {
    if os == "windows" {
        Some(format!(
            "on Windows `relay update` does not replace the running program; \
             update with the Windows installer instead: \
             irm https://github.com/{RELEASES}/releases/latest/download/install.ps1 | iex; \
             nothing changed"
        ))
    } else {
        None
    }
}

/// Platform suffix (`macos-universal`, `linux-x86_64`) for a pair.
#[must_use]
pub fn plataforma_para(os: &str, arch: &str) -> Option<&'static str> {
    activo_para(os, arch).map(|activo| activo.strip_prefix("relay-").unwrap_or(activo))
}

/// Loose binary asset of this platform; fails on platforms with no
/// published package before touching the disk.
pub fn activo_objetivo() -> Result<&'static str, Error> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    activo_para(os, arch).ok_or_else(|| Error::Release {
        detalle: format!("no published package for {os}-{arch}; nothing changed"),
    })
}

/// Package asset (`relay-<platform>.tar.gz`) for a pair.
#[must_use]
pub fn paquete_para(os: &str, arch: &str) -> Option<String> {
    plataforma_para(os, arch).map(|plataforma| format!("relay-{plataforma}.tar.gz"))
}

/// Package asset of this platform.
pub fn paquete_objetivo() -> Result<String, Error> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    paquete_para(os, arch).ok_or_else(|| Error::Release {
        detalle: format!("no published package for {os}-{arch}; nothing changed"),
    })
}

/// `.sha256` sidecar of [`paquete_objetivo`].
pub fn paquete_sha_objetivo() -> Result<String, Error> {
    Ok(format!("{}.sha256", paquete_objetivo()?))
}

/// What can fail while updating.
#[derive(Debug, Error)]
pub enum Error {
    /// A download, verification or install precondition failed.
    #[error("{detalle}")]
    Release {
        /// Human detail.
        detalle: String,
    },
}

fn error(detalle: String) -> Error {
    Error::Release { detalle }
}

/// Sibling of `skill` with `sufijo` appended to the full folder name.
fn junto(skill: &Path, sufijo: &str) -> PathBuf {
    let mut nombre = skill
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    nombre.push_str(sufijo);
    skill.with_file_name(nombre)
}

/// Previous installed tree kept for rollback (`<skill>.anterior`).
#[must_use]
pub fn anterior_de(skill: &Path) -> PathBuf {
    junto(skill, ".anterior")
}

/// Expected digest from `.sha256` text (`<hex>  <asset>`).
pub fn digest_esperado(texto: &str) -> Result<String, Error> {
    let primero = texto.split_whitespace().next().unwrap_or("");
    if primero.len() != 64 || !primero.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(error(
            "the .sha256 carries no valid sha256; nothing changed".to_string(),
        ));
    }
    Ok(primero.to_lowercase())
}

/// Fails closed when the digest does not match; touches nothing.
pub fn verifica_texto(bytes: &[u8], sha_texto: &str) -> Result<(), Error> {
    use sha2::Digest;
    let esperado = digest_esperado(sha_texto)?;
    let mut h = sha2::Sha256::new();
    h.update(bytes);
    let real: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if real != esperado {
        return Err(error(format!(
            "sha256 mismatch (expected {esperado}, got {real}): nothing installed"
        )));
    }
    Ok(())
}

/// Whether `skill` is a development clone (a `.git` entry or the dev
/// tree marker): package updates never touch those.
#[must_use]
pub fn es_clon_desarrollo(skill: &Path) -> bool {
    skill.join(".git").exists() || skill.join("crates").join("relay-cli").is_dir()
}

/// What a check found: installed vs latest, nothing downloaded beyond
/// the release metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chequeo {
    /// Installed version, when the tree declares one.
    pub instalada: Option<String>,
    /// Latest release version (tag without the leading `v`).
    pub disponible: String,
    /// Latest release tag as published.
    pub tag: String,
    /// Installed is at or ahead of latest.
    pub al_dia: bool,
}

/// What an update did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultadoActualizacion {
    /// Already at (or ahead of) the latest release; nothing touched.
    AlDia {
        /// Installed version.
        version: String,
    },
    /// The latest release carries no package (or no `.sha256` sidecar)
    /// for this system yet: the installed folder is kept as it is and
    /// the caller says so. Not a download failure.
    SinPaqueteEnUltima {
        /// Latest release tag as published.
        tag: String,
        /// Latest release version (tag without the leading `v`).
        version: String,
    },
    /// The folder was swapped whole.
    Actualizado(Informe),
}

/// Report of a completed whole-folder swap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Informe {
    /// Release tag installed.
    pub tag: String,
    /// Installed version.
    pub version: String,
    /// Previous tree kept for rollback, when there was one.
    pub anterior: Option<PathBuf>,
}

/// Latest release plus its package asset URLs, unauthenticated.
fn ultimo_paquete(
    forge: &impl super::forge::Forge,
    releases: &str,
    api: &str,
) -> Result<super::forge::Ultimo, String> {
    let cuerpo = forge
        .http_get(
            &format!("{api}/repos/{releases}/releases/latest"),
            None,
            "application/vnd.github+json",
        )
        .map_err(|detalle| format!("download failed ({detalle}); nothing changed"))?;
    super::forge::ultimo_de(&cuerpo, releases).map_err(|e| e.to_string())
}

/// `--check`: latest release metadata only, no package download.
pub fn comprueba(
    forge: &impl super::forge::Forge,
    releases: &str,
    api: &str,
    instalada: Option<&str>,
) -> Result<Chequeo, String> {
    let ultimo = ultimo_paquete(forge, releases, api)?;
    let disponible = version_de_tag(&ultimo.tag);
    let al_dia = instalada.is_some_and(|i| compara_versiones(i, &disponible) != Ordering::Less);
    Ok(Chequeo {
        instalada: instalada.map(str::to_string),
        disponible,
        tag: ultimo.tag,
        al_dia,
    })
}

fn falla_fs(paso: &str, ruta: &Path, e: &std::io::Error) -> String {
    format!("cannot {paso} {} ({e}); nothing changed", ruta.display())
}

/// A staged tree is installable only with binary plus skill: an
/// incomplete package never reaches the swap.
fn validar_etapa(etapa: &Path) -> Result<(), String> {
    if relay_core::fs::ruta_programa_instalado(etapa).is_file() && etapa.join("SKILL.md").is_file()
    {
        Ok(())
    } else {
        Err("package has no bin/relay + SKILL.md; nothing installed".to_string())
    }
}

/// Downloads, verifies and swaps the whole installed folder;
/// `esquema_anterior` is stamped into the kept tree for rollback.
pub fn actualiza(
    forge: &impl super::forge::Forge,
    releases: &str,
    api: &str,
    skill: &Path,
    esquema_anterior: Option<i64>,
) -> Result<ResultadoActualizacion, String> {
    actualiza_con_puerta(forge, releases, api, skill, esquema_anterior, &|| Ok(()))
}

/// Like [`actualiza`], but `antes_del_swap` runs after the package is
/// verified and extracted, just before the folder swap: a merge that
/// started during the download still stops the swap, the staged tree
/// is deleted and nothing changes.
pub fn actualiza_con_puerta(
    forge: &impl super::forge::Forge,
    releases: &str,
    api: &str,
    skill: &Path,
    esquema_anterior: Option<i64>,
    antes_del_swap: &dyn Fn() -> Result<(), String>,
) -> Result<ResultadoActualizacion, String> {
    actualiza_con_puerta_en(
        std::env::consts::OS,
        forge,
        releases,
        api,
        skill,
        esquema_anterior,
        antes_del_swap,
    )
}

/// [`actualiza_con_puerta`] for an explicit platform `os`: split out
/// so the Windows refusal ([`actualizacion_rechazada_para`]) is
/// exercised on any host. The refusal fires before anything is
/// downloaded or written.
pub fn actualiza_con_puerta_en(
    os: &str,
    forge: &impl super::forge::Forge,
    releases: &str,
    api: &str,
    skill: &Path,
    esquema_anterior: Option<i64>,
    antes_del_swap: &dyn Fn() -> Result<(), String>,
) -> Result<ResultadoActualizacion, String> {
    if let Some(detalle) = actualizacion_rechazada_para(os) {
        return Err(detalle);
    }
    if es_clon_desarrollo(skill) {
        return Err(format!(
            "{} holds sources or a git checkout, not a package install; a clone \
             of agent-relay is updated by its own `relay update` (or `relay \
             skill_al_dia`); nothing changed",
            skill.display()
        ));
    }
    if !skill.join("SKILL.md").is_file()
        || !relay_core::fs::ruta_programa_instalado(skill).is_file()
    {
        return Err(format!(
            "{} is not a package install (missing SKILL.md + bin/relay); a v0.2.1 \
             binary-only install reaches the package path by running the one-line \
             installer once (move the old folder aside first if it sits at the \
             install path): curl -fsSL https://github.com/mcalza96/agent-relay/\
             releases/latest/download/install.sh | sh; nothing changed",
            skill.display()
        ));
    }
    let instalada = version_instalada(skill);
    let ultimo = ultimo_paquete(forge, releases, api)?;
    let disponible = version_de_tag(&ultimo.tag);
    if let Some(version) = &instalada {
        if compara_versiones(version, &disponible) != Ordering::Less {
            return Ok(ResultadoActualizacion::AlDia {
                version: version.clone(),
            });
        }
    }
    // The latest release exists but carries nothing installable for this
    // system (its package may land later, like the macOS assets after a
    // per-platform publication): keep the installed folder untouched and
    // report it, without attempting a download that cannot succeed.
    let (Some(paquete_url), Some(sha_url)) = (&ultimo.paquete_url, &ultimo.sha_url) else {
        return Ok(ResultadoActualizacion::SinPaqueteEnUltima {
            tag: ultimo.tag.clone(),
            version: disponible,
        });
    };
    let paquete = forge
        .http_get(paquete_url, None, "application/octet-stream")
        .map_err(|d| format!("download failed ({d}); nothing changed"))?;
    let sha_texto = forge
        .http_get(sha_url, None, "application/octet-stream")
        .map_err(|d| format!("download failed ({d}); nothing changed"))?;
    verifica_texto(&paquete, &String::from_utf8_lossy(&sha_texto)).map_err(|e| e.to_string())?;
    let padre = skill.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(padre) = padre {
        std::fs::create_dir_all(padre).map_err(|e| falla_fs("write", padre, &e))?;
    }
    let etapa = junto(skill, ".nuevo");
    let _ = std::fs::remove_dir_all(&etapa);
    let construido =
        super::extraccion::extrae(&paquete, &etapa).and_then(|()| validar_etapa(&etapa));
    if let Err(detalle) = construido {
        let _ = std::fs::remove_dir_all(&etapa);
        return Err(detalle);
    }
    if let Err(detalle) = antes_del_swap() {
        let _ = std::fs::remove_dir_all(&etapa);
        return Err(detalle);
    }
    let anterior = anterior_de(skill);
    if anterior.exists() {
        std::fs::remove_dir_all(&anterior).map_err(|e| {
            let _ = std::fs::remove_dir_all(&etapa);
            falla_fs("replace the previous backup at", &anterior, &e)
        })?;
    }
    let mut hay_previo = false;
    if skill.exists() {
        std::fs::rename(skill, &anterior).map_err(|e| {
            let _ = std::fs::remove_dir_all(&etapa);
            falla_fs("set aside", skill, &e)
        })?;
        hay_previo = true;
    }
    if let Err(e) = std::fs::rename(&etapa, skill) {
        if hay_previo {
            let _ = std::fs::rename(&anterior, skill);
        }
        let _ = std::fs::remove_dir_all(&etapa);
        return Err(falla_fs("install", skill, &e));
    }
    if let Some(esquema) = esquema_anterior {
        if hay_previo {
            let _ = std::fs::write(anterior.join(ESQUEMA_MARCA), format!("{esquema}\n"));
        }
    }
    Ok(ResultadoActualizacion::Actualizado(Informe {
        tag: ultimo.tag,
        version: disponible,
        anterior: hay_previo.then_some(anterior),
    }))
}

/// Offline whole-folder rollback: swaps the installed tree and the
/// kept previous tree. `version_db` is the newest `eventos.db` schema
/// version present (the caller's read via the store owner); when it is
/// ahead of the previous package's stamped schema, rollback is refused
/// instead of opening the store with the older program.
pub fn restaura(skill: &Path, version_db: Option<i64>) -> Result<(), Error> {
    if es_clon_desarrollo(skill) {
        return Err(error(format!(
            "{} holds sources or a git checkout, not a package install; a clone \
             of agent-relay is updated by its own `relay update` (or `relay \
             skill_al_dia`); nothing changed",
            skill.display()
        )));
    }
    let anterior = anterior_de(skill);
    if !anterior.is_dir() {
        return Err(error(format!(
            "no previous package saved at {}: nothing to roll back",
            anterior.display()
        )));
    }
    let marca = std::fs::read_to_string(anterior.join(ESQUEMA_MARCA))
        .ok()
        .and_then(|t| t.trim().parse::<i64>().ok());
    if let Some(db) = version_db {
        match marca {
            Some(esquema) if db <= esquema => {}
            Some(esquema) => {
                return Err(error(format!(
                    "refusing to roll back: an eventos.db with schema version {db} is \
                     present, newer than the previous package's schema {esquema}; \
                     opening it with the older program is refused; nothing changed"
                )));
            }
            None => {
                return Err(error(
                    "refusing to roll back: the previous package carries no schema \
                     record, so eventos.db compatibility cannot be verified; \
                     nothing changed"
                        .to_string(),
                ));
            }
        }
    }
    let actual = junto(skill, ".actual");
    let _ = std::fs::remove_dir_all(&actual);
    std::fs::rename(skill, &actual).map_err(|e| error(falla_fs("roll back", skill, &e)))?;
    if let Err(e) = std::fs::rename(&anterior, skill) {
        let _ = std::fs::rename(&actual, skill);
        return Err(error(falla_fs("roll back", skill, &e)));
    }
    if let Err(e) = std::fs::rename(&actual, &anterior) {
        return Err(error(falla_fs("roll back", &actual, &e)));
    }
    if let Some(esquema) = marca {
        let _ = std::fs::write(anterior.join(ESQUEMA_MARCA), format!("{esquema}\n"));
    }
    Ok(())
}
