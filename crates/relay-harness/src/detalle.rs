//! Session detail from the opencode store (DEV-TOKENS, native).
//!
//! Ports `adapters/opencode/detalle_sesion.py`: turns, context, tokens and
//! tools of one session, read-only. Devs launched by `run` write the old
//! mirror (`session_v2` / `session_message`); interactive sessions write the
//! new tables (`session` / `message` / `part`). The family holding this sid's
//! turn messages wins; an unknown session is [`Desconocida`]. Freed-session
//! `.jsonl.gz` archives are not read (no `flate2` in the workspace): a freed
//! session reads as unknown, same as an unobserved store.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;

use crate::sesion::{Estado, ObservarSesion, Opencode};

/// Unknown session: neither table family knows this sid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("sesion no observada por el puerto: {0:?}")]
pub struct Desconocida(pub String);

/// Token totals from the session row (`_totales_fila`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Totales {
    pub entrada: Option<i64>,
    pub cache: Option<i64>,
    pub salida: Option<i64>,
    pub razonamiento: Option<i64>,
}

/// The least to classify a tool call without re-reading (`_detalle_tool`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetalleTool {
    /// `read` file (`filePath` new, `path` old mirror).
    pub archivo: Option<String>,
    /// `read` with no range (a single path key).
    pub sin_rango: bool,
    /// `bash`/`shell` command, cut to 200 chars (`""` when absent).
    pub comando: Option<String>,
}

/// One canonical tool event, new part or old mirror (`_herramienta_parte`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Herramienta {
    pub herramienta: String,
    pub bytes: u64,
    pub detalle: DetalleTool,
}

/// One assistant turn (`_turno_base` plus its tokens and tools).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Turno {
    pub k: usize,
    pub inicio_ms: Option<i64>,
    pub fin_ms: Option<i64>,
    pub contexto: Option<i64>,
    pub entrada: Option<i64>,
    pub cache: Option<i64>,
    pub salida: Option<i64>,
    pub razonamiento: Option<i64>,
    pub herramientas: Vec<Herramienta>,
}

/// Turns, compactions and row totals of one session (`_detalle`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detalle {
    pub turnos: Vec<Turno>,
    pub compactaciones: usize,
    pub totales: Option<Totales>,
}

