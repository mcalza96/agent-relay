//! Delivery gate: run the declared `gate_entrega` phases and build the book row.
//!
//! Ports the declared path of `scripts/gate/runner.py::_gate_incremental`
//! (GATE-DELIVER-NATIVE). Pure over caller-owned values except [`run_phases`],
//! which spawns through [`crate::runner::correr`]. Git, config and files stay
//! with the caller (`dev_worktree entregar`, the merge queue).

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::junit::Summary;
use crate::runner::{self, Corrida};
use crate::Error;
use relay_config::proyecto::ProyectoConfig;

/// Error when the project declares no JUnit: the gate gives no verdict.
pub const NO_JUNIT: &str =
    "gate sin junit: declara junit = \"reports/junit.xml\" en .agent-relay/proyecto.toml \
     y emite un JUnit con la suite; sin resultados el gate no da veredicto";

/// [`NO_JUNIT`] naming the tree the config was read from (`origen`).
#[must_use]
pub fn no_junit(origen: &str) -> String {
    format!("{NO_JUNIT} (config read from tree {origen})")
}

/// The config of the judged tree: the versioned `proyecto.toml` of `rev`
/// (the worktree of the commit at delivery, the merge F at merge), never
/// the checkout of main. A tree without it falls back to
/// the checkout config (local-only projects keep today's behaviour).
/// Returns the config and where it was read from. The tree's text parses
/// tolerantly: keys this binary does not know yet are ignored at any depth,
/// so a new key and the field that reads it can land in one commit
/// (GATE-CONFIG-HEAD; the strict validation lives in a `relay-config` test
/// over this repo's own `proyecto.toml`, run with the head's code).
pub fn config_del_arbol(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    rev: &str,
) -> Result<(ProyectoConfig, String), Error> {
    let ruta = relay_config::proyecto::RUTA_CONFIG;
    if let Ok(texto) = git.correr(project, &["show", &format!("{rev}:{ruta}")]) {
        let origen = format!("{rev}:{ruta}");
        let config = relay_config::proyecto::desde_texto_tolerante(&texto, Path::new(&origen))
            .map_err(|e| Error::Refused(e.to_string()))?;
        return Ok((config, origen));
    }
    let config = relay_config::proyecto::leer(project).map_err(fail)?;
    Ok((config, format!("checkout {}", project.display())))
}

/// What the machine decides of a gate over `config`, the config of the judged
/// tree: `project`'s `local.toml` applies here and nowhere earlier.
pub struct Maquina {
    /// `[resources]` environment of every phase.
    pub env: BTreeMap<String, String>,
    pub warnings: Vec<String>,
    /// `[estado]` of the gate tree.
    pub state: crate::tree::State,
}

/// The [`Maquina`] of one run: the single way every gate (delivery, merge,
/// precheck, the dev's selection) resolves its environment. Phases, JUnit
/// and caps keep coming from `config`.
pub fn maquina(project: &Path, config: &ProyectoConfig) -> Result<Maquina, Error> {
    let local = relay_config::local::con_local(config, project)
        .map_err(|e| Error::Refused(e.to_string()))?;
    let (env, warnings) = relay_config::proyecto::cache_env(&local);
    Ok(Maquina {
        env,
        warnings,
        state: crate::tree::State::from_config(local.estado.as_ref())?,
    })
}

/// Gate-defining keys whose values differ between `main` and the judged
/// tree: the gate commands, the JUnit, what the gate selects, excuses or
/// runs over the tree, and the gate thresholds.
#[must_use]
pub fn claves_gate_cambiadas(main: &ProyectoConfig, arbol: &ProyectoConfig) -> Vec<String> {
    let mut claves = Vec::new();
    let mut cambia = |clave: &str, difiere: bool| {
        if difiere {
            claves.push(clave.to_string());
        }
    };
    cambia("gate", main.gate != arbol.gate);
    cambia("gate_entrega", main.gate_entrega != arbol.gate_entrega);
    cambia("junit", main.junit != arbol.junit);
    cambia("seleccion", main.seleccion != arbol.seleccion);
    cambia("tests_arbol", main.tests_arbol != arbol.tests_arbol);
    cambia(
        "fallos_conocidos",
        main.fallos_conocidos != arbol.fallos_conocidos,
    );
    cambia(
        "topes.gate_tope_s",
        main.topes.gate_tope_s.to_bits() != arbol.topes.gate_tope_s.to_bits(),
    );
    cambia(
        "topes.pt_fallos_max",
        main.topes.pt_fallos_max.to_bits() != arbol.topes.pt_fallos_max.to_bits(),
    );
    cambia(
        "topes.pt_test_max_s",
        main.topes.pt_test_max_s.to_bits() != arbol.topes.pt_test_max_s.to_bits(),
    );
    claves
}

/// The lock-rule refusal (rule 4): a changed gate key needs the
/// `candados-ok` authorization over this head — the same seal that covers
/// deleted assertions — and the refusal names every changed key.
#[must_use]
pub fn rechazo_candado(claves: &[String], candados_ok: Option<&str>) -> Option<String> {
    if claves.is_empty() || candados_ok.is_some_and(|m| !m.trim().is_empty()) {
        return None;
    }
    Some(format!(
        "gate config changed vs main ({}): the merge requires the candados-ok \
         authorization on this head",
        claves.join(", ")
    ))
}

/// [`rechazo_candado`] over two judged revisions: `main` against `arbol`.
pub fn rechazo_candado_gate(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    main: &str,
    arbol: &str,
    candados_ok: Option<&str>,
) -> Result<Option<String>, Error> {
    let (cfg_main, _) = config_del_arbol(git, project, main)?;
    let (cfg_arbol, _) = config_del_arbol(git, project, arbol)?;
    Ok(rechazo_candado(
        &claves_gate_cambiadas(&cfg_main, &cfg_arbol),
        candados_ok,
    ))
}

/// [`rechazo_candado_gate`] over what the PR itself changes: its merge base
/// with `main` against `head`. A PR behind main carries main's older gate
/// config without changing it; comparing `head` with `main` would charge it
/// main's own advance (CANDADO-GATE-SOLO-PR). Without a merge base it falls
/// back to `main`, the stricter reading.
pub fn rechazo_candado_pr(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    main: &str,
    head: &str,
    candados_ok: Option<&str>,
) -> Result<Option<String>, Error> {
    let base =
        relay_git::base_de_trabajo(git, project, main, head).unwrap_or_else(|| main.to_string());
    rechazo_candado_gate(git, project, &base, head, candados_ok)
}

/// [`rechazo_candado_gate`] over a whole merge batch: every fusion of the
/// first-parent chain `origen..tip` against the one before it, each under
/// the seal of its own PR (its second parent). The last PR's seal never
/// covers a key an earlier PR changed.
fn rechazo_candado_lote(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    origen: &str,
    tip: &str,
    sellos: &BTreeMap<String, String>,
) -> Result<Option<String>, Error> {
    let cadena = git
        .correr(
            project,
            &[
                "rev-list",
                "--first-parent",
                "--parents",
                "--reverse",
                &format!("{origen}..{tip}"),
            ],
        )
        .map_err(fail)?;
    for eslabon in cadena.lines() {
        let ids: Vec<&str> = eslabon.split_whitespace().collect();
        let [fusion, previa, resto @ ..] = ids.as_slice() else {
            return Err(fail(format!("batch chain without a parent: {eslabon}")));
        };
        let sello = resto.first().and_then(|head| sellos.get(*head));
        let rechazo =
            rechazo_candado_gate(git, project, previa, fusion, sello.map(String::as_str))?;
        if rechazo.is_some() {
            return Ok(rechazo);
        }
    }
    Ok(None)
}

/// Motive of a run without results (JUnit missing, invalid or empty).
pub const NO_RESULTS: &str =
    "gate incremental sin resultados: JUnit declarado ausente, inválido o vacío";

/// Configuration error: a phase names `GATE_BASE`/`GATE_HEAD` without `$`.
pub const BARE_GATE_VAR: &str =
    "gate_entrega nombra la variable sin $: usa $GATE_BASE..$GATE_HEAD (el gate las exporta como entorno)";

/// The first `GATE_BASE`/`GATE_HEAD` in `command` not read as a variable
/// (`$GATE_BASE` or `${GATE_BASE}`): git gets the literal word and the
/// selection runs on nothing (MEC_OP 12-11, from the presets).
#[must_use]
pub fn bare_gate_var(command: &str) -> Option<&'static str> {
    ["GATE_BASE", "GATE_HEAD"].into_iter().find(|name| {
        command.match_indices(name).any(|(i, _)| {
            let before = command[..i].chars().next_back();
            let after = command[i + name.len()..].chars().next();
            !matches!(before, Some('$' | '{'))
                && !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
    })
}

/// Motive of a green delivery whose selection ran no test: the full suite
/// decides at merge.
pub const EMPTY_SELECTION: &str = "seleccion-vacia";

/// Motive of a full run aborted because its PR was merged or closed
/// mid-run (GATE-CANCELA-MERGEADA): infrastructure, never a verdict, and
/// the queue does not retry it (`cola_reintento` reads this motive).
pub const PR_MERGEADA: &str = "pr-mergeada";

/// Motive of a full run aborted because its merge row was withdrawn
/// mid-run: infrastructure, never a verdict.
pub const FILA_RETIRADA: &str = "fila-retirada";

/// Detail of a run aborted at a phase boundary because PR `pr` is no
/// longer open: names the PR, like every other gate refusal.
#[must_use]
pub fn motivo_pr_mergeada(pr: u64) -> String {
    format!(
        "{PR_MERGEADA}: PR #{pr} ya no está abierta (mergeada o cerrada fuera de la cola): \
         gate cancelado sin veredicto"
    )
}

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

/// What a gate run means for the queue row that asked for it.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Green,
    /// The tree is red: a failing test, or a phase that exits red on its own
    /// (code that does not compile leaves no results and is still red).
    Red {
        failures: Vec<String>,
        detail: String,
    },
    /// The tree is refused before any test ([`Error::Refused`]).
    Refused(String),
    /// Infrastructure cut the run: past the timeout, or no results.
    Interrupted(String),
    /// Low free disk stopped the run before it started
    /// ([`Error::DiscoBajo`]): the machine's condition, never a verdict
    /// on the tree, so the queue row waits for space instead of closing.
    DiscoBajo {
        detalle: String,
        libre_gb: f64,
        min_gb: f64,
    },
    /// Infrastructure failed around the run: git, the event store.
    Error(String),
}

impl Verdict {
    /// The one reading of a gate result, shared by the delivery lane and the
    /// merge lane: only what the tree itself caused is `Red` or `Refused`.
    #[must_use]
    pub fn of(result: Result<Outcome, Error>) -> Self {
        match result {
            Ok(Outcome::Ok) => Verdict::Green,
            Ok(Outcome::Red { failures, detail }) => Verdict::Red { failures, detail },
            Ok(Outcome::Timeout { detail }) => Verdict::Interrupted(detail),
            Ok(Outcome::NoResults { detail }) => Verdict::Interrupted(format!(
                "{}: {detail}",
                crate::cola_reintento::SIN_RESULTADOS
            )),
            Err(Error::Refused(detail)) => Verdict::Refused(detail),
            Err(
                e @ Error::DiscoBajo {
                    libre_gb, min_gb, ..
                },
            ) => Verdict::DiscoBajo {
                detalle: e.to_string(),
                libre_gb,
                min_gb,
            },
            Err(e) => Verdict::Error(e.to_string()),
        }
    }
}

