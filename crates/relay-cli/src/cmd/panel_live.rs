//! `relay panel` (PANEL-SOLO-GLOBAL): the live global pulse, gathered and
//! drawn by the binary.
//!
//! The logs are tailed incrementally (only the bytes appended since the last
//! refresh are parsed), the state files are re-read only when their
//! signature changes, and the photo is derived and drawn in-process by
//! `relay-observe`. The panel draws only the global view: machine table,
//! projects, compact roles and the per-PR efficiency block.
//!
//! Modes: one photo with `--una-vez` or without a TTY; one JSON line per
//! refresh with `--json`; `--refrescos N` stops after N refreshes.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relay_harness::sesion::{Estado, ObservarSesion, Opencode};
use relay_harness::totales_disco::{SesionRef, Tienda};
use relay_observe::metricas::despliegue::{session_registry, LectorTokens};
use relay_observe::metricas::{fecha::Ts, fuentes::Fuentes, por_pr, Gh, Ventana};
use relay_observe::observar::tokens::{self, Puerto};
use relay_observe::panel::summary::{ahora_vivo, foto_maquina};
use relay_observe::panel::views::render_global;
use relay_observe::pulso::foto::foto;
use relay_observe::pulso::sellos::{epocho, pr_de_merge};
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
    let stamp = |path: PathBuf| -> Option<(PathBuf, u128, u64)> {
        let meta = std::fs::metadata(&path).ok()?;
        let mtime = meta
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some((path, mtime, meta.len()))
    };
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
    // The open receipts live in the event store now (table `recibos`): no
    // `.delivery` file has been written since 2026-12-12, so a project
    // without gate traffic never refreshes without this. The path resolves
    // exactly like the readers (`ruta_db` of the inbox); the `-wal` carries
    // the rows of the last uncheckpointed write. The `.delivery` files stay
    // in the signature: they still fill the gaps of the table enumeration
    // (`mostrar_todos` answers file-only ids), so they are still read.
    let db = relay_log::ruta_db(&gestion.join("inbox"));
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    for path in [db, PathBuf::from(wal)] {
        if let Some(row) = stamp(path) {
            out.push(row);
        }
    }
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

/// Open receipts holding a dev slot right now, outside the signature
/// cache: the harness store moves on every dev turn without touching any
/// gestion file, so this runs on every refresh. One read-only store query
/// per open request; a store that cannot answer counts the slot, fail
/// closed. No live-run scan here: the slot rule never judges orphaned
/// turns, so this skips the `ps` spawn (the photo computes the lines once
/// per refresh for the turn states).
fn live_devs(gestion: &Path, open: &Value, store: &Option<Opencode>) -> u64 {
    open.as_array().map_or(0, |rows| {
        rows.iter()
            .filter(|entry| {
                let datos = entry.get(2).unwrap_or(&Value::Null);
                holds_slot(gestion, datos, &|id| {
                    store
                        .as_ref()
                        .is_none_or(|o| o.pedido_ocupado(id).unwrap_or(true))
                })
            })
            .count() as u64
    })
}

/// The slow-changing state, re-read only when its signature changes.
/// `open` and `waiting_prs` derive from the event store (covered by the
/// signature); `requests`, `gates_blind` and `running` derive from the gate
/// queue (covered too). `live_devs` derives from the harness store as well,
/// so the photo recomputes it on every refresh (see [`live_devs`]).
fn read_state(gestion: &Path, store: &Option<Opencode>) -> State {
    let inbox = gestion.join("inbox");
    let open = relay_engine::proyeccion::entregas_abiertas(&inbox);
    let open = json!(open
        .iter()
        .map(|e| json!([e.pid, e.ruta.to_string_lossy(), e.datos, e.pm, e.ticket]))
        .collect::<Vec<_>>());
    // A dev holds a slot while its gate runs or its session runs a turn
    // (the store finds it by the `[request id]` in its title).
    let live_devs = live_devs(gestion, &open, store);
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
        open,
        requests,
        gates_blind,
        running,
        live_devs,
        waiting_prs,
    }
}

// ---------------------------------------------------------------- token source

// Token totals now live in the shared on-disk store ([`Tienda`]): the panel
// aggregates them there instead of cloning and sorting the full history on
// every refresh. See `Pulse::photo`.

/// Token port over the shared on-disk store (PANEL-EFICIENCIA-PR): every
/// per-session window total comes from [`Tienda::suma_ventana`] (and the
/// model split from [`Tienda::suma_ventana_por_modelo`]), the API
/// PANEL-TOTALES-DISCO added for exactly this consumer. Sessions without a
/// recorded harness read as `opencode`, like the sampler port.
struct PuertoTienda<'a> {
    tienda: &'a Tienda,
    harness_de: HashMap<String, String>,
}

