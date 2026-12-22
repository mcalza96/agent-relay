//! Session observation: whether a dev session finished (`_idle` in Python).
//!
//! The nucleus asks one question before it integrates, closes or discards a
//! delivery: did the dev's session end? Each harness answers with [`Estado`];
//! the rule that turns the answer into "go on" or "stop" lives in
//! [`exigir_terminada`] and never names a harness.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use relay_core::entorno::Entorno;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

/// What the harness sees of one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    /// Gone, archived, or never registered by the harness.
    Muerta,
    /// Alive and waiting: its last turn ended.
    Inactiva,
    /// A turn is running right now.
    Ocupada,
}

/// Why a session could not be observed (the store is missing or unreadable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoObservada(pub String);

/// Reads session state from a harness store.
pub trait ObservarSesion {
    /// State of `sesion`, or why it cannot be observed.
    ///
    /// # Errors
    /// [`NoObservada`] when the store cannot answer (missing or broken).
    fn estado(&self, sesion: &str) -> Result<Estado, NoObservada>;
}

/// How long a read waits on opencode writing its own store.
const ESPERA_LECTURA: std::time::Duration = std::time::Duration::from_secs(5);

/// Read-only connection to the opencode store at `db`: the single opener of
/// that foreign base. It never writes nor creates the file, and waits
/// [`ESPERA_LECTURA`] on a busy writer instead of failing at once.
///
/// # Errors
/// The store is missing or unreadable.
pub fn abrir_lectura(db: impl AsRef<Path>) -> rusqlite::Result<Connection> {
    let base = Connection::open_with_flags(db.as_ref(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    base.busy_timeout(ESPERA_LECTURA)?;
    Ok(base)
}

/// opencode keeps its sessions in a SQLite file (`session_v2`).
#[derive(Debug, Clone)]
pub struct Opencode {
    db: PathBuf,
    /// Command lines of the live `opencode run` processes, when known: a dev
    /// session busy with no run carrying its title is not running (see
    /// [`Self::con_procesos`]).
    corridas: Option<Vec<String>>,
    /// Start (epoch ms) of the oldest live `opencode serve`, when known: a
    /// dev turn the wake resumed runs there, with no `opencode run` of its own.
    servicio_desde: Option<i64>,
    /// How to learn which sessions the service runs right now
    /// (`session.active`): asked only when a dev turn's reading depends on
    /// it (see [`Self::con_activas`]).
    activas: Activas,
}

/// Source of the service's running sessions for the orphaned-dev rule.
#[derive(Debug, Clone)]
pub enum Activas {
    /// Not bound: the service rule keeps the stored busy reading.
    Desconocidas,
    /// Ask `<binario> api session.active` once per [`Opencode::estados`] pass.
    Consultar(String),
    /// A fixed answer (`None`: the service did not answer), for tests.
    Fijas(Option<Vec<String>>),
}

/// A turn that wrote nothing to the store for this long is not streaming:
/// only then may the service's list overrule the busy mark. A safety margin
/// against reading a live turn idle, not the decision itself.
const SIN_ESCRITURA_MS: i64 = 5 * 60 * 1000;

impl Opencode {
    /// Store at `db`.
    #[must_use]
    pub fn en(db: impl Into<PathBuf>) -> Self {
        Self {
            db: db.into(),
            corridas: None,
            servicio_desde: None,
            activas: Activas::Desconocidas,
        }
    }

    /// Path of the store.
    #[must_use]
    pub fn ruta(&self) -> &Path {
        &self.db
    }

    /// Store the running opencode uses: `$OPENCODE_DB`, else
    /// `~/.local/share/opencode/opencode.db`. `None` without a home.
    /// Reads one process snapshot for the live-run titles (see
    /// [`foto_viva`]); the panel computes that once per refresh and
    /// shares it instead.
    pub fn del_entorno(entorno: &dyn Entorno) -> Option<Self> {
        let db = Self::ruta_del_entorno(entorno)?;
        let foto = foto_viva();
        Some(
            Self::en(db)
                .con_procesos(foto.as_ref().map(|f| f.corridas.clone()))
                .con_servicio(foto.and_then(|f| f.servicio_desde_ms))
                .con_activas(Activas::Consultar(crate::lanzar_opencode::binario())),
        )
    }

    /// Store path without the live-run scan: state readers that never judge
    /// orphaned dev turns (receipt slots, totals) skip the snapshot.
    pub fn ruta_del_entorno(entorno: &dyn Entorno) -> Option<PathBuf> {
        if let Some(db) = entorno.var("OPENCODE_DB").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(db));
        }
        let casa = entorno.var("HOME").filter(|v| !v.is_empty())?;
        Some(Path::new(&casa).join(".local/share/opencode/opencode.db"))
    }

    /// Same store and service source, with the live-run snapshot re-read
    /// now ([`invalidar_corridas`] drops the cached one first): a reader
    /// built at watch start keeps that start's runs forever, so the CLI
    /// it ended still reads as running its dev turn. Readers that judge
    /// a turn after that ending ask for this fresh copy instead.
    #[must_use]
    pub fn con_foto_fresca(&self) -> Self {
        invalidar_corridas();
        let foto = foto_viva();
        Self::en(self.db.clone())
            .con_procesos(foto.as_ref().map(|f| f.corridas.clone()))
            .con_servicio(foto.as_ref().and_then(|f| f.servicio_desde_ms))
            .con_activas(self.activas.clone())
    }

    /// Bind the command lines of the live `opencode run` processes. Devs run
    /// as `opencode run --title "dev <ticket> [<request>]"`: a dev session
    /// still marked busy with no live run carrying its title lost its turn to
    /// a restart (the process died mid-turn and never wrote the idle), so it
    /// reads [`Estado::Inactiva`], not [`Estado::Ocupada`]. Other sessions
    /// (PMs in the service or a TUI) keep the stored reading.
    /// 2026-12-09: the 15:56 restart left PANEL-SOLO-GLOBAL busy forever,
    /// blocking its `--retry` and its `descartar`; the owner's TUIs older
    /// than the turn defeated a process-age rule (M-8220).
    #[must_use]
    pub fn con_procesos(mut self, corridas: Option<Vec<String>>) -> Self {
        self.corridas = corridas;
        self
    }

    /// Bind the start (epoch ms) of the oldest live `opencode serve`. The
    /// wake delivers into a dev session through the service, so a turn that
    /// began after the service started may run there with no `opencode run`
    /// carrying its title: it is not orphaned. A turn older than every live
    /// service lost it to a restart and still reads orphaned.
    /// 2026-12-17: FLUJO-FIRMA-AL-DRENADOR, resumed at 19:53 by the motor's
    /// push, committed at 20:08 and read «nadie lo está trabajando» at 20:16.
    #[must_use]
    pub fn con_servicio(mut self, desde_ms: Option<i64>) -> Self {
        self.servicio_desde = desde_ms;
        self
    }

    /// Bind the service's running-session list. A dev turn that began after
    /// the service started, with no `opencode run` of its own, runs in the
    /// service only if the service lists it: one it does not list, and that
    /// wrote nothing for [`SIN_ESCRITURA_MS`], lost its turn (an aborted
    /// tool, a service restart) and reads [`Estado::Inactiva`]. Without an
    /// answer the busy reading stays (fail-closed).
    /// 2026-12-21: ORIGEN-EN-LA-ESCRITURA's aborted `entregar` and the
    /// TUF-11 restart (#2288) left sessions busy for hours, blocking
    /// `detener`, `descartar --detener` and `cerrar`.
    #[must_use]
    pub fn con_activas(mut self, activas: Activas) -> Self {
        self.activas = activas;
        self
    }
}

