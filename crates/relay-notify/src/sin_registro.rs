//! Gestiones con correo viejo sin registrar (port of `messaging.unregistered`).
//!
//! The registro owns the exclusion list (registered and paused gestiones);
//! anything else with an unread older than [`LINEA_QUIETA_MIN`] in its
//! `<gestion>/inbox` is flagged. Called by [`crate::mailbox::check`], the
//! same production path as `relay inbox check`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use relay_config::registro::Registro;
use relay_config::topes::LINEA_QUIETA_MIN;

use crate::mailbox::{mailboxes, seconds, Mailbox};

// Nota: el piso de línea quieta vive en `relay_config::topes::LINEA_QUIETA_MIN`
// (regla movida, era `core.thresholds.LINEA_QUIETA_MIN`); el Python se borró.

/// `realpath` that never fails: canonical form, raw path when missing.
fn ruta_real(ruta: &Path) -> PathBuf {
    relay_core::fs::canonical(ruta).unwrap_or_else(|_| {
        let mut salida = PathBuf::new();
        for comp in ruta.components() {
            salida.push(comp.as_os_str());
        }
        salida
    })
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
            // The rows come from the events (seeded once from the legacy
            // files); no mailbox file is opened here.
            let mensajes = Mailbox::new(&buzon, &pm)
                .and_then(|mb| mb.messages())
                .unwrap_or_default();
            for m in mensajes {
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
            let repo = relay_config::repo_de(&gestion, raiz);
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