/// int that is not a bool, or None (absent tokens are not zero).
fn entero(valor: Option<&Value>) -> Option<i64> {
    match valor {
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

type MensajeCrudo = (String, Option<i64>, Option<i64>, String);

/// The single context point: `total` when the version reports it, else the
/// v2 sum (`input` + `cache.read` + `cache.write`); partial versions are None.
#[must_use]
pub fn contexto_tokens(tok: &Value) -> Option<i64> {
    if !tok.is_object() {
        return None;
    }
    if let Some(total) = entero(tok.get("total")) {
        return Some(total);
    }
    let cache = tok.get("cache")?;
    if !cache.is_object() {
        return None;
    }
    match (
        entero(tok.get("input")),
        entero(cache.get("read")),
        entero(cache.get("write")),
    ) {
        (Some(a), Some(b), Some(c)) => Some(a + b + c),
        _ => None,
    }
}

/// Bytes of a tool's output (what the model re-reads, never the prompt).
fn bytes_estado(state: &Value) -> u64 {
    let mut total = 0u64;
    if let Some(salida) = state.get("output").and_then(Value::as_str) {
        total += salida.len() as u64;
    }
    if let Some(contenido) = state.get("content").and_then(Value::as_array) {
        for c in contenido {
            if let Some(t) = c.get("text").and_then(Value::as_str) {
                total += t.len() as u64;
            }
        }
    }
    total
}

/// The least to classify without re-reading (`read` file/range, `bash` cmd).
fn detalle_tool(tool: &str, entrada: Option<&Value>) -> DetalleTool {
    let Some(m) = entrada.and_then(Value::as_object) else {
        return DetalleTool::default();
    };
    if tool == "read" {
        let sin_rango = m.len() == 1 && (m.contains_key("filePath") || m.contains_key("path"));
        let archivo = m
            .get("filePath")
            .or_else(|| m.get("path"))
            .and_then(Value::as_str)
            .map(str::to_string);
        return DetalleTool {
            archivo,
            sin_rango,
            comando: None,
        };
    }
    if tool == "bash" || tool == "shell" {
        let cmd = m.get("command").and_then(Value::as_str).unwrap_or_default();
        return DetalleTool {
            comando: Some(cmd.chars().take(200).collect()),
            ..DetalleTool::default()
        };
    }
    DetalleTool::default()
}

/// One canonical tool event from a new part or an old-mirror content item.
fn herramienta_parte(parte: &Value) -> Herramienta {
    let state = parte.get("state").filter(|v| v.is_object());
    let nulo = Value::Null;
    let nombre = parte
        .get("tool")
        .or_else(|| parte.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    Herramienta {
        herramienta: nombre.to_string(),
        bytes: bytes_estado(state.unwrap_or(&nulo)),
        detalle: detalle_tool(nombre, state.and_then(|s| s.get("input"))),
    }
}

fn valor(v: rusqlite::types::Value) -> Value {
    match v {
        rusqlite::types::Value::Null => Value::Null,
        rusqlite::types::Value::Integer(n) => Value::from(n),
        rusqlite::types::Value::Real(f) => Value::from(f),
        rusqlite::types::Value::Text(s) => Value::String(s),
        rusqlite::types::Value::Blob(_) => Value::Null,
    }
}

/// `session*` row as a column map, or None without table or row.
fn fila_mapa(db: &Connection, tabla: &str, sid: &str) -> Option<HashMap<String, Value>> {
    let mut st = db
        .prepare(&format!("select * from {tabla} where id = ?1"))
        .ok()?;
    let nombres: Vec<String> = (0..st.column_count())
        .map(|i| st.column_name(i).map(str::to_string).unwrap_or_default())
        .collect();
    let fila: Vec<rusqlite::types::Value> = st
        .query_row([sid], |f| {
            (0..nombres.len())
                .map(|i| f.get::<_, rusqlite::types::Value>(i))
                .collect::<rusqlite::Result<Vec<rusqlite::types::Value>>>()
        })
        .optional()
        .ok()??;
    Some(
        nombres
            .into_iter()
            .zip(fila.into_iter().map(valor))
            .collect(),
    )
}

/// Tokens from the session row, or None without one.
fn totales_fila(fila: Option<&HashMap<String, Value>>) -> Option<Totales> {
    let fila = fila?;
    Some(Totales {
        entrada: entero(fila.get("tokens_input")),
        cache: entero(fila.get("tokens_cache_read")),
        salida: entero(fila.get("tokens_output")),
        razonamiento: entero(fila.get("tokens_reasoning")),
    })
}

/// `(id, creado, actualizado, data)` ordered, or `[]` without the table.
fn mensajes(db: &Connection, tabla: &str, sid: &str) -> Vec<MensajeCrudo> {
    let Ok(mut st) = db.prepare(&format!(
        "select id, time_created, time_updated, data from {tabla} \
         where session_id = ?1 order by time_created, id"
    )) else {
        return Vec::new();
    };
    st.query_map([sid], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?)))
        .map(|filas| filas.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// `tool` parts by message id (the new tables only).
fn partes_por_mensaje(db: &Connection, sid: &str) -> HashMap<String, Vec<Value>> {
    let mut por: HashMap<String, Vec<Value>> = HashMap::new();
    let Ok(mut st) = db.prepare("select message_id, data from part where session_id = ?1") else {
        return por;
    };
    let filas: Vec<(String, String)> = st
        .query_map([sid], |f| Ok((f.get(0)?, f.get(1)?)))
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default();
    for (mid, data) in &filas {
        let Ok(d) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if d.get("type").and_then(Value::as_str) == Some("tool") {
            por.entry(mid.clone()).or_default().push(d);
        }
    }
    por
}

/// Turns with per-message tokens (new tables) plus the row totals.
fn detalle_nuevo(
    db: &Connection,
    sid: &str,
    fila: Option<&HashMap<String, Value>>,
    mensajes: &[MensajeCrudo],
) -> Detalle {
    let partes = partes_por_mensaje(db, sid);
    let nulo = Value::Null;
    let mut turnos = Vec::new();
    for (mid, creado, actualizado, data) in mensajes {
        let Ok(d) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if d.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let tok = d.get("tokens").unwrap_or(&nulo);
        let cache = tok.get("cache").unwrap_or(&nulo);
        let mut t = Turno {
            k: turnos.len() + 1,
            inicio_ms: *creado,
            fin_ms: *actualizado,
            contexto: contexto_tokens(tok),
            entrada: entero(tok.get("input")),
            cache: entero(cache.get("read")),
            salida: entero(tok.get("output")),
            razonamiento: entero(tok.get("reasoning")),
            herramientas: Vec::new(),
        };
        if let Some(ps) = partes.get(mid) {
            t.herramientas = ps.iter().map(herramienta_parte).collect();
        }
        turnos.push(t);
    }
    let mut compactaciones = 0;
    for (_, _, _, data) in mensajes {
        let Ok(d) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if d.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        if d.get("summary")
            .and_then(|s| s.get("title"))
            .and_then(Value::as_str)
            .is_some_and(|t| !t.is_empty())
        {
            compactaciones += 1;
        }
    }
    Detalle {
        turnos,
        compactaciones,
        totales: totales_fila(fila),
    }
}

/// Old mirror: turns and tools without per-turn tokens (None, not invented).
fn detalle_viejo(db: &Connection, sid: &str, fila: Option<&HashMap<String, Value>>) -> Detalle {
    let filas: Vec<(Option<i64>, Option<i64>, String)> = match db.prepare(
        "select time_created, time_updated, data from session_message \
         where session_id = ?1 and type = 'assistant' order by time_created, id",
    ) {
        Ok(mut st) => st
            .query_map([sid], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)))
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let mut turnos = Vec::new();
    for (creado, actualizado, data) in &filas {
        let Ok(datos) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        let Some(contenido) = datos.get("content").and_then(Value::as_array) else {
            continue;
        };
        let mut t = Turno {
            k: turnos.len() + 1,
            inicio_ms: *creado,
            fin_ms: *actualizado,
            ..Turno::default()
        };
        t.herramientas = contenido
            .iter()
            .filter(|p| p.get("type").and_then(Value::as_str) == Some("tool"))
            .map(herramienta_parte)
            .collect();
        turnos.push(t);
    }
    let compactaciones = db
        .query_row(
            "select count(*) from session_message where session_id = ?1 and type = 'compaction'",
            [sid],
            |f| f.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize;
    Detalle {
        turnos,
        compactaciones,
        totales: totales_fila(fila),
    }
}

impl Opencode {
    /// Turns, context, tokens and tools of `sid` (`_detalle`).
    ///
    /// # Errors
    /// [`Desconocida`] when neither table family knows the session.
    pub fn detalle(&self, sid: &str) -> Result<Detalle, Desconocida> {
        if !self.ruta().is_file() {
            return Err(Desconocida(sid.to_string()));
        }
        let db = Connection::open_with_flags(self.ruta(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| Desconocida(sid.to_string()))?;
        let nueva = fila_mapa(&db, "session", sid);
        let vieja = fila_mapa(&db, "session_v2", sid);
        if nueva.is_none() && vieja.is_none() {
            return Err(Desconocida(sid.to_string()));
        }
        let mensajes = mensajes(&db, "message", sid);
        Ok(if mensajes.is_empty() {
            detalle_viejo(&db, sid, vieja.as_ref())
        } else {
            detalle_nuevo(&db, sid, nueva.as_ref(), &mensajes)
        })
    }

    /// Tokens of the last assistant turn: one bounded query (`_contexto_db`).
    #[must_use]
    pub fn contexto(&self, sid: &str) -> Option<i64> {
        if !self.ruta().is_file() {
            return None;
        }
        let db = Connection::open_with_flags(self.ruta(), OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let data: String = db
            .query_row(
                "select data from message where session_id = ?1 \
                 and json_extract(data, '$.role') = 'assistant' \
                 order by time_created desc limit 1",
                [sid],
                |f| f.get(0),
            )
            .ok()?;
        let d: Value = serde_json::from_str(&data).ok()?;
        if !d.is_object() {
            return None;
        }
        contexto_tokens(d.get("tokens").unwrap_or(&Value::Null))
    }

    /// Token totals of `sid` for the PO/PM sampler, in a single port read
    /// (`token_samples._detalle_tokens`).
    ///
    /// `None` on unknown session, unreadable store or non-integer totals —
    /// never zeros. No model: the row carries none and the sampler takes it
    /// from the registry card, like the Python sampler did.
    #[must_use]
    pub fn totales_sesion(&self, sid: &str) -> Option<Value> {
        let totales = self.detalle(sid).ok()?.totales?;
        let (entrada, cache, salida) = (totales.entrada?, totales.cache?, totales.salida?);
        Some(serde_json::json!({"entrada": entrada, "cache": cache, "salida": salida}))
    }

    /// Rotation-gate state of `sid`, as `should_rotate` reads it.
    #[must_use]
    pub fn estado_cadena(&self, sid: &str) -> &'static str {
        match self.estado(sid) {
            Ok(Estado::Inactiva) => "inactiva",
            Ok(Estado::Ocupada) => "ocupada",
            Ok(Estado::Muerta) => "muerta",
            Err(_) => "desconocida",
        }
    }

    /// Whether the port still observes `sid`.
    #[must_use]
    pub fn presente(&self, sid: &str) -> bool {
        self.detalle(sid).is_ok()
    }

    /// Renews the PM session over the cache cap through this port's own
    /// wake CLI (`adapters/opencode/wake.py --pm --reemplazar`), like the
    /// Python port did: the sampler core never names adapters or harnesses.
    /// Returns the new session id, or `None` (fail-closed, 30 s cap).
    #[must_use]
    pub fn renovar_pm(&self, inbox: &Path, buzon: &str, sid: &str, repo: &str) -> Option<String> {
        let wake = adapters_wake()?;
        let mut hijo = std::process::Command::new("python3")
            .arg(wake)
            .arg("--pm")
            .arg(inbox)
            .arg(buzon)
            .arg("--repo")
            .arg(repo)
            .arg("--reemplazar")
            .arg(sid)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let fin = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            match hijo.try_wait().ok()? {
                Some(estado) if estado.success() => break,
                Some(_) => return None,
                None if std::time::Instant::now() >= fin => {
                    let _ = hijo.kill();
                    return None;
                }
                None => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
        let salida = hijo.wait_with_output().ok()?;
        if !salida.status.success() {
            return None;
        }
        String::from_utf8_lossy(&salida.stdout)
            .split_whitespace()
            .last()
            .map(str::to_string)
    }
}

/// This port's wake CLI: `adapters/opencode/wake.py` above the running
/// binary's tree (dev worktree or installed skill); `None` without it.
fn adapters_wake() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut nivel = exe.parent()?.to_path_buf();
    for _ in 0..6 {
        let wake = nivel.join("adapters").join("opencode").join("wake.py");
        if wake.is_file() {
            return Some(wake);
        }
        if !nivel.pop() {
            return None;
        }
    }
    None
}
