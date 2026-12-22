//! Config del proyecto (`.agent-relay/proyecto.toml`, reserva `.scrum.toml`).
//!
//! Espejo de solo lectura de `scripts/core/config.py` + `receipt_contract`:
//! el versionado manda, `local.toml` sigue y el legacy solo rellena (con
//! aviso cuando es la única config, igual que Python); la excepción es
//! `harness` y `modelo` de un rol, que los fija la máquina en `local.toml`.
//! `[project]` se aplana
//! por archivo antes de fusionar. Un `.toml` desconocido en `.agent-relay/`
//! es error explícito. Un campo desconocido es lo que separa los dos modos
//! del lector único (CONFIG-DESFASE-BINARIO): el estricto ([`leer_estricto`],
//! [`desde_texto`]) lo rechaza —lo usan `relay generar`, el chequeo de config
//! del gate y los tests de config, para atrapar errores de tipeo— y el
//! tolerante ([`leer`], [`leer_tolerante`], [`desde_texto_tolerante`]) poda
//! las claves desconocidas a cualquier profundidad, deja un aviso en stderr
//! una vez por proceso y entrega las conocidas: es el modo de todos los
//! demás lectores, para que una clave nueva en `main` no tumbe al binario
//! instalado anterior mientras no se reinstala.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use relay_core::evento::Confidence;

use crate::roles::RolEntrada;
use crate::topes::Topes;
use crate::Error;

/// Rutas que abre el lector único (las mismas que `core.config`).
pub const RUTA_CONFIG: &str = ".agent-relay/proyecto.toml";
pub const RUTA_LOCAL: &str = ".agent-relay/local.toml";
pub const RUTA_RESERVA: &str = ".scrum.toml";
const TABLA_PROYECTO: &str = "project";

/// Texto o lista (`gate`, `rojo` aceptan ambas, como Python).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum StrOLista {
    Texto(String),
    Lista(Vec<String>),
}

impl Default for StrOLista {
    /// Sin declarar: el texto vacío (como el `String` de serie anterior).
    fn default() -> Self {
        StrOLista::Texto(String::new())
    }
}

/// Una fase de `gate_entrega`: el comando más si corre antes de encolar.
///
/// Una cadena es una fase lenta (como antes); una tabla
/// `{ cmd = "...", quick = true }` también corre en el worktree cuando
/// `entregar` revisa antes de encolar (DELIVER-NATIVE-UNBLOCK).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FaseEntrega {
    Lenta(String),
    Rapida(FaseRapida),
}

/// Tabla de fase: el comando y si corre antes de encolar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaseRapida {
    pub cmd: String,
    /// Sin declarar es lenta, como una cadena.
    #[serde(default)]
    pub quick: bool,
}

/// `gate_entrega`: un comando o una fase por elemento de la lista.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ListaFases {
    Uno(String),
    Varias(Vec<FaseEntrega>),
}

impl ListaFases {
    /// `(comando, quick)` por fase, en orden; una cadena es lenta.
    #[must_use]
    pub fn fases(&self) -> Vec<(String, bool)> {
        let fases: Vec<FaseEntrega> = match self {
            ListaFases::Uno(s) => vec![FaseEntrega::Lenta(s.clone())],
            ListaFases::Varias(v) => v.clone(),
        };
        fases
            .into_iter()
            .map(|f| match f {
                FaseEntrega::Lenta(s) => (s, false),
                FaseEntrega::Rapida(t) => (t.cmd, t.quick),
            })
            .collect()
    }
}

/// `ui`: booleano o lista de globs (fail closed: sin declaración, `None`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum UiValor {
    Fijo(bool),
    Globs(Vec<String>),
}

/// `[firma]`: protected zones. Inside them the PO signs ([`politica`]);
/// outside, the automatic reviewers decide and no signature is required.
///
/// A missing or empty `zonas` fails closed (everything is a zone).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FirmaCfg {
    /// Glob patterns (same matching as `ui`), relative to the repo root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zonas: Vec<String>,
}

/// `[revisores]`: reviewer sessions the motor launches when the PR head
/// changes (REVISORES-AL-REGISTRAR, RONDA-POR-HEAD).
///
/// Absent section: nothing runs. `n` caps how many lenses run per head and
/// `lentes` names them in order (one session per lens, the executor comes
/// from `[roles.revisor]`). `lentes_zona` adds lenses only on heads touching
/// a `[firma]` zone, beyond `n` and in shadow (LENTE-NUCLEO). `decide` says
/// whether the round's combined verdict moves the order
/// (VEREDICTO-COMBINADO), and `confianza_min` is the least confidence every
/// vote needs for that verdict to act (absent: `high`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RevisoresCfg {
    /// How many lenses run per registered head (0: none).
    #[serde(default)]
    pub n: usize,
    /// Lenses to run, in order; `n` trims the list.
    #[serde(default)]
    pub lentes: Vec<String>,
    /// Lenses added only when the head touches a `[firma]` zone. They run
    /// after `lentes`, do not count against `n`, and stay out of the
    /// combined verdict until FIRMA-ZONAS.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lentes_zona: Vec<String>,
    /// Comparable heads `relay metricas` measures the lenses over (the last
    /// ones); absent: 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ventana: Option<usize>,
    /// `[revisores.criterio]`: the exit thresholds `relay metricas` checks
    /// the measured lenses against. Absent: no verdict is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criterio: Option<CriterioRevisoresCfg>,
    /// Whether the combined verdict decides (VEREDICTO-COMBINADO); absent:
    /// `off`.
    #[serde(default, skip_serializing_if = "Decide::is_off")]
    pub decide: Decide,
    /// Minutes the signature request waits for the lenses of a head before
    /// going out without them (REVISION-ANTES-DE-FIRMA). Absent: 12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub espera_max_min: Option<u64>,
    /// Least confidence every vote needs for the combined verdict to act
    /// (`low`, `medium` or `high`); absent: `high`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confianza_min: Option<Confidence>,
    /// Concurrent reviewer sessions this project may run outside the dev
    /// quota, still under the machine cap. Absent: the lenses of one
    /// round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cupo: Option<usize>,
}

/// `[revisores] decide`: where the reviewers' combined verdict moves the
/// order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decide {
    /// Shadow decision: measured by `relay metricas`, no transition.
    #[default]
    Off,
    /// The verdict approves or returns heads outside every `[firma]` zone;
    /// a head in a zone stays a shadow decision.
    FueraDeZona,
    /// Only an approval outside every `[firma]` zone and with no deleted
    /// assertions decides; returns and escalations stay shadow decisions.
    AprobarFueraDeZona,
}

impl Decide {
    /// Whether the verdict is only a shadow decision.
    #[must_use]
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

/// `[revisores.criterio]`: thresholds of the reviewers' exit criterion, as
/// fractions (`0.05` is 5 %). Each one is optional; an absent one is not
/// checked. Only `relay metricas` reads them, and it only reports.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CriterioRevisoresCfg {
    /// Least comparable heads measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heads_min: Option<usize>,
    /// Highest fraction of lens runs that fell without a verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caidas_max: Option<f64>,
    /// Least fraction of human returns (PM and PO) some lens also returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recall_min: Option<f64>,
    /// Highest fraction of lens returns over a head a human approved and
    /// that merged without a red.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub falsas_max: Option<f64>,
}

impl RevisoresCfg {
    /// The lenses that actually run: the first `n` declared, without
    /// duplicates or blanks.
    #[must_use]
    pub fn vigentes(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for lente in &self.lentes {
            let lente = lente.trim();
            if lente.is_empty() || out.iter().any(|l| l == lente) {
                continue;
            }
            out.push(lente.to_string());
            if out.len() >= self.n {
                break;
            }
        }
        out
    }

    /// Minutes the signature request waits for the lenses (12 when absent).
    #[must_use]
    pub fn espera_max_min(&self) -> u64 {
        self.espera_max_min.unwrap_or(12)
    }

    /// Least confidence a vote needs (high when absent).
    #[must_use]
    pub fn confianza_min(&self) -> Confidence {
        self.confianza_min.unwrap_or(Confidence::High)
    }

    /// Reviewer sessions launched outside the dev quota (their own
    /// small cap): one round's lenses when absent, at least one.
    #[must_use]
    pub fn cupo(&self) -> usize {
        self.cupo
            .unwrap_or_else(|| (self.vigentes().len() + self.vigentes_zona().len()).max(1))
    }