impl Opencode {
    /// Is any live session whose title carries `[request]` running a turn?
    /// Devs are titled `dev <ticket> [<request id>]`, so the request finds
    /// its session without the receipt naming it.
    ///
    /// # Errors
    /// [`NoObservada`] when the store is missing or unreadable.
    pub fn pedido_ocupado(&self, pedido: &str) -> Result<bool, NoObservada> {
        if !self.db.is_file() {
            return Err(NoObservada(format!(
                "sin base de opencode en {}",
                self.db.display()
            )));
        }
        let db = abrir_lectura(&self.db)
            .map_err(|e| NoObservada(format!("sesion no observada por el puerto: {e}")))?;
        let _ = db.busy_timeout(std::time::Duration::from_secs(60));
        let patron = format!("%[{pedido}]%");
        db.query_row(
            "select count(*) from session_v2 where title like ?1 and time_archived is null \
             and coalesce(time_busy, 0) > coalesce(time_idle, 0)",
            [patron],
            |f| f.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .map_err(|e| NoObservada(format!("sesion no observada por el puerto: {e}")))
    }
}

/// A failed turn's `data` is parsed only under this cap (the queue tick log can grow unbounded).
const DATA_MAX_BYTES: usize = 256 * 1024;

impl Opencode {
    /// The error of the last idle turn of `sesion` when it ended without
    /// a delivery: `failed`, or `interrupted` (`Session interrupted: user`
    /// aborts the turn, and the store records the outcome as `interrupted`,
    /// never `failed` — a failed-only read keeps such a dev forever).
    ///
    /// Ports `adapters/opencode/lanzar.py::_is_session_failed`: no store,
    /// no idle turn, an oversized or unreadable `data`, or any other outcome
    /// all mean `None`. A `succeeded` turn delivered and stays out.
    #[must_use]
    pub fn ultimo_fallo(&self, sesion: &str) -> Option<String> {
        let data = self.ultimo_idle(sesion)?;
        let outcome = data.get("outcome").and_then(serde_json::Value::as_str);
        if !matches!(outcome, Some("failed") | Some("interrupted")) {
            return None;
        }
        // The failed idle is not the last word when a later turn is already
        // in flight: an interrupted turn that was resumed says nothing
        // about the session now. The state probe (same store, same orphan
        // rule as the quota) answers that; without it the old fail-closed
        // reading stays.
        if matches!(self.estado(sesion), Ok(Estado::Ocupada)) {
            return None;
        }
        let mensaje = match data.get("error") {
            Some(serde_json::Value::Object(e)) => e
                .get("message")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(otro) => Some(otro.to_string()),
        };
        Some(mensaje.filter(|m| !m.is_empty()).unwrap_or_else(|| {
            if outcome == Some("interrupted") {
                "session interrupted".to_string()
            } else {
                "unknown error".to_string()
            }
        }))
    }

