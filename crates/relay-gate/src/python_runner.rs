//! Native runner for Python `unittest` suites of arbitrary projects.
//!
//! Ports `adapters/gate/python_unittest.py` and
//! `adapters/gate/python_parallel.py` (deleted with this port) behind a
//! runner seam: the gate core stays language-agnostic and this module
//! owns only the Python-project execution contract — discovery with
//! `unittest` loader semantics, serial and parallel runs, JUnit output
//! the gate verdict already reads, failure traces, budgets and the
//! affected-module selection (`afectados`/`reglas`/`rojo`).
//!
//! The target project's tests are Python, so execution still spawns
//! `python3`: a small embedded bootstrap loads the suite with the
//! standard loader and runs it with a JUnit-emitting result class.
//! Everything around it — workers, queue, merge, traces, selection —
//! is Rust. No environment is read here: callers pass the variables
//! the child may see (D-RUST4: `relay-core::entorno` owns `std::env`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};

use crate::runner::ENTORNO_SUITE;
use crate::Error;

/// Fixed interpreter count for `--workers auto` (GATE-N-FIJO): the gate
/// row is serial, suite interpreters are a fixed 4.
pub const AUTO_WORKERS: usize = 4;

/// Common worker deadline in seconds (TOPE-WORKER): just under the
/// gate's own 900 s timeout so a hung worker is named, with its log
/// tail, instead of burning the whole gate budget.
pub const WORKER_TIMEOUT_S: f64 = 840.0;

/// Default timeout for serial and plan runs.
pub const RUN_TIMEOUT_S: f64 = 900.0;

/// Marker a path segment equal to this name means a parallel suite is
/// already active: nested runs then stay serial (never re-spawn N).
const PARALLEL_MARKER: &str = "dw-paralelo-activo";

/// Worker bootstrap: loads a suite with `unittest` semantics and emits
/// JUnit. Modes: `serial`, `plan`, `worker` (queue claim loop) and
/// `loadfail` (run only `_FailedTest` cases). The result class mirrors
/// the deleted adapters: one `testcase` per case (subtests included),
/// expected failures as `skipped`, unexpected successes as `failure`,
/// and a per-test hang trace (`RELAY_TOPE_TEST_S`, default 180 s).
const BOOTSTRAP: &str = r#"
import faulthandler, importlib, importlib.util, io, json, os, sys, time
import unittest
import unittest.loader
import xml.etree.ElementTree as ET

TOPE_TEST_S = float(os.environ.get("RELAY_TOPE_TEST_S") or 180)

def result_class():
    class Result(unittest.TextTestResult):
        def __init__(self, stream, descriptions, verbosity):
            super().__init__(stream, descriptions, verbosity)
            self.casos = []
            self._inicio = {}
        def _comenzar(self, test):
            super().startTest(test)
            faulthandler.dump_traceback_later(TOPE_TEST_S, exit=True, file=sys.__stderr__)
            self._inicio[test] = time.monotonic()
        def _parar(self, test):
            faulthandler.cancel_dump_traceback_later()
            super().stopTest(test)
        def _caso(self, test, estado=None, mensaje=None, texto=None):
            nombre = test.id().rsplit(".", 1)[-1]
            clase = test.id().rsplit(".", 1)[0] if "." in test.id() else ""
            seg = time.monotonic() - self._inicio.get(test, time.monotonic())
            caso = ET.Element("testcase", name=nombre, classname=clase, time="%.3f" % seg)
            if estado:
                nodo = ET.SubElement(caso, estado)
                if mensaje:
                    nodo.set("message", str(mensaje))
                if texto:
                    nodo.text = str(texto)
            self.casos.append(caso)
        def _ok(self, test):
            super().addSuccess(test); self._caso(test)
        def _fallo(self, test, err):
            super().addFailure(test, err)
            self._caso(test, "failure", err[1], self._exc_info_to_string(err, test))
        def _error(self, test, err):
            super().addError(test, err)
            self._caso(test, "error", err[1], self._exc_info_to_string(err, test))
        def _salto(self, test, reason):
            super().addSkip(test, reason); self._caso(test, "skipped", reason)
        def _esperado(self, test, err):
            super().addExpectedFailure(test, err); self._caso(test, "skipped", err[1])
        def _inesperado(self, test):
            super().addUnexpectedSuccess(test); self._caso(test, "failure", "unexpected success")
        def _subtest(self, test, subtest, err):
            super().addSubTest(test, subtest, err)
            if err is not None:
                estado = "failure" if issubclass(err[0], subtest.failureException) else "error"
                self._caso(subtest, estado, err[1], self._exc_info_to_string(err, subtest))
        def escribir(self, ruta):
            raiz = ET.Element("testsuite", tests=str(self.testsRun),
                              failures=str(len(self.failures) + len(self.unexpectedSuccesses)),
                              errors=str(len(self.errors)), skipped=str(len(self.skipped)))
            raiz.extend(self.casos)
            os.makedirs(os.path.dirname(os.path.abspath(ruta)), exist_ok=True)
            ET.ElementTree(raiz).write(ruta, encoding="utf-8", xml_declaration=True)
        startTest, stopTest = _comenzar, _parar
        addSuccess, addFailure, addError = _ok, _fallo, _error
        addSkip, addExpectedFailure, addUnexpectedSuccess = _salto, _esperado, _inesperado
        addSubTest, escribir = _subtest, escribir
    return Result

def nombre_paquete(directorio):
    ruta = os.path.abspath(directorio)
    actual = ruta
    while True:
        if os.path.basename(actual) == "tests":
            if actual == ruta:
                return "tests", os.path.dirname(actual)
            return os.path.relpath(ruta, actual).replace(os.sep, "."), actual
        padre = os.path.dirname(actual)
        if padre == actual:
            return os.path.basename(ruta), os.path.dirname(ruta)
        actual = padre

def importar_paquete(directorio):
    paquete, raiz = nombre_paquete(directorio)
    if paquete not in sys.modules and os.path.isfile(os.path.join(os.path.abspath(directorio), "__init__.py")):
        if raiz not in sys.path:
            sys.path.insert(0, raiz)
        try:
            importlib.import_module(paquete)
        except Exception:
            sys.modules.pop(paquete, None)

def loader_suite(resto):
    if resto and resto[0] == "--":
        resto = resto[1:]
    loader = unittest.TestLoader()
    banderas = [a for a in resto if a in ("-q", "-v", "-f")]
    args = [a for a in resto if a not in banderas]
    if args and args[0] == "discover":
        directorio, patron, top = ".", "test*.py", None
        i = 1
        while i < len(args):
            a = args[i]
            if a in ("-s", "-t", "-p") and i + 1 < len(args):
                if a == "-s": directorio = args[i + 1]
                elif a == "-t": top = args[i + 1]
                elif a == "-p": patron = args[i + 1]
                i += 2
            else:
                i += 1
        importar_paquete(directorio)
        return loader.discover(directorio, patron, top), banderas
    rutas = [a for a in args if a.endswith(".py")]
    for ruta in rutas:
        importar_paquete(os.path.dirname(ruta) or ".")
    raiz = os.path.commonpath([os.path.dirname(os.path.abspath(r)) for r in rutas]) if rutas else "."
    suite = unittest.TestSuite(loader.discover(os.path.dirname(r) or ".", os.path.basename(r), raiz) for r in rutas)
    if not rutas and args:
        for nombre in args:
            spec = importlib.util.find_spec(nombre.split(".")[0])
            if spec and spec.origin:
                importar_paquete(os.path.dirname(spec.origin))
        suite = loader.loadTestsFromNames(args)
    return suite, banderas

def aplanar(suite):
    casos = []
    def rec(s):
        for item in s:
            if isinstance(item, unittest.TestSuite):
                rec(item)
            else:
                casos.append(item)
    rec(suite)
    return casos

def reclamar(cola, indice):
    try:
        nombres = sorted(n for n in os.listdir(cola) if n.startswith("trabajo-"))
    except OSError:
        return None
    for nombre in nombres:
        tomado = os.path.join(cola, "tomado-%d-%s" % (indice, nombre))
        try:
            os.rename(os.path.join(cola, nombre), tomado)
        except OSError:
            continue
        with open(tomado, encoding="utf-8") as f:
            return json.load(f)

