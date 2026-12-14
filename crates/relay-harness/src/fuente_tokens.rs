//! One token row per harness message (TOKENS-FUENTE-UNICA).
//!
//! The panel reads every window from these rows: opencode answers from
//! `session_message` in `opencode.db` (falling back to nothing when the
//! session lives in the new `message` tables, which the same query covers),
//! and claude answers from the `.jsonl` files under `~/.claude/projects`.
//! Both name the same row; grouping and summing stay with the caller.
//!
//! Rows without a complete integer trio never count (never zero, never
//! estimated), exactly like the sampler treats unreadable totals.

#![forbid(unsafe_code)]

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// One assistant message with its token trio and model.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageTokens {
    /// Row id for dedupe (`session_message.id`, `message.id` or claude `uuid`).
    pub id: String,
    /// Epoch seconds of the message.
    pub ts: f64,
    /// Owning session id.
    pub session: String,
    /// `<provider>/<id>` (opencode) or the plain model name (claude).
    pub model: Option<String>,
    /// Input tokens of this message only.
    pub input: i64,
    /// Cache-read tokens of this message only.
    pub cache: i64,
    /// Output tokens of this message only.
    pub output: i64,
}

/// Integer that is not a bool, or `None` (absent tokens are not zero).
fn entero(valor: Option<&Value>) -> Option<i64> {
    match valor {
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

/// `(input, cache.read, output)` of a token map, or `None` without a
/// complete integer trio.
fn trio(tokens: &Value) -> Option<(i64, i64, i64)> {
    let cache = tokens.get("cache").unwrap_or(&Value::Null);
    let (input, cache, output) = (
        entero(tokens.get("input"))?,
        entero(cache.get("read"))?,
        entero(tokens.get("output"))?,
    );
    Some((input, cache, output))
}

fn modelo_opencode_nuevo(datos: &Value) -> Option<String> {
    let proveedor = datos.get("providerID").and_then(Value::as_str)?;
    let id = datos.get("modelID").and_then(Value::as_str)?;
    (!proveedor.is_empty() && !id.is_empty()).then(|| format!("{proveedor}/{id}"))
}

fn modelo_opencode_viejo(datos: &Value) -> Option<String> {
    let modelo = datos.get("model")?;
    let proveedor = modelo.get("providerID").and_then(Value::as_str)?;
    let id = modelo.get("id").and_then(Value::as_str)?;
    (!proveedor.is_empty() && !id.is_empty()).then(|| format!("{proveedor}/{id}"))
}

/// Message rows of `sid` from the opencode store at `db`, newest query
/// first: the new `message` tables win when they hold the session (the same
/// family rule as `detalle`), otherwise the `session_message` mirror
/// answers. `since_ms` skips rows at or before that `time_created`, so a
/// refresh only re-reads the boundary; the caller dedupes by `id`.
#[must_use]
pub fn opencode_messages(db: &Path, sid: &str, since_ms: Option<i64>) -> Vec<MessageTokens> {
    if sid.is_empty() || !db.is_file() {
        return Vec::new();
    }
    let Ok(base) = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return Vec::new();
    };
    let nuevos = mensajes_nuevos(&base, sid, since_ms);
    if !nuevos.is_empty() {
        return nuevos;
    }
    mensajes_viejos(&base, sid, since_ms)
}

fn entero_o_texto(valor: rusqlite::types::Value) -> String {
    match valor {
        rusqlite::types::Value::Integer(n) => n.to_string(),
        rusqlite::types::Value::Real(f) => f.to_string(),
        rusqlite::types::Value::Text(s) => s,
        rusqlite::types::Value::Null => String::new(),
        rusqlite::types::Value::Blob(_) => String::new(),
    }
}

/// Assistant rows of the new `message` tables with per-message tokens.
fn mensajes_nuevos(base: &Connection, sid: &str, since_ms: Option<i64>) -> Vec<MessageTokens> {
    let filtro = since_ms.map_or(String::new(), |_| " and time_created >= ?2".to_string());
    let sql = format!(
        "select id, time_created, data from message \
         where session_id = ?1{filtro} order by time_created, id"
    );
    let mut consulta = match base.prepare(&sql) {
        Ok(q) => q,
        Err(_) => return Vec::new(),
    };
    let filas: Vec<(String, i64, String)> = match since_ms {
        Some(desde) => consulta
            .query_map(rusqlite::params![sid, desde], |f| {
                Ok((entero_o_texto(f.get(0)?), f.get(1)?, f.get(2)?))
            })
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        None => consulta
            .query_map([sid], |f| {
                Ok((entero_o_texto(f.get(0)?), f.get(1)?, f.get(2)?))
            })
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
    };
    filas
        .iter()
        .filter_map(|(id, creado, datos)| {
            let d: Value = serde_json::from_str(datos).ok()?;
            if d.get("role").and_then(Value::as_str) != Some("assistant") {
                return None;
            }
            let (input, cache, output) = trio(d.get("tokens").unwrap_or(&Value::Null))?;
            Some(MessageTokens {
                id: id.clone(),
                ts: (*creado as f64) / 1000.0,
                session: sid.to_string(),
                model: modelo_opencode_nuevo(&d),
                input,
                cache,
                output,
            })
        })
        .collect()
}

/// Assistant rows of the old `session_message` mirror with per-message tokens.
fn mensajes_viejos(base: &Connection, sid: &str, since_ms: Option<i64>) -> Vec<MessageTokens> {
    let filtro = since_ms.map_or(String::new(), |_| " and time_created >= ?2".to_string());
    let sql = format!(
        "select id, time_created, data from session_message \
         where session_id = ?1 and type = 'assistant'{filtro} order by time_created, id"
    );
    let mut consulta = match base.prepare(&sql) {
        Ok(q) => q,
        Err(_) => return Vec::new(),
    };
    let filas: Vec<(String, i64, String)> = match since_ms {
        Some(desde) => consulta
            .query_map(rusqlite::params![sid, desde], |f| {
                Ok((entero_o_texto(f.get(0)?), f.get(1)?, f.get(2)?))
            })
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        None => consulta
            .query_map([sid], |f| {
                Ok((entero_o_texto(f.get(0)?), f.get(1)?, f.get(2)?))
            })
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
    };
    filas
        .iter()
        .filter_map(|(id, creado, datos)| {
            let d: Value = serde_json::from_str(datos).ok()?;
            let (input, cache, output) = trio(d.get("tokens").unwrap_or(&Value::Null))?;
            Some(MessageTokens {
                id: id.clone(),
                ts: (*creado as f64) / 1000.0,
                session: sid.to_string(),
                model: modelo_opencode_viejo(&d),
                input,
                cache,
                output,
            })
        })
        .collect()
}

/// Epoch seconds of a claude `timestamp` (`2026-12-05T10:10:27.069Z`):
/// the fraction is cut before the shared parser, which owns the rest.
fn instante_claude(texto: &str) -> Option<f64> {
    let sin_fraccion = match texto.split_once('.') {
        Some((entero, resto)) if resto.chars().all(|c| c.is_ascii_digit() || c == 'Z') => {
            if resto.ends_with('Z') {
                format!("{entero}Z")
            } else {
                return None;
            }
        }
        _ => texto.to_string(),
    };
    relay_core::epoch_of(&sin_fraccion).map(|s| s as f64)
}

/// One claude assistant line with usage, or `None` (user lines, setting
/// lines and lines without a complete trio never count).
fn linea_claude(linea: &str) -> Option<MessageTokens> {
    let fila: Value = serde_json::from_str(linea).ok()?;
    if fila.get("type").and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    let sid = fila
        .get("sessionId")
        .or_else(|| fila.get("session_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let ts = fila
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(instante_claude)?;
    let mensaje = fila.get("message")?;
    let uso = mensaje.get("usage")?;
    let (input, cache, output) = (
        entero(uso.get("input_tokens"))?,
        entero(uso.get("cache_read_input_tokens"))?,
        entero(uso.get("output_tokens"))?,
    );
    let modelo = mensaje
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    let id = fila
        .get("uuid")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .map_or_else(|| format!("{sid}@{ts}"), str::to_string);
    Some(MessageTokens {
        id,
        ts,
        session: sid.to_string(),
        model: modelo,
        input,
        cache,
        output,
    })
}

/// Parsed rows of one claude project file, with its read cursor.
struct ArchivoClaude {
    len: u64,
    resto: String,
    filas: Vec<MessageTokens>,
}

/// Claude message reader over `~/.claude/projects` (TOKENS-FUENTE-UNICA).
///
/// Reads each `.jsonl` file incrementally: only the bytes appended since
/// the last refresh are parsed, and the rows parsed so far stay cached.
/// A shrunk file (rotation) is re-read from the start.
pub struct ClaudeReader {
    raiz: PathBuf,
    archivos: HashMap<PathBuf, ArchivoClaude>,
}

impl ClaudeReader {
    /// Reader over `raiz` (`~/.claude/projects`).
    #[must_use]
    pub fn en(raiz: impl Into<PathBuf>) -> Self {
        Self {
            raiz: raiz.into(),
            archivos: HashMap::new(),
        }
    }

    /// Root this reader scans.
    #[must_use]
    pub fn raiz(&self) -> &Path {
        &self.raiz
    }

    /// Refreshes every `.jsonl` file and answers the cached rows of
    /// `sessions`. Files that did not grow are not re-read.
    pub fn mensajes(&mut self, sessions: &BTreeSet<String>) -> Vec<MessageTokens> {
        self.actualizar();
        self.archivos
            .values()
            .flat_map(|a| a.filas.iter())
            .filter(|f| sessions.contains(&f.session))
            .cloned()
            .collect()
    }

    /// All cached rows, whatever the session (coverage floor of the panel).
    pub fn todas(&mut self) -> Vec<MessageTokens> {
        self.actualizar();
        self.archivos
            .values()
            .flat_map(|a| a.filas.iter().cloned())
            .collect()
    }

    /// Parses only the bytes appended since the last refresh.
    fn actualizar(&mut self) {
        let mut rutas: Vec<PathBuf> = Vec::new();
        let mut pila = vec![self.raiz.clone()];
        while let Some(dir) = pila.pop() {
            let Ok(entradas) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entrada in entradas.flatten() {
                let ruta = entrada.path();
                if ruta.is_dir() {
                    pila.push(ruta);
                } else if ruta.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                    rutas.push(ruta);
                }
            }
        }
        rutas.sort();
        for ruta in rutas {
            // Metadata first: an unchanged file costs one stat, never a read.
            // Only the appended tail is ever read and parsed, so a refresh
            // stays proportional to what changed since the last one.
            let tamano = std::fs::metadata(&ruta).map(|m| m.len()).unwrap_or(0);
            let estado = self.archivos.entry(ruta.clone()).or_insert(ArchivoClaude {
                len: 0,
                resto: String::new(),
                filas: Vec::new(),
            });
            if tamano < estado.len {
                estado.len = 0;
                estado.resto.clear();
                estado.filas.clear();
            }
            if tamano == estado.len {
                continue;
            }
            let mut nuevo = Vec::new();
            let leido = std::fs::File::open(&ruta)
                .and_then(|mut f| {
                    f.seek(SeekFrom::Start(estado.len))?;
                    f.read_to_end(&mut nuevo)
                })
                .unwrap_or(0);
            if leido == 0 && tamano != estado.len {
                // The file changed under us (truncated and rewritten without
                // shrinking past the cursor, or unreadable tail): re-read it
                // whole once rather than wedging the cursor behind reality.
                if let Ok(texto) = std::fs::read(&ruta) {
                    estado.len = 0;
                    estado.resto.clear();
                    estado.filas.clear();
                    nuevo = texto;
                } else {
                    continue;
                }
            }
            estado.len = estado.len.saturating_add(nuevo.len() as u64);
            let mut texto_nuevo = std::mem::take(&mut estado.resto);
            texto_nuevo.push_str(&String::from_utf8_lossy(&nuevo));
            let completa = texto_nuevo.ends_with('\n');
            let mut lineas: Vec<&str> = texto_nuevo.split('\n').collect();
            let resto = if completa {
                String::new()
            } else {
                lineas.pop().unwrap_or("").to_string()
            };
            for linea in lineas {
                if linea.trim().is_empty() {
                    continue;
                }
                // Prefilter before the JSON parse: a row needs
                // `"type": "assistant"` and a usage block, so a line without
                // both substrings can never yield one. Most history lines are
                // user or tool payloads; skipping their parse keeps the cold
                // scan proportional to assistant traffic, not to bytes.
                if !(linea.contains("\"assistant\"") && linea.contains("input_tokens")) {
                    continue;
                }
                if let Some(fila) = linea_claude(linea) {
                    estado.filas.push(fila);
                }
            }
            estado.resto = resto;
        }
    }
}