impl Puerto for PuertoTienda<'_> {
    fn totales(&self, _sid: &str) -> Option<tokens::Totales> {
        None
    }

    fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
        false
    }

    fn totales_ventana(&self, sid: &str, desde_s: f64, hasta_s: f64) -> Option<(i64, i64, i64)> {
        let harness = self.harness_de.get(sid).map_or("opencode", String::as_str);
        self.tienda
            .suma_ventana(harness, sid, desde_s, hasta_s)
            .map(|t| (t.entrada, t.cache, t.salida))
    }

    fn ventana_por_modelo(
        &self,
        sid: &str,
        desde_s: f64,
        hasta_s: f64,
    ) -> Vec<(Option<String>, (i64, i64, i64))> {
        let harness = self.harness_de.get(sid).map_or("opencode", String::as_str);
        self.tienda
            .suma_ventana_por_modelo(harness, sid, desde_s, hasta_s)
            .into_iter()
            .map(|(m, t)| {
                (
                    if m.is_empty() { None } else { Some(m) },
                    (t.entrada, t.cache, t.salida),
                )
            })
            .collect()
    }
}

/// Null `gh` for the PR block: the block never reads releases, so gathering
/// it stays read-only without spawning `gh`.
struct GhNulo;

impl Gh for GhNulo {
    fn releases(&self) -> Option<String> {
        None
    }
}

/// Cached PR efficiency block of one project: recomputed only when the PR
/// set changes or a minute passes, never on every refresh.
struct PrsCache {
    clave: String,
    at: Instant,
    bloque: Value,
}

