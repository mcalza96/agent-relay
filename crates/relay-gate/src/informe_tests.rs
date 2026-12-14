//! Per-test gate report (GATE-INFORME-TESTS): time split, slowest tests,
//! flaky tests, and the PO notices.
//!
//! Analysis over gate rows (`gate.finished` payloads) plus the per-test
//! history file the gate appends every run. Pure functions over
//! caller-owned JSON, so `relay metricas` and the PO notices share one
//! reading: nothing here estimates, a missing datum stays missing.
//!
//! New code is English: identifiers, comments, tests and messages.
//!
//! Row keys read (the delivery and full gates write them into the run's own
//! row, never a second ledger):
//! - `proyecto`, `tree`, `sha`, `etapa`, `modo`, `resultado`, `inicio`;
//! - `duracion_s` (gate wall without queue), `espera_s` (queue wait),
//!   `suite_s` (sum of the phase durations), `preparacion_s`
//!   (merge and build: wall minus phases), `fases` (phase name to seconds);
//! - `fallos` (display names `class > name`), `pruebas` (capped per-test
//!   `{nombre, segundos, estado, flaky}` with the timing id
//!   `class::name`).
//!
//! History lines (`<gestion>/.sesiones/duraciones-tests.jsonl`, the same
//! file the time warnings read) carry every test of every run with its
//! project, tree SHA and phase; lines without a project predate this
//! report and are skipped (they cannot be attributed).

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::junit::TestDetail;

/// Days of gate history the report and the notices look at.
pub const WINDOW_DAYS: i64 = 7;

/// Slowest tests shown per project.
pub const SLOWEST_SHOWN: usize = 10;

/// Per-test entries kept in a gate row (`pruebas`): every failed, errored
/// or runner-flagged test, then the slowest passing ones up to this cap.
/// The full per-test data of the run lives in the history file.
pub const KEPT_TESTS: usize = 40;

/// Seconds since the epoch of `WINDOW_DAYS` days before `now_epoch`.
#[must_use]
pub fn window_since(now_epoch: f64) -> f64 {
    now_epoch - WINDOW_DAYS as f64 * 86_400.0
}

/// A JSON number as `f64` (`duracion_s` is an integer in delivery rows).
fn num(row: &Value, key: &str) -> Option<f64> {
    row.get(key)
        .and_then(|v| v.as_f64().or_else(|| v.as_u64().map(|n| n as f64)))
}

