//! `relay panel` (PANEL-SOLO-GLOBAL): the live global pulse, gathered and
//! drawn by the binary.
//!
//! The logs are tailed incrementally (only the bytes appended since the last
//! refresh are parsed), the state files are re-read only when their
//! signature changes, and the photo is derived and drawn in-process by
//! `relay-observe`. The panel draws only the global view: machine table,
//! projects and compact roles.
//!
//! Modes: one photo with `--una-vez` or without a TTY; one JSON line per
//! refresh with `--json`; `--refrescos N` stops after N refreshes.
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relay_harness::fuente_tokens::{opencode_messages, ClaudeReader};
use relay_harness::sesion::ObservarSesion;
use relay_observe::metricas::despliegue::{CacheTokens, LectorTokens, SesionRegistro};
use relay_observe::observar::tokens::{FilaMensaje, Puerto, Totales};
use relay_observe::panel::summary::{ahora_vivo, foto_maquina};
use relay_observe::panel::views::render_global;
use relay_observe::pulso::foto::foto;
use relay_observe::pulso::sellos::epocho;
use relay_observe::style::Mode;
use serde_json::{json, Map, Value};

const DEFAULT_EVERY_S: f64 = 2.0;
const MIN_EVERY_S: f64 = 1.0;
const TOP_EVERY_S: u64 = 30;
const TOP_ROWS: usize = 5;
const GIT_EVERY_S: u64 = 60;
/// How often one project re-lists `claude agents --json` (the claude port
/// read; the sample never blocks on it twice per refresh).
const CLAUDE_EVERY_S: u64 = 15;
const INFRA_WINDOW_S: f64 = 30.0 * 60.0;
const QUIET_LINE_MIN: f64 = 30.0;
const PULSE_CAP_FRACTION: f64 = 0.10;
const GATE_CONCURRENCY_DEFAULT: i64 = 2;
const DAY_S: f64 = 86_400.0;

/// One tailed log: only the sources the global view draws (session and
/// model counts from `metricas`). Token costs come from the harness stores
/// through the token readers below, never from a log tail. Gate results
/// are events in `eventos.db`, read per photo (see `gate_events`).
///
/// `keep` lists the only row fields the photo reads (`pulso::foto`):
/// everything else (tool histograms, raw failure dumps, Tariff tables, …)
/// is dropped at parse time so the tails retain a projection instead of
/// the whole log row. The global view is unchanged: the photo only ever
/// reads the kept fields.
#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    path: &'static str,
    /// Stamp field of the jsonl rows.
    stamp: &'static str,
    /// Keeps the month history (metricas feeds the month view).
    month: bool,
    /// Row fields the photo reads; any other field is dropped on parse.
    keep: &'static [&'static str],
}

/// Row fields of a gate event the photo reads (the old `gates` tail spec's
/// keep list, unchanged): everything else is dropped at read time.
const GATE_KEEP: &[&str] = &[
    "ticket",
    "id",
    "pr",
    "inicio",
    "etapa",
    "resultado",
    "sha",
    "tree",
    "modo",
    "fallos",
    "motivo",
    "superseded",
    "espera_s",
    "duracion_s",
];

const SOURCES: [Spec; 1] = [Spec {
    name: "metricas",
    path: ".sesiones/metricas.jsonl",
    stamp: "fin",
    month: true,
    keep: &[
        "rol",
        "buzon",
        "harness",
        "duracion_s",
        "gen_ai.request.model",
        "gen_ai.conversation.id",
        "gen_ai.usage.input_tokens",
        "gen_ai.usage.cache_read.input_tokens",
        "gen_ai.usage.output_tokens",
    ],
}];

/// Sources whose coverage the photo reports.
const COVERED: [&str; 2] = ["gates", "metricas"];

/// Gate events of the gestion at or after `floor`, as the old tail shaped
/// them: `[ts, kept-row]` pairs plus the coverage entry (`ausente` when no
/// event database exists, `desde` the oldest retained stamp, `rotas` 0 —
/// events are never broken lines). Rows without a stamp keep the tail's
/// `inicio + duracion_s` fallback.
fn gate_events(gestion: &Path, floor: f64) -> (Vec<Value>, Value) {
    let absent = relay_log::gate::connection_for(gestion).is_none();
    let mut pairs: Vec<Value> = Vec::new();
    let mut desde: Option<f64> = None;
    for row in relay_log::gate::rows_for(gestion) {
        let Value::Object(row) = row else { continue };
        let mut t = row.get("inicio").and_then(epocho);
        if t.is_none() {
            let start = row.get("inicio").and_then(epocho);
            let dur = row.get("duracion_s").and_then(Value::as_f64);
            if let (Some(s), Some(d)) = (start, dur) {
                t = Some(s + d);
            }
        }
        let Some(t) = t.filter(|t| *t >= floor) else {
            continue;
        };
        desde = Some(desde.map_or(t, |d: f64| d.min(t)));
        let mut kept = Map::with_capacity(GATE_KEEP.len() + 2);
        for k in GATE_KEEP {
            if let Some(v) = row.get(*k) {
                kept.insert((*k).to_string(), v.clone());
            }
        }
        kept.insert("t".into(), Value::from(t));
        kept.insert("fuente".into(), Value::from("gates"));
        pairs.push(json!([t, Value::Object(kept)]));
    }
    (
        pairs,
        json!({"ausente": absent, "desde": desde, "rotas": 0}),
    )
}

// ---------------------------------------------------------------- clock

/// The instants one refresh derives over (local midnight and month starts).
#[derive(Clone, Copy)]
struct Clock {
    now: f64,
    today: f64,
    hour_ago: f64,
    tz: f64,
    month: f64,
    prev_month: f64,
}

impl Clock {
    fn at(now: f64, tz: f64) -> Clock {
        let local = now + tz;
        let day = (local / DAY_S).floor() as i64;
        let today = day as f64 * DAY_S - tz;
        let (y, m, _) = relay_core::tiempo::civil_desde_dias(day);
        let m = i64::from(m);
        let month = relay_core::entorno::dias_desde_civil(y, m, 1) as f64 * DAY_S - tz;
        let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
        let prev_month = relay_core::entorno::dias_desde_civil(py, pm, 1) as f64 * DAY_S - tz;
        Clock {
            now,
            today,
            hour_ago: now - 3600.0,
            tz,
            month,
            prev_month,
        }
    }

    /// Oldest instant the windows read (one extra day for coverage).
    fn since(&self) -> f64 {
        self.hour_ago.min(self.today) - DAY_S
    }

    /// Oldest instant the month views read.
    fn history(&self) -> f64 {
        self.since().min(self.prev_month)
    }
}

// ---------------------------------------------------------------- logs

