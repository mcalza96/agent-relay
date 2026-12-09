//! Session detail from the opencode store (DEV-TOKENS, native).
//!
//! Ports `adapters/opencode/detalle_sesion.py`: turns, context, tokens and
//! tools of one session, read-only. The table with this session's turns
//! wins; totals come from the session row, per-turn context exists only in
//! the new tables. A session in neither table is [`Error::Desconocida`].
//!
//! Out of scope on purpose: archived `.jsonl.gz` reads (need `flate2`,
//! absent from the workspace) and the archive translation (`_datos_archivo`,
//! whose `traducir` callback lives in the Python nucleus).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::Path;

/// What reading one session can report.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The session is in neither table (ports the `KeyError`).
    #[error("sesion no observada por el puerto: {0:?}")]
    Desconocida(String),
    /// The store cannot be read (missing file included).
    #[error("sesion no observada por el puerto: {detalle}")]
    Tienda { detalle: String },
}

/// Token totals from the session row (`None` without a row; absent tokens
/// are `None`, never zero).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Totales {
    pub entrada: Option<i64>,
    pub cache: Option<i64>,
    pub salida: Option<i64>,
    pub razonamiento: Option<i64>,
}

/// The minimum to classify a tool call: `read` carries its file and whether
/// it went in without a range; `bash`/`shell` carry the trimmed command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetalleTool {
    /// `filePath` (new) or `path` (old mirror) of a `read`.
    pub archivo: Option<String>,
    /// The `read` input was exactly one key (`filePath` or `path`).
    pub sin_rango: bool,
    /// The `bash`/`shell` command, trimmed to 200 chars.
    pub comando: Option<String>,
}

/// One tool event in canonical form, new part or old mirror alike.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Herramienta {
    /// `tool` (new) or `name` (old); `""` when neither names it.
    pub herramienta: String,
    /// Bytes of the tool output (what the model reads back).
    pub bytes: usize,
    /// The minimum to classify it.
    pub detalle: DetalleTool,
}

/// One assistant turn: context and per-turn tokens exist only in the new
/// tables (`None` in the old mirror, nothing invented).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Turno {
    /// 1-based position among this session's turns.
    pub k: usize,
    pub inicio_ms: Option<i64>,
    pub fin_ms: Option<i64>,
    /// `total`, or `input + cache.read + cache.write` in v2.
    pub contexto: Option<i64>,
    pub entrada: Option<i64>,
    pub cache: Option<i64>,
    pub salida: Option<i64>,
    pub razonamiento: Option<i64>,
    /// Tool events of the turn.
    pub herramientas: Vec<Herramienta>,
}

/// Turns, context, tokens and tools of one session (read-only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detalle {
    /// One entry per assistant message, in order.
    pub turnos: Vec<Turno>,
    /// Titled summaries (new) or `compaction` rows (old).
    pub compactaciones: usize,
    /// Token totals from the session row (`None` without one).
    pub totales: Option<Totales>,
}

/// An int that is not a bool, or `None` (absent tokens are not zero).
fn entero(valor: &serde_json::Value) -> Option<i64> {
    valor.as_i64().filter(|_| !valor.is_boolean())
}

/// The single context rule: `total` when the version gives it, else the
/// v2 sum (`input + cache.read + cache.write`, all three or nothing).
fn contexto_tokens(tok: &serde_json::Value) -> Option<i64> {
    let total = tok.get("total").and_then(entero);
    if total.is_some() {
        return total;
    }
    let cache = tok.get("cache")?;
    match [
        tok.get("input").and_then(entero),
        cache.get("read").and_then(entero),
        cache.get("write").and_then(entero),
    ] {
        [Some(a), Some(b), Some(c)] => Some(a + b + c),
        _ => None,
    }
}

/// Bytes of a tool output: `output` (str, new) plus `content` ([{text}],
/// old). Both are summed when both differ.
fn bytes_estado(state: &serde_json::Value) -> usize {
    let salida = state
        .get("output")
        .and_then(serde_json::Value::as_str)
        .map(str::len)
        .unwrap_or(0);
    let espejo = state
        .get("content")
        .and_then(serde_json::Value::as_array)
        .map(|contenido| {
            contenido
                .iter()
                .filter_map(|c| c.get("text").and_then(serde_json::Value::as_str))
                .map(str::len)
                .sum::<usize>()
        })
        .unwrap_or(0);
    salida + espejo
}