/// String field of a row, empty when absent.
fn text(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Display name (`class > name`) back to the timing id (`class::name`).
/// Names without a class are already timing ids on both sides.
#[must_use]
pub fn display_to_timing(display: &str) -> String {
    match display.split_once(" > ") {
        Some((class, name)) => format!("{class}::{name}"),
        None => display.to_string(),
    }
}

/// Whether the row carries JUnit data (a parsed count summary or per-test
/// entries). Rows without it (`sin gate_entrega`, `sin-resultados`, a
/// declared-but-missing JUnit) report `sin dato`, never estimates.
#[must_use]
pub fn has_junit(row: &Value) -> bool {
    row.get("pruebas")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
        || row.get("tests").is_some_and(|t| t.is_object())
}

/// Why the project has no JUnit data, from its rows' motives and notices.
#[must_use]
pub fn no_junit_reason(rows: &[&Value]) -> String {
    let mut motives: BTreeSet<String> = BTreeSet::new();
    for row in rows {
        let motive = text(row, "motivo");
        if !motive.is_empty() {
            motives.insert(motive);
        }
        if let Some(notices) = row.get("avisos").and_then(Value::as_array) {
            for notice in notices.iter().filter_map(Value::as_str) {
                if notice.contains("junit") {
                    motives.insert(notice.to_string());
                }
            }
        }
    }
    if motives.is_empty() {
        format!("{} runs without JUnit data", rows.len())
    } else {
        format!(
            "{} runs without JUnit data ({})",
            rows.len(),
            motives.into_iter().collect::<Vec<_>>().join("; ")
        )
    }
}

/// Gate time split of a set of runs.
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseSplit {
    /// Runs counted.
    pub runs: usize,
    /// Gate wall plus queue (`duracion_s + espera_s`).
    pub gate_s: f64,
    /// The project's suite (phases).
    pub suite_s: f64,
    /// Merge and build (wall minus phases).
    pub prep_s: f64,
    /// Queue wait.
    pub queue_s: f64,
    /// False when some run predates the split (no `suite_s`/`fases`):
    /// then its whole wall counts as suite and `prep_s` is partial.
    pub prep_known: bool,
}

/// Shares of `part` over `total`, or `None` without a denominator.
#[must_use]
pub fn share(part: f64, total: f64) -> Option<f64> {
    (total > 0.0).then(|| 100.0 * part / total)
}

/// Split the gate time of `rows` into suite, preparation and queue.
#[must_use]
pub fn phase_split(rows: &[&Value]) -> PhaseSplit {
    let mut split = PhaseSplit {
        runs: rows.len(),
        gate_s: 0.0,
        suite_s: 0.0,
        prep_s: 0.0,
        queue_s: 0.0,
        prep_known: true,
    };
    for row in rows {
        let wall = num(row, "duracion_s").unwrap_or(0.0);
        let wait = num(row, "espera_s").unwrap_or(0.0);
        split.gate_s += wall + wait;
        split.queue_s += wait;
        if let Some(suite) = num(row, "suite_s") {
            split.suite_s += suite;
            split.prep_s += num(row, "preparacion_s").unwrap_or(0.0).max(0.0);
        } else if let Some(phases) = row.get("fases").and_then(Value::as_object) {
            let suite: f64 = phases.values().filter_map(|v| v.as_f64()).sum();
            split.suite_s += suite;
            split.prep_s += (wall - suite).max(0.0);
        } else {
            split.suite_s += wall;
            split.prep_known = false;
        }
    }
    split
}

/// One per-test history record: every test of every run.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryRecord {
    pub project: String,
    pub tree: String,
    pub phase: String,
    /// Run start, as the row stamps it (`inicio`).
    pub started: String,
    /// Timing id (`classname::name`).
    pub name: String,
    pub ms: f64,
    pub failed: bool,
    pub error: bool,
    pub skipped: bool,
    pub flaky: usize,
}

/// Run identity stamped on every history line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunMeta {
    pub project: String,
    pub tree: String,
    pub phase: String,
    pub started: String,
}

impl Default for RunMeta {
    fn default() -> Self {
        Self {
            project: String::new(),
            tree: String::new(),
            phase: String::new(),
            started: String::new(),
        }
    }
}

/// Append every test of the run to the history file, with project, tree
/// SHA and phase. Best-effort like the time warnings: a run never fails
/// for its own history. Old `{id, ms}` lines stay readable: the warning
/// reader only takes those two keys.
pub fn append_history(gestion: &Path, meta: &RunMeta, details: &[TestDetail]) {
    if meta.project.is_empty() || details.is_empty() {
        return;
    }
    let path = crate::delivery::durations_path(gestion);
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
    }
    let mut text = String::new();
    for detail in details {
        let estado = if detail.failed {
            "fallo"
        } else if detail.error {
            "error"
        } else if detail.skipped {
            "saltado"
        } else {
            "ok"
        };
        text.push_str(
            &serde_json::json!({
                "id": detail.name,
                "ms": detail.ms,
                "proyecto": meta.project,
                "tree": meta.tree,
                "fase": meta.phase,
                "ts": meta.started,
                "estado": estado,
                "flaky": detail.flaky,
            })
            .to_string(),
        );
        text.push('\n');
    }
    if !text.is_empty() {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = file.write_all(text.as_bytes());
            let _ = file.sync_all();
        }
    }
}

