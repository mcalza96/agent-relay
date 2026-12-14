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
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// One assistant message with its token trio and model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

use crate::detalle::entero;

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
    let nuevos = table_messages(
        &base,
        sid,
        since_ms,
        "message",
        RoleFilter {
            sql: "",
            in_data: true,
        },
    );
    if !nuevos.is_empty() {
        return nuevos;
    }
    table_messages(
        &base,
        sid,
        since_ms,
        "session_message",
        RoleFilter {
            sql: " and type = 'assistant'",
            in_data: false,
        },
    )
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

/// Role filter of one store family: the SQL predicate plus where the
/// assistant check lives. Old mirror rows carry no `role` field, so the SQL
/// predicate filters them; new rows carry it in `data`, so Rust filters them.
struct RoleFilter {
    /// SQL predicate over the message table (`""` or `" and type = 'assistant'"`).
    sql: &'static str,
    /// Whether to require `data.role == "assistant"` in Rust.
    in_data: bool,
}

/// Assistant rows of `table` with per-message tokens: the single query
/// behind both store families. The model falls back from the new shape to
/// the old one; each family only populates its own, so the first hit wins.
fn table_messages(
    base: &Connection,
    sid: &str,
    since_ms: Option<i64>,
    table: &str,
    role: RoleFilter,
) -> Vec<MessageTokens> {
    let filtro = since_ms.map_or(String::new(), |_| " and time_created >= ?2".to_string());
    let sql = format!(
        "select id, time_created, data from {table} \
         where session_id = ?1{rol}{filtro} order by time_created, id",
        rol = role.sql,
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
            if role.in_data && d.get("role").and_then(Value::as_str) != Some("assistant") {
                return None;
            }
            let (input, cache, output) = trio(d.get("tokens").unwrap_or(&Value::Null))?;
            Some(MessageTokens {
                id: id.clone(),
                ts: (*creado as f64) / 1000.0,
                session: sid.to_string(),
                model: modelo_opencode_nuevo(&d).or_else(|| modelo_opencode_viejo(&d)),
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
pub(crate) fn linea_claude(linea: &str) -> Option<MessageTokens> {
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
    /// Last seen mtime: a same-size file with a new mtime was rewritten in
    /// place, so it is re-read whole instead of skipped.
    mtime: Option<(i64, u32)>,
    resto: String,
    filas: Vec<MessageTokens>,
}

/// File mtime as `(seconds, nanos)` since the epoch, or `None` when the
/// clock refuses to answer (then the file is always re-read: never skipped).
pub(crate) fn mtime_of(meta: &std::fs::Metadata) -> Option<(i64, u32)> {
    meta.modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| (d.as_secs() as i64, d.subsec_nanos()))
}

/// One cached file in the disk format (paths are relative to the root).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedFile {
    len: u64,
    mtime: Option<(i64, u32)>,
    resto: String,
    filas: Vec<MessageTokens>,
}

/// Disk format of the claude cursor: the offset and mtime per file plus the
/// rows already aggregated, so a new process only reads what grew.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskCache {
    v: u32,
    files: HashMap<String, CachedFile>,
}

/// Claude message reader over `~/.claude/projects` (TOKENS-FUENTE-UNICA).
///
/// Reads each `.jsonl` file incrementally: only the bytes appended since
/// the last refresh are parsed, and the rows parsed so far stay cached.
/// A shrunk file (rotation) or a same-size file with a new mtime (in-place
/// rewrite) is re-read from the start.
///
/// The cursor and the rows survive the process through [`ClaudeReader::save`]
/// / [`ClaudeReader::with_cache`] under the gestion's `.relay/`, so a new
/// process only stats the tree and parses what grew.
pub struct ClaudeReader {
    raiz: PathBuf,
    archivos: HashMap<PathBuf, ArchivoClaude>,
    dirty: bool,
}

impl ClaudeReader {
    /// Reader over `raiz` (`~/.claude/projects`).
    #[must_use]
    pub fn en(raiz: impl Into<PathBuf>) -> Self {
        Self {
            raiz: raiz.into(),
            archivos: HashMap::new(),
            dirty: false,
        }
    }

    /// Reader over `raiz` with the disk cursor at `cache` restored: files
    /// whose size and mtime still match are never re-read. A missing or
    /// corrupt cache reads as an empty reader (cold start), never an error.
    #[must_use]
    pub fn with_cache(raiz: impl Into<PathBuf>, cache: &Path) -> Self {
        let raiz = raiz.into();
        let mut lector = Self::en(raiz.clone());
        let Ok(texto) = std::fs::read_to_string(cache) else {
            return lector;
        };
        let Ok(disco): Result<DiskCache, _> = serde_json::from_str(&texto) else {
            return lector;
        };
        if disco.v != 1 {
            return lector;
        }
        for (rel, guardado) in disco.files {
            let ruta = raiz.join(rel);
            lector.archivos.insert(
                ruta,
                ArchivoClaude {
                    len: guardado.len,
                    mtime: guardado.mtime,
                    resto: guardado.resto,
                    filas: guardado.filas,
                },
            );
        }
        lector
    }

    /// Whether any file grew since the last [`ClaudeReader::save`].
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Persists the cursor (offset and mtime per file) and the aggregated
    /// rows at `cache` (best effort: a cache write never fails the panel).
    /// A clean reader skips the write; a successful write clears the flag.
    pub fn save(&mut self, cache: &Path) {
        if !self.dirty {
            return;
        }
        let mut files = HashMap::with_capacity(self.archivos.len());
        for (ruta, estado) in &self.archivos {
            let rel = ruta
                .strip_prefix(&self.raiz)
                .map(|r| r.to_string_lossy().into_owned())
                .unwrap_or_else(|_| ruta.to_string_lossy().into_owned());
            files.insert(
                rel,
                CachedFile {
                    len: estado.len,
                    mtime: estado.mtime,
                    resto: estado.resto.clone(),
                    filas: estado.filas.clone(),
                },
            );
        }
        let Ok(texto) = serde_json::to_string(&DiskCache { v: 1, files }) else {
            return;
        };
        if let Some(padre) = cache.parent() {
            let _ = std::fs::create_dir_all(padre);
        }
        let tmp = cache.with_extension(format!(
            "json.tmp.{}.{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        if std::fs::write(&tmp, texto).is_ok() && std::fs::rename(&tmp, cache).is_ok() {
            self.dirty = false;
        } else {
            let _ = std::fs::remove_file(&tmp);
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
            let (tamano, mt) = match std::fs::metadata(&ruta) {
                Ok(m) => (m.len(), mtime_of(&m)),
                Err(_) => continue,
            };
            let estado = self.archivos.entry(ruta.clone()).or_insert(ArchivoClaude {
                len: 0,
                mtime: None,
                resto: String::new(),
                filas: Vec::new(),
            });
            if tamano == estado.len && (mt == estado.mtime || mt.is_none()) {
                continue;
            }
            if tamano <= estado.len {
                // Shrunk (rotation) or rewritten in place (same size, new
                // mtime): re-read from the start rather than trusting the
                // cursor past reality.
                estado.len = 0;
                estado.resto.clear();
                estado.filas.clear();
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
            estado.mtime = mt;
            self.dirty = true;
        }
    }
}

// ---------------------------------------------------------------------------
// Typed fetch (PANEL-TOTALES-DISCO): SQLite brings only the fields, never the
// full `data` payload (1.9 GB of message text on the real gestion).
//
// Every query extracts the token trio and the model with `json_extract` and
// answers typed rows. The integer guards mirror [`trio`]: a missing or
// non-integer path never counts (never zero, never estimated).

/// One assistant message with its token trio and model, without the payload.
#[derive(Debug, Clone, PartialEq)]
pub struct FilaTipada {
    /// Row id for dedupe at the cursor boundary.
    pub id: String,
    /// `time_created` milliseconds.
    pub ms: i64,
    /// Epoch seconds of the message.
    pub ts: f64,
    /// `<provider>/<id>` (opencode) or the plain model name (claude).
    pub modelo: Option<String>,
    /// Input, cache-read and output tokens of this message only.
    pub entrada: i64,
    pub cache: i64,
    pub salida: i64,
}

/// The typed select of one store family: `con_filtro` binds
/// `time_created >= ?2`, otherwise only `session_id = ?1`.
fn sql_tipadas(tabla: &str, nueva: bool, con_filtro: bool) -> String {
    let rol = if nueva {
        " and json_extract(data, '$.role') = 'assistant'"
    } else {
        " and type = 'assistant'"
    };
    let filtro = if con_filtro {
        " and time_created >= ?2"
    } else {
        ""
    };
    // Both model shapes ride along: each family populates only its own,
    // and the first complete pair wins per row (same fallback as the JSON
    // reader).
    format!(
        "select id, time_created, \
          json_extract(data, '$.tokens.input'), \
          json_extract(data, '$.tokens.cache.read'), \
          json_extract(data, '$.tokens.output'), \
          json_extract(data, '$.providerID'), json_extract(data, '$.modelID'), \
          json_extract(data, '$.model.providerID'), json_extract(data, '$.model.id') \
          from {tabla} where session_id = ?1{rol}{filtro} \
          and typeof(json_extract(data, '$.tokens.input')) = 'integer' \
          and typeof(json_extract(data, '$.tokens.cache.read')) = 'integer' \
          and typeof(json_extract(data, '$.tokens.output')) = 'integer' \
          order by time_created, id"
    )
}

/// Runs one prepared family statement for `sid` past its cursor.
fn filas_de(
    consulta: &mut rusqlite::Statement<'_>,
    sid: &str,
    desde: Option<i64>,
) -> Vec<FilaTipada> {
    let fila = |f: &rusqlite::Row<'_>| {
        Ok(FilaSql {
            id: entero_o_texto(f.get(0)?),
            creado: f.get(1)?,
            entrada: f.get(2)?,
            cache: f.get(3)?,
            salida: f.get(4)?,
            prov_nuevo: f.get(5)?,
            id_nuevo: f.get(6)?,
            prov_viejo: f.get(7)?,
            id_viejo: f.get(8)?,
        })
    };
    let filas: Vec<FilaSql> = match desde {
        Some(d) => consulta
            .query_map(rusqlite::params![sid, d], fila)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        None => consulta
            .query_map([sid], fila)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
    };
    filas.into_iter().map(fila_tipada).collect()
}

/// Assistant rows of one store family as typed fields: `desde_ms` skips rows
/// at or before that `time_created`, so a refresh only re-reads the boundary.
fn tabla_tipadas(
    base: &Connection,
    sid: &str,
    desde_ms: Option<i64>,
    tabla: &str,
    nueva: bool,
) -> Vec<FilaTipada> {
    let mut consulta = match base.prepare(&sql_tipadas(tabla, nueva, desde_ms.is_some())) {
        Ok(q) => q,
        Err(_) => return Vec::new(),
    };
    filas_de(&mut consulta, sid, desde_ms)
}

/// One decoded store row: the typed fields of one assistant message.
struct FilaSql {
    id: String,
    creado: i64,
    entrada: i64,
    cache: i64,
    salida: i64,
    prov_nuevo: Option<String>,
    id_nuevo: Option<String>,
    prov_viejo: Option<String>,
    id_viejo: Option<String>,
}

/// A decoded row with its winning model: the new shape first, then the old
/// one (same fallback as the JSON reader).
fn fila_tipada(f: FilaSql) -> FilaTipada {
    let par = |proveedor: Option<String>, mid: Option<String>| match (proveedor, mid) {
        (Some(p), Some(m)) if !p.is_empty() && !m.is_empty() => Some(format!("{p}/{m}")),
        _ => None,
    };
    FilaTipada {
        id: f.id,
        ms: f.creado,
        ts: (f.creado as f64) / 1000.0,
        modelo: par(f.prov_nuevo, f.id_nuevo).or_else(|| par(f.prov_viejo, f.id_viejo)),
        entrada: f.entrada,
        cache: f.cache,
        salida: f.salida,
    }
}

/// Message rows of `sid` from one open connection: the new `message` tables
/// win when they hold the session, otherwise the `session_message` mirror
/// answers (the same family rule as [`opencode_messages`]).
pub fn opencode_tipadas(base: &Connection, sid: &str, desde_ms: Option<i64>) -> Vec<FilaTipada> {
    if sid.is_empty() {
        return Vec::new();
    }
    let nuevas = tabla_tipadas(base, sid, desde_ms, "message", true);
    if !nuevas.is_empty() {
        // The new family may still name the model the old way; fall back
        // per row like the JSON reader does.
        return nuevas;
    }
    tabla_tipadas(base, sid, desde_ms, "session_message", false)
}

/// One read-only connection for every session of a refresh, with each
/// family statement prepared once and run per session past its own cursor:
/// the steady-state refresh prepares four statements and runs only indexed
/// probes, instead of two prepares per session. Sessions of an unknown
/// store read empty, never zero.
pub fn opencode_lote(
    db: &Path,
    peticiones: &[(String, Option<i64>)],
) -> HashMap<String, Vec<FilaTipada>> {
    let mut out: HashMap<String, Vec<FilaTipada>> = HashMap::with_capacity(peticiones.len());
    if peticiones.is_empty() || !db.is_file() {
        return out;
    }
    let Ok(base) = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return out;
    };
    // The new `message` tables win per session; whoever they miss falls back
    // to the `session_message` mirror (the same family rule as
    // [`opencode_tipadas`]).
    let mut nuevas_con = base.prepare(&sql_tipadas("message", true, true)).ok();
    let mut nuevas_sin = base.prepare(&sql_tipadas("message", true, false)).ok();
    let mut pendientes: Vec<(&String, Option<i64>)> = Vec::new();
    for (sid, desde) in peticiones {
        if sid.is_empty() {
            out.insert(sid.clone(), Vec::new());
            continue;
        }
        let consulta = if desde.is_some() {
            nuevas_con.as_mut()
        } else {
            nuevas_sin.as_mut()
        };
        let filas = consulta.map_or(Vec::new(), |c| filas_de(c, sid, *desde));
        if filas.is_empty() {
            pendientes.push((sid, *desde));
        } else {
            out.insert(sid.clone(), filas);
        }
    }
    if pendientes.is_empty() {
        return out;
    }
    let mut viejas_con = base
        .prepare(&sql_tipadas("session_message", false, true))
        .ok();
    let mut viejas_sin = base
        .prepare(&sql_tipadas("session_message", false, false))
        .ok();
    for (sid, desde) in pendientes {
        if sid.is_empty() {
            out.insert(sid.clone(), Vec::new());
            continue;
        }
        let consulta = if desde.is_some() {
            viejas_con.as_mut()
        } else {
            viejas_sin.as_mut()
        };
        let filas = consulta.map_or(Vec::new(), |c| filas_de(c, sid, desde));
        out.insert(sid.clone(), filas);
    }
    out
}

/// Why the opencode store at `db` cannot be read, or `None` when it reads
/// (or is simply absent: a missing file is the coverage-level blind, never
/// a per-row one). A present-but-garbage file fails the `sqlite_master`
/// probe, while a valid store — even an empty one — passes it.
pub(crate) fn unreadable_reason(db: &Path) -> Option<String> {
    if !db.is_file() {
        return None;
    }
    let base = match Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(base) => base,
        Err(e) => return Some(e.to_string()),
    };
    base.prepare("SELECT name FROM sqlite_master LIMIT 1")
        .err()
        .map(|e| e.to_string())
}

