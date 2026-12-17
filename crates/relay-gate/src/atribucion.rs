//! Who a merge red belongs to (RUST-66 B): ports `tests_del_detalle`,
//! `selectores`, `_clave`, `atribuir_rojo` and `_rojos_en` from
//! `scripts/gate/runner.py`. Only the named tests (at most three) run on the
//! base, with the declared `rojo` template in the gate's clean tree; the
//! suite never runs. Fail-closed: anything unclear is `no-concluyente`.

use crate::tree::{self, Disco, Setup, State};
use relay_git::arbol::Git;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// The three verdicts of an attribution.
pub const MAIN_ROJO: &str = "main-rojo";
pub const PR_ROJO: &str = "pr-rojo";
pub const NO_CONCLUYENTE: &str = "no-concluyente";

/// The tests a red notice names, at most three, as dotted selectors.
#[must_use]
pub fn tests_del_detalle(detalle: &str) -> Vec<String> {
    let lista = detalle.split_once("tests fallidos:").map_or("", |(_, r)| r);
    lista
        .split(',')
        .map(|n| n.trim().replace(" > ", "."))
        .filter(|n| !n.is_empty())
        .take(3)
        .collect()
}

/// JUnit names → test files the `rojo` template can run.
///
/// The JUnit `classname` (up to the first ` > `) already names the file in
/// reporters that write paths there (vitest, pytest, go test): when it
/// looks like a path (contains `/`) it is used as-is, dots and all, so
/// `tests/capas.test.ts` never becomes `tests/capas/test/ts.ts`. Only when
/// it does not look like a path does the dotted-module heuristic below run:
/// the module of the name under the directory of the declared glob, with
/// the glob's extension.
#[must_use]
pub fn selectores(tests_glob: &str, tests: &[String]) -> Vec<String> {
    let raiz = tests_glob.split(',').next().unwrap_or("").trim();
    let ruta = std::path::Path::new(raiz);
    let dir = ruta
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = ruta
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    tests
        .iter()
        .map(|t| {
            let t = t.trim();
            let classname = t.split(" > ").next().unwrap_or(t).trim();
            if classname.contains('/') {
                return classname.to_string();
            }
            let partes: Vec<&str> = t.split('.').collect();
            let fin = partes
                .iter()
                .position(|p| p.chars().next().is_some_and(char::is_uppercase))
                .unwrap_or(partes.len());
            let modulo = partes[..fin].join("/");
            if modulo.is_empty() {
                t.to_string()
            } else {
                format!("{dir}/{modulo}{extension}")
            }
        })
        .collect()
}

/// Identity of a test across runs: `modulo.Clase.test`, no package, no subtest.
#[must_use]
pub fn clave(test: &str) -> String {
    let nombre = test.trim().replace(" > ", ".");
    let nombre = match nombre.find(" (") {
        Some(i) if nombre.ends_with(')') => nombre[..i].trim_end().to_string(),
        _ => nombre,
    };
    let partes: Vec<&str> = nombre.split('.').collect();
    partes[partes.len().saturating_sub(3)..].join(".")
}

fn citar(t: &str) -> String {
    if !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
    {
        t.to_string()
    } else {
        format!("'{}'", t.replace('\'', "'\\''"))
    }
}

/// What an attribution needs from the project contract and the gate.
#[derive(Debug, Clone)]
pub struct Pedido {
    pub project: PathBuf,
    pub gestion: PathBuf,
    pub tool: PathBuf,
    pub base: String,
    pub tests: Vec<String>,
    /// `rojo = "<cmd> {tests}"`.
    pub rojo: Option<String>,
    pub tests_glob: String,
    pub junit: Vec<String>,
    pub state: State,
    pub timeout_s: f64,
    /// Free-disk measurement and floor of the runs this attribution makes.
    pub disco: Disco,
}