/// Phases of a gate command: a list is one phase per element.
///
/// A table entry `{ cmd = "...", quick = ... }` runs its command like a
/// plain string (the gate runs every phase; `entregar` runs the quick ones
/// early in the worktree).
#[must_use]
pub fn phases(command: &Value) -> Vec<String> {
    match command {
        Value::String(s) => vec![s.clone()],
        Value::Array(items) => items.iter().filter_map(fase_cmd).collect(),
        _ => Vec::new(),
    }
}

/// The command of one phase entry: a plain string or a `{ cmd }` table.
fn fase_cmd(item: &Value) -> Option<String> {
    match item {
        Value::String(s) => Some(s.clone()),
        Value::Object(m) => m.get("cmd")?.as_str().map(str::to_string),
        _ => None,
    }
}

/// Quick phases of a gate command: the `{ cmd, quick = true }` tables, in
/// order. A project with only plain-string phases runs nothing early.
#[must_use]
pub fn quick_phases(command: &Value) -> Vec<String> {
    match command {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::Object(m) if m.get("quick").and_then(Value::as_bool) == Some(true) => {
                    m.get("cmd")?.as_str().map(str::to_string)
                }
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Nextest command every declared tree test runs under.
const NEXTEST: &str = "cargo nextest run --profile ci";

/// The declared tree tests as phases. They read the whole tree and judge any
/// crate, so the delivery selection runs them whatever crates the diff
/// touches (SELECCION-ARBOL). Every selector of
/// [`ProyectoConfig::tests_arbol`] joins one [`NEXTEST`] run: each call paid
/// its own build check and start-up, ten of them ~40 s per delivery. A
/// selector outside the `-p X [--test Y] [-E 'expr']` shape keeps its own
/// phase.
#[must_use]
pub fn tests_arbol_phases(config: &ProyectoConfig) -> Vec<String> {
    let (unidos, sueltos): (Vec<_>, Vec<_>) = config
        .tests_arbol
        .iter()
        .map(|s| (s, selector_arbol(s)))
        .partition(|(_, p)| p.is_some());
    if unidos.len() < 2 {
        return config
            .tests_arbol
            .iter()
            .map(|s| format!("{NEXTEST} {s}"))
            .collect();
    }
    let mut fases: Vec<String> = sueltos
        .into_iter()
        .map(|(s, _)| format!("{NEXTEST} {s}"))
        .collect();
    let partes: Vec<SelectorArbol> = unidos.into_iter().filter_map(|(_, p)| p).collect();
    {
        let mut flags = BTreeSet::new();
        let mut filtros = Vec::new();
        for p in &partes {
            flags.insert(format!("-p {}", p.krate));
            let binario = match &p.test {
                Some(t) => {
                    flags.insert(format!("--test {t}"));
                    format!("binary_id({}::{t})", p.krate)
                }
                None => format!("package({})", p.krate),
            };
            filtros.push(match &p.filtro {
                Some(f) => format!("({binario} & {f})"),
                None => binario,
            });
        }
        let flags: Vec<String> = flags.into_iter().collect();
        fases.insert(
            0,
            format!("{NEXTEST} {} -E '{}'", flags.join(" "), filtros.join(" | ")),
        );
    }
    fases
}

/// One tree-test selector: `-p <crate> [--test <binary>] [-E '<expr>']`.
struct SelectorArbol {
    krate: String,
    test: Option<String>,
    filtro: Option<String>,
}

/// `selector` in the joinable shape, else `None`. Names are plain
/// identifiers and the filter a single-quoted word without quotes inside,
/// so the joined command needs no other quoting.
fn selector_arbol(selector: &str) -> Option<SelectorArbol> {
    let nombre = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    let mut tokens = selector.split_whitespace();
    let (mut krate, mut test, mut filtro) = (None, None, None);
    while let Some(flag) = tokens.next() {
        let valor = tokens.next()?;
        match flag {
            "-p" if krate.is_none() && nombre(valor) => krate = Some(valor.to_string()),
            "--test" if test.is_none() && nombre(valor) => test = Some(valor.to_string()),
            "-E" if filtro.is_none() => {
                let dentro = valor.strip_prefix('\'')?.strip_suffix('\'')?;
                if dentro.is_empty() || dentro.contains('\'') {
                    return None;
                }
                filtro = Some(dentro.to_string());
            }
            _ => return None,
        }
    }
    Some(SelectorArbol {
        krate: krate?,
        test,
        filtro,
    })
}

/// The delivery selection: the declared tree tests first, then `gate_entrega`
/// as declared. The phase list and the book row both read it, so the per-crate
/// selection can never leave a tree test out.
#[must_use]
pub fn selection(config: &ProyectoConfig) -> Value {
    let mut items: Vec<Value> = tests_arbol_phases(config)
        .into_iter()
        .map(Value::String)
        .collect();
    if let Some(entrega) = config.gate_entrega.as_ref() {
        match serde_json::to_value(entrega) {
            Ok(Value::Array(fases)) => items.extend(fases),
            Ok(otra) => items.push(otra),
            Err(_) => {}
        }
    }
    Value::Array(items)
}

/// The declared `gate_fusion` phases, in order. Absent: none, so a merge
/// selection that replaces the full suite runs exactly its declared
/// phases, as before.
#[must_use]
pub fn gate_fusion_phases(config: &ProyectoConfig) -> Vec<String> {
    config
        .gate_fusion
        .as_ref()
        .map(|f| phases(&serde_json::to_value(f).unwrap_or(Value::Null)))
        .unwrap_or_default()
}

/// `steps` with the declared `gate_fusion` phases appended at the end:
/// the phases a replacing merge selection still owes the full suite it
/// skipped. A fusion phase the selection already carries is not appended
/// again: a phase declared in both `gate_entrega` and `gate_fusion` (the
/// Windows check, ENTREGA-CHEQUEO-WINDOWS) must run once per merge, not
/// twice. A fusion phase naming `GATE_BASE`/`GATE_HEAD` without `$`
/// refuses the selection (`None`): the full suite decides, as with a
/// selection phase that does the same ([`bare_gate_var`]).
fn with_gate_fusion(config: &ProyectoConfig, mut steps: Vec<String>) -> Option<Vec<String>> {
    let fusion = gate_fusion_phases(config);
    if fusion.iter().any(|c| bare_gate_var(c).is_some()) {
        return None;
    }
    for phase in fusion {
        if !steps.contains(&phase) {
            steps.push(phase);
        }
    }
    Some(steps)
}

/// Output and exit of the phases, cut at the first red (GATE-FAIL-FAST).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhasesRun {
    pub code: i32,
    pub output: String,
    pub timed_out: bool,
    /// The last phase was ended by a signal, not by its own exit: only
    /// then is a run without results infrastructure and worth a retry.
    pub signaled: bool,
    /// The run was aborted before a phase because its PR is no longer
    /// open (GATE-CANCELA-MERGEADA): the detail names the PR. Neither a
    /// verdict nor infrastructure worth a retry.
    pub cancelled: Option<String>,
    /// Seconds per phase, keyed by the phase cut to 80 characters.
    pub timings: Vec<(String, f64)>,
}

/// Whether the caller already holds this run's slot: an explicit marker in
/// `extra` (never the ambient environment on its own: a gate's own
/// `RELAY_SLOT_HELD` reaches every test process while its fake `HOME`
/// points at a free dir). A nested run that reuses the caller's slot says
/// so in `extra`; anything else takes its own slot for its own slot dir,
/// unless the ancestor rule below applies.
fn slot_already_held(extra: &BTreeMap<String, String>) -> bool {
    extra
        .get(crate::ranuras::HELD_ENV)
        .is_some_and(|v| !v.is_empty())
}

/// Whether this process runs under a slot held above it: the ambient
/// `RELAY_SLOT_HELD` a holder exports to its phases. A nested gate process
/// inherits it; the explicit `extra` contract above still covers
/// same-process nesting.
fn ambient_slot_held() -> bool {
    std::env::var_os(crate::ranuras::HELD_ENV).is_some_and(|v| !v.is_empty())
}

/// Whether this run reuses an ancestor's hold instead of taking its own
/// slot: the explicit `extra` marker, or an ambient hold over the same
/// slot dir (a nested gate process resolving the dir its ancestor holds;
/// taking it would wait on our own hold forever, so reuse it). A free dir
/// means an isolated test home: take it. A held dir with no marker at all
/// means genuine contention: wait as a gate waiter (priority intact).
fn reuses_ancestor_slot(env: &BTreeMap<String, String>, extra: &BTreeMap<String, String>) -> bool {
    if slot_already_held(extra) {
        return true;
    }
    if !ambient_slot_held() {
        return false;
    }
    let Some(maquina) = slot_machine_dir(env, extra) else {
        return false;
    };
    crate::ranuras::hay_titular(&crate::ranuras::dir_ranuras(&maquina))
}

/// Machine registry dir the slot budget is read from, resolved the way
/// [`relay_core::entorno::agent_relay_dir`] resolves it but over the
/// environment the phases inherit, so the held slot and the shims under
/// the phases name the same slot dir: per map (`extra` first, then `env`),
/// `AGENT_RELAY_CASA` when non-blank, else the legacy alias
/// `AGENT_RELAY_DIR`, else `HOME/.agent-relay`; else the process registry
/// dir. Reading only `HOME` ignored the house variables, so a test suite
/// on a scratch registry took the real machine slot (TESTS-SIN-CASA-REAL).
fn slot_machine_dir(
    env: &BTreeMap<String, String>,
    extra: &BTreeMap<String, String>,
) -> Option<PathBuf> {
    let de = |mapa: &BTreeMap<String, String>| {
        [
            relay_core::entorno::CASA_ENV,
            relay_core::entorno::DIR_LEGACY_ENV,
        ]
        .iter()
        .find_map(|nombre| {
            mapa.get(*nombre)
                .filter(|d| !d.trim().is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            mapa.get("HOME")
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".agent-relay"))
        })
    };
    de(extra)
        .or_else(|| de(env))
        .or_else(relay_core::entorno::agent_relay_dir)
}

/// Take one heavy slot as a gate waiter and hold it for the whole run.
/// `None` when there is nothing to hold for (the run reuses an ancestor's
/// hold, no registry dir to read the budget from) or the take itself fails. A wait
/// longer than one probe is recorded in `output` with the same marker the
/// shims print, so the gate log shows the wait once, before phase 1, and
/// the slot accounting keeps counting it.
fn hold_gate_slot(
    env: &BTreeMap<String, String>,
    extra: &BTreeMap<String, String>,
    output: &mut String,
) -> Option<crate::ranuras::Ranura> {
    if reuses_ancestor_slot(env, extra) {
        return None;
    }
    let maquina = slot_machine_dir(env, extra)?;
    let dir = crate::ranuras::dir_ranuras(&maquina);
    let limit = crate::ranuras::limite_maquina(&maquina);
    let start = std::time::Instant::now();
    let mut waited = false;
    let mut announce = |_: usize| {
        waited = true;
    };
    match crate::ranuras::take_slot_como(
        &dir,
        limit,
        true,
        std::time::Duration::from_millis(500),
        &mut announce,
    ) {
        Ok(slot) => {
            if waited {
                output.push_str(&format!(
                    "{}{:.1} s\n",
                    relay_core::entorno::SLOT_WAIT_PREFIX,
                    start.elapsed().as_secs_f64()
                ));
            }
            Some(slot)
        }
        Err(e) => {
            // Fail open like the shim: without a slot the phases fall back
            // to one slot each instead of red-ing the gate.
            output.push_str(&format!("relay: sin ranura ({e}); corre sin esperar\n"));
            None
        }
    }
}

