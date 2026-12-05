//! Delivery gate: run the declared `gate_entrega` phases and build the book row.
//!
//! Ports the declared path of `scripts/gate/runner.py::_gate_incremental`
//! (GATE-DELIVER-NATIVE). Pure over caller-owned values except [`run_phases`],
//! which spawns through [`crate::runner::correr`]. Git, config and files stay
//! with the caller (`relay gate deliver`).

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::junit::Summary;
use crate::runner::{self, Corrida};
use crate::Error;

/// Error when the project declares no JUnit: the gate gives no verdict.
pub const NO_JUNIT: &str =
    "gate sin junit: declara junit = \"reports/junit.xml\" en .agent-relay/proyecto.toml \
     y emite un JUnit con la suite; sin resultados el gate no da veredicto";
/// Motive of a run without results (JUnit missing, invalid or empty).
pub const NO_RESULTS: &str =
    "gate incremental sin resultados: JUnit declarado ausente, inválido o vacío";

/// Outcome of the delivery gate, as the queue worker reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// Selection green (`ok-incremental`), or no `gate_entrega` declared.
    Ok,
    /// Red: named failures (maybe none) and the rejection detail.
    Red {
        failures: Vec<String>,
        detail: String,
    },
    /// Past the timeout: infrastructure, never a verdict.
    Timeout { detail: String },
    /// No results: infrastructure, never a verdict.
    NoResults { detail: String },
}

