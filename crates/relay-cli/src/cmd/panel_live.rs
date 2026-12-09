//! `relay panel [gestion]` (PANEL-NATIVE): the live swarm pulse, gathered
//! and drawn by the binary.
//!
//! The Python panel re-imported the mailbox, gate and launcher stacks and
//! crossed the bridge on every refresh: ~57 % of a core, steady. Here the
//! logs are tailed incrementally (only the bytes appended since the last
//! refresh are parsed), the state files are re-read only when their
//! signature changes, and the photo is derived and drawn in-process by
//! `relay-observe` (the same functions the bridge called).
//!
//! Modes, as before: tabs (Global + one per project) on a TTY; a single
//! photo with `--una-vez` or without a TTY; one JSON line per refresh with
//! `--json`. With a gestion and no TTY tabs, the single-project view.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relay_observe::panel::frame::render;
use relay_observe::panel::summary::{ahora_vivo, foto_maquina};
use relay_observe::panel::tabs::{draw, TabState};
use relay_observe::panel::views::render_machine;
use relay_observe::pulso::foto::foto;
use relay_observe::pulso::sellos::epocho;
use relay_observe::style::Mode;
use serde_json::{json, Map, Value};

const DEFAULT_EVERY_S: f64 = 2.0;
const MIN_EVERY_S: f64 = 1.0;
const TOP_EVERY_S: u64 = 30;
const TOP_ROWS: usize = 5;
const GIT_EVERY_S: u64 = 60;
const INFRA_WINDOW_S: f64 = 30.0 * 60.0;
const QUIET_LINE_MIN: f64 = 30.0;
const PULSE_CAP_FRACTION: f64 = 0.10;
const GATE_CONCURRENCY_DEFAULT: i64 = 2;
const DAY_S: f64 = 86_400.0;

/// One log of the catalog (`core/records.py::REGISTROS`).
#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    path: &'static str,
    /// Stamp field for jsonl; empty for text logs (stamp from the line).
    stamp: &'static str,
    /// Keeps the month history (metricas and tokens feed the month view).
    month: bool,
}

const SOURCES: [Spec; 8] = [
    Spec {
        name: "gates",
        path: ".sesiones/gates.jsonl",
        stamp: "inicio",
        month: false,
    },
    Spec {
        name: "metricas",
        path: ".sesiones/metricas.jsonl",
        stamp: "fin",
        month: true,
    },
    Spec {
        name: "costo-fondo",
        path: ".sesiones/costo-fondo.jsonl",
        stamp: "inicio_s",
        month: false,
    },
    Spec {
        name: "carga",
        path: ".sesiones/carga.jsonl",
        stamp: "ts",
        month: false,
    },
    Spec {
        name: "wakes",
        path: "inbox/.wakes.log",
        stamp: "",
        month: false,
    },
    Spec {
        name: "ticks",
        path: "inbox/.lanzar/tick.log",
        stamp: "",
        month: false,
    },
    Spec {
        name: "tokens",
        path: ".sesiones/tokens.jsonl",
        stamp: "ts",
        month: true,
    },
    Spec {
        name: "aprobaciones",
        path: ".sesiones/aprobaciones.jsonl",
        stamp: "fecha",
        month: false,
    },
];

/// Sources whose coverage the photo reports (`Pulso.FUENTES`).
const COVERED: [&str; 6] = [
    "gates",
    "metricas",
    "costo-fondo",
    "carga",
    "wakes",
    "ticks",
];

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

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m)
}

/// Local UTC offset in seconds (`date +%z`; the binary has no tz database).
fn tz_offset_s() -> f64 {
    let out = Command::new("date").arg("+%z").output().ok();
    let text = out
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if text.len() != 5 {
        return 0.0;
    }
    let sign = if text.starts_with('-') { -1.0 } else { 1.0 };
    let h: f64 = text[1..3].parse().unwrap_or(0.0);
    let m: f64 = text[3..5].parse().unwrap_or(0.0);
    sign * (h * 3600.0 + m * 60.0)
}