    /// The extra lenses of a head touching a `[firma]` zone: trimmed, without
    /// blanks, duplicates or lenses already in [`Self::vigentes`]. They do
    /// not count against `n`.
    #[must_use]
    pub fn vigentes_zona(&self) -> Vec<String> {
        let base = self.vigentes();
        let mut out: Vec<String> = Vec::new();
        for lente in &self.lentes_zona {
            let lente = lente.trim();
            if lente.is_empty() || base.iter().any(|l| l == lente) || out.iter().any(|l| l == lente)
            {
                continue;
            }
            out.push(lente.to_string());
        }
        out
    }
}

/// `[seleccion]`: which units of the tree a delivery gate tests.
///
/// The core expands `{seleccion}` in a `gate_entrega` phase into the
/// selectors of the units the diff touches plus every unit that depends on
/// them (`grafo`), or into `todas` when that reaches every unit, the diff
/// touches no unit, or anything is unclear (fail-closed). With `todas` the
/// declared `tests_arbol` phases are not repeated: the whole run holds them.
///
/// `amplia` is the fraction of the head's units from which the selection
/// counts as the whole suite: its `{seleccion}` phase is not run (the full
/// suite decides at merge) and the row names `seleccion-amplia: N de M
/// unidades`. Absent, the selection always runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeleccionCfg {
    /// Directory whose children are the units (`crates`).
    pub unidades: String,
    /// How a unit names the units it depends on: `cargo` reads each unit's
    /// `Cargo.toml` at the tested head; `ninguno` selects only touched units.
    pub grafo: String,
    /// Selector of one unit; `{unidad}` expands to its name (`-p {unidad}`).
    pub por_unidad: String,
    /// Selector of every unit (`--workspace`).
    pub todas: String,
    /// Fraction of the head's units at which the delivery selection is the
    /// whole suite (`0.8`): its `{seleccion}` phase is skipped. Absent, it
    /// always runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amplia: Option<f64>,
}

/// `[resources.cache]`: one shared compiled-dependency cache per project.
///
/// The project declares the cache directory and the environment every
/// process of the project runs with. The core only creates `dir`, expands
/// `{dir}` in the values and injects the result; it never shares outputs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CacheResources {
    /// Cache directory; a leading `~` expands to the home directory.
    pub dir: String,
    /// Extra environment for every process of the project; `{dir}` expands
    /// to the cache directory.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub env: HashMap<String, String>,
    /// Program that must be on PATH for the env to apply (e.g. `sccache`);
    /// missing it fails open (no env, one warning), never red.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<String>,
    /// Command that starts the cache's shared server, if it has one
    /// (`sccache --start-server`). The core runs it before handing out the
    /// env, from a stable environment: the declared env plus `TMPDIR` under
    /// `dir`, so a server started by one gate never keeps that gate's
    /// temporary directory (which the gate deletes when it ends). Already
    /// running or failing changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// Command that stops the cache's shared server, when it has one.
    /// A server that is already running ignores its startup command and
    /// keeps the environment it was born with, so when this is declared
    /// the core records the env it started the server with in
    /// `<dir>/server.env`; if the declared env no longer matches that
    /// record (or there is none), it runs this command before `server`
    /// and records the new env. Absent, `server` runs exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_stop: Option<String>,
}

/// `[resources.heavy]`: commands that take one of the machine's slots.
///
/// Each entry is a program plus the argument prefix that makes it heavy
/// (`"cargo build"`); a bare program makes every call heavy. The core puts a
/// shim per program first on PATH; nothing here names a language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeavyResources {
    /// Heavy commands, as `program [argument prefix]`.
    pub commands: Vec<String>,
}

/// `[dev_limits]`: bounds of every dev child of the project
/// (DEV-RECURSOS-ACOTADOS). Absent, the launcher computes the thread cap
/// from the machine (`relay_core::dev_limits::threads_for`); with
/// `threads`, that value rules for every capped variable the project does
/// not pin itself in `[entorno_dev]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DevLimitsCfg {
    /// Thread cap for every dev child; absent (or zero, which warns and
    /// falls back) the launcher computes it from the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u64>,
}

/// `[resources]`: project-declared resource locations: shared stores plus
/// build output. The core never names a language: each language lists its
/// own build output under `build_dirs` (`target`, `node_modules/.cache`,
/// `dist`, ...); the engine only removes what is listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResourcesCfg {
    /// Shared project stores (`[resources.cache]`); absent changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheResources>,
    /// Heavy commands that take a machine slot (`[resources.heavy]`,
    /// RESOURCES-SLOTS); absent changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heavy: Option<HeavyResources>,
    /// Build output inside the request worktree, freed on PR registration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub build_dirs: Vec<String>,
    /// Seed new dev worktrees from a compiled main tree (TARGET-CLONADO):
    /// `false` opts the project out. Absent seeds whenever a compiled seed
    /// and a copy primitive exist, failing open otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed_build_dirs: Option<bool>,
}

/// Default share of the suite above which a slow test earns an `[encargo]`
/// to the PO: 5 % of the project's suite time.
fn default_slow_share_percent() -> f64 {
    5.0
}

/// `[gate_tests]`: thresholds of the per-test gate report. Absent, the
/// defaults rule: a new flaky test always notifies, a slow test notifies
/// above its share of the suite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GateTestsCfg {
    /// Slow tests at or above this share of the suite time (%) earn an
    /// `[encargo]` (5.0 when absent).
    #[serde(default = "default_slow_share_percent")]
    pub slow_share_percent: f64,
    /// A newly flaky test earns an `[encargo]` (true when absent).
    #[serde(default = "default_true")]
    pub notify_flaky: bool,
}

fn default_true() -> bool {
    true
}

impl Default for GateTestsCfg {
    fn default() -> Self {
        Self {
            slow_share_percent: default_slow_share_percent(),
            notify_flaky: true,
        }
    }
}

/// `[lote]`: topes de la línea-lote; lo ausente apaga, no inventa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoteCfg {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_lineas: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_lineas_lote: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub espera_max_min: Option<u64>,
}

/// Una `[[regla]]` del registro único de reglas de proceso.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Regla {
    pub id: String,
    pub porque: String,
    pub arreglo: String,
    pub dueno: String,
    pub ticket: String,
    pub ruta: String,
}

/// One `[mapa] preparar` entry (MAPA-PREPARAR): `listo` is a path
/// relative to the project whose existence means the tool is
/// initialized; `comando` (program plus argv, never a shell string)
/// runs in the project only while `listo` is missing. The core names
/// no tool: both strings come from config.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrepararCfg {
    /// Relative path whose existence marks the tool ready.
    #[serde(default)]
    pub listo: String,
    /// Initialization command template (program plus arguments).
    #[serde(default)]
    pub comando: String,
}