/// Phases of a gate command: a list is one phase per element.
#[must_use]
pub fn phases(command: &Value) -> Vec<String> {
    match command {
        Value::String(s) => vec![s.clone()],
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Output and exit of the phases, cut at the first red (GATE-FAIL-FAST).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhasesRun {
    pub code: i32,
    pub output: String,
    pub timed_out: bool,
}

/// Run each phase with `sh -c` in `cwd`; stop at the first red and name it.
///
/// Every phase gets the whole timeout, like the Python it ports.
pub fn run_phases(
    phases: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
    extra: &BTreeMap<String, String>,
    tmpdir: &Path,
    timeout_s: f64,
) -> Result<PhasesRun, Error> {
    let allow: Vec<String> = runner::ENTORNO_SUITE
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut output = String::new();
    let mut code = 0;
    for phase in phases {
        let argv = vec!["sh".to_string(), "-c".to_string(), phase.clone()];
        let Corrida {
            codigo,
            salida,
            expiro,
        } = runner::correr(&argv, cwd, env, &allow, extra, tmpdir, Some(timeout_s))?;
        output.push_str(&salida);
        if expiro {
            return Ok(PhasesRun {
                code: codigo.unwrap_or(-9),
                output,
                timed_out: true,
            });
        }
        code = codigo.unwrap_or(1);
        if code != 0 {
            let cut: String = phase.chars().take(120).collect();
            output.push_str(&format!("\n[fase-roja] {cut}\n"));
            break;
        }
    }
    Ok(PhasesRun {
        code,
        output,
        timed_out: false,
    })
}

/// ADAPTER-DESDE-SKILL: a script path the tested tree lacks comes from the tool.
///
/// A token `dir/…/name.{py,sh,js,mjs}` that is missing under `tree` and exists
/// under `tool` is rewritten to its absolute path in `tool`.
#[must_use]
pub fn from_tool(command: &str, tree: &Path, tool: &Path) -> String {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '/' | '-');
    let mut out = String::with_capacity(command.len());
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        let script = [".py", ".sh", ".js", ".mjs"]
            .iter()
            .any(|ext| token.ends_with(ext));
        let relative = token.contains('/') && !token.starts_with('/') && !token.starts_with("./");
        if script && relative && !tree.join(&*token).exists() && tool.join(&*token).is_file() {
            out.push_str(&tool.join(&*token).display().to_string());
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for c in command.chars() {
        if word(c) {
            token.push(c);
        } else {
            flush(&mut token, &mut out);
            out.push(c);
        }
    }
    flush(&mut token, &mut out);
    out
}

/// Profile the parallel runner folds into its `[paralelo] junit unido:` line.
#[must_use]
pub fn profile(output: &str) -> Option<Value> {
    const MARK: &str = " perfil=";
    output.lines().find_map(|line| {
        if !line.starts_with("[paralelo] junit unido:") {
            return None;
        }
        let (_, data) = line.rsplit_once(MARK)?;
        let value: Value = serde_json::from_str(data).ok()?;
        (value.get("workers").is_some_and(Value::is_object)
            && value.get("modulos").is_some_and(Value::is_object))
        .then_some(value)
    })
}

/// Warnings of a read JUnit (never a verdict).
#[must_use]
pub fn junit_warnings(summary: &Summary, failures_max: f64, test_max_s: f64) -> Vec<String> {
    let mut out = Vec::new();
    if summary.tests == 0 {
        out.push("el JUnit no trae ningún test".to_string());
    }
    if summary.fallos as f64 > failures_max {
        out.push(format!(
            "gate verde con {} tests fallando en el JUnit",
            summary.fallos
        ));
    }
    if summary.flaky > 0 {
        out.push(format!("flaky: {}", summary.flaky));
    }
    if !summary.lentos.is_empty() {
        let cap = if test_max_s.fract() == 0.0 {
            format!("{}", test_max_s as i64)
        } else {
            format!("{test_max_s}")
        };
        let detail: Vec<String> = summary
            .lentos
            .iter()
            .map(|s| format!("{} ({:.1} s)", s.nombre, s.segundos))
            .collect();
        out.push(format!(
            "{} tests sobre {cap} s: {}",
            summary.lentos.len(),
            detail.join(", ")
        ));
    }
    out
}

/// Median of the last `window` runs per test over its cap, in ms (notice only).
#[must_use]
pub fn time_warnings(
    history: &BTreeMap<String, Vec<f64>>,
    window: usize,
    cap_ms: f64,
) -> Vec<String> {
    history
        .iter()
        .filter(|(_, values)| values.len() >= window && window > 0)
        .filter_map(|(id, values)| {
            let mut last: Vec<f64> = values[values.len() - window..].to_vec();
            last.sort_by(f64::total_cmp);
            let mid = last.len() / 2;
            let median = if last.len() % 2 == 1 {
                last[mid]
            } else {
                (last[mid - 1] + last[mid]) / 2.0
            };
            (median > cap_ms).then(|| {
                format!("{id}: mediana {median} ms en {window} corridas sobre {cap_ms} ms")
            })
        })
        .collect()
}

/// Seconds since the epoch as `YYYY-MM-DDTHH:MM:SS+00:00`.
#[must_use]
pub fn iso_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+00:00",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// Now as [`iso_utc`].
#[must_use]
pub fn now_iso() -> String {
    iso_utc(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    )
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Log stem `<sha12>-<YYYYmmddHHMMSS>` from the row start (`inicio`).
#[must_use]
pub fn log_stem(sha: &str, start_iso: &str) -> String {
    let digits: String = start_iso
        .chars()
        .take(19)
        .filter(char::is_ascii_digit)
        .collect();
    let short: String = sha.chars().take(12).collect();
    format!("{short}-{digits}")
}

/// Static fields of a delivery row.
#[derive(Debug, Clone, Default)]
pub struct RowHead {
    pub start: String,
    pub project: String,
    pub ticket: Option<String>,
    pub pr: Option<u64>,
    pub class: String,
    pub sha: String,
    pub tree: String,
    pub base: Option<String>,
    pub command: Value,
    pub gate_base: Option<String>,
    pub sha_dev: Option<String>,
    pub wait_s: f64,
    pub load_1m: Option<f64>,
}

/// The `gates.jsonl` row of a delivery run, same keys as the Python row.
#[must_use]
pub fn row(head: &RowHead, result: &str, duration_s: u64) -> Map<String, Value> {
    let mut row = json!({
        "inicio": head.start,
        "proyecto": head.project,
        "ticket": head.ticket,
        "pr": head.pr,
        "clase": head.class,
        "sha": head.sha,
        "tree": head.tree,
        "etapa": "entrega",
        "base": head.base,
        "modulos": [],
        "comando": head.command,
        "gate_base": head.gate_base,
        "espera_s": (head.wait_s * 100.0).round() / 100.0,
        "duracion_s": duration_s.max(1),
        "salida_por_hilo": true,
        "resultado": result,
        "fallos": Value::Null,
        "carga_1m": head.load_1m,
        "modo": "incremental",
    });
    let map = row.as_object_mut().map(std::mem::take).unwrap_or_default();
    let mut map = map;
    if let Some(dev) = &head.sha_dev {
        map.insert("sha_dev".to_string(), Value::from(dev.clone()));
    }
    map
}

/// Warnings kept per book row (`libro_gate_avisos_k`).
pub const BOOK_WARNINGS: usize = 20;
/// Runs per test the time median looks at (`VENTANA_TEST`).
pub const TIME_WINDOW: usize = 5;
/// Per-test time cap in ms (`TOPE_TEST_MS`, owner 2026-11-24).
pub const TIME_CAP_MS: f64 = 10.0;
/// Sibling JSONL of `gates.jsonl` with the per-test times.
pub const DURATIONS: &str = "duraciones-tests.jsonl";

/// One delivery gate request.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub project: std::path::PathBuf,
    pub gestion: std::path::PathBuf,
    pub head: String,
    pub base: Option<String>,
    pub ticket: Option<String>,
    pub pr: Option<u64>,
    pub gate_base: Option<String>,
    pub class: String,
    pub wait_s: f64,
    pub sha_dev: Option<String>,
}

/// What the delivery gate leaves: the outcome, the book row and the run output.
#[derive(Debug, Clone)]
pub struct Report {
    pub outcome: Outcome,
    pub row: Map<String, Value>,
    pub output: String,
}

fn fail(e: impl std::fmt::Display) -> Error {
    Error::Payload(e.to_string())
}

fn io(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    }
}

/// 1-minute load, best-effort (`/proc/loadavg` or `sysctl vm.loadavg`).
#[must_use]
pub fn load_1m() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/loadavg").ok().or_else(|| {
        std::process::Command::new("sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    })?;
    text.split_whitespace()
        .find_map(|w| w.parse::<f64>().ok())
        .map(|v| (v * 100.0).round() / 100.0)
}

/// `GATE_BASE`/`GATE_HEAD` from the tree, never from the environment.
fn gate_env(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    tip: &str,
    gate_base: Option<&str>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let parent = format!("{tip}^2");
    let base = ["origin/main", parent.as_str()]
        .iter()
        .find_map(|origin| git.correr(project, &["merge-base", origin, tip]).ok())
        .or_else(|| gate_base.map(str::to_string));
    if let Some(base) = base {
        env.insert("GATE_BASE".to_string(), base);
    }
    env.insert("GATE_HEAD".to_string(), tip.to_string());
    env
}

/// Append one line to `path`, creating its directory.
fn append_line(path: &Path, line: &str) -> Result<(), Error> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| io(path, e))?;
    file.write_all(format!("{line}\n").as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| io(path, e))
}