/// History records of one project since `since_epoch`, oldest first.
/// Lines without a project predate this report and are skipped; lines
/// with an unreadable timestamp are skipped too (never estimated).
#[must_use]
pub fn load_history(gestion: &Path, project: &str, since_epoch: f64) -> Vec<HistoryRecord> {
    let path = crate::delivery::durations_path(gestion);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut records = Vec::new();
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("proyecto").and_then(Value::as_str) != Some(project) {
            continue;
        }
        let ts = value.get("ts").and_then(Value::as_str).unwrap_or("");
        let epoch = relay_core::tiempo::parsear_iso(ts).unwrap_or(f64::NAN);
        if epoch.is_nan() || epoch < since_epoch {
            continue;
        }
        let estado = value.get("estado").and_then(Value::as_str).unwrap_or("");
        records.push(HistoryRecord {
            project: project.to_string(),
            tree: value
                .get("tree")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            phase: value
                .get("fase")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            started: ts.to_string(),
            name: value
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            ms: value.get("ms").and_then(Value::as_f64).unwrap_or(0.0),
            failed: estado == "fallo",
            error: estado == "error",
            skipped: estado == "saltado",
            flaky: value.get("flaky").and_then(Value::as_u64).unwrap_or(0) as usize,
        });
    }
    records
}

/// A slow test: mean seconds over the runs that reported it, and its share
/// of the mean suite.
#[derive(Debug, Clone, PartialEq)]
pub struct SlowTest {
    pub name: String,
    pub mean_s: f64,
    pub runs: usize,
    /// Percent of the mean suite time.
    pub share: f64,
}

/// The slowest tests of the project, slowest mean first, capped at
/// `SLOWEST_SHOWN`. Skipped runs never count (a skip is not time spent).
/// History records win (they carry every test of every run); without them
/// the rows' capped `pruebas` fill in.
#[must_use]
pub fn slowest_tests(
    rows: &[&Value],
    history: &[HistoryRecord],
    suite_mean_s: f64,
    top: usize,
) -> Vec<SlowTest> {
    let mut seconds: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    if history.is_empty() {
        for row in rows {
            if let Some(tests) = row.get("pruebas").and_then(Value::as_array) {
                for test in tests {
                    let name = test
                        .get("nombre")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if name.is_empty() {
                        continue;
                    }
                    if test.get("estado").and_then(Value::as_str) == Some("saltado") {
                        continue;
                    }
                    if let Some(s) = test.get("segundos").and_then(Value::as_f64) {
                        seconds.entry(name.to_string()).or_default().push(s);
                    }
                }
            }
        }
    } else {
        for record in history {
            if record.skipped || record.name.is_empty() {
                continue;
            }
            seconds
                .entry(record.name.clone())
                .or_default()
                .push(record.ms / 1000.0);
        }
    }
    let mut slow: Vec<SlowTest> = seconds
        .into_iter()
        .map(|(name, mut values)| {
            values.sort_by(f64::total_cmp);
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            SlowTest {
                name,
                mean_s: (mean * 1000.0).round() / 1000.0,
                runs: values.len(),
                share: share(mean, suite_mean_s).unwrap_or(0.0),
            }
        })
        .collect();
    slow.sort_by(|a, b| {
        b.mean_s
            .partial_cmp(&a.mean_s)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    slow.truncate(top);
    slow
}

/// A flaky test: failed runs, the SHAs that saw them, and whether any
/// runner flagged it (`<flakyFailure>`/`<rerunFailure>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlakyTest {
    pub name: String,
    /// Runs where the test failed or errored.
    pub fails: usize,
    /// Commit SHAs of the failing runs (the row's tree when it names no
    /// commit), sorted.
    pub shas: Vec<String>,
    /// Any run carried a runner flaky marker for it.
    pub runner_reported: bool,
}

/// Verdict sets of one gate row: failures from `fallos` (display names)
/// plus `pruebas`, passes from `pruebas` (`ok`) and, when the row carries
/// per-test entries, a failure absent from them still counts as passed only
/// through the history (the row's capped list cannot prove a pass).
fn row_verdicts(row: &Value) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>) {
    let mut failed = BTreeSet::new();
    let mut passed = BTreeSet::new();
    let mut runner_flaky = BTreeSet::new();
    if let Some(names) = row.get("fallos").and_then(Value::as_array) {
        for name in names.iter().filter_map(Value::as_str) {
            failed.insert(display_to_timing(name));
        }
    }
    if let Some(tests) = row.get("pruebas").and_then(Value::as_array) {
        for test in tests {
            let name = test
                .get("nombre")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            match test.get("estado").and_then(Value::as_str) {
                Some("fallo") | Some("error") => {
                    failed.insert(name.to_string());
                }
                Some("ok") => {
                    passed.insert(name.to_string());
                }
                _ => {}
            }
            if test.get("flaky").and_then(Value::as_u64).unwrap_or(0) > 0 {
                runner_flaky.insert(name.to_string());
            }
        }
    }
    (failed, passed, runner_flaky)
}