    /// The dev's last assistant text in the store: the newest assistant
    /// message's text parts, or the newest text part when the message
    /// content is empty (current stores keep text in `session_part`).
    /// `None` when the store has no such text or cannot be read. The
    /// watcher names it in its one `[bloqueo]`; the caller truncates.
    #[must_use]
    pub fn ultimo_texto_asistente(&self, sesion: &str) -> Option<String> {
        if !self.db.is_file() {
            return None;
        }
        let db = abrir_lectura(&self.db).ok()?;
        let mensaje: Option<String> = db
            .query_row(
                "select data from session_message where session_id = ?1 and type = 'assistant' \
                 order by time_created desc limit 1",
                [sesion],
                |f| f.get(0),
            )
            .ok();
        if let Some(texto) = mensaje
            .as_deref()
            .and_then(|d| serde_json::from_str::<serde_json::Value>(d).ok())
            .and_then(|v| texto_asistente_de(&v))
            .filter(|t| !t.trim().is_empty())
        {
            return Some(texto);
        }
        let parte: String = db
            .query_row(
                "select p.data from session_part p \
                 join session_message m on m.id = p.message_id \
                 where p.session_id = ?1 and p.type = 'text' and m.type = 'assistant' \
                 order by p.time_created desc, p.ordinal desc limit 1",
                [sesion],
                |f| f.get(0),
            )
            .ok()?;
        serde_json::from_str::<serde_json::Value>(&parte)
            .ok()
            .and_then(|v| {
                v.get("text")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
            .filter(|t| !t.trim().is_empty())
    }

    /// Last store activity (epoch ms) of a session: the newest write in
    /// its messages or parts (`time_updated`, else `time_created`), from
    /// whichever table the store keeps. `None` when the store has no such
    /// write or cannot be read. The watcher reads a wake-resumed turn's
    /// progress here: in the shared service no CLI output file grows.
    #[must_use]
    pub fn ultima_actividad(&self, sesion: &str) -> Option<i64> {
        if !self.db.is_file() {
            return None;
        }
        let db = abrir_lectura(&self.db).ok()?;
        let mut mejor: Option<i64> = None;
        for (tabla, columna) in [
            ("session_message", "time_updated"),
            ("session_message", "time_created"),
            ("session_part", "time_updated"),
            ("session_part", "time_created"),
        ] {
            let consulta = format!("select max({columna}) from {tabla} where session_id = ?1");
            if let Ok(Some(valor)) =
                db.query_row(&consulta, [sesion], |f| f.get::<_, Option<i64>>(0))
            {
                mejor = Some(mejor.map_or(valor, |actual: i64| actual.max(valor)));
            }
        }
        mejor
    }

    /// Epoch ms of the session's newest tool use in the store: the newest
    /// `tool` part (`time_updated`, else `time_created`), from whichever
    /// column carries it. Messages (user, synthetic or assistant text)
    /// never count: after a wake the watcher restarts the stretch only
    /// when the dev used a tool after that wake. `None` when the store
    /// has no tool part or cannot be read.
    #[must_use]
    pub fn ultima_herramienta(&self, sesion: &str) -> Option<i64> {
        if !self.db.is_file() {
            return None;
        }
        let db = abrir_lectura(&self.db).ok()?;
        let mut mejor: Option<i64> = None;
        for columna in ["time_updated", "time_created"] {
            let consulta = format!(
                "select max({columna}) from session_part \
                 where session_id = ?1 and type = 'tool'"
            );
            if let Ok(Some(valor)) =
                db.query_row(&consulta, [sesion], |f| f.get::<_, Option<i64>>(0))
            {
                mejor = Some(mejor.map_or(valor, |actual: i64| actual.max(valor)));
            }
        }
        mejor
    }

    /// `ultimo_turno(sid).outcome` of the last idle turn (`succeeded`, ...).
    #[must_use]
    pub fn ultimo_resultado(&self, sesion: &str) -> Option<String> {
        self.ultimo_idle(sesion)?
            .get("outcome")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    }

    fn ultimo_idle(&self, sesion: &str) -> Option<serde_json::Value> {
        if !self.db.is_file() {
            return None;
        }
        let db = abrir_lectura(&self.db).ok()?;
        let texto: String = db
            .query_row(
                "select data from session_message where session_id = ?1 and type = 'idle' \
                 order by time_created desc limit 1",
                [sesion],
                |f| f.get(0),
            )
            .ok()?;
        if texto.len() > DATA_MAX_BYTES {
            return None;
        }
        serde_json::from_str(&texto).ok()
    }
}

impl Opencode {
    /// `(tool, start ms)` when the session's latest tool call is still
    /// running (`_tool_en_curso`); `None` otherwise or when unreadable.
    ///
    /// Current opencode stores tool calls in `session_part` and leaves the
    /// assistant message `content` empty, so the part is read first; the
    /// legacy `content` shape still counts for older stores.
    #[must_use]
    pub fn herramienta_en_curso(&self, sesion: &str) -> Option<(String, i64)> {
        let db = abrir_lectura(&self.db).ok()?;
        if let Some(en_curso) = parte_en_curso(&db, sesion) {
            return Some(en_curso);
        }
        let (creado, texto): (i64, String) = db
            .query_row(
                "select time_created, data from session_message where session_id = ?1 \
                 and type = 'assistant' order by time_created desc limit 1",
                [sesion],
                |f| Ok((f.get(0)?, f.get(1)?)),
            )
            .ok()?;
        let data: serde_json::Value = serde_json::from_str(&texto).ok()?;
        let ultimo = data.get("content")?.as_array()?.last()?;
        let estado = ultimo.get("state")?;
        if ultimo.get("type")?.as_str()? != "tool"
            || estado.get("status").and_then(serde_json::Value::as_str) != Some("running")
        {
            return None;
        }
        Some((nombre_de_herramienta(ultimo), creado))
    }
}

/// Assistant text of one stored message: its `text` field, else the
/// `text` parts of `content` (or of `message.content` in the legacy
/// transcript shape), joined in order.
fn texto_asistente_de(v: &serde_json::Value) -> Option<String> {
    if let Some(texto) = v.get("text").and_then(serde_json::Value::as_str) {
        return Some(texto.to_string());
    }
    let contenido = v.get("content").or_else(|| v.pointer("/message/content"))?;
    let textos: Vec<&str> = contenido
        .as_array()?
        .iter()
        .filter(|c| c.get("type").and_then(serde_json::Value::as_str) == Some("text"))
        .filter_map(|c| c.get("text").and_then(serde_json::Value::as_str))
        .collect();
    (!textos.is_empty()).then(|| textos.join("\n"))
}

/// The tool's name (`tool`, `name`, else the first 60 chars of its command).
fn nombre_de_herramienta(parte: &serde_json::Value) -> String {
    ["tool", "name"]
        .iter()
        .find_map(|k| parte.get(*k).and_then(serde_json::Value::as_str))
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .or_else(|| {
            parte
                .pointer("/state/input/command")
                .and_then(serde_json::Value::as_str)
                .map(|c| c.chars().take(60).collect())
        })
        .unwrap_or_else(|| "unknown".to_string())
}

/// The session's latest tool part (`session_part`, current opencode) when
/// it is still running. `None` without the table or a running last call.
fn parte_en_curso(db: &Connection, sesion: &str) -> Option<(String, i64)> {
    let (creado, texto): (i64, String) = db
        .query_row(
            "select time_created, data from session_part where session_id = ?1 \
             and type = 'tool' order by time_created desc, ordinal desc limit 1",
            [sesion],
            |f| Ok((f.get(0)?, f.get(1)?)),
        )
        .ok()?;
    let parte: serde_json::Value = serde_json::from_str(&texto).ok()?;
    (parte
        .pointer("/state/status")
        .and_then(serde_json::Value::as_str)
        == Some("running"))
    .then(|| (nombre_de_herramienta(&parte), creado))
}

/// Whether the session ran a shell command, read from `session_part`
/// (current opencode). `false` without the table.
fn hubo_shell_en_partes(db: &Connection, sesion: &str) -> bool {
    let Ok(mut q) =
        db.prepare("select data from session_part where session_id = ?1 and type = 'tool'")
    else {
        return false;
    };
    let datos: Vec<String> = match q.query_map([sesion], |f| f.get::<_, String>(0)) {
        Ok(filas) => filas.flatten().collect(),
        Err(_) => return false,
    };
    datos.iter().any(|d| {
        serde_json::from_str::<serde_json::Value>(d)
            .ok()
            .is_some_and(|p| es_shell(&p))
    })
}

/// A tool call with a non-empty command.
fn es_shell(parte: &serde_json::Value) -> bool {
    parte.get("type").and_then(serde_json::Value::as_str) == Some("tool")
        && parte
            .pointer("/state/input/command")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|x| !x.is_empty())
}

impl Opencode {
    /// Last activity (ms) of a session that never worked (`nacio_muerta` over
    /// `ultimo_turno`): no idle outcome, no running tool, no shell call.
    /// `None` when it worked or is unreadable (fail-closed: keeps blocking).
    #[must_use]
    pub fn sin_trabajo_desde(&self, sesion: &str) -> Option<i64> {
        if self.ultimo_resultado(sesion).is_some() || self.herramienta_en_curso(sesion).is_some() {
            return None;
        }
        let db = abrir_lectura(&self.db).ok()?;
        let mut q = db
            .prepare(
                "select data from session_message where session_id = ?1 and type = 'assistant'",
            )
            .ok()?;
        let datos: Vec<String> = q
            .query_map([sesion], |f| f.get(0))
            .ok()?
            .flatten()
            .collect();
        let shell = datos.iter().any(|d| {
            serde_json::from_str::<serde_json::Value>(d)
                .ok()
                .is_some_and(|v| {
                    v.get("content")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|c| c.iter().any(es_shell))
                })
        });
        if shell || hubo_shell_en_partes(&db, sesion) {
            return None;
        }
        ["time_updated", "time_created"].iter().find_map(|col| {
            db.query_row(
                &format!("select max({col}) from session_message where session_id = ?1"),
                [sesion],
                |f| f.get::<_, Option<i64>>(0),
            )
            .ok()
            .flatten()
        })
    }
}

impl Opencode {
    /// The session whose title is the request's (`_fallback_session_id`):
    /// `Ok(None)` without a store or a match, `Err` when two share it.
    ///
    /// # Errors
    /// More than one session carries `titulo`.
    pub fn sesion_por_titulo(&self, titulo: &str) -> Result<Option<String>, String> {
        if titulo.is_empty() || !self.db.is_file() {
            return Ok(None);
        }
        let Ok(db) = abrir_lectura(&self.db) else {
            return Ok(None);
        };
        let Ok(mut q) = db.prepare("select id from session_v2 where title = ?1") else {
            return Ok(None);
        };
        let ids: Vec<String> = q
            .query_map([titulo], |f| f.get(0))
            .map(|filas| filas.flatten().collect())
            .unwrap_or_default();
        if ids.len() > 1 {
            return Err(format!(
                "more than one session titled {titulo}; needs review"
            ));
        }
        Ok(ids.into_iter().next())
    }
}

/// `session.interrupt`: stops the running turn of `sesion`, through the one
/// opencode service seam ([`CliApi`][crate::harness_opencode::CliApi]).
///
/// # Errors
/// The service's (or CLI's) error when the call fails.
pub fn interrumpir_opencode(binario: &str, sesion: &str) -> Result<(), String> {
    use crate::harness_opencode::{ApiOpencode, CliApi};
    CliApi::nuevo(binario.into())
        .api("session.interrupt", Some(sesion), None, &[])
        .map(|_| ())
}

/// PIDs of the live `opencode run` processes whose own title is `marca`
/// (a dev's request id, or a reviewer's request id).
#[must_use]
pub fn pids_corrida(marca: &str) -> Vec<i32> {
    if marca.is_empty() {
        return Vec::new();
    }
    let Some(tabla) = relay_core::proceso::listar() else {
        return Vec::new();
    };
    tabla
        .iter()
        .filter(|p| es_corrida_de(&p.command_line(), marca))
        .filter_map(|p| i32::try_from(p.pid).ok())
        .collect()
}

/// Whether `linea` is the run of exactly `marca`: the relay titles every
/// launch `dev <ticket> [<id>]`, so the bracketed id is the run's own. A
/// substring test would read a reviewer `[REV-<pedido>--…]` as the dev's
/// `[<pedido>]` run (and a retry as its original lens), and a stop of one
/// would end the others.
fn es_corrida_de(linea: &str, marca: &str) -> bool {
    if marca.is_empty() || !es_corrida(linea) {
        return false;
    }
    let Some(titulo) = titulo_de(linea) else {
        // No title to read: the old substring rule is all there is.
        return linea.contains(marca);
    };
    match (titulo.find('['), titulo.find(']')) {
        (Some(ini), Some(fin)) if fin > ini => &titulo[ini + 1..fin] == marca,
        // A title without its bracketed id (older shapes): keep the
        // substring reading inside the title only.
        _ => titulo.contains(marca),
    }
}

/// The `--title` value of a run command line, cut at the next option.
fn titulo_de(linea: &str) -> Option<&str> {
    let resto = linea.split(" --title ").nth(1)?;
    Some(resto.split(" --").next().unwrap_or(resto))
}

/// Whether a command line is an `opencode run` launch (first token's
/// basename starts with `opencode`, then `run`, optionally preceded by the
/// global `--standalone` flag every dev launch now carries,
/// TMP-DEV-SE-ACUMULA). Tokenized on
/// whitespace like the `ps` reading it replaced: a launch whose argv[0]
/// itself carries the title (`exec -a 'opencode run --title …'`) still
/// reads as a run, exactly as the `ps` args column showed it.
fn es_corrida(linea: &str) -> bool {
    let mut partes = linea.split_whitespace();
    if !partes.next().is_some_and(|p| {
        p.rsplit('/')
            .next()
            .is_some_and(|n| n.starts_with("opencode"))
    }) {
        return false;
    }
    match partes.next() {
        Some("run") => true,
        Some("--standalone") => partes.next() == Some("run"),
        _ => false,
    }
}

/// Live children of `sesion`: `session_v2` rows whose `parent_id` is it and
/// are not archived (subagents). Empty when `sesion` is empty or the store
/// cannot answer (missing file, table or column: fail-closed).
#[must_use]
pub fn hijas(tienda: &Opencode, sesion: &str) -> Vec<String> {
    if sesion.is_empty() {
        return Vec::new();
    }
    let Ok(db) = abrir_lectura(tienda.ruta()) else {
        return Vec::new();
    };
    let Ok(mut q) =
        db.prepare("select id from session_v2 where parent_id = ?1 and time_archived is null")
    else {
        return Vec::new();
    };
    q.query_map([sesion], |f| f.get(0))
        .map(|filas| filas.flatten().collect())
        .unwrap_or_default()
}

/// `raiz` plus every live descendant (children, grandchildren, …), oldest
/// first, cycle-safe. An unreadable store answers just `raiz`.
#[must_use]
pub fn arbol_sesiones(tienda: &Opencode, raiz: &str) -> Vec<String> {
    let mut vistos = std::collections::HashSet::new();
    let mut cola = std::collections::VecDeque::from([raiz.to_string()]);
    vistos.insert(raiz.to_string());
    let mut fuera = vec![raiz.to_string()];
    while let Some(actual) = cola.pop_front() {
        for hija in hijas(tienda, &actual) {
            if vistos.insert(hija.clone()) {
                cola.push_back(hija.clone());
                fuera.push(hija);
            }
        }
    }
    fuera
}

/// Pause between a pass's interrupts and its verification, and between
/// retry passes: long enough for a delayed resumption (a child interrupt's
/// result landing on the waiting parent) to become visible to `ocupada`.
pub const PAUSA_ENTRE_PASADAS: std::time::Duration = std::time::Duration::from_millis(100);

/// Bounded retry passes inside [`detener_arbol`].
const PASADAS_MAXIMAS: usize = 3;

/// Interrupts `raiz` and every live descendant leaves-first, then verifies
/// none still runs a turn. `interrumpir` is the harness interrupt driver
/// ([`interrumpir_opencode`]); `ocupada` reads the harness (`true` while the
/// session still runs, e.g. [`Estado::Ocupada`] or the service active list).
///
/// One primitive for every `--detener`: service devs leave no `opencode run`
/// process of their own, so the receipt's session (not the process table) is
/// what stops them, children included. A failed interrupt is not fatal on
/// its own: what refuses is a session that still runs afterwards, named with
/// «repite» like the PID error the callers keep.
///
/// Order and passes (M-3759): each pass interrupts from the leaves to the
/// root (reverse of [`arbol_sesiones`]), so a parent is interrupted after
/// the child whose result would resume it. The primitive then sleeps
/// [`PAUSA_ENTRE_PASADAS`] and only then verifies, so a delayed resumption
/// lands inside the pass that caused it. While any session is still busy it
/// re-interrupts only those, leaves-first, up to `PASADAS_MAXIMAS` passes
/// with the pause between passes; only a session still busy after the last
/// pass refuses, with «repite».
///
/// # Errors
/// The sessions still running a turn after the last pass, when any.
pub fn detener_arbol(
    tienda: &Opencode,
    raiz: &str,
    interrumpir: &dyn Fn(&str) -> Result<(), String>,
    ocupada: &dyn Fn(&str) -> bool,
) -> Result<Vec<String>, String> {
    let objetivos = arbol_sesiones(tienda, raiz);
    let mut por_interrumpir: Vec<String> = objetivos.iter().rev().cloned().collect();
    let mut pasada = 0usize;
    loop {
        pasada += 1;
        for s in &por_interrumpir {
            let _ = interrumpir(s);
        }
        std::thread::sleep(PAUSA_ENTRE_PASADAS);
        let vivas: Vec<String> = por_interrumpir
            .iter()
            .filter(|s| ocupada(s))
            .cloned()
            .collect();
        if vivas.is_empty() {
            return Ok(objetivos);
        }
        if pasada >= PASADAS_MAXIMAS {
            return Err(format!(
                "no se pudo detener la sesión {raiz}: siguen {vivas:?}; repite"
            ));
        }
        por_interrumpir = vivas;
    }
}

/// Sessions the opencode service reports running right now (`session.active`,
/// the same call `wake --pm` reads): map keys or array items of `data`.
/// `None` when the service cannot answer (then the store is the only judge).
#[must_use]
pub fn activas_opencode(binario: &str) -> Option<Vec<String>> {
    use crate::harness_opencode::{ApiOpencode, CliApi};
    let datos = CliApi::nuevo(binario.into())
        .api("session.active", None, None, &[])
        .ok()?;
    let datos: Option<serde_json::Value> = datos.and_then(|d| serde_json::from_str(&d).ok());
    Some(match datos {
        Some(serde_json::Value::Object(m)) => m.keys().cloned().collect(),
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    })
}

/// Process-wide cache of the live-run snapshot: one read per
/// window at most, however many ports the pass builds, and a fresh read
/// right after a launch ([`invalidar_corridas`]).
static CACHE: std::sync::Mutex<Option<CorridasCache<Foto>>> = std::sync::Mutex::new(None);

/// One process snapshot: the live `opencode run` lines and the start of the
/// oldest live `opencode serve` (epoch ms), read from the same listing.
#[derive(Debug, Clone, Default)]
pub struct Foto {
    /// Command lines of the live `opencode run` processes.
    pub corridas: Vec<String>,
    /// Start of the oldest live `opencode serve`, if one runs.
    pub servicio_desde_ms: Option<i64>,
}

/// The shared process snapshot; its `corridas` are the command lines of the
/// live `opencode run` processes. `None` when the snapshot cannot be read
/// (then no busy session is judged orphaned). Public so the panel reads it
/// once per refresh and shares it across projects instead of reading one
/// snapshot per project.
///
/// The motor pass asks through [`Opencode::del_entorno`], once per port it
/// builds; the process-wide cache below turns those into a single read per
/// [`CORRIDAS_TTL`] window (MOTOR-PASADA-BARATA §4). A launch drops the
/// cached reading ([`invalidar_corridas`]) so the next pass counts the new
/// dev instead of waiting out the window.
pub fn foto_viva() -> Option<Foto> {
    let mut guardia = CACHE.lock().ok()?;
    let cache = guardia.get_or_insert_with(CorridasCache::nuevo);
    cache.vivas(&foto_de_listar)
}

/// Drop the cached snapshot: the next [`foto_viva`] reads
/// again. Call after launching a dev so the next pass counts it in the
/// machine quota instead of reusing a reading from before the launch.
pub fn invalidar_corridas() {
    if let Ok(mut guardia) = CACHE.lock() {
        *guardia = None;
    }
}

/// Freshness window of the shared snapshot: one read per window at
/// most, however many ports the pass builds.
pub const CORRIDAS_TTL: std::time::Duration = std::time::Duration::from_secs(60);

/// One read per window: the first `vivas` call reads, later calls in the
/// window share its lines. The runner is injected so tests count reads.
pub struct CorridasCache<T = Vec<String>> {
    ttl: std::time::Duration,
    cuando: Option<std::time::Instant>,
    lineas: Option<T>,
}

impl<T: Clone> CorridasCache<T> {
    /// Empty cache with the production window.
    pub fn nuevo() -> Self {
        CorridasCache {
            ttl: CORRIDAS_TTL,
            cuando: None,
            lineas: None,
        }
    }