/// `[mapa]`: external commands that map the code (the exploration query,
/// the delivery duplicate warning and the ticket-registration map).
///
/// The core names no tool: each template carries the program plus its
/// placeholders, each substituted as a whole argument, never through a
/// shell. Without this table the launcher
/// adds nothing to the prompt. `duplicados` is the delivery-time twin
/// (`{worktree}`, `{base}` placeholders); absent, the delivery notes
/// `sin-config` and warns about nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapaCfg {
    /// Exploration query template (MAPA-EXPLORACION) with `{q}` and
    /// `{worktree}` placeholders, run once per new objective after the
    /// session's read streak reaches `racha`. Absent turns the streak off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consulta: Option<String>,
    /// Reads without an edit before `consulta` fires for a new objective
    /// (6 when absent or zero).
    #[serde(default = "mapa_racha")]
    pub racha: u64,
    /// `[mapa] alta`: command template(s) run by `relay status alta`
    /// (`{proyecto}`, `{worktree}` — the proyecto checkout itself here —,
    /// `{titulo}`, `{files}` and, one run per discovered file, `{file}`
    /// placeholders); its stdout is printed for whoever registers the
    /// ticket. A single string keeps the original behaviour; a list runs
    /// every command in order under one shared `max_chars`/`timeout_s`
    /// budget, with `{file}` commands fed by the repo-relative paths that
    /// exist in the proyecto checkout and appear in the stdout of the
    /// earlier commands (the same discovery rule the map executor applies
    /// to every `{file}` template). Without a discovered
    /// file the map does not run. Absent changes nothing but the
    /// `sin-config` measurement line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alta: Option<StrOLista>,
    /// `[mapa] duplicados`: command template with `{worktree}` and `{base}`
    /// placeholders; its stdout lines feed the delivery report's
    /// `## Posibles duplicados` section. A JSON-object stdout whose arrays
    /// carry `name`/`file`/`twin` entries lists new functions with a twin:
    /// each must be explained in the report's `## Gemelos` section or
    /// `entregar` refuses. Absent changes nothing but the `sin-config`
    /// note in that report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicados: Option<String>,
    /// `[mapa] preparar` entries (MAPA-PREPARAR): tools to initialize
    /// lazily in the project checkout. Absent, nothing is prepared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preparar: Vec<PrepararCfg>,
    /// `[mapa] compactacion` (MAPA-COMPACTACION): command template(s) with
    /// `{files}`, `{worktree}`, `{proyecto}` and `{principal}` (the changed
    /// file with the most changed lines, ties alphabetical) placeholders.
    /// A single string keeps the original behaviour; a list runs every
    /// command in order, fail-open per command, under one shared
    /// `max_chars`/`timeout_s` budget for the total, each stdout cut to
    /// that budget becoming a block of the `## Mapa de lo que ya cambiaste`
    /// section injected once after a compaction. Absent (or every entry
    /// blank) changes nothing: the anchor reinjection proceeds exactly as
    /// without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compactacion: Option<StrOLista>,
    /// `[mapa] herramientas` (MAPA-USO-MEDIDO): case-insensitive
    /// substrings that mark a tool call delivered by a harness adapter
    /// as an own map call (by MCP or CLI). The core names no tool: the
    /// pattern lives here. Absent or empty, no call counts as own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub herramientas: Vec<String>,
    /// `[mapa] alerta_ciegas` (MAPA-USO-MEDIDO): blind proportion
    /// (blind calls over own plus blind calls, per role and day) above
    /// which `relay estado --rol tecnica` warns. No default: absent
    /// means no alert, whatever the measured use is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alerta_ciegas: Option<f64>,
    /// Longest map body kept (in the prompt, or printed at alta in total),
    /// in chars (4000 when absent).
    #[serde(default = "mapa_max_chars")]
    pub max_chars: u64,
    /// Hardest wait for the whole attempt (index probe plus command, or
    /// every alta run together), in seconds (15 when absent).
    #[serde(default = "mapa_timeout_s")]
    pub timeout_s: u64,
    /// Most discovered files a `{file}` command runs over (5 when
    /// absent or zero): the first files in order of first appearance in
    /// the earlier commands' stdout.
    #[serde(default = "mapa_max_archivos")]
    pub max_archivos: u64,
}

/// Default `max_chars` of `[mapa]`: the ticket's example value.
fn mapa_max_chars() -> u64 {
    4000
}

/// Default `timeout_s` of `[mapa]`: the ticket's example value.
fn mapa_timeout_s() -> u64 {
    15
}

/// Default `max_archivos` of `[mapa]`: files per `{file}` expansion.
fn mapa_max_archivos() -> u64 {
    5
}

/// Default `racha` of `[mapa]`: reads without an edit before the
/// exploration query fires (MAPA-EXPLORACION).
fn mapa_racha() -> u64 {
    6
}

/// One `[fuentes]` entry (HECHOS-REGISTRO): an external source, its single
/// owner module and the literal code tokens that betray a raw read of it.
/// Language-agnostic on purpose: names and literals only, no logic.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FuenteCfg {
    /// The only module allowed to read the source raw.
    pub dueno: String,
    /// Literal markers of a raw read (as they appear in code tokens).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marcas: Vec<String>,
}

/// `[entrega]`: project-declared checks of a delivery (`entregar`).
/// Absent table changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntregaCfg {
    /// `[entrega.mapas]` (ENTREGA-USO-MAPAS): which tool-call patterns
    /// prove a map query in the dev session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapas: Option<MapasCfg>,
}

/// `[entrega.mapas]` (ENTREGA-USO-MAPAS): `entregar` counts the dev
/// session's own tool calls (MCP, nested inside `execute`, or the CLI in a
/// shell command) against these patterns over the files the commit changes.
/// The core names no map tool: the patterns live here. Without the section
/// nothing is checked; an unreadable harness record only notes
/// `mapas: sin registro` in the receipt.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapasCfg {
    /// Patterns that prove an orientation query: case-insensitive
    /// substrings of a call (its tool name plus its input). At least one
    /// call over a file the commit changes is required.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orientar: Vec<String>,
    /// Patterns that prove an existence query: one call per new code file
    /// of the commit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub existe: Vec<String>,
    /// Extensions of the files that count as new code (`rs`, `.rs`, ...);
    /// empty counts every file the commit adds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codigo: Vec<String>,
}

/// `[compromiso]`: ladder terms of the commitments pass (COMPROMISO C3/C4).
/// Absent table or absent key, today's values rule (30 min, 2 dev pushes,
/// 3 identical fingerprint pushes before climbing a rung).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompromisoCfg {
    /// Quiet term between two pushes of a rung, in minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plazo_min: Option<u64>,
    /// Pushes the dev rung sends before the PM's commitment takes over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n_dev: Option<u64>,
    /// Identical fingerprint pushes (object + action + state) with no
    /// progress before the pass climbs one rung (COMPROMISO C4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n_arriba: Option<u64>,
}

impl CompromisoCfg {
    /// Effective `(plazo_secs, n_dev, n_arriba)` with the historical defaults.
    #[must_use]
    pub fn valores(&self) -> (i64, u64, u64) {
        let plazo_secs = self.plazo_min.filter(|m| *m > 0).map_or(30 * 60, |m| {
            i64::try_from(m.saturating_mul(60)).unwrap_or(30 * 60)
        });
        (
            plazo_secs,
            self.n_dev.unwrap_or(2),
            self.n_arriba.unwrap_or(3),
        )
    }
}

/// `[supervisor]`: terms of the single supervisor
/// (epic-supervisor-unico). Absent table or absent key, the historical
/// value rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SupervisorCfg {
    /// Minutes an unanswered escalation waits before the owner hears it
    /// (30 when absent or not positive). Only a supervisor whose process is
    /// proven dead is not waited for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dueno_min: Option<u64>,
}

impl SupervisorCfg {
    /// Effective owner term in seconds, with the default of 30 min.
    #[must_use]
    pub fn dueno_secs(&self) -> i64 {
        self.dueno_min.filter(|m| *m > 0).map_or(30 * 60, |m| {
            i64::try_from(m.saturating_mul(60)).unwrap_or(30 * 60)
        })
    }
}

/// `[retoque]`: mechanical fix-up the PM runs in the request's worktree
/// (`relay dev_worktree retocar`, PM-MECHANICAL-BY-CODE): language-agnostic
/// shell commands plus the gate phases those commands heal (the launcher
/// refuses a relaunch whose red is only in one of them).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RetoqueCfg {
    /// Shell commands, run with `sh -c` in the worktree (`cargo fmt`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comandos: Vec<String>,
    /// Gate phases these commands heal (`cargo fmt --check`, clippy, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fases: Vec<String>,
}

/// `[suite-dev]`: full-suite commands the shared guard refuses in a dev
/// session, and the selection command it names instead (DEV-SIN-SUITE-COMPLETA).
/// With `marcadores`, a segment starting with a `[tests] runner` prefix and
/// carrying none of them — a whole-crate suite — is refused too
/// (DEV-SIN-SUITE-DE-CRATE). Read by the guard; absent changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SuiteDevCfg {
    /// Command fragments that run the whole suite.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completa: Vec<String>,
    /// Markers that really filter tests (e.g. `"-E"`, `"--exact"`,
    /// `"-- <test>"`, `"test("`). A `<...>` placeholder matches one word
    /// that does not start with `-` (a test name after `--`). Absent, a
    /// selection flag alone lets a run pass, as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marcadores: Vec<String>,
    /// Selection command suggested instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seleccion: Option<String>,
}

/// `[tests]`: how the shared dev hook recognizes a test run (TESTS-EN-EL-HOOK).
/// The hook never hardcodes a runner: a command is a test run when one of its
/// segments starts with one of `runner`'s prefixes. Absent, no command is
/// treated as a test run and the hook changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestsCfg {
    /// Command prefixes that start a test run, one per language or runner
    /// (`"cargo nextest run"`, `"cargo test"`, `"pytest"`, `"npm test"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runner: Vec<String>,
}