fn epoch_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

impl Clock {
    fn at(now: f64, tz: f64) -> Clock {
        let local = now + tz;
        let day = (local / DAY_S).floor() as i64;
        let today = day as f64 * DAY_S - tz;
        let (y, m) = civil_from_days(day);
        let month = days_from_civil(y, m, 1) as f64 * DAY_S - tz;
        let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
        let prev_month = days_from_civil(py, pm, 1) as f64 * DAY_S - tz;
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

    fn hour(&self) -> String {
        let local = (self.now + self.tz).rem_euclid(DAY_S) as i64;
        format!(
            "{:02}:{:02}:{:02}",
            local / 3600,
            (local / 60) % 60,
            local % 60
        )
    }
}

// ---------------------------------------------------------------- logs

/// Epoch of a local stamp `YYYY-MM-DD HH:MM[:SS] ±HHMM` (mailboxes and
/// `.wakes.log`); any other text goes to the shared parser.
fn stamp(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if let [date, time, zone] = parts.as_slice() {
        let d: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
        let t: Vec<i64> = time.split(':').filter_map(|x| x.parse().ok()).collect();
        let sign = match zone.as_bytes().first() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => 0,
        };
        if d.len() == 3 && (2..=3).contains(&t.len()) && sign != 0 && zone.len() == 5 {
            let zh: i64 = zone[1..3].parse().ok()?;
            let zm: i64 = zone[3..5].parse().ok()?;
            let secs = days_from_civil(d[0], d[1], d[2]) * 86_400
                + t[0] * 3600
                + t[1] * 60
                + t.get(2).copied().unwrap_or(0);
            return Some((secs - sign * (zh * 3600 + zm * 60)) as f64);
        }
    }
    epocho(&Value::String(text.to_string()))
}

/// Stamp of one text-log line: first token, else the first three.
fn line_stamp(line: &str) -> Option<f64> {
    let parts: Vec<&str> = line.split_whitespace().take(3).collect();
    let first = parts.first()?;
    if let Some(t) = epocho(&Value::String((*first).to_string())) {
        return Some(t);
    }
    if parts.len() >= 3 {
        return stamp(&parts.join(" "));
    }
    None
}

/// Event of one complete line: `(event, broken)`.
fn parse_line(spec: &Spec, line: &str) -> (Option<(f64, Value)>, bool) {
    if spec.stamp.is_empty() {
        let t = line_stamp(line);
        let ev = json!({"t": t, "fuente": spec.name, "texto": line});
        return (t.map(|t| (t, ev)), false);
    }
    let Ok(Value::Object(mut row)) = serde_json::from_str::<Value>(line) else {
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
    row.insert("t".into(), t.map_or(Value::Null, Value::from));
    row.insert("fuente".into(), Value::from(spec.name));
    (t.map(|t| (t, Value::Object(row))), false)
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
    add(gestion.join(".lineas"), &|n: &str| n.ends_with(".json"));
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
    queued_launches: Value,
    launches: Value,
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
    let queue = inbox.join(".lanzar");
    let open = relay_engine::puente_ficha::plan_entregas_abiertas(
        &json!({"root": inbox.to_string_lossy()}),
    )
    .ok()
    .and_then(|v| v.get("abiertas").cloned())
    .unwrap_or_else(|| json!([]));
    // A dev holds a slot while its gate runs or its session runs a turn
    // (the store finds it by the `[request id]` in its title); a store that
    // cannot answer counts it, fail closed.
    let store = relay_harness::sesion::Opencode::del_entorno(&relay_core::entorno::Sistema);
    let live_devs = open
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r.get(2))
                .filter(|d| {
                    holds_slot(gestion, d, &|id| {
                        store
                            .as_ref()
                            .is_none_or(|o| o.pedido_ocupado(id).unwrap_or(true))
                    })
                })
                .count() as u64
        })
        .unwrap_or(0);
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
    let mut launches = Map::new();
    if let Ok(text) = std::fs::read_to_string(queue.join("log")) {
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            if let Ok(Value::Object(ev)) = serde_json::from_str::<Value>(line) {
                let id = ev.get("id").map(|v| v.to_string()).unwrap_or_default();
                let key = ev
                    .get("id")
                    .and_then(Value::as_str)
                    .map_or(id, str::to_string);
                launches.insert(key, Value::Object(ev));
            }
        }
    }
    let mut queued = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&queue) {
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        paths.sort();
        for p in paths {
            if let Ok(Value::Object(d)) = std::fs::read_to_string(&p)
                .map_err(|_| ())
                .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|_| ()))
            {
                if d.get("ticket").is_some_and(|t| !t.is_null() && t != "") {
                    queued.push(Value::Object(d));
                }
            }
        }
    }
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
        queued_launches: Value::Array(queued),
        launches: Value::Object(launches),
        live_devs,
        waiting_prs,
    }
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
                        .filter_map(|m| Some((stamp(&m.sent)?, m.unread())))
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