    /// Live command lines, spawning at most once per window.
    pub fn vivas(&mut self, runner: &dyn Fn() -> Option<T>) -> Option<T> {
        if let (Some(cuando), Some(lineas)) = (self.cuando, self.lineas.clone()) {
            if cuando.elapsed() < self.ttl {
                return Some(lineas);
            }
        }
        let lineas = runner()?;
        self.cuando = Some(std::time::Instant::now());
        self.lineas = Some(lineas.clone());
        Some(lineas)
    }
}

fn foto_de_listar() -> Option<Foto> {
    let tabla = relay_core::proceso::listar()?;
    let mut foto = Foto::default();
    for p in &tabla {
        let linea = p.command_line();
        if es_corrida(&linea) {
            foto.corridas.push(linea);
        } else if es_servicio(&linea) {
            let desde = i64::try_from(p.start_time)
                .unwrap_or(i64::MAX)
                .saturating_mul(1000);
            foto.servicio_desde_ms = Some(foto.servicio_desde_ms.map_or(desde, |s| s.min(desde)));
        }
    }
    Some(foto)
}

/// Whether a command line is an `opencode serve` (first token's basename
/// starts with `opencode`, second token is `serve`): the service the wake
/// delivers through.
fn es_servicio(linea: &str) -> bool {
    let mut partes = linea.split_whitespace();
    partes.next().is_some_and(|p| {
        p.rsplit('/')
            .next()
            .is_some_and(|n| n.starts_with("opencode"))
    }) && partes.next() == Some("serve")
}

impl Opencode {
    /// A dev session (`dev …`) busy since `ocupada_ms` with no live
    /// `opencode run` carrying its title, and either no live service old
    /// enough to be running that turn or a service that does not list it
    /// (with no store write for [`SIN_ESCRITURA_MS`]). `activas` is the
    /// service's answer, asked lazily by the caller.
    fn sin_corrida(
        &self,
        id: &str,
        titulo: Option<&str>,
        ocupada_ms: i64,
        escrita: &dyn Fn(&str) -> Option<i64>,
        activas: &mut dyn FnMut() -> Option<Vec<String>>,
    ) -> bool {
        let (Some(corridas), Some(titulo)) = (&self.corridas, titulo) else {
            return false;
        };
        if !titulo.starts_with("dev ") || corridas.iter().any(|c| c.contains(titulo)) {
            return false;
        }
        if !self.servicio_desde.is_some_and(|s| s <= ocupada_ms) {
            return true;
        }
        let escrita_ms = escrita(id).unwrap_or(ocupada_ms).max(ocupada_ms);
        let quieta = relay_core::entorno::epoch_now_millis() - escrita_ms >= SIN_ESCRITURA_MS;
        quieta && activas().is_some_and(|a| !a.iter().any(|s| s == id))
    }
}

/// One `session_v2` row for the batched state probe: id plus the archive,
/// busy, idle and title columns behind [`Opencode::estados`].
type FilaEstado = (
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<String>,
);

impl ObservarSesion for Opencode {
    fn estado(&self, sesion: &str) -> Result<Estado, NoObservada> {
        self.estados(std::slice::from_ref(&sesion.to_string()))
            .remove(sesion)
            .ok_or_else(|| NoObservada(format!("sin base de opencode en {}", self.db.display())))
    }
}

impl Opencode {
    /// States of many sessions with one read-only connection and one query:
    /// the panel observes every registered session per refresh, and one
    /// connection per session (open + `session_v2` probe each) dominates the
    /// live budget. Missing store reads as an empty map (fail-closed
    /// downstream, like [`ObservarSesion::estado`]); unknown or archived
    /// sessions read [`Estado::Muerta`]. The orphaned-dev rule
    /// ([`Self::con_procesos`]) applies per row from the shared lines.
    pub fn estados(&self, sesiones: &[String]) -> HashMap<String, Estado> {
        let mut out: HashMap<String, Estado> = HashMap::with_capacity(sesiones.len());
        if sesiones.is_empty() || !self.db.is_file() {
            return out;
        }
        let Ok(db) = abrir_lectura(&self.db) else {
            return out;
        };
        let _ = db.busy_timeout(std::time::Duration::from_secs(60));
        let marcas = sesiones
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", i + 1))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "select id, time_archived, time_busy, time_idle, title from session_v2 where id in ({marcas})"
        );
        let Ok(mut consulta) = db.prepare(&sql) else {
            return out;
        };
        let filas: Vec<FilaEstado> = consulta
            .query_map(rusqlite::params_from_iter(sesiones.iter()), |f| {
                Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?, f.get(4)?))
            })
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default();
        // One `session.active` call per pass, only if a row needs it.
        let mut respuesta: Option<Option<Vec<String>>> = None;
        let mut activas = || {
            respuesta
                .get_or_insert_with(|| match &self.activas {
                    Activas::Desconocidas => None,
                    Activas::Consultar(binario) => activas_opencode(binario),
                    Activas::Fijas(lista) => lista.clone(),
                })
                .clone()
        };
        // Last store write of one session; a store without the column
        // (old fixtures) reads as the busy mark itself.
        let escrita = |id: &str| -> Option<i64> {
            db.query_row(
                "select time_updated from session_v2 where id = ?1",
                [id],
                |f| f.get::<_, Option<i64>>(0),
            )
            .ok()
            .flatten()
        };
        for (id, archivado, ocupada, libre, titulo) in filas {
            let estado = match (archivado, ocupada, libre) {
                (Some(_), _, _) => Estado::Muerta,
                (None, Some(b), l) if b > l.unwrap_or(0) => {
                    if self.sin_corrida(&id, titulo.as_deref(), b, &escrita, &mut activas) {
                        Estado::Inactiva
                    } else {
                        Estado::Ocupada
                    }
                }
                _ => Estado::Inactiva,
            };
            out.insert(id, estado);
        }
        for s in sesiones {
            out.entry(s.clone()).or_insert(Estado::Muerta);
        }
        out
    }
}