/// Default `max_sin_rango` of `[lectura]`: reads without a range over a
/// longer file are rejected by the shared guard (LECTURA-ACOTADA).
fn lectura_max_sin_rango() -> u64 {
    relay_core::lectura_acotada::MAX_LINES_WITHOUT_RANGE
}

/// `[lectura]`: bounded-read cap the shared guard enforces in dev sessions
/// (LECTURA-ACOTADA). Absent, the nucleus default rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LecturaCfg {
    /// A read without `offset`/`limit` over a file longer than this is
    /// rejected (300 when absent).
    #[serde(default = "lectura_max_sin_rango")]
    pub max_sin_rango: u64,
}

impl Default for LecturaCfg {
    fn default() -> Self {
        Self {
            max_sin_rango: lectura_max_sin_rango(),
        }
    }
}

/// Config del proyecto: cada clave de hoy, estricta (M-56).
///
/// `ruta` no se serializa (Python la devuelve aparte en `config()`); `topes`
/// trae valores efectivos (defaults + declarado, aviso y caída al default
/// ante lo inválido, igual que `thresholds.leer`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProyectoConfig {
    #[serde(skip)]
    pub ruta: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<StrOLista>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_entrega: Option<ListaFases>,
    /// Phases appended at the end of a merge selection that replaces the
    /// full suite over the merge (both the green-base and the over-F
    /// paths): same shape as `gate` (one command or a list). Absent: a
    /// replacing selection runs only its declared phases, as before.
    /// They never run at delivery nor alongside the full suite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_fusion: Option<StrOLista>,
    /// Tests that read the whole tree (`crates/`) and judge any crate, as
    /// nextest selectors appended to `cargo nextest run --profile ci`
    /// (`-p <crate> --test <bin>`, optional `-E` filter). The delivery
    /// selection runs them always, whatever crates the diff touches, and
    /// `entregar` runs them in its quick phase before queueing a gate. Empty:
    /// nothing extra runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests_arbol: Vec<String>,
    /// `[seleccion]`: what `{seleccion}` expands to in `gate_entrega`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seleccion: Option<SeleccionCfg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_reglas: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gate_siempre: Vec<String>,
    /// Tree checks `registrar-pr` runs over the head (frontera, freno): a red
    /// one does not register. Env: `GATE_BASE`, `GATE_HEAD`, `RELAY_INBOX`,
    /// `RELAY_CANDADOS_OK`, `RELAY_ESTADO_OK`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks_registro: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "texto_o_lista"
    )]
    #[schemars(with = "Option<StrOLista>")]
    pub junit: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compartidos: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub registros_por_linea: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_min: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merge_autoriza: Vec<String>,
    /// Protected zones (`[firma] zonas`): the reviewers decide only outside
    /// them, and outside them no PO signature is required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firma: Option<FirmaCfg>,
    /// `[revisores]`: reviewer sessions per PR head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisores: Option<RevisoresCfg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motor: Option<bool>,
    /// MAQUINA-CONTRATO-C: the project opts in to `registrar-pr` and the
    /// gate requiring a valid `## Transiciones` section in delivery
    /// reports (`maquina_transiciones = true` in `proyecto.toml`).
    /// Absent or `false` (the default) neither governs the project's
    /// deliveries with the internal machine contract; only agent-relay
    /// itself turns it on.
    #[serde(default, skip_serializing_if = "es_falso")]
    pub maquina_transiciones: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<UiValor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rojo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests_glob: Option<String>,
    #[serde(default)]
    pub topes: Topes,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub lineas: HashMap<String, HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub roles: HashMap<String, RolEntrada>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub por_defecto: HashMap<String, RolEntrada>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lote: Option<LoteCfg>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regla: Vec<Regla>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    /// Per-model prices: a number or a table (`entrada`/`salida`/…).
    pub precios: HashMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub gate_sin: HashMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gestion: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    /// Release repo `relay dist update` downloads from
    /// (`mcalza96/agent-relay` when absent). The repo lives in config,
    /// never hard-coded at the call site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asistente_dueno: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview_env: Vec<String>,
    /// Model the claude adapter passes as `--model` (DEV-CLAUDE-MODELO).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelo_claude: Option<String>,
    /// Legacy `.scrum.toml`: the app checkout path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// `[estado]`: dependencies, caches and keys of the gate tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estado: Option<serde_json::Value>,
    /// `[entorno_dev]`: project-declared environment for the dev child and
    /// the gate children (TARGET-COMPARTIDO): free-form `CLAVE = "valor"`,
    /// passed through as is; the core names no language. A leading `~` in a
    /// value expands to the home directory, like `[resources.cache] dir`.
    /// A non-string value fails the read closed (malformed table).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub entorno_dev: BTreeMap<String, String>,
    /// `[dev_limits]`: thread cap of every dev child; absent, the launcher
    /// computes it from the machine (DEV-RECURSOS-ACOTADOS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dev_limits: Option<DevLimitsCfg>,
    /// Known-failures list, relative inside the gate tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallos_conocidos: Option<String>,
    /// Project-declared resource locations: shared stores (`[resources.cache]`, absent changes nothing) and build dirs (RESOURCES-LIFECYCLE).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourcesCfg>,
    /// `[retoque]`: mechanical fix-up of the PM; absent changes nothing
    /// (`retocar` refuses naming the section).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retoque: Option<RetoqueCfg>,
    /// `[suite-dev]`: full suite refused in dev sessions; absent changes nothing.
    #[serde(default, rename = "suite-dev", skip_serializing_if = "Option::is_none")]
    pub suite_dev: Option<SuiteDevCfg>,
    /// `[tests]`: how the shared dev hook recognizes a test run; absent
    /// changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<TestsCfg>,
    /// `[lectura]`: bounded-read cap; absent, the nucleus default rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lectura: Option<LecturaCfg>,
    /// `[compromiso]`: ladder terms of the commitments pass (COMPROMISO
    /// C3); absent changes nothing (defaults rule).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compromiso: Option<CompromisoCfg>,
    /// `[supervisor]`: terms of the single supervisor; absent changes
    /// nothing (defaults rule).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supervisor: Option<SupervisorCfg>,
    /// `[gate_tests]`: thresholds of the per-test gate report; absent,
    /// the defaults rule (new flaky test, slow test above 5 % of the suite).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_tests: Option<GateTestsCfg>,
    /// `[mapa]`: external commands that map the code (the exploration
    /// query, the duplicate warning, the registration map and the
    /// post-compaction map); absent changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapa: Option<MapaCfg>,
    /// `[entrega]`: checks `entregar` runs before recording a delivery;
    /// absent changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrega: Option<EntregaCfg>,
    /// `[hechos]` (HECHOS-REGISTRO): flow fact → its single deciding
    /// function. Declared once here; the `nucleo` lens and the dev prompt
    /// read it from here, never from a second copy in prose. Absent, no
    /// fact has a declared owner.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hechos: BTreeMap<String, String>,
    /// `[fuentes]` (HECHOS-REGISTRO): external source → its single reader
    /// module and raw-read markers. `relay generar` derives the mcview
    /// primitives from this table (one definition); absent, no source is
    /// declared owned.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fuentes: BTreeMap<String, FuenteCfg>,
}

impl Default for ProyectoConfig {
    /// Sin archivos rige `{}` (igual que Python): todo ausente, topes de serie.
    fn default() -> Self {
        Self {
            ruta: None,
            gate: None,
            gate_entrega: None,
            gate_fusion: None,
            tests_arbol: Vec::new(),
            seleccion: None,
            gate_reglas: None,
            gate_siempre: Vec::new(),
            checks_registro: Vec::new(),
            junit: Vec::new(),
            compartidos: Vec::new(),
            registros_por_linea: Vec::new(),
            skill_min: None,
            merge_autoriza: Vec::new(),
            firma: None,
            revisores: None,
            motor: None,
            maquina_transiciones: false,
            ui: None,
            rojo: None,
            tests_glob: None,
            topes: Topes::default(),
            lineas: HashMap::new(),
            roles: HashMap::new(),
            por_defecto: HashMap::new(),
            lote: None,
            regla: Vec::new(),
            precios: HashMap::new(),
            gate_sin: HashMap::new(),
            gestion: None,
            relay: None,
            releases: None,
            asistente_dueno: None,
            preview_env: Vec::new(),
            modelo_claude: None,
            app: None,
            estado: None,
            fallos_conocidos: None,
            resources: None,
            retoque: None,
            suite_dev: None,
            tests: None,
            lectura: None,
            compromiso: None,
            supervisor: None,
            gate_tests: None,
            mapa: None,
            entrega: None,
            hechos: BTreeMap::new(),
            fuentes: BTreeMap::new(),
            entorno_dev: BTreeMap::new(),
            dev_limits: None,
        }
    }
}