/// Flaky tests of the project: a test that fails in one run and passes in
/// another over the same tree, or that a runner flagged. Same-tree passes
/// come from the rows' `pruebas` and from the history (a selection run
/// that never lists the test proves no pass, and the rows' capped list
/// cannot prove one). Failure display names map back to timing ids for
/// the comparison. Failure counts come from the rows (one failing row is
/// one failure); the history only adds passes and runner flags.
#[must_use]
pub fn flaky_tests(rows: &[&Value], history: &[HistoryRecord]) -> Vec<FlakyTest> {
    /// Verdicts seen under one tree.
    struct TreeVerdicts {
        failed_runs: Vec<(String, BTreeSet<String>)>,
        passed: BTreeSet<String>,
        runner_flaky: BTreeSet<String>,
    }
    let mut by_tree: BTreeMap<String, TreeVerdicts> = BTreeMap::new();
    for row in rows {
        if !has_junit(row) {
            continue;
        }
        let tree = text(row, "tree");
        if tree.is_empty() {
            continue;
        }
        let (failed, passed, runner_flaky) = row_verdicts(row);
        let sha = text(row, "sha");
        let sha = if sha.is_empty() { tree.clone() } else { sha };
        let verdicts = by_tree.entry(tree.clone()).or_insert_with(|| TreeVerdicts {
            failed_runs: Vec::new(),
            passed: BTreeSet::new(),
            runner_flaky: BTreeSet::new(),
        });
        if !failed.is_empty() {
            verdicts.failed_runs.push((sha, failed));
        }
        verdicts.passed.extend(passed);
        verdicts.runner_flaky.extend(runner_flaky);
    }
    for record in history {
        if record.tree.is_empty() || record.name.is_empty() {
            continue;
        }
        let Some(verdicts) = by_tree.get_mut(&record.tree) else {
            continue;
        };
        if !record.failed && !record.error && !record.skipped {
            verdicts.passed.insert(record.name.clone());
        }
        if record.flaky > 0 {
            verdicts.runner_flaky.insert(record.name.clone());
        }
    }

    let mut failing: BTreeMap<String, (usize, BTreeSet<String>, bool)> = BTreeMap::new();
    for verdicts in by_tree.values() {
        for (sha, failed) in &verdicts.failed_runs {
            for name in failed {
                if verdicts.passed.contains(name) || verdicts.runner_flaky.contains(name) {
                    let entry = failing
                        .entry(name.clone())
                        .or_insert((0, BTreeSet::new(), false));
                    entry.0 += 1;
                    entry.1.insert(sha.clone());
                    entry.2 |= verdicts.runner_flaky.contains(name);
                }
            }
        }
        // A runner flag with no failing row in the rows still names the
        // test (it passed after a retry: flaky, zero recorded failures).
        for name in &verdicts.runner_flaky {
            failing
                .entry(name.clone())
                .or_insert((0, BTreeSet::new(), true));
        }
    }
    let mut flaky: Vec<FlakyTest> = failing
        .into_iter()
        .map(|(name, (fails, shas, runner_reported))| FlakyTest {
            fails,
            shas: shas.into_iter().collect(),
            name,
            runner_reported,
        })
        .collect();
    flaky.sort_by(|a, b| b.fails.cmp(&a.fails).then_with(|| a.name.cmp(&b.name)));
    flaky
}