/// Book path of the project: `<gestion>/.sesiones/gates.jsonl`.
#[must_use]
pub fn book_path(gestion: &Path) -> std::path::PathBuf {
    gestion.join(".sesiones").join("gates.jsonl")
}

/// Append the row through the single size gate of the book.
pub fn record(gestion: &Path, row: &Map<String, Value>) -> Result<(), Error> {
    let light = crate::evidencia::fila_para_libro(&Value::Object(row.clone()), BOOK_WARNINGS);
    let line = serde_json::to_string(&light).map_err(fail)?;
    append_line(&book_path(gestion), &line)
}

/// Per-test times: append this run, read the history, warn on medians.
fn times(gestion: &Path, run: &BTreeMap<String, Vec<f64>>) -> Vec<String> {
    let path = gestion.join(".sesiones").join(DURATIONS);
    for (id, values) in run {
        for ms in values {
            let _ = append_line(&path, &json!({"id": id, "ms": ms}).to_string());
        }
    }
    let mut history: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    if let Ok(text) = std::fs::read_to_string(&path) {
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if let (Some(id), Some(ms)) = (
                v.get("id").and_then(Value::as_str),
                v.get("ms").and_then(Value::as_f64),
            ) {
                history.entry(id.to_string()).or_default().push(ms);
            }
        }
    }
    time_warnings(&history, TIME_WINDOW, TIME_CAP_MS)
}

/// Read every declared JUnit of `tree`: (merged summary, warnings).
fn read_junits(
    tree: &Path,
    declared: &[String],
    gestion: &Path,
    test_max_s: f64,
    failures_max: f64,
) -> (Option<Summary>, Vec<String>) {
    let known = std::collections::BTreeSet::new();
    let mut merged: Option<Summary> = None;
    let mut warnings = Vec::new();
    let mut run = BTreeMap::new();
    for relative in declared {
        match crate::junit::parse_file(&tree.join(relative), test_max_s, &known) {
            Ok((Some(summary), _, timing)) => {
                warnings.extend(junit_warnings(&summary, failures_max, test_max_s));
                run.extend(timing);
                merged = Some(crate::resumen::merge(merged, &summary));
            }
            Ok((None, notice, _)) => warnings.extend(notice),
            Err(e) => warnings.push(e.to_string()),
        }
    }
    warnings.extend(times(gestion, &run));
    if merged.is_none() && warnings.is_empty() {
        warnings.push("junit declarado y no generado".to_string());
    }
    (merged, warnings)
}