impl ResourcesCfg {
    /// New dev worktrees seed their build dirs from a compiled main tree
    /// (TARGET-CLONADO); only `seed_build_dirs = false` opts the project
    /// out.
    #[must_use]
    pub fn seed_enabled(&self) -> bool {
        self.seed_build_dirs.unwrap_or(true)
    }
}

impl ProyectoConfig {
    /// Vacía: sin archivos rige `{}` (igual que Python).
    #[must_use]
    pub fn vacia() -> Self {
        Self::default()
    }

    /// Roles vigentes: `[por_defecto]` completa, lo declarado gana.
    #[must_use]
    pub fn roles_vigentes(&self) -> HashMap<String, RolEntrada> {
        crate::roles::vigentes(&self.por_defecto, &self.roles)
    }

    /// The dev model this config makes effective.
    #[must_use]
    pub fn modelo_dev(&self) -> Option<String> {
        crate::roles::modelo(&self.roles_vigentes(), "dev").map(str::to_string)
    }

    /// The declared registry (HECHOS-REGISTRO) as text: one fact, one
    /// owner; one source, one reader. Empty when neither table is
    /// declared. The `nucleo` lens reads it from here, so the registry
    /// has exactly one definition (this config).
    #[must_use]
    pub fn registro_hechos(&self) -> String {
        let mut salida = String::new();
        if !self.hechos.is_empty() {
            salida.push_str("[hechos] un hecho, un dueño\n");
            for (hecho, dueno) in &self.hechos {
                salida.push_str(&format!("{hecho} = {dueno}\n"));
            }
        }
        if !self.fuentes.is_empty() {
            if !salida.is_empty() {
                salida.push('\n');
            }
            salida.push_str("[fuentes] una fuente, un lector\n");
            for (fuente, cfg) in &self.fuentes {
                salida.push_str(&format!(
                    "{} dueno={} marcas=[{}]\n",
                    fuente,
                    cfg.dueno,
                    cfg.marcas.join(", ")
                ));
            }
        }
        salida.trim_end().to_string()
    }

    /// The dev role's surface this config makes effective (`local.toml`
    /// may set it per machine, like `harness` and `modelo`).
    #[must_use]
    pub fn superficie_dev(&self) -> Option<String> {
        crate::roles::superficie(&self.roles_vigentes(), "dev").map(str::to_string)
    }

    /// La config como JSON: lo que imprime `relay config show --json`.
    pub fn a_json(&self) -> Result<String, Error> {
        serde_json::to_string_pretty(self).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })
    }
}

/// Notice when the app checkout and the gestión declare different
/// `[roles.dev].modelo`: the launcher reads the app, so the gestión copy kept
/// for compatibility must not stay silent with another value. Names both
/// files and both models; `None` when one side is silent or they agree.
#[must_use]
pub fn aviso_modelo_dev(app: &ProyectoConfig, gestion: &ProyectoConfig) -> Option<String> {
    let (de_app, de_gestion) = (app.modelo_dev()?, gestion.modelo_dev()?);
    if de_app == de_gestion {
        return None;
    }
    let ruta = |c: &ProyectoConfig| {
        c.ruta
            .as_deref()
            .map_or_else(|| "sin archivo".to_string(), |r| r.display().to_string())
    };
    Some(format!(
        "[roles.dev].modelo no coincide: {} declara {de_app} y {} declara {de_gestion}; \
         manda el checkout de la app",
        ruta(app),
        ruta(gestion)
    ))
}

/// Aviso cuando hay `gate` declarado y falta `gate_entrega`
/// (AVISO-SIN-GATE-ENTREGA): sin la selección declarada la entrega no
/// prueba nada y todo rojo aparece recién en la suite completa del
/// merge. Una o dos líneas: qué falta, la consecuencia y dónde hay
/// ejemplos. `None` cuando no hay `gate` o cuando `gate_entrega` está
/// declarado. Es solo un aviso: quien lo imprime no cambia su código
/// de salida por él.
#[must_use]
pub fn aviso_sin_gate_entrega(config: &ProyectoConfig) -> Option<String> {
    if config.gate.is_none() || config.gate_entrega.is_some() {
        return None;
    }
    Some(
        concat!(
            "[aviso] falta gate_entrega en proyecto.toml (hay gate declarado): ",
            "la entrega no prueba nada y los rojos aparecen recién al mergear, ",
            "con la suite completa.\n",
            "Agrega gate_entrega; ejemplos en templates/gate/.",
        )
        .to_string(),
    )
}

/// Whether the project at `project` opted in to the `## Transiciones`
/// check (`maquina_transiciones = true` in its
/// `.agent-relay/proyecto.toml`, off by default). Missing, empty or
/// unreadable config reads as off: a foreign project must never be
/// refused by another project's internal contract — its deliveries
/// register and enqueue unchecked. This is the single opt-in reader
/// shared by the gate (`relay-gate`) and `registrar-pr` (`relay-engine`).
#[must_use]
pub fn project_requires_transitions(project: &Path) -> bool {
    if project.as_os_str().is_empty() {
        return false;
    }
    leer(project)
        .map(|config| config.maquina_transiciones)
        .unwrap_or(false)
}

/// `false` is the absent default of `maquina_transiciones`: omit it when
/// serializing, like every other unset key.
fn es_falso(valor: &bool) -> bool {
    !*valor
}

/// `junit` accepts a single path or a list, like Python (`contrato.junit`).
fn texto_o_lista<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match <Option<StrOLista> as Deserialize>::deserialize(d)? {
        None => Vec::new(),
        Some(StrOLista::Texto(t)) => vec![t],
        Some(StrOLista::Lista(l)) => l,
    })
}

/// `nuevo` manda por clave; donde ambos son tablas, fusiona en profundidad.
fn fusionar(
    base: toml::map::Map<String, toml::Value>,
    nuevo: toml::map::Map<String, toml::Value>,
) -> toml::map::Map<String, toml::Value> {
    let mut salida = base;
    for (clave, valor) in nuevo {
        match (salida.remove(&clave), valor) {
            (Some(toml::Value::Table(a)), toml::Value::Table(b)) => {
                salida.insert(clave, toml::Value::Table(fusionar(a, b)));
            }
            (_, valor) => {
                salida.insert(clave, valor);
            }
        }
    }
    salida
}

/// Claves de `[roles.<rol>]` que `local.toml` puede fijar: lo que depende de
/// la máquina (harness instalado, modelo en uso), nunca la política.
const CLAVES_DE_ROL_LOCALES: [&str; 3] = ["harness", "modelo", "superficie"];

/// Separa de `local` los `harness`/`modelo` por rol (lo único que la máquina
/// manda) y devuelve `roles.<rol> = { harness?, modelo? }` para aplicarlos
/// tras la fusión. Cualquier otra clave bajo `[roles.*]` en `local.toml`
/// sería un cambio de política silencioso (`acciones`, `buzon`): el lector
/// estricto la rechaza y el tolerante la poda.
fn roles_locales(
    local: &mut toml::map::Map<String, toml::Value>,
    tolerant: bool,
) -> Result<toml::map::Map<String, toml::Value>, Error> {
    let Some(toml::Value::Table(roles)) = local.get_mut("roles") else {
        return Ok(toml::map::Map::new());
    };
    let mut overrides = toml::map::Map::new();
    for (rol, entrada) in roles.iter_mut() {
        let toml::Value::Table(entrada) = entrada else {
            continue;
        };
        let mut fijadas = toml::map::Map::new();
        let mut ajenas = Vec::new();
        for clave in entrada.keys() {
            if CLAVES_DE_ROL_LOCALES.contains(&clave.as_str()) {
                if let Some(valor) = entrada.get(clave) {
                    fijadas.insert(clave.clone(), valor.clone());
                }
            } else {
                ajenas.push(clave.clone());
            }
        }
        if !ajenas.is_empty() {
            if !tolerant {
                return Err(Error::Rol {
                    origen: RUTA_LOCAL.to_string(),
                    rol: rol.clone(),
                    motivo: format!(
                        "[roles.{rol}] en local.toml solo puede fijar harness, modelo o superficie (no {})",
                        ajenas.join(", ")
                    ),
                });
            }
            for clave in &ajenas {
                entrada.remove(clave);
            }
        }
        for clave in fijadas.keys() {
            entrada.remove(clave);
        }
        if !fijadas.is_empty() {
            overrides.insert(rol.clone(), toml::Value::Table(fijadas));
        }
    }
    Ok(overrides)
}