/// Epoch of a stamp text: the core parser owns the no-seconds mailbox
/// stamp and RFC 3339; a stamp with seconds (`... HH:MM:SS ±HHMM`) is
/// reshaped for the shared observer parser, which owns the rest.
fn epoca_de(text: &str) -> Option<f64> {
    relay_core::epoch_of(text).map(|s| s as f64).or_else(|| {
        let parts: Vec<&str> = text.split_whitespace().collect();
        match parts.as_slice() {
            [date, time, zone]
                if zone.len() == 5 && matches!(zone.as_bytes().first(), Some(b'+' | b'-')) =>
            {
                epocho(&Value::String(format!("{date}T{time}{zone}")))
            }
            _ => epocho(&Value::String(text.to_string())),
        }
    })
}

/// Event of one complete jsonl line: `(event, broken)`. The row is
/// projected to the spec fields the photo reads, so the tails retain the
/// working set instead of the whole log row.
fn parse_line(spec: &Spec, line: &str) -> (Option<(f64, Value)>, bool) {
    let Ok(Value::Object(row)) = serde_json::from_str::<Value>(line) else {
        return (None, true);
    };
    let mut t = row.get(spec.stamp).and_then(epocho);
    if t.is_none() {
        let start = row.get("inicio").and_then(epocho);
        let dur = row.get("duracion_s").and_then(Value::as_f64);
        if let (Some(s), Some(d)) = (start, dur) {
            t = Some(s + d);
        }
    }
    let mut kept = Map::with_capacity(spec.keep.len() + 2);
    for k in spec.keep {
        if let Some(v) = row.get(*k) {
            kept.insert((*k).to_string(), v.clone());
        }
    }
    kept.insert("t".into(), t.map_or(Value::Null, Value::from));
    kept.insert("fuente".into(), Value::from(spec.name));
    (t.map(|t| (t, Value::Object(kept))), false)
}

/// One log, tailed: only the bytes appended since the last read are parsed.
struct Tail {
    spec: Spec,
    path: PathBuf,
    pos: u64,
    carry: String,
    events: Vec<(f64, Value)>,
    broken: u64,
    absent: bool,
    /// The tail already reached the window (later broken lines count).
    pos_in_window: bool,
}

impl Tail {
    fn new(gestion: &Path, spec: Spec) -> Tail {
        Tail {
            spec,
            path: gestion.join(spec.path),
            pos: 0,
            carry: String::new(),
            events: Vec::new(),
            broken: 0,
            absent: true,
            pos_in_window: false,
        }
    }

    fn read(&mut self, floor: f64) {
        let Ok(mut file) = File::open(&self.path) else {
            self.absent = true;
            self.events.clear();
            self.pos = 0;
            self.carry.clear();
            return;
        };
        self.absent = false;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.pos {
            // Trimmed or rotated: read it again from the start.
            self.pos = 0;
            self.carry.clear();
            self.events.clear();
            self.broken = 0;
            self.pos_in_window = false;
        }
        if len > self.pos && file.seek(SeekFrom::Start(self.pos)).is_ok() {
            let mut bytes = Vec::with_capacity((len - self.pos) as usize);
            if file.take(len - self.pos).read_to_end(&mut bytes).is_ok() {
                self.pos += bytes.len() as u64;
                let mut text = std::mem::take(&mut self.carry);
                text.push_str(&String::from_utf8_lossy(&bytes));
                let complete = text.ends_with('\n');
                let mut lines: Vec<&str> = text.split('\n').collect();
                let rest = if complete {
                    ""
                } else {
                    lines.pop().unwrap_or("")
                };
                for line in lines {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let (event, broken) = parse_line(&self.spec, line);
                    // A broken line counts only inside the window: before
                    // the first stamp in it, the cursor never reads it.
                    if broken && (self.pos_in_window || !self.events.is_empty()) {
                        self.broken += 1;
                    }
                    if let Some(event) = event {
                        if event.0 >= floor {
                            self.events.push(event);
                            self.pos_in_window = true;
                        }
                    }
                }
                self.carry = rest.to_string();
            }
        }
        self.events.retain(|(t, _)| *t >= floor);
    }

    fn coverage(&self) -> Value {
        let since = self.events.iter().map(|(t, _)| *t).reduce(f64::min);
        json!({"ausente": self.absent, "desde": since, "rotas": self.broken})
    }
}

// ---------------------------------------------------------------- state

/// `(path, mtime, size)` of every state file the photo reads.
fn signature(gestion: &Path) -> Vec<(PathBuf, u128, u64)> {
    let mut out = Vec::new();
    let mut add = |dir: PathBuf, keep: &dyn Fn(&str) -> bool| {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let mut rows: Vec<(PathBuf, u128, u64)> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_str().is_some_and(keep))
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                let mtime = meta
                    .modified()
                    .ok()?
                    .duration_since(UNIX_EPOCH)
                    .ok()?
                    .as_nanos();
                Some((e.path(), mtime, meta.len()))
            })
            .collect();
        rows.sort();
        out.extend(rows);
    };
    let queue = gestion.join("inbox").join(".lanzar");
    add(queue, &|n: &str| {
        n.ends_with(".delivery") || n == "log" || n.ends_with(".json") || n.ends_with(".json.claim")
    });
    add(gestion.join(".sesiones"), &|n: &str| n == "gate-cola.jsonl");
    out
}

/// The slow-changing state, re-read only when its signature changes.
#[derive(Default)]
struct State {
    open: Value,
    requests: Value,
    gates_blind: bool,
    running: u64,
    live_devs: u64,
    waiting_prs: u64,
}

/// Whether an open receipt holds a dev slot: a `lanzado` one while its
/// session runs a turn (`ocupado`), an `en_gate` one only while a live
/// gate-queue row runs or waits for it. A green gate leaves the receipt
/// `en_gate` until it is signed, and that wait holds nothing; the launch
/// quota reads the same queue (`vida_lecturas::en_gate`).
fn holds_slot(gestion: &Path, d: &Value, ocupado: &dyn Fn(&str) -> bool) -> bool {
    let id = d.get("id").and_then(Value::as_str);
    match d.get("status").and_then(Value::as_str) {
        Some("en_gate") => relay_engine::vida_lecturas::en_gate(gestion, id, None),
        Some("lanzado") => ocupado(id.unwrap_or("")),
        _ => false,
    }
}

fn read_state(gestion: &Path) -> State {
    let inbox = gestion.join("inbox");
    let open = relay_engine::proyeccion::entregas_abiertas(&inbox);
    // A dev holds a slot while its gate runs or its session runs a turn
    // (the store finds it by the `[request id]` in its title); a store that
    // cannot answer counts it, fail closed.
    let store = relay_harness::sesion::Opencode::del_entorno(&relay_core::entorno::Sistema);
    let live_devs = open
        .iter()
        .filter(|e| {
            holds_slot(gestion, &e.datos, &|id| {
                store
                    .as_ref()
                    .is_none_or(|o| o.pedido_ocupado(id).unwrap_or(true))
            })
        })
        .count() as u64;
    let (requests, gates_blind) = match relay_gate::cola_io::leer(gestion) {
        Ok(rows) => (
            serde_json::to_value(rows).unwrap_or_else(|_| json!([])),
            false,
        ),
        Err(_) => (json!([]), true),
    };
    let running = requests
        .as_array()
        .map(|r| {
            r.iter()
                .filter(|p| p.get("estado").and_then(Value::as_str) == Some("corriendo"))
                .count() as u64
        })
        .unwrap_or(0);
    let waiting_prs = relay_request::recibos::leer_recibos(&inbox)
        .values()
        .filter(|d| {
            d.get("pr").is_some_and(Value::is_u64)
                && d.get("status").and_then(Value::as_str) == Some("delivered")
        })
        .count() as u64;
    State {
        open: json!(open
            .iter()
            .map(|e| json!([e.pid, e.ruta.to_string_lossy(), e.datos, e.pm, e.ticket]))
            .collect::<Vec<_>>()),
        requests,
        gates_blind,
        running,
        live_devs,
        waiting_prs,
    }
}