/// `(veredicto, detalle)`: `main-rojo` with the tests red on the base,
/// `pr-rojo` when they pass there, `no-concluyente` with the reason.
pub fn atribuir_rojo(p: &Pedido, git: &dyn Git) -> (String, String) {
    let seleccion: Vec<String> = p
        .tests
        .iter()
        .take(3)
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if seleccion.is_empty() {
        return (NO_CONCLUYENTE.into(), "sin tests en el aviso".into());
    }
    match rojos_en(p, &seleccion, git) {
        Err(motivo) => (NO_CONCLUYENTE.into(), motivo),
        Ok(rojos) if rojos.is_empty() => (PR_ROJO.into(), String::new()),
        Ok(rojos) => (
            MAIN_ROJO.into(),
            rojos.into_iter().take(3).collect::<Vec<_>>().join(", "),
        ),
    }
}

/// Run the named tests alone on `tree`: the subset still red there.
///
/// The same bounded run attribution uses over the base; the caller picks
/// the tree (the base for attribution, the tested tree for the
/// environment check). Exit codes outside 0..=1 (like a timeout kill) and
/// runs without results stay inconclusive: only a clean pass clears a test.
pub fn repeat_on(
    p: &Pedido,
    selection: &[String],
    tree: &str,
    git: &dyn Git,
) -> Result<BTreeSet<String>, String> {
    let Some(template) = p.rojo.as_deref().filter(|c| c.contains("{tests}")) else {
        return Err("sin comando rojo declarado".into());
    };
    let filtros = selectores(&p.tests_glob, selection);
    // Fail-closed before burning install + build: a literal candidate (no
    // glob metacharacters) that exists nowhere under the project would only
    // earn the runner's mute `No test files found`. Glob-shaped candidates
    // (`**` from the declared glob) cannot be checked literally, so they
    // run as today.
    let concretos: Vec<&String> = filtros
        .iter()
        .filter(|s| !s.contains(['*', '?', '[']))
        .collect();
    if !concretos.is_empty() && concretos.iter().all(|s| !p.project.join(s).is_file()) {
        return Err(format!("sin archivo para el filtro: {}", filtros.join(" ")));
    }
    let rutas: Vec<String> = filtros.iter().map(|s| citar(s)).collect();
    let setup = Setup {
        project: p.project.clone(),
        gestion: p.gestion.clone(),
        tool: p.tool.clone(),
        tip: tree.to_string(),
        phases: vec![template.replace("{tests}", &rutas.join(" "))],
        junit: p.junit.clone(),
        known_failures: None,
        extra: BTreeMap::new(),
        overlay: None,
        state: p.state.clone(),
        timeout_s: p.timeout_s,
        test_max_s: f64::INFINITY,
        failures_max: f64::INFINITY,
        clean_junit: true,
        disco: p.disco,
    };
    let ran = tree::run(&setup, git, true).map_err(|e| {
        e.to_string()
            .lines()
            .next()
            .unwrap_or("error del gate")
            .to_string()
    })?;
    let codigo = ran.run.code;
    let Some(resumen) = ran.summary.filter(|r| r.tests > 0) else {
        return Err("la corrida no dejó resultados".into());
    };
    let nombres: BTreeSet<String> = resumen.nombres.iter().map(|n| clave(n)).collect();
    let pedidos: BTreeSet<String> = selection.iter().map(|t| clave(t)).collect();
    if (resumen.errores > 0 && pedidos.is_disjoint(&nombres)) || !(0..=1).contains(&codigo) {
        return Err(format!("el runner de atribución falló (código {codigo})"));
    }
    if resumen.fallidos > 0 || resumen.errores > 0 {
        return Ok(if nombres.is_empty() { pedidos } else { nombres });
    }
    if codigo == 0 {
        Ok(BTreeSet::new())
    } else {
        Err(format!("código {codigo} sin fallos declarados"))
    }
}

/// Reds that also fail on the base, over the base (attribution entry).
pub(crate) fn rojos_en(
    p: &Pedido,
    seleccion: &[String],
    git: &dyn Git,
) -> Result<BTreeSet<String>, String> {
    let base = p.base.clone();
    repeat_on(p, seleccion, &base, git)
}