/// Run each phase with `sh -c` in `cwd`; stop at the first red and name it.
///
/// Every phase gets the whole timeout, like the Python it ports.
///
/// A gate run (`gate = true`) holds one heavy slot for the whole run: the
/// slot is taken before phase 1 (as a gate waiter, keeping the
/// GATE-PRIORIDAD-RANURA priority over waiting dev commands) and dropped
/// after the last phase, the first red, or the timeout. Every phase inherits
/// both [`relay_core::entorno::SLOT_GATE`] and [`crate::ranuras::HELD_ENV`]:
/// the heavy command shims under a phase see a slot already held and run
/// straight through instead of waiting for a second one. Both markers ride
/// in `extra` because [`runner::ENTORNO_SUITE`] filters `env`.
///
/// A dev run (`gate = false`: `registrar-pr` checks, `entregar` quick
/// phases) holds no slot and exports no gate marker: a heavy command under
/// it still takes a slot through its shim, but as a dev waiter, with no
/// priority and no `.espera-gate-*` marker.
pub fn run_phases(
    phases: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
    extra: &BTreeMap<String, String>,
    tmpdir: &Path,
    timeout_s: f64,
    gate: bool,
) -> Result<PhasesRun, Error> {
    run_phases_con_corte(phases, cwd, env, extra, tmpdir, timeout_s, gate, &|| None)
}