// ---------------------------------------------------------------- token source

/// The opencode token port: totals and message rows from the store,
/// read-only. A missing store reads blind (the panel then says so).
struct PuertoOpencode {
    tienda: Option<relay_harness::sesion::Opencode>,
}

impl Puerto for PuertoOpencode {
    fn totales(&self, sid: &str) -> Option<Totales> {
        let t = self.tienda.as_ref()?.totales_sesion(sid)?;
        Some(Totales {
            entrada: t.get("entrada").and_then(Value::as_i64)?,
            cache: t.get("cache").and_then(Value::as_i64)?,
            salida: t.get("salida").and_then(Value::as_i64)?,
        })
    }

    fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
        let Some(tienda) = self.tienda.as_ref() else {
            return Vec::new();
        };
        opencode_messages(tienda.ruta(), sid, desde_s.map(|s| (s * 1000.0) as i64))
            .into_iter()
            .map(|m| FilaMensaje {
                id: m.id,
                ts: m.ts,
                sesion: m.session,
                modelo: m.model,
                entrada: m.input,
                cache: m.cache,
                salida: m.output,
            })
            .collect()
    }

    fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
        false
    }
}

/// The claude token port: message rows from `~/.claude/projects`, through
/// the offset-incremental [`ClaudeReader`]. The reader caches parsed rows,
/// so a refresh only parses appended bytes.
struct PuertoClaude {
    lector: RefCell<ClaudeReader>,
}

impl Puerto for PuertoClaude {
    fn totales(&self, _sid: &str) -> Option<Totales> {
        None
    }

    fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
        self.lector
            .borrow_mut()
            .mensajes(&BTreeSet::from([sid.to_string()]))
            .into_iter()
            // Cursor-incremental like the opencode port: only rows at or
            // after the cursor are re-read (the `>=` boundary overlaps so
            // two messages sharing a second never lose one); the cache
            // dedupes by id downstream.
            .filter(|m| desde_s.is_none_or(|d| m.ts >= d))
            .map(|m| FilaMensaje {
                id: m.id,
                ts: m.ts,
                sesion: m.session,
                modelo: m.model,
                entrada: m.input,
                cache: m.cache,
                salida: m.output,
            })
            .collect()
    }

    fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
        false
    }
}

/// The harness of a binding, or opencode for the legacy blank cards.
fn harness_de(entrada: &Value) -> String {
    entrada
        .get("harness")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty())
        .unwrap_or("opencode")
        .to_string()
}

/// Every session the panel reads (TOKENS-FUENTE-UNICA): live mailbox
/// bindings first, then the sessions a rotation left behind (same mailbox,
/// old id, still history), then the event-store table (dev launches and
/// the legacy backfill). Deduped by `(session, role)`: one registry row
/// owns each message, so no twin can appear downstream.
fn registro_sesiones(gestion: &Path, po: &str) -> Vec<SesionRegistro> {
    let inbox = gestion.join("inbox");
    let mut fuera: Vec<SesionRegistro> = Vec::new();
    let mut vistos: BTreeSet<(String, String)> = BTreeSet::new();
    let mut push = |sesion: &str, rol: &str, buzon: Option<&str>, harness: &str| {
        if !sesion.is_empty() && vistos.insert((sesion.to_string(), rol.to_string())) {
            fuera.push(SesionRegistro {
                sesion: sesion.to_string(),
                rol: rol.to_string(),
                buzon: buzon.map(str::to_string),
                harness: if harness.is_empty() {
                    "opencode".to_string()
                } else {
                    harness.to_string()
                },
            });
        }
    };
    if let Ok(registros) = relay_harness::sesiones::load(&inbox) {
        let mut buzones: Vec<&String> = registros.keys().collect();
        buzones.sort();
        for buzon in buzones {
            let entrada = &registros[buzon];
            if relay_harness::sesiones::truthy(entrada.get("creating")) {
                continue;
            }
            let (Some(sid), rol) = (
                relay_harness::sesiones::entry_id(entrada),
                if buzon == po { "po" } else { "pm" },
            ) else {
                continue;
            };
            push(sid, rol, Some(buzon), &harness_de(entrada));
        }
    }
    if let Ok(texto) = std::fs::read_to_string(inbox.join(relay_harness::sesiones::EVENT_LOG)) {
        for linea in texto.lines() {
            let Ok(ev) = serde_json::from_str::<relay_harness::sesiones::SessionEvent>(linea)
            else {
                continue;
            };
            if let relay_harness::sesiones::SessionEvent::Rotated {
                buzon,
                previous,
                harness,
                ..
            } = ev
            {
                push(
                    &previous,
                    if buzon == po { "po" } else { "pm" },
                    Some(&buzon),
                    &harness,
                );
            }
        }
    }
    if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) {
        for fila in relay_log::consultas::sesiones_todas(Some(&base), gestion) {
            let (Some(sid), Some(rol)) = (
                fila.get("sesion").and_then(Value::as_str),
                fila.get("rol").and_then(Value::as_str),
            ) else {
                continue;
            };
            push(
                sid,
                rol,
                fila.get("buzon").and_then(Value::as_str),
                fila.get("harness").and_then(Value::as_str).unwrap_or(""),
            );
        }
    }
    fuera.sort_by(|a, b| {
        (a.buzon.clone().unwrap_or_default(), &a.rol, &a.sesion).cmp(&(
            b.buzon.clone().unwrap_or_default(),
            &b.rol,
            &b.sesion,
        ))
    });
    fuera
}

// ---------------------------------------------------------------- mailboxes

/// Per mailbox: its mtime and `(sent epoch, unread)` of each message.
type MailboxCache = HashMap<String, (SystemTime, Vec<(f64, bool)>)>;