/// Woke pairs of `.wakes.log` (`analizar_wakes`): `[t, [type, mailbox]]`.
fn woke(events: &[(f64, Value)]) -> Vec<Value> {
    let mut out = Vec::new();
    for (t, ev) in events {
        let text = ev.get("texto").and_then(Value::as_str).unwrap_or("");
        let parts: Vec<&str> = text.split_whitespace().collect();
        if parts.len() >= 8 && parts[4] == "woke" && parts[6] == "for" {
            out.push(json!([t, ["", parts[3]]]));
        }
    }
    out
}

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
}

impl Pulse {
    fn new(name: String, gestion: PathBuf, repo: Option<PathBuf>) -> Pulse {
        let mut config = relay_engine::avisos_real::config_de(&gestion);
        if config.precios.is_empty() {
            if let Some(r) = &repo {
                config.precios = relay_engine::avisos_real::config_de(r).precios;
            }
        }
        let prices = serde_json::to_value(&config.precios).unwrap_or_else(|_| json!({}));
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
            prices,
            stuck_min: config.topes.dp_atasco_min,
            gate_cap_s: config.topes.gate_tope_s,
        }
    }

    fn events(&self, name: &str) -> &[(f64, Value)] {
        self.tails
            .iter()
            .find(|t| t.spec.name == name)
            .map_or(&[], |t| t.events.as_slice())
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

        let pairs = |evs: &[(f64, Value)]| -> Vec<Value> {
            evs.iter().map(|(t, e)| json!([t, e])).collect()
        };
        let mut pm_models = Map::new();
        let mut dev_metrics = Vec::new();
        for (t, ev) in self.events("metricas") {
            match ev.get("rol").and_then(Value::as_str) {
                Some("pm") => {
                    let model = ev.get("gen_ai.request.model").and_then(Value::as_str);
                    let sid = ev.get("gen_ai.conversation.id").and_then(Value::as_str);
                    if let (Some(m), Some(s)) = (model, sid) {
                        if !m.is_empty() && !s.is_empty() {
                            pm_models.insert(s.to_string(), Value::from(m));
                        }
                    }
                }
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
        let tokens_all = self.events("tokens");
        let tokens: Vec<Value> = tokens_all
            .iter()
            .filter(|(t, _)| *t >= since && *t <= clock.now)
            .map(|(t, e)| json!([t, e]))
            .collect();
        let tokens_tail = self.tails.iter().find(|t| t.spec.name == "tokens");
        let load_last = self
            .events("carga")
            .iter()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, e)| e.clone());
        let mut coverage = Map::new();
        for t in self.tails.iter().filter(|t| COVERED.contains(&t.spec.name)) {
            coverage.insert(t.spec.name.to_string(), t.coverage());
        }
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
            "gates": pairs(self.events("gates")),
            "metricas_dev": dev_metrics,
            "pm_modelos": pm_models,
            "tokens": tokens,
            "tokens_mes": pairs(tokens_all),
            "tokens_ausente": tokens_tail.is_none_or(|t| t.absent),
            "tokens_desde": tokens_tail.map(|t| t.coverage()["desde"].clone()),
            "costo": pairs(self.events("costo-fondo")),
            "wakes": woke(self.events("wakes")),
            "ticks": self.events("ticks").iter().map(|(t, _)| json!(t)).collect::<Vec<_>>(),
            "carga_ultima": load_last,
            "cobertura_fuentes": coverage,
            "aprobaciones": pairs(self.events("aprobaciones")),
            "abiertas": self.state.open,
            "pedidos": self.state.requests,
            "por_lanzar": self.state.queued_launches,
            "lanzamientos": self.state.launches,
            "buzones_edad": ages,
            "lineas_edad": idle,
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

/// Single-project view (`Panel.refresco`).
struct Single {
    pulse: Pulse,
    machine: Machine,
    cost: Cost,
    every: f64,
    factor: u64,
}

impl Single {
    fn refresh(&mut self, clock: &Clock) -> Value {
        let before = cpu_ms();
        let native = self.pulse.photo(clock);
        let mut f = base_photo(&native);
        for key in ["tokens", "lineas", "ciclo"] {
            f[key] = native.get(key).cloned().unwrap_or(json!({}));
        }
        f["ayer_a_esta_hora"] = native.get("ayer").cloned().unwrap_or(json!({}));
        f["ahora"]["en_curso"] = native.get("en_curso").cloned().unwrap_or(json!([]));
        let load = f["ahora"]["carga"].clone();
        f["ahora"]["carga"] = ahora_vivo(
            &load,
            &self.machine.measure(),
            Some(self.pulse.state.live_devs as f64),
            Some(self.pulse.state.running as f64),
        );
        self.factor = factor(&native);
        let every = self.every * self.factor as f64;
        f["costo"] = self.cost.record(before, every);
        if let Some(last) = f["relojes"].as_array_mut().and_then(|r| r.last_mut()) {
            last["cada"] = json!(every);
        }
        f
    }
}

/// Every registered project plus the machine (`PanelMaquina`).
struct Whole {
    pulses: Vec<Pulse>,
    machine: Machine,
    cost: Cost,
    every: f64,
    home: PathBuf,
    details: Vec<Value>,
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
                "lineas": native.get("lineas").cloned().unwrap_or(json!({})),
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
        self.details = details;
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

/// Raw keys from the terminal (cbreak, no echo, no signals: Ctrl-C is a key).
struct Keys {
    saved: Option<String>,
}

impl Keys {
    fn start(tx: mpsc::Sender<String>) -> Keys {
        let saved = tty()
            .and_then(|t| Command::new("stty").arg("-g").stdin(t).output().ok())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(t) = tty() {
            let _ = Command::new("stty")
                .args(["-icanon", "-echo", "-isig", "min", "1"])
                .stdin(t)
                .status();
        }
        std::thread::spawn(move || {
            let Some(mut t) = tty() else { return };
            let mut buf = [0u8; 16];
            loop {
                let Ok(n) = t.read(&mut buf) else { return };
                if n == 0 {
                    return;
                }
                let bytes = &buf[..n];
                let key = if bytes[0] == 0x1b {
                    match bytes.last() {
                        Some(b'A') => "↑".to_string(),
                        Some(b'B') => "↓".to_string(),
                        Some(b'C') => "→".to_string(),
                        Some(b'D') => "←".to_string(),
                        _ => "\u{1b}".to_string(),
                    }
                } else {
                    String::from_utf8_lossy(&bytes[..1]).to_string()
                };
                if tx.send(key).is_err() {
                    return;
                }
            }
        });
        Keys { saved }
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        if let (Some(saved), Some(t)) = (&self.saved, tty()) {
            let _ = Command::new("stty").arg(saved).stdin(t).status();
        }
    }
}

// ---------------------------------------------------------------- entry

struct Args {
    gestion: Option<PathBuf>,
    every: f64,
    json: bool,
    once: bool,
    refreshes: u64,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        gestion: None,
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
                    "uso: relay panel [gestion] [--cada S] [--json] [--una-vez] [--refrescos N]"
                        .into(),
                )
            }
            other if !other.starts_with('-') && a.gestion.is_none() => {
                a.gestion = Some(PathBuf::from(other));
            }
            other => return Err(format!("argumento desconocido: {other}")),
        }
    }
    if a.every < MIN_EVERY_S {
        return Err("--cada debe ser ≥ 1 s".into());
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
            )
        })
        .collect()
}