/// The minimum to classify a tool call without re-reading.
fn detalle_tool(tool: &str, entrada: Option<&serde_json::Value>) -> DetalleTool {
    let Some(objeto) = entrada.and_then(serde_json::Value::as_object) else {
        return DetalleTool::default();
    };
    if tool == "read" {
        return DetalleTool {
            archivo: objeto
                .get("filePath")
                .or_else(|| objeto.get("path"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            sin_rango: objeto.len() == 1
                && (objeto.contains_key("filePath") || objeto.contains_key("path")),
            comando: None,
        };
    }
    if tool == "bash" || tool == "shell" {
        return DetalleTool {
            comando: objeto
                .get("command")
                .and_then(serde_json::Value::as_str)
                .map(|c| c.chars().take(200).collect()),
            ..DetalleTool::default()
        };
    }
    DetalleTool::default()
}

/// One canonical tool event from a new or old part.
fn herramienta_parte(parte: &serde_json::Value) -> Herramienta {
    let estado = parte
        .get("state")
        .filter(|s| s.is_object())
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let nombre = parte
        .get("tool")
        .or_else(|| parte.get("name"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    Herramienta {
        bytes: bytes_estado(&estado),
        detalle: detalle_tool(&nombre, estado.get("input")),
        herramienta: nombre,
    }
}

fn turno_base(k: usize, inicio: Option<i64>, fin: Option<i64>) -> Turno {
    Turno {
        k,
        inicio_ms: inicio,
        fin_ms: fin,
        ..Turno::default()
    }
}

fn abrir(db: &Path) -> Result<rusqlite::Connection, Error> {
    rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(
        |e| Error::Tienda {
            detalle: e.to_string(),
        },
    )
}

/// Token totals from the session row, or `None` without row or table.
/// `select *` never fails on a missing column: absent tokens stay `None`
/// (mirrors `_totales_fila` over `_fila_sesion`).
fn totales(db: &rusqlite::Connection, tabla: &str, sid: &str) -> Option<Totales> {
    // `tabla` is always one of two literals from `detalle`, never input.
    let mut consulta = db
        .prepare(&format!("select * from {tabla} where id = ?1"))
        .ok()?;
    let nombres: Vec<String> = consulta.column_names().map(ToString::to_string).collect();
    let fila: Vec<rusqlite::types::Value> = consulta
        .query_row([sid], |f| {
            (0..nombres.len())
                .map(|i| f.get(i))
                .collect::<Result<Vec<_>, _>>()
        })
        .ok()?;
    let columna = |col: &str| {
        nombres
            .iter()
            .position(|n| n == col)
            .and_then(|i| match &fila[i] {
                rusqlite::types::Value::Integer(n) => Some(*n),
                _ => None,
            })
    };
    Some(Totales {
        entrada: columna("tokens_input"),
        cache: columna("tokens_cache_read"),
        salida: columna("tokens_output"),
        razonamiento: columna("tokens_reasoning"),
    })
}

/// `(id, created, updated, data)` in order, or `[]` without the table.
fn mensajes(
    db: &rusqlite::Connection,
    tabla: &str,
    sid: &str,
) -> Vec<(String, Option<i64>, Option<i64>, String)> {
    // `tabla` is always one of two literals from `detalle`, never input.
    let Ok(mut consulta) = db.prepare(&format!(
        "select id, time_created, time_updated, data from {tabla} \
         where session_id = ?1 order by time_created, id"
    )) else {
        return Vec::new();
    };
    consulta
        .query_map([sid], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?)))
        .map(|filas| filas.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// Turns with per-message tokens (new tables) plus the row totals.
fn detalle_nuevo(
    db: &rusqlite::Connection,
    sid: &str,
    totales: Option<Totales>,
    mensajes: &[(String, Option<i64>, Option<i64>, String)],
) -> Detalle {
    let mut por_mensaje: HashMap<String, Vec<serde_json::Value>> = HashMap::new();
    if let Ok(mut consulta) = db.prepare("select message_id, data from part where session_id = ?1")
    {
        let partes: Vec<(String, String)> = consulta
            .query_map([sid], |f| Ok((f.get(0)?, f.get(1)?)))
            .map(|filas| filas.filter_map(Result::ok).collect())
            .unwrap_or_default();
        for (mid, data) in &partes {
            if let Ok(d) = serde_json::from_str::<serde_json::Value>(data) {
                if d.get("type").and_then(serde_json::Value::as_str) == Some("tool") {
                    por_mensaje.entry(mid.clone()).or_default().push(d);
                }
            }
        }
    }
    let mut turnos = Vec::new();
    let mut compactaciones = 0;
    for (mid, creado, actualizado, data) in mensajes {
        let Ok(d) = serde_json::from_str::<serde_json::Value>(data) else {
            continue;
        };
        match d.get("role").and_then(serde_json::Value::as_str) {
            Some("assistant") => {
                let mut turno = turno_base(turnos.len() + 1, *creado, *actualizado);
                let nulo = serde_json::Value::Null;
                let tok = d.get("tokens").unwrap_or(&nulo);
                let cache = tok.get("cache").unwrap_or(&nulo);
                turno.contexto = tok.as_object().and_then(|_| contexto_tokens(tok));
                turno.entrada = tok.get("input").and_then(entero);
                turno.cache = cache.get("read").and_then(entero);
                turno.salida = tok.get("output").and_then(entero);
                turno.razonamiento = tok.get("reasoning").and_then(entero);
                turno.herramientas = por_mensaje
                    .get(mid)
                    .map(|partes| partes.iter().map(herramienta_parte).collect())
                    .unwrap_or_default();
                turnos.push(turno);
            }
            Some("user") => {
                let titulada = d
                    .get("summary")
                    .and_then(|s| s.get("title"))
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|t| !t.is_empty());
                compactaciones += usize::from(titulada);
            }
            _ => {}
        }
    }
    Detalle {
        turnos,
        compactaciones,
        totales,
    }
}

/// Old mirror: turns and tools without per-turn tokens (`None`).
fn detalle_viejo(db: &rusqlite::Connection, sid: &str, totales: Option<Totales>) -> Detalle {
    let mut turnos = Vec::new();
    if let Ok(mut consulta) = db.prepare(
        "select time_created, time_updated, data from session_message \
         where session_id = ?1 and type = 'assistant' order by time_created, id",
    ) {
        let filas: Vec<(Option<i64>, Option<i64>, String)> = consulta
            .query_map([sid], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)))
            .map(|filas| filas.filter_map(Result::ok).collect())
            .unwrap_or_default();
        for (creado, actualizado, data) in &filas {
            let Ok(datos) = serde_json::from_str::<serde_json::Value>(data) else {
                continue;
            };
            let Some(contenido) = datos.get("content").and_then(serde_json::Value::as_array) else {
                continue;
            };
            let mut turno = turno_base(turnos.len() + 1, *creado, *actualizado);
            turno.herramientas = contenido
                .iter()
                .filter(|p| p.get("type").and_then(serde_json::Value::as_str) == Some("tool"))
                .map(herramienta_parte)
                .collect();
            turnos.push(turno);
        }
    }
    let compactaciones: usize = db
        .query_row(
            "select count(*) from session_message where session_id = ?1 and type = 'compaction'",
            [sid],
            |f| f.get::<_, i64>(0),
        )
        .map(|n| n.max(0) as usize)
        .unwrap_or(0);
    Detalle {
        turnos,
        compactaciones,
        totales,
    }
}

/// Turns, context, tokens and tools of `sid` (read-only).
///
/// # Errors
/// [`Error::Desconocida`] when the session is in neither table;
/// [`Error::Tienda`] when the store cannot be read.
pub fn detalle(db: &Path, sid: &str) -> Result<Detalle, Error> {
    let conexion = abrir(db)?;
    let (nueva, vieja) = (
        totales(&conexion, "session", sid),
        totales(&conexion, "session_v2", sid),
    );
    if nueva.is_none() && vieja.is_none() {
        return Err(Error::Desconocida(sid.to_string()));
    }
    let mensajes = mensajes(&conexion, "message", sid);
    if mensajes.is_empty() {
        Ok(detalle_viejo(&conexion, sid, vieja))
    } else {
        Ok(detalle_nuevo(&conexion, sid, nueva, &mensajes))
    }
}

/// Tokens of the last assistant message: a single bounded query, never a
/// session scan (ports `_contexto_db`).
#[must_use]
pub fn contexto(db: &Path, sid: &str) -> Option<i64> {
    let conexion = abrir(db).ok()?;
    let fila: Option<String> = conexion
        .query_row(
            "select data from message where session_id = ?1 \
             and json_extract(data, '$.role') = 'assistant' \
             order by time_created desc limit 1",
            [sid],
            |f| f.get(0),
        )
        .ok()?;
    let datos: serde_json::Value = serde_json::from_str(&fila?).ok()?;
    datos
        .as_object()
        .and_then(|_| datos.get("tokens"))
        .and_then(contexto_tokens)
}