/// Aplica tras la fusión los `harness`/`modelo` de la máquina: solo esas dos
/// claves del rol cambian; el resto conserva la precedencia de la fusión.
fn aplicar_roles_locales(
    fusionado: &mut toml::map::Map<String, toml::Value>,
    overrides: toml::map::Map<String, toml::Value>,
) {
    if overrides.is_empty() {
        return;
    }
    if !fusionado.contains_key("roles") {
        fusionado.insert(
            "roles".to_string(),
            toml::Value::Table(toml::map::Map::new()),
        );
    }
    let Some(toml::Value::Table(roles)) = fusionado.get_mut("roles") else {
        // Un `roles` que no es tabla lo rechaza el lector; no lo tapo aquí.
        return;
    };
    for (rol, valores) in overrides {
        if !roles.contains_key(&rol) {
            roles.insert(rol.clone(), toml::Value::Table(toml::map::Map::new()));
        }
        let Some(toml::Value::Table(entrada)) = roles.get_mut(&rol) else {
            continue;
        };
        if let toml::Value::Table(valores) = valores {
            for (clave, valor) in valores {
                entrada.insert(clave, valor);
            }
        }
    }
}

/// TOML text with `[project]` flattened; the root must be a table.
fn tabla_desde_texto(
    texto: &str,
    ruta: &Path,
) -> Result<toml::map::Map<String, toml::Value>, Error> {
    let valor: toml::Value = toml::from_str(texto).map_err(|e| Error::TomlRoto {
        ruta: ruta.display().to_string(),
        motivo: e.to_string(),
    })?;
    let mut mapa = match valor {
        toml::Value::Table(mapa) => mapa,
        _ => {
            return Err(Error::TomlRoto {
                ruta: ruta.display().to_string(),
                motivo: "la raíz debe ser una tabla".to_string(),
            });
        }
    };
    if let Some(toml::Value::Table(tabla)) = mapa.remove(TABLA_PROYECTO) {
        mapa = fusionar(tabla, mapa);
    }
    Ok(mapa)
}

/// The JSON Schema of [`ProyectoConfig`], generated once per process: the
/// single source of truth for which keys the strict structs know.
fn project_schema() -> &'static serde_json::Value {
    static SCHEMA: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::to_value(schemars::schema_for!(ProyectoConfig))
            .unwrap_or(serde_json::Value::Null)
    })
}

/// Follows `$ref` chains into `root`'s `$defs` (depth-bounded: a cyclic or
/// unresolvable schema resolves to itself and pruning stops there).
fn resolve_ref<'a>(
    schema: &'a serde_json::Value,
    root: &'a serde_json::Value,
    depth: u32,
) -> &'a serde_json::Value {
    if depth > 32 {
        return schema;
    }
    let Some(reference) = schema.get("$ref").and_then(serde_json::Value::as_str) else {
        return schema;
    };
    let Some(name) = reference.strip_prefix("#/$defs/") else {
        return schema;
    };
    match root.get("$defs").and_then(|defs| defs.get(name)) {
        Some(target) => resolve_ref(target, root, depth + 1),
        None => schema,
    }
}

/// Flattens `anyOf`/`oneOf` branches into leaf schemas (refs resolved):
/// `Option<T>` wraps `T` in one more `anyOf` level, so the union and the
/// array-`items` lookup must see through nested branches.
fn flatten_branches<'a>(
    branches: &'a [serde_json::Value],
    root: &'a serde_json::Value,
    depth: u32,
    out: &mut Vec<&'a serde_json::Value>,
) {
    if depth > 32 {
        return;
    }
    for branch in branches {
        let branch = resolve_ref(branch, root, 0);
        if let Some(inner) = branch
            .get("anyOf")
            .or_else(|| branch.get("oneOf"))
            .and_then(serde_json::Value::as_array)
        {
            flatten_branches(inner, root, depth + 1, out);
        } else {
            out.push(branch);
        }
    }
}

/// Whether an `anyOf`/`oneOf` branch keeps `key`: it declares the key, is an
/// open map (`additionalProperties` schema or `true`), or is a schema-less
/// catch-all. A typed scalar branch (`{"type": "string"}`) keeps nothing.
fn branch_keeps(branch: &serde_json::Value, key: &str) -> bool {
    if branch
        .get("properties")
        .and_then(|properties| properties.get(key))
        .is_some()
    {
        return true;
    }
    match branch.get("additionalProperties") {
        Some(additional) => additional.as_bool().unwrap_or(false) || additional.is_object(),
        None => branch.get("properties").is_none() && branch.get("type").is_none(),
    }
}

/// Dotted path of `clave` under `ruta` (the root path is empty).
fn ruta_clave(ruta: &str, clave: &str) -> String {
    if ruta.is_empty() {
        clave.to_string()
    } else {
        format!("{ruta}.{clave}")
    }
}

/// Prunes a table against the union of `anyOf`/`oneOf` branches: a key known
/// to any object branch survives (pruned by that branch's subschema); a key
/// no branch knows is dropped and named in `desconocidas`.
fn prune_table_any_of(
    table: &mut toml::map::Map<String, toml::Value>,
    branches: &[&serde_json::Value],
    root: &serde_json::Value,
    ruta: &str,
    desconocidas: &mut Vec<String>,
) {
    for key in table.keys() {
        if !branches.iter().any(|branch| branch_keeps(branch, key)) {
            desconocidas.push(ruta_clave(ruta, key));
        }
    }
    table.retain(|key, _| branches.iter().any(|branch| branch_keeps(branch, key)));
    for (key, value) in table.iter_mut() {
        let ruta = ruta_clave(ruta, key);
        if let Some(sub) = branches
            .iter()
            .find_map(|branch| branch.get("properties").and_then(|p| p.get(key)))
        {
            prune_unknown_keys(value, sub, root, &ruta, desconocidas);
        } else if let Some(additional) = branches.iter().find_map(|branch| {
            branch
                .get("additionalProperties")
                .filter(|additional| additional.is_object())
        }) {
            prune_unknown_keys(value, additional, root, &ruta, desconocidas);
        }
    }
}

/// Prunes a table against one object schema: declared keys survive (each
/// pruned by its subschema); under a schema-valued `additionalProperties`
/// every other key survives too (free-form maps: role names, prices).
fn prune_table(
    table: &mut toml::map::Map<String, toml::Value>,
    schema: &serde_json::Value,
    root: &serde_json::Value,
    ruta: &str,
    desconocidas: &mut Vec<String>,
) {
    let additional_schema = schema
        .get("additionalProperties")
        .filter(|additional| additional.is_object());
    match (schema.get("properties"), additional_schema) {
        (Some(properties), Some(additional)) => {
            for (key, value) in table.iter_mut() {
                let sub = properties.get(key).unwrap_or(additional);
                let ruta = ruta_clave(ruta, key);
                prune_unknown_keys(value, sub, root, &ruta, desconocidas);
            }
        }
        (Some(properties), None) => {
            for key in table.keys() {
                if properties.get(key).is_none() {
                    desconocidas.push(ruta_clave(ruta, key));
                }
            }
            table.retain(|key, _| properties.get(key).is_some());
            for (key, value) in table.iter_mut() {
                if let Some(sub) = properties.get(key) {
                    let ruta = ruta_clave(ruta, key);
                    prune_unknown_keys(value, sub, root, &ruta, desconocidas);
                }
            }
        }
        (None, Some(additional)) => {
            for (key, value) in table.iter_mut() {
                let ruta = ruta_clave(ruta, key);
                prune_unknown_keys(value, additional, root, &ruta, desconocidas);
            }
        }
        _ => {}
    }
}