/// The `_idle` rule: `Ok` when the dev's session is over.
///
/// `entregado` means the receipt is delivered over the worktree's clean HEAD
/// (the work is done; only the report may still be written). `procesado`
/// means the reap already handled the session. A session the store cannot
/// see proves nothing unless one of those holds. A busy session always stops
/// the command: interrupting it needs the harness service, which the native
/// path does not drive yet, so the caller repeats once the turn ends.
///
/// # Errors
/// The message for the PM when the session may still be working.
pub fn exigir_terminada(
    puerto: &dyn ObservarSesion,
    sesion: &str,
    entregado: bool,
    procesado: bool,
) -> Result<(), String> {
    match puerto.estado(sesion) {
        Ok(Estado::Muerta | Estado::Inactiva) => Ok(()),
        Ok(Estado::Ocupada) => Err(if entregado {
            "la sesión del dev sigue ocupada tras entregar: repite cuando termine su turno".into()
        } else {
            "la sesión no está observada como terminada/idle".into()
        }),
        Err(_) if entregado || procesado => Ok(()),
        Err(NoObservada(motivo)) => Err(format!(
            "la sesión no está observada como terminada/idle ({motivo})"
        )),
    }
}

impl Opencode {
    /// The model `sesion` runs on, as `<provider>/<id>`; `None` when the
    /// store does not see the session or it records no model.
    #[must_use]
    pub fn modelo(&self, sesion: &str) -> Option<String> {
        let db = abrir_lectura(&self.db).ok()?;
        let _ = db.busy_timeout(std::time::Duration::from_secs(60));
        let crudo: Option<String> = db
            .query_row(
                "select model from session_v2 where id = ?1",
                [sesion],
                |f| f.get(0),
            )
            .optional()
            .ok()
            .flatten()?;
        let valor: serde_json::Value = serde_json::from_str(&crudo?).ok()?;
        let proveedor = valor.get("providerID")?.as_str()?;
        let id = valor.get("id")?.as_str()?;
        Some(format!("{proveedor}/{id}"))
    }
}