def main():
    mode = sys.argv[1]
    if mode == "serial":
        junit, verbosidad, failfast = sys.argv[2], int(sys.argv[3]), sys.argv[4] == "1"
        resto = sys.argv[5:]
        sys.path.insert(0, os.getcwd())
        suite, _b = loader_suite(resto)
        resultado = unittest.TextTestRunner(stream=sys.stdout, verbosity=verbosidad, buffer=True,
                                            failfast=failfast, resultclass=result_class()).run(suite)
        resultado.escribir(junit)
        if resultado.testsRun == 0:
            return 5
        return 0 if resultado.wasSuccessful() else 1
    if mode == "plan":
        plan_path, resto = sys.argv[2], sys.argv[3:]
        sys.path.insert(0, os.getcwd())
        suite, _b = loader_suite(resto)
        casos_data, modulos = [], {}
        for caso in aplanar(suite):
            cid = caso.id()
            partes = cid.rsplit(".", 2)
            modulo = partes[0] if len(partes) == 3 else cid.rsplit(".", 1)[0]
            casos_data.append({"id": cid, "module": modulo,
                               "class": type(caso).__name__,
                               "load_failed": isinstance(caso, unittest.loader._FailedTest)})
            if modulo not in modulos:
                obj = sys.modules.get(modulo)
                archivo = getattr(obj, "__file__", None)
                raiz = None
                if archivo:
                    raiz = os.path.dirname(os.path.abspath(archivo))
                    for _ in range(modulo.count(".")):
                        raiz = os.path.dirname(raiz)
                modulos[modulo] = {"file": archivo, "root": raiz,
                                   "affinity": getattr(obj, "AFINIDAD", None),
                                   "has_setup_module": hasattr(obj, "setUpModule")}
        with open(plan_path, "w", encoding="utf-8") as f:
            json.dump({"cases": casos_data, "modules": modulos}, f)
        return 0
    if mode == "loadfail":
        junit, resto = sys.argv[2], sys.argv[3:]
        sys.path.insert(0, os.getcwd())
        suite, _b = loader_suite(resto)
        resultado = result_class()(io.StringIO(), False, 1)
        rotos = [c for c in aplanar(suite) if isinstance(c, unittest.loader._FailedTest)]
        for caso in rotos:
            caso.run(resultado)
        resultado.escribir(junit)
        return 1 if rotos else 0
    if mode == "worker":
        cola, indice, salida, directorio, cwd = sys.argv[2], int(sys.argv[3]), sys.argv[4], sys.argv[5], sys.argv[6]
        inicio = time.monotonic()
        for ruta in (cwd, os.path.dirname(os.path.abspath(directorio))):
            if ruta and ruta not in sys.path:
                sys.path.insert(0, ruta)
        importar_paquete(directorio)
        loader = unittest.TestLoader()
        resultado = result_class()(io.StringIO(), False, 1)
        hechos = 0
        while True:
            trabajo = reclamar(cola, indice)
            if trabajo is None:
                break
            planes = trabajo["trabajos"] if "afinidad" in trabajo else [trabajo]
            grupos = []
            for plan in planes:
                if plan.get("raiz") and plan["raiz"] not in sys.path:
                    sys.path.append(plan["raiz"])
                modulo = importlib.import_module(plan["modulo"])
                if plan.get("clases"):
                    for clase in plan["clases"]:
                        grupos.append(loader.loadTestsFromTestCase(getattr(modulo, clase)))
                else:
                    grupos.append(loader.loadTestsFromModule(modulo))
            unittest.TestSuite(grupos).run(resultado)
            hechos += len(planes)
        resultado.escribir(salida)
        suma = sum(float(c.get("time", 0) or 0) for c in resultado.casos)
        print("[paralelo] worker %d: %.3f s, suma de duraciones %.3f s, %d trabajos"
              % (indice, time.monotonic() - inicio, suma, hechos), flush=True)
        return 0
    print("python_runner bootstrap: unknown mode %s" % mode, file=sys.stderr)
    return 2

if __name__ == "__main__":
    raise SystemExit(main())
"#;

/// Options of one unittest run. `env` is the only environment source:
/// the allowlisted variables the child inherits come from it, and the
/// remaining entries of `env` plus `extra_env` are passed through
/// explicitly (nesting guard, `RELAY_TOPE_TEST_S`, `PYTHONPATH`).
#[derive(Debug, Clone)]
pub struct RunOptions {
    /// Interpreter program (default `python3`).
    pub python: String,
    /// Project root: cwd of every child and import root.
    pub project_root: PathBuf,
    /// JUnit file to write.
    pub junit: PathBuf,
    /// Worker spec: `1`, an integer >= 1, or `auto` (fixed 4).
    pub workers: String,
    /// Targets after `--`: `discover -s DIR [-p PAT]`, module names,
    /// or `.py` paths (flags `-q`/`-v`/`-f` honoured, serial only).
    pub targets: Vec<String>,
    /// Environment source map (see [`crate::runner::ENTORNO_SUITE`]).
    pub env: BTreeMap<String, String>,
    /// Explicit extra variables for the children (overrides).
    pub extra_env: BTreeMap<String, String>,
    /// Scratch directory for plan, queue and worker logs. The caller
    /// owns it (creates and removes it).
    pub scratch: PathBuf,
    /// Timeout for serial and plan runs, seconds.
    pub run_timeout_s: f64,
    /// Common deadline for parallel workers, seconds.
    pub worker_timeout_s: f64,
    /// Optional durations history (`{"id": ..., "ms": ...}` JSONL)
    /// used to weight and split heavy modules.
    pub durations_path: Option<PathBuf>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            python: "python3".to_string(),
            project_root: PathBuf::from("."),
            junit: PathBuf::new(),
            workers: "1".to_string(),
            targets: Vec::new(),
            env: BTreeMap::new(),
            extra_env: BTreeMap::new(),
            scratch: PathBuf::new(),
            run_timeout_s: RUN_TIMEOUT_S,
            worker_timeout_s: WORKER_TIMEOUT_S,
            durations_path: None,
        }
    }
}

/// Outcome of one run: process code (`0` green, `1` red, `5` empty
/// suite, `2` usage) plus everything the children printed, with the
/// parallel header/worker/merged lines in the adapters' formats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    pub code: i32,
    pub output: String,
    pub cases: usize,
    pub failures: usize,
    pub errors: usize,
}

/// Resolve a worker spec. `auto` is the fixed 4; an integer is itself;
/// anything else is 1. Never below 1, and a nested run (inside a
/// parallel worker) always collapses to 1.
#[must_use]
pub fn resolve_workers(spec: &str, env: &BTreeMap<String, String>) -> usize {
    let numero: i64 = if spec == "auto" {
        AUTO_WORKERS as i64
    } else {
        spec.trim().parse().unwrap_or(1)
    };
    let nested = env.get("DW_PARALELO_ACTIVO").map(String::as_str) == Some("1")
        || env
            .get("PATH")
            .map(|p| p.split(':').any(|seg| seg == PARALLEL_MARKER))
            .unwrap_or(false);
    if nested {
        1
    } else {
        numero.max(1) as usize
    }
}

/// The JUnit path declared by the project config (`junit[0]` when the
/// project declares one report per phase). Fail-open: an unreadable
/// config declares nothing, like the deleted adapter's reader. Read
/// tolerantly: the gate runs inside the judged tree, whose newest keys an
/// older binary must ignore (GATE-CONFIG-HEAD).
#[must_use]
pub fn project_junit(project: &Path) -> Option<PathBuf> {
    let config = relay_config::proyecto::leer_tolerante(project).ok()?;
    config.junit.into_iter().next().map(PathBuf::from)
}

/// The `gate_siempre` paths declared by the project config (tolerant read,
/// like [`project_junit`]).
#[must_use]
pub fn project_always(project: &Path) -> Vec<String> {
    match relay_config::proyecto::leer_tolerante(project) {
        Ok(config) => config.gate_siempre,
        Err(_) => Vec::new(),
    }
}

/// One language the gate knows: its name and the tree marks that declare
/// it. Adding a new language is adding a row, never a branch: detection
/// iterates this table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lenguaje {
    /// Stable name used in motives (`python`, `node`, …).
    pub nombre: &'static str,
    /// Files at the tree root whose presence declares the language.
    pub marcas: &'static [&'static str],
}

/// Language → tree marks, in the nucleus (GATE-SIN-PYTHON-AJENO).
pub const LENGUAJES: &[Lenguaje] = &[
    Lenguaje {
        nombre: "python",
        marcas: &[
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "requirements.txt",
        ],
    },
    Lenguaje {
        nombre: "node",
        marcas: &["package.json"],
    },
    Lenguaje {
        nombre: "rust",
        marcas: &["Cargo.toml"],
    },
    Lenguaje {
        nombre: "go",
        marcas: &["go.mod"],
    },
];

/// Name of the entry check the skip motive cites.
pub const CHEQUEO_LENGUAJE: &str = "lenguaje-marcas-del-arbol";

/// The gate's own wrapper: invoking `relay gate python-unittest` never
/// counts as a declared Python test command (it is the runner, not the
/// suite). A stale default in a non-Python project must not look like
/// evidence of Python.
const WRAPPER_RUNNER: &str = "relay gate python-unittest";

/// Marks of a test command that really invokes Python.
const COMANDOS_PYTHON: &[&str] = &["pytest", "python3", "python -m", "python -c", "tox", "pip "];

/// The detected language and the mark that declared it, if any.
#[must_use]
pub fn detectar_lenguaje(project: &Path) -> Option<(&'static str, &'static str)> {
    LENGUAJES.iter().find_map(|l| {
        l.marcas
            .iter()
            .find(|m| project.join(m).is_file())
            .map(|m| (l.nombre, *m))
    })
}

/// Whether any declared test command invokes Python. The gate's own
/// `relay gate python-unittest` wrapper is stripped first: it is the
/// runner being guarded, not evidence the project is Python.
#[must_use]
pub fn comando_declara_python(comandos: &[String]) -> bool {
    comandos.iter().any(|c| {
        let sin_wrapper = c.replace(WRAPPER_RUNNER, "");
        let minus = sin_wrapper.to_lowercase();
        COMANDOS_PYTHON.iter().any(|m| minus.contains(m))
    })
}