/// Notice thresholds of a project (`[gate_tests]` in `proyecto.toml`,
/// defaults rule when the table or a key is absent).
#[derive(Debug, Clone, PartialEq)]
pub struct Thresholds {
    /// A new flaky test pages the PO.
    pub notify_flaky: bool,
    /// A test at or above this share of the suite pages the PO.
    pub slow_share_pct: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            notify_flaky: true,
            slow_share_pct: 10.0,
        }
    }
}

impl Thresholds {
    /// Effective values: a negative share never fires.
    #[must_use]
    pub fn effective(&self) -> (bool, f64) {
        (self.notify_flaky, self.slow_share_pct.max(0.0))
    }

    /// Thresholds of the project's `[gate_tests]` table, defaults rule.
    #[must_use]
    pub fn from_cfg(cfg: Option<&relay_config::proyecto::GateTestsCfg>) -> Self {
        let Some(cfg) = cfg else {
            return Self::default();
        };
        let (notify_flaky, slow_share_pct) = cfg.valores();
        Self {
            notify_flaky,
            slow_share_pct,
        }
    }
}

/// What to tell the PO about one test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeKind {
    Flaky,
    Slow,
}

impl NoticeKind {
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            NoticeKind::Flaky => "flaky",
            NoticeKind::Slow => "slow",
        }
    }

    /// What to do: make it deterministic, split it, or move it out.
    #[must_use]
    pub fn fix(&self) -> &'static str {
        match self {
            NoticeKind::Flaky => {
                "make it deterministic (seed, clock, isolation); if it depends on timing or \
                 parallelism, split it into its own gate phase or move it out of the gate"
            }
            NoticeKind::Slow => {
                "split it (fewer cases per test, parallel shards) or move it out of the gate; \
                 the gate budget is shared"
            }
        }
    }
}

/// One PO notice: the test, its measurement, and the fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub test: String,
    pub kind: NoticeKind,
    pub measurement: String,
}

/// The commitment object of one test notice, one per test: the engine
/// closes it when the full suite stops reporting the test.
#[must_use]
pub fn test_object(project: &str, test: &str) -> String {
    format!("test:{project}:{test}")
}

/// `(project, test)` of a `test:` object, if well-formed.
#[must_use]
pub fn parse_test_object(objeto: &str) -> Option<(String, String)> {
    let rest = objeto.strip_prefix("test:")?;
    let (project, test) = rest.split_once(':')?;
    if project.is_empty()
        || project.contains(char::is_whitespace)
        || project.contains(':')
        || test.is_empty()
        || test.contains(char::is_control)
    {
        return None;
    }
    Some((project.to_string(), test.to_string()))
}

/// The `[encargo]` text: names the test, the measurement, and the fix.
#[must_use]
pub fn notice_text(project: &str, notice: &Notice) -> String {
    format!(
        "[encargo] {project}: {} test {} - {}. {} (--objeto {})",
        notice.kind.word(),
        notice.test,
        notice.measurement,
        notice.kind.fix(),
        test_object(project, &notice.test),
    )
}