impl Opencode {
    /// The directory the store recorded for `sesion` (its worktree): the
    /// cwd its shell children run under. `None` when the row is unknown or
    /// records none.
    #[must_use]
    pub fn directorio(&self, sesion: &str) -> Option<PathBuf> {
        if sesion.is_empty() || !self.db.is_file() {
            return None;
        }
        let db = abrir_lectura(&self.db).ok()?;
        let dir: Option<String> = db
            .query_row(
                "select directory from session_v2 where id = ?1",
                [sesion],
                |f| f.get(0),
            )
            .ok()
            .flatten()?;
        dir.filter(|d| !d.is_empty()).map(PathBuf::from)
    }

    /// The one live session whose title carries `[pedido]` (the dev title
    /// the launcher writes). `Err` when the store cannot answer at all, so
    /// the caller fails closed instead of reading «no session» off a
    /// missing base.
    ///
    /// # Errors
    /// The store is missing or unreadable, or two live sessions share the
    /// title.
    pub fn sesion_por_pedido(&self, pedido: &str) -> Result<Option<String>, String> {
        if pedido.is_empty() {
            return Ok(None);
        }
        if !self.db.is_file() {
            return Err(format!("sin base de opencode en {}", self.db.display()));
        }
        let db = abrir_lectura(&self.db).map_err(|e| format!("sesion no observada: {e}"))?;
        let patron = format!("%[{pedido}]%");
        let ids: Vec<String> = db
            .prepare("select id from session_v2 where title like ?1 and time_archived is null")
            .and_then(|mut q| {
                q.query_map([patron], |f| f.get(0))
                    .map(|filas| filas.flatten().collect())
            })
            .map_err(|e| format!("sesion no observada: {e}"))?;
        if ids.len() > 1 {
            return Err(format!(
                "more than one session titled [{pedido}]; needs review"
            ));
        }
        Ok(ids.into_iter().next())
    }
}