/// Every test command the project declares (`gate`, `gate_entrega`,
/// `gate_reglas`, `rojo`); tolerant read, like [`project_junit`].
#[must_use]
pub fn comandos_declarados(project: &Path) -> Vec<String> {
    let Ok(config) = relay_config::proyecto::leer_tolerante(project) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(gate) = config.gate.as_ref() {
        match gate {
            relay_config::proyecto::StrOLista::Texto(s) => out.push(s.clone()),
            relay_config::proyecto::StrOLista::Lista(v) => out.extend(v.clone()),
        }
    }
    if let Some(entrega) = config.gate_entrega.as_ref() {
        out.extend(entrega.fases().into_iter().map(|(c, _)| c));
    }
    if let Some(reglas) = config.gate_reglas.as_ref() {
        out.push(reglas.clone());
    }
    if let Some(rojo) = config.rojo.as_ref() {
        out.push(rojo.clone());
    }
    out
}

/// Whether the tree marks declare Python.
#[must_use]
pub fn hay_marcas_python(project: &Path) -> bool {
    LENGUAJES
        .iter()
        .find(|l| l.nombre == "python")
        .is_some_and(|l| l.marcas.iter().any(|m| project.join(m).is_file()))
}

/// Whether the project is Python: by what its tree declares, or by a
/// declared test command that invokes Python. Never a blind default: a
/// project with no Python marks and no Python command is not Python.
#[must_use]
pub fn es_proyecto_python(project: &Path) -> bool {
    hay_marcas_python(project) || comando_declara_python(&comandos_declarados(project))
}

/// The skip motive from detection evidence: which language the tree
/// declares (if any) when the project is not Python.
#[must_use]
pub fn motivo_desde(detectado: Option<(&str, &str)>) -> String {
    match detectado {
        Some((lenguaje, marca)) => format!(
            "python-unittest omitido (chequeo {CHEQUEO_LENGUAJE}): el árbol es \
             {lenguaje} ({marca}) sin marcas python; etapa saltada sin correr python3"
        ),
        None => format!(
            "python-unittest no-disponible (chequeo {CHEQUEO_LENGUAJE}): sin marcas \
             de lenguaje ni comando de tests declarado; inconclusive, sin veredicto"
        ),
    }
}

/// Why the Python runner must not run here, if anything: `None` when the
/// project is Python (marks or declared command), else the skip motive
/// naming the entry check.
#[must_use]
pub fn motivo_omision(project: &Path) -> Option<String> {
    if es_proyecto_python(project) {
        return None;
    }
    Some(motivo_desde(detectar_lenguaje(project)))
}

/// A skipped run: exit 0 with the motive and no counts. Zero means the
/// phase did nothing, not green: no JUnit is written, so the gate reads
/// no results and gives no verdict (fail-closed, never a false red).
fn omitido(motivo: &str) -> RunOutcome {
    RunOutcome {
        code: 0,
        output: format!("{motivo}\n"),
        cases: 0,
        failures: 0,
        errors: 0,
    }
}

fn io_err(path: &Path, reason: impl std::fmt::Display) -> Error {
    Error::Io {
        path: path.display().to_string(),
        reason: reason.to_string(),
    }
}