/// Mailboxes with a registered session: (age of the oldest unread, idle).
fn mailbox_ages(
    gestion: &Path,
    clock: &Clock,
    stuck_min: f64,
    cache: &mut MailboxCache,
) -> (Value, Value) {
    let inbox = gestion.join("inbox");
    let registry: Value = std::fs::read_to_string(inbox.join(".pm-sessions.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let mut ages = Map::new();
    let mut idle = Map::new();
    let names = relay_notify::mailbox::mailboxes(&inbox).unwrap_or_default();
    for pm in names {
        let registered = match registry.get(&pm) {
            Some(Value::String(id)) => !id.is_empty(),
            Some(entry @ Value::Object(_)) => {
                !entry.get("creating").is_some_and(truthy)
                    && entry
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
            }
            _ => false,
        };
        if !registered {
            continue;
        }
        let Ok(mailbox) = relay_notify::mailbox::Mailbox::new(&inbox, &pm) else {
            continue;
        };
        let Some(mtime) = std::fs::metadata(mailbox.path())
            .and_then(|m| m.modified())
            .ok()
        else {
            continue;
        };
        let fresh = cache.get(&pm).is_some_and(|(m, _)| *m == mtime);
        if !fresh {
            let rows = mailbox
                .messages()
                .map(|msgs| {
                    msgs.iter()
                        .filter_map(|m| Some((epoca_de(&m.sent)?, m.unread())))
                        .collect()
                })
                .unwrap_or_default();
            cache.insert(pm.clone(), (mtime, rows));
        }
        let Some((_, rows)) = cache.get(&pm) else {
            continue;
        };
        let unread: Vec<f64> = rows
            .iter()
            .filter(|(_, u)| *u)
            .map(|(t, _)| (clock.now - t) / 60.0)
            .collect();
        if let Some(oldest) = unread.iter().copied().reduce(f64::max) {
            ages.insert(
                pm.clone(),
                json!({"antigua_min": oldest, "sin_leer": unread.len(),
                       "atasco_min": stuck_min, "antigua": oldest > stuck_min}),
            );
        }
        if let Some(newest) = rows.iter().map(|(t, _)| *t).reduce(f64::max) {
            idle.insert(pm, Value::from((clock.now - newest) / 60.0));
        }
    }
    (Value::Object(ages), Value::Object(idle))
}

// ---------------------------------------------------------------- one project

/// One project's gatherer: tailed logs plus cached state.
struct Pulse {
    name: String,
    gestion: PathBuf,
    repo: Option<PathBuf>,
    tails: Vec<Tail>,
    sig: Vec<(PathBuf, u128, u64)>,
    state: State,
    mailboxes: MailboxCache,
    git: Option<(Instant, Vec<String>)>,
    claude: Option<(Instant, Value)>,
    prices: Value,
    stuck_min: f64,
    gate_cap_s: f64,
    puerto_opencode: PuertoOpencode,
    puerto_claude: PuertoClaude,
    cache_opencode: CacheTokens,
    cache_claude: CacheTokens,
}

/// Provider tariffs for one project: its gestion config, then its repo,
/// then the first declared table in registry order. Tariffs are provider
/// prices with a documented source (see the `[precios]` comments), identical
/// across projects; a project without its own table reads the shared one
/// instead of staying blind. A project that declares any tariff keeps only
/// its own.
fn precios_para(gestion: &Path, repo: Option<&Path>, home: &Path) -> Value {
    let mut config = relay_engine::avisos_real::config_de(gestion);
    if config.precios.is_empty() {
        if let Some(r) = repo {
            config.precios = relay_engine::avisos_real::config_de(r).precios;
        }
    }
    if !config.precios.is_empty() {
        return serde_json::to_value(&config.precios).unwrap_or_else(|_| json!({}));
    }
    let base = std::env::var_os("AGENT_RELAY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".agent-relay"));
    let registro =
        relay_config::registro::leer_registro(&base.join("proyectos.toml")).unwrap_or_default();
    let mut repos: Vec<String> = registro.lista().iter().map(|e| e.repo.clone()).collect();
    repos.sort();
    repos.dedup();
    for r in repos {
        let tabla = relay_engine::avisos_real::config_de(Path::new(&r)).precios;
        if !tabla.is_empty() {
            return serde_json::to_value(&tabla).unwrap_or_else(|_| json!({}));
        }
    }
    json!({})
}

impl Pulse {
    fn new(name: String, gestion: PathBuf, repo: Option<PathBuf>, home: &Path) -> Pulse {
        let config = relay_engine::avisos_real::config_de(&gestion);
        let prices = precios_para(&gestion, repo.as_deref(), home);
        let tails = SOURCES.iter().map(|s| Tail::new(&gestion, *s)).collect();
        Pulse {
            name,
            gestion,
            repo,
            tails,
            sig: Vec::new(),
            state: State::default(),
            mailboxes: HashMap::new(),
            git: None,
            claude: None,
            prices,
            stuck_min: config.topes.dp_atasco_min,
            gate_cap_s: config.topes.gate_tope_s,
            puerto_opencode: PuertoOpencode {
                tienda: relay_harness::sesion::Opencode::del_entorno(&relay_core::entorno::Sistema),
            },
            puerto_claude: PuertoClaude {
                lector: RefCell::new(ClaudeReader::en(home.join(".claude/projects"))),
            },
            cache_opencode: CacheTokens::nuevo(),
            cache_claude: CacheTokens::nuevo(),
        }
    }

    fn events(&self, name: &str) -> &[(f64, Value)] {
        self.tails
            .iter()
            .find(|t| t.spec.name == name)
            .map_or(&[], |t| t.events.as_slice())
    }

    /// The `claude agents --json` list, cached. A missing binary or
    /// unparsable output is `Null`, which blinds any claude session
    /// (fail-closed).
    fn agentes_claude(&mut self) -> Value {
        let stale = self
            .claude
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(CLAUDE_EVERY_S));
        if stale {
            let lista = Command::new("claude")
                .args(["agents", "--json"])
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
                .unwrap_or(Value::Null);
            self.claude = Some((Instant::now(), lista));
        }
        self.claude
            .as_ref()
            .map(|(_, v)| v.clone())
            .unwrap_or(Value::Null)
    }

    fn git_log(&mut self) -> Option<Vec<String>> {
        let repo = self.repo.clone()?;
        let stale = self
            .git
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(GIT_EVERY_S));
        if stale {
            let out = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["log", "--first-parent", "--format=%ct%x09%s", "origin/main"])
                .stderr(Stdio::null())
                .output()
                .ok()?;
            let lines = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_string)
                .collect();
            self.git = Some((Instant::now(), lines));
        }
        self.git.as_ref().map(|(_, l)| l.clone())
    }

    /// Drains the logs and the state, then derives the native photo.
    fn photo(&mut self, clock: &Clock) -> Value {
        let since = clock.since();
        let history = clock.history();
        for tail in &mut self.tails {
            tail.read(if tail.spec.month { history } else { since });
        }
        let sig = signature(&self.gestion);
        if sig != self.sig {
            self.state = read_state(&self.gestion);
            self.sig = sig;
        }
        let (ages, idle) = mailbox_ages(&self.gestion, clock, self.stuck_min, &mut self.mailboxes);
        // PO/PM session state, sampled in Rust: the registry, the harness
        // ports and the mailboxes read above.
        let mins: HashMap<String, Vec<(f64, bool)>> = self
            .mailboxes
            .iter()
            .map(|(buzon, (_, filas))| (buzon.clone(), filas.clone()))
            .collect();
        let tienda = relay_harness::sesion::Opencode::del_entorno(&relay_core::entorno::Sistema);
        // The claude list is read once per refresh, not once per session.
        let agentes = self.agentes_claude();
        let observar = |harness: &str, sid: &str| -> Option<crate::panel_muestra::Estado> {
            let h = if harness.is_empty() {
                "opencode"
            } else {
                harness
            };
            match h {
                "opencode" => {
                    let tienda = tienda.as_ref()?;
                    match tienda.estado(sid) {
                        Ok(relay_harness::sesion::Estado::Ocupada) => {
                            Some(crate::panel_muestra::Estado::Trabajando)
                        }
                        Ok(relay_harness::sesion::Estado::Inactiva) => {
                            Some(crate::panel_muestra::Estado::Ocioso)
                        }
                        Ok(relay_harness::sesion::Estado::Muerta) => {
                            Some(crate::panel_muestra::Estado::Muerto)
                        }
                        Err(_) => None,
                    }
                }
                "claude" => crate::panel_muestra::estado_claude(sid, &agentes),
                _ => None,
            }
        };
        let muestra = crate::panel_muestra::muestra(
            &self.gestion,
            clock.now,
            &self.state.open,
            &mins,
            &observar,
        );

        // Single token source (TOKENS-FUENTE-UNICA): one reader per harness
        // behind its port, joined with the session registry. Every window
        // filters these same rows by time; the samples log is not read.
        let inbox = self.gestion.join("inbox");
        let po = relay_engine::avisos_real::buzon_de_rol(&inbox, "po")
            .unwrap_or_else(|| "PO".to_string());
        let registro = registro_sesiones(&self.gestion, &po);
        let (mut reg_open, mut reg_claude): (Vec<SesionRegistro>, Vec<SesionRegistro>) =
            (Vec::new(), Vec::new());
        for entrada in registro {
            if entrada.harness == "claude" {
                reg_claude.push(entrada);
            } else {
                reg_open.push(entrada);
            }
        }
        let lector_open = LectorTokens {
            harness: "opencode",
            puerto: &self.puerto_opencode,
        };
        let lector_claude = LectorTokens {
            harness: "claude",
            puerto: &self.puerto_claude,
        };
        let mut tokens = self.cache_opencode.refrescar(&lector_open, &reg_open);
        tokens.extend(self.cache_claude.refrescar(&lector_claude, &reg_claude));
        tokens.sort_by(|a, b| {
            let (ta, tb) = (
                a.get(0).and_then(Value::as_f64).unwrap_or(0.0),
                b.get(0).and_then(Value::as_f64).unwrap_or(0.0),
            );
            ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
        });
        let tienda_ok = self
            .puerto_opencode
            .tienda
            .as_ref()
            .is_some_and(|t| t.ruta().is_file());
        let claude_ok = self.puerto_claude.lector.borrow().raiz().is_dir();
        let tokens_ausente = !(tienda_ok || claude_ok);
        let tokens_desde = self
            .cache_opencode
            .desde_min()
            .into_iter()
            .chain(self.cache_claude.desde_min())
            .reduce(f64::min)
            .map_or(Value::Null, Value::from);
        let mut dev_metrics = Vec::new();
        for (t, ev) in self.events("metricas") {
            match ev.get("rol").and_then(Value::as_str) {
                Some(r) if r != "dev" => {}
                _ => {
                    let mut copy = ev.clone();
                    copy["modelo"] = ev
                        .get("gen_ai.request.model")
                        .cloned()
                        .unwrap_or(Value::Null);
                    dev_metrics.push(json!([t, copy]));
                }
            }
        }
        let mut coverage = Map::new();
        for t in self.tails.iter().filter(|t| COVERED.contains(&t.spec.name)) {
            coverage.insert(t.spec.name.to_string(), t.coverage());
        }
        coverage.insert(
            "tokens".to_string(),
            json!({"ausente": tokens_ausente, "desde": tokens_desde, "rotas": 0}),
        );
        let (gate_pairs, gate_coverage) = gate_events(&self.gestion, since);
        coverage.insert("gates".to_string(), gate_coverage);
        let mut payload = json!({
            "op": "foto",
            "ahora_ts": clock.now,
            "hoy_ts": clock.today,
            "un_hora_ts": clock.hour_ago,
            "tz_offset_s": clock.tz,
            "inicio_mes_ts": clock.month,
            "inicio_anterior_ts": clock.prev_month,
            "ventana_infra_s": INFRA_WINDOW_S,
            "atasco_min": self.stuck_min,
            "quiet_min": QUIET_LINE_MIN,
            "tope_s": self.gate_cap_s,
            "precios": self.prices,
            "gates": gate_pairs,
            "metricas_dev": dev_metrics,
            "tokens": tokens,
            "tokens_ausente": tokens_ausente,
            "tokens_desde": tokens_desde,
            "cobertura_fuentes": coverage,
            "abiertas": self.state.open,
            "pedidos": self.state.requests,
            "buzones_edad": ages,
            "lineas_edad": idle,
            "muestra": muestra,
            "devs_vivos": self.state.live_devs,
            "gates_ciego": self.state.gates_blind,
            "relojes": {
                "claves": ["vigia_intervalo_s", "barrido_intervalo_s", "kick_intervalo_s"],
                "tareas": {"vigia_intervalo_s": null, "barrido_intervalo_s": "sweep",
                           "kick_intervalo_s": "tick"},
                "periodos": {"vigia_intervalo_s": 60, "barrido_intervalo_s": 120,
                             "kick_intervalo_s": 300},
                "tope_fraccion": PULSE_CAP_FRACTION,
            },
        });
        if let Some(log) = self.git_log() {
            payload["git_log"] = json!(log);
        }
        let mut native = foto(&payload);
        native["tope"] = json!({"factor": crate::pulso_vistas::tope(&native)});
        native
    }
}