/// Drops every key `schema` does not know, at any depth, in place, naming
/// each dropped key in `desconocidas` (dotted path under `ruta`). Scalars
/// and free-form values (no `properties`, no schema `additionalProperties`)
/// pass through untouched.
fn prune_unknown_keys(
    value: &mut toml::Value,
    schema: &serde_json::Value,
    root: &serde_json::Value,
    ruta: &str,
    desconocidas: &mut Vec<String>,
) {
    let schema = resolve_ref(schema, root, 0);
    if let Some(branches) = schema
        .get("anyOf")
        .or_else(|| schema.get("oneOf"))
        .and_then(serde_json::Value::as_array)
    {
        let mut resolved: Vec<&serde_json::Value> = Vec::new();
        flatten_branches(branches, root, 0, &mut resolved);
        match value {
            toml::Value::Table(table) => {
                prune_table_any_of(table, &resolved, root, ruta, desconocidas)
            }
            toml::Value::Array(items) => {
                if let Some(item_schema) = resolved.iter().find_map(|b| b.get("items")) {
                    for item in items.iter_mut() {
                        prune_unknown_keys(item, item_schema, root, ruta, desconocidas);
                    }
                }
            }
            _ => {}
        }
        return;
    }
    if let Some(all_of) = schema.get("allOf").and_then(serde_json::Value::as_array) {
        for branch in all_of {
            prune_unknown_keys(value, branch, root, ruta, desconocidas);
        }
        return;
    }
    match value {
        toml::Value::Table(table) => prune_table(table, schema, root, ruta, desconocidas),
        toml::Value::Array(items) => {
            if let Some(item_schema) = schema.get("items") {
                for item in items.iter_mut() {
                    prune_unknown_keys(item, item_schema, root, ruta, desconocidas);
                }
            }
        }
        _ => {}
    }
}

/// One stderr line per process naming the pruned keys: the installed binary
/// is older than the config on disk (CONFIG-DESFASE-BINARIO).
fn avisar_claves_desconocidas(claves: &[String], origen: &str) {
    if claves.is_empty() {
        return;
    }
    static AVISO: std::sync::Once = std::sync::Once::new();
    AVISO.call_once(|| {
        eprintln!(
            "[aviso] {origen}: claves desconocidas para este binario \
             (binario anterior a la config): {}; se ignoran hasta reinstalar \
             el binario.",
            claves.join(", ")
        );
    });
}

/// A merged table as a config: empty is the empty config, roles are
/// validated against `origen` and `ruta` names the file it came from. In
/// tolerant mode unknown keys are pruned first (see [`prune_unknown_keys`]);
/// every other failure is the strict one.
fn config_desde_tabla(
    mapa: toml::map::Map<String, toml::Value>,
    ruta: Option<PathBuf>,
    origen: &str,
    tolerant: bool,
) -> Result<ProyectoConfig, Error> {
    let mut value = toml::Value::Table(mapa);
    if tolerant {
        let schema = project_schema();
        let mut desconocidas = Vec::new();
        prune_unknown_keys(&mut value, schema, schema, "", &mut desconocidas);
        avisar_claves_desconocidas(&desconocidas, origen);
    }
    if matches!(&value, toml::Value::Table(table) if table.is_empty()) {
        return Ok(ProyectoConfig::vacia());
    }
    let mut config: ProyectoConfig =
        value
            .try_into()
            .map_err(|e: toml::de::Error| Error::TomlRoto {
                ruta: origen.to_string(),
                motivo: e.to_string(),
            })?;
    config.ruta = ruta;
    // La clave retirada se ignora para que los configs viejos sigan cargando;
    // cualquier otra acción desconocida sigue fallando en `validar`.
    for (rol, entrada) in config.roles.iter_mut().chain(config.por_defecto.iter_mut()) {
        entrada.acciones.retain(|a| a != "autoriza:files");
        entrada.validar(rol, origen)?;
    }
    Ok(config)
}

/// Parse one versioned config text — the `proyecto.toml` of a judged tree
/// read out of a commit (`<rev>:.agent-relay/proyecto.toml`): strict rules
/// (an unknown key fails naming it), but only what the text declares (no
/// local overlay). The strict twin of [`desde_texto_tolerante`]; used by the
/// gate's config check and the config tests.
pub fn desde_texto(texto: &str, origen: &Path) -> Result<ProyectoConfig, Error> {
    let mapa = tabla_desde_texto(texto, origen)?;
    config_desde_tabla(
        mapa,
        Some(origen.to_path_buf()),
        &origen.display().to_string(),
        false,
    )
}

/// Tolerant twin of [`desde_texto`]: unknown keys are pruned at any depth
/// before the same strict structs parse, with one stderr aviso per process
/// naming them, so a tree that adds a key (and the field that reads it) in
/// one commit never rejects on an older installed binary. Known keys arrive
/// intact; type errors still fail.
pub fn desde_texto_tolerante(texto: &str, origen: &Path) -> Result<ProyectoConfig, Error> {
    let mapa = tabla_desde_texto(texto, origen)?;
    config_desde_tabla(
        mapa,
        Some(origen.to_path_buf()),
        &origen.display().to_string(),
        true,
    )
}

/// TOML de un archivo con `[project]` aplanado; `None` si no existe.
fn leer_archivo(camino: &Path) -> Result<Option<toml::map::Map<String, toml::Value>>, Error> {
    let texto = match std::fs::read_to_string(camino) {
        Ok(texto) => texto,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(Error::Io {
                ruta: camino.display().to_string(),
                motivo: e.to_string(),
            });
        }
    };
    Ok(Some(tabla_desde_texto(&texto, camino)?))
}

/// Lector único, modo tolerante (el de todos los lectores salvo `relay
/// generar`, el chequeo de config del gate y los tests de config): el
/// versionado manda, el local sigue, el legacy rellena (salvo `harness` y
/// `modelo` de un rol, que manda la máquina), y las claves que
/// este binario no conoce se podan con un aviso en stderr una vez por
/// proceso en vez de tumbar la lectura (CONFIG-DESFASE-BINARIO).
pub fn leer(proyecto: &Path) -> Result<ProyectoConfig, Error> {
    read_project(proyecto, true)
}

/// Strict twin of [`leer`]: same files and merge order, but an unknown key
/// at any depth fails naming it. Used by `relay generar` and the config
/// tests so a typo still fails close to whoever wrote it.
pub fn leer_estricto(proyecto: &Path) -> Result<ProyectoConfig, Error> {
    read_project(proyecto, false)
}

/// Explicit name of [`leer`]'s tolerant mode for readers that want to say
/// so (the gate phases run inside a judged tree on disk).
pub fn leer_tolerante(proyecto: &Path) -> Result<ProyectoConfig, Error> {
    read_project(proyecto, true)
}

fn read_project(proyecto: &Path, tolerant: bool) -> Result<ProyectoConfig, Error> {
    let carpeta = proyecto.join(".agent-relay");
    if let Ok(entradas) = std::fs::read_dir(&carpeta) {
        let mut huerfanos = Vec::new();
        for entrada in entradas.flatten() {
            let nombre = entrada.file_name().to_string_lossy().into_owned();
            if nombre.ends_with(".toml") && nombre != "proyecto.toml" && nombre != "local.toml" {
                huerfanos.push(nombre);
            }
        }
        if !huerfanos.is_empty() {
            huerfanos.sort();
            return Err(Error::Huerfano {
                carpeta: carpeta.display().to_string(),
                nombres: huerfanos.join(", "),
            });
        }
    }
    let propio = leer_archivo(&proyecto.join(RUTA_CONFIG))?;
    let mut local = leer_archivo(&proyecto.join(RUTA_LOCAL))?;
    let camino_legacy = proyecto.join(RUTA_RESERVA);
    let legacy = leer_archivo(&camino_legacy)?;
    if propio.is_none() && local.is_none() && legacy.is_some() {
        eprintln!(
            "[aviso] {RUTA_RESERVA} sin migrar ({}); migra con relay config migrar.",
            camino_legacy.display()
        );
    }
    let overrides = match local.as_mut() {
        Some(local) => roles_locales(local, tolerant)?,
        None => toml::map::Map::new(),
    };
    let mut fusionado = fusionar(
        fusionar(legacy.unwrap_or_default(), local.unwrap_or_default()),
        propio.unwrap_or_default(),
    );
    aplicar_roles_locales(&mut fusionado, overrides);
    if fusionado.is_empty() {
        return Ok(ProyectoConfig::vacia());
    }
    let ruta = [RUTA_CONFIG, RUTA_LOCAL, RUTA_RESERVA]
        .iter()
        .map(|n| proyecto.join(n))
        .find(|c| c.is_file());
    // The merged table loses provenance: name the first config file on disk
    // so the error points at the broken one.
    let origen = ruta
        .clone()
        .unwrap_or_else(|| proyecto.join(RUTA_CONFIG))
        .display()
        .to_string();
    config_desde_tabla(fusionado, ruta, &origen, tolerant)
}