/// Save the run log next to the book; a red or timeout row cites it.
fn save_log(gestion: &Path, row: &mut Map<String, Value>, output: &str) {
    let sha = row
        .get("sha_dev")
        .or_else(|| row.get("sha"))
        .and_then(Value::as_str)
        .unwrap_or("sin-sha")
        .to_string();
    let start = row
        .get("inicio")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let dir = gestion.join(".sesiones").join("gate-logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stem = log_stem(&sha, &start);
    let log = dir.join(format!("{stem}.log"));
    let failures_txt = dir.join(format!("{stem}.fallos.txt"));
    if !output.is_empty() {
        let _ = std::fs::write(&log, output);
    }
    let red = matches!(
        row.get("resultado").and_then(Value::as_str),
        Some("rojo" | "tope")
    );
    if !red {
        let _ = std::fs::remove_file(&failures_txt);
        return;
    }
    if !output.is_empty() {
        row.insert("log".to_string(), Value::from(log.display().to_string()));
    }
    let names: Vec<String> = row
        .get("fallos")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if !names.is_empty() && std::fs::write(&failures_txt, names.join("\n") + "\n").is_ok() {
        row.insert(
            "fallos_txt".to_string(),
            Value::from(failures_txt.display().to_string()),
        );
    }
}

/// Run the delivery gate of `req.head` in a clean temporary worktree.
///
/// `tool` is the agent-relay checkout scripts missing from the tree come
/// from (ADAPTER-DESDE-SKILL). Errors are configuration or git failures:
/// the caller reports them, nothing is recorded.
pub fn deliver(
    req: &Request,
    git: &dyn relay_git::arbol::Git,
    tool: &Path,
) -> Result<Report, Error> {
    let config = relay_config::proyecto::leer(&req.project).map_err(fail)?;
    let tip = git
        .correr(
            &req.project,
            &["rev-parse", "--verify", &format!("{}^{{commit}}", req.head)],
        )
        .map_err(fail)?;
    let tree = git
        .correr(&req.project, &["rev-parse", &format!("{tip}^{{tree}}")])
        .map_err(fail)?;
    let command = config
        .gate_entrega
        .as_ref()
        .map(|c| serde_json::to_value(c).unwrap_or(Value::Null))
        .unwrap_or(Value::Null);
    let project_name = req
        .project
        .canonicalize()
        .unwrap_or_else(|_| req.project.clone())
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let head = RowHead {
        start: now_iso(),
        project: project_name,
        ticket: req.ticket.clone(),
        pr: req.pr,
        class: req.class.clone(),
        sha: tip.clone(),
        tree,
        base: req.base.clone(),
        command: command.clone(),
        gate_base: req.gate_base.clone(),
        sha_dev: req.sha_dev.clone(),
        wait_s: req.wait_s,
        load_1m: load_1m(),
    };
    let steps = phases(&command);
    if steps.is_empty() {
        // Project without `gate_entrega`: the full suite runs at merge.
        let mut row = row(&head, "ok", 0);
        for key in [
            "base",
            "modulos",
            "comando",
            "espera_s",
            "duracion_s",
            "salida_por_hilo",
            "carga_1m",
        ] {
            row.remove(key);
        }
        if head.gate_base.is_none() {
            row.remove("gate_base");
        }
        row.insert("tests".to_string(), Value::Null);
        row.insert("fallos".to_string(), json!([]));
        row.insert("motivo".to_string(), Value::from("sin gate_entrega"));
        record(&req.gestion, &row)?;
        return Ok(Report {
            outcome: Outcome::Ok,
            row,
            output: "[gate-seleccion] sin gate_entrega: la completa corre al mergear\n".to_string(),
        });
    }
    if config.junit.is_empty() {
        return Err(Error::Payload(NO_JUNIT.to_string()));
    }
    for relative in &config.junit {
        if relative.is_empty()
            || relative.starts_with('/')
            || relative.split('/').any(|p| p == "..")
        {
            return Err(Error::Payload(format!(
                "junit debe ser relativo dentro del árbol del gate: {relative:?}"
            )));
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let base_dir = std::env::temp_dir().join(format!("g-{}-{nanos}", std::process::id()));
    let base_dir = if base_dir.as_os_str().len() > 60 {
        Path::new("/tmp").join(format!("g-{}-{nanos}", std::process::id()))
    } else {
        base_dir
    };
    let worktree = base_dir.join("wt");
    let tmpdir = base_dir.join("tmp");
    std::fs::create_dir_all(&tmpdir).map_err(|e| io(&tmpdir, e))?;
    let wt = worktree.display().to_string();
    let started = std::time::Instant::now();
    let result = (|| -> Result<(PhasesRun, Option<Summary>, Vec<String>), Error> {
        git.correr(&req.project, &["worktree", "add", "--detach", &wt, &tip])
            .map_err(fail)?;
        for relative in &config.junit {
            if let Some(dir) = Path::new(relative).parent() {
                let _ = std::fs::create_dir_all(worktree.join(dir));
            }
        }
        let env: BTreeMap<String, String> = std::env::vars().collect();
        let mut extra = gate_env(git, &req.project, &tip, req.gate_base.as_deref());
        if worktree.join("Cargo.toml").is_file() {
            let target = env
                .get("CARGO_TARGET_DIR")
                .cloned()
                .unwrap_or_else(|| worktree.join("target").display().to_string());
            extra.insert("CARGO_TARGET_DIR".to_string(), target);
        }
        if env.contains_key("GATE_COLA_TURNO_HIJO") {
            extra.insert("GATE_COLA_TURNO_HIJO".to_string(), "1".to_string());
        }
        let rewritten: Vec<String> = steps
            .iter()
            .map(|s| from_tool(s, &worktree, tool))
            .collect();
        let run = run_phases(
            &rewritten,
            &worktree,
            &env,
            &extra,
            &tmpdir,
            config.topes.gate_tope_s,
        )?;
        let (summary, warnings) = read_junits(
            &worktree,
            &config.junit,
            &req.gestion,
            config.topes.pt_test_max_s,
            config.topes.pt_fallos_max,
        );
        Ok((run, summary, warnings))
    })();
    let _ = git.correr(&req.project, &["worktree", "unlock", &wt]);
    let _ = git.correr(&req.project, &["worktree", "remove", "--force", &wt]);
    let _ = std::fs::remove_dir_all(&base_dir);
    let (run, summary, warnings) = result?;
    let elapsed = started.elapsed().as_secs_f64().round() as u64;
    let names = crate::resumen::failure_names(summary.as_ref());
    let (result, outcome, failures): (&str, Outcome, Value) = if run.timed_out {
        let detail = format!("gate sobre el tope de {} s", config.topes.gate_tope_s);
        ("tope", Outcome::Timeout { detail }, Value::Null)
    } else if summary.as_ref().is_none_or(|s| s.tests == 0) {
        (
            "rojo",
            Outcome::NoResults {
                detail: NO_RESULTS.to_string(),
            },
            Value::Null,
        )
    } else {
        let count = crate::resumen::count(summary.as_ref());
        let counted = count
            .as_ref()
            .is_some_and(|c| crate::verdict::cuenta_con_fallos(c.fallidos, c.errores));
        if counted || run.code != 0 {
            let list = names.clone().unwrap_or_default();
            let detail = crate::verdict::detalle_rechazo(
                run.code,
                &list,
                true,
                crate::verdict::fase_roja(&run.output),
            );
            (
                "rojo",
                Outcome::Red {
                    failures: list.clone(),
                    detail,
                },
                json!(list),
            )
        } else {
            ("ok-incremental", Outcome::Ok, json!([]))
        }
    };
    let mut row = row(&head, result, elapsed);
    if matches!(outcome, Outcome::NoResults { .. }) {
        row.insert("motivo".to_string(), Value::from("sin-resultados"));
    }
    row.insert(
        "tests".to_string(),
        serde_json::to_value(crate::resumen::count(summary.as_ref())).unwrap_or(Value::Null),
    );
    row.insert("fallos".to_string(), failures);
    if let Some(summary) = &summary {
        row.insert(
            "junit".to_string(),
            serde_json::to_value(summary).unwrap_or(Value::Null),
        );
        if let Some(names) = names {
            row.insert("fallos".to_string(), json!(names));
        }
    }
    row.insert("avisos".to_string(), json!(warnings));
    if let Some(profile) = profile(&run.output) {
        row.insert("workers".to_string(), profile["workers"].clone());
        row.insert("modulos".to_string(), profile["modulos"].clone());
    }
    save_log(&req.gestion, &mut row, &run.output);
    record(&req.gestion, &row)?;
    Ok(Report {
        outcome,
        row,
        output: run.output,
    })
}
