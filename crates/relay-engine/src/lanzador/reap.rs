//! Devs that died without reporting (RUST-91A-LANZADOR): ports
//! `launch._reap_failed`. The harness answers whether a session's last turn
//! failed ([`relay_harness::trait_harness::Harness::sesion_fallida`]); this
//! module reads the launch log, dedups by session in `.failed` and returns
//! who to reap. The caller projects `sin_entrega` and sends the notice.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use super::tick::qdir;

/// Last log entries, reading at most the tail of `tope` bytes.
///
/// Only recent sessions matter (the notice sentinel dedups by sid), so
/// cutting at the tail loses nothing operational and bounds the parse loop
/// that fed the incident. A split first line drops; an overlong line skips.
fn cola(texto: &str, tope: usize) -> Vec<Value> {
    let bytes = texto.as_bytes();
    let crudo: &[u8] = if bytes.len() > tope {
        let corte = bytes.len() - tope;
        let inicio = bytes[corte..]
            .iter()
            .position(|b| *b == b'\n')
            .map(|p| corte + p + 1)
            .unwrap_or(bytes.len());
        &bytes[inicio.min(bytes.len())..]
    } else {
        bytes
    };
    let texto = String::from_utf8_lossy(crudo);
    texto
        .split('\n')
        .filter_map(|linea| {
            let linea = linea.trim();
            if linea.is_empty() || linea.len() > tope {
                return None;
            }
            let valor: Value = serde_json::from_str(linea).ok()?;
            if valor.is_object() {
                Some(valor)
            } else {
                None
            }
        })
        .collect()
}

/// The launch log is read from its tail only (TICK-PLAZO).
const LOG_MAX_BYTES: usize = 256 * 1024;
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

/// Sessions of the launch log whose last turn failed and were not reaped yet.
///
/// `fallida` is the harness question. Every reaped session is added to
/// `.failed`, so a death is reported once.
pub fn muertos(root: &Path, fallida: &dyn Fn(&str) -> Option<String>) -> Vec<Muerto> {
    let q = qdir(root);
    let log = std::fs::read_to_string(q.join("log")).unwrap_or_default();
    let marca = q.join(FALLIDAS);
    let mut vistas: BTreeSet<String> = std::fs::read_to_string(&marca)
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .collect();
    let mut out = Vec::new();
    for e in cola(&log, LOG_MAX_BYTES) {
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

#[cfg(test)]
mod pruebas_cola {
    use super::*;

    #[test]
    fn tail_reads_only_the_last_objects_within_the_cap() {
        let texto = "{\"a\":1}\nno-json\n[1,2]\n{\"b\":2}\n";
        let valores = cola(texto, 4096);
        assert_eq!(valores.len(), 2);
        assert_eq!(valores[0]["a"], 1);
        assert_eq!(valores[1]["b"], 2);
        // Over the cap only the tail survives; the split first line drops.
        let largo = format!("{}\n{texto}", "x".repeat(100));
        let valores = cola(&largo, 40);
        assert!(valores.iter().all(|v| v.is_object()));
        assert_eq!(valores.len(), 2);
        assert!(cola("", 4096).is_empty());
    }
}