/// Frozen photo schema plus the clocks and reasons (`PanelMaquina` detail).
fn base_photo(native: &Value) -> Value {
    let mut f = json!({
        "esquema": native.get("esquema").cloned().unwrap_or(json!(1)),
        "t": native.get("t").cloned().unwrap_or(Value::Null),
        "ventanas": native.get("ventanas").cloned().unwrap_or(json!({})),
        "ahora": native.get("ahora").cloned().unwrap_or(json!({})),
        "cobertura": native.get("cobertura").cloned().unwrap_or(json!({})),
        "relojes": native.get("relojes").cloned().unwrap_or(json!([])),
    });
    if let Some(r) = native.get("razones").filter(|r| truthy(r)) {
        f["razones"] = r.clone();
    }
    f
}

/// A project photo with the live counts the single view paints: `devs`
/// and `suites` from this refresh, not the last `carga.jsonl` sample
/// (which counts devs by written state: 4 shown with 1 alive, 2026-12-09).
fn live_photo(mut foto: Value, devs: u64, running: u64) -> Value {
    foto["ahora"]["carga"] = ahora_vivo(
        &foto["ahora"]["carga"],
        &json!({}),
        Some(devs as f64),
        Some(running as f64),
    );
    foto
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::String(s) => !s.is_empty(),
        Value::Number(_) => true,
    }
}