/// Root pids of `tabla` whose cwd is `dir` or under it: the session's own
/// shell children (pty shells and their trees run with the worktree as
/// cwd). Excluded, always: our own ancestor chain (the stopper may itself
/// run from the worktree), zombies, pid 1, and the shared `opencode serve`
/// (killing it would cut every live session; a private standalone serve
/// does not match `es_servicio` and still dies with its dev). Pure over
/// one snapshot, so tests fabricate the table.
#[must_use]
pub fn raices_bajo(
    tabla: &[relay_core::proceso::ProcesoInfo],
    dir: &Path,
    propio: u32,
) -> Vec<i32> {
    let top = relay_core::fs::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
    // Our own chain and our own descendants (the stopper's curl and kin
    // run with its cwd, which may itself be the worktree). Only the
    // stopper's own descendants join the exclusion: an ancestor's other
    // children (a sibling dev shell under a shared parent) stay candidates.
    let mut fuera = relay_core::proceso::ancestros(tabla, propio);
    let mut propios = vec![propio];
    loop {
        let nuevos: Vec<u32> = tabla
            .iter()
            .filter(|p| propios.contains(&p.ppid) && !fuera.contains(&p.pid))
            .map(|p| p.pid)
            .collect();
        if nuevos.is_empty() {
            break;
        }
        fuera.extend(nuevos.iter().copied());
        propios.extend(nuevos);
    }
    let bajo = |cwd: &Path| cwd.starts_with(&top) || cwd.starts_with(dir);
    let suyos: Vec<&relay_core::proceso::ProcesoInfo> = tabla
        .iter()
        .filter(|p| {
            !p.zombie
                && p.pid > 1
                && !fuera.contains(&p.pid)
                && bajo(&p.cwd)
                && !es_servicio(&p.command_line())
        })
        .collect();
    let mut raices: Vec<i32> = suyos
        .iter()
        .filter(|p| !suyos.iter().any(|o| o.pid == p.ppid))
        .filter_map(|p| i32::try_from(p.pid).ok())
        .collect();
    raices.sort_unstable();
    raices
}

/// Live worktree children by cwd (`None` when the process table cannot be
/// read: the caller then cannot prove the shells are gone).
fn hijos_del_worktree(dir: &Path) -> Option<Vec<i32>> {
    let tabla = relay_core::proceso::listar()?;
    Some(raices_bajo(&tabla, dir, std::process::id()))
}

/// The stop passes of [`detener_opencode_con`]: kill, interrupt, verify,
/// repeat while anything refuses to be gone.
pub fn detener_opencode_con(
    tienda: &Opencode,
    raiz: &str,
    interrumpir: &dyn Fn(&str) -> Result<(), String>,
    activas: &dyn Fn() -> Option<Vec<String>>,
    hijos_vivos: &dyn Fn() -> Option<Vec<i32>>,
    matar: &dyn Fn(i32),
    corridas: &dyn Fn() -> Vec<i32>,
) -> Result<(), String> {
    let mut pendientes: Vec<String> = Vec::new();
    for _pasada in 0..PASADAS_MAXIMAS {
        // Shells first: a background shell that completes re-prompts the
        // session (the harness delivers its result as a new turn), so an
        // interrupt alone never holds. Killing the worktree children
        // before interrupting leaves nothing alive to wake it.
        if let Some(vivos) = hijos_vivos() {
            for pid in vivos {
                matar(pid);
            }
        }
        for pid in corridas() {
            matar(pid);
        }
        let _ = detener_arbol(tienda, raiz, interrumpir, &|s| {
            matches!(tienda.estado(s), Ok(Estado::Ocupada))
        });
        std::thread::sleep(PAUSA_ENTRE_PASADAS);
        pendientes = pendientes_de(tienda, raiz, activas, hijos_vivos, corridas);
        if pendientes.is_empty() {
            return Ok(());
        }
    }
    Err(format!(
        "no se pudo detener la sesión {raiz}: {}; repite",
        pendientes.join("; ")
    ))
}

/// What still refuses to read as stopped after a pass (empty = proven):
/// a tree session still busy or unobservable, one the service still lists
/// active, a worktree shell child still alive, or a `run` process still
/// carrying the mark. Unobservable is named, never read as gone.
fn pendientes_de(
    tienda: &Opencode,
    raiz: &str,
    activas: &dyn Fn() -> Option<Vec<String>>,
    hijos_vivos: &dyn Fn() -> Option<Vec<i32>>,
    corridas: &dyn Fn() -> Vec<i32>,
) -> Vec<String> {
    let objetivos = arbol_sesiones(tienda, raiz);
    let mut pendientes: Vec<String> = Vec::new();
    for s in &objetivos {
        match tienda.estado(s) {
            Ok(Estado::Ocupada) => pendientes.push(format!("sesión {s} ocupada")),
            Ok(Estado::Muerta | Estado::Inactiva) => {}
            Err(NoObservada(motivo)) => {
                pendientes.push(format!("sesión {s} no comprobable ({motivo})"));
            }
        }
    }
    // The service half, when it answers: service devs leave no `run`
    // process behind, so only the service sees them still turning. When it
    // cannot answer, the store check above is the judge (a dead service
    // runs no turn).
    if let Some(activas) = activas() {
        let vivas: Vec<&String> = objetivos.iter().filter(|s| activas.contains(*s)).collect();
        if !vivas.is_empty() {
            pendientes.push(format!("siguen activas {vivas:?}"));
        }
    }
    match hijos_vivos() {
        Some(vivos) if !vivos.is_empty() => {
            pendientes.push(format!("siguen hijos del worktree {vivos:?}"));
        }
        Some(_) => {}
        None => pendientes.push("hijos del worktree no comprobables".to_string()),
    }
    let vivas = corridas();
    if !vivas.is_empty() {
        pendientes.push(format!("siguen corridas {vivas:?}"));
    }
    pendientes
}

