//! Owner-facing messages and rollback records, read from the management tree.
//!
//! One reader per source (`inbox/*.md`, `inbox/archivo/*.md`,
//! `.sesiones/estado-avisos.jsonl`); a notice broadcast to several mailboxes
//! counts once (same class, stamp and first 200 characters).

use super::fecha::Ts;
use super::Ventana;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const AL_DUENO: &str = "al-dueño";
pub const DECISION: &str = "decisión-dueño";

/// A dated message addressed to the owner.
#[derive(Debug, Clone)]
pub struct Mensaje {
    pub clase: &'static str,
    pub ts: Ts,
}

/// Sorted files of `dir` with the given extension (never fails: no dir = none).
pub fn archivos(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|it| {
            it.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == extension))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Sorted subdirectories of `dir` whose name starts with `prefijo`.
pub fn subdirs(dir: &Path, prefijo: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|it| {
            it.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(prefijo))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// JSON objects of a `.jsonl` file; bad lines are skipped.
pub fn lineas_json(ruta: &Path) -> Vec<Value> {
    fs::read_to_string(ruta)
        .map(|t| {
            t.lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(Value::is_object)
                .collect()
        })
        .unwrap_or_default()
}

fn forma_fecha(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 22
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 | 16 => *c == b' ',
            13 => *c == b':',
            17 => *c == b'+' || *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

/// `^YYYY-MM-DD HH:MM ±HHMM` at the start of a log line: stamp and its length.
pub fn fecha_de_log(linea: &str) -> Option<(Ts, usize)> {
    let cabeza = linea.get(..22)?;
    forma_fecha(cabeza).then(|| Ts::parse(cabeza).map(|t| (t, 22)))?
}

/// `| M-N | emisor | stamp | [clase] texto |` table rows of a mailbox.
fn fila_de_buzon(linea: &str) -> Option<(&'static str, Ts, String)> {
    let r = linea.strip_prefix('|')?.trim_start().strip_prefix("M-")?;
    let n = r.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let r = r[n..].trim_start().strip_prefix('|')?;
    let (campo, r) = r.split_once('|')?;
    if campo.is_empty() {
        return None;
    }
    let r = r.trim_start();
    let cabeza = r.get(..22)?;
    if !forma_fecha(cabeza) {
        return None;
    }
    let ts = Ts::parse(cabeza)?;
    let r = r[22..].trim_start().strip_prefix('|')?.trim_start();
    let r = r.strip_prefix('[')?;
    let (clase, r) = r.split_once(']')?;
    let clase = [AL_DUENO, DECISION].into_iter().find(|c| *c == clase)?;
    let (texto, _) = r.trim_start().split_once('|')?;
    Some((clase, ts, texto.trim_end().to_string()))
}

/// Dedup + collect. `texto` keys the broadcast copies.
#[derive(Default)]
struct Acopio {
    vistos: HashSet<(&'static str, Ts, String)>,
    mensajes: Vec<Mensaje>,
}

impl Acopio {
    fn anadir(&mut self, clase: &'static str, ts: Option<Ts>, texto: &str) {
        let Some(ts) = ts else { return };
        let normal: String = texto
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(200)
            .collect();
        if self.vistos.insert((clase, ts, normal)) {
            self.mensajes.push(Mensaje { clase, ts });
        }
    }
}

/// Every dated owner message of the management.
///
/// Mailbox rows come from the `mensaje.*` facts through the mailbox doors
/// (FUENTE-UNICA-S3); the `.md` files are generated views and are never
/// opened for rows. Files that are not mailbox views (like `ARCHIVO.md`)
/// keep their line scan.
pub fn leer_mensajes(gestion: &Path) -> Vec<Mensaje> {
    let mut a = Acopio::default();
    let inbox = gestion.join("inbox");
    let buzones = relay_notify::mailbox::mailboxes(&inbox).unwrap_or_default();
    let es_vista = |ruta: &Path| -> bool {
        let base = ruta.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let Some(stem) = base.strip_suffix(".md") else {
            return false;
        };
        if ruta
            .parent()
            .is_some_and(|p| p.file_name().is_some_and(|n| n == "archivo"))
        {
            super::medir::pm_archivado(base).is_some_and(|pm| buzones.iter().any(|b| b == &pm))
        } else {
            buzones.iter().any(|b| b == stem)
        }
    };
    // Rows from the events, as the same bytes the views render.
    for pm in &buzones {
        if let Ok(mb) = relay_notify::mailbox::Mailbox::new(&inbox, pm) {
            if let Ok(filas) = mb.all_messages() {
                for m in &filas {
                    let linea = m.row();
                    if let Some((clase, ts, t)) = fila_de_buzon(&linea) {
                        a.anadir(clase, Some(ts), &t);
                    }
                }
            }
        }
    }
    for ruta in archivos(&inbox, "md")
        .into_iter()
        .chain(archivos(&inbox.join("archivo"), "md"))
    {
        // Rows of a mailbox view come from the events (fed above); other
        // lines of the same file (legacy `{clase:...}` log lines) still
        // scan here, like the old whole-file loop did.
        let vista = es_vista(&ruta);
        let Ok(texto) = fs::read_to_string(&ruta) else {
            continue;
        };
        for linea in texto.lines() {
            if !vista {
                if let Some((clase, ts, t)) = fila_de_buzon(linea) {
                    a.anadir(clase, Some(ts), &t);
                    continue;
                }
            }
            let rol = if linea.contains("{clase:al-dueno}") {
                Some(AL_DUENO)
            } else if linea.contains("{clase:decision-dueno}") {
                Some(DECISION)
            } else {
                None
            };
            if let (Some(clase), Some((ts, fin))) = (rol, fecha_de_log(linea)) {
                a.anadir(clase, Some(ts), &linea[fin..]);
            }
        }
    }
    let avisos = gestion.join(".sesiones").join("estado-avisos.jsonl");
    for dato in lineas_json(&avisos) {
        let texto = match dato.get("texto") {
            None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(otro) => otro.to_string(),
        };
        for clase in [AL_DUENO, DECISION] {
            if texto.contains(&format!("[{clase}]")) {
                a.anadir(clase, dato.get("desde").and_then(Ts::de_valor), &texto);
            }
        }
    }
    a.mensajes
}

/// Lines recording `relay update --rollback` inside the window.
pub fn leer_rollback(gestion: &Path, v: &Ventana) -> usize {
    let inbox = gestion.join("inbox");
    let mut n = 0;
    for ruta in archivos(&inbox, "md")
        .into_iter()
        .chain(archivos(&inbox, "log"))
    {
        let Ok(texto) = fs::read_to_string(ruta) else {
            continue;
        };
        n += texto
            .lines()
            .filter(|l| l.contains("relay update --rollback"))
            .filter(|l| v.dentro(fecha_de_log(l).map(|(t, _)| t)))
            .count();
    }
    n
}
