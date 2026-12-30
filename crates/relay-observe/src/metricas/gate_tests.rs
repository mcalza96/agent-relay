//! Per-project gate report: time split, slow tests, flaky tests.
//!
//! Read-only over the gate rows of the window (`eventos.db`
//! `gate.finished` facts). Each gate run records its own phase durations
//! (`fases`), the suite/preparation split (`suite_s`/`preparacion_s`), the
//! queue wait (`espera_s`) and one entry per test case (`pruebas`), so this
//! module never keeps a second ledger: it only groups rows. A project whose
//! runs carry no per-test data says `sin dato` with the reason its rows
//! recorded, never an estimate.
//!
//! Flaky means the runner flagged the case (`flakyFailure`/
//! `rerunFailure`) or the case failed in one run and passed in another over
//! the same tree, on a commit at or after the test's last touch. A failure on
//! an older commit still counts as a run, never as a failure. Notices (`plan`)
//! fire only on fresh evidence: a new flaky test, or the same test on new
//! runs, and never twice while its `[encargo]` stays open on the same object,
//! test and run set. A slow test ([`plan_slow`]) is an improvement, not a
//! debt: it is told once, only while its latest runs are slow too, and the
//! pass memory ([`MemoriaToques::slow_told`]) keeps it from repeating.

use super::fuentes::Gate;
use super::{Medida, Ventana, SIN};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Per-tree outcomes of one test: (failed runs, passed runs) by tree.
type TreeOutcomes = BTreeMap<String, (usize, usize)>;

/// Per-test accumulation over the window: outcomes by tree,
/// runner-flagged, total seconds, failed trees.
type CaseHistory = (TreeOutcomes, bool, f64, BTreeSet<String>);

/// Slow tests shown per project.
pub const SLOW_SHOWN: usize = 10;

/// Latest runs with per-test data a slow test must still be slow in to earn
/// a notice: the window alone keeps blaming a test already made faster.
pub const RECENT_RUNS: usize = 10;

/// Object prefix of the `[encargo]` one slow/flaky test opens. The engine
/// closes it when the test stops showing up.
pub const OBJECT_PREFIX: &str = "gate-test:";

/// `estado_residual` key of the pass memory (`eventos.db`): the touch
/// resolved per bare test name with the tip that resolved it, the immutable
/// ancestry answers, and the last gate event id folded in.
pub const CLAVE_MEMORIA: &str = "gate-tests:memoria";

/// Most ancestry answers the memory keeps: a bounded cache, any entry may go.
const TOPE_PARES: usize = 4096;

/// One slow test: total seconds in the window and its share of the suite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlowTest {
    pub name: String,
    pub seconds: f64,
    pub share_percent: f64,
    /// The same share over the project's last [`RECENT_RUNS`] runs.
    pub recent_percent: f64,
}

/// One flaky test: failed runs in the window and the trees it failed on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlakyTest {
    pub name: String,
    pub failures: usize,
    pub trees: Vec<String>,
}

/// Per-project gate report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectReport {
    pub project: String,
    pub runs: usize,
    pub suite_s: f64,
    pub preparation_s: f64,
    pub queue_s: f64,
    pub slow: Vec<SlowTest>,
    pub flaky: Vec<FlakyTest>,
    /// Whether any run carried per-test times (`pruebas`).
    pub has_times: bool,
    pub no_data: Option<String>,
}

/// Thresholds of the per-test notices, from `[gate_tests]` (`proyecto.toml`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    pub slow_share_percent: f64,
    pub notify_flaky: bool,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            slow_share_percent: 5.0,
            notify_flaky: true,
        }
    }
}

impl From<&relay_config::proyecto::GateTestsCfg> for Thresholds {
    fn from(cfg: &relay_config::proyecto::GateTestsCfg) -> Self {
        Self {
            slow_share_percent: cfg.slow_share_percent,
            notify_flaky: cfg.notify_flaky,
        }
    }
}

/// Why a test earns an `[encargo]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Flaky,
    Slow,
}

/// One `[encargo]` to the PO: the test, the measurement and the fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub project: String,
    pub test: String,
    pub kind: NoticeKind,
    pub measurement: String,
    pub fix: String,
}

impl Notice {
    /// Tracking object of this notice: one per test, so the engine closes
    /// it when the test stops showing up and never repeats it while open.
    #[must_use]
    pub fn object(&self) -> String {
        format!("{OBJECT_PREFIX}{}:{test}", self.project, test = self.test)
    }

    /// The `[encargo]` body: names the test, the measurement and the fix.
    #[must_use]
    pub fn message(&self) -> String {
        let what = match self.kind {
            NoticeKind::Flaky => "flaky",
            NoticeKind::Slow => "slow",
        };
        format!(
            "[encargo] {test} is {what}: {measurement}. Fix: {fix}",
            test = self.test,
            measurement = self.measurement,
            fix = self.fix
        )
    }
}

fn fix_for(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::Flaky => {
            "make it deterministic (seed, clock, isolation); if it stays timing-dependent, split it or move it out of the gate"
        }
        NoticeKind::Slow => {
            "make it faster, split it, or move it out of the gate; no deadline, and not repeated while it stays slow"
        }
    }
}