/// Cache key of the PR block: the shown count plus the merged and open PR
/// sets, newest-first for the merged ones. The key changes exactly when the
/// block inputs change, so a refresh reuses the block otherwise.
fn clave_prs(n: usize, mergeadas: &[(i64, f64)], abiertas: &[i64]) -> String {
    format!(
        "{n}|{}|{}",
        mergeadas
            .iter()
            .map(|(p, _)| p.to_string())
            .collect::<Vec<_>>()
            .join(","),
        abiertas
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// A cached block stays fresh while its key matches and under a minute has
/// passed since it was computed.
fn prs_cache_vigente(cache: &PrsCache, clave: &str) -> bool {
    cache.clave == clave && cache.at.elapsed() < Duration::from_secs(60)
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
            // Cold read: the panel never imports the legacy files (that
            // setup belongs to whoever writes the mailbox).
            let rows = mailbox
                .messages_frias()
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
    prices: Value,
    stuck_min: f64,
    gate_cap_s: f64,
    /// Opencode store of this run (`OPENCODE_DB` or the default path).
    db_opencode: Option<PathBuf>,
    /// Claude projects root (`~/.claude/projects`).
    raiz_claude: PathBuf,
    /// Shared on-disk token totals of this gestion (`inbox/.relay/`): a new
    /// process only reads the rows past the cursor.
    tienda: Tienda,
    /// Last time the totals were flushed to disk.
    tienda_guardada: Option<Instant>,
    /// Merged PRs shown in the efficiency block (`[topes].panel_prs_n).
    prs_n: usize,
    /// Cached PR efficiency block (see [`PrsCache`]).
    prs_cache: Option<PrsCache>,
}

/// Provider tariffs for one project: the machine table
/// (`[precios]` of `~/.agent-relay/config.toml`, TARIFAS-UNA-FUENTE) as
/// base, with the project's own tables overriding per entry (its repo,
/// then its gestion config). A project without its own table values off
/// the shared one instead of staying blind. Tariffs are provider prices
/// with a documented source (see the `[precios]` comments), identical
/// across projects.
fn precios_para(gestion: &Path, repo: Option<&Path>, home: &Path) -> Value {
    let base = relay_core::entorno::agent_relay_dir().unwrap_or_else(|| home.join(".agent-relay"));
    let mut tabla = relay_config::precios_maquina_en(&base);
    for proyecto in repo.into_iter().chain(std::iter::once(gestion)) {
        tabla.extend(relay_engine::avisos_real::config_de(proyecto).precios);
    }
    if tabla.is_empty() {
        return json!({});
    }
    serde_json::to_value(&tabla).unwrap_or_else(|_| json!({}))
}

impl Pulse {
    fn new(name: String, gestion: PathBuf, repo: Option<PathBuf>, home: &Path) -> Pulse {
        let config = relay_engine::avisos_real::config_de(&gestion);
        let prices = precios_para(&gestion, repo.as_deref(), home);
        let tails = SOURCES.iter().map(|s| Tail::new(&gestion, *s)).collect();
        let tienda_ruta = gestion
            .join("inbox")
            .join(".relay")
            .join("totales-tokens.json");
        Pulse {
            name,
            gestion,
            repo,
            tails,
            sig: Vec::new(),
            state: State::default(),
            mailboxes: HashMap::new(),
            git: None,
            prices,
            stuck_min: config.topes.dp_atasco_min,
            gate_cap_s: config.topes.gate_tope_s,
            db_opencode: Opencode::ruta_del_entorno(&relay_core::entorno::Sistema),
            raiz_claude: home.join(".claude/projects"),
            tienda: Tienda::abrir(&tienda_ruta),
            tienda_guardada: None,
            prs_n: (config.topes.panel_prs_n.max(1.0).round() as usize).max(1),
            prs_cache: None,
        }
    }

    fn events(&self, name: &str) -> &[(f64, Value)] {
        self.tails
            .iter()
            .find(|t| t.spec.name == name)
            .map_or(&[], |t| t.events.as_slice())
    }

    /// Reads the `claude agents --json` list into `guardados`: the list is
    /// global (no gestion owns it), so one refresh computes it once and
    /// shares it across projects instead of spawning one `claude` per
    /// project. A missing binary or unparsable output is `Null`, which
    /// blinds any claude session (fail-closed).
    fn agentes_claude(guardados: &mut Option<(Instant, Value)>) -> Value {
        let rancia = guardados
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(CLAUDE_EVERY_S));
        if rancia {
            let lista = Command::new("claude")
                .args(["agents", "--json"])
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
                .unwrap_or(Value::Null);
            *guardados = Some((Instant::now(), lista));
        }
        guardados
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
            let out = relay_core::entorno::entorno_git()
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

    /// Persists the token totals to this gestion's `.relay/` (best
    /// effort): the next process only reads the rows past the cursor.
    fn guardar_tienda(&mut self) {
        self.tienda.guardar();
        self.tienda_guardada = Some(Instant::now());
    }

    /// `(merged PRs newest-first, open PRs)` of this project for the block
    /// key: merged numbers come from the cached `git_log`, open ones from
    /// the open receipts with a PR number not yet merged. Cheap: no git
    /// spawn, no database read.
    fn prs_conjunto(&mut self) -> (Vec<(i64, f64)>, Vec<i64>) {
        let mut mergeadas: Vec<(i64, f64)> = Vec::new();
        if let Some(lineas) = self.git_log() {
            for linea in &lineas {
                let (sello, asunto) = match linea.split_once('\t') {
                    Some(par) => par,
                    None => continue,
                };
                let Ok(t) = sello.trim().parse::<f64>() else {
                    continue;
                };
                if let Some(pr) = pr_de_merge(asunto) {
                    if !mergeadas.iter().any(|(p, _)| *p == pr) {
                        mergeadas.push((pr, t));
                    }
                }
            }
        }
        mergeadas.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let en_mergeadas: std::collections::HashSet<i64> =
            mergeadas.iter().map(|(p, _)| *p).collect();
        let mut abiertas: Vec<i64> = Vec::new();
        if let Some(filas) = self.state.open.as_array() {
            for fila in filas {
                let pr = fila
                    .get(2)
                    .and_then(|d| d.get("pr"))
                    .and_then(Value::as_u64)
                    .map(|n| n as i64);
                if let Some(pr) = pr {
                    if !en_mergeadas.contains(&pr) && !abiertas.contains(&pr) {
                        abiertas.push(pr);
                    }
                }
            }
        }
        abiertas.sort();
        (mergeadas, abiertas)
    }

    /// Net added lines of a merge diff (`sha^1..sha`), or `None` when git
    /// does not answer: the cell then says `sin dato`, it is never zero.
    fn lineas_pr(&self, sha: &str) -> Option<i64> {
        let repo = self.repo.as_deref()?;
        if sha.is_empty() {
            return None;
        }
        let out = relay_core::entorno::entorno_git()
            .arg("-C")
            .arg(repo)
            .args(["diff", "--numstat", &format!("{sha}^1"), sha])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let mut net = 0i64;
        let mut alguna = false;
        for linea in String::from_utf8_lossy(&out.stdout).lines() {
            let mut partes = linea.split('\t');
            let (a, d) = (partes.next().unwrap_or(""), partes.next().unwrap_or(""));
            let (Ok(a), Ok(d)) = (a.parse::<i64>(), d.parse::<i64>()) else {
                continue;
            };
            net += a - d;
            alguna = true;
        }
        alguna.then_some(net)
    }

    /// PR efficiency block of this project (PANEL-EFICIENCIA-PR): recomputed
    /// only when the PR set changes or a minute passes, never on every
    /// refresh. The numbers reuse the m2/m4 functions over the same store
    /// the token section reads.
    fn foto_prs(&mut self, clock: &Clock) -> Value {
        let n = self.prs_n;
        let (mergeadas, abiertas) = self.prs_conjunto();
        let clave = clave_prs(n, &mergeadas, &abiertas);
        if let Some(c) = &self.prs_cache {
            if prs_cache_vigente(c, &clave) {
                return c.bloque.clone();
            }
        }
        let bloque = self.construir_prs(n, &mergeadas, &abiertas, clock);
        self.prs_cache = Some(PrsCache {
            clave,
            at: Instant::now(),
            bloque: bloque.clone(),
        });
        bloque
    }

    /// Gathers the block inputs (merges and launches from the shared
    /// [`Fuentes`], net lines from git) and runs the shared per-PR
    /// computation over the on-disk store.
    fn construir_prs(
        &self,
        n: usize,
        mergeadas: &[(i64, f64)],
        abiertas: &[i64],
        clock: &Clock,
    ) -> Value {
        #[allow(clippy::cast_possible_truncation)]
        let ahora = Ts {
            utc: clock.now as i64,
            off: clock.tz as i32,
        };
        let ventana = Ventana::nueva(365, ahora);
        let f = Fuentes::reunir(
            &self.gestion,
            self.repo.as_deref(),
            &ventana,
            &relay_git::GitCli,
            &GhNulo,
        );
        let mut entradas: Vec<por_pr::EntradaPr> = Vec::new();
        for (pr, ts_log) in mergeadas.iter().take(n) {
            let m = f.merges.iter().rev().find(|m| m.pr == *pr);
            let ticket = m.and_then(|m| m.ticket.clone());
            let merge_s = m.and_then(|m| m.ts).map(|t| t.utc as f64).or(Some(*ts_log));
            let lanzamiento_s = ticket
                .as_deref()
                .and_then(|t| f.altas.get(t))
                .map(|t| t.utc as f64);
            let lineas_netas = m.map(|m| self.lineas_pr(&m.sha)).unwrap_or(None);
            entradas.push(por_pr::EntradaPr {
                pr: *pr,
                ticket,
                abierta: false,
                merge_s,
                lanzamiento_s,
                lineas_netas,
            });
        }
        for pr in abiertas {
            let mut ticket = None;
            let mut lanzamiento_s = None;
            if let Some(filas) = self.state.open.as_array() {
                for fila in filas {
                    let p = fila
                        .get(2)
                        .and_then(|d| d.get("pr"))
                        .and_then(Value::as_u64)
                        .map(|x| x as i64);
                    if p == Some(*pr) {
                        ticket = fila.get(4).and_then(Value::as_str).map(str::to_string);
                        lanzamiento_s = fila.get(2).and_then(|d| d.get("created")).and_then(epocho);
                        break;
                    }
                }
            }
            entradas.push(por_pr::EntradaPr {
                pr: *pr,
                ticket,
                abierta: true,
                merge_s: None,
                lanzamiento_s,
                lineas_netas: None,
            });
        }
        let inbox = self.gestion.join("inbox");
        let po = relay_engine::avisos_real::buzon_de_rol(&inbox, "po")
            .unwrap_or_else(|| "PO".to_string());
        let pm_po = session_registry(&self.gestion, &po);
        let mut harness_de: HashMap<String, String> = HashMap::new();
        for (sid, h) in &f.sesiones_harness {
            harness_de.insert(sid.clone(), h.clone());
        }
        for e in &pm_po {
            harness_de
                .entry(e.sesion.clone())
                .or_insert_with(|| e.harness.clone());
        }
        let puerto = PuertoTienda {
            tienda: &self.tienda,
            harness_de,
        };
        let lector = LectorTokens {
            harness: "opencode",
            puerto: &puerto,
        };
        por_pr::calcular(&entradas, &f, Some(lector), &self.prices, &pm_po, clock.now)
    }

    /// Drains the logs and the state, then derives the native photo.
    /// `ctx` carries the refresh-shared process lists (see
    /// [`ContextoRefresco`]).
    fn photo(&mut self, clock: &Clock, ctx: &ContextoRefresco) -> Value {
        let since = clock.since();
        let history = clock.history();
        for tail in &mut self.tails {
            tail.read(if tail.spec.month { history } else { since });
        }
        let store = Opencode::ruta_del_entorno(&relay_core::entorno::Sistema).map(Opencode::en);
        let sig = signature(&self.gestion);
        if sig != self.sig {
            self.state = read_state(&self.gestion, &store);
            self.sig = sig;
        }
        // The harness store moves without touching any gestion file: the
        // slot count never comes from the cache.
        self.state.live_devs = live_devs(&self.gestion, &self.state.open, &store);
        let (ages, idle) = mailbox_ages(&self.gestion, clock, self.stuck_min, &mut self.mailboxes);
        // PO/PM session state, sampled in Rust: the registry, the harness
        // ports and the mailboxes read above.
        let mins: HashMap<String, Vec<(f64, bool)>> = self
            .mailboxes
            .iter()
            .map(|(buzon, (_, filas))| (buzon.clone(), filas.clone()))
            .collect();
        // Session states with one connection and one query: one `estado`
        // per session (open + probe each) dominates the live budget at
        // forty sessions across five projects.
        let tienda = self
            .db_opencode
            .clone()
            .map(|db| Opencode::en(db).con_procesos(ctx.corridas.clone()));
        let estados: HashMap<String, Estado> = match &tienda {
            Some(t) => {
                // The registry below names the sessions; observe exactly
                // those (unknown sessions read `Muerta` inside `estados`).
                let inbox = self.gestion.join("inbox");
                let po = relay_engine::avisos_real::buzon_de_rol(&inbox, "po")
                    .unwrap_or_else(|| "PO".to_string());
                let wanted: Vec<String> = session_registry(&self.gestion, &po)
                    .into_iter()
                    .filter(|e| e.harness.is_empty() || e.harness == "opencode")
                    .map(|e| e.sesion)
                    .collect();
                t.estados(&wanted)
            }
            None => HashMap::new(),
        };
        let agentes = ctx.agentes.clone();
        let observar = |harness: &str, sid: &str| -> Option<crate::panel_muestra::Estado> {
            let h = if harness.is_empty() {
                "opencode"
            } else {
                harness
            };
            match h {
                "opencode" => {
                    let tienda = tienda.as_ref()?;
                    // The batch covers the registered sessions; a miss (a
                    // receipt naming a session past the registry snapshot)
                    // falls back to the single probe, exactly like before.
                    let estado = estados
                        .get(sid)
                        .copied()
                        .map(Ok)
                        .unwrap_or_else(|| tienda.estado(sid));
                    match estado {
                        Ok(Estado::Ocupada) => Some(crate::panel_muestra::Estado::Trabajando),
                        Ok(Estado::Inactiva) => Some(crate::panel_muestra::Estado::Ocioso),
                        Ok(Estado::Muerta) => Some(crate::panel_muestra::Estado::Muerto),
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

        // Single token source (TOKENS-FUENTE-UNICA): the shared on-disk
        // totals behind the session registry. Every window derives from
        // the same days plus today's raw rows; the samples log is not read.
        let inbox = self.gestion.join("inbox");
        let po = relay_engine::avisos_real::buzon_de_rol(&inbox, "po")
            .unwrap_or_else(|| "PO".to_string());
        let refs: Vec<SesionRef> = session_registry(&self.gestion, &po)
            .into_iter()
            .map(|e| SesionRef {
                sesion: e.sesion,
                rol: e.rol,
                buzon: e.buzon,
                harness: e.harness,
            })
            .collect();
        let db_vacia = PathBuf::from("");
        // The opencode half probes the store (skipped while its write
        // counter stays put); the claude half folds the refresh-shared
        // scan rows and adopts its offsets.
        self.tienda.refrescar_opencode(
            self.db_opencode.as_deref().unwrap_or(db_vacia.as_path()),
            &refs,
            clock.today,
            clock.tz,
            ctx.opencode_quieto,
        );
        self.tienda.fijar_claude(ctx.claude_offsets.clone());
        self.tienda
            .plegar_claude(&ctx.claude_nuevas, &refs, clock.today, clock.tz);
        // Flush the totals at most once a minute in live mode (a
        // `--una-vez` run flushes on exit): the next process then only
        // reads the rows past the cursor.
        if self
            .tienda_guardada
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(60))
        {
            self.guardar_tienda();
        }
        let tokens = self.tienda.pares();
        let tokens_ausente = !(self.db_opencode.as_deref().is_some_and(|db| db.is_file())
            || self.raiz_claude.is_dir());
        let tokens_desde = self.tienda.desde_min().map_or(Value::Null, Value::from);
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
        native["prs_bloque"] = self.foto_prs(clock);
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
    /// Cached `claude agents --json` list: global to the refresh, not to
    /// any project (see [`Pulse::agentes_claude`]).
    agentes: Option<(Instant, Value)>,
    /// `PRAGMA data_version` of the opencode store at the last refresh:
    /// while it stays put, no session grew and the per-session probes are
    /// skipped (see [`Tienda::refrescar_opencode`]).
    version_datos: Option<i64>,
}

/// One refresh shared across projects: the live `opencode run` lines (one
/// `ps` per refresh, not one per project), the global `claude agents
/// --json` list (one `claude` per refresh) and the claude tail scan (one
/// tree walk per refresh, not one per project). [`Pulse::photo`] only
/// borrows it; [`Whole::refresh`] computes it once.
struct ContextoRefresco {
    corridas: Option<Vec<String>>,
    agentes: Value,
    /// New claude rows since the merged offsets, shared by every project:
    /// each store folds only its own sessions (see
    /// [`Tienda::plegar_claude`]).
    claude_nuevas: Vec<relay_harness::fuente_tokens::MessageTokens>,
    /// Offsets after the shared scan, adopted by every store (see
    /// [`Tienda::fijar_claude`]).
    claude_offsets: HashMap<String, relay_harness::fuente_tokens::CursorArchivo>,
    /// The opencode store took no write since the last refresh: sessions
    /// with a cursor cannot have grown, so only cursor-less sessions are
    /// probed (see [`Tienda::refrescar_opencode`]).
    opencode_quieto: bool,
}

/// One finished project photo with the state the detail needs.
struct FotoHecha {
    indice: usize,
    nombre: String,
    gestion: String,
    foto: Value,
    devs: u64,
    corriendo: u64,
    prs: u64,
    nativo: Value,
}

/// Builds every project photo in a thread (`std::thread::scope`): projects
/// never share state, so one slow gestion no longer blocks the rest. Photos
/// come back in project order. `ctx` is the refresh-shared process lists
/// (one `ps`, one `claude agents`), borrowed by every thread.
fn fotos_todos(pulsos: &mut [Pulse], clock: &Clock, ctx: &ContextoRefresco) -> Vec<FotoHecha> {
    let hechas = Mutex::new(Vec::with_capacity(pulsos.len()));
    fotos_en(pulsos, clock, ctx, &hechas, 0);
    let mut v = match hechas.into_inner() {
        Ok(v) => v,
        Err(e) => e.into_inner(),
    };
    v.sort_by_key(|h| h.indice);
    v
}

/// Recursive half-split behind one scope per level: the halves are disjoint
/// borrows, so no `unsafe` is needed to lend each thread its own projects.
fn fotos_en(
    pulsos: &mut [Pulse],
    clock: &Clock,
    ctx: &ContextoRefresco,
    hechas: &Mutex<Vec<FotoHecha>>,
    base: usize,
) {
    if pulsos.len() <= 1 {
        for (i, p) in pulsos.iter_mut().enumerate() {
            let nativo = p.photo(clock, ctx);
            if let Ok(mut g) = hechas.lock() {
                g.push(FotoHecha {
                    indice: base + i,
                    nombre: p.name.clone(),
                    gestion: p.gestion.to_string_lossy().to_string(),
                    foto: base_photo(&nativo),
                    devs: p.state.live_devs,
                    corriendo: p.state.running,
                    prs: p.state.waiting_prs,
                    nativo,
                });
            }
        }
        return;
    }
    let mitad = pulsos.len() / 2;
    let (izquierda, derecha) = pulsos.split_at_mut(mitad);
    std::thread::scope(|s| {
        s.spawn(|| fotos_en(izquierda, clock, ctx, hechas, base));
        s.spawn(|| fotos_en(derecha, clock, ctx, hechas, base + mitad));
    });
}

impl Whole {
    fn refresh(&mut self, clock: &Clock) -> Value {
        let before = cpu_ms();
        // One `ps`, one `claude agents` and one claude tree walk per
        // refresh, shared by every project: all three are global, and the
        // per-project spawns and walks (five of each) dominate the live
        // budget once the token history is on disk.
        let ctx = {
            // One claude tree walk per refresh: the base offsets merge every
            // project's map (per-file minimum; a file missing in any store
            // reads from zero, so a fresh store never misses history and a
            // new file is seen by everyone). Each store adopts the advanced
            // offsets and folds only its own sessions; its cursor still
            // dedupes the boundary, so the shared scan never double counts.
            let raiz_claude = self.home.join(".claude/projects");
            let mut base: HashMap<String, relay_harness::fuente_tokens::CursorArchivo> =
                HashMap::new();
            let mut vistos: HashMap<String, usize> = HashMap::new();
            for p in &self.pulses {
                for (ruta, cursor) in p.tienda.offsets_claude() {
                    let entra = base
                        .get(&ruta)
                        .is_none_or(|actual| cursor.bytes_vistos() < actual.bytes_vistos());
                    if entra {
                        base.insert(ruta.clone(), cursor.clone());
                    }
                    *vistos.entry(ruta).or_insert(0) += 1;
                }
            }
            let n = self.pulses.len();
            base.retain(|ruta, _| vistos.get(ruta).is_some_and(|&c| c == n));
            let claude_nuevas = if raiz_claude.is_dir() && !self.pulses.is_empty() {
                relay_harness::fuente_tokens::claude_nuevas(&raiz_claude, &mut base)
            } else {
                Vec::new()
            };
            // One store-version probe per refresh: while the counter stays
            // put, no session grew and the per-session probes are skipped.
            let db_ruta = Opencode::ruta_del_entorno(&relay_core::entorno::Sistema);
            let version = db_ruta
                .as_deref()
                .and_then(relay_harness::fuente_tokens::version_datos);
            let opencode_quieto = version.is_some_and(|v| self.version_datos == Some(v));
            if !opencode_quieto {
                self.version_datos = version;
            }
            ContextoRefresco {
                corridas: relay_harness::sesion::corridas_vivas(),
                agentes: Pulse::agentes_claude(&mut self.agentes),
                claude_nuevas,
                claude_offsets: base,
                opencode_quieto,
            }
        };
        let hechas = fotos_todos(&mut self.pulses, clock, &ctx);
        let mut details = Vec::with_capacity(hechas.len());
        let mut factor_max = 1;
        for h in &hechas {
            factor_max = factor_max.max(factor(&h.nativo));
            details.push(json!({
                "nombre": h.nombre,
                "gestion": h.gestion,
                "foto": live_photo(h.foto.clone(), h.devs, h.corriendo),
                "tokens": h.nativo.get("tokens").cloned().unwrap_or(json!({})),
                "tope": factor(&h.nativo),
                "sesiones": h.nativo.get("sesiones").cloned().unwrap_or(Value::Null),
                "prs": h.prs,
                "prs_bloque": h.nativo.get("prs_bloque").cloned().unwrap_or(Value::Null),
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
    foto: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        every: DEFAULT_EVERY_S,
        json: false,
        once: false,
        refreshes: 0,
        foto: false,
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
            "--foto" => a.foto = true,
            "-h" | "--help" => {
                return Err(
                    "usage: relay panel [--cada S] [--json] [--una-vez] [--refrescos N] [--foto]"
                        .into(),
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
    let base = relay_core::entorno::agent_relay_dir().unwrap_or_else(|| home.join(".agent-relay"));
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
    // UI-PULSO (fase 1): en una TTY sin flags de foto rige la TUI
    // event-driven; `--foto` imprime su foto en texto. Con `--una-vez`,
    // `--json`, `--refrescos` o sin TTY sigue la foto legada, y `--cada`
    // queda como respaldo del aviso del SO.
    if a.foto {
        return crate::pulso::correr(&crate::pulso::Args {
            cada: a.every,
            foto: true,
        });
    }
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
    // UI-PULSO: la TUI event-driven reemplaza el repintado por
    // intervalo en la TTY; `--cada` queda como su respaldo, no como reloj.
    if is_tty && !a.json && limit.is_none() {
        return crate::pulso::correr(&crate::pulso::Args {
            cada: a.every,
            foto: false,
        });
    }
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
        agentes: None,
        version_datos: None,
    };
    loop {
        let clock = Clock::at(relay_core::entorno::epoch_now(), tz);
        let mut f = view.refresh(&clock);
        // METRICAS-LINEA: the one panel row — the `trabajo` station with
        // the most hours in the last 24 h. Nothing more.
        let base =
            relay_core::entorno::agent_relay_dir().unwrap_or_else(|| home.join(".agent-relay"));
        let linea24 = relay_observe::metricas::linea::top_trabajo_24h(
            &base,
            relay_core::entorno::epoch_now() as i64,
        );
        let fila_linea = linea24
            .as_ref()
            .map(|(est, h)| format!("línea 24 h: {est} · {h:.1} h"))
            .unwrap_or_else(|| "línea 24 h: sin dato (sin tiempos.jsonl en 24 h)".to_string());
        f["linea_24h"] = linea24
            .map(|(estacion, horas)| serde_json::json!({"estacion": estacion, "horas": horas}))
            .unwrap_or(serde_json::json!({"estacion": "sin dato", "horas": 0.0}));
        let text = if a.json {
            f.to_string()
        } else {
            format!(
                "{}\n{fila_linea}",
                render_global(&f, width(), Some(style), &f["gates"])
            )
        };
        if live {
            let _ = writeln!(out, "\x1b[H\x1b[2J{text}");
        } else {
            let _ = writeln!(out, "{text}");
        }
        let _ = out.flush();
        done += 1;
        if limit.is_some_and(|l| done >= l) {
            for p in &mut view.pulses {
                p.guardar_tienda();
            }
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

    /// The shared store honors the claude cursor (TOKENS-FUENTE-UNICA):
    /// only appended bytes are parsed, so a refresh re-reads the boundary
    /// instead of the whole history; the cursor dedupes by id.
    #[test]
    fn claude_store_passes_the_cursor() {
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
        let ruta = raiz.join("proj").join("sesion.jsonl");
        std::fs::write(
            &ruta,
            format!(
                "{}{}",
                fila("u1", "2026-12-05T10:10:27.000Z"),
                fila("u2", "2026-12-05T10:11:27.000Z")
            ),
        )
        .expect("write");
        let db_vacia = dir.path().join("falta.db");
        let tienda_ruta = dir.path().join("totales.json");
        let refs = vec![SesionRef {
            sesion: "ses-c".to_string(),
            rol: "pm".to_string(),
            buzon: Some("PM-a".to_string()),
            harness: "claude".to_string(),
        }];
        // Far-future today: both rows aggregate into one past-day bucket.
        let hoy = 4_000_000_000.0;
        let mut tienda = Tienda::abrir(&tienda_ruta);
        tienda.refrescar(&db_vacia, &raiz, &refs, hoy, 0.0);
        assert_eq!(tienda.pares().len(), 1);
        let total = tienda.totales_sesion("claude", "ses-c").expect("totals");
        assert_eq!((total.entrada, total.cache, total.salida), (2, 0, 4));
        // An appended row is picked up; the old rows are not re-counted.
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&ruta)
            .expect("append");
        write!(f, "{}", fila("u3", "2026-12-05T10:12:27.000Z")).expect("write");
        drop(f);
        tienda.refrescar(&db_vacia, &raiz, &refs, hoy, 0.0);
        assert_eq!(tienda.pares().len(), 1);
        let total = tienda.totales_sesion("claude", "ses-c").expect("totals");
        assert_eq!((total.entrada, total.cache, total.salida), (3, 0, 6));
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
        let reg = session_registry(gestion, "PO");
        let clave = |e: &relay_observe::metricas::despliegue::SesionRegistro| {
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

    /// The PR block recomputes only when the PR set changes or a minute
    /// passes (PANEL-EFICIENCIA-PR): the key moves with the sets, and a
    /// fresh cache holds within the minute.
    #[test]
    fn prs_cache_key_moves_with_the_set_and_holds_within_the_minute() {
        let mergeadas = vec![(10, 1_796_772_600.0), (11, 1_796_772_000.0)];
        let base = clave_prs(10, &mergeadas, &[99]);
        assert_eq!(base, "10|10,11|99");
        // A new merge, a new open PR or another `n` all change the key, so
        // the next refresh recomputes.
        assert_ne!(
            base,
            clave_prs(10, &[(12, 1_796_773_000.0), (10, 1_796_772_600.0)], &[99])
        );
        assert_ne!(base, clave_prs(10, &mergeadas, &[99, 100]));
        assert_ne!(base, clave_prs(5, &mergeadas, &[99]));
        // Same key within the minute: reuse; another PR or an aged entry:
        // recompute.
        let fresca = PrsCache {
            clave: base.clone(),
            at: Instant::now(),
            bloque: json!({}),
        };
        assert!(prs_cache_vigente(&fresca, &base));
        assert!(!prs_cache_vigente(&fresca, "10|10,11|100"));
        let vieja = PrsCache {
            clave: base.clone(),
            at: Instant::now() - Duration::from_secs(61),
            bloque: json!({}),
        };
        assert!(!prs_cache_vigente(&vieja, &base));
    }

    /// A `lanzado` receipt that only lands in the event store shows up on
    /// the next refresh without touching `.lanzar/`: the signature covers
    /// `eventos.db` (and its `-wal`), and the open set reads the table.
    #[test]
    fn table_only_receipts_refresh_the_signature_and_the_open_set() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gestion = dir.path().join("gestion");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).expect("mkdir");
        let db = relay_log::ruta_db(&inbox);
        let lanzar = |id: &str| {
            let base = relay_log::conectar(&db).expect("db");
            base.execute(
                "INSERT INTO recibos(id, datos, huella, sufijo, ts) \
                 VALUES(?1, ?2, 'h', '.delivery', '2026-12-14T00:00:00Z')",
                rusqlite::params![
                    id,
                    format!("{{\"id\": \"{id}\", \"status\": \"lanzado\", \"ticket\": \"T-1\"}}")
                ],
            )
            .expect("insert");
        };
        lanzar("T-1--PM-x--1");
        let before = signature(&gestion);
        assert!(
            before.iter().any(|(p, _, _)| p == &db),
            "the event store is signed: {before:?}"
        );
        let abierta = |state: &State, id: &str| {
            state.open.as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|e| e.get(2).and_then(|d| d.get("id")).and_then(Value::as_str) == Some(id))
            })
        };
        assert!(abierta(&read_state(&gestion, &None), "T-1--PM-x--1"));
        // A new receipt lands only in the event store: no `.lanzar/` write.
        lanzar("T-1--PM-x--2");
        assert_ne!(
            signature(&gestion),
            before,
            "the new table row moves the signature"
        );
        let state = read_state(&gestion, &None);
        assert!(abierta(&state, "T-1--PM-x--1"));
        assert!(abierta(&state, "T-1--PM-x--2"));
        assert!(
            std::fs::read_dir(inbox.join(".lanzar"))
                .expect("readdir")
                .next()
                .is_none(),
            ".lanzar/ stayed untouched"
        );
    }

    /// A dev session going from busy to idle flips `devs` on the next
    /// refresh with no change to any gestion file: the slot count is
    /// recomputed every refresh, outside the signature cache.
    #[test]
    fn busy_to_idle_flips_devs_with_no_gestion_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gestion = dir.path().join("gestion");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).expect("mkdir");
        {
            let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
            base.execute(
                "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('T-9--PM-x--1', \
                 '{\"id\": \"T-9--PM-x--1\", \"status\": \"lanzado\", \"ticket\": \"T-9\"}', \
                 'h', '.delivery', '2026-12-14T00:00:00Z')",
                [],
            )
            .expect("insert");
        }
        let oc = dir.path().join("opencode.db");
        let harness = crate::panel_live_fixture::seed_busy_session(&oc, "dev T-9 [T-9--PM-x--1]");
        let store = Some(Opencode::en(&oc));
        let state = read_state(&gestion, &store);
        assert_eq!(state.live_devs, 1);
        let sig = signature(&gestion);
        // The turn ends: no gestion file moves.
        harness
            .execute(
                "UPDATE session_v2 SET time_busy = 10, time_idle = 20 WHERE id = 's1'",
                [],
            )
            .expect("idle");
        assert_eq!(signature(&gestion), sig, "no gestion file changed");
        // The next refresh recomputes outside the cache.
        assert_eq!(live_devs(&gestion, &state.open, &store), 0);
    }
}