/// Write counter of the opencode store: SQLite bumps it on every committed
/// write transaction, so an unchanged counter means no session grew since
/// the last refresh and the per-session probes can be skipped (sessions
/// without a cursor are still read: a new session is itself a write, which
/// bumps the counter). `None` without a readable store (fail-open: the
/// caller reads everything, exactly like before).
#[must_use]
pub fn version_datos(db: &Path) -> Option<i64> {
    if !db.is_file() {
        return None;
    }
    let base = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    base.query_row("PRAGMA data_version", [], |f| f.get(0)).ok()
}

/// Exact `(input, cache, output)` of `sid` inside `[desde_ms, hasta_ms]` for
/// one window (m4 reads per-session totals, never the rows): one aggregate
/// query over the owning family, so only matching rows ever leave SQLite./// `None` without a single window row (blind, never zero).
pub fn suma_ventana(db: &Path, sid: &str, desde_ms: i64, hasta_ms: i64) -> Option<(i64, i64, i64)> {
    if sid.is_empty() || !db.is_file() {
        return None;
    }
    let Ok(base) = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return None;
    };
    let vive: bool = base
        .query_row(
            "select exists(select 1 from message where session_id = ?1)",
            [sid],
            |f| f.get(0),
        )
        .unwrap_or(false);
    let (tabla, rol) = if vive {
        ("message", " and json_extract(data, '$.role') = 'assistant'")
    } else {
        ("session_message", " and type = 'assistant'")
    };
    let sql = format!(
        "select sum(json_extract(data, '$.tokens.input')), \
          sum(json_extract(data, '$.tokens.cache.read')), \
          sum(json_extract(data, '$.tokens.output')) \
          from {tabla} where session_id = ?1{rol} \
          and time_created >= ?2 and time_created <= ?3 \
          and typeof(json_extract(data, '$.tokens.input')) = 'integer' \
          and typeof(json_extract(data, '$.tokens.cache.read')) = 'integer' \
          and typeof(json_extract(data, '$.tokens.output')) = 'integer'"
    );
    let (entrada, cache, salida): (Option<i64>, Option<i64>, Option<i64>) = base
        .query_row(&sql, rusqlite::params![sid, desde_ms, hasta_ms], |f| {
            Ok((f.get(0)?, f.get(1)?, f.get(2)?))
        })
        .ok()?;
    match (entrada, cache, salida) {
        (Some(e), Some(c), Some(s)) => Some((e, c, s)),
        _ => None,
    }
}