fn factor(native: &Value) -> u64 {
    native["tope"]["factor"].as_u64().unwrap_or(1).max(1)
}

// ---------------------------------------------------------------- machine

fn run_text(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

fn load_avg() -> Option<(f64, f64, f64)> {
    let text = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .or_else(|| run_text("sysctl", &["-n", "vm.loadavg"]))?;
    let nums: Vec<f64> = text
        .split_whitespace()
        .filter_map(|t| t.trim_matches(|c| c == '{' || c == '}').parse().ok())
        .collect();
    (nums.len() >= 3).then(|| (nums[0], nums[1], nums[2]))
}

fn memory() -> Map<String, Value> {
    let mut m = Map::new();
    let mb = 1024.0 * 1024.0;
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        let get = |k: &str| {
            text.lines()
                .find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<f64>().ok())
        };
        if let (Some(t), Some(f)) = (get("MemTotal:"), get("MemFree:")) {
            m.insert("mem_total_mb".into(), json!(round1(t / 1024.0)));
            m.insert("mem_libre_mb".into(), json!(round1(f / 1024.0)));
            m.insert(
                "mem_recuperable_mb".into(),
                json!(round1(get("Inactive:").unwrap_or(0.0) / 1024.0)),
            );
        }
        return m;
    }
    let total =
        run_text("sysctl", &["-n", "hw.memsize"]).and_then(|t| t.trim().parse::<f64>().ok());
    let vm = run_text("vm_stat", &[]).unwrap_or_default();
    let page = vm
        .split("page size of ")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .and_then(|n| n.parse::<f64>().ok());
    let pages = |k: &str| {
        vm.lines()
            .find(|l| l.starts_with(&format!("Pages {k}:")))
            .and_then(|l| l.split(':').nth(1))
            .and_then(|v| v.trim().trim_end_matches('.').parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    if let (Some(total), Some(page)) = (total, page) {
        m.insert("mem_total_mb".into(), json!(round1(total / mb)));
        m.insert(
            "mem_libre_mb".into(),
            json!(round1(pages("free") * page / mb)),
        );
        m.insert(
            "mem_recuperable_mb".into(),
            json!(round1(
                (pages("inactive") + pages("occupied by compressor")) * page / mb
            )),
        );
    }
    m
}

fn top() -> Value {
    let Some(text) = run_text("ps", &["-axo", "pid,pcpu,rss,comm"]) else {
        return Value::Null;
    };
    let mut rows: Vec<(f64, Value)> = text
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            let pid: i64 = p.next()?.parse().ok()?;
            let cpu: f64 = p.next()?.parse().ok()?;
            let rss: f64 = p.next()?.parse().ok()?;
            let comm = p.next()?;
            let name = Path::new(comm).file_name()?.to_string_lossy().to_string();
            Some((
                cpu,
                json!({"pid": pid, "cpu": cpu, "rss_mb": round1(rss / 1024.0), "nombre": name}),
            ))
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    Value::Array(rows.into_iter().take(TOP_ROWS).map(|(_, v)| v).collect())
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// The machine now, measured by whoever shows it (`carga.maquina`).
struct Machine {
    top: Option<(Instant, Value)>,
}

impl Machine {
    fn measure(&mut self) -> Value {
        let stale = self
            .top
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(TOP_EVERY_S));
        if stale {
            self.top = Some((Instant::now(), top()));
        }
        let mut row = Map::new();
        row.insert("cubierto".into(), json!(true));
        row.insert("registro".into(), Value::Null);
        row.insert(
            "top".into(),
            self.top.as_ref().map_or(Value::Null, |(_, v)| v.clone()),
        );
        if let Some((a, b, c)) = load_avg() {
            row.insert("carga_1m".into(), json!(a));
            row.insert("carga_5m".into(), json!(b));
            row.insert("carga_15m".into(), json!(c));
            let n = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(0);
            row.insert("ncpu".into(), json!(n));
        }
        row.extend(memory());
        Value::Object(row)
    }
}

/// `[topes].gate_concurrencia` of `~/.agent-relay/config.toml`, or 2.
fn gate_concurrency(home: &Path) -> i64 {
    let Ok(text) = std::fs::read_to_string(home.join(".agent-relay").join("config.toml")) else {
        return GATE_CONCURRENCY_DEFAULT;
    };
    let mut in_caps = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_caps = l == "[topes]";
            continue;
        }
        if in_caps {
            if let Some(v) = l.strip_prefix("gate_concurrencia") {
                let v = v.trim_start().trim_start_matches('=').trim();
                let v = v.split('#').next().unwrap_or("").trim();
                if let Ok(n) = v.parse::<i64>() {
                    if n >= 1 {
                        return n;
                    }
                }
            }
        }
    }
    GATE_CONCURRENCY_DEFAULT
}

// ---------------------------------------------------------------- process cost

fn cpu_ms() -> f64 {
    nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_SELF)
        .map(|u| {
            let t = |tv: nix::sys::time::TimeVal| {
                tv.tv_sec() as f64 * 1000.0 + tv.tv_usec() as f64 / 1000.0
            };
            t(u.user_time()) + t(u.system_time())
        })
        .unwrap_or(0.0)
}

fn rss_mb() -> Value {
    nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_SELF)
        .map(|u| {
            let kb = if cfg!(target_os = "macos") {
                u.max_rss() as f64 / 1024.0
            } else {
                u.max_rss() as f64
            };
            json!(round1(kb / 1024.0))
        })
        .unwrap_or(Value::Null)
}

struct Cost {
    started: Instant,
    boot_ms: Option<f64>,
    n: u64,
}

impl Cost {
    fn record(&mut self, cpu_before: f64, every: f64) -> Value {
        self.n += 1;
        let boot = *self
            .boot_ms
            .get_or_insert_with(|| round1(self.started.elapsed().as_secs_f64() * 1000.0));
        json!({"cpu_ms": ((cpu_ms() - cpu_before) * 1000.0).round() / 1000.0, "bytes": 0,
               "refresco": self.n, "cada_s": every, "arranque_ms": boot, "rss_mb": rss_mb()})
    }
}

// ---------------------------------------------------------------- views

/// Every registered project plus the machine (`PanelMaquina`): the only
/// view. Per-project details stay local to the refresh; nothing is
/// retained between refreshes beyond the tails and the cached state.
struct Whole {
    pulses: Vec<Pulse>,
    machine: Machine,
    cost: Cost,
    every: f64,
    home: PathBuf,
    factor: u64,
}

