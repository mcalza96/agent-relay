//! Gestiones con correo viejo sin registrar (port of `messaging.unregistered`).
//!
//! The registro owns the exclusion list (registered and paused gestiones);
//! anything else with an unread older than [`LINEA_QUIETA_MIN`] in its
//! `<gestion>/inbox` is flagged. Called by [`crate::mailbox::check`], the
//! same production path as `relay inbox check`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use relay_config::proyecto::leer as leer_config;
use relay_config::registro::Registro;
use relay_config::topes::LINEA_QUIETA_MIN;
use relay_core::entorno::{Entorno, Sistema};

use crate::format::parse;
use crate::mailbox::{mailboxes, seconds};

// Nota: el piso de línea quieta vive en `relay_config::topes::LINEA_QUIETA_MIN`
// (regla movida, era `core.thresholds.LINEA_QUIETA_MIN`); el Python se borró.

/// `realpath` that never fails: canonical form, raw path when missing.
fn ruta_real(ruta: &Path) -> PathBuf {
    std::fs::canonicalize(ruta).unwrap_or_else(|_| {
        let mut salida = PathBuf::new();
        for comp in ruta.components() {
            salida.push(comp.as_os_str());
        }
        salida
    })
}

/// Repo that declares `gestion` in its config, or the gestion itself.
/// Port of `core.projects.repo_de`: sibling checkouts of `raiz` whose
/// config names this gestion win; the first one, like Python's sorted scan.
fn repo_de(gestion: &Path, raiz: &Path) -> PathBuf {
    let mut repos: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(raiz) {
        for entrada in rd.flatten() {
            let base = entrada.path();
            if !base.is_dir() {
                continue;
            }
            for nombre in [
                ".agent-relay/proyecto.toml",
                ".agent-relay/local.toml",
                ".scrum.toml",
            ] {
                if base.join(nombre).is_file() {
                    repos.push(base.clone());
                    break;
                }
            }
        }
    }
    repos.sort();
    for repo in repos {
        let declarada = leer_config(&repo).ok().and_then(|c| c.gestion);
        if let Some(declarada) = declarada.filter(|d| !d.is_empty()) {
            let declara = repo.join(&declarada);
            if ruta_real(&declara) == ruta_real(gestion) {
                return ruta_real(&repo);
            }
        }
    }
    gestion.to_path_buf()
}

/// Gestiones with old unread mail and no registration.
/// `hoy` is epoch seconds (the same `now` [`crate::mailbox::check`] parses).
#[must_use]
pub fn sin_registro(hoy: f64, raiz: &Path, registro: &Registro) -> Vec<String> {
    let mut excluidas = HashSet::new();
    for entrada in registro.lista() {
        excluidas.insert(ruta_real(Path::new(&entrada.gestion)));
    }
    for pausa in &registro.pausado {
        excluidas.insert(ruta_real(Path::new(&pausa.gestion)));
    }
    let mut cargas: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(raiz) {
        for entrada in rd.flatten() {
            let carga = entrada.path().join(".sesiones/carga.jsonl");
            if carga.is_file() {
                cargas.push(carga);
            }
        }
    }
    cargas.sort();
    let mut flags = Vec::new();
    for carga in cargas {
        let gestion = carga
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        if excluidas.contains(&ruta_real(&gestion)) {
            continue;
        }
        let buzon = gestion.join("inbox");
        if !buzon.is_dir() {
            continue;
        }
        let mut viejo: Option<f64> = None;
        let cajas = mailboxes(&buzon).unwrap_or_default();
        for pm in cajas {
            let texto = std::fs::read_to_string(buzon.join(format!("{pm}.md"))).unwrap_or_default();
            for m in parse(&texto) {
                if !m.unread() {
                    continue;
                }
                let horas = seconds(&m.sent).map(|s| (hoy - s as f64) / 3600.0);
                if let Some(horas) = horas.filter(|h| h * 60.0 > LINEA_QUIETA_MIN) {
                    viejo = Some(viejo.map_or(horas, |v: f64| v.max(horas)));
                }
            }
        }
        if let Some(viejo) = viejo {
            let repo = repo_de(&gestion, raiz);
            flags.push(format!(
                "sin registro: {}: correo sin leer hace {:.0} h; [[proyecto]] repo = \"{}\" gestion = \"{}\"",
                gestion.display(),
                viejo,
                repo.display(),
                gestion.display()
            ));
        }
    }
    flags
}

/// Registry home for the `sin_registro` section of `check`:
/// `AGENT_RELAY_DIR`, else `~/.agent-relay` (the suite-temporal branch of
/// `projects.base` stays in Python: the binary never runs under it).
#[must_use]
pub fn casa() -> Option<PathBuf> {
    let sistema = Sistema;
    if let Some(dir) = sistema.var("AGENT_RELAY_DIR") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    sistema
        .var("HOME")
        .filter(|h| !h.trim().is_empty())
        .map(|h| Path::new(&h).join(".agent-relay"))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ruta_real_no_falla_sin_archivo() {
        let p = Path::new("/definitivamente/no/existe/x");
        assert_eq!(ruta_real(p), p.to_path_buf());
    }

    #[test]
    fn linea_quieta_son_treinta_minutos() {
        assert_eq!(LINEA_QUIETA_MIN, 30.0);
    }
}