/// A leading `~` expands to the home directory; anything else is literal.
#[must_use]
pub fn expand_home(valor: &str) -> String {
    let resto = if valor == "~" {
        Some("")
    } else {
        valor.strip_prefix("~/")
    };
    let Some(resto) = resto else {
        return valor.to_string();
    };
    let Some(casa) = crate::pesado::home() else {
        return valor.to_string();
    };
    let casa = casa.to_string_lossy();
    if resto.is_empty() {
        casa.into_owned()
    } else {
        format!("{casa}/{resto}")
    }
}

/// Whether `programa` is runnable from PATH (the `requires` gate).
fn on_path(programa: &str) -> bool {
    relay_core::fs::programa_en_path(programa)
}

/// Resolved `[entorno_dev]`: the declared values with a leading `~`
/// expanded to the home directory (TARGET-COMPARTIDO). Empty without the
/// table; the core passes the keys through as is, naming no language.
#[must_use]
pub fn dev_env(config: &ProyectoConfig) -> BTreeMap<String, String> {
    config
        .entorno_dev
        .iter()
        .map(|(k, v)| (k.clone(), expand_home(v)))
        .collect()
}

/// [`dev_env`] of the project at `project`, fail-open: an unreadable
/// project changes nothing (the readers that need the config — delivery,
/// `sembrar` — already fail closed on a malformed table themselves).
#[must_use]
pub fn dev_env_en(project: &Path) -> BTreeMap<String, String> {
    leer(project).map(|c| dev_env(&c)).unwrap_or_default()
}

/// Thread cap N of one dev child of `config` (DEV-RECURSOS-ACOTADOS): the
/// declared `[dev_limits] threads` when positive, else the machine
/// computation (`cores` over `dev_quota`, floored). A zero value warns on
/// stderr and falls back to the computation; the strict reader already
/// refuses a non-integer.
#[must_use]
pub fn dev_thread_count(config: &ProyectoConfig, cores: usize, dev_quota: usize) -> usize {
    match config.dev_limits.as_ref().and_then(|l| l.threads) {
        Some(n) if n > 0 => n.min(usize::MAX as u64) as usize,
        Some(_) => {
            eprintln!("[aviso] [dev_limits] threads must be above 0; using the computed cap");
            relay_core::dev_limits::threads_for(cores, dev_quota)
        }
        None => relay_core::dev_limits::threads_for(cores, dev_quota),
    }
}

/// Final thread-cap environment of one dev child: the capped variables at
/// the resolved N, with the declared `[entorno_dev]` keys winning per
/// variable (a project that already pins e.g. `CARGO_BUILD_JOBS` keeps it).
#[must_use]
pub fn dev_launch_env(
    config: &ProyectoConfig,
    cores: usize,
    dev_quota: usize,
) -> BTreeMap<String, String> {
    let mut env = dev_env(config);
    for (k, v) in relay_core::dev_limits::thread_env(dev_thread_count(config, cores, dev_quota)) {
        env.entry(k).or_insert(v);
    }
    env
}

/// [`dev_launch_env`] of the project at `project`, fail-open: an unreadable
/// project still gets the computed caps (no declared values to honor, no
/// override to respect), so the limits apply to every dev either way.
#[must_use]
pub fn dev_launch_env_en(
    project: &Path,
    cores: usize,
    dev_quota: usize,
) -> BTreeMap<String, String> {
    leer(project).map_or_else(
        |_| {
            relay_core::dev_limits::thread_env(relay_core::dev_limits::threads_for(
                cores, dev_quota,
            ))
            .into_iter()
            .collect()
        },
        |c| dev_launch_env(&c, cores, dev_quota),
    )
}

/// Resolved `[resources.cache]` env and warnings (fail-open).
///
/// No section → empty env, no warnings. `requires` missing from PATH or an
/// unusable `dir` → empty env plus one warning line; the build still runs.
/// Otherwise creates `dir` and returns the declared env with `{dir}`
/// expanded to it.
#[must_use]
pub fn cache_env(config: &ProyectoConfig) -> (BTreeMap<String, String>, Vec<String>) {
    let (mut env, mut warnings) = store_env(config);
    let (pesado, avisos) = crate::pesado::heavy_env(config);
    env.extend(pesado);
    warnings.extend(avisos);
    (env, warnings)
}

fn store_env(config: &ProyectoConfig) -> (BTreeMap<String, String>, Vec<String>) {
    let Some(cache) = config.resources.as_ref().and_then(|r| r.cache.as_ref()) else {
        return (BTreeMap::new(), Vec::new());
    };
    let requires = cache
        .requires
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(requires) = requires {
        if !on_path(requires) {
            return (
                BTreeMap::new(),
                vec![format!(
                    "resources.cache requires {requires:?} not on PATH: \
                     building without the shared cache"
                )],
            );
        }
    }
    let dir = expand_home(&cache.dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return (
            BTreeMap::new(),
            vec![format!(
                "resources.cache dir {dir:?} not usable ({e}): \
                 building without the shared cache"
            )],
        );
    }
    let env: BTreeMap<String, String> = cache
        .env
        .iter()
        .map(|(k, v)| (k.clone(), v.replace("{dir}", &dir)))
        .collect();
    if let Some(server) = cache
        .server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let server_stop = cache
            .server_stop
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        start_server(server, server_stop, &dir, &env);
    }
    (env, Vec::new())
}

/// Runs the cache's `server` command with the declared env and a `TMPDIR`
/// that outlives any gate or dev (`<dir>/tmp`); output and failure ignored.
///
/// With `server_stop`, the env the server was started with is recorded in
/// `<dir>/server.env`: a running server ignores `server` and never re-reads
/// its env, so when the record is missing or differs from the declared env
/// the old server is stopped first and the new env recorded after starting.
/// Without `server_stop`, it runs exactly as before.
fn start_server(
    server: &str,
    server_stop: Option<&str>,
    dir: &str,
    env: &BTreeMap<String, String>,
) {
    let tmp = format!("{dir}/tmp");
    if std::fs::create_dir_all(&tmp).is_err() {
        return;
    }
    let Some(server_stop) = server_stop else {
        run_cache_command(server, env, &tmp);
        return;
    };
    let fingerprint = server_env_fingerprint(env, &tmp);
    let fingerprint_path = format!("{dir}/server.env");
    let recorded = std::fs::read_to_string(&fingerprint_path).ok();
    let stale = recorded.as_deref() != Some(fingerprint.as_str());
    if stale {
        run_cache_command(server_stop, env, &tmp);
    }
    run_cache_command(server, env, &tmp);
    if stale {
        let _ = std::fs::write(&fingerprint_path, &fingerprint);
    }
}

/// The env a cache server is started with: the declared env (key-sorted)
/// plus the stable `TMPDIR` it runs under, one `KEY=value` per line.
fn server_env_fingerprint(env: &BTreeMap<String, String>, tmp: &str) -> String {
    let mut fingerprint = String::new();
    for (key, value) in env {
        fingerprint.push_str(key);
        fingerprint.push('=');
        fingerprint.push_str(value);
        fingerprint.push('\n');
    }
    fingerprint.push_str(&format!("TMPDIR={tmp}\n"));
    fingerprint
}

/// Runs one cache-server command with the declared env and the stable
/// `TMPDIR`; output and failure ignored.
fn run_cache_command(command: &str, env: &BTreeMap<String, String>, tmp: &str) {
    let Ok(shell) = relay_core::proceso::shell() else {
        return;
    };
    let _ = std::process::Command::new(shell)
        .arg("-c")
        .arg(command)
        .envs(env)
        .env("TMPDIR", tmp)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}