impl Whole {
    fn refresh(&mut self, clock: &Clock) -> Value {
        let before = cpu_ms();
        let mut details = Vec::new();
        let mut factor_max = 1;
        for p in &mut self.pulses {
            let native = p.photo(clock);
            factor_max = factor_max.max(factor(&native));
            details.push(json!({
                "nombre": p.name,
                "gestion": p.gestion.to_string_lossy(),
                "foto": live_photo(base_photo(&native), p.state.live_devs, p.state.running),
                "tokens": native.get("tokens").cloned().unwrap_or(json!({})),
                "tope": factor(&native),
                "sesiones": native.get("sesiones").cloned().unwrap_or(Value::Null),
                "prs": p.state.waiting_prs,
            }));
        }
        self.factor = factor_max;
        let mut machine = self.machine.measure();
        let cap = json!(gate_concurrency(&self.home));
        let merged = foto_maquina(&details, &cap);
        machine["gates"] = merged["gates"].clone();
        let clocks = details
            .first()
            .map(|d| d["foto"]["relojes"].clone())
            .unwrap_or(json!([]));
        json!({
            "esquema": 1,
            "t": clock.now,
            "maquina": machine,
            "gates": merged["gates"],
            "relojes": clocks,
            "proyectos": merged["proyectos"],
            "roles": merged["roles"],
            "mes": merged["mes"],
            "lineas": merged["lineas"],
            "costo": self.cost.record(before, self.every),
        })
    }
}

// ---------------------------------------------------------------- terminal

fn tty() -> Option<File> {
    File::options().read(true).write(true).open("/dev/tty").ok()
}

fn stdout_is_tty() -> bool {
    // `test -t 1` answers for the stdout this process inherited.
    Command::new("test")
        .args(["-t", "1"])
        .stdout(Stdio::inherit())
        .status()
        .is_ok_and(|s| s.success())
}

fn width() -> usize {
    if let Some(t) = tty() {
        if let Ok(out) = Command::new("stty").arg("size").stdin(t).output() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(cols) = text.split_whitespace().nth(1).and_then(|c| c.parse().ok()) {
                return cols;
            }
        }
    }
    std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(120)
}

fn mode(is_tty: bool, json_mode: bool) -> Mode {
    let no_color = std::env::var("NO_COLOR").is_ok_and(|v| !v.trim().is_empty());
    let dumb = std::env::var("TERM").is_ok_and(|v| v == "dumb");
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default()
        .to_ascii_lowercase();
    Mode {
        color: is_tty && !no_color && !dumb && !json_mode,
        unicode: locale.is_empty() || locale.contains("utf"),
    }
}

// ---------------------------------------------------------------- entry

struct Args {
    every: f64,
    json: bool,
    once: bool,
    refreshes: u64,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        every: DEFAULT_EVERY_S,
        json: false,
        once: false,
        refreshes: 0,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--cada" => {
                a.every = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--cada needs seconds")?;
            }
            "--refrescos" => {
                a.refreshes = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--refrescos needs N")?;
            }
            "--json" => a.json = true,
            "--una-vez" => a.once = true,
            "-h" | "--help" => {
                return Err(
                    "usage: relay panel [--cada S] [--json] [--una-vez] [--refrescos N]".into(),
                )
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if a.every < MIN_EVERY_S {
        return Err("--cada must be >= 1 s".into());
    }
    Ok(a)
}

fn home() -> PathBuf {
    relay_core::entorno::casa().unwrap_or_default()
}