/// Extra variables forwarded to children beyond the allowlist.
fn passthrough(
    env: &BTreeMap<String, String>,
    extra: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for clave in ["RELAY_TOPE_TEST_S", "PYTHONPATH", "DW_PARALELO_ACTIVO"] {
        if let Some(valor) = env.get(clave) {
            out.insert(clave.to_string(), valor.clone());
        }
    }
    out.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

/// Run the bootstrap once through the bounded gate runner (serial and
/// plan modes). `verbosity`/`failfast` only apply to `serial`.
fn run_bootstrap(
    opts: &RunOptions,
    mode_args: &[String],
    tope_s: f64,
) -> Result<crate::runner::Corrida, Error> {
    let mut argv = vec![opts.python.clone(), "-c".to_string(), BOOTSTRAP.to_string()];
    argv.extend(mode_args.iter().cloned());
    let permitir: Vec<String> = ENTORNO_SUITE.iter().map(|s| (*s).to_string()).collect();
    crate::runner::correr(
        &argv,
        &opts.project_root,
        &opts.env,
        &permitir,
        &passthrough(&opts.env, &opts.extra_env),
        &opts.scratch,
        Some(tope_s),
    )
}

fn count_junit(path: &Path) -> (usize, usize, usize) {
    match std::fs::read(path) {
        Ok(bytes) => {
            let (resumen, _, _) = crate::junit::parse_bytes(&bytes, 0.0, &BTreeSet::new());
            resumen.map_or((0, 0, 0), |s| (s.tests, s.fallidos, s.errores))
        }
        Err(_) => (0, 0, 0),
    }
}

/// Run a Python unittest suite serially or in parallel per
/// `opts.workers`. Serial writes the JUnit with the result counters
/// as root attributes (the historical adapter semantics); parallel
/// recomputes the merged counts from the cases.
pub fn run_unittest(opts: &RunOptions) -> Result<RunOutcome, Error> {
    // GATE-SIN-PYTHON-AJENO: the runner is chosen by what the project
    // declares and what the tree contains, never by blind default. Every
    // entry (`correr`, `afectados`, `reglas`, `rojo`) funnels through
    // here, so this one guard covers them all: a non-Python tree skips
    // with a motive instead of running an empty suite, spawning no
    // `python3` and writing no JUnit.
    if let Some(motivo) = motivo_omision(&opts.project_root) {
        return Ok(omitido(&motivo));
    }
    let workers = resolve_workers(&opts.workers, &opts.env);
    if workers <= 1 {
        return run_serial(opts);
    }
    run_parallel(opts, workers)
}

fn verbosity_and_failfast(targets: &[String]) -> (i32, bool) {
    let mut verbosidad = 1;
    for t in targets {
        if t == "-v" {
            verbosidad = 2;
        } else if t == "-q" {
            verbosidad = 0;
        }
    }
    (verbosidad, targets.iter().any(|t| t == "-f"))
}

fn run_serial(opts: &RunOptions) -> Result<RunOutcome, Error> {
    let (verbosidad, failfast) = verbosity_and_failfast(&opts.targets);
    let mut args = vec![
        "serial".to_string(),
        opts.junit.display().to_string(),
        verbosidad.to_string(),
        if failfast { "1" } else { "0" }.to_string(),
        "--".to_string(),
    ];
    args.extend(opts.targets.iter().cloned());
    let corrida = run_bootstrap(opts, &args, opts.run_timeout_s)?;
    let (cases, failures, errors) = count_junit(&opts.junit);
    Ok(RunOutcome {
        code: corrida.codigo.unwrap_or(1),
        output: corrida.salida,
        cases,
        failures,
        errors,
    })
}

#[derive(Debug, Deserialize)]
struct PlanCase {
    id: String,
    module: String,
    #[serde(rename = "class")]
    class: String,
    load_failed: bool,
}

#[derive(Debug, Deserialize)]
struct PlanModule {
    root: Option<String>,
    affinity: Option<String>,
    has_setup_module: bool,
}

#[derive(Debug, Deserialize)]
struct Plan {
    cases: Vec<PlanCase>,
    modules: BTreeMap<String, PlanModule>,
}

/// Median duration (ms) per test id over the last `window` runs of a
/// durations history text (`{"id": ..., "ms": ...}` lines). Malformed
/// lines are skipped, like the deleted reader.
#[must_use]
pub fn duration_medians(history: &str, window: usize) -> BTreeMap<String, f64> {
    let mut historial: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for linea in history.lines() {
        if let Ok(fila) = serde_json::from_str::<serde_json::Value>(linea) {
            let id = fila.get("id").and_then(serde_json::Value::as_str);
            let ms = fila.get("ms").and_then(serde_json::Value::as_f64);
            if let (Some(id), Some(ms)) = (id, ms) {
                historial.entry(id.to_string()).or_default().push(ms);
            }
        }
    }
    historial
        .into_iter()
        .filter_map(|(id, mut valores)| {
            if valores.is_empty() {
                return None;
            }
            let corte = valores.len().saturating_sub(window);
            valores.drain(..corte);
            valores.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let n = valores.len();
            let mediana = if n % 2 == 1 {
                valores[n / 2]
            } else {
                (valores[n / 2 - 1] + valores[n / 2]) / 2.0
            };
            Some((id, mediana))
        })
        .collect()
}

/// Estimated seconds of `module` (or of `classes` within it) from
/// duration medians: prefix match on `module.` resp. `module.Class::`,
/// mirroring the deleted estimator exactly.
#[must_use]
pub fn estimate_seconds(
    module: &str,
    classes: Option<&[String]>,
    medians: &BTreeMap<String, f64>,
) -> f64 {
    let prefijos: Vec<String> = match classes {
        Some(clases) => clases.iter().map(|c| format!("{module}.{c}::")).collect(),
        None => vec![format!("{module}.")],
    };
    medians
        .iter()
        .filter(|(id, _)| prefijos.iter().any(|p| id.starts_with(p.as_str())))
        .map(|(_, ms)| *ms)
        .sum::<f64>()
        / 1000.0
}

/// Split threshold: a unit heavier than this (seconds) is offered by
/// class instead of by module.
pub const SPLIT_THRESHOLD_S: f64 = 4.0;

#[derive(Debug, Clone, Serialize)]
struct Job {
    modulo: String,
    clases: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raiz: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    afinidad: Option<String>,
}

/// One planned unit: a job plus its estimated weight in seconds.
/// `merged` holds the member jobs of an affinity group (the job
/// itself is then the group header the worker expands).
#[derive(Debug, Clone)]
struct Unit {
    job: Job,
    weight: f64,
    merged: Option<Vec<Job>>,
}

/// Group discovered cases into units: whole module, or one unit per
/// class when the module is heavy, has more than one class and no
/// `setUpModule`. Units sharing an affinity label merge into one job.
fn build_units(plan: &Plan, medians: &BTreeMap<String, f64>) -> Vec<Unit> {
    // module -> classes in first-seen order
    let mut por_modulo: Vec<(String, Vec<String>)> = Vec::new();
    for caso in &plan.cases {
        let entrada = por_modulo.iter_mut().find(|(m, _)| *m == caso.module);
        match entrada {
            Some((_, clases)) => {
                if !clases.contains(&caso.class) {
                    clases.push(caso.class.clone());
                }
            }
            None => por_modulo.push((caso.module.clone(), vec![caso.class.clone()])),
        }
    }
    let mut unidades: Vec<Unit> = Vec::new();
    for (modulo, clases) in &por_modulo {
        let info = plan.modules.get(modulo);
        let raiz = info.and_then(|i| i.root.clone());
        let afinidad = info.and_then(|i| i.affinity.clone());
        let peso = estimate_seconds(modulo, None, medians);
        let tiene_setup = info.is_some_and(|i| i.has_setup_module);
        if peso > SPLIT_THRESHOLD_S && clases.len() > 1 && !tiene_setup {
            for clase in clases {
                let peso_clase =
                    estimate_seconds(modulo, Some(std::slice::from_ref(clase)), medians);
                unidades.push(Unit {
                    job: Job {
                        modulo: modulo.clone(),
                        clases: Some(vec![clase.clone()]),
                        raiz: raiz.clone(),
                        afinidad: afinidad.clone(),
                    },
                    weight: peso_clase,
                    merged: None,
                });
            }
        } else {
            unidades.push(Unit {
                job: Job {
                    modulo: modulo.clone(),
                    clases: None,
                    raiz: raiz.clone(),
                    afinidad: afinidad.clone(),
                },
                weight: peso,
                merged: None,
            });
        }
    }
    // Affinity: same opaque label becomes one job holding every member.
    let mut salida: Vec<Unit> = Vec::new();
    let mut por_etiqueta: BTreeMap<String, Vec<Unit>> = BTreeMap::new();
    for unit in unidades {
        match &unit.job.afinidad {
            Some(etiqueta) if !etiqueta.is_empty() => {
                por_etiqueta.entry(etiqueta.clone()).or_default().push(unit);
            }
            _ => salida.push(unit),
        }
    }
    for (etiqueta, miembros) in por_etiqueta {
        let peso: f64 = miembros.iter().map(|u| u.weight).sum();
        salida.push(Unit {
            job: Job {
                modulo: String::new(),
                clases: None,
                raiz: None,
                afinidad: Some(etiqueta),
            },
            weight: peso,
            merged: Some(miembros.into_iter().map(|u| u.job).collect()),
        });
    }
    salida
}

fn write_empty_suite(junit: &Path) -> Result<(), Error> {
    if let Some(padre) = junit.parent() {
        if !padre.as_os_str().is_empty() {
            std::fs::create_dir_all(padre).map_err(|e| io_err(padre, e))?;
        }
    }
    std::fs::write(
        junit,
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuite tests=\"0\" failures=\"0\" errors=\"0\" skipped=\"0\"/>",
    )
    .map_err(|e| io_err(junit, e))
}

fn run_parallel(opts: &RunOptions, workers: usize) -> Result<RunOutcome, Error> {
    let inicio = Instant::now();
    std::fs::create_dir_all(&opts.scratch).map_err(|e| io_err(&opts.scratch, e))?;
    let plan_path = opts.scratch.join("plan.json");
    let mut plan_args = vec![
        "plan".to_string(),
        plan_path.display().to_string(),
        "--".to_string(),
    ];
    plan_args.extend(opts.targets.iter().cloned());
    let corrida = run_bootstrap(opts, &plan_args, opts.run_timeout_s)?;
    if corrida.codigo != Some(0) {
        return Err(Error::Payload(format!(
            "python unittest plan failed ({:?}): {}",
            corrida.codigo,
            corrida.salida.trim()
        )));
    }
    let plan_text = std::fs::read_to_string(&plan_path).map_err(|e| io_err(&plan_path, e))?;
    let plan: Plan = serde_json::from_str(&plan_text).map_err(|e| Error::Json {
        reason: format!("plan: {e}"),
    })?;

    // Load failures run in this process (serially) and stay red.
    let rotos: Vec<&PlanCase> = plan.cases.iter().filter(|c| c.load_failed).collect();
    if !rotos.is_empty() {
        let mut args = vec![
            "loadfail".to_string(),
            opts.junit.display().to_string(),
            "--".to_string(),
        ];
        args.extend(opts.targets.iter().cloned());
        let corrida = run_bootstrap(opts, &args, opts.run_timeout_s)?;
        let mut salida = String::new();
        for caso in &rotos {
            salida.push_str(&format!(
                "[carga-rota] {}: no se pudo importar el módulo\n",
                caso.id
            ));
        }
        let (cases, failures, errors) = count_junit(&opts.junit);
        return Ok(RunOutcome {
            code: if corrida.codigo == Some(0) {
                1
            } else {
                corrida.codigo.unwrap_or(1)
            },
            output: salida,
            cases,
            failures,
            errors,
        });
    }

    if plan.cases.is_empty() {
        write_empty_suite(&opts.junit)?;
        return Ok(RunOutcome {
            code: 5,
            output: String::new(),
            cases: 0,
            failures: 0,
            errors: 0,
        });
    }

    let medians = match &opts.durations_path {
        Some(ruta) => match std::fs::read_to_string(ruta) {
            Ok(texto) => duration_medians(&texto, 5),
            Err(_) => BTreeMap::new(),
        },
        None => BTreeMap::new(),
    };
    let unidades = build_units(&plan, &medians);
    let mut ordenados: Vec<Unit> = unidades;
    ordenados.sort_by(|a, b| {
        b.weight
            .partial_cmp(&a.weight)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| unit_key(a).cmp(&unit_key(b)))
    });

    let cola = opts.scratch.join("cola");
    std::fs::create_dir_all(&cola).map_err(|e| io_err(&cola, e))?;
    for (i, unit) in ordenados.iter().enumerate() {
        let valor = job_value(unit);
        let ruta = cola.join(format!("trabajo-{i:04}.json"));
        std::fs::write(&ruta, valor.to_string()).map_err(|e| io_err(&ruta, e))?;
    }

    let mut salida = format!(
        "[paralelo] {} intérpretes, {} casos, {} trabajos\n",
        workers,
        plan.cases.len(),
        ordenados.len()
    );

    // Spawn the workers: stdout+stderr to per-worker logs.
    struct ChildRow {
        indice: usize,
        hijo: std::process::Child,
        junit: PathBuf,
        log: PathBuf,
    }
    let mut hijos: Vec<ChildRow> = Vec::new();
    let test_dir = test_directory(&opts.targets);
    for indice in 0..workers {
        let worker_tmp = opts.scratch.join(format!("w{indice}"));
        std::fs::create_dir_all(&worker_tmp).map_err(|e| io_err(&worker_tmp, e))?;
        let log = opts.scratch.join(format!("worker-{indice}.log"));
        let volcado = std::fs::File::create(&log).map_err(|e| io_err(&log, e))?;
        let junit_parcial = opts.scratch.join(format!("junit-{indice}.xml"));
        let mut comando = Command::new(&opts.python);
        comando
            .arg("-c")
            .arg(BOOTSTRAP)
            .arg("worker")
            .arg(cola.display().to_string())
            .arg(indice.to_string())
            .arg(junit_parcial.display().to_string())
            .arg(test_dir.display().to_string())
            .arg(opts.project_root.display().to_string())
            .current_dir(&opts.project_root)
            .stdin(Stdio::null())
            .stdout(volcado.try_clone().map_err(|e| io_err(&log, e))?)
            .stderr(volcado);
        comando.env_clear();
        for nombre in ENTORNO_SUITE {
            if let Some(valor) = opts.env.get(*nombre) {
                comando.env(nombre, valor);
            }
        }
        for (k, v) in passthrough(&opts.env, &opts.extra_env) {
            comando.env(k, v);
        }
        comando.env("DW_PARALELO_ACTIVO", "1");
        let path_previo = opts.env.get("PATH").cloned().unwrap_or_default();
        comando.env(
            "PATH",
            if path_previo.is_empty() {
                PARALLEL_MARKER.to_string()
            } else {
                format!("{path_previo}:{PARALLEL_MARKER}")
            },
        );
        comando.env("TMPDIR", &worker_tmp);
        comando.env("TMP", &worker_tmp);
        comando.env("TEMP", &worker_tmp);
        let hijo = comando.spawn().map_err(|e| io_err(&opts.project_root, e))?;
        hijos.push(ChildRow {
            indice,
            hijo,
            junit: junit_parcial,
            log,
        });
    }

    // One common deadline for every worker, from launch.
    let plazo = Instant::now() + Duration::from_secs_f64(opts.worker_timeout_s.max(1.0));
    let mut partiales: Vec<PathBuf> = Vec::new();
    let mut lineas_presupuesto: Vec<String> = Vec::new();
    let mut lineas_worker: Vec<String> = Vec::new();
    let mut metricas: BTreeMap<String, f64> = BTreeMap::new();
    let mut casos_por_worker: Vec<(usize, Vec<(String, f64)>)> = Vec::new();
    let mut fallo: Option<String> = None;
    for fila in hijos.iter_mut() {
        let restante = plazo.saturating_duration_since(Instant::now());
        let estado = match fila.hijo.wait_timeout(restante) {
            Ok(Some(estado)) => Some(estado),
            Ok(None) | Err(_) => {
                let _ = fila.hijo.kill();
                let _ = fila.hijo.wait();
                None
            }
        };
        let cola_log = log_tail(&fila.log);
        match estado {
            None => {
                fallo = Some(format!(
                    "worker {} colgado; ver {}\n{}",
                    fila.indice,
                    fila.log.display(),
                    cola_log
                ));
                break;
            }
            Some(estado) if !estado.success() || !fila.junit.is_file() => {
                fallo = Some(format!(
                    "worker {} falló ({:?}); ver {}\n{}",
                    fila.indice,
                    estado.code(),
                    fila.log.display(),
                    cola_log
                ));
                break;
            }
            Some(_) => {}
        }
        partiales.push(fila.junit.clone());
        let casos = read_cases(&fila.junit).unwrap_or_default();
        casos_por_worker.push((
            fila.indice,
            casos
                .iter()
                .map(|c| (c.classname.clone(), c.seconds))
                .collect(),
        ));
        let texto = std::fs::read_to_string(&fila.log).unwrap_or_default();
        for linea in texto.lines() {
            if linea.starts_with("[presupuesto-") {
                lineas_presupuesto.push(linea.to_string());
            } else if linea.starts_with("[paralelo] worker ") {
                lineas_worker.push(linea.to_string());
            } else if let Some(resto) = linea.strip_prefix("[metrica]") {
                if let Some((clave, valor)) = resto.trim().split_once('=') {
                    if let Ok(v) = valor.trim().parse::<f64>() {
                        *metricas.entry(clave.trim().to_string()).or_insert(0.0) += v;
                    }
                }
            }
        }
    }
    // Nothing writes into a scratch that is being dropped.
    for fila in hijos.iter_mut() {
        if fila.hijo.try_wait().ok().flatten().is_none() {
            let _ = fila.hijo.kill();
            let _ = fila.hijo.wait();
        }
    }

    if let Some(mensaje) = fallo {
        salida.push_str(&mensaje);
        salida.push('\n');
        return Ok(RunOutcome {
            code: 1,
            output: salida,
            cases: 0,
            failures: 0,
            errors: 0,
        });
    }

    let (total, fallos, errores) = merge_junits(&partiales, &opts.junit)?;
    let mut ordenadas = lineas_worker.clone();
    ordenadas.sort();
    for linea in &ordenadas {
        salida.push_str(linea);
        salida.push('\n');
    }
    for (clave, valor) in &metricas {
        salida.push_str(&format!("[metrica] {clave}={}\n", fmt_g(*valor)));
    }
    let perfil = profile_json(&lineas_worker, &casos_por_worker);
    salida.push_str(&format!(
        "[paralelo] junit unido: {total} casos, {fallos} fallos, {errores} errores en {:.3} s perfil={perfil}\n",
        inicio.elapsed().as_secs_f64()
    ));
    if fallos + errores > 0 {
        salida.push_str(&failure_traces(
            &opts.junit,
            &opts.junit.display().to_string(),
        ));
    }
    for linea in sum_budgets(&lineas_presupuesto) {
        salida.push_str(&linea);
        salida.push('\n');
    }
    Ok(RunOutcome {
        code: if total == 0 {
            5
        } else if fallos == 0 && errores == 0 {
            0
        } else {
            1
        },
        output: salida,
        cases: total,
        failures: fallos,
        errors: errores,
    })
}

