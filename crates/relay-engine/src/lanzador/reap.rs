//! Devs that died without reporting (RUST-91A-LANZADOR): ports
//! `launch._reap_failed`. The harness answers whether a session's last turn
//! failed or was interrupted ([`relay_harness::trait_harness::Harness::sesion_fallida`]); this
//! module reads the launch log, dedups by session in `.failed` and returns
//! who to reap. The caller projects `sin_entrega` and sends the notice.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use super::tick::qdir;

/// Sessions already reaped, one per line.
pub const FALLIDAS: &str = ".failed";

/// One dev whose session ended failed without a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Muerto {
    pub id: String,
    pub ticket: String,
    pub pm: String,
    pub sesion: String,
    pub error: String,
}

impl Muerto {
    /// The notice to the PM (`resultado` class).
    #[must_use]
    pub fn aviso(&self) -> String {
        format!(
            "[bloqueo] {} dev {} murió sin reportar: {}",
            self.ticket, self.sesion, self.error
        )
    }
}

fn texto(e: &Value, k: &str) -> String {
    e.get(k)
        .and_then(Value::as_str)
        .unwrap_or("None")
        .to_string()
}

/// Sessions of the launch records whose last turn failed or was
/// interrupted and were not reaped yet.
///
/// FUENTE-UNICA-S6: the records come from [`relay_log::lanzamientos_todos`]
/// (table row overlaid on the frozen log line per id), so launches the
/// retired log append never saw still surface. The 256 KB tail cap died
/// with the frozen log: it bounded the parse of a file that no longer
/// grows. `fallida` is the harness question. Every reaped session is added
/// to `.failed`, so a death is reported once.
pub fn muertos(root: &Path, fallida: &dyn Fn(&str) -> Option<String>) -> Vec<Muerto> {
    let q = qdir(root);
    let registros = relay_log::lanzamientos_todos(
        relay_log::connect_if_present(&relay_log::ruta_db(root)).as_ref(),
        root,
    );
    let marca = q.join(FALLIDAS);
    let mut vistas: BTreeSet<String> = std::fs::read_to_string(&marca)
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .collect();
    let mut out = Vec::new();
    for e in registros {
        let Some(sesion) = e
            .get("session")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if vistas.contains(sesion) {
            continue;
        }
        if let Some(error) = fallida(sesion) {
            vistas.insert(sesion.to_string());
            out.push(Muerto {
                id: texto(&e, "id"),
                ticket: texto(&e, "ticket"),
                pm: texto(&e, "pm"),
                sesion: sesion.to_string(),
                error,
            });
        }
    }
    if !out.is_empty() {
        let cuerpo: String = vistas.iter().map(|s| format!("{s}\n")).collect();
        let _ = std::fs::write(&marca, cuerpo);
    }
    out
}