/// Registered projects (`~/.agent-relay/proyectos.toml`) as pulses.
fn projects(home: &Path) -> Vec<Pulse> {
    let base = std::env::var_os("AGENT_RELAY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".agent-relay"));
    let registry =
        relay_config::registro::leer_registro(&base.join("proyectos.toml")).unwrap_or_default();
    registry
        .lista()
        .into_iter()
        .filter(|e| Path::new(&e.gestion).is_dir())
        .map(|e| {
            let name = Path::new(if e.repo.is_empty() {
                &e.gestion
            } else {
                &e.repo
            })
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
            Pulse::new(
                name,
                PathBuf::from(&e.gestion),
                Some(PathBuf::from(&e.repo)),
                home,
            )
        })
        .collect()
}

pub fn run(args: &[String]) -> i32 {
    let a = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("panel: {e}");
            return 2;
        }
    };
    let is_tty = stdout_is_tty();
    // Local UTC offset from the core local stamp (`...±HH:MM`); `0.0`
    // when it carries no numeric offset.
    let tz = {
        let iso = relay_core::tiempo::ahora_iso();
        let t = iso.as_str();
        if t.len() >= 6 && t.as_bytes()[t.len() - 3] == b':' {
            let (sign, off) = match t.as_bytes()[t.len() - 6] {
                b'-' => (-1.0, &t[t.len() - 5..]),
                b'+' => (1.0, &t[t.len() - 5..]),
                _ => (1.0, ""),
            };
            let h: f64 = off.get(..2).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let m: f64 = off.get(3..).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            sign * (h * 3600.0 + m * 60.0)
        } else {
            0.0
        }
    };
    let home = home();
    let style = mode(is_tty, a.json);
    let limit = if a.refreshes > 0 {
        Some(a.refreshes)
    } else if a.once || !is_tty {
        Some(1)
    } else {
        None
    };
    // On a live TTY the global view redraws in place; anywhere else it
    // streams one view per refresh. There are no keys: Ctrl-C stops.
    let live = is_tty && !a.json && limit.is_none();
    let mut out = std::io::stdout();
    let mut done = 0u64;
    let mut view = Whole {
        pulses: projects(&home),
        machine: Machine { top: None },
        cost: Cost {
            started: Instant::now(),
            boot_ms: None,
            n: 0,
        },
        every: a.every,
        home: home.clone(),
        factor: 1,
    };
    loop {
        let clock = Clock::at(relay_core::entorno::epoch_now(), tz);
        let f = view.refresh(&clock);
        let text = if a.json {
            f.to_string()
        } else {
            render_global(&f, width(), Some(style), &f["gates"])
        };
        if live {
            let _ = writeln!(out, "\x1b[H\x1b[2J{text}");
        } else {
            let _ = writeln!(out, "{text}");
        }
        let _ = out.flush();
        done += 1;
        if limit.is_some_and(|l| done >= l) {
            return 0;
        }
        std::thread::sleep(Duration::from_secs_f64(a.every * view.factor as f64));
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_whole_view_paints_live_devs_not_the_last_sample() {
        let foto = json!({"ahora": {"carga": {"devs": 4, "suites": 2, "carga_1m": 5.6}}});
        let viva = super::live_photo(foto, 1, 0);
        assert_eq!(viva["ahora"]["carga"]["devs"], json!(1.0));
        assert_eq!(viva["ahora"]["carga"]["suites"], json!(0.0));
        assert_eq!(viva["ahora"]["carga"]["carga_1m"], json!(5.6));
    }

    use super::*;

    #[test]
    fn a_signed_wait_after_a_green_gate_holds_no_slot() {
        let dir = tempfile::tempdir().expect("tempdir");
        let en_gate = json!({"id": "T--PM-x--1", "status": "en_gate"});
        assert!(
            !holds_slot(dir.path(), &en_gate, &|_| true),
            "no live gate row: the receipt only waits for a signature"
        );
        let corre = json!({"id": "T--PM-x--2", "status": "lanzado"});
        assert!(holds_slot(dir.path(), &corre, &|_| true));
        assert!(!holds_slot(dir.path(), &corre, &|_| false));
        let entregado = json!({"id": "T--PM-x--3", "status": "entregado"});
        assert!(!holds_slot(dir.path(), &entregado, &|_| true));
    }

    #[test]
    fn clock_finds_local_midnight_and_month_starts() {
        let c = Clock::at(1_796_772_600.0, -3.0 * 3600.0);
        assert_eq!(c.today, 1_796_698_800.0); // 2026-12-08 00:00 -03:00
        assert_eq!(c.month, 1_796_094_000.0); // 2026-12-01 00:00 -03:00
        assert_eq!(c.prev_month, 1_793_502_000.0); // 2026-11-01 00:00 -03:00
    }

    #[test]
    fn tail_reads_only_appended_lines_and_restarts_when_trimmed() {
        // The generic tail behavior, over a metricas-shaped log (gate
        // events are read per photo by `gate_events`, covered in
        // relay-log's gate tests).
        let dir = tempfile::tempdir().expect("tempdir");
        let ses = dir.path().join(".sesiones");
        std::fs::create_dir_all(&ses).expect("mkdir");
        let path = ses.join("metricas.jsonl");
        std::fs::write(&path, "{\"inicio\": 100}\nnot json\n{\"inicio\": 200}").expect("write");
        let spec = Spec {
            name: "metricas",
            path: ".sesiones/metricas.jsonl",
            stamp: "inicio",
            month: false,
            keep: &["inicio"],
        };
        let mut tail = Tail::new(dir.path(), spec);
        tail.read(0.0);
        assert_eq!(tail.events.len(), 1, "the unterminated line waits");
        assert_eq!(tail.broken, 1);
        std::fs::write(
            &path,
            "{\"inicio\": 100}\nnot json\n{\"inicio\": 200}\n{\"inicio\": 300}\n",
        )
        .expect("append");
        tail.read(0.0);
        let ts: Vec<f64> = tail.events.iter().map(|(t, _)| *t).collect();
        assert_eq!(ts, vec![100.0, 200.0, 300.0]);
        assert_eq!(tail.events[2].1["fuente"], "metricas");
        std::fs::write(&path, "{\"inicio\": 400}\n").expect("trim");
        tail.read(150.0);
        let ts: Vec<f64> = tail.events.iter().map(|(t, _)| *t).collect();
        assert_eq!(ts, vec![400.0]);
    }

    #[test]
    fn local_stamps_with_offset_parse() {
        assert_eq!(epoca_de("2026-12-08 20:30 -0300"), Some(1_796_772_600.0));
        assert_eq!(epoca_de("2026-12-08 20:30:05 -0300"), Some(1_796_772_605.0));
    }

    /// The claude port honors the incremental cursor (TOKENS-FUENTE-UNICA):
    /// only rows at or after `desde_s` come back, so a refresh re-reads the
    /// boundary instead of the whole history; the cache dedupes by id.
    #[test]
    fn claude_port_passes_the_cursor() {
        let dir = tempfile::tempdir().expect("tempdir");
        let raiz = dir.path().join("projects");
        std::fs::create_dir_all(raiz.join("proj")).expect("mkdir");
        let fila = |uuid: &str, ts: &str| {
            format!(
                "{{\"type\":\"assistant\",\"uuid\":\"{uuid}\",\"sessionId\":\"ses-c\",\
                 \"timestamp\":\"{ts}\",\"message\":{{\"model\":\"m-c\",\
                 \"usage\":{{\"input_tokens\":1,\"cache_read_input_tokens\":0,\
                 \"output_tokens\":2}}}}}}\n"
            )
        };
        std::fs::write(
            raiz.join("proj").join("sesion.jsonl"),
            format!(
                "{}{}",
                fila("u1", "2026-12-05T10:10:27.000Z"),
                fila("u2", "2026-12-05T10:11:27.000Z")
            ),
        )
        .expect("write");
        let puerto = PuertoClaude {
            lector: RefCell::new(ClaudeReader::en(&raiz)),
        };
        assert_eq!(puerto.mensajes("ses-c", None).len(), 2);
        let t2 = puerto.mensajes("ses-c", None)[1].ts;
        // The boundary row overlaps (`>=`); past it nothing comes back.
        assert_eq!(puerto.mensajes("ses-c", Some(t2)).len(), 1);
        assert!(puerto.mensajes("ses-c", Some(t2 + 1.0)).is_empty());
    }

    #[test]
    fn registry_joins_live_rotated_and_table_sessions_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gestion = dir.path();
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).expect("mkdir");
        // Live bindings: PM and PO cards, plus a creating card (never a row).
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            r#"{"PM-a": {"id": "ses-pm", "harness": "opencode"},
                "PO": {"id": "ses-po", "harness": "claude"},
                "PM-nueva": {"id": "ses-x", "creating": true}}"#,
        )
        .expect("write");
        // A rotation left history behind under the old id.
        std::fs::write(
            inbox.join(".pm-sesiones.jsonl"),
            "{\"event\":\"Rotated\",\"buzon\":\"PM-a\",\"previous\":\"ses-vieja\",\
             \"next\":\"ses-pm\",\"harness\":\"opencode\",\"at\":\"t\"}\n",
        )
        .expect("write");
        // The event-store table carries the dev launch (mailbox-less).
        let db = inbox.join(".relay").join("eventos.db");
        std::fs::create_dir_all(db.parent().unwrap()).expect("mkdir");
        let base = relay_log::conectar(&db).expect("db");
        relay_log::sesiones::registrar(
            &base,
            "dev",
            "hash",
            None,
            "opencode",
            "ses-dev",
            "2026-11-30T10:00:00-03:00",
        )
        .expect("registrar");
        drop(base);
        let reg = registro_sesiones(gestion, "PO");
        let clave = |e: &SesionRegistro| {
            (
                e.sesion.clone(),
                e.rol.clone(),
                e.buzon.clone(),
                e.harness.clone(),
            )
        };
        let claves: Vec<_> = reg.iter().map(clave).collect();
        assert_eq!(
            claves,
            vec![
                (
                    "ses-dev".to_string(),
                    "dev".to_string(),
                    None,
                    "opencode".to_string()
                ),
                (
                    "ses-pm".to_string(),
                    "pm".to_string(),
                    Some("PM-a".to_string()),
                    "opencode".to_string()
                ),
                (
                    "ses-vieja".to_string(),
                    "pm".to_string(),
                    Some("PM-a".to_string()),
                    "opencode".to_string()
                ),
                (
                    "ses-po".to_string(),
                    "po".to_string(),
                    Some("PO".to_string()),
                    "claude".to_string()
                ),
            ],
            "{claves:?}"
        );
    }
}