/// `%g`-style formatting (6 significant digits, trailing zeros off).
fn fmt_g(valor: f64) -> String {
    if valor == 0.0 {
        return "0".to_string();
    }
    let texto = format!("{valor:.6}");
    let texto = texto.trim_end_matches('0').trim_end_matches('.');
    texto.to_string()
}

fn unit_key(unit: &Unit) -> String {
    job_value(unit).to_string()
}

fn job_value(unit: &Unit) -> serde_json::Value {
    if let Some(miembros) = &unit.merged {
        let trabajos: Vec<serde_json::Value> = miembros
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<_, _>>()
            .unwrap_or_default();
        serde_json::json!({"afinidad": unit.job.afinidad, "trabajos": trabajos})
    } else {
        serde_json::to_value(&unit.job).unwrap_or(serde_json::Value::Null)
    }
}

/// Discovery directory for the workers (their `__init__` bootstrap):
/// the `-s` argument of a `discover` target, else the first `.py`
/// target's directory, else the project root.
fn test_directory(targets: &[String]) -> PathBuf {
    if targets.first().map(String::as_str) == Some("discover") {
        for (i, a) in targets.iter().enumerate() {
            if a == "-s" {
                if let Some(dir) = targets.get(i + 1) {
                    return PathBuf::from(dir);
                }
            }
        }
        return PathBuf::from(".");
    }
    for a in targets {
        if a.ends_with(".py") {
            let p = Path::new(a);
            return p
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
        }
    }
    PathBuf::from(".")
}

fn log_tail(log: &Path) -> String {
    match std::fs::read_to_string(log) {
        Ok(texto) => {
            let lineas: Vec<&str> = texto.lines().collect();
            if lineas.is_empty() {
                "(sin log del worker)".to_string()
            } else {
                let desde = lineas.len().saturating_sub(40);
                lineas[desde..].join("\n")
            }
        }
        Err(_) => "(sin log del worker)".to_string(),
    }
}

/// Wait with timeout."
trait WaitTimeout {
    fn wait_timeout(
        &mut self,
        timeout: Duration,
    ) -> std::io::Result<Option<std::process::ExitStatus>>;
}