fn as_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn as_str(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

/// Canonical key of a test name in either recorded shape: `pruebas` ids
/// (`class::name`) and `fallos` display names (`class > name`). A bare name
/// without a class keys on itself.
fn canonical_key(name: &str) -> String {
    if let Some((class, test)) = name.split_once(" > ") {
        return format!("{class}::{test}");
    }
    name.to_string()
}

/// Full-suite rows: a green one on a tree means every suite test passed on
/// it, which turns another run's failure on the same tree into flakiness.
/// The full gate records `modo` `completa`; legacy merge rows carry the
/// merge stage instead.
fn is_full_suite(row: &Value) -> bool {
    if row.get("modo").and_then(Value::as_str) == Some("completa") {
        return true;
    }
    matches!(
        row.get("etapa").and_then(Value::as_str),
        Some("mergear" | "mergear-total" | "main-post-merge")
    )
}

/// Green verdicts: the run passed what it covered.
fn is_green(row: &Value) -> bool {
    match row.get("resultado").and_then(Value::as_str) {
        // `verde` is the legacy value on historical rows; kept here only.
        Some(resultado) => {
            relay_core::resultado_gate::es_resultado_verde(resultado) || resultado == "verde"
        }
        None => false,
    }
}

/// One test case read from a row's `pruebas` entry.
struct Case {
    id: String,
    seconds: f64,
    failed: bool,
    flaky: bool,
}

fn cases_of(row: &Value) -> Vec<Case> {
    let list = relay_log::gate::pruebas_de(row);
    list.iter()
        .filter_map(|c| {
            let id = c.get("id").and_then(Value::as_str)?;
            if id.is_empty() {
                return None;
            }
            let status = c.get("status").and_then(Value::as_str).unwrap_or("");
            Some(Case {
                id: id.to_string(),
                seconds: c.get("seconds").and_then(Value::as_f64).unwrap_or(0.0),
                failed: matches!(status, "failed" | "error"),
                flaky: c.get("flaky").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

/// Whether a row without per-test detail still names failures.
fn has_named_failures(row: &Value) -> bool {
    row.get("fallos")
        .and_then(Value::as_array)
        .is_some_and(|fallos| {
            fallos
                .iter()
                .any(|f| f.as_str().is_some_and(|s| !s.is_empty()))
        })
}

/// Names with failure evidence in one gate row: failed/flaky case ids and
/// the display names under `fallos`, canonicalized. The analysis and the
/// memory warming ask for exactly the same set.
fn nombres_con_fallo(dato: &Value, out: &mut BTreeSet<String>) {
    for case in cases_of(dato) {
        if case.failed || case.flaky {
            out.insert(case.id);
        }
    }
    if let Some(fallos) = dato.get("fallos").and_then(Value::as_array) {
        for name in fallos.iter().filter_map(Value::as_str) {
            if !name.is_empty() {
                out.insert(canonical_key(name));
            }
        }
    }
}

/// Tree a run tested: the fusion tree when the run tested a fusion
/// (`fusion_tree`, the tree actually proven — the same commit over a
/// changed main is a different tested tree), else the gated tree, else
/// the commit. Grouping key only: ancestry checks use [`commit_of`],
/// because the tree is a git tree object and `merge-base --is-ancestor`
/// rejects it. `tree` keeps its meaning (the commit's own tree) for the
/// other readers that look rows up by it.
fn tree_of(row: &Value) -> String {
    for key in ["fusion_tree", "tree", "sha"] {
        let value = as_str(row.get(key));
        if !value.is_empty() {
            return value.to_string();
        }
    }
    String::new()
}

/// Commit a run tested: the row's head (`sha`, else `commit`). Empty when
/// the row carries only a tree: the caller then falls back to the tree
/// (fail-open, like before).
fn commit_of(row: &Value) -> String {
    for key in ["sha", "commit"] {
        let value = as_str(row.get(key));
        if !value.is_empty() {
            return value.to_string();
        }
    }
    String::new()
}

/// (suite, preparation) seconds of one row. New rows carry both keys;
/// older rows only carry `fases` (full gate) or nothing usable.
fn split_of(row: &Value) -> Option<(f64, f64)> {
    let suite = as_f64(row.get("suite_s")).or_else(|| {
        row.get("fases").and_then(Value::as_object).map(|fases| {
            (fases.values().filter_map(Value::as_f64).sum::<f64>() * 100.0).round() / 100.0
        })
    })?;
    let preparation = as_f64(row.get("preparacion_s")).or_else(|| {
        let total = as_f64(row.get("duracion_s")).unwrap_or(0.0);
        Some(((total - suite).max(0.0) * 100.0).round() / 100.0)
    })?;
    Some((suite, preparation))
}

/// Reason a row carries no per-test data: the recorded `sin_dato` first,
/// then the row motive.
fn no_data_reason(row: &Value) -> String {
    let direct = as_str(row.get("sin_dato"));
    if !direct.is_empty() {
        return direct.to_string();
    }
    let motive = as_str(row.get("motivo"));
    if !motive.is_empty() {
        return motive.to_string();
    }
    "no per-test data recorded in the window".to_string()
}

/// Group the window's gate rows by project. Cached rows (`resultado`
/// `cache`) ran no suite: the original run's row holds their data.
/// `vigente(test, rev)` says whether a failure of `test` at `rev` is
/// current (at or after the test's last touch); `rev` is the tested commit
/// when the row carries one, else the tree. Older commits still count as
/// runs, never as failures.
pub fn analyze(
    gates: &[Gate],
    window: &Ventana,
    vigente: &dyn Fn(&str, &str) -> bool,
) -> Vec<ProjectReport> {
    analyze_inner(gates, window, &|prueba, rev, _es_commit| {
        vigente(prueba, rev)
    })
}

/// [`analyze`] with the row's own answer to whether `rev` arrived as its
/// tested commit (`true`) or as the tree fallback (`false`): only a commit
/// can be absent from the repo, and only then does absence discount the
/// failure. The public [`analyze`] callback keeps its two-argument shape.
fn analyze_inner(
    gates: &[Gate],
    window: &Ventana,
    vigente: &dyn Fn(&str, &str, bool) -> bool,
) -> Vec<ProjectReport> {
    let mut projects: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for gate in gates {
        if !window.dentro(gate.ts) {
            continue;
        }
        if gate.texto("resultado") == "cache" {
            continue;
        }
        let project = gate.texto("proyecto");
        let project = if project.is_empty() {
            "sin proyecto"
        } else {
            project
        };
        projects
            .entry(project.to_string())
            .or_default()
            .push(&gate.dato);
    }
    projects
        .into_iter()
        .map(|(project, rows)| report_of(&project, &rows, vigente))
        .collect()
}

/// Bare test name: the token [`resolver_toque`] greps for, so ids sharing
/// it share the touch. Empty when the id carries no name.
fn desnudo(prueba: &str) -> &str {
    prueba.rsplit("::").next().unwrap_or(prueba).trim()
}

/// How resolving a test's last touch ended. `git grep` answers "no file
/// names this test" with exit 1 and nothing on stderr — the same empty
/// detail [`relay_git::ancestro`] reads as a plain "no" — while any real
/// git failure carries a message. That difference separates "the test no
/// longer exists" from "git did not answer".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToqueResolucion {
    /// Last commit that mentions the test.
    Encontrado(String),
    /// No file in the tree names the test: it does not exist any more.
    NoExiste,
    /// Git could not answer (a failure with a message, or no commit yet
    /// touches the files that name it): callers count, never hide.
    Desconocido,
}

/// Resolve `prueba`'s touch without deciding anything: the one place that
/// reads git's "no match" (exit 1, empty detail) apart from a real error.
fn resolver_toque(git: &dyn relay_git::Git, repo: &Path, prueba: &str) -> ToqueResolucion {
    let bare = desnudo(prueba);
    if bare.is_empty() {
        return ToqueResolucion::Desconocido;
    }
    let lista = match git.correr(repo, &["grep", "-l", "--", bare]) {
        Ok(lista) => lista,
        Err(relay_git::Error::Git { detalle, .. }) if detalle.trim().is_empty() => {
            return ToqueResolucion::NoExiste;
        }
        Err(_) => return ToqueResolucion::Desconocido,
    };
    let mut archivos: Vec<&str> = lista
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if archivos.is_empty() {
        return ToqueResolucion::NoExiste;
    }
    archivos.sort_unstable();
    archivos.dedup();
    archivos.truncate(64);
    let mut args = vec!["log", "--format=%H", "-n", "1", "--"];
    args.extend(archivos);
    match git.correr(repo, &args) {
        Ok(salida) => {
            let sha = salida.lines().next().map(str::trim).unwrap_or("");
            if sha.is_empty() {
                ToqueResolucion::Desconocido
            } else {
                ToqueResolucion::Encontrado(sha.to_string())
            }
        }
        Err(_) => ToqueResolucion::Desconocido,
    }
}

/// How ancestry between a touch and a tested revision ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ancestria {
    /// The revision is the touch or descends from it.
    Vigente,
    /// Both commits exist and the revision predates the touch.
    Anterior,
    /// The tested commit is not in this clone at all.
    CommitAusente,
    /// Git could not answer, or the revision is a tree fallback.
    Desconocida,
}

/// Ancestry of `toque` in `rev`, telling a commit absent from the repo
/// apart from a git error: `merge-base` fails on both, so an error against
/// a tested commit (`es_commit`) is settled by `rev-parse --verify -q`,
/// whose exit 1 with empty detail means "not a commit here" while any
/// other failure carries a message. A tree fallback never asks: rows
/// without a commit behave as before. The one place this rule lives,
/// read by [`MemoriaToques::vigente`].
fn resolver_ancestria(
    git: &dyn relay_git::Git,
    repo: &Path,
    toque: &str,
    rev: &str,
    es_commit: bool,
) -> Ancestria {
    if toque == rev {
        return Ancestria::Vigente;
    }
    match relay_git::ancestro(git, repo, toque, rev) {
        Ok(true) => Ancestria::Vigente,
        Ok(false) => Ancestria::Anterior,
        Err(_) => {
            if !es_commit {
                return Ancestria::Desconocida;
            }
            let buscado = format!("{rev}^{{commit}}");
            match git.correr(repo, &["rev-parse", "--verify", "-q", &buscado]) {
                Ok(_) => Ancestria::Desconocida,
                Err(relay_git::Error::Git { detalle, .. }) if detalle.trim().is_empty() => {
                    Ancestria::CommitAusente
                }
                Err(_) => Ancestria::Desconocida,
            }
        }
    }
}

/// One bare test name's resolution, with the repo tip that resolved it.
/// `inexistente` marks the definitive "git grep finds no such test":
/// entries stored before it existed carry `false`, so their bare `None`
/// touch reads back as what it was — an answer git may have owed to an
/// error, never a definitive "gone" — and is resolved again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ToqueResuelto {
    punta: String,
    toque: Option<String>,
    #[serde(default)]
    inexistente: bool,
}

/// Memory the notice pass keeps between runs, stored under
/// [`CLAVE_MEMORIA`] in the event store: a touch is resolved once per bare
/// name and repo tip, and an ancestry answer between two commits never
/// changes. Gate rows fold in once, from the last event id on, so a name
/// already resolved at the same tip never runs git again.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct MemoriaToques {
    #[serde(default)]
    ultimo_id: i64,
    #[serde(default)]
    toques: BTreeMap<String, ToqueResuelto>,
    #[serde(default)]
    pares: BTreeMap<String, bool>,
    /// Objects of the slow tests already told and still slow in the window.
    #[serde(default)]
    slow_told: BTreeSet<String>,
    /// Repo tip of the pass in flight: not stored, set by [`Self::ubicar`].
    #[serde(skip)]
    punta: String,
    /// Whether anything changed since it was read.
    #[serde(skip)]
    sucia: bool,
}

impl MemoriaToques {
    /// Reads the memory from its stored JSON; anything unreadable is empty
    /// (a cache never fails the pass).
    #[must_use]
    pub fn de_texto(texto: &str) -> Self {
        serde_json::from_str(texto).unwrap_or_default()
    }

    /// The memory as stored JSON: entries resolved without a tip only lived
    /// in the pass, so they are not written.
    #[must_use]
    pub fn a_texto(&self) -> String {
        let mut copia = self.clone();
        copia.toques.retain(|_, t| !t.punta.is_empty());
        serde_json::to_string(&copia).unwrap_or_default()
    }

    /// Points the memory at the repo tip of this pass: entries carry their
    /// own tip, so only those resolved at this same one answer without git.
    pub fn ubicar(&mut self, punta: &str) {
        self.punta = punta.to_string();
    }

    /// Event id of the last gate row folded in.
    #[must_use]
    pub fn ultimo_id(&self) -> i64 {
        self.ultimo_id
    }

    /// Whether anything changed since it was read: only then is it written.
    #[must_use]
    pub fn sucia(&self) -> bool {
        self.sucia
    }

    /// Objects of the slow tests already told.
    #[must_use]
    pub fn slow_told(&self) -> &BTreeSet<String> {
        &self.slow_told
    }

    /// Records that the slow test behind `object` was told.
    pub fn tell_slow(&mut self, object: String) {
        self.sucia |= self.slow_told.insert(object);
    }

    /// Forgets the told tests that are no longer slow in the window, so a
    /// later regression is told again.
    pub fn keep_slow(&mut self, slow: &BTreeSet<String>) {
        let before = self.slow_told.len();
        self.slow_told.retain(|object| slow.contains(object));
        self.sucia |= self.slow_told.len() != before;
    }

    /// Folds the gate rows after the last processed id (oldest first) into
    /// the memory, resolving only the names with failure evidence.
    pub fn adelantar(&mut self, git: &dyn relay_git::Git, repo: &Path, filas: &[(i64, Value)]) {
        if self.punta.is_empty() {
            return;
        }
        for (id, fila) in filas {
            if *id <= self.ultimo_id {
                continue;
            }
            let mut nombres = BTreeSet::new();
            nombres_con_fallo(fila, &mut nombres);
            for prueba in nombres {
                let _ = self.toque(git, repo, &prueba);
            }
            self.ultimo_id = (*id).max(self.ultimo_id);
            self.sucia = true;
        }
    }

    /// Touch of `prueba` at the current tip: the stored answer when it was
    /// resolved at this same tip, else git (and stored for the next pass).
    pub fn toque(&mut self, git: &dyn relay_git::Git, repo: &Path, prueba: &str) -> Option<String> {
        match self.toque_resuelto(git, repo, prueba) {
            ToqueResolucion::Encontrado(toque) => Some(toque),
            ToqueResolucion::NoExiste | ToqueResolucion::Desconocido => None,
        }
    }

    /// Resolution of `prueba` at the current tip, as [`ToqueResolucion`]
    /// keeps "the test is gone" apart from "git did not answer": a stored
    /// definitive answer (a touch, or a test grep no longer finds) answers
    /// at this same tip without git; an answer that came from a git error
    /// is never stored as definitive, so the next ask goes to git again.
    /// Legacy entries (a stored `None` from before the distinction) fall
    /// through and are resolved again.
    pub fn toque_resuelto(
        &mut self,
        git: &dyn relay_git::Git,
        repo: &Path,
        prueba: &str,
    ) -> ToqueResolucion {
        let bare = desnudo(prueba).to_string();
        if bare.is_empty() {
            return ToqueResolucion::Desconocido;
        }
        if let Some(resuelto) = self.toques.get(&bare) {
            if !self.punta.is_empty() && resuelto.punta == self.punta {
                if resuelto.inexistente {
                    return ToqueResolucion::NoExiste;
                }
                if let Some(toque) = &resuelto.toque {
                    return ToqueResolucion::Encontrado(toque.clone());
                }
                // Stored without proof either way: resolve it again below.
            }
        }
        let resolucion = resolver_toque(git, repo, prueba);
        if !self.punta.is_empty() {
            let guardado = match &resolucion {
                ToqueResolucion::Encontrado(toque) => Some(ToqueResuelto {
                    punta: self.punta.clone(),
                    toque: Some(toque.clone()),
                    inexistente: false,
                }),
                ToqueResolucion::NoExiste => Some(ToqueResuelto {
                    punta: self.punta.clone(),
                    toque: None,
                    inexistente: true,
                }),
                // An answer born of a git error is not definitive: the
                // next pass asks git again instead of trusting it.
                ToqueResolucion::Desconocido => None,
            };
            if let Some(guardado) = guardado {
                self.toques.insert(bare, guardado);
                self.sucia = true;
            }
        }
        resolucion
    }

    /// Whether `prueba` definitively no longer exists at the current tip
    /// (the point-1 criterion, asked of the memory): a git error answers
    /// `false`, so it closes nothing.
    pub fn ya_no_existe(&mut self, git: &dyn relay_git::Git, repo: &Path, prueba: &str) -> bool {
        matches!(
            self.toque_resuelto(git, repo, prueba),
            ToqueResolucion::NoExiste
        )
    }

    /// Whether `rev` is at or after `toque`: a settled ancestry answer
    /// (current or earlier, both commits present) is memoized forever,
    /// because ancestry between two fixed commits never changes. Answers
    /// born of git errors are not stored: an absent commit may be fetched
    /// later, and an unanswered one may yet answer — both count or
    /// discount only for this ask (fail-open, never hide, on a doubt).
    pub fn vigente(
        &mut self,
        git: &dyn relay_git::Git,
        repo: &Path,
        toque: &str,
        rev: &str,
        es_commit: bool,
    ) -> bool {
        if toque == rev {
            return true;
        }
        let clave = format!("{toque} {rev}");
        if let Some(v) = self.pares.get(&clave) {
            return *v;
        }
        let (valor, definitiva) = match resolver_ancestria(git, repo, toque, rev, es_commit) {
            Ancestria::Vigente => (true, true),
            Ancestria::Anterior => (false, true),
            Ancestria::CommitAusente => (false, false),
            Ancestria::Desconocida => (true, false),
        };
        if definitiva {
            if self.pares.len() >= TOPE_PARES {
                if let Some(primera) = self.pares.keys().next().cloned() {
                    self.pares.remove(&primera);
                }
            }
            self.pares.insert(clave, valor);
            self.sucia = true;
        }
        valor
    }
}

/// [`analyze`] over a checkout: failures count only when the tested
/// commit is at or after each test's last touch. Only tests with failure
/// evidence (a failed run, a runner flag, a named `fallo`) resolve a
/// touch, shared by the ids carrying the same bare name, because
/// [`report_of`] never asks about a test that always passed. Ancestry
/// answers are memoized inside this pass only. Rows with no commit fall
/// back to the tree (fail-open). A test git no longer finds and a failure
/// whose tested commit is absent from the repo do not count (a
/// runner-flagged failure follows the same rule, in [`report_of`]); a git
/// doubt still counts. No repo counts everything, like before.
pub fn analyze_en(
    gates: &[Gate],
    window: &Ventana,
    git: &dyn relay_git::Git,
    repo: Option<&Path>,
) -> Vec<ProjectReport> {
    analyze_con(gates, window, git, repo, &mut MemoriaToques::default())
}

/// [`analyze_en`] with the pass memory: the same reports, but a touch or an
/// ancestry answer already resolved is not asked of git again.
pub fn analyze_con(
    gates: &[Gate],
    window: &Ventana,
    git: &dyn relay_git::Git,
    repo: Option<&Path>,
    memoria: &mut MemoriaToques,
) -> Vec<ProjectReport> {
    let Some(repo) = repo else {
        return analyze(gates, window, &|_, _| true);
    };
    let mut pruebas = BTreeSet::new();
    for gate in gates {
        nombres_con_fallo(&gate.dato, &mut pruebas);
    }
    // One resolution per bare name: ids sharing it share the answer.
    let mut resueltos: BTreeMap<String, ToqueResolucion> = BTreeMap::new();
    let mut toques: BTreeMap<String, ToqueResolucion> = BTreeMap::new();
    for prueba in pruebas {
        let bare = desnudo(&prueba).to_string();
        let toque = resueltos
            .entry(bare)
            .or_insert_with(|| memoria.toque_resuelto(git, repo, &prueba))
            .clone();
        toques.insert(prueba, toque);
    }
    let memoria = std::cell::RefCell::new(memoria);
    analyze_inner(
        gates,
        window,
        &|prueba, rev, es_commit| match toques.get(prueba) {
            // A test git no longer finds does not count; a git doubt does.
            None | Some(ToqueResolucion::Desconocido) => true,
            Some(ToqueResolucion::NoExiste) => false,
            Some(ToqueResolucion::Encontrado(toque)) => memoria
                .borrow_mut()
                .vigente(git, repo, toque, rev, es_commit),
        },
    )
}

/// Share of the suite each test took over the last [`RECENT_RUNS`] rows that
/// carry per-test data. A test absent from them has no share.
fn recent_shares(rows: &[&Value]) -> BTreeMap<String, f64> {
    let mut latest: Vec<(&Value, Vec<Case>)> = rows
        .iter()
        .map(|row| (*row, cases_of(row)))
        .filter(|(_, cases)| !cases.is_empty())
        .collect();
    latest.sort_by(|(a, _), (b, _)| as_str(a.get("inicio")).cmp(as_str(b.get("inicio"))));
    let mut suite_s = 0.0;
    let mut seconds: BTreeMap<String, f64> = BTreeMap::new();
    for (row, cases) in latest.into_iter().rev().take(RECENT_RUNS) {
        suite_s += split_of(row).map_or(0.0, |(suite, _)| suite);
        for case in cases {
            *seconds.entry(case.id).or_default() += case.seconds;
        }
    }
    if suite_s <= 0.0 {
        return BTreeMap::new();
    }
    seconds.values_mut().for_each(|s| *s = *s / suite_s * 100.0);
    seconds
}

fn report_of(
    project: &str,
    rows: &[&Value],
    vigente: &dyn Fn(&str, &str, bool) -> bool,
) -> ProjectReport {
    let mut suite_s = 0.0;
    let mut preparation_s = 0.0;
    let mut queue_s = 0.0;
    // (tree, test) -> history over the window.
    let mut per_case: BTreeMap<String, CaseHistory> = BTreeMap::new();
    // Failures named by rows without per-test detail (`fallos` display
    // names): (tree, canonical test) -> failed runs.
    let mut named_failures: BTreeMap<(String, String), usize> = BTreeMap::new();
    // Trees with a green full-suite run: every suite test passed on them.
    let mut green_full: BTreeSet<String> = BTreeSet::new();
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    let mut with_data = 0;
    for row in rows {
        queue_s += as_f64(row.get("espera_s")).unwrap_or(0.0);
        if let Some((suite, preparation)) = split_of(row) {
            suite_s += suite;
            preparation_s += preparation;
        }
        let tree = tree_of(row);
        // Ancestry runs on the commit: the tree is a git tree object and
        // `merge-base --is-ancestor` rejects it. Rows with no commit fall
        // back to the tree (fail-open).
        let commit = commit_of(row);
        let es_commit = !commit.is_empty();
        let rev = if commit.is_empty() { &tree } else { &commit };
        let cases = cases_of(row);
        if cases.is_empty() {
            *reasons.entry(no_data_reason(row)).or_insert(0) += 1;
            if is_full_suite(row) && is_green(row) && !has_named_failures(row) {
                green_full.insert(tree.clone());
            }
        } else {
            with_data += 1;
        }
        for case in &cases {
            let entry = per_case.entry(case.id.clone()).or_default();
            let counts = entry.0.entry(tree.clone()).or_insert((0, 0));
            if case.failed {
                // Old commits still count as runs (the pass leg below), never
                // as failures: a pre-fix failure cannot make the test flaky.
                if vigente(&case.id, rev, es_commit) {
                    counts.0 += 1;
                    entry.3.insert(tree.clone());
                }
            } else {
                counts.1 += 1;
            }
            if case.flaky && vigente(&case.id, rev, es_commit) {
                entry.1 = true;
            }
            entry.2 += case.seconds;
        }
        if cases.is_empty() {
            if let Some(fallos) = row.get("fallos").and_then(Value::as_array) {
                for name in fallos.iter().filter_map(Value::as_str) {
                    if name.is_empty() {
                        continue;
                    }
                    let test = canonical_key(name);
                    if vigente(&test, rev, es_commit) {
                        *named_failures.entry((tree.clone(), test)).or_insert(0) += 1;
                    }
                }
            }
        }
    }
    let round2 = |v: f64| (v * 100.0).round() / 100.0;
    let recent = recent_shares(rows);
    // Tests with per-test times only: named-only failures carry no seconds
    // and must not pollute the slow ranking.
    let mut detailed: BTreeSet<String> = BTreeSet::new();
    for row in rows {
        for case in cases_of(row) {
            detailed.insert(case.id);
        }
    }
    let mut slow: Vec<SlowTest> = per_case
        .iter()
        .filter(|(name, _)| detailed.contains(*name))
        .map(|(name, (_, _, seconds, _))| SlowTest {
            name: name.clone(),
            seconds: round2(*seconds),
            share_percent: if suite_s > 0.0 {
                round2(*seconds / suite_s * 100.0)
            } else {
                0.0
            },
            recent_percent: round2(recent.get(name).copied().unwrap_or(0.0)),
        })
        .collect();
    slow.sort_by(|a, b| {
        b.seconds
            .partial_cmp(&a.seconds)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    slow.truncate(SLOW_SHOWN);
    // Named failures fold into the same histories: a failure on a tree with
    // a green full-suite run (or a passing run) is flaky, with or without
    // per-test detail.
    for ((tree, test), count) in &named_failures {
        let entry = per_case.entry(test.clone()).or_default();
        let counts = entry.0.entry(tree.clone()).or_insert((0, 0));
        counts.0 += count;
        entry.3.insert(tree.clone());
    }
    let mut flaky: Vec<FlakyTest> = Vec::new();
    for (name, (per_tree, flagged, _, trees)) in &per_case {
        let same_tree = per_tree.iter().any(|(tree, (failed, passed))| {
            *failed > 0 && (*passed > 0 || green_full.contains(tree))
        });
        if *flagged || same_tree {
            flaky.push(FlakyTest {
                name: name.clone(),
                failures: per_tree.values().map(|(failed, _)| *failed).sum(),
                trees: trees.iter().cloned().collect(),
            });
        }
    }
    flaky.sort_by(|a, b| a.name.cmp(&b.name));
    let no_data = if with_data == 0 && flaky.is_empty() {
        reasons
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .map(|(reason, _)| reason)
    } else {
        None
    };
    ProjectReport {
        project: project.to_string(),
        runs: rows.len(),
        suite_s: round2(suite_s),
        preparation_s: round2(preparation_s),
        queue_s: round2(queue_s),
        slow,
        flaky,
        has_times: with_data > 0,
        no_data,
    }
}

/// An open `[encargo]` covering one gate test, with the evidence it was
/// sent for: the test and the failed trees, read from the commitment's
/// `hechos` JSON (`{"prueba": ..., "corridas": [...]}`). Rows opened before
/// the evidence was recorded carry neither: object-only, like before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvisoAbierto {
    pub objeto: String,
    pub prueba: Option<String>,
    pub corridas: BTreeSet<String>,
}

impl AvisoAbierto {
    /// Legacy shape: only the object is known.
    #[must_use]
    pub fn solo_objeto(objeto: &str) -> Self {
        Self {
            objeto: objeto.to_string(),
            prueba: None,
            corridas: BTreeSet::new(),
        }
    }

    /// Parse from a commitment's `hechos` JSON; anything unreadable is
    /// legacy (object-only).
    #[must_use]
    pub fn de_hechos(objeto: &str, hechos: Option<&str>) -> Self {
        let mut abierto = Self::solo_objeto(objeto);
        let Some(h) = hechos else {
            return abierto;
        };
        let v: Value = serde_json::from_str(h).unwrap_or(Value::Null);
        if let Some(prueba) = v.get("prueba").and_then(Value::as_str) {
            if !prueba.is_empty() {
                abierto.prueba = Some(prueba.to_string());
            }
        }
        if let Some(corridas) = v.get("corridas").and_then(Value::as_array) {
            abierto.corridas = corridas
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
        }
        abierto
    }

    /// Merge another row's evidence into this one: the union of announced
    /// runs and the first known test name. Several rows on one object
    /// (duplicates from before one-open-per-object) cover together what any
    /// of them announced.
    pub fn absorber(&mut self, otro: &Self) {
        if self.prueba.is_none() {
            self.prueba.clone_from(&otro.prueba);
        }
        self.corridas.extend(otro.corridas.iter().cloned());
    }

    /// Whether every run in `corridas` was already announced for `prueba`:
    /// nothing in it is fresh evidence.
    #[must_use]
    pub fn cubre(&self, prueba: &str, corridas: &[String]) -> bool {
        self.prueba.as_deref() == Some(prueba)
            && corridas
                .iter()
                .all(|corrida| self.corridas.contains(corrida))
    }

    /// Facts to store on the commitment when its notice goes out.
    #[must_use]
    pub fn hechos(&self) -> String {
        serde_json::json!({
            "prueba": self.prueba,
            "corridas": self.corridas.iter().collect::<Vec<_>>(),
        })
        .to_string()
    }
}

/// Flaky notices the analysis earns under `thresholds`: a new flaky test (or
/// the same test on new runs). A flaky test with an `[encargo]` that already announced every run
/// it shows never repeats: only a run nobody was told about is fresh
/// evidence (a run that left the window is not new). Nothing without data.
pub fn plan(
    report: &ProjectReport,
    thresholds: &Thresholds,
    abiertos: &BTreeMap<String, AvisoAbierto>,
) -> Vec<Notice> {
    if report.no_data.is_some() {
        return Vec::new();
    }
    let mut notices = Vec::new();
    if thresholds.notify_flaky {
        for flaky in &report.flaky {
            let notice = Notice {
                project: report.project.clone(),
                test: flaky.name.clone(),
                kind: NoticeKind::Flaky,
                measurement: format!(
                    "failed {} run{} on {}",
                    flaky.failures,
                    if flaky.failures == 1 { "" } else { "s" },
                    flaky.trees.join(", ")
                ),
                fix: fix_for(NoticeKind::Flaky).to_string(),
            };
            let repetido = match abiertos.get(&notice.object()) {
                None => false,
                // Legacy rows carry no evidence: the object alone suppresses.
                Some(abierto) if abierto.prueba.is_none() => true,
                Some(abierto) => abierto.cubre(&flaky.name, &flaky.trees),
            };
            if !repetido {
                notices.push(notice);
            }
        }
    }
    notices.sort_by_key(|a| a.object());
    notices
}

/// Tests at or above their share of the suite over the whole window: each one
/// with whether its latest runs still are.
fn slow_in_window<'a>(
    report: &'a ProjectReport,
    thresholds: &'a Thresholds,
) -> impl Iterator<Item = (Notice, bool)> + 'a {
    report
        .slow
        .iter()
        .filter(|slow| slow.share_percent >= thresholds.slow_share_percent)
        .map(|slow| {
            let notice = Notice {
                project: report.project.clone(),
                test: slow.name.clone(),
                kind: NoticeKind::Slow,
                measurement: format!(
                    "{:.2} s total, {:.1} % of the suite, {:.1} % in the last {RECENT_RUNS} runs",
                    slow.seconds, slow.share_percent, slow.recent_percent
                ),
                fix: fix_for(NoticeKind::Slow).to_string(),
            };
            (notice, slow.recent_percent >= thresholds.slow_share_percent)
        })
}

/// Objects of the tests that are slow over the window: what
/// [`MemoriaToques::keep_slow`] keeps as told.
#[must_use]
pub fn slow_objects(report: &ProjectReport, thresholds: &Thresholds) -> BTreeSet<String> {
    slow_in_window(report, thresholds)
        .map(|(notice, _)| notice.object())
        .collect()
}

/// Slow notices the analysis earns: tests at or above their share both over
/// the window and in the latest runs, not in `told` yet.
#[must_use]
pub fn plan_slow(
    report: &ProjectReport,
    thresholds: &Thresholds,
    told: &BTreeSet<String>,
) -> Vec<Notice> {
    slow_in_window(report, thresholds)
        .filter(|(notice, recent)| *recent && !told.contains(&notice.object()))
        .map(|(notice, _)| notice)
        .collect()
}

/// Open `gate-test:` objects whose test is not flaky any more: the engine
/// closes them. A slow notice opens none.
pub fn stale_objects(
    reports: &[ProjectReport],
    thresholds_for: &dyn Fn(&str) -> Thresholds,
    open: &BTreeSet<String>,
) -> Vec<String> {
    let mut current = BTreeSet::new();
    for report in reports {
        for notice in plan(report, &thresholds_for(&report.project), &BTreeMap::new()) {
            current.insert(notice.object());
        }
    }
    open.iter()
        .filter(|o| o.starts_with(OBJECT_PREFIX) && !current.contains(*o))
        .cloned()
        .collect()
}

/// One table row per project: the time split, the slow tests and the
/// flaky ones, or `sin dato` with the reason.
pub fn measures(reports: &[ProjectReport], window: &Ventana) -> Vec<Medida> {
    reports
        .iter()
        .map(|report| {
            let total = report.suite_s + report.preparation_s + report.queue_s;
            let split = if total > 0.0 {
                let share = |part: f64| format!("{:.1} %", part / total * 100.0);
                format!(
                    "runs {} · suite {:.2} s ({}) · preparation {:.2} s ({}) · queue {:.2} s ({})",
                    report.runs,
                    report.suite_s,
                    share(report.suite_s),
                    report.preparation_s,
                    share(report.preparation_s),
                    report.queue_s,
                    share(report.queue_s),
                )
            } else {
                format!(
                    "runs {} · gate time {SIN}: no runs with split data",
                    report.runs
                )
            };
            let valor = match &report.no_data {
                Some(reason) => format!("{split} · tests {SIN}: {reason}"),
                None => {
                    let slow = if report.slow.is_empty() {
                        if report.has_times {
                            "slow: none".to_string()
                        } else {
                            format!("slow {SIN}: no per-test times in the window")
                        }
                    } else {
                        let names: Vec<String> = report
                            .slow
                            .iter()
                            .map(|s| {
                                format!("{} {:.2} s ({:.1} %)", s.name, s.seconds, s.share_percent)
                            })
                            .collect();
                        format!("slow top{}: {}", report.slow.len(), names.join("; "))
                    };
                    let flaky = if report.flaky.is_empty() {
                        "flaky: none".to_string()
                    } else {
                        let names: Vec<String> = report
                            .flaky
                            .iter()
                            .map(|f| {
                                format!(
                                    "{} failed {} on {}",
                                    f.name,
                                    f.failures,
                                    f.trees.join(", ")
                                )
                            })
                            .collect();
                        format!("flaky: {}", names.join("; "))
                    };
                    format!("{split} · {slow} · {flaky}")
                }
            };
            Medida::nueva(
                &format!("9. Gate tests — {}", report.project),
                valor,
                "gate events in eventos.db (fases, suite_s, preparacion_s, espera_s, pruebas)",
                format!(
                    "gate runs of {} in the window (n={})",
                    report.project, report.runs
                ),
                window,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn gate(ts: &str, dato: Value) -> Gate {
        Gate {
            ts: super::super::fecha::Ts::parse(ts),
            dato,
        }
    }

    fn row(tree: &str, espera: f64, fases: &[(&str, f64)], pruebas: Value) -> Value {
        let suite: f64 = fases.iter().map(|(_, s)| s).sum();
        json!({
            "proyecto": "demo",
            "tree": tree,
            "sha": tree,
            "resultado": "ok",
            "espera_s": espera,
            "duracion_s": (suite + 2.0).round(),
            "suite_s": suite,
            "preparacion_s": 2.0,
            "fases": fases.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<String, Value>>(),
            "pruebas": pruebas,
        })
    }

    fn case(id: &str, seconds: f64, status: &str, flaky: bool) -> Value {
        json!({"id": id, "seconds": seconds, "status": status, "flaky": flaky})
    }

    /// A row that tested a fusion: same commit tree, `fusion_tree` set.
    fn con_fusion(mut fila: Value, fusion_tree: &str) -> Value {
        fila.as_object_mut().expect("row is an object").insert(
            "fusion_tree".to_string(),
            Value::from(fusion_tree.to_string()),
        );
        fila
    }

    fn window() -> Ventana {
        Ventana::nueva(
            7,
            super::super::fecha::Ts::parse("2026-12-15T00:00:00Z").unwrap(),
        )
    }

    /// Git double that counts every call it forwards.
    struct Contador {
        falso: relay_git::arbol::FalsoGit,
        llamadas: std::cell::Cell<usize>,
    }

    impl Contador {
        fn con(respuestas: &[(&str, Result<&str, &str>)]) -> Self {
            let mut falso = relay_git::arbol::FalsoGit::default();
            for (args, salida) in respuestas {
                falso = falso.con(args, *salida);
            }
            Self {
                falso,
                llamadas: std::cell::Cell::new(0),
            }
        }

        fn llamadas(&self) -> usize {
            self.llamadas.get()
        }
    }

    impl relay_git::Git for Contador {
        fn correr(
            &self,
            repo: &std::path::Path,
            args: &[&str],
        ) -> Result<String, relay_git::Error> {
            self.llamadas.set(self.llamadas.get() + 1);
            self.falso.correr(repo, args)
        }
    }

    #[test]
    fn same_tree_fail_then_pass_is_flaky() {
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 10.0)],
                    json!([
                        case("m::slow", 9.0, "passed", false),
                        case("m::wobbly", 1.0, "failed", false)
                    ]),
                ),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 8.0)],
                    json!([
                        case("m::slow", 7.0, "passed", false),
                        case("m::wobbly", 1.0, "passed", false)
                    ]),
                ),
            ),
        ];
        let reports = analyze(&gates, &window(), &|_, _| true);
        assert_eq!(reports.len(), 1);
        let report = &reports[0];
        assert_eq!(report.runs, 2);
        assert_eq!(report.suite_s, 18.0);
        assert_eq!(report.flaky.len(), 1);
        assert_eq!(report.flaky[0].name, "m::wobbly");
        assert_eq!(report.flaky[0].failures, 1);
        assert_eq!(report.flaky[0].trees, vec!["tree-a".to_string()]);
        assert!(report.no_data.is_none());
    }

    /// FLAKY-ARBOL-PROBADO: same commit tree, different fusion trees
    /// (main moved between deliveries), red then green is NOT flaky:
    /// the code proven was different.
    #[test]
    fn same_commit_tree_different_fusion_trees_is_not_flaky() {
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                con_fusion(
                    row(
                        "tree-a",
                        1.0,
                        &[("suite", 10.0)],
                        json!([case("m::wobbly", 1.0, "failed", false)]),
                    ),
                    "fusion-tree-1",
                ),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                con_fusion(
                    row(
                        "tree-a",
                        1.0,
                        &[("suite", 8.0)],
                        json!([case("m::wobbly", 1.0, "passed", false)]),
                    ),
                    "fusion-tree-2",
                ),
            ),
        ];
        let reports = analyze(&gates, &window(), &|_, _| true);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].runs, 2);
        assert!(
            reports[0].flaky.is_empty(),
            "different fusion trees are different tested code: {:?}",
            reports[0].flaky
        );
    }

    /// FLAKY-ARBOL-PROBADO: same fusion tree, red then green IS flaky.
    #[test]
    fn same_fusion_tree_fail_then_pass_is_flaky() {
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                con_fusion(
                    row(
                        "tree-a",
                        1.0,
                        &[("suite", 10.0)],
                        json!([case("m::wobbly", 1.0, "failed", false)]),
                    ),
                    "fusion-tree-1",
                ),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                con_fusion(
                    row(
                        "tree-a",
                        1.0,
                        &[("suite", 8.0)],
                        json!([case("m::wobbly", 1.0, "passed", false)]),
                    ),
                    "fusion-tree-1",
                ),
            ),
        ];
        let reports = analyze(&gates, &window(), &|_, _| true);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].flaky.len(), 1);
        assert_eq!(reports[0].flaky[0].name, "m::wobbly");
        assert_eq!(reports[0].flaky[0].trees, vec!["fusion-tree-1".to_string()]);
    }

    #[test]
    fn runner_flagged_case_is_flaky_without_a_second_run() {
        let gates = vec![gate(
            "2026-12-14T10:00:00Z",
            row(
                "tree-a",
                1.0,
                &[("suite", 10.0)],
                json!([case("m::retry", 4.0, "passed", true)]),
            ),
        )];
        let reports = analyze(&gates, &window(), &|_, _| true);
        assert_eq!(reports[0].flaky.len(), 1);
        assert_eq!(reports[0].flaky[0].name, "m::retry");
    }

    #[test]
    fn slow_share_and_threshold_gate_the_notice() {
        let gates = vec![gate(
            "2026-12-14T10:00:00Z",
            row(
                "tree-a",
                1.0,
                &[("suite", 100.0)],
                json!([
                    case("m::hog", 90.0, "passed", false),
                    case("m::quick", 1.0, "passed", false)
                ]),
            ),
        )];
        let reports = analyze(&gates, &window(), &|_, _| true);
        let report = &reports[0];
        assert_eq!(report.slow[0].name, "m::hog");
        assert_eq!(report.slow[0].share_percent, 90.0);
        let told = BTreeSet::new();
        let thresholds = Thresholds {
            slow_share_percent: 5.0,
            notify_flaky: true,
        };
        let notices = plan_slow(report, &thresholds, &told);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, NoticeKind::Slow);
        assert_eq!(notices[0].object(), "gate-test:demo:m::hog");
        assert!(notices[0].message().contains("m::hog"));
        // A stricter threshold earns no notice.
        let strict = Thresholds {
            slow_share_percent: 95.0,
            notify_flaky: false,
        };
        assert!(plan_slow(report, &strict, &told).is_empty());
    }

    /// Runs of `m::hog`, one per hour, each taking `seconds` of a 100 s suite.
    fn hog_runs(seconds: &[f64]) -> Vec<Gate> {
        seconds
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let inicio = format!("2026-12-14T{i:02}:00:00Z");
                let mut dato = row(
                    &format!("tree-{i}"),
                    1.0,
                    &[("suite", 100.0)],
                    json!([case("m::hog", *s, "passed", false)]),
                );
                dato["inicio"] = json!(inicio);
                gate(&inicio, dato)
            })
            .collect()
    }

    #[test]
    fn a_test_already_made_faster_earns_no_slow_notice() {
        let thresholds = Thresholds::default();
        let told = BTreeSet::new();
        // Ten slow runs, then ten fast ones: the window still averages 11 %.
        let mut seconds = vec![20.0; RECENT_RUNS];
        seconds.extend(vec![2.0; RECENT_RUNS]);
        let fixed = analyze(&hog_runs(&seconds), &window(), &|_, _| true);
        assert_eq!(fixed[0].slow[0].share_percent, 11.0);
        assert_eq!(fixed[0].slow[0].recent_percent, 2.0);
        assert!(plan_slow(&fixed[0], &thresholds, &told).is_empty());
        // The same runs in reverse are a regression: it is told.
        seconds.reverse();
        let slower = analyze(&hog_runs(&seconds), &window(), &|_, _| true);
        assert_eq!(slower[0].slow[0].recent_percent, 20.0);
        assert_eq!(plan_slow(&slower[0], &thresholds, &told).len(), 1);
    }

    #[test]
    fn a_slow_test_is_told_once_until_it_leaves_the_window_share() {
        let thresholds = Thresholds::default();
        let slow = analyze(&hog_runs(&[90.0]), &window(), &|_, _| true);
        let mut memoria = MemoriaToques::default();
        for notice in plan_slow(&slow[0], &thresholds, memoria.slow_told()) {
            memoria.tell_slow(notice.object());
        }
        assert!(memoria.sucia());
        // It survives the store, and a slow window keeps it told.
        let mut memoria = MemoriaToques::de_texto(&memoria.a_texto());
        memoria.keep_slow(&slow_objects(&slow[0], &thresholds));
        assert!(!memoria.sucia());
        assert!(plan_slow(&slow[0], &thresholds, memoria.slow_told()).is_empty());
        // Fast again: forgotten, so a later regression is told.
        let fast = analyze(&hog_runs(&[1.0]), &window(), &|_, _| true);
        memoria.keep_slow(&slow_objects(&fast[0], &thresholds));
        assert!(memoria.slow_told().is_empty());
        assert_eq!(
            plan_slow(&slow[0], &thresholds, memoria.slow_told()).len(),
            1
        );
    }

    #[test]
    fn a_slow_only_object_goes_stale() {
        let slow = analyze(&hog_runs(&[90.0]), &window(), &|_, _| true);
        let open: BTreeSet<String> = BTreeSet::from(["gate-test:demo:m::hog".to_string()]);
        assert_eq!(
            stale_objects(&slow, &|_| Thresholds::default(), &open),
            vec!["gate-test:demo:m::hog".to_string()]
        );
        let gone = analyze(&[], &window(), &|_, _| true);
        assert_eq!(
            stale_objects(&gone, &|_| Thresholds::default(), &open),
            vec!["gate-test:demo:m::hog".to_string()]
        );
    }

    #[test]
    fn project_without_junit_says_sin_dato() {
        let gates = vec![gate(
            "2026-12-14T10:00:00Z",
            json!({
                "proyecto": "bare",
                "tree": "t",
                "sha": "t",
                "resultado": "rojo",
                "espera_s": 3.0,
                "duracion_s": 5,
                "motivo": "sin-resultados",
                "sin_dato": "junit declared and not generated",
            }),
        )];
        let reports = analyze(&gates, &window(), &|_, _| true);
        assert_eq!(reports.len(), 1);
        assert_eq!(
            reports[0].no_data.as_deref(),
            Some("junit declared and not generated")
        );
        assert!(plan(&reports[0], &Thresholds::default(), &BTreeMap::new()).is_empty());
    }

    #[test]
    fn named_failure_plus_green_full_suite_is_flaky_without_detail() {
        let red = json!({
            "proyecto": "demo",
            "tree": "tree-a",
            "sha": "tree-a",
            "resultado": "rojo",
            "modo": "completa",
            "etapa": "mergear",
            "espera_s": 1.0,
            "duracion_s": 60,
            "fallos": ["pkg > wobbly"],
        });
        let green = json!({
            "proyecto": "demo",
            "tree": "tree-a",
            "sha": "tree-a",
            "resultado": "ok",
            "modo": "completa",
            "etapa": "mergear",
            "espera_s": 1.0,
            "duracion_s": 60,
            "fallos": [],
        });
        let gates = vec![
            gate("2026-12-14T10:00:00Z", red),
            gate("2026-12-14T12:00:00Z", green),
        ];
        let reports = analyze(&gates, &window(), &|_, _| true);
        assert_eq!(reports[0].flaky.len(), 1);
        assert_eq!(reports[0].flaky[0].name, "pkg::wobbly");
        assert_eq!(reports[0].flaky[0].failures, 1);
        assert!(!reports[0].has_times);
        assert!(reports[0].no_data.is_none());
        assert!(reports[0].slow.is_empty());
        let notices = plan(&reports[0], &Thresholds::default(), &BTreeMap::new());
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, NoticeKind::Flaky);
    }

    #[test]
    fn named_failure_without_a_green_full_run_is_not_flaky() {
        let red = json!({
            "proyecto": "demo",
            "tree": "tree-a",
            "sha": "tree-a",
            "resultado": "rojo",
            "modo": "incremental",
            "etapa": "entrega",
            "espera_s": 1.0,
            "duracion_s": 60,
            "fallos": ["pkg > wobbly"],
        });
        let gates = vec![gate("2026-12-14T10:00:00Z", red)];
        let reports = analyze(&gates, &window(), &|_, _| true);
        assert!(reports[0].flaky.is_empty());
        assert!(plan(&reports[0], &Thresholds::default(), &BTreeMap::new()).is_empty());
    }

    #[test]
    fn failures_before_the_last_touch_are_runs_not_flakes() {
        // Same fail-then-pass shape as `same_tree_fail_then_pass_is_flaky`,
        // but both trees predate the test's last touch: the failures are
        // stale (pre-fix), so the test is NOT flaky — yet both runs count.
        // The runner flag on an old tree is stale evidence too.
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                row(
                    "tree-old",
                    1.0,
                    &[("suite", 10.0)],
                    json!([
                        case("m::wobbly", 1.0, "failed", false),
                        case("m::retry", 4.0, "passed", true),
                    ]),
                ),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                row(
                    "tree-old",
                    1.0,
                    &[("suite", 8.0)],
                    json!([
                        case("m::wobbly", 1.0, "passed", false),
                        case("m::retry", 4.0, "passed", false),
                    ]),
                ),
            ),
        ];
        let reports = analyze(&gates, &window(), &|_, tree| tree == "tree-new");
        assert_eq!(reports[0].runs, 2, "old trees still count as runs");
        assert!(
            reports[0].flaky.is_empty(),
            "pre-fix failures are never flaky: {:?}",
            reports[0].flaky
        );
        // The slow gate is not what this test probes: mute it.
        let thresholds = Thresholds {
            slow_share_percent: 100.0,
            notify_flaky: true,
        };
        assert!(plan(&reports[0], &thresholds, &BTreeMap::new()).is_empty());
        // The same evidence on a current tree IS flaky.
        let fresh = analyze(&gates, &window(), &|_, _| true);
        assert_eq!(fresh[0].flaky.len(), 2);
    }

    #[test]
    fn same_runs_open_suppresses_new_runs_reopen() {
        // Flaky on tree-a with an open commitment covering that same test
        // and run set: no notice. The same test failing on new runs is fresh
        // evidence: it fires again.
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 10.0)],
                    json!([case("m::wobbly", 1.0, "failed", false)]),
                ),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 8.0)],
                    json!([case("m::wobbly", 1.0, "passed", false)]),
                ),
            ),
        ];
        let reports = analyze(&gates, &window(), &|_, _| true);
        let report = &reports[0];
        assert_eq!(report.flaky.len(), 1);
        let objeto = "gate-test:demo:m::wobbly".to_string();
        let covered = |corridas: &[&str]| {
            BTreeMap::from([(
                objeto.clone(),
                AvisoAbierto {
                    objeto: objeto.clone(),
                    prueba: Some("m::wobbly".to_string()),
                    corridas: corridas.iter().map(ToString::to_string).collect(),
                },
            )])
        };
        assert!(
            plan(report, &Thresholds::default(), &covered(&["tree-a"])).is_empty(),
            "same object, test and runs open: nothing"
        );
        // The stored facts round-trip, like `pasar` writes and reads them.
        let stored = covered(&["tree-a"])[&objeto].hechos();
        assert_eq!(
            AvisoAbierto::de_hechos(&objeto, Some(&stored)),
            covered(&["tree-a"])[&objeto]
        );
        let notices = plan(report, &Thresholds::default(), &covered(&["tree-old"]));
        assert_eq!(notices.len(), 1, "new runs are fresh evidence");
        assert_eq!(notices[0].object(), objeto);
        // Legacy rows without evidence keep the object-only suppression.
        let legacy: BTreeMap<String, AvisoAbierto> =
            BTreeMap::from([(objeto.clone(), AvisoAbierto::solo_objeto(&objeto))]);
        assert!(plan(report, &Thresholds::default(), &legacy).is_empty());
    }

    #[test]
    fn announced_runs_cover_and_only_a_new_run_fires() {
        // The same test fails on two trees. An aviso that already named both
        // silences it; one that named runs no longer in the window still
        // covers what is left (nothing is fresh); a tree nobody was told
        // about is fresh evidence.
        let par = |tree: &str| {
            [
                gate(
                    "2026-12-14T10:00:00Z",
                    row(
                        tree,
                        1.0,
                        &[("suite", 10.0)],
                        json!([case("m::wobbly", 1.0, "failed", false)]),
                    ),
                ),
                gate(
                    "2026-12-14T11:00:00Z",
                    row(
                        tree,
                        1.0,
                        &[("suite", 10.0)],
                        json!([case("m::wobbly", 1.0, "passed", false)]),
                    ),
                ),
            ]
        };
        let mut gates = Vec::new();
        gates.extend(par("tree-a"));
        gates.extend(par("tree-b"));
        let reports = analyze(&gates, &window(), &|_, _| true);
        let report = &reports[0];
        assert_eq!(
            report.flaky[0].trees,
            vec!["tree-a".to_string(), "tree-b".to_string()]
        );
        let objeto = "gate-test:demo:m::wobbly".to_string();
        let open = |corridas: &[&str]| {
            BTreeMap::from([(
                objeto.clone(),
                AvisoAbierto {
                    objeto: objeto.clone(),
                    prueba: Some("m::wobbly".to_string()),
                    corridas: corridas.iter().map(ToString::to_string).collect(),
                },
            )])
        };
        assert!(
            plan(report, &Thresholds::default(), &open(&["tree-a", "tree-b"])).is_empty(),
            "every run already announced: nothing new"
        );
        assert!(
            plan(
                report,
                &Thresholds::default(),
                &open(&["tree-a", "tree-b", "tree-c"])
            )
            .is_empty(),
            "an announced run that left the window is not fresh evidence"
        );
        let nuevas = plan(report, &Thresholds::default(), &open(&["tree-a"]));
        assert_eq!(nuevas.len(), 1, "tree-b is fresh evidence");
        assert_eq!(nuevas[0].object(), objeto);
    }

    #[test]
    fn commit_ancestry_decides_not_the_tree_object() {
        // Production shape R1 missed: the row's `tree` is a git tree
        // object, so `merge-base --is-ancestor <touch> <tree>` errors out
        // and the fail-open counts the failure. Ancestry must run on the
        // row's commit (`sha`). The fake answers like real git: a tree is
        // not a commit, and the tested commit predates the touch.
        use relay_git::arbol::FalsoGit;
        use std::path::Path;
        let repo = Path::new("/tmp/no-repo");
        let git = FalsoGit::default()
            .con("grep -l -- wobbly", Ok("tests/test_wobbly.py\n"))
            .con(
                "log --format=%H -n 1 -- tests/test_wobbly.py",
                Ok("touch-commit\n"),
            )
            .con("merge-base --is-ancestor touch-commit old-commit", Err(""))
            .con(
                "merge-base --is-ancestor touch-commit tree-old",
                Err("error: tree-old is not a commit"),
            );
        fn prod_row(tree: &str, commit: &str, status: &str) -> Value {
            json!({
                "proyecto": "demo",
                "tree": tree,
                "sha": commit,
                "resultado": "ok",
                "espera_s": 1.0,
                "duracion_s": 12.0,
                "suite_s": 10.0,
                "preparacion_s": 2.0,
                "fases": {"suite": 10.0},
                "pruebas": [case("m::wobbly", 1.0, status, false)],
            })
        }
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                prod_row("tree-old", "old-commit", "failed"),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                prod_row("tree-old", "old-commit", "passed"),
            ),
        ];
        let reports = analyze_en(&gates, &window(), &git, Some(repo));
        assert_eq!(reports[0].runs, 2, "old commits still count as runs");
        assert!(
            reports[0].flaky.is_empty(),
            "a failure on a commit older than the touch is never flaky: {:?}",
            reports[0].flaky
        );
        // A row with only a tree and no commit still counts (fail-open):
        // git cannot answer ancestry on a tree object.
        let tree_only = vec![
            gate(
                "2026-12-14T10:00:00Z",
                json!({
                    "proyecto": "demo",
                    "tree": "tree-old",
                    "resultado": "ok",
                    "espera_s": 1.0,
                    "duracion_s": 12.0,
                    "suite_s": 10.0,
                    "preparacion_s": 2.0,
                    "fases": {"suite": 10.0},
                    "pruebas": [case("m::wobbly", 1.0, "failed", false)],
                }),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                json!({
                    "proyecto": "demo",
                    "tree": "tree-old",
                    "resultado": "ok",
                    "espera_s": 1.0,
                    "duracion_s": 12.0,
                    "suite_s": 10.0,
                    "preparacion_s": 2.0,
                    "fases": {"suite": 10.0},
                    "pruebas": [case("m::wobbly", 1.0, "passed", false)],
                }),
            ),
        ];
        let open = analyze_en(&tree_only, &window(), &git, Some(repo));
        assert_eq!(open[0].flaky.len(), 1, "tree-only rows fail open");
    }

    #[test]
    fn touch_resolution_covers_only_failing_tests() {
        // Regression lock for the per-close cost: a window full of passing
        // tests must not cost a git call each. Only the failing test
        // resolves a touch (one `grep` plus one `log`) and answers ancestry
        // once per (touch, rev) pair.
        let git = Contador::con(&[
            ("grep -l -- wobbly", Ok("tests/test_wobbly.py\n")),
            (
                "log --format=%H -n 1 -- tests/test_wobbly.py",
                Ok("touch-commit\n"),
            ),
            ("merge-base --is-ancestor touch-commit tree-a", Ok("")),
        ]);
        let mut failing = vec![case("m::wobbly", 1.0, "failed", false)];
        let mut passing = vec![case("m::wobbly", 1.0, "passed", false)];
        for i in 0..200 {
            failing.push(case(&format!("m::steady{i:03}"), 1.0, "passed", false));
            passing.push(case(&format!("m::steady{i:03}"), 1.0, "passed", false));
        }
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                row("tree-a", 1.0, &[("suite", 10.0)], json!(failing)),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                row("tree-a", 1.0, &[("suite", 10.0)], json!(passing)),
            ),
        ];
        let reports = analyze_en(
            &gates,
            &window(),
            &git,
            Some(std::path::Path::new("/tmp/no-repo")),
        );
        assert_eq!(reports[0].flaky.len(), 1);
        assert_eq!(reports[0].flaky[0].name, "m::wobbly");
        // The passing tests still rank slow: the cut only skips their git
        // lookups, never their measurements.
        assert!(reports[0].slow.iter().any(|s| s.name == "m::steady000"));
        assert!(
            git.llamadas() <= 4,
            "one grep, one log and memoized ancestry, not one pass per passing test: {}",
            git.llamadas()
        );
    }

    #[test]
    fn memory_resolves_each_name_once_per_tip_and_keeps_ancestry() {
        // One failing id on tree-a and one passing run of it: the failure is
        // flaky, and only it resolves a touch and an ancestry answer.
        let git = Contador::con(&[
            ("grep -l -- wobbly", Ok("tests/test_wobbly.py\n")),
            (
                "log --format=%H -n 1 -- tests/test_wobbly.py",
                Ok("touch-commit\n"),
            ),
            ("merge-base --is-ancestor touch-commit tree-a", Ok("")),
        ]);
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 10.0)],
                    json!([case("m::wobbly", 1.0, "failed", false)]),
                ),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 8.0)],
                    json!([case("m::wobbly", 1.0, "passed", false)]),
                ),
            ),
        ];
        let repo = std::path::Path::new("/tmp/no-repo");
        let mut memoria = MemoriaToques::de_texto("");
        memoria.ubicar("tip-1");
        let primero = analyze_con(&gates, &window(), &git, Some(repo), &mut memoria);
        assert_eq!(primero[0].flaky.len(), 1);
        let tras_primero = git.llamadas();
        assert_eq!(tras_primero, 3, "grep, log and one ancestry");
        // Same tip, same book: nothing goes to git again, and the notices
        // are exactly the ones without memory.
        let segundo = analyze_con(&gates, &window(), &git, Some(repo), &mut memoria);
        assert_eq!(segundo, primero, "same notices for the same input");
        let tras_segundo = git.llamadas();
        assert_eq!(tras_segundo, tras_primero, "same tip: no git at all");
        // A new tip re-resolves the touch, but ancestry between two fixed
        // commits never changes: it stays answered.
        memoria.ubicar("tip-2");
        let tercero = analyze_con(&gates, &window(), &git, Some(repo), &mut memoria);
        assert_eq!(tercero, primero);
        let tras_tercero = git.llamadas();
        assert_eq!(
            tras_tercero - tras_segundo,
            2,
            "grep and log on the new tip, no ancestry"
        );
        // The memory changes nothing about the reports: same book, no memory.
        assert_eq!(analyze_en(&gates, &window(), &git, Some(repo)), primero);
        println!(
            "git calls: first pass {tras_primero}, same tip {}, new tip {}, no memory {}",
            tras_segundo - tras_primero,
            tras_tercero - tras_segundo,
            git.llamadas() - tras_tercero
        );
    }

    #[test]
    fn memory_folds_each_row_once() {
        let git = Contador::con(&[
            ("grep -l -- wobbly", Ok("f\n")),
            ("log --format=%H -n 1 -- f", Ok("touch\n")),
        ]);
        let filas = vec![
            (
                7,
                json!({"pruebas": [case("m::wobbly", 1.0, "failed", false)]}),
            ),
            (
                8,
                json!({"pruebas": [case("m::steady", 1.0, "passed", false)]}),
            ),
        ];
        let mut memoria = MemoriaToques::de_texto("");
        memoria.ubicar("tip-1");
        memoria.adelantar(&git, std::path::Path::new("/tmp/no-repo"), &filas);
        assert_eq!(git.llamadas(), 2, "only the failing name resolves");
        assert_eq!(memoria.ultimo_id(), 8);
        // Nothing new: nothing goes to git.
        memoria.adelantar(&git, std::path::Path::new("/tmp/no-repo"), &filas);
        assert_eq!(git.llamadas(), 2, "rows fold in once");
        // The stored memory round-trips through its JSON.
        let vuelta = MemoriaToques::de_texto(&memoria.a_texto());
        assert!(vuelta.a_texto().contains("wobbly"));
        assert!(vuelta.a_texto().contains("tip-1"));
    }

    #[test]
    fn deleted_test_failures_do_not_count() {
        // `git grep` exits 1 with empty detail when no file names the
        // test: the double answers like real git, `Err("")`. Red and green
        // over the same tree, plus a runner-flagged case: none of it earns
        // a notice for a test that no longer exists.
        let git = Contador::con(&[("grep -l -- fantasma", Err(""))]);
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 1000.0)],
                    json!([
                        case("m::fantasma", 1.0, "failed", false),
                        case("m::fantasma", 1.0, "passed", true),
                    ]),
                ),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 1000.0)],
                    json!([case("m::fantasma", 1.0, "passed", false)]),
                ),
            ),
        ];
        let reports = analyze_en(
            &gates,
            &window(),
            &git,
            Some(std::path::Path::new("/tmp/no-repo")),
        );
        assert_eq!(reports[0].runs, 2, "the runs still count");
        assert!(
            reports[0].flaky.is_empty(),
            "a deleted test's old failures are not flaky: {:?}",
            reports[0].flaky
        );
        assert!(
            plan(&reports[0], &Thresholds::default(), &BTreeMap::new()).is_empty(),
            "no notice for a deleted test"
        );
    }

    #[test]
    fn missing_commit_failures_do_not_count() {
        // The tested commit is absent from this clone: `merge-base` fails
        // and `rev-parse --verify -q` settles it (exit 1, empty detail).
        // Red and green over the same tree earn no notice; the same shape
        // with the commit present still does.
        fn prod_row(status: &str) -> Value {
            json!({
                "proyecto": "demo",
                "tree": "tree-a",
                "sha": "commit-ausente",
                "resultado": "ok",
                "espera_s": 1.0,
                "duracion_s": 1002.0,
                "suite_s": 1000.0,
                "preparacion_s": 2.0,
                "fases": {"suite": 1000.0},
                "pruebas": [case("m::wobbly", 1.0, status, false)],
            })
        }
        let gates = vec![
            gate("2026-12-14T10:00:00Z", prod_row("failed")),
            gate("2026-12-14T12:00:00Z", prod_row("passed")),
        ];
        let repo = std::path::Path::new("/tmp/no-repo");
        let ausente = Contador::con(&[
            ("grep -l -- wobbly", Ok("tests/test_wobbly.py\n")),
            (
                "log --format=%H -n 1 -- tests/test_wobbly.py",
                Ok("touch-commit\n"),
            ),
            (
                "merge-base --is-ancestor touch-commit commit-ausente",
                Err("fatal: Not a valid commit name commit-ausente"),
            ),
            ("rev-parse --verify -q commit-ausente^{commit}", Err("")),
        ]);
        let reports = analyze_en(&gates, &window(), &ausente, Some(repo));
        assert_eq!(reports[0].runs, 2, "the runs still count");
        assert!(
            reports[0].flaky.is_empty(),
            "a failure on a commit absent from the repo is not flaky: {:?}",
            reports[0].flaky
        );
        assert!(
            plan(&reports[0], &Thresholds::default(), &BTreeMap::new()).is_empty(),
            "no notice for a missing commit"
        );
        // Control: commit present and descended from the touch counts.
        let presente = Contador::con(&[
            ("grep -l -- wobbly", Ok("tests/test_wobbly.py\n")),
            (
                "log --format=%H -n 1 -- tests/test_wobbly.py",
                Ok("touch-commit\n"),
            ),
            (
                "merge-base --is-ancestor touch-commit commit-ausente",
                Ok(""),
            ),
        ]);
        let reports = analyze_en(&gates, &window(), &presente, Some(repo));
        assert_eq!(reports[0].flaky.len(), 1, "a present commit still counts");
        assert_eq!(reports[0].flaky[0].name, "m::wobbly");
    }

    #[test]
    fn memory_keeps_gone_apart_from_unanswered() {
        // The pass memory distinguishes "no existe" from "git no
        // respondió" and never stores an error-born answer as definitive:
        // an unanswered name is asked of git again, a definitively gone
        // one answers from memory (and round-trips), and a legacy stored
        // `None` still reads — then is resolved again.
        let repo = std::path::Path::new("/tmp/no-repo");
        let git_error =
            Contador::con(&[("grep -l -- fantasma", Err("fatal: not a git repository"))]);
        let mut memoria = MemoriaToques::de_texto("");
        memoria.ubicar("tip-1");
        assert_eq!(memoria.toque(&git_error, repo, "m::fantasma"), None);
        assert_eq!(memoria.toque(&git_error, repo, "m::fantasma"), None);
        assert_eq!(
            git_error.llamadas(),
            2,
            "an error-born answer is asked again, not stored as definitive"
        );

        let git_gone = Contador::con(&[("grep -l -- fantasma", Err(""))]);
        let mut memoria = MemoriaToques::de_texto("");
        memoria.ubicar("tip-1");
        assert_eq!(memoria.toque(&git_gone, repo, "m::fantasma"), None);
        assert_eq!(memoria.toque(&git_gone, repo, "m::fantasma"), None);
        assert_eq!(
            git_gone.llamadas(),
            1,
            "a definitive gone answers from memory"
        );
        let mut vuelta = MemoriaToques::de_texto(&memoria.a_texto());
        vuelta.ubicar("tip-1");
        let sin_respuestas = Contador::con(&[]);
        assert_eq!(vuelta.toque(&sin_respuestas, repo, "m::fantasma"), None);
        assert_eq!(
            sin_respuestas.llamadas(),
            0,
            "the stored gone round-trips without git"
        );

        // Legacy shape, written before the distinction existed.
        let mut legado = MemoriaToques::de_texto(
            r#"{"ultimo_id":0,"toques":{"fantasma":{"punta":"tip-1","toque":null}},"pares":{}}"#,
        );
        legado.ubicar("tip-1");
        let git_gone = Contador::con(&[("grep -l -- fantasma", Err(""))]);
        assert_eq!(legado.toque(&git_gone, repo, "m::fantasma"), None);
        assert_eq!(
            git_gone.llamadas(),
            1,
            "a legacy stored None is resolved again, not trusted"
        );
    }

    #[test]
    fn git_doubt_still_counts_absence_does_not() {
        // The doubt/absence line, in the one place it lives: a real git
        // error (on the grep, or on ancestry with the commit present)
        // still counts the failure; only a definitive absence discounts.
        let repo = std::path::Path::new("/tmp/no-repo");
        let gates = vec![
            gate(
                "2026-12-14T10:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 10.0)],
                    json!([case("m::wobbly", 1.0, "failed", false)]),
                ),
            ),
            gate(
                "2026-12-14T12:00:00Z",
                row(
                    "tree-a",
                    1.0,
                    &[("suite", 8.0)],
                    json!([case("m::wobbly", 1.0, "passed", false)]),
                ),
            ),
        ];
        let git_error = Contador::con(&[("grep -l -- wobbly", Err("fatal: not a git repository"))]);
        let reports = analyze_en(&gates, &window(), &git_error, Some(repo));
        assert_eq!(reports[0].flaky.len(), 1, "a grep error still counts");
        assert_eq!(reports[0].flaky[0].name, "m::wobbly");

        let git_ancestry_error = Contador::con(&[
            ("grep -l -- wobbly", Ok("tests/test_wobbly.py\n")),
            (
                "log --format=%H -n 1 -- tests/test_wobbly.py",
                Ok("touch-commit\n"),
            ),
            (
                "merge-base --is-ancestor touch-commit tree-a",
                Err("fatal: not a git repository"),
            ),
            ("rev-parse --verify -q tree-a^{commit}", Ok("tree-a\n")),
        ]);
        let reports = analyze_en(&gates, &window(), &git_ancestry_error, Some(repo));
        assert_eq!(
            reports[0].flaky.len(),
            1,
            "an ancestry error with the commit present still counts"
        );
    }
}