/// [`run_phases`] with a cutoff asked before every phase, never inside
/// one: `antes_de_fase` answers `Some(detail)` to abort the run there
/// with that detail in [`PhasesRun::cancelled`] (the full gate asks it
/// whether its PR is still open and its merge row still stands). `None`
/// runs the phase. A run with no phases never asks.
#[allow(clippy::too_many_arguments)]
pub fn run_phases_con_corte(
    phases: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
    extra: &BTreeMap<String, String>,
    tmpdir: &Path,
    timeout_s: f64,
    gate: bool,
    antes_de_fase: &dyn Fn() -> Option<String>,
) -> Result<PhasesRun, Error> {
    let allow: Vec<String> = runner::ENTORNO_SUITE
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut extra_gate = extra.clone();
    let mut output = String::new();
    // One slot for the whole gate run (GATE-RANURA-UNICA): taken before
    // phase 1 and held through every phase. The guard drops the slot after
    // the last phase, the first red, or the timeout. A dev run holds
    // nothing: its heavy commands take their own slot through the shim.
    let _held = if !gate {
        None
    } else {
        extra_gate.insert(relay_core::entorno::SLOT_GATE.to_string(), "1".to_string());
        let held = if phases.is_empty() {
            None
        } else {
            hold_gate_slot(env, extra, &mut output)
        };
        if held.is_some() || reuses_ancestor_slot(env, extra) {
            extra_gate.insert(crate::ranuras::HELD_ENV.to_string(), "1".to_string());
        }
        held
    };
    let mut code = 0;
    let mut signaled = false;
    let mut timings = Vec::new();
    let shell = relay_core::proceso::shell()
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(Error::Payload)?;
    for (i, phase) in phases.iter().enumerate() {
        if let Some(detalle) = antes_de_fase() {
            output.push_str(&format!("\n[gate-cancelada] {detalle}\n"));
            return Ok(PhasesRun {
                code,
                output,
                timed_out: false,
                signaled: false,
                cancelled: Some(detalle),
                timings,
            });
        }
        let cut: String = phase.chars().take(120).collect();
        runner::anotar_en_vivo(&format!("[gate] fase {}/{}: {cut}", i + 1, phases.len()));
        let started = std::time::Instant::now();
        let argv = vec![shell.clone(), "-c".to_string(), phase.clone()];
        let Corrida {
            codigo,
            salida,
            expiro,
        } = runner::correr(
            &argv,
            cwd,
            env,
            &allow,
            &extra_gate,
            tmpdir,
            Some(timeout_s),
        )?;
        let key = if phase.chars().count() <= 80 {
            phase.clone()
        } else {
            phase.chars().take(77).collect::<String>() + "..."
        };
        timings.push((
            key,
            (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
        ));
        if expiro {
            output.push_str(&salida);
            return Ok(PhasesRun {
                code: codigo.unwrap_or(-9),
                output,
                timed_out: true,
                signaled: codigo.is_none(),
                cancelled: None,
                timings,
            });
        }
        code = codigo.unwrap_or(1);
        signaled = codigo.is_none();
        if code != 0 {
            output.push_str(&format!("\n[fase-roja] {cut}\n"));
            // The failing phase's own stdout+stderr stays after the marker:
            // the log tail names the red itself (a bare `fmt` diff), not
            // just the phase that produced it.
            output.push_str(&salida);
            break;
        }
        output.push_str(&salida);
    }
    Ok(PhasesRun {
        code,
        output,
        timed_out: false,
        signaled,
        cancelled: None,
        timings,
    })
}

/// Seconds of heavy-slot wait in a gate's captured output: every
/// `relay recursos slot` wait line ([`relay_core::entorno::SLOT_WAIT_PREFIX`])
/// sums in, so `relay panel` and `relay metricas` (both read `espera_s`)
/// show the gate time lost to slots.
#[must_use]
pub fn espera_ranuras(salida: &str) -> f64 {
    salida
        .lines()
        .filter_map(|l| l.strip_prefix(relay_core::entorno::SLOT_WAIT_PREFIX))
        .filter_map(|r| r.strip_suffix(" s").unwrap_or(r).trim().parse::<f64>().ok())
        .sum()
}

/// Two decimals, like every other second count of the book rows.
fn redondear_s(segundos: f64) -> f64 {
    (segundos * 100.0).round() / 100.0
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

/// Seconds since the epoch as `YYYY-MM-DDTHH:MM:SS+00:00`.
#[must_use]
pub fn iso_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let (y, m, d) = relay_core::tiempo::civil_desde_dias(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+00:00",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// Path of a gate run log: `<gestion>/.sesiones/gate-logs/<nombre>`.
/// The single place that joins the gate-logs directory, for the writers
/// ([`save_log`], the queue step's child) and for whoever names the log
/// afterwards (the red-merge alarm).
#[must_use]
pub fn ruta_log(gestion: &Path, nombre: &str) -> PathBuf {
    gestion.join(".sesiones").join("gate-logs").join(nombre)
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

/// REGISTRO-TRAS-MERGE A: el árbol generado es un check del árbol.
///
/// El gate regenera `.agent-relay/` sobre el árbol que va a probar y rechaza
/// si difiere del versionado, con el arreglo en el mensaje. Main nunca recibe
/// un árbol no vigente (el caso de #1234: `ORG.md` regenerado sin commitear).
/// La selección verifica la fusión con destino; la completa, el tip.
fn rechazo_arbol(head: &RowHead, gestion: &Path, motivo: &str) -> Result<Report, Error> {
    let mut row = row(head, "rojo", 1);
    row.insert("fallos".to_string(), json!([]));
    row.insert("motivo".to_string(), Value::from("arbol-no-vigente"));
    row.insert("tests".to_string(), Value::Null);
    row.insert("avisos".to_string(), json!([motivo]));
    save_log(gestion, &mut row, motivo);
    record_judged(gestion, &row, true)?;
    Ok(Report {
        outcome: Outcome::Red {
            failures: Vec::new(),
            detail: motivo.to_string(),
        },
        row,
        output: motivo.to_string(),
    })
}

/// Rejection row for the full suite: like [`rechazo_arbol`] with the
/// completa mode and the merge stage instead of the entrega one.
fn rechazo_arbol_completa(
    req: &FullRequest,
    project_name: &str,
    tip: &str,
    tree: &str,
    motivo: &str,
) -> Result<Report, Error> {
    let head = RowHead {
        start: iso_utc(relay_core::entorno::epoch_now_secs()),
        project: project_name.to_string(),
        ticket: req.ticket.clone(),
        pr: req.pr,
        class: req.class.clone(),
        sha: tip.to_string(),
        tree: tree.to_string(),
        base: None,
        command: Value::Null,
        gate_base: None,
        sha_dev: req.sha_dev.clone(),
        wait_s: req.wait_s,
        load_1m: load_1m(),
    };
    let mut report = rechazo_arbol(&head, &req.gestion, motivo)?;
    let row = &mut report.row;
    row.insert("modo".to_string(), Value::from("completa"));
    match &req.stage {
        Some(stage) => {
            row.insert("etapa".to_string(), Value::from(stage.clone()));
        }
        None => {
            row.remove("etapa");
        }
    }
    Ok(report)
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

/// The gate event row of a delivery run, same keys as the Python row was.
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
    /// Isolated home the slot budget is read from (tests): lands in the
    /// phase `extra` as `HOME`, ahead of the process home. `None` in
    /// production: the process home rules, as before.
    pub home: Option<std::path::PathBuf>,
    /// Free-disk measurement and floor of the gate guard: production entry
    /// points pass [`crate::tree::Disco::Maquina`]; tests leave the default
    /// (no host read). See [`crate::tree::Disco`].
    pub disco: crate::tree::Disco,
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
/// `(fusion commit, fusion tree)` of `tip` merged over the destination
/// (`origin/main` unless the request names a line), or `None` when the tip
/// already contains it, the destination is unknown or the fusion has
/// conflicts (`mergear` rejects those itself): then the tip alone is
/// tested, as before. The fusion tree is the `merge-tree` tree itself —
/// it identifies the tested content across runs, unlike the fusion
/// commit, whose hash varies with its parents and message.
fn sobre_destino(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    tip: &str,
    destino: Option<&str>,
) -> Option<(String, String)> {
    let destino = destino.unwrap_or("refs/remotes/origin/main");
    let main = git
        .correr(
            project,
            &["rev-parse", "--verify", &format!("{destino}^{{commit}}")],
        )
        .ok()?;
    if relay_git::ancestro(git, project, &main, tip).unwrap_or(false) {
        return None;
    }
    let arbol = git
        .correr(
            project,
            &["merge-tree", "--write-tree", "--no-messages", &main, tip],
        )
        .ok()?;
    let arbol = arbol.lines().next()?.trim().to_string();
    let args = [
        "-c",
        "user.name=gate",
        "-c",
        "user.email=gate@local",
        "commit-tree",
        &arbol,
        "-p",
        &main,
        "-p",
        tip,
        "-m",
        "gate: delivery over its destination",
    ];
    git.correr(project, &args)
        .ok()
        .map(|f| (f.trim().to_string(), arbol))
}

/// `GATE_BASE`/`GATE_HEAD` of a judged commit: the merge-base with the
/// destination (`origin/main`, else a merge's second parent, else the
/// declared `gate_base`) and the tip itself. The single source of the
/// range every `{seleccion}` expansion reads, gate and dev pre-run alike.
#[must_use]
pub fn gate_env(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    tip: &str,
    gate_base: Option<&str>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let parent = format!("{tip}^2");
    let base = ["origin/main", parent.as_str()]
        .iter()
        .find_map(|origin| relay_git::base_de_trabajo(git, project, origin, tip))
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

/// Record the row as one `gate.finished` event in `eventos.db` (the single
/// size gate of the book applies first, as before). The gate writes no
/// file: `relay-log` is the only writer of the event.
pub fn record(gestion: &Path, row: &Map<String, Value>) -> Result<(), Error> {
    let light = crate::evidencia::fila_para_libro(&Value::Object(row.clone()), BOOK_WARNINGS);
    relay_log::gate::record_at(gestion, &light).map_err(|e| Error::Payload(e.to_string()))?;
    Ok(())
}

/// [`record`] for a run that already judged its tree. A red stands when the
/// book cannot take its row: losing it would send a real red back to the
/// queue as if the machine had failed. Any other result needs its row.
fn record_judged(gestion: &Path, row: &Map<String, Value>, red: bool) -> Result<(), Error> {
    match record(gestion, row) {
        Err(e) if red => {
            eprintln!("aviso: rojo sin fila en el libro del gate: {e}");
            Ok(())
        }
        other => other,
    }
}

/// Names in the `fallos_conocidos` file of the tested tree: one per line, `#` comments.
fn known_failures(tree: &Path, file: Option<&str>) -> std::collections::BTreeSet<String> {
    file.filter(|f| crate::tree::relative(f))
        .and_then(|f| std::fs::read_to_string(tree.join(f)).ok())
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Read every declared JUnit of `tree`: (merged summary, per-test detail,
/// no-data reason, warnings). The detail keeps one row per case of every
/// file, so the gate row can rank slow tests and spot flaky ones across
/// runs. The reason names why a run without detail has none; it is `None`
/// with data.
pub(crate) fn read_junits(
    tree: &Path,
    declared: &[String],
    known_file: Option<&str>,
    limits: (f64, f64),
) -> (
    Option<Summary>,
    Vec<crate::junit::TestDetail>,
    Option<String>,
    Vec<String>,
) {
    let (test_max_s, failures_max) = limits;
    let known = known_failures(tree, known_file);
    let mut merged: Option<Summary> = None;
    let mut detail = Vec::new();
    let mut no_data: Vec<String> = Vec::new();
    let mut warnings = Vec::new();
    for relative in declared {
        match crate::junit::parse_file(&tree.join(relative), test_max_s, &known) {
            Ok((Some(summary), _, _)) => {
                let passing = known
                    .iter()
                    .filter(|k| !summary.conocidos.contains(k))
                    .count();
                if passing > 0 {
                    warnings.push(format!(
                        "{passing} fallos conocidos ya pasan: sácalos de la lista"
                    ));
                }
                warnings.extend(junit_warnings(&summary, failures_max, test_max_s));
                merged = Some(crate::resumen::merge(merged, &summary));
                let (cases, _) = crate::junit::read_details(&tree.join(relative));
                detail = crate::resumen::merge_details(detail, &cases);
            }
            Ok((None, notice, _)) => {
                warnings.extend(notice.clone());
                no_data.extend(notice);
            }
            Err(e) => {
                warnings.push(e.to_string());
                no_data.push(e.to_string());
            }
        }
    }
    if merged.is_none() && warnings.is_empty() {
        warnings.push("junit declarado y no generado".to_string());
    }
    if merged.is_none() && no_data.is_empty() {
        no_data.extend(warnings.clone());
    }
    let reason = if merged.is_none() || detail.is_empty() {
        Some(no_data.into_iter().next().unwrap_or_else(|| {
            "junit without test cases: counts only, no per-test data".to_string()
        }))
    } else {
        None
    };
    (merged, detail, reason, warnings)
}

/// Time split and per-test detail of one gate run, in its own row.
///
/// `suite_s` sums the phase timings (the project's suite); `preparacion_s`
/// is what the run cost outside the phases (merge, worktree setup, state
/// install), floored at zero; the queue wait stays in `espera_s`. `pruebas`
/// keeps one entry per test case. Without per-test data the row says
/// `sin_dato` with the reason instead of guessing.
fn record_test_split(
    row: &mut Map<String, Value>,
    run: &PhasesRun,
    elapsed_s: f64,
    detail: &[crate::junit::TestDetail],
    no_data: Option<&String>,
) {
    let suite_s = (run.timings.iter().map(|(_, s)| s).sum::<f64>() * 100.0).round() / 100.0;
    let preparacion_s = ((elapsed_s - suite_s).max(0.0) * 100.0).round() / 100.0;
    row.insert("suite_s".to_string(), json!(suite_s));
    row.insert("preparacion_s".to_string(), json!(preparacion_s));
    if detail.is_empty() {
        row.insert(
            "sin_dato".to_string(),
            Value::from(
                no_data
                    .cloned()
                    .unwrap_or_else(|| "no per-test data".to_string()),
            ),
        );
    } else if let Ok(pruebas) = serde_json::to_value(detail) {
        row.insert("pruebas".to_string(), pruebas);
    }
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
    let stem = log_stem(&sha, &start);
    let log = ruta_log(gestion, &format!("{stem}.log"));
    let failures_txt = ruta_log(gestion, &format!("{stem}.fallos.txt"));
    let dir = log.parent().unwrap_or(gestion);
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    if !output.is_empty() {
        let _ = std::fs::write(&log, output);
    }
    let red = matches!(
        row.get("resultado").and_then(Value::as_str),
        Some("rojo" | "tope")
    ) || row
        .get("motivo")
        .and_then(Value::as_str)
        .is_some_and(|m| m.starts_with(crate::verdict::ENVIRONMENT_DEPENDENT));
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

/// Single verdict of a run: timeout, no results, red by count or exit, or green.
///
/// `(book result, outcome, failures)`; green is `ok` (the delivery names it
/// `ok-incremental`).
fn classify(
    run: &PhasesRun,
    summary: Option<&Summary>,
    names: Option<&Vec<String>>,
    timeout_s: f64,
    no_results: &str,
    incremental: bool,
) -> (&'static str, Outcome, Value) {
    if let Some(detalle) = &run.cancelled {
        // Aborted at a phase boundary because its PR is gone or its row
        // was withdrawn: infra like a timeout (a book `tope`, never a
        // verdict); the row motive names which and nothing retries it.
        return (
            "tope",
            Outcome::Timeout {
                detail: detalle.clone(),
            },
            Value::Null,
        );
    }
    if run.timed_out {
        let detail = format!("gate sobre el tope de {timeout_s} s");
        return ("tope", Outcome::Timeout { detail }, Value::Null);
    }
    if incremental && run.code == 0 && summary.is_some_and(|s| s.tests == 0) {
        // The selection found no test for the diff and wrote an empty JUnit:
        // deterministic, so retrying is useless. The full suite still runs
        // at merge, like a project without `gate_entrega` (MEC_OP, 12-11:
        // 33 retries of one empty selection).
        return ("ok", Outcome::Ok, json!([]));
    }
    if summary.is_none_or(|s| s.tests == 0) {
        if run.code != 0 && !run.signaled {
            // A phase that exits red on its own before any result (a build
            // that does not compile, a broken setup) is the tree's verdict,
            // not infrastructure: retrying the same tree reds again.
            let fase = crate::verdict::fase_roja(&run.output).unwrap_or("?");
            let detail = format!("fase roja sin resultados (código {}): {fase}", run.code);
            return (
                "rojo",
                Outcome::Red {
                    failures: Vec::new(),
                    detail,
                },
                json!([]),
            );
        }
        let detail = no_results.to_string();
        return ("rojo", Outcome::NoResults { detail }, Value::Null);
    }
    let count = crate::resumen::count(summary);
    let counted = count
        .as_ref()
        .is_some_and(|c| crate::verdict::cuenta_con_fallos(c.fallidos, c.errores));
    if counted || run.code != 0 {
        let list = names.cloned().unwrap_or_default();
        let detail = crate::verdict::detalle_rechazo(
            run.code,
            &list,
            incremental,
            crate::verdict::fase_roja(&run.output),
        );
        let failures = json!(list);
        return (
            "rojo",
            Outcome::Red {
                failures: list,
                detail,
            },
            failures,
        );
    }
    ("ok", Outcome::Ok, json!([]))
}

/// What re-running the failed tests alone on the same tree found.
///
/// The rerun is behavioral and bounded: at most three tests (the same
/// bound the rejection detail and the attribution use), no test names,
/// machines or thresholds anywhere.
#[derive(Debug, Clone, PartialEq)]
pub enum Isolation {
    /// No isolation run: nothing to isolate with (no names, or the project
    /// declares no `rojo` command to run them alone). Silent, as today.
    Unavailable,
    /// The rerun left no usable result: the red stands as today, with a note.
    Inconclusive { reason: String, secs: f64 },
    /// Per-test partition of the rerun: `environment` passed alone.
    Done {
        repeating: Vec<String>,
        environment: Vec<String>,
        secs: f64,
    },
}

/// Split the rerun-tested failures into still-red and passing-alone.
///
/// Order follows the gate run; the emitted names are the gate's own. The
/// comparison is on the attribution key ([`crate::atribucion::clave`]): the
/// rerun may name a test `m.roto` while the gate read `m > roto` (same
/// test, like [`crate::heredado::heredados`]). Tests the rerun never
/// covered are not decided here: the caller keeps them red (fail-closed).
#[must_use]
pub fn partition_failures(
    tested: &[String],
    still_red: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    let still: BTreeSet<String> = still_red
        .iter()
        .map(|t| crate::atribucion::clave(t))
        .collect();
    let mut repeating = Vec::new();
    let mut environment = Vec::new();
    for name in tested {
        if still.contains(&crate::atribucion::clave(name)) {
            repeating.push(name.clone());
        } else {
            environment.push(name.clone());
        }
    }
    (repeating, environment)
}

/// Re-run the failed tests alone on the tested tree (`order.base`).
///
/// `order` comes from [`crate::heredado::pedido`] pointed at the tested
/// tree instead of the base: the same `rojo` template and selectors the
/// attribution runs, on the same tree the gate ran on. Only a clean pass
/// clears a test; anything unclear keeps it red.
#[must_use]
pub fn isolate_same_tree(
    order: &crate::atribucion::Pedido,
    failures: &[String],
    git: &dyn relay_git::arbol::Git,
) -> Isolation {
    let raw: Vec<String> = failures.iter().take(3).cloned().collect();
    let untested: Vec<String> = failures.iter().skip(3).cloned().collect();
    let tested: Vec<String> = raw
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if tested.is_empty() || order.rojo.as_deref().is_none_or(|c| !c.contains("{tests}")) {
        return Isolation::Unavailable;
    }
    let start = std::time::Instant::now();
    let base = order.base.clone();
    match crate::atribucion::repeat_on(order, &tested, &base, git) {
        Ok(still_red) => {
            let secs = start.elapsed().as_secs_f64();
            let (mut repeating, environment) = partition_failures(&tested, &still_red);
            repeating.extend(untested);
            Isolation::Done {
                repeating,
                environment,
                secs,
            }
        }
        Err(reason) => Isolation::Inconclusive {
            reason,
            secs: start.elapsed().as_secs_f64(),
        },
    }
}

/// The gate verdict once the isolation rerun is settled.
pub struct Settlement {
    pub result: &'static str,
    pub outcome: Outcome,
    pub names: Option<Vec<String>>,
    pub motive: Option<String>,
    pub notices: Vec<String>,
    pub secs: Option<f64>,
    pub marker: Option<String>,
}

/// Settle a red with the isolation rerun.
///
/// - Every failure passes alone: green (`ok`, mapped to `ok-incremental`
///   by the delivery) with the `environment-dependent: <tests>` motive and
///   the notice naming the tests. No new `resultado` value: the row is
///   judged green, so the delivery completes and `registrar` / `mergear`
///   accept it.
/// - Some failure repeats alone: it stays red with today's detail, over
///   the repeating tests only; the passing ones ride the notices.
/// - No rerun or an inconclusive one: exactly today's red, plus a note
///   when a rerun ran and left nothing usable.
#[must_use]
pub fn settle_red(
    code: i32,
    names: Option<Vec<String>>,
    incremental: bool,
    phase: Option<&str>,
    result: &'static str,
    outcome: Outcome,
    isolation: &Isolation,
) -> Settlement {
    if !matches!(outcome, Outcome::Red { .. }) {
        return Settlement {
            result,
            outcome,
            names,
            motive: None,
            notices: Vec::new(),
            secs: None,
            marker: None,
        };
    }
    match isolation {
        Isolation::Unavailable => Settlement {
            result,
            outcome,
            names,
            motive: None,
            notices: Vec::new(),
            secs: None,
            marker: None,
        },
        Isolation::Inconclusive { reason, secs } => Settlement {
            result,
            outcome,
            names,
            motive: None,
            notices: vec![format!(
                "[alone] re-run inconclusive ({reason}); the red stands"
            )],
            secs: Some(*secs),
            marker: Some(format!(
                "[alone] re-ran the failed tests alone: inconclusive ({reason}) ({secs:.1} s)\n"
            )),
        },
        Isolation::Done {
            repeating,
            environment,
            secs,
        } => {
            let marker = Some(format!(
                "[alone] re-ran {} alone: {} repeat, {} pass alone ({secs:.1} s)\n",
                tested_word(repeating.len() + environment.len()),
                repeating.len(),
                environment.len()
            ));
            if repeating.is_empty() {
                Settlement {
                    result: "ok",
                    outcome: Outcome::Ok,
                    names: Some(environment.clone()),
                    motive: Some(crate::verdict::environment_motive(environment)),
                    notices: vec![format!(
                        "environment-dependent: {} pass alone on the same tree; not a PR regression",
                        environment.join(", ")
                    )],
                    secs: Some(*secs),
                    marker,
                }
            } else {
                Settlement {
                    result: "rojo",
                    outcome: Outcome::Red {
                        failures: repeating.clone(),
                        detail: crate::verdict::detalle_rechazo(
                            code,
                            repeating,
                            incremental,
                            phase,
                        ),
                    },
                    names: Some(repeating.clone()),
                    motive: None,
                    notices: if environment.is_empty() {
                        Vec::new()
                    } else {
                        vec![format!(
                            "environment-dependent (pass alone): {}",
                            environment.join(", ")
                        )]
                    },
                    secs: Some(*secs),
                    marker,
                }
            }
        }
    }
}

/// `1 test` or `n tests` for the `[alone]` output marker.
fn tested_word(count: usize) -> String {
    if count == 1 {
        "1 test".to_string()
    } else {
        format!("{count} tests")
    }
}

/// Count, JUnit, failures and warnings of a finished run.
fn fill(
    row: &mut Map<String, Value>,
    ran: (Option<&Summary>, Option<Vec<String>>, &[String]),
    failures: Value,
) {
    let (summary, names, warnings) = ran;
    row.insert(
        "tests".to_string(),
        serde_json::to_value(crate::resumen::count(summary)).unwrap_or(Value::Null),
    );
    row.insert("fallos".to_string(), failures);
    if let Some(summary) = summary {
        row.insert(
            "junit".to_string(),
            serde_json::to_value(summary).unwrap_or(Value::Null),
        );
        if let Some(names) = names {
            row.insert("fallos".to_string(), json!(names));
        }
    }
    row.insert("avisos".to_string(), json!(warnings));
}

/// What [`pasos_y_entorno`] prepares for one run: the phase steps with
/// `{seleccion}` expanded, the environment every phase inherits, the
/// cache-env warnings and the broad-selection motive when the
/// `{seleccion}` phases were dropped.
#[derive(Debug, Clone)]
pub struct PasosEntorno {
    pub steps: Vec<String>,
    pub extra: BTreeMap<String, String>,
    pub avisos: Vec<String>,
    /// `[estado]` of the gate tree.
    pub state: crate::tree::State,
    pub motivo_amplia: Option<String>,
}

/// The preparation every gate-side run shares — the delivery gate and
/// the setup `--probar` gate probe alike: `extra` starts from
/// [`gate_env`] (`GATE_BASE`/`GATE_HEAD` of `tip`), the steps' `{seleccion}`
/// expands over that range, what the machine declares ([`maquina`]) extends
/// `extra` and its `home` override lands last. Extracted so the probe
/// cannot drift from the real gate (a phase reading `$GATE_HEAD` or a
/// declared variable must not go red in false). `[entorno_dev]` merges
/// later, inside [`crate::tree::run`], for both alike.
pub fn pasos_y_entorno(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    tip: &str,
    gate_base: Option<&str>,
    config: &ProyectoConfig,
    steps: Vec<String>,
    home: Option<&Path>,
) -> Result<PasosEntorno, Error> {
    let mut extra = gate_env(git, project, tip, gate_base);
    let (steps, motivo_amplia) =
        crate::seleccion::expandir_entrega(steps, config, git, project, &extra)
            .map_err(Error::Refused)?;
    let maquina = maquina(project, config)?;
    extra.extend(maquina.env);
    if let Some(home) = home {
        extra.insert("HOME".to_string(), home.display().to_string());
    }
    Ok(PasosEntorno {
        steps,
        extra,
        avisos: maquina.warnings,
        state: maquina.state,
        motivo_amplia,
    })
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
    let tip = git
        .correr(
            &req.project,
            &["rev-parse", "--verify", &format!("{}^{{commit}}", req.head)],
        )
        .map_err(fail)?;
    let tree = git
        .correr(&req.project, &["rev-parse", &format!("{tip}^{{tree}}")])
        .map_err(fail)?;
    // GATE-ENTREGA-SOBRE-MAIN: the selection runs on the fusion with the
    // destination, the same F `mergear` tests; a stale dev tip alone hid the
    // reds the newer main brings, found only by the full suite at merge.
    let probado_fusion = sobre_destino(git, &req.project, &tip, req.base.as_deref());
    let probado_tree = probado_fusion.as_ref().map(|(_, arbol)| arbol.clone());
    let probado = probado_fusion.map(|(fusion, _)| fusion);
    // The config comes from the judged tree (the fusion, else the tip),
    // never from the main checkout.
    let (config, origen) = config_del_arbol(git, &req.project, probado.as_deref().unwrap_or(&tip))?;
    let command = selection(&config);
    let project_name = relay_core::fs::canonical(&req.project)
        .unwrap_or_else(|_| req.project.clone())
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let head = RowHead {
        start: iso_utc(relay_core::entorno::epoch_now_secs()),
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
    if let Err(motivo) = crate::arbol_generado::verificar_commit_frente_a(
        &req.project,
        probado.as_deref().unwrap_or(&tip),
        req.base.as_deref().or(req.gate_base.as_deref()),
    ) {
        return rechazo_arbol(&head, &req.gestion, &motivo);
    }
    let steps = phases(&command);
    if steps.is_empty() {
        // Project without `gate_entrega`: the full suite runs at merge.
        let mut row = row(&head, "ok", 0);
        for key in [
            "base",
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
        row.insert(
            "sin_dato".to_string(),
            Value::from("sin gate_entrega: the project declares no selection suite"),
        );
        record(&req.gestion, &row)?;
        return Ok(Report {
            outcome: Outcome::Ok,
            row,
            output: "[gate-seleccion] sin gate_entrega: la completa corre al mergear\n".to_string(),
        });
    }
    if let Some(bare) = steps.iter().find_map(|c| bare_gate_var(c)) {
        return Err(Error::Refused(format!("{BARE_GATE_VAR}: {bare}")));
    }
    if config.junit.is_empty() {
        return Err(Error::Refused(no_junit(&origen)));
    }
    for relative in &config.junit {
        if relative.is_empty()
            || relative.starts_with('/')
            || relative.split('/').any(|p| p == "..")
        {
            return Err(Error::Refused(format!(
                "junit debe ser relativo dentro del árbol del gate: {relative:?}"
            )));
        }
    }
    let PasosEntorno {
        steps,
        extra,
        avisos: warnings_machine,
        state,
        motivo_amplia,
    } = pasos_y_entorno(
        git,
        &req.project,
        probado.as_deref().unwrap_or(&tip),
        req.gate_base.as_deref(),
        &config,
        steps,
        req.home.as_deref(),
    )?;
    let setup = crate::tree::Setup {
        project: req.project.clone(),
        gestion: req.gestion.clone(),
        tool: tool.to_path_buf(),
        tip: probado.clone().unwrap_or_else(|| tip.clone()),
        phases: steps,
        junit: config.junit.clone(),
        known_failures: config.fallos_conocidos.clone(),
        extra,
        state,
        timeout_s: config.topes.gate_tope_s,
        test_max_s: config.topes.pt_test_max_s,
        failures_max: config.topes.pt_fallos_max,
        clean_junit: false,
        disco: req.disco,
    };
    let started = std::time::Instant::now();
    let crate::tree::Ran {
        mut run,
        summary,
        detail,
        no_data,
        warnings: warnings_run,
        seeded,
    } = crate::tree::run(&setup, git, true)?;
    let mut warnings: Vec<String> = warnings_machine.into_iter().chain(warnings_run).collect();
    let elapsed_f64 = started.elapsed().as_secs_f64();
    let elapsed = elapsed_f64.round() as u64;
    let names = crate::resumen::failure_names(summary.as_ref());
    let (result, outcome, _) = classify(
        &run,
        summary.as_ref(),
        names.as_ref(),
        config.topes.gate_tope_s,
        NO_RESULTS,
        true,
    );
    // A red with named failures is re-run alone on the tested tree: what
    // passes alone is machine-dependent, not a regression of the PR.
    let rerun_tree = probado.clone().unwrap_or_else(|| tip.clone());
    let isolation = match (&outcome, &names) {
        (Outcome::Red { .. }, Some(failed)) if !failed.is_empty() => {
            match crate::heredado::pedido(
                &req.project,
                &req.gestion,
                tool,
                &rerun_tree,
                failed,
                req.disco,
            ) {
                Ok(order) => isolate_same_tree(&order, failed, git),
                Err(_) => Isolation::Unavailable,
            }
        }
        _ => Isolation::Unavailable,
    };
    let settled = settle_red(
        run.code,
        names,
        true,
        crate::verdict::fase_roja(&run.output),
        result,
        outcome,
        &isolation,
    );
    if let Some(marker) = settled.marker.as_deref() {
        run.output.push_str(marker);
    }
    warnings.extend(settled.notices);
    let result = if settled.result == "ok" {
        "ok-incremental"
    } else {
        settled.result
    };
    let mut row = row(&head, result, elapsed);
    // SLOT-WAIT: the queue wait the row already carries plus every heavy
    // slot this run waited for, so the panel and the metrics show the gate
    // time lost to slots.
    let ranuras_s = espera_ranuras(&run.output);
    // GATE-TARGET-SEMBRADO: whether the tree started seeded from the
    // `[estado]` store, so a seeding pilot measures off the row.
    row.insert("sembrado".to_string(), json!(seeded));
    row.insert(
        "espera_s".to_string(),
        json!(redondear_s(req.wait_s + ranuras_s)),
    );
    row.insert(
        "espera_ranuras_s".to_string(),
        json!(redondear_s(ranuras_s)),
    );
    if !run.timings.is_empty() {
        let timings: Map<String, Value> = run
            .timings
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        row.insert("fases".to_string(), Value::Object(timings));
    }
    if let Some(fusion) = &probado {
        // The tree tested is this fusion, not the bare tip (/). `tree`
        // still carries the tip's own tree; `fusion_tree` carries the
        // tree actually proven, so flaky detection groups by the tested
        // content and not by the bare commit (FLAKY-ARBOL-PROBADO).
        row.insert("fusion".to_string(), Value::from(fusion.clone()));
        if let Some(arbol) = &probado_tree {
            row.insert("fusion_tree".to_string(), Value::from(arbol.clone()));
        }
    }
    record_test_split(&mut row, &run, elapsed_f64, &detail, no_data.as_ref());
    if matches!(settled.outcome, Outcome::NoResults { .. }) {
        row.insert("motivo".to_string(), Value::from("sin-resultados"));
    } else if let Some(motivo) = motivo_amplia {
        // The `{seleccion}` phase was skipped: the row says why the delivery
        // ran only its quick phases (the full suite decides at merge).
        row.insert("motivo".to_string(), Value::from(motivo));
    } else if result == "ok-incremental" && summary.as_ref().is_some_and(|s| s.tests == 0) {
        row.insert("motivo".to_string(), Value::from(EMPTY_SELECTION));
    }
    fill(
        &mut row,
        (summary.as_ref(), settled.names.clone(), &warnings),
        json!(settled.names.clone().unwrap_or_default()),
    );
    if let Some(motive) = settled.motive.as_deref() {
        row.insert("motivo".to_string(), Value::from(motive));
    }
    if let Some(secs) = settled.secs {
        row.insert(
            "ambiente_s".to_string(),
            json!((secs * 100.0).round() / 100.0),
        );
    }
    save_log(&req.gestion, &mut row, &run.output);
    let red = matches!(settled.outcome, Outcome::Red { .. });
    record_judged(&req.gestion, &row, red)?;
    Ok(Report {
        outcome: settled.outcome,
        row,
        output: run.output,
    })
}

/// Motive of a full run without results.
pub const NO_RESULTS_FULL: &str = "gate sin resultados: JUnit declarado ausente, inválido o vacío";
/// Error when the project declares no `gate` command.
pub const NO_GATE: &str = "sin gate para el proyecto: declara gate = \"<comando>\" en .agent-relay/proyecto.toml o agrega scripts/verificar-commit.sh";
/// Legacy gate of projects without `gate`: run in the checkout with the sha.
pub const VERIFIER: &str = "scripts/verificar-commit.sh";
/// Green-by-tree cache under the git common dir.
pub const GREEN_CACHE: &str = "relay-gate-verde";

/// The merge batch a fusion belongs to: what the gate of Fn measures from.
#[derive(Debug, Clone, Default)]
pub struct Lote {
    /// Main the batch was built from (the first parent of F1).
    pub origen: String,
    /// The `candados-ok` motive of each member that has one, by PR head.
    pub sellos: BTreeMap<String, String>,
}

/// One full gate request: the whole declared suite over one commit.
#[derive(Debug, Clone, Default)]
pub struct FullRequest {
    pub project: std::path::PathBuf,
    pub gestion: std::path::PathBuf,
    pub head: String,
    pub ticket: Option<String>,
    pub pr: Option<u64>,
    /// Main the tested tree contains; the row records its merge-base with the head.
    pub gate_base: Option<String>,
    pub class: String,
    pub wait_s: f64,
    /// `mergear` inside the merge, recorded as `etapa`.
    pub stage: Option<String>,
    pub reason: Option<String>,
    /// A forced re-run skips the green cache and names its cause.
    pub regate: Option<String>,
    pub sha_dev: Option<String>,
    /// The `candados-ok` motive over this head, when a signer mailbox
    /// authorized it: a merge that changes gate-defining keys against
    /// main needs it, or [`full`] refuses naming the keys.
    pub candados_ok: Option<String>,
    /// COLA-UNA-PUERTA: a base whose F of this same head passed the full
    /// suite; when the head contains it and the project declares
    /// `gate_entrega`, only that selection over `desde..head` runs.
    pub seleccion_desde: Option<String>,
    /// The batch behind `head`: the selection over F and the gate-key lock
    /// measure from its origin, so every PR of the batch counts and not
    /// only the last one. `gate_base` keeps deciding what red is inherited.
    pub lote: Option<Lote>,
    /// Run the whole declared suite over this head even when the selection
    /// over F would apply: the inherited-red base run judges main's own
    /// tree whole, and the inline delivery gate is a full gate.
    pub complete_suite: bool,
    /// Free-disk measurement and floor of the gate guard: production entry
    /// points pass [`crate::tree::Disco::Maquina`]; tests leave the default
    /// (no host read). See [`crate::tree::Disco`].
    pub disco: crate::tree::Disco,
}

/// Motive of a merge gate that ran the selection after main moved outside
/// the queue under an F already green.
pub const OUTSIDE_ADVANCE: &str = "main avanzó fuera de la cola: selección";

/// Motive of a merge gate that ran the selection over its own F (first
/// parent, or batch origin..F) with no green base.
pub const SELECTION_OVER_F: &str = "selección sobre F";

/// The resolved base and the declared selection phases when the request may
/// skip the full suite (`FullRequest::seleccion_desde`); `None` runs it whole.
/// Fail-closed: no `gate_entrega`, a bare `GATE_*` name, an unknown base or a
/// head that does not contain it all mean the full suite.
fn selection_since(
    req: &FullRequest,
    config: &relay_config::proyecto::ProyectoConfig,
    git: &dyn relay_git::arbol::Git,
    tip: &str,
) -> Option<(String, Vec<String>)> {
    let desde = req.seleccion_desde.as_deref()?;
    config.gate_entrega.as_ref()?;
    let steps = phases(&selection(config));
    if steps.is_empty() || steps.iter().any(|c| bare_gate_var(c).is_some()) {
        return None;
    }
    let desde = contained_commit(git, &req.project, desde, tip)?;
    Some((desde, with_gate_fusion(config, steps)?))
}

/// The commit `rev` names when it reads and `tip` contains it.
fn contained_commit(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    rev: &str,
    tip: &str,
) -> Option<String> {
    let sha = git
        .correr(
            project,
            &["rev-parse", "--verify", &format!("{rev}^{{commit}}")],
        )
        .ok()?;
    relay_git::ancestro(git, project, &sha, tip)
        .unwrap_or(false)
        .then_some(sha)
}

/// The selection over the merge F itself when no green base applies
/// ([`selection_since`]): `base` is F's first parent, or the main a batch
/// was built from, and the seed is `base..F`, so a change the F carries
/// from main selects its dependents too, never only the PR's own diff.
/// `None` — the full suite — when no `gate_entrega` is declared, that base
/// cannot be read, the selection declares no `{seleccion}`, its measure is
/// unreadable (every unit) or it reaches the declared `amplia` share.
fn selection_over_f(
    req: &FullRequest,
    config: &relay_config::proyecto::ProyectoConfig,
    git: &dyn relay_git::arbol::Git,
    base: Option<&str>,
    tip: &str,
) -> Option<(String, Vec<String>)> {
    config.gate_entrega.as_ref()?;
    let base = base?.to_string();
    let declared = phases(&selection(config));
    if declared.is_empty()
        || !declared.iter().any(|c| c.contains(crate::seleccion::MARCA))
        || declared.iter().any(|c| bare_gate_var(c).is_some())
    {
        return None;
    }
    let mut env = BTreeMap::new();
    env.insert("GATE_BASE".to_string(), base.clone());
    env.insert("GATE_HEAD".to_string(), tip.to_string());
    let (steps, amplia) =
        crate::seleccion::expandir_entrega(declared, config, git, &req.project, &env).ok()?;
    if amplia.is_some() {
        return None;
    }
    let cfg = config.seleccion.as_ref()?;
    if matches!(
        crate::seleccion::alcance(cfg, git, &req.project, &base, tip),
        crate::seleccion::Alcance::Todas
    ) {
        return None;
    }
    Some((base, with_gate_fusion(config, steps)?))
}

/// Single green predicate of a book row (`runner.verde`).
///
/// A full row without `salida_por_hilo` predates the per-thread output and
/// may have crossed another run: never green here (fail-closed, it re-runs).
#[must_use]
pub fn green(row: &Map<String, Value>) -> bool {
    let text = |k: &str| row.get(k).and_then(Value::as_str);
    let without: Vec<String> = row
        .get("sin")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mode = text("modo");
    let crossed = mode.unwrap_or("completa") == "completa"
        && row.get("salida_por_hilo").and_then(Value::as_bool) != Some(true)
        && row.get("duracion_s").is_some();
    crate::verdict::es_verde(
        text("resultado").unwrap_or(""),
        text("sha"),
        &without,
        mode,
        row.contains_key("tests"),
        row.get("tests").is_some_and(Value::is_null),
        crossed,
    )
}

fn green_cache(git: &dyn relay_git::arbol::Git, project: &Path) -> Option<std::path::PathBuf> {
    git.correr(
        project,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .ok()
    .map(|d| Path::new(&d).join(GREEN_CACHE))
}

/// Rows of the book (the recorded gate events), best-effort.
fn book_rows(gestion: &Path) -> Vec<Map<String, Value>> {
    relay_log::gate::rows_for(gestion)
        .into_iter()
        .filter_map(|v| v.as_object().cloned())
        .collect()
}

/// Whether `tree` already passed: marked and its last real verdict is green.
#[must_use]
pub fn already_green(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    gestion: &Path,
    tree: &str,
) -> bool {
    let marked = green_cache(git, project)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|t| t.split_whitespace().any(|l| l == tree));
    if !marked {
        return false;
    }
    let own: Vec<crate::evidencia::FilaJuez> = book_rows(gestion)
        .into_iter()
        .filter(|r| r.get("tree").and_then(Value::as_str) == Some(tree))
        .map(|r| {
            let mut fila = crate::evidencia::FilaJuez::desde_valor(&Value::Object(r.clone()));
            fila.verde = green(&r);
            fila
        })
        // The mark means a full green: a partial one never restores it.
        .filter(|f| !(f.verde && f.partial()))
        .collect();
    own.is_empty() || crate::evidencia::verde_vigente(&own, tree).is_some()
}

fn mark_green(git: &dyn relay_git::arbol::Git, project: &Path, gestion: &Path, tree: &str) {
    if already_green(git, project, gestion, tree) {
        return;
    }
    if let Some(path) = green_cache(git, project) {
        let _ = append_line(&path, tree);
    }
}

/// First parent of `tip` when it is a merge commit: the merge's F lands on
/// main, so its first parent is the main it was built over.
fn first_parent_of_merge(
    git: &dyn relay_git::arbol::Git,
    project: &Path,
    tip: &str,
) -> Option<String> {
    let parents = git
        .correr(project, &["rev-list", "--parents", "-n", "1", tip])
        .ok()?;
    let ids: Vec<&str> = parents.split_whitespace().collect();
    (ids.len() > 2).then(|| ids[1].to_string())
}

/// A red phase the base already fails does not reject (GATE-SIMPLE: the gate
/// only guards that the merge does not break main, and main is already red
/// there). With no failing test, the phase that stopped the run is re-run
/// alone over `base`; when it fails there too it is inherited: the phases
/// after it still run over the same tip and decide the verdict. Returns the
/// inherited phase. A base that passes the phase, a timeout, a base run that a
/// signal ended or that could not start, or a phase that cannot be told keep
/// the red (fail closed).
///
/// # Errors
/// Tree setup failures of the run of the phases after an inherited one.
pub fn inherit_red_phase(
    setup: &crate::tree::Setup,
    run: &mut PhasesRun,
    summary: Option<&Summary>,
    base: Option<&str>,
    git: &dyn relay_git::arbol::Git,
    corte: &dyn Fn() -> Option<String>,
) -> Result<Option<String>, Error> {
    let Some(base) = base.filter(|b| !b.is_empty()) else {
        return Ok(None);
    };
    if run.code == 0 || run.timed_out {
        return Ok(None);
    }
    let failing_tests = crate::resumen::count(summary)
        .is_some_and(|c| crate::verdict::cuenta_con_fallos(c.fallidos, c.errores));
    if failing_tests {
        return Ok(None);
    }
    let Some(cut) = crate::verdict::fase_roja(&run.output).map(str::to_string) else {
        return Ok(None);
    };
    let Some(index) = setup.phases.iter().position(|p| {
        let head: String = p.chars().take(120).collect();
        head == cut
    }) else {
        return Ok(None);
    };
    let phase = setup.phases[index].clone();
    let on_base = match crate::tree::run(
        &crate::tree::Setup {
            tip: base.to_string(),
            phases: vec![phase.clone()],
            junit: Vec::new(),
            clean_junit: false,
            ..setup.clone()
        },
        git,
        true,
    ) {
        Ok(ran) => ran.run,
        Err(e) => {
            run.output.push_str(&format!(
                "[fase-heredada] {cut}: base not checked ({e}); the red stands\n"
            ));
            return Ok(None);
        }
    };
    if on_base.code == 0 || on_base.timed_out || on_base.signaled {
        return Ok(None);
    }
    let short: String = base.chars().take(12).collect();
    run.output.push_str(&format!(
        "[fase-heredada] {cut}: also red on base {short}\n"
    ));
    let rest = &setup.phases[index + 1..];
    if rest.is_empty() {
        run.code = 0;
        run.signaled = false;
        return Ok(Some(phase));
    }
    let after = crate::tree::run_con_corte(
        &crate::tree::Setup {
            phases: rest.to_vec(),
            junit: Vec::new(),
            clean_junit: false,
            ..setup.clone()
        },
        git,
        true,
        corte,
    )?;
    run.output.push_str(&after.run.output);
    run.timings.extend(after.run.timings);
    run.code = after.run.code;
    run.timed_out = after.run.timed_out;
    run.signaled = after.run.signaled;
    run.cancelled = after.run.cancelled;
    Ok(Some(phase))
}

/// Run the full declared suite over `req.head` (the merge's F) and record it.
///
/// Green cache by tree: a tree that already passed records a `cache` row
/// (with a stage) and runs nothing. Errors are configuration or git failures.
pub fn full(
    req: &FullRequest,
    git: &dyn relay_git::arbol::Git,
    tool: &Path,
) -> Result<Report, Error> {
    full_con_retiro(req, git, tool, &|| None)
}

/// [`full`] for a merge row: `retirada` is asked before every phase, once
/// the slot is held, and `Some(detail)` ends the run there without a verdict
/// ([`FILA_RETIRADA`]). The caller owns the rule; this crate knows no orders.
pub fn full_con_retiro(
    req: &FullRequest,
    git: &dyn relay_git::arbol::Git,
    tool: &Path,
    retirada: &dyn Fn() -> Option<String>,
) -> Result<Report, Error> {
    let tip = git
        .correr(
            &req.project,
            &["rev-parse", "--verify", &format!("{}^{{commit}}", req.head)],
        )
        .map_err(fail)?;
    let tree = git
        .correr(&req.project, &["rev-parse", &format!("{tip}^{{tree}}")])
        .map_err(fail)?;
    // The config comes from the judged tree (F), never from the main
    // checkout: a PR that declares its gate and JUnit is judged by them.
    let (config, origen) = config_del_arbol(git, &req.project, &tip)?;
    let padre = first_parent_of_merge(git, &req.project, &tip);
    // The main a batch was built from; `None` when it does not read.
    let origen_lote = req
        .lote
        .as_ref()
        .and_then(|l| contained_commit(git, &req.project, &l.origen, &tip));
    // Lock rule (rule 4): F against the main it was built over (its first
    // parent, or the origin of its batch). A changed gate key needs the
    // `candados-ok` seal on the head that changes it; without it this
    // refusal names the keys and nothing runs.
    let rechazo = match (&req.lote, &origen_lote, &padre) {
        (Some(lote), Some(origen), _) => {
            rechazo_candado_lote(git, &req.project, origen, &tip, &lote.sellos)?
        }
        (_, _, Some(main)) => {
            rechazo_candado_gate(git, &req.project, main, &tip, req.candados_ok.as_deref())?
        }
        _ => None,
    };
    if let Some(motivo) = rechazo {
        return Err(Error::Refused(motivo));
    }
    if config.junit.is_empty() {
        return Err(Error::Refused(no_junit(&origen)));
    }
    if let Some(bad) = config.junit.iter().find(|j| !crate::tree::relative(j)) {
        return Err(Error::Refused(format!(
            "junit debe ser relativo dentro del árbol del gate: {bad:?}"
        )));
    }
    // REGISTRO-TRAS-MERGE A: la completa también verifica el árbol generado.
    if let Err(motivo) = crate::arbol_generado::verificar_commit_frente_a(
        &req.project,
        &tip,
        req.gate_base.as_deref(),
    ) {
        let project_name = relay_core::fs::canonical(&req.project)
            .unwrap_or_else(|_| req.project.clone())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return rechazo_arbol_completa(req, &project_name, &tip, &tree, &motivo);
    }
    let gate_base = match &req.gate_base {
        Some(base) => Some(
            relay_git::base_de_trabajo(git, &req.project, base, &tip)
                .ok_or_else(|| fail(format!("git merge-base {base} {tip}: sin base común")))?,
        ),
        None => None,
    };
    let project_name = relay_core::fs::canonical(&req.project)
        .unwrap_or_else(|_| req.project.clone())
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let reason = req
        .regate
        .as_ref()
        .map(|r| format!("regate: {r}"))
        .or_else(|| req.reason.clone());
    let mut row = Map::new();
    let mut put = |k: &str, v: Value| {
        row.insert(k.to_string(), v);
    };
    put(
        "inicio",
        Value::from(iso_utc(relay_core::entorno::epoch_now_secs())),
    );
    put("proyecto", Value::from(project_name));
    put("ticket", json!(req.ticket));
    put("pr", json!(req.pr));
    put("clase", Value::from(req.class.clone()));
    put("sha", Value::from(tip.clone()));
    put("tree", Value::from(tree.clone()));
    if let Some(stage) = &req.stage {
        put("etapa", Value::from(stage.clone()));
    }
    if let Some(base) = &gate_base {
        put("gate_base", Value::from(base.clone()));
    }
    if let Some(reason) = &reason {
        put("motivo", Value::from(reason.clone()));
    }
    if let Some(regate) = &req.regate {
        put("regate", Value::from(regate.clone()));
    }
    if let Some(dev) = &req.sha_dev {
        put("sha_dev", Value::from(dev.clone()));
    }
    if config.gate_entrega.is_none() {
        // Without the delivery contract the full suite is the only gate.
        put("sin", json!(["afectados"]));
    }
    if req.regate.is_none() && already_green(git, &req.project, &req.gestion, &tree) {
        if req.stage.is_some() {
            for (k, v) in [
                ("resultado", json!("cache")),
                ("fallos", json!([])),
                ("espera_s", json!(0)),
                ("duracion_s", json!(0)),
                ("salida_por_hilo", json!(true)),
                ("carga_1m", json!(load_1m())),
                ("modo", json!("completa")),
                ("tests", Value::Null),
            ] {
                row.insert(k.to_string(), v);
            }
            record(&req.gestion, &row)?;
        }
        return Ok(Report {
            outcome: Outcome::Ok,
            row,
            output: String::new(),
        });
    }
    let command = config
        .gate
        .as_ref()
        .map(|c| serde_json::to_value(c).unwrap_or(Value::Null))
        .unwrap_or(Value::Null);
    let mut steps = phases(&command);
    let verifier = req.project.join(VERIFIER);
    let in_place = steps.is_empty();
    if in_place {
        if !verifier.is_file() {
            return Err(Error::Refused(NO_GATE.to_string()));
        }
        // The phase runs under `proceso::shell()` (see `run_phases_con_corte`);
        // its `bash` resolves inside that shell (Git Bash on Windows, whose
        // PATH leads with its own bin — never the WSL stub a bare Windows
        // PATH can carry). The verifier path must ride quoted in its
        // external spelling: a bare `display()` (`C:\...`) is mangled by
        // that shell's backslash escapes and split on spaces.
        steps = vec![format!(
            "bash {} {}",
            relay_core::texto::citar(&relay_core::fs::ruta_externa(&verifier)),
            relay_core::texto::citar(&tip)
        )];
    }
    let maquina = maquina(&req.project, &config)?;
    let mut extra = maquina.env;
    // COLA-UNA-PUERTA: main moved outside the queue under an F that already
    // passed the full suite; the declared selection over `desde..F` covers
    // the PR and every outside commit, so the suite does not start over.
    let desde = (!in_place)
        .then(|| selection_since(req, &config, git, &tip))
        .flatten();
    // What this F brings to main starts at its first parent, or at the
    // origin of its batch; an unreadable origin never falls back to the
    // parent, which would leave the earlier PRs out.
    let medida = if req.lote.is_some() {
        origen_lote.as_deref()
    } else {
        padre.as_deref()
    };
    // Without a green base, the selection over F itself (`medida..F`)
    // replaces the full suite when it resolves narrowly;
    // a `complete_suite` request always runs the whole declared suite.
    let sobre_f = if desde.is_none() && !in_place && !req.complete_suite {
        selection_over_f(req, &config, git, medida, &tip)
    } else {
        None
    };
    let seleccion = desde.clone().or(sobre_f);
    // The diff the phase guards of a whole suite judge.
    let diff_base = if req.lote.is_some() {
        origen_lote.clone()
    } else {
        gate_base.clone()
    };
    if let Some((base, selection)) = &seleccion {
        steps = selection.clone();
        extra.insert("GATE_BASE".to_string(), base.clone());
        extra.insert("GATE_HEAD".to_string(), tip.clone());
        if desde.is_some() {
            row.insert(
                "motivo".to_string(),
                Value::from(format!("{OUTSIDE_ADVANCE} {base:.12}..F")),
            );
            row.insert("desde_verde".to_string(), Value::from(base.clone()));
        } else {
            row.insert(
                "motivo".to_string(),
                Value::from(format!("{SELECTION_OVER_F} {base:.12}..F")),
            );
            row.insert("seleccion_desde".to_string(), Value::from(base.clone()));
        }
    } else if let Some(base) = &diff_base {
        if base != &tip {
            // The full branch exports the same pair (the base resolved above
            // and the tip), so a phase guard can read the diff it must judge;
            // without a resolved base both stay absent and guards fail closed.
            // A base resolved to the tip itself (the inherited-red rerun asks
            // for the base tree alone) would export an empty diff and let
            // every guard skip, so that case also leaves both absent.
            extra.insert("GATE_BASE".to_string(), base.clone());
            extra.insert("GATE_HEAD".to_string(), tip.clone());
        }
    }
    let steps = crate::seleccion::expandir_pasos(steps, &config, git, &req.project, &extra)
        .map_err(Error::Refused)?;
    let load = load_1m();
    let setup = crate::tree::Setup {
        project: req.project.clone(),
        gestion: req.gestion.clone(),
        tool: tool.to_path_buf(),
        tip: tip.clone(),
        phases: steps,
        junit: config.junit.clone(),
        known_failures: config.fallos_conocidos.clone(),
        extra,
        state: maquina.state,
        timeout_s: config.topes.gate_tope_s,
        test_max_s: config.topes.pt_test_max_s,
        failures_max: config.topes.pt_fallos_max,
        clean_junit: false,
        disco: req.disco,
    };
    let started = std::time::Instant::now();
    // GATE-CANCELA-MERGEADA: before each phase the run asks whether the PR
    // it judges is still open and its row still stands.
    let corte = || crate::tree::corte_pr(&req.project, req.pr).or_else(retirada);
    let crate::tree::Ran {
        mut run,
        summary,
        detail,
        no_data,
        warnings: warnings_run,
        seeded,
    } = if in_place {
        crate::tree::in_place_con_corte(&setup, true, &corte)?
    } else {
        crate::tree::run_con_corte(&setup, git, true, &corte)?
    };
    let inherited = if in_place {
        None
    } else {
        let base = gate_base.clone().or(padre);
        inherit_red_phase(
            &setup,
            &mut run,
            summary.as_ref(),
            base.as_deref(),
            git,
            &corte,
        )?
    };
    let warnings: Vec<String> = maquina.warnings.into_iter().chain(warnings_run).collect();
    for warning in &warnings {
        run.output
            .push_str(&format!("[politica-tests] {warning}\n"));
    }
    let elapsed = started.elapsed().as_secs_f64().round() as u64;
    let names = crate::resumen::failure_names(summary.as_ref());
    let (result, outcome, _) = classify(
        &run,
        summary.as_ref(),
        names.as_ref(),
        config.topes.gate_tope_s,
        if seleccion.is_some() {
            NO_RESULTS
        } else {
            NO_RESULTS_FULL
        },
        seleccion.is_some(),
    );
    // A red with named failures is re-run alone on the tested tree: what
    // passes alone is machine-dependent, not a regression of the PR.
    let isolation = match (&outcome, &names) {
        (Outcome::Red { .. }, Some(failed)) if !failed.is_empty() => {
            match crate::heredado::pedido(&req.project, &req.gestion, tool, &tip, failed, req.disco)
            {
                Ok(order) => isolate_same_tree(&order, failed, git),
                Err(_) => Isolation::Unavailable,
            }
        }
        _ => Isolation::Unavailable,
    };
    let settled = settle_red(
        run.code,
        names,
        seleccion.is_some(),
        crate::verdict::fase_roja(&run.output),
        result,
        outcome,
        &isolation,
    );
    if let Some(marker) = settled.marker.as_deref() {
        run.output.push_str(marker);
    }
    let mut warnings = warnings;
    warnings.extend(settled.notices);
    let result = match settled.result {
        "ok" if seleccion.is_some() => "ok-incremental",
        other => other,
    };
    if let Some(phase) = inherited {
        row.insert("fase_heredada".to_string(), Value::from(phase));
    }
    if matches!(settled.outcome, Outcome::NoResults { .. }) {
        row.insert("motivo".to_string(), Value::from("sin-resultados"));
    } else if let Some(detalle) = &run.cancelled {
        let motivo = if detalle.starts_with(PR_MERGEADA) {
            PR_MERGEADA
        } else {
            FILA_RETIRADA
        };
        row.insert("motivo".to_string(), Value::from(motivo));
    }
    // SLOT-WAIT: the queue wait plus every heavy slot this run waited for,
    // so the panel and the metrics show the gate time lost to slots.
    let ranuras_s = espera_ranuras(&run.output);
    for (k, v) in [
        // GATE-TARGET-SEMBRADO: whether the tree started seeded.
        ("sembrado", json!(seeded)),
        ("espera_s", json!(redondear_s(req.wait_s + ranuras_s))),
        ("espera_ranuras_s", json!(redondear_s(ranuras_s))),
        ("duracion_s", json!(elapsed.max(1))),
        ("salida_por_hilo", json!(true)),
        ("resultado", json!(result)),
        ("carga_1m", json!(load)),
        (
            "modo",
            json!(if seleccion.is_some() {
                "incremental"
            } else {
                "completa"
            }),
        ),
    ] {
        row.insert(k.to_string(), v);
    }
    if !run.timings.is_empty() {
        let timings: Map<String, Value> = run
            .timings
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        row.insert("fases".to_string(), Value::Object(timings));
    }
    if let Some(flaky) = summary.as_ref().map(|s| s.flaky).filter(|f| *f > 0) {
        row.insert("flaky".to_string(), json!(flaky));
    }
    record_test_split(
        &mut row,
        &run,
        started.elapsed().as_secs_f64(),
        &detail,
        no_data.as_ref(),
    );
    fill(
        &mut row,
        (summary.as_ref(), settled.names.clone(), &warnings),
        json!(settled.names.clone().unwrap_or_default()),
    );
    if let Some(motive) = settled.motive.as_deref() {
        row.insert("motivo".to_string(), Value::from(motive));
    }
    if let Some(secs) = settled.secs {
        row.insert(
            "ambiente_s".to_string(),
            json!((secs * 100.0).round() / 100.0),
        );
    }
    save_log(&req.gestion, &mut row, &run.output);
    let red = matches!(settled.outcome, Outcome::Red { .. });
    record_judged(&req.gestion, &row, red)?;
    // A selection proves the delta, not the whole tree: never cached green.
    if seleccion.is_none() && green(&row) {
        mark_green(git, &req.project, &req.gestion, &tree);
    }
    Ok(Report {
        outcome: settled.outcome,
        row,
        output: run.output,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// PUE-5: over the inherited maps the canonical house variable wins
    /// over the legacy alias, and with only the alias the slot dir is the
    /// one it has always named.
    #[test]
    fn slot_machine_dir_da_precedencia_a_la_casa_canonica() {
        let mapa = |pares: &[(&str, &str)]| -> BTreeMap<String, String> {
            pares
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };
        let vacio = BTreeMap::new();
        let ambas = mapa(&[
            ("AGENT_RELAY_CASA", "/tmp/casa-canonica"),
            ("AGENT_RELAY_DIR", "/tmp/casa-vieja"),
        ]);
        assert_eq!(
            slot_machine_dir(&vacio, &ambas),
            Some(PathBuf::from("/tmp/casa-canonica"))
        );
        let solo_legacy = mapa(&[("AGENT_RELAY_DIR", "/tmp/casa-vieja")]);
        assert_eq!(
            slot_machine_dir(&vacio, &solo_legacy),
            Some(PathBuf::from("/tmp/casa-vieja"))
        );
        let canonica_en_blanco = mapa(&[
            ("AGENT_RELAY_CASA", " "),
            ("AGENT_RELAY_DIR", "/tmp/casa-vieja"),
        ]);
        assert_eq!(
            slot_machine_dir(&vacio, &canonica_en_blanco),
            Some(PathBuf::from("/tmp/casa-vieja"))
        );
    }

    #[test]
    fn los_tests_de_arbol_van_en_una_sola_llamada() {
        let config = ProyectoConfig {
            tests_arbol: vec![
                "-p a --test t".into(),
                "-p b --test it -E 'test(/^x::/)'".into(),
                "-p c".into(),
                "-p d --test u --nocapture".into(),
            ],
            ..ProyectoConfig::default()
        };
        assert_eq!(
            tests_arbol_phases(&config),
            vec![
                format!(
                    "{NEXTEST} --test it --test t -p a -p b -p c -E \
                     'binary_id(a::t) | (binary_id(b::it) & test(/^x::/)) | package(c)'"
                ),
                format!("{NEXTEST} -p d --test u --nocapture"),
            ]
        );
    }

    // GATE-DISCO-SE-REINTENTA: low disk is its own verdict, told apart
    // from a generic infrastructure error without reading its text; any
    // other error still closes as a plain error.
    #[test]
    fn un_disco_bajo_no_es_un_error_generico() {
        let disco = Verdict::of(Err(Error::DiscoBajo {
            donde: "/volumen".to_string(),
            libre_gb: 5.0,
            min_gb: 20.0,
        }));
        assert!(
            matches!(&disco, Verdict::DiscoBajo { detalle, libre_gb, min_gb }
                if *libre_gb == 5.0
                    && *min_gb == 20.0
                    && detalle.contains("disco bajo en /volumen: 5.0 GB libres < 20 GB")),
            "{disco:?}"
        );
        assert_eq!(
            Verdict::of(Err(Error::Payload("git roto".to_string()))),
            Verdict::Error("payload: git roto".to_string())
        );
    }

    // GATE-PRIORIDAD-RANURA: every slot wait line sums in, anything else
    // stays out.
    #[test]
    fn espera_ranuras_suma_las_lineas_de_espera() {
        let prefijo = relay_core::entorno::SLOT_WAIT_PREFIX;
        let salida = format!(
            "relay: esperando una ranura pesada (2/2 ocupadas en la máquina)\n\
             {prefijo}12.3 s\n\
             some phase output\n\
             {prefijo}0.4 s\n\
             {prefijo}nota bene\n"
        );
        assert!((espera_ranuras(&salida) - 12.7).abs() < 1e-9);
        assert_eq!(espera_ranuras("clean output\n"), 0.0);
    }

    // SELECCION-ARBOL: the declared tree tests go first and always, so a diff
    // that touches only one crate cannot leave them out.
    #[test]
    fn la_seleccion_antepone_los_tests_de_arbol_al_gate_de_entrega() {
        let config = ProyectoConfig {
            tests_arbol: vec!["-p relay-log --test arch_s9".to_string()],
            gate_entrega: Some(relay_config::proyecto::ListaFases::Varias(vec![
                relay_config::proyecto::FaseEntrega::Lenta("echo seleccion".to_string()),
            ])),
            ..ProyectoConfig::default()
        };
        assert_eq!(
            phases(&selection(&config)),
            vec![
                "cargo nextest run --profile ci -p relay-log --test arch_s9".to_string(),
                "echo seleccion".to_string(),
            ]
        );
    }

    // MERGE-SELECCION-WINDOWS: `gate_fusion` phases run only at the end of
    // a merge selection that replaces the full suite; the delivery
    // selection never carries them, and without the key nothing changes.
    #[test]
    fn gate_fusion_phases_append_only_to_a_replacing_selection() {
        let config = ProyectoConfig {
            gate_entrega: Some(relay_config::proyecto::ListaFases::Uno(
                "echo entrega".to_string(),
            )),
            gate_fusion: Some(relay_config::proyecto::StrOLista::Lista(vec![
                "echo fusion".to_string(),
            ])),
            ..ProyectoConfig::default()
        };
        assert_eq!(gate_fusion_phases(&config), vec!["echo fusion"]);
        assert_eq!(
            with_gate_fusion(&config, phases(&selection(&config))),
            Some(vec!["echo entrega".to_string(), "echo fusion".to_string()])
        );
        assert_eq!(
            phases(&selection(&config)),
            vec!["echo entrega".to_string()],
            "delivery carries no fusion phase"
        );
        let bare = ProyectoConfig {
            gate_fusion: Some(relay_config::proyecto::StrOLista::Texto(
                "echo GATE_BASE".to_string(),
            )),
            ..ProyectoConfig::default()
        };
        assert_eq!(
            with_gate_fusion(&bare, vec!["echo entrega".to_string()]),
            None,
            "a bare GATE_BASE in a fusion phase refuses the selection"
        );
        assert!(gate_fusion_phases(&ProyectoConfig::default()).is_empty());
    }

    // ENTREGA-CHEQUEO-WINDOWS: a phase declared in both `gate_entrega` and
    // `gate_fusion` runs once in a replacing merge selection, never twice;
    // a fusion-only phase still appends.
    #[test]
    fn gate_fusion_does_not_repeat_a_phase_the_selection_already_carries() {
        let windows =
            "if scripts/gate-fases.sh windows; then cargo check --workspace --all-targets --target x86_64-pc-windows-gnu; fi"
                .to_string();
        let config = ProyectoConfig {
            gate_entrega: Some(relay_config::proyecto::ListaFases::Varias(vec![
                relay_config::proyecto::FaseEntrega::Lenta(windows.clone()),
                relay_config::proyecto::FaseEntrega::Lenta("echo clippy".to_string()),
            ])),
            gate_fusion: Some(relay_config::proyecto::StrOLista::Lista(vec![
                windows.clone(),
                "echo fusion-only".to_string(),
            ])),
            ..ProyectoConfig::default()
        };
        assert_eq!(
            with_gate_fusion(&config, phases(&selection(&config))),
            Some(vec![
                windows.clone(),
                "echo clippy".to_string(),
                "echo fusion-only".to_string(),
            ]),
            "the windows phase appears once, before the fusion-only phase"
        );
    }

    #[test]
    fn sin_tests_de_arbol_ni_gate_de_entrega_la_seleccion_es_vacia() {
        assert!(phases(&selection(&ProyectoConfig::default())).is_empty());
    }
}