fn repo_of(home: &Path, gestion: &Path) -> Option<PathBuf> {
    let target = std::fs::canonicalize(gestion).ok()?;
    projects(home)
        .into_iter()
        .find(|p| std::fs::canonicalize(&p.gestion).ok().as_deref() == Some(target.as_path()))
        .and_then(|p| p.repo)
}

fn name_of(p: &Path) -> String {
    p.components()
        .rfind(|c| matches!(c, std::path::Component::Normal(_)))
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn run(args: &[String]) -> i32 {
    let a = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("panel: {e}");
            return 2;
        }
    };
    if let Some(g) = &a.gestion {
        if !g.is_dir() {
            eprintln!("panel: sin gestión: {}", g.display());
            return 2;
        }
    }
    let is_tty = stdout_is_tty();
    let tz = tz_offset_s();
    let home = home();
    let style = mode(is_tty, a.json);
    let cost = || Cost {
        started: Instant::now(),
        boot_ms: None,
        n: 0,
    };
    let limit = if a.refreshes > 0 {
        Some(a.refreshes)
    } else if a.once || !is_tty {
        Some(1)
    } else {
        None
    };
    if is_tty && !a.json && limit.is_none() {
        return tabs(a, &home, tz, style);
    }
    let mut out = std::io::stdout();
    let mut done = 0u64;
    let paint = |text: String, out: &mut std::io::Stdout| {
        let _ = writeln!(out, "{text}");
        let _ = out.flush();
    };
    if let Some(gestion) = a.gestion.clone() {
        let repo = repo_of(&home, &gestion);
        let mut view = Single {
            pulse: Pulse::new(name_of(&gestion), gestion.clone(), repo),
            machine: Machine { top: None },
            cost: cost(),
            every: a.every,
            factor: 1,
        };
        loop {
            let clock = Clock::at(epoch_now(), tz);
            let f = view.refresh(&clock);
            let text = if a.json {
                f.to_string()
            } else {
                render(
                    &f,
                    width(),
                    &view.pulse.name,
                    a.every,
                    &clock.hour(),
                    Some(style),
                )
            };
            paint(text, &mut out);
            done += 1;
            if limit.is_some_and(|l| done >= l) {
                return 0;
            }
            std::thread::sleep(Duration::from_secs_f64(a.every * view.factor as f64));
        }
    }
    let mut view = Whole {
        pulses: projects(&home),
        machine: Machine { top: None },
        cost: cost(),
        every: a.every,
        home: home.clone(),
        details: Vec::new(),
        factor: 1,
    };
    loop {
        let clock = Clock::at(epoch_now(), tz);
        let f = view.refresh(&clock);
        let text = if a.json {
            f.to_string()
        } else {
            render_machine(&f, width(), Some(style), &clock.hour(), a.every)
        };
        paint(text, &mut out);
        done += 1;
        if limit.is_some_and(|l| done >= l) {
            return 0;
        }
        std::thread::sleep(Duration::from_secs_f64(a.every * view.factor as f64));
    }
}