impl WaitTimeout for std::process::Child {
    fn wait_timeout(
        &mut self,
        timeout: Duration,
    ) -> std::io::Result<Option<std::process::ExitStatus>> {
        let inicio = Instant::now();
        loop {
            if let Some(estado) = self.try_wait()? {
                return Ok(Some(estado));
            }
            if inicio.elapsed() >= timeout {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// One parsed `testcase` row (name, classname, seconds, verdict and
/// first message/text), shared by merge, traces and profile.
#[derive(Debug, Clone, Default)]
pub struct CaseRow {
    pub name: String,
    pub classname: String,
    pub seconds: f64,
    /// `failure`, `error` or `skipped` when the case carries one.
    pub kind: Option<String>,
    pub message: String,
    pub text: String,
}

fn es_veredicto(nombre: &str) -> bool {
    matches!(nombre, "failure" | "error" | "skipped")
}

fn attr_of(elemento: &quick_xml::events::BytesStart, clave: &str) -> Option<String> {
    elemento
        .attributes()
        .filter_map(Result::ok)
        .find(|a| a.key.as_ref() == clave)
        .and_then(|a| a.normalized_value(quick_xml::XmlVersion::default()).ok())
        .map(|v| v.into_owned())
}

/// Parse the `testcase` rows of one JUnit file (empty on any error).
pub fn read_cases(path: &Path) -> Result<Vec<CaseRow>, Error> {
    let texto = std::fs::read_to_string(path).map_err(|e| io_err(path, e))?;
    Ok(parse_cases(&texto))
}

fn parse_cases(texto: &str) -> Vec<CaseRow> {
    let mut lector = Reader::from_str(texto);
    let mut buf = Vec::new();
    let mut casos: Vec<CaseRow> = Vec::new();
    let mut actual: Option<CaseRow> = None;
    let mut en_hijo: Option<String> = None;
    let mut texto_hijo = String::new();
    loop {
        match lector.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let nombre = e.local_name();
                if nombre.as_ref() == "testcase" {
                    actual = Some(CaseRow {
                        name: attr_of(&e, "name").unwrap_or_default(),
                        classname: attr_of(&e, "classname").unwrap_or_default(),
                        seconds: attr_of(&e, "time")
                            .and_then(|v| v.parse::<f64>().ok())
                            .unwrap_or(0.0),
                        ..CaseRow::default()
                    });
                    en_hijo = None;
                    texto_hijo.clear();
                } else if actual.is_some() && es_veredicto(nombre.as_ref()) {
                    en_hijo = Some(nombre.as_ref().to_string());
                    texto_hijo.clear();
                    if let Some(caso) = actual.as_mut() {
                        if caso.kind.is_none() {
                            caso.kind = en_hijo.clone();
                            caso.message = attr_of(&e, "message").unwrap_or_default();
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let nombre = e.local_name();
                if nombre.as_ref() == "testcase" {
                    casos.push(CaseRow {
                        name: attr_of(&e, "name").unwrap_or_default(),
                        classname: attr_of(&e, "classname").unwrap_or_default(),
                        seconds: attr_of(&e, "time")
                            .and_then(|v| v.parse::<f64>().ok())
                            .unwrap_or(0.0),
                        ..CaseRow::default()
                    });
                } else if es_veredicto(nombre.as_ref()) {
                    if let Some(caso) = actual.as_mut() {
                        if caso.kind.is_none() {
                            caso.kind = Some(nombre.as_ref().to_string());
                            caso.message = attr_of(&e, "message").unwrap_or_default();
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if en_hijo.is_some() {
                    if let Ok(t) = quick_xml::escape::unescape(e.as_ref()) {
                        texto_hijo.push_str(&t);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let nombre = e.local_name();
                if nombre.as_ref() == "testcase" {
                    if let Some(mut caso) = actual.take() {
                        if caso.kind.is_some() && caso.text.is_empty() {
                            caso.text = texto_hijo.clone();
                        }
                        casos.push(caso);
                    }
                    en_hijo = None;
                    texto_hijo.clear();
                } else if en_hijo.as_deref() == Some(nombre.as_ref()) {
                    if let Some(caso) = actual.as_mut() {
                        if caso.text.is_empty() {
                            caso.text = texto_hijo.clone();
                        }
                    }
                    en_hijo = None;
                    texto_hijo.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    casos
}

/// Raw XML slice of every `testcase` element (open to its matching
/// close, or the empty element), in document order.
fn raw_cases(texto: &str, lector: &mut Reader<&[u8]>) -> Vec<String> {
    let mut buf = Vec::new();
    let mut crudos = Vec::new();
    let mut inicio: Option<usize> = None;
    let mut profundidad = 0usize;
    loop {
        let antes = lector.buffer_position() as usize;
        match lector.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "testcase" => {
                inicio = Some(antes);
                profundidad = 1;
            }
            Ok(Event::Start(_)) => {
                if inicio.is_some() {
                    profundidad += 1;
                }
            }
            Ok(Event::End(e)) => {
                if inicio.is_some() {
                    profundidad = profundidad.saturating_sub(1);
                    if profundidad == 0 && e.local_name().as_ref() == "testcase" {
                        let hasta = lector.buffer_position() as usize;
                        if let Some(desde) = inicio.take() {
                            if let Some(crudo) = texto.get(desde..hasta.min(texto.len())) {
                                crudos.push(crudo.to_string());
                            }
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "testcase" && inicio.is_none() => {
                let hasta = lector.buffer_position() as usize;
                if let Some(crudo) = texto.get(antes..hasta.min(texto.len())) {
                    crudos.push(crudo.to_string());
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    crudos
}

/// Merge partial JUnits into one suite document, recomputing counts
/// from the cases (the parallel adapter's contract). Returns
/// `(cases, failures, errors)`.
pub fn merge_junits(partials: &[PathBuf], dest: &Path) -> Result<(usize, usize, usize), Error> {
    let mut crudos: Vec<String> = Vec::new();
    let mut fallos = 0usize;
    let mut errores = 0usize;
    let mut saltados = 0usize;
    for ruta in partials {
        let texto = std::fs::read_to_string(ruta).map_err(|e| io_err(ruta, e))?;
        let mut lector = Reader::from_str(&texto);
        crudos.extend(raw_cases(&texto, &mut lector));
        for caso in parse_cases(&texto) {
            match caso.kind.as_deref() {
                Some("failure") => fallos += 1,
                Some("error") => errores += 1,
                Some("skipped") => saltados += 1,
                _ => {}
            }
        }
    }
    if let Some(padre) = dest.parent() {
        if !padre.as_os_str().is_empty() {
            std::fs::create_dir_all(padre).map_err(|e| io_err(padre, e))?;
        }
    }
    let mut documento = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuite tests=\"{}\" failures=\"{fallos}\" errors=\"{errores}\" skipped=\"{saltados}\">",
        crudos.len()
    );
    for crudo in &crudos {
        documento.push_str(crudo);
    }
    documento.push_str("</testsuite>");
    std::fs::write(dest, documento).map_err(|e| io_err(dest, e))?;
    Ok((crudos.len(), fallos, errores))
}

/// Failure trace blocks in the adapters' `unittest` format: at most
/// 20 cases, 60 traceback lines each, the rest named by count.
#[must_use]
pub fn failure_traces(junit: &Path, junit_label: &str) -> String {
    let casos = match read_cases(junit) {
        Ok(c) => c,
        Err(_) => return String::new(),
    };
    let rotos: Vec<&CaseRow> = casos
        .iter()
        .filter(|c| matches!(c.kind.as_deref(), Some("failure") | Some("error")))
        .collect();
    let mut salida = String::new();
    for caso in rotos.iter().take(20) {
        let estado = if caso.kind.as_deref() == Some("error") {
            "ERROR"
        } else {
            "FAIL"
        };
        salida.push_str(&"=".repeat(70));
        salida.push('\n');
        salida.push_str(&format!("{estado}: {} ({})\n", caso.name, caso.classname));
        salida.push_str(&"-".repeat(70));
        salida.push('\n');
        let lineas: Vec<&str> = caso.text.lines().take(60).collect();
        salida.push_str(&lineas.join("\n"));
        salida.push('\n');
    }
    if rotos.len() > 20 {
        salida.push_str(&format!(
            "[paralelo] {} fallos más; detalle en {}\n",
            rotos.len() - 20,
            junit_label
        ));
    }
    salida
}

/// Profile JSON folded into the `junit unido` line: per-worker time
/// and jobs, per-module seconds/cases/worker. Keys sorted, compact.
#[must_use]
pub fn profile_json(
    worker_lines: &[String],
    cases_per_worker: &[(usize, Vec<(String, f64)>)],
) -> String {
    let patron = match regex::Regex::new(
        r"^\[paralelo\] worker (\d+): ([0-9.]+) s, suma de duraciones ([0-9.]+) s, (\d+) trabajos$",
    ) {
        Ok(p) => p,
        Err(_) => return "{}".to_string(),
    };
    let mut workers: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for linea in worker_lines {
        if let Some(cap) = patron.captures(linea.trim()) {
            workers.insert(
                cap[1].to_string(),
                serde_json::json!({
                    "s": cap[2].parse::<f64>().unwrap_or(0.0),
                    "dur_s": cap[3].parse::<f64>().unwrap_or(0.0),
                    "trabajos": cap[4].parse::<usize>().unwrap_or(0),
                }),
            );
        }
    }
    let mut modulos: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for (indice, casos) in cases_per_worker {
        for (clase, segundos) in casos {
            let modulo = clase.rsplit_once('.').map_or(clase.as_str(), |(m, _)| m);
            let entrada = modulos
                .entry(modulo.to_string())
                .or_insert_with(|| serde_json::json!({"s": 0.0, "worker": indice, "casos": 0}));
            if let serde_json::Value::Object(mapa) = entrada {
                let actual = mapa
                    .get("s")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                mapa.insert("s".to_string(), serde_json::json!(actual + *segundos));
                mapa.insert("worker".to_string(), serde_json::json!(indice));
                let n = mapa
                    .get("casos")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                mapa.insert("casos".to_string(), serde_json::json!(n + 1));
            }
        }
    }
    // Round module seconds to milliseconds like the deleted adapter.
    for entrada in modulos.values_mut() {
        if let serde_json::Value::Object(mapa) = entrada {
            let s = mapa
                .get("s")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            mapa.insert(
                "s".to_string(),
                serde_json::json!((s * 1000.0).round() / 1000.0),
            );
        }
    }
    let perfil = serde_json::json!({"workers": workers, "modulos": modulos});
    serde_json::to_string(&perfil).unwrap_or_else(|_| "{}".to_string())
}

/// Join worker `[presupuesto-*]` lines: one line per prefix, with the
/// deleted adapter's per-kind sums (`unitario`, `globales`,
/// `procesos`) and the ` | ` join for the rest.
#[must_use]
pub fn sum_budgets(lines: &[String]) -> Vec<String> {
    let compilados = (
        regex::Regex::new(r"^\[presupuesto-([^\]]+)\]\s*(.*)$"),
        regex::Regex::new(r"^(\d+) unitarios sobre ([0-9.]+) s(?::\s*(.*))?$"),
        regex::Regex::new(r"^([0-9.]+) s (de|supera) ([0-9.]+) s(?::\s*(.*))?$"),
        regex::Regex::new(r"^top \d+ tests por procesos \((\d+)\)(?::\s*(.*))?$"),
    );
    let (patron, pre_unitario, pre_globales, pre_procesos) = match compilados {
        (Ok(a), Ok(b), Ok(c), Ok(d)) => (a, b, c, d),
        _ => return Vec::new(),
    };
    let mut grupos: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for linea in lines {
        if let Some(cap) = patron.captures(linea.trim()) {
            grupos
                .entry(cap[1].to_string())
                .or_default()
                .push(cap[2].trim().to_string());
        }
    }
    let detalles = |cuerpos: Vec<String>| -> String {
        let mut vistos: Vec<&str> = Vec::new();
        for c in cuerpos.iter().map(String::as_str) {
            if !c.is_empty() && !vistos.contains(&c) {
                vistos.push(c);
            }
        }
        if vistos.is_empty() {
            String::new()
        } else {
            format!(": {}", vistos.join(", "))
        }
    };
    let mut salida = Vec::new();
    for (nombre, cuerpos) in &grupos {
        match nombre.as_str() {
            "unitario" => {
                let medidas: Vec<_> = cuerpos
                    .iter()
                    .filter_map(|c| pre_unitario.captures(c))
                    .collect();
                let total: i64 = medidas.iter().map(|m| m[1].parse().unwrap_or(0)).sum();
                let tope = medidas.first().map_or("0.5", |m| &m[2]);
                salida.push(format!(
                    "[presupuesto-unitario] {total} unitarios sobre {tope} s{}",
                    detalles(
                        medidas
                            .iter()
                            .map(|m| m.get(3).map_or("", |x| x.as_str()).to_string())
                            .collect()
                    )
                ));
            }
            "globales" => {
                let medidas: Vec<_> = cuerpos
                    .iter()
                    .filter_map(|c| pre_globales.captures(c))
                    .collect();
                let total: f64 = medidas.iter().map(|m| m[1].parse().unwrap_or(0.0)).sum();
                let tope = medidas
                    .iter()
                    .map(|m| m[3].parse::<f64>().unwrap_or(0.0))
                    .fold(0.0f64, f64::max);
                let verbo = if medidas.iter().any(|m| &m[2] == "supera") {
                    "supera"
                } else {
                    "de"
                };
                salida.push(format!(
                    "[presupuesto-globales] {total:.1} s {verbo} {tope:.1} s{}",
                    detalles(
                        medidas
                            .iter()
                            .map(|m| m.get(4).map_or("", |x| x.as_str()).to_string())
                            .collect()
                    )
                ));
            }
            "procesos" => {
                let medidas: Vec<_> = cuerpos
                    .iter()
                    .filter_map(|c| pre_procesos.captures(c))
                    .collect();
                let total: i64 = medidas.iter().map(|m| m[1].parse().unwrap_or(0)).sum();
                salida.push(format!(
                    "[presupuesto-procesos] top 10 tests por procesos ({total}){}",
                    detalles(
                        medidas
                            .iter()
                            .map(|m| m.get(2).map_or("", |x| x.as_str()).to_string())
                            .collect()
                    )
                ));
            }
            _ => salida.push(format!("[presupuesto-{nombre}] {}", cuerpos.join(" | "))),
        }
    }
    salida
}

// ---------------------------------------------------------------------------
// Selection (`afectados` / `reglas`): which test modules a change
// touches. Mirrors the deleted adapter: direct importers of changed
// modules, global locks, always-on modules, integration-marked tests
// reaching the binary on `crates/` diffs, and non-Python files by
// mention — failing closed to the full suite when nothing matches.
// ---------------------------------------------------------------------------

/// Top-level names imported by one Python source (line-based):
/// `import a.b`, `from a.b import c` and relative forms contribute
/// every dotted segment, like the deleted AST reader for the common
/// shapes. Import-looking lines inside string literals are out of
/// scope (the deleted reader was AST-exact there).
#[must_use]
pub fn imports_of(text: &str) -> BTreeSet<String> {
    let mut nombres = BTreeSet::new();
    for linea in text.lines() {
        let limpia = linea.trim();
        if let Some(resto) = limpia.strip_prefix("import ") {
            for parte in resto.split(',') {
                let nombre = parte.split_whitespace().next().unwrap_or("");
                for seg in nombre.split('.') {
                    if !seg.is_empty() {
                        nombres.insert(seg.to_string());
                    }
                }
            }
        } else if let Some(resto) = limpia.strip_prefix("from ") {
            let mut trozos = resto.splitn(2, " import ");
            let modulo = trozos.next().unwrap_or("").trim();
            let nivel = modulo.starts_with('.');
            let modulo_limpio = modulo.trim_start_matches('.');
            for seg in modulo_limpio.split('.') {
                if !seg.is_empty() {
                    nombres.insert(seg.to_string());
                }
            }
            if !nivel || modulo_limpio.is_empty() {
                if let Some(alias) = trozos.next() {
                    for parte in alias.trim_matches(|c| c == '(' || c == ')').split(',') {
                        let nombre = parte.split_whitespace().next().unwrap_or("");
                        let primero = nombre.split('.').next().unwrap_or("");
                        if !primero.is_empty() {
                            nombres.insert(primero.to_string());
                        }
                    }
                }
            }
        }
    }
    nombres
}

/// Dependencies of one module: imported top-level names plus the
/// stems of `.py` path literals. A module that composes a `.py` path
/// from `__file__` anchors everything (`*`), like the deleted reader.
#[must_use]
pub fn dependencies_of(text: &str) -> BTreeSet<String> {
    let mut deps = imports_of(text);
    let patron = match regex::Regex::new(r#"["']([\w./-]+\.py)["']"#) {
        Ok(p) => p,
        Err(_) => return deps,
    };
    let mut compone = false;
    for cap in patron.captures_iter(text) {
        let ruta = &cap[1];
        let tallo = ruta
            .rsplit('/')
            .next()
            .unwrap_or(ruta)
            .strip_suffix(".py")
            .unwrap_or(ruta);
        if !tallo.is_empty() {
            deps.insert(tallo.to_string());
        }
        let linea = text[..cap.get(0).map_or(0, |m| m.start())]
            .rfind('\n')
            .map_or(0, |i| i + 1);
        let fin = text[cap.get(0).map_or(0, |m| m.end())..]
            .find('\n')
            .map_or(text.len(), |i| cap.get(0).map_or(0, |m| m.end()) + i);
        let linea_texto = &text[linea..fin];
        if linea_texto.contains('+')
            || linea_texto.contains("join(")
            || linea_texto.trim_start().starts_with(['f', 'F'])
        {
            compone = true;
        }
    }
    if compone && text.contains("__file__") {
        deps.insert("*".to_string());
    }
    deps
}

/// Stems of modules declaring `CANDADO_GLOBAL = True`.
#[must_use]
pub fn global_lock_stems(blobs: &BTreeMap<String, String>) -> BTreeSet<String> {
    let patron = match regex::Regex::new(r"(?m)^CANDADO_GLOBAL\s*=\s*True\b") {
        Ok(p) => p,
        Err(_) => return BTreeSet::new(),
    };
    blobs
        .iter()
        .filter(|(_, texto)| patron.is_match(texto))
        .map(|(ruta, _)| stem_of(ruta).to_string())
        .collect()
}

fn stem_of(ruta: &str) -> &str {
    let base = ruta.rsplit('/').next().unwrap_or(ruta);
    base.strip_suffix(".py").unwrap_or(base)
}

fn parent_of(ruta: &str) -> &str {
    match ruta.rfind('/') {
        Some(i) => &ruta[..i],
        None => "",
    }
}

/// Dotted module name of a test path under `test_dir`.
#[must_use]
pub fn test_module_name(ruta: &str, test_dir: &str) -> String {
    let rel = if test_dir == "." || test_dir == "./" {
        ruta
    } else {
        let prefijo = format!("{}/", test_dir.trim_end_matches('/'));
        ruta.strip_prefix(&prefijo).unwrap_or(ruta)
    };
    rel.strip_suffix(".py").unwrap_or(rel).replace('/', ".")
}

fn mentions(text: &str, path: &str) -> bool {
    if text.contains(path) {
        return true;
    }
    let padre = parent_of(path);
    !padre.is_empty() && (text.contains(padre) || padre.split('/').all(|p| text.contains(p)))
}

fn reaches_binary(
    deps: &BTreeSet<String>,
    graph: &BTreeMap<String, BTreeSet<String>>,
    targets: &BTreeSet<String>,
) -> bool {
    let mut vistos: BTreeSet<String> = BTreeSet::new();
    let mut pila: Vec<String> = deps.iter().cloned().collect();
    while let Some(actual) = pila.pop() {
        if targets.contains(&actual) {
            return true;
        }
        if vistos.insert(actual.clone()) {
            if let Some(siguientes) = graph.get(&actual) {
                pila.extend(siguientes.iter().cloned());
            }
        }
    }
    false
}

/// Selection outcome: the modules to run, or the full suite with its
/// reason (fail closed, never scale up silently).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    Modules(Vec<String>),
    FullSuite(String),
}

/// Selection failure: a declared always-on route does not exist in
/// the tree (exit 2 in the deleted adapter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionError {
    MissingAlways(String),
}

impl std::fmt::Display for SelectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SelectionError::MissingAlways(ruta) => {
                write!(f, "gate_siempre: ruta inexistente {ruta}")
            }
        }
    }
}

impl std::error::Error for SelectionError {}

/// Select the test modules affected by `changed`, reading module
/// sources from `blobs` (path -> text at head) and the tree list
/// `tree_paths`. `binary_stems` names the bridge modules an
/// integration-marked test must reach for a `crates/` diff to select
/// it (empty for projects without a native binary).
pub fn select_affected(
    changed: &[String],
    tree_paths: &[String],
    blobs: &BTreeMap<String, String>,
    gate_always: &[String],
    test_dir: &str,
    binary_stems: &[&str],
) -> Result<Selection, SelectionError> {
    if let Some(falta) = gate_always
        .iter()
        .find(|r| !tree_paths.iter().any(|p| p == *r))
    {
        return Err(SelectionError::MissingAlways(falta.clone()));
    }
    let anchors: BTreeSet<String> = changed
        .iter()
        .filter(|c| c.ends_with(".py"))
        .map(|c| stem_of(c).to_string())
        .collect();
    let importa: BTreeMap<String, BTreeSet<String>> = blobs
        .iter()
        .map(|(ruta, texto)| (ruta.clone(), dependencies_of(texto)))
        .collect();
    // Unique stems only: shared stems used to merge unrelated graphs.
    let mut por_stem: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for ruta in importa.keys() {
        por_stem
            .entry(stem_of(ruta).to_string())
            .or_default()
            .push(ruta.clone());
    }
    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for ruta in importa.keys() {
        let tallo = stem_of(ruta);
        if por_stem.get(tallo).is_some_and(|r| r.len() == 1) {
            graph
                .entry(tallo.to_string())
                .or_default()
                .extend(importa[ruta].iter().cloned());
        }
    }
    let globales = global_lock_stems(blobs);
    let prefijo = if test_dir == "." || test_dir == "./" {
        String::new()
    } else {
        format!("{}/", test_dir.trim_end_matches('/'))
    };
    let es_test_bajo = |ruta: &str| -> bool {
        ruta.starts_with(&prefijo)
            && stem_of(ruta).starts_with("test")
            && ruta
                .rsplit('/')
                .next()
                .is_some_and(|n| n.starts_with("test"))
    };
    let nombre_de = |ruta: &str| -> String {
        if es_test_bajo(ruta) {
            test_module_name(ruta, test_dir)
        } else {
            stem_of(ruta).to_string()
        }
    };
    let mut alcanzados: BTreeSet<String> = anchors.clone();
    for (ruta, deps) in &importa {
        if deps.iter().any(|d| anchors.contains(d)) {
            alcanzados.insert(nombre_de(ruta));
        }
    }
    let tests: Vec<String> = blobs.keys().filter(|r| es_test_bajo(r)).cloned().collect();
    let nombres: BTreeMap<String, String> = tests
        .iter()
        .map(|r| (r.clone(), test_module_name(r, test_dir)))
        .collect();
    let mut elegidos: BTreeSet<String> = nombres
        .iter()
        .filter(|(_, nombre)| alcanzados.contains(*nombre))
        .map(|(_, nombre)| nombre.clone())
        .collect();
    // Direct importers only; the full suite runs at merge time.
    if changed.iter().any(|c| c.starts_with("crates/")) && !binary_stems.is_empty() {
        if let Ok(marca) = regex::Regex::new(r"(?m)^\s*@(?:integracion|salta_en_rapido)\b") {
            let objetivos: BTreeSet<String> =
                binary_stems.iter().map(|s| (*s).to_string()).collect();
            for ruta in &tests {
                let texto = &blobs[ruta];
                if marca.is_match(texto) && reaches_binary(&importa[ruta], &graph, &objetivos) {
                    elegidos.insert(nombres[ruta].clone());
                }
            }
        }
    }
    // Tests under subfolders seed by dotted name when directly changed.
    for ruta in &tests {
        if changed.iter().any(|c| c == ruta) {
            elegidos.insert(nombres[ruta].clone());
        }
    }
    // Non-Python files select tests mentioning the path or its
    // directory; an unmentioned file fails closed to the full suite.
    for cambiado in changed.iter().filter(|c| {
        !c.ends_with(".py")
            && !c.starts_with("crates/")
            && !c.ends_with(".md")
            && !c.starts_with("docs/")
            && !c.contains("/docs/")
    }) {
        let hits: Vec<&String> = tests
            .iter()
            .filter(|r| mentions(&blobs[*r], cambiado))
            .collect();
        if hits.is_empty() {
            return Ok(Selection::FullSuite(format!(
                "sin tests para {cambiado}: suite completa"
            )));
        }
        for ruta in hits {
            elegidos.insert(nombres[ruta].clone());
        }
    }
    let paquete = Path::new(test_dir.trim_end_matches('/'))
        .file_name()
        .map_or("", |n| n.to_str().unwrap_or(""));
    if !elegidos.is_empty() {
        for ruta in &tests {
            let deps = &importa[ruta];
            if (!paquete.is_empty() && deps.contains(paquete))
                || deps.contains("*")
                || globales.contains(stem_of(ruta))
            {
                elegidos.insert(nombres[ruta].clone());
            }
        }
    }
    // Always-on locks run even when the change touches no test.
    for ruta in gate_always {
        elegidos.insert(test_module_name(ruta, test_dir));
    }
    Ok(Selection::Modules(elegidos.into_iter().collect()))
}

/// `reglas`: the always-on modules only, dotted under `test_dir`,
/// sorted. An empty result means "no rules to run" (exit 0, no run).
#[must_use]
pub fn always_modules(gate_always: &[String], test_dir: &str) -> Vec<String> {
    let mut nombres: Vec<String> = gate_always
        .iter()
        .map(|r| test_module_name(r, test_dir))
        .collect();
    nombres.sort();
    nombres.dedup();
    nombres
}

/// Read the head tree through the git seam and select affected
/// modules. `FullSuite` when the tree cannot be listed (fail closed).
pub fn affected_with_git(
    git: &impl relay_git::arbol::Git,
    project: &Path,
    base: &str,
    head: &str,
    test_dir: &str,
    gate_always: &[String],
    binary_stems: &[&str],
) -> Result<Selection, Error> {
    let diff = git
        .correr(
            project,
            &["diff", "--name-only", "--no-renames", base, head],
        )
        .map_err(|e| Error::Payload(format!("git diff: {e}")))?;
    let changed: Vec<String> = diff
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    let listado = match git.correr(project, &["ls-tree", "-r", "--name-only", head]) {
        Ok(salida) => salida,
        Err(_) => {
            return Ok(Selection::FullSuite(
                "no se pudo listar el árbol al head".to_string(),
            ))
        }
    };
    let tree_paths: Vec<String> = listado
        .lines()
        .filter(|l| l.trim().ends_with(".py"))
        .map(str::to_string)
        .collect();
    let mut blobs: BTreeMap<String, String> = BTreeMap::new();
    for ruta in &tree_paths {
        if let Ok(texto) = git.correr(project, &["show", &format!("{head}:{ruta}")]) {
            blobs.insert(ruta.clone(), texto);
        }
    }
    select_affected(
        &changed,
        &tree_paths,
        &blobs,
        gate_always,
        test_dir,
        binary_stems,
    )
    .map_err(|e| Error::Payload(e.to_string()))
}

fn module_target(test_dir: &str, module: &str) -> String {
    let mut ruta = PathBuf::from(test_dir);
    for parte in module.split('.') {
        ruta.push(parte);
    }
    format!("{}.py", ruta.display())
}

/// `afectados`: select by git diff, then run the chosen modules (or
/// the full discovery when selection fails closed). A declared
/// always-on route missing from the tree is exit 2.
pub fn run_affected(
    opts: &RunOptions,
    base: &str,
    head: &str,
    test_dir: &str,
    binary_stems: &[&str],
) -> Result<RunOutcome, Error> {
    let siempre = project_always(&opts.project_root);
    let seleccion = affected_with_git(
        &relay_git::arbol::GitCli,
        &opts.project_root,
        base,
        head,
        test_dir,
        &siempre,
        binary_stems,
    )?;
    let mut salida = String::new();
    match seleccion {
        Selection::FullSuite(motivo) => {
            salida.push_str(&format!("[afectados] {motivo}\n"));
            let mut corrida = opts.clone();
            corrida.targets = vec![
                "discover".to_string(),
                "-s".to_string(),
                test_dir.to_string(),
            ];
            corrida.workers = AUTO_WORKERS.to_string();
            let mut outcome = run_unittest(&corrida)?;
            outcome.output = salida + &outcome.output;
            Ok(outcome)
        }
        Selection::Modules(modulos) => {
            salida.push_str(&format!("[afectados] {}\n", modulos.join(" ")));
            let mut corrida = opts.clone();
            corrida.targets = modulos.iter().map(|m| module_target(test_dir, m)).collect();
            corrida.workers = AUTO_WORKERS.to_string();
            let mut outcome = run_unittest(&corrida)?;
            outcome.output = salida + &outcome.output;
            Ok(outcome)
        }
    }
}

/// `reglas`: run only the always-on modules. Exit 2 when a declared
/// route is not a file; exit 0 with no run when none are declared.
pub fn run_always(opts: &RunOptions, test_dir: &str) -> Result<RunOutcome, Error> {
    let siempre = project_always(&opts.project_root);
    if let Some(falta) = siempre
        .iter()
        .find(|r| !opts.project_root.join(r).is_file())
    {
        return Ok(RunOutcome {
            code: 2,
            output: format!("gate_siempre: ruta inexistente {falta}\n"),
            cases: 0,
            failures: 0,
            errors: 0,
        });
    }
    let modulos = always_modules(&siempre, test_dir);
    let salida = if modulos.is_empty() {
        "[reglas] sin reglas\n".to_string()
    } else {
        format!("[reglas] {}\n", modulos.join(" "))
    };
    if modulos.is_empty() {
        return Ok(RunOutcome {
            code: 0,
            output: salida,
            cases: 0,
            failures: 0,
            errors: 0,
        });
    }
    let mut corrida = opts.clone();
    corrida.targets = modulos.iter().map(|m| module_target(test_dir, m)).collect();
    let mut outcome = run_unittest(&corrida)?;
    outcome.output = salida + &outcome.output;
    Ok(outcome)
}

/// `rojo`: run the given tests on the base tree with the declared
/// JUnit. Exit 2 when the project declares no JUnit.
pub fn run_rojo(opts: &RunOptions, targets: &[String]) -> Result<RunOutcome, Error> {
    let mut corrida = opts.clone();
    corrida.targets = targets.to_vec();
    corrida.workers = "1".to_string();
    corrida.extra_env.insert(
        "PYTHONPATH".to_string(),
        opts.project_root.display().to_string(),
    );
    run_unittest(&corrida)
}