/// Decide the PO notices: a new flaky test, or a test at or above the slow
/// share of the suite. Tests with an open commitment (`open` carries their
/// objects) never repeat. Nothing goes out without data.
#[must_use]
pub fn decide(
    project: &str,
    slow: &[SlowTest],
    flaky: &[FlakyTest],
    thresholds: &Thresholds,
    open: &BTreeSet<String>,
) -> Vec<Notice> {
    let (notify_flaky, slow_pct) = thresholds.effective();
    let mut notices = Vec::new();
    if notify_flaky {
        for test in flaky {
            if open.contains(&test_object(project, &test.name)) {
                continue;
            }
            let shas: Vec<String> = test
                .shas
                .iter()
                .map(|s| s.chars().take(12).collect())
                .collect();
            let mut measurement = format!(
                "failed in {} run{} on {}",
                test.fails,
                if test.fails == 1 { "" } else { "s" },
                shas.join(", "),
            );
            if test.runner_reported {
                measurement.push_str(" (runner-reported flaky)");
            }
            notices.push(Notice {
                test: test.name.clone(),
                kind: NoticeKind::Flaky,
                measurement,
            });
        }
    }
    for test in slow {
        if test.share < slow_pct {
            continue;
        }
        if open.contains(&test_object(project, &test.name)) {
            continue;
        }
        notices.push(Notice {
            test: test.name.clone(),
            kind: NoticeKind::Slow,
            measurement: format!(
                "averages {:.3} s, {:.1} % of the suite over {} runs",
                test.mean_s, test.share, test.runs,
            ),
        });
    }
    notices.sort_by(|a, b| a.test.cmp(&b.test));
    notices
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(fields: Value) -> Value {
        fields
    }

    fn full_row(tree: &str, fallos: &[&str], pruebas: Value) -> Value {
        json!({
            "proyecto": "demo",
            "tree": tree,
            "sha": format!("{tree}-commit"),
            "etapa": "mergear",
            "modo": "completa",
            "resultado": "rojo",
            "inicio": "2026-12-10T10:00:00+00:00",
            "duracion_s": 100,
            "espera_s": 20,
            "suite_s": 80,
            "preparacion_s": 20,
            "tests": {"corridos": 10, "fallidos": 1, "errores": 0, "saltados": 0},
            "fallos": fallos,
            "pruebas": pruebas,
        })
    }

    fn prueba(name: &str, seconds: f64, estado: &str, flaky: u64) -> Value {
        json!({"nombre": name, "segundos": seconds, "estado": estado, "flaky": flaky})
    }

    #[test]
    fn split_adds_suite_prep_and_queue() {
        let rows = vec![
            row(json!({"duracion_s": 100, "espera_s": 20, "suite_s": 80.0, "preparacion_s": 20.0})),
            row(json!({"duracion_s": 50, "espera_s": 10, "suite_s": 40.0, "preparacion_s": 10.0})),
        ];
        let refs: Vec<&Value> = rows.iter().collect();
        let split = phase_split(&refs);
        assert_eq!(split.runs, 2);
        assert_eq!(split.gate_s, 180.0);
        assert_eq!(split.suite_s, 120.0);
        assert_eq!(split.prep_s, 30.0);
        assert_eq!(split.queue_s, 30.0);
        assert!(split.prep_known);
    }

    #[test]
    fn split_falls_back_to_phases_and_marks_old_rows() {
        let rows = vec![
            row(json!({"duracion_s": 100, "espera_s": 0, "fases": {"make test": 70.0}})),
            row(json!({"duracion_s": 50, "espera_s": 0})),
        ];
        let refs: Vec<&Value> = rows.iter().collect();
        let split = phase_split(&refs);
        assert_eq!(split.suite_s, 120.0);
        assert_eq!(split.prep_s, 30.0);
        assert!(!split.prep_known);
    }

    #[test]
    fn display_names_map_back_to_timing_ids() {
        assert_eq!(display_to_timing("a::B > test_x"), "a::B::test_x");
        assert_eq!(display_to_timing("plain_name"), "plain_name");
    }

    #[test]
    fn same_tree_fail_then_pass_is_flaky() {
        let bad = full_row(
            "tree1",
            &["suite > slow_one"],
            json!([prueba("suite::slow_one", 5.0, "fallo", 0)]),
        );
        let good = full_row(
            "tree1",
            &[] as &[&str],
            json!([
                prueba("suite::slow_one", 5.0, "ok", 0),
                prueba("suite::fast", 0.1, "ok", 0),
            ]),
        );
        let rows = vec![bad, good];
        let refs: Vec<&Value> = rows.iter().collect();
        let flaky = flaky_tests(&refs, &[]);
        assert_eq!(flaky.len(), 1);
        assert_eq!(flaky[0].name, "suite::slow_one");
        assert_eq!(flaky[0].shas, vec!["tree1-commit"]);
        assert!(!flaky[0].runner_reported);
    }

    #[test]
    fn runner_flag_without_a_pass_is_flaky() {
        let row = full_row(
            "tree2",
            &[] as &[&str],
            json!([prueba("suite::wobbly", 1.0, "ok", 1)]),
        );
        let rows = vec![row];
        let refs: Vec<&Value> = rows.iter().collect();
        let flaky = flaky_tests(&refs, &[]);
        assert_eq!(flaky.len(), 1);
        assert!(flaky[0].runner_reported);
    }

    #[test]
    fn red_on_two_trees_without_a_pass_is_not_flaky() {
        let a = full_row(
            "tree1",
            &["suite > broken"],
            json!([prueba("suite::broken", 1.0, "fallo", 0)]),
        );
        let b = full_row(
            "tree2",
            &["suite > broken"],
            json!([prueba("suite::broken", 1.0, "fallo", 0)]),
        );
        let rows = vec![a, b];
        let refs: Vec<&Value> = rows.iter().collect();
        assert!(flaky_tests(&refs, &[]).is_empty());
    }

    #[test]
    fn slowest_reports_share_of_the_suite() {
        let rows = vec![full_row(
            "tree1",
            &[] as &[&str],
            json!([
                prueba("suite::slow_one", 8.0, "ok", 0),
                prueba("suite::fast", 0.2, "ok", 0),
            ]),
        )];
        let refs: Vec<&Value> = rows.iter().collect();
        let slow = slowest_tests(&refs, &[], 10.0, SLOWEST_SHOWN);
        assert_eq!(slow.len(), 2);
        assert_eq!(slow[0].name, "suite::slow_one");
        assert_eq!(slow[0].share, 80.0);
    }

    #[test]
    fn decide_fires_once_per_test_and_honors_thresholds() {
        let slow = vec![SlowTest {
            name: "suite::slow_one".to_string(),
            mean_s: 8.0,
            runs: 3,
            share: 80.0,
        }];
        let flaky = vec![FlakyTest {
            name: "suite::wobbly".to_string(),
            fails: 2,
            shas: vec!["abc".to_string()],
            runner_reported: true,
        }];
        let notices = decide(
            "demo",
            &slow,
            &flaky,
            &Thresholds::default(),
            &BTreeSet::new(),
        );
        assert_eq!(notices.len(), 2);
        let Some(flaky_notice) = notices.iter().find(|n| n.kind == NoticeKind::Flaky) else {
            panic!("a flaky notice fires");
        };
        assert!(flaky_notice.measurement.contains("runner-reported flaky"));
        let text = notice_text("demo", flaky_notice);
        assert!(text.contains("suite::wobbly"));
        assert!(text.contains("--objeto test:demo:suite::wobbly"));
        // An open commitment silences the repeat.
        let mut open = BTreeSet::new();
        open.insert(test_object("demo", "suite::wobbly"));
        let again = decide("demo", &slow, &flaky, &Thresholds::default(), &open);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].kind, NoticeKind::Slow);
        // A high slow threshold silences the slow test too.
        let quiet = Thresholds {
            notify_flaky: false,
            slow_share_pct: 90.0,
        };
        assert!(decide("demo", &slow, &flaky, &quiet, &BTreeSet::new()).is_empty());
    }

    #[test]
    fn test_objects_round_trip() {
        let objeto = test_object("demo", "suite::slow_one");
        assert_eq!(
            parse_test_object(&objeto),
            Some(("demo".to_string(), "suite::slow_one".to_string()))
        );
        assert_eq!(parse_test_object("pr:12"), None);
        assert_eq!(parse_test_object("test:nosuchtest"), None);
        assert_eq!(parse_test_object("test::empty-project"), None);
    }

    #[test]
    fn no_junit_names_the_reason() {
        let rows = vec![row(json!({
            "motivo": "sin-resultados",
            "avisos": ["junit declarado y no generado"],
        }))];
        let refs: Vec<&Value> = rows.iter().collect();
        let reason = no_junit_reason(&refs);
        assert!(reason.contains("1 runs without JUnit"), "{reason}");
        assert!(reason.contains("junit declarado y no generado"), "{reason}");
    }
}