/// Tabs: Global plus one per project; keys move without re-reading.
fn tabs(a: Args, home: &Path, tz: f64, style: Mode) -> i32 {
    let mut whole = Whole {
        pulses: projects(home),
        machine: Machine { top: None },
        cost: Cost {
            started: Instant::now(),
            boot_ms: None,
            n: 0,
        },
        every: a.every,
        home: home.to_path_buf(),
        details: Vec::new(),
        factor: 1,
    };
    let mut active = 0;
    if let Some(g) = &a.gestion {
        let target = std::fs::canonicalize(g).ok();
        match whole
            .pulses
            .iter()
            .position(|p| std::fs::canonicalize(&p.gestion).ok() == target)
        {
            Some(i) => active = i + 1,
            None => {
                whole.pulses.push(Pulse::new(name_of(g), g.clone(), None));
                active = whole.pulses.len();
            }
        }
    }
    let names: Vec<String> = std::iter::once("Global".to_string())
        .chain(whole.pulses.iter().map(|p| p.name.clone()))
        .collect();
    let mut state = TabState::new(names, active);
    let (tx, rx) = mpsc::channel();
    let keys = Keys::start(tx);
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H");
    let mut photos: Vec<Value> = Vec::new();
    let mut hour = String::new();
    let mut next = Instant::now();
    loop {
        if Instant::now() >= next {
            let clock = Clock::at(epoch_now(), tz);
            let machine = whole.refresh(&clock);
            photos = std::iter::once(machine)
                .chain(whole.details.iter().map(|d| d["foto"].clone()))
                .collect();
            hour = clock.hour();
            next = Instant::now() + Duration::from_secs_f64(a.every * whole.factor as f64);
        }
        let text = draw(&state, &photos, width(), a.every, &hour, Some(style));
        let _ = writeln!(out, "\x1b[H\x1b[2J{text}");
        let _ = out.flush();
        let wait = next.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(key) => {
                let first = photos.first().cloned().unwrap_or(Value::Null);
                if state.press(&key, &first) {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(wait);
            }
        }
    }
    let _ = write!(out, "\x1b[?25h\x1b[?1049l");
    let _ = out.flush();
    drop(keys);
    0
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
        // 2026-12-08 23:30:00 UTC is 20:30 at -03:00.
        let c = Clock::at(1_796_772_600.0, -3.0 * 3600.0);
        assert_eq!(c.hour(), "20:30:00");
        assert_eq!(c.today, 1_796_698_800.0); // 2026-12-08 00:00 -03:00
        assert_eq!(c.month, 1_796_094_000.0); // 2026-12-01 00:00 -03:00
        assert_eq!(c.prev_month, 1_793_502_000.0); // 2026-11-01 00:00 -03:00
    }

    #[test]
    fn tail_reads_only_appended_lines_and_restarts_when_trimmed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ses = dir.path().join(".sesiones");
        std::fs::create_dir_all(&ses).expect("mkdir");
        let path = ses.join("gates.jsonl");
        std::fs::write(&path, "{\"inicio\": 100}\nnot json\n{\"inicio\": 200}").expect("write");
        let spec = SOURCES[0];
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
        assert_eq!(tail.events[2].1["fuente"], "gates");
        std::fs::write(&path, "{\"inicio\": 400}\n").expect("trim");
        tail.read(150.0);
        let ts: Vec<f64> = tail.events.iter().map(|(t, _)| *t).collect();
        assert_eq!(ts, vec![400.0]);
    }

    #[test]
    fn local_stamps_with_offset_parse() {
        assert_eq!(stamp("2026-12-08 20:30 -0300"), Some(1_796_772_600.0));
        assert_eq!(stamp("2026-12-08 20:30:05 -0300"), Some(1_796_772_605.0));
        assert_eq!(
            line_stamp("2026-12-08 20:30 -0300 PM-x woke s for M-1"),
            Some(1_796_772_600.0)
        );
    }

    #[test]
    fn woke_lines_become_pairs() {
        let evs = vec![
            (
                1.0,
                json!({"texto": "2026-12-08 20:00 -0300 PM-rust woke ses_1 for M-1"}),
            ),
            (2.0, json!({"texto": "2026-12-08 20:00 -0300 skip quiet"})),
        ];
        assert_eq!(woke(&evs), vec![json!([1.0, ["", "PM-rust"]])]);
    }
}
