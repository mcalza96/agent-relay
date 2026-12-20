//! One token row per harness message (TOKENS-FUENTE-UNICA).
//!
//! The panel reads every window from these rows: opencode answers from
//! `session_message` in `opencode.db` (falling back to nothing when the
//! session lives in the new `message` tables, which the same query covers).
//! Rows name the same message; grouping and summing stay with the caller.
//!
//! Rows without a complete integer trio never count (never zero, never
//! estimated), exactly like the sampler treats unreadable totals.

#![forbid(unsafe_code)]

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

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
    let Ok(base) = crate::sesion::abrir_lectura(db) else {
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

/// Exact `(input, cache, output)` of `sid` inside `[desde_ms, hasta_ms]` for
/// one window (m4 reads per-session totals, never the rows): one aggregate
/// query over the owning family, so only matching rows ever leave SQLite./// `None` without a single window row (blind, never zero).
pub fn suma_ventana(db: &Path, sid: &str, desde_ms: i64, hasta_ms: i64) -> Option<(i64, i64, i64)> {
    if sid.is_empty() || !db.is_file() {
        return None;
    }
    let Ok(base) = crate::sesion::abrir_lectura(db) else {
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
    let Ok(base) = crate::sesion::abrir_lectura(db) else {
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

/// One assistant message of any harness for the daily usage rows
/// (METRICAS-TOKENS-CLAUDE): the four counters a provider bills, plus
/// whether a sub-agent (sidechain) spent them. Harness-agnostic: every
/// usage reader answers this same shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsageMessage {
    /// Epoch seconds of the message.
    pub ts: f64,
    /// Spent by a sub-agent, not by the main session.
    pub sidechain: bool,
    /// Uncached input tokens.
    pub input: i64,
    /// Output tokens.
    pub output: i64,
    /// Cache-read input tokens.
    pub cache_read: i64,
    /// Cache-creation (cache write) input tokens.
    pub cache_write: i64,
}

/// What one usage reader saw in a window: the counted messages, the files it
/// could not read (`<file>: <reason>`, never aborting) and the scope it read
/// (the project name only, never a user path).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageRead {
    /// Messages inside the window, deduplicated.
    pub messages: Vec<UsageMessage>,
    /// Unreadable sources as `<file name>: <reason>`.
    pub unread: Vec<String>,
    /// Scope read (project name), for the source column.
    pub scope: String,
}

/// Root of the Claude Code store: `CLAUDE_CONFIG_DIR` when set, else
/// `$HOME/.claude`.
#[must_use]
pub fn claude_root(entorno: &dyn relay_core::entorno::Entorno) -> Option<std::path::PathBuf> {
    if let Some(dir) = entorno.var("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Some(std::path::PathBuf::from(dir));
    }
    let home = entorno.var("HOME").filter(|v| !v.is_empty())?;
    Some(Path::new(&home).join(".claude"))
}

/// Folder name Claude Code gives a project: its path with every character
/// outside `[A-Za-z0-9]` turned into `-`.
#[must_use]
pub fn claude_project_folder(repo: &Path) -> String {
    repo.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Usage of the Claude Code transcripts of `repo` inside `[start_s, end_s]`,
/// read-only: every `*.jsonl` under `<root>/projects/<folder>/` (sub-agent
/// transcripts live in `<session>/subagents/`). Only `assistant` lines with
/// a complete `message.usage` count; one API message spans several lines
/// with the same usage, so rows dedupe by `message.id` (then `requestId`,
/// then `uuid`). Files last written before `start_s` are skipped unread.
/// A file that cannot be opened or read is reported in `unread`; it never
/// aborts the rest.
#[must_use]
pub fn claude_usage(root: &Path, repo: &Path, start_s: f64, end_s: f64) -> UsageRead {
    let mut read = UsageRead {
        scope: repo
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        ..UsageRead::default()
    };
    let dir = root.join("projects").join(claude_project_folder(repo));
    let mut files = Vec::new();
    collect_jsonl(&dir, &mut files);
    files.sort();
    let mut seen = BTreeSet::new();
    for file in files {
        let fresh = std::fs::metadata(&file)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_none_or(|d| d.as_secs_f64() >= start_s);
        if !fresh {
            continue;
        }
        let in_subagents = file
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "subagents");
        let name = file
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        if let Err(e) = read_claude_file(&file, in_subagents, start_s, end_s, &mut seen, &mut read)
        {
            read.unread.push(format!("{name}: {e}"));
        }
    }
    read
}

fn collect_jsonl(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_jsonl(&path, out);
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            out.push(path);
        }
    }
}

/// Only the keys the usage rows need; everything else is skipped unparsed.
#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    #[serde(rename = "isSidechain")]
    sidechain: Option<bool>,
    uuid: Option<String>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    message: Option<ClaudeMessage>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    id: Option<String>,
    usage: Option<ClaudeUsage>,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cache_read_input_tokens: Option<i64>,
    cache_creation_input_tokens: Option<i64>,
}

fn read_claude_file(
    file: &Path,
    in_subagents: bool,
    start_s: f64,
    end_s: f64,
    seen: &mut BTreeSet<String>,
    read: &mut UsageRead,
) -> std::io::Result<()> {
    use std::io::BufRead;
    let reader = std::io::BufReader::new(std::fs::File::open(file)?);
    for line in reader.lines() {
        let line = line?;
        // Cheap prefilter: most bytes are tool results in user lines.
        if !line.contains("\"usage\"") || !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(row) = serde_json::from_str::<ClaudeLine>(&line) else {
            continue;
        };
        if row.kind.as_deref() != Some("assistant") {
            continue;
        }
        let Some(ts) = row
            .timestamp
            .as_deref()
            .and_then(relay_core::tiempo::parsear_iso)
        else {
            continue;
        };
        if ts < start_s || ts > end_s {
            continue;
        }
        let Some(message) = row.message else {
            continue;
        };
        let Some(u) = message.usage else {
            continue;
        };
        let (Some(input), Some(output), Some(cache_read), Some(cache_write)) = (
            u.input_tokens,
            u.output_tokens,
            u.cache_read_input_tokens,
            u.cache_creation_input_tokens,
        ) else {
            continue;
        };
        let Some(key) = message.id.or(row.request_id).or(row.uuid) else {
            continue;
        };
        if !seen.insert(key) {
            continue;
        }
        read.messages.push(UsageMessage {
            ts,
            sidechain: in_subagents || row.sidechain == Some(true),
            input,
            output,
            cache_read,
            cache_write,
        });
    }
    Ok(())
}