/// One decoded model candidate: the new shape first, then the old one.
type ModeloFila = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// Distinct model names of `sid` inside `[desde_ms, hasta_ms]` for one
/// window (m4 names tariff-less models, never anonymous blind counts): one
/// bounded `DISTINCT` query over the owning family, so only model strings
/// ever leave SQLite. Same family rule and trio predicate as
/// [`suma_ventana`], so names always match counted tokens; sessions with no
/// window row answer empty (model-less rows name nothing here).
pub fn modelos_ventana(db: &Path, sid: &str, desde_ms: i64, hasta_ms: i64) -> Vec<String> {
    if sid.is_empty() || !db.is_file() {
        return Vec::new();
    }
    let Ok(base) = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return Vec::new();
    };
    let vive: bool = base
        .query_row(
            "select exists(select 1 from message where session_id = ?1)",
            [sid],
            |f| f.get(0),
        )
        .unwrap_or(false);
    let (tabla, rol) = if vive {
        ("message", " and json_extract(data, '$.role') = 'assistant'")
    } else {
        ("session_message", " and type = 'assistant'")
    };
    let sql = format!(
        "select distinct \
          json_extract(data, '$.providerID'), json_extract(data, '$.modelID'), \
          json_extract(data, '$.model.providerID'), json_extract(data, '$.model.id') \
          from {tabla} where session_id = ?1{rol} \
          and time_created >= ?2 and time_created <= ?3 \
          and typeof(json_extract(data, '$.tokens.input')) = 'integer' \
          and typeof(json_extract(data, '$.tokens.cache.read')) = 'integer' \
          and typeof(json_extract(data, '$.tokens.output')) = 'integer'"
    );
    let mut consulta = match base.prepare(&sql) {
        Ok(q) => q,
        Err(_) => return Vec::new(),
    };
    let filas: Vec<ModeloFila> = consulta
        .query_map(rusqlite::params![sid, desde_ms, hasta_ms], |f| {
            Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?))
        })
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default();
    // Same new-then-old fallback as the JSON reader: the first hit wins.
    let par = |proveedor: Option<String>, mid: Option<String>| match (proveedor, mid) {
        (Some(p), Some(m)) if !p.is_empty() && !m.is_empty() => Some(format!("{p}/{m}")),
        _ => None,
    };
    let mut vistos = BTreeSet::new();
    for (prov_nuevo, id_nuevo, prov_viejo, id_viejo) in filas {
        if let Some(modelo) = par(prov_nuevo, id_nuevo).or_else(|| par(prov_viejo, id_viejo)) {
            vistos.insert(modelo);
        }
    }
    vistos.into_iter().collect()
}