/// Stops the opencode session `sesion` (resolved by `marca`, the request
/// id, when empty) and its child sessions, the shell children running
/// under its worktree, and the `opencode run` processes marked `marca`.
/// The one stop primitive: `descartar --detener` and the motor's `Detener`
/// effect both call it. Idempotent: no session and no process is `Ok` —
/// but only proof says so: a store that cannot be read, a session that
/// cannot be observed or a process table that cannot answer all refuse
/// (fail-closed), so `detenido` in a receipt means the session was
/// checked idle or gone with its shells dead.
///
/// # Errors
/// What is still alive or unprovable after the attempt, with «repite»
/// when a retry can still work.
pub fn detener_sesion_opencode(sesion: &str, marca: &str) -> Result<(), String> {
    let binario = crate::lanzar_opencode::binario();
    let tienda = Opencode::del_entorno(&relay_core::entorno::Sistema);
    let raiz = if !sesion.is_empty() {
        sesion.to_string()
    } else {
        match (&tienda, marca) {
            (Some(t), m) if !m.is_empty() => t.sesion_por_pedido(m)?.unwrap_or_default(),
            _ => String::new(),
        }
    };
    if raiz.is_empty() {
        // No session names the request. Proof needs a readable store that
        // holds none (checked above) or, without one, nothing at all:
        // claim nothing unproven.
        let comprobable = tienda.as_ref().is_some_and(|t| t.db.is_file());
        matar_corridas(marca);
        let quedan = pids_corrida(marca);
        if !quedan.is_empty() {
            return Err(format!("siguen vivos {quedan:?}; repite"));
        }
        return if comprobable {
            Ok(())
        } else {
            Err(format!(
                "no se pudo comprobar la sesión del pedido {marca}: sin base de opencode legible"
            ))
        };
    }
    let Some(tienda) = tienda else {
        // Without a store there is no tree and no busy check: interrupt
        // and let the service list be the only judge, still fail-closed.
        let _ = interrumpir_opencode(&binario, &raiz);
        matar_corridas(marca);
        return match activas_opencode(&binario) {
            Some(activas) if !activas.contains(&raiz) && pids_corrida(marca).is_empty() => Ok(()),
            Some(_) => Err(format!("siguen {raiz:?}; repite")),
            None => Err(format!(
                "no se pudo comprobar la sesión {raiz}: sin base de opencode legible"
            )),
        };
    };
    let dir = tienda.directorio(&raiz);
    detener_opencode_con(
        &tienda,
        &raiz,
        &|s| interrumpir_opencode(&binario, s),
        &|| activas_opencode(&binario),
        &|| match &dir {
            Some(d) => hijos_del_worktree(d),
            // No directory recorded: nothing identifiable to kill; the
            // busy, active and run checks still judge the stop.
            None => Some(Vec::new()),
        },
        &|pid| {
            let _ = relay_core::proceso::terminar_arbol(pid);
        },
        &|| pids_corrida(marca),
    )
}

/// Kills each `opencode run` tree marked `marca` ([] when none).
fn matar_corridas(marca: &str) {
    for pid in pids_corrida(marca) {
        let _ = relay_core::proceso::terminar_arbol(pid);
    }
}

#[cfg(test)]
mod tests_corridas {
    #![allow(clippy::unwrap_used)]
    use super::{es_corrida, es_corrida_de, CorridasCache};
    use std::cell::Cell;

    /// TMP-DEV-SE-ACUMULA: every dev launch now carries the global
    /// `--standalone` between the binary and `run` (a private server, so
    /// the dev shell sees the launcher's env, TMPDIR in its worktree
    /// included). The corrida reading must still recognize those lines —
    /// `pids_corrida`, the stop primitive and the orphan rule all key on
    /// it — without loosening to other subcommands.
    #[test]
    fn una_corrida_standalone_sigue_leyendose_como_corrida() {
        assert!(es_corrida(
            "/home/x/.opencode/bin/opencode --standalone run --title dev T [P]"
        ));
        assert!(es_corrida("opencode run --title dev T [P]"));
        assert!(!es_corrida("opencode --standalone serve"));
        assert!(!es_corrida("opencode models"));
        assert!(!es_corrida("otra-cosa run --title dev T [P]"));
    }

    /// A lens alive without a verdict is not the dev's own run: stopping the
    /// dev must not end it, and stopping one lens must not end its retry.
    /// The titles are the ones the relay launches: `dev <ticket> [<pedido>]`
    /// and `revisor <lente> <head12> [<id REV>]`.
    #[test]
    fn a_live_lens_run_is_not_the_devs_own_run() {
        let pedido = "T-1--PM-x--20261201000000-1";
        let head12 = "0123456789ab";
        let lente = format!("REV-{pedido}--{head12}--comportamiento");
        let run =
            |titulo: &str| format!("opencode run --title {titulo} --format json --model m 'TO: x'");
        let dev = run(&format!("dev T-1 [{pedido}]"));
        let lens = run(&format!("revisor comportamiento {head12} [{lente}]"));
        let retry = run(&format!(
            "revisor comportamiento {head12} [{lente}--retry] (retry)"
        ));
        assert!(es_corrida_de(&dev, pedido), "{dev}");
        assert!(!es_corrida_de(&lens, pedido), "{lens}");
        assert!(!es_corrida_de(&retry, pedido), "{retry}");
        assert!(es_corrida_de(&lens, &lente), "{lens}");
        assert!(!es_corrida_de(&retry, &lente), "the retry is not its lens");
        assert!(es_corrida_de(&retry, &format!("{lente}--retry")));
        // `exec -a '<title>' sleep 60`: the title is not followed by an option.
        let exec_a = format!("{dev} sleep 60");
        assert!(es_corrida_de(&exec_a, pedido), "{exec_a}");
        assert!(!es_corrida_de(&format!("{lens} sleep 60"), pedido));
        assert!(!es_corrida_de("relay inbox sondeo", pedido));
        assert!(!es_corrida_de(&dev, ""));
    }

    #[test]
    fn una_ventana_hace_un_solo_listar() {
        let llamadas = Cell::new(0_u32);
        let runner = || {
            llamadas.set(llamadas.get() + 1);
            Some(vec!["opencode run --title [x]".to_string()])
        };
        let mut cache = CorridasCache::<Vec<String>>::nuevo();
        assert!(cache.vivas(&runner).is_some());
        assert!(cache.vivas(&runner).is_some());
        assert!(cache.vivas(&runner).is_some());
        assert_eq!(
            llamadas.get(),
            1,
            "tres lecturas en la ventana: un solo listar"
        );
    }

    #[test]
    fn ventana_vencida_vuelve_a_preguntar() {
        let llamadas = Cell::new(0_u32);
        let runner = || {
            llamadas.set(llamadas.get() + 1);
            Some(Vec::new())
        };
        // ttl en cero: la ventana vence al instante y cada lectura pregunta.
        let mut cache = CorridasCache::<Vec<String>> {
            ttl: std::time::Duration::ZERO,
            cuando: None,
            lineas: None,
        };
        assert!(cache.vivas(&runner).is_some());
        assert!(cache.vivas(&runner).is_some());
        assert_eq!(llamadas.get(), 2, "ttl cero: cada lectura pregunta");
    }
}