// ---------------------------------------------------------------------------
// Incremental claude tail without row retention (PANEL-TOTALES-DISCO): the
// offsets survive in the shared store, so a new process only parses the
// bytes appended since the last refresh. Rows go straight to the caller
// (straight into the day totals) instead of staying cached.

/// Read cursor of one `.jsonl` file in the shared disk format (paths are
/// relative to the projects root). Public so the panel runs one scan per
/// refresh and shares the new rows across projects instead of walking the
/// whole tree once per project.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CursorArchivo {
    len: u64,
    mtime: Option<(i64, u32)>,
    resto: String,
}

impl CursorArchivo {
    /// Bytes already scanned: the panel merges every project's cursor with
    /// the per-file minimum, so no store misses history.
    #[must_use]
    pub fn bytes_vistos(&self) -> u64 {
        self.len
    }
}

/// Parses only the bytes appended since the offsets in `archivos` and
/// answers the new assistant rows with a complete trio. A shrunk file
/// (rotation) or a same-size file with a new mtime (in-place rewrite) is
/// re-read from the start; the caller dedupes the boundary by id. Public so
/// the panel scans once per refresh and shares the rows across projects.
pub fn claude_nuevas(
    raiz: &Path,
    archivos: &mut HashMap<String, CursorArchivo>,
) -> Vec<MessageTokens> {
    let mut rutas: Vec<PathBuf> = Vec::new();
    let mut pila = vec![raiz.to_path_buf()];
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
    let mut nuevas = Vec::new();
    for ruta in rutas {
        let rel = ruta
            .strip_prefix(raiz)
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|_| ruta.to_string_lossy().into_owned());
        let (tamano, mt) = match std::fs::metadata(&ruta) {
            Ok(m) => (m.len(), mtime_of(&m)),
            Err(_) => continue,
        };
        let estado = archivos.entry(rel).or_default();
        if tamano == estado.len && (mt == estado.mtime || mt.is_none()) {
            continue;
        }
        if tamano <= estado.len {
            estado.len = 0;
            estado.resto.clear();
        }
        let mut nuevo = Vec::new();
        let leido = std::fs::File::open(&ruta)
            .and_then(|mut f| {
                f.seek(SeekFrom::Start(estado.len))?;
                f.read_to_end(&mut nuevo)
            })
            .unwrap_or(0);
        if leido == 0 && tamano != estado.len {
            if let Ok(texto) = std::fs::read(&ruta) {
                estado.len = 0;
                estado.resto.clear();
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
            if !(linea.contains("\"assistant\"") && linea.contains("input_tokens")) {
                continue;
            }
            if let Some(fila) = linea_claude(linea) {
                nuevas.push(fila);
            }
        }
        estado.resto = resto;
        estado.mtime = mt;
    }
    nuevas
}
