//! `{seleccion}` in a delivery phase: the units the diff touches plus every
//! unit that depends on them (`[seleccion]` in `proyecto.toml`).
//!
//! The project declares the units directory, how a unit names its
//! dependencies (`grafo`) and the selector text; the core only reads the
//! tree at the tested head and the diff `GATE_BASE..GATE_HEAD`. Anything
//! unclear selects every unit (fail-closed): a missing base, an unreadable
//! manifest, an unknown `grafo`, a name that is not a plain identifier or,
//! with `grafo = "cargo"`, a changed file that shapes the workspace build.

use relay_config::proyecto::{ProyectoConfig, SeleccionCfg};
use relay_git::arbol::Git;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The placeholder a `gate_entrega` phase writes where the selectors go.
pub const MARCA: &str = "{seleccion}";

/// Prefix of the row motive of a delivery whose `{seleccion}` phase was
/// skipped for a broad selection: its row's tests are not the PR's
/// selection, so nothing downstream may attribute a red with them.
pub const AMPLIA: &str = "seleccion-amplia";

/// What the diff reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Alcance {
    /// Every unit: `todas` runs and the tree tests are not repeated.
    Todas,
    /// These units, by name, never empty.
    Unidades(BTreeSet<String>),
}

/// `steps` with `{seleccion}` expanded over `GATE_BASE..GATE_HEAD` of
/// `env`. Steps without the mark pass unchanged; a mark without
/// `[seleccion]` is a configuration error.
pub fn expandir_pasos(
    steps: Vec<String>,
    config: &ProyectoConfig,
    git: &dyn Git,
    project: &Path,
    env: &BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    if !steps.iter().any(|s| s.contains(MARCA)) {
        return Ok(steps);
    }
    let cfg = config
        .seleccion
        .as_ref()
        .ok_or_else(|| format!("gate_entrega usa {MARCA} sin [seleccion] en proyecto.toml"))?;
    let alcance = match (env.get("GATE_BASE"), env.get("GATE_HEAD")) {
        (Some(base), Some(head)) => alcance(cfg, git, project, base, head),
        _ => Alcance::Todas,
    };
    Ok(aplicar(steps, config, cfg, &alcance))
}

/// [`expandir_pasos`] for the delivery gate: with `[seleccion] amplia` and a
/// measured selection that reaches the threshold of the head's units
/// (`Alcance::Todas` included), the `{seleccion}` phases are dropped and the
/// motive names `N de M unidades`; the full suite decides at merge. Without
/// a readable measure it runs as today, and without `amplia` it always runs.
pub fn expandir_entrega(
    steps: Vec<String>,
    config: &ProyectoConfig,
    git: &dyn Git,
    project: &Path,
    env: &BTreeMap<String, String>,
) -> Result<(Vec<String>, Option<String>), String> {
    if !steps.iter().any(|s| s.contains(MARCA)) {
        return Ok((steps, None));
    }
    let cfg = config
        .seleccion
        .as_ref()
        .ok_or_else(|| format!("gate_entrega usa {MARCA} sin [seleccion] en proyecto.toml"))?;
    let medida = match (env.get("GATE_BASE"), env.get("GATE_HEAD")) {
        (Some(base), Some(head)) => calcular(cfg, git, project, base, Some(head)),
        _ => None,
    };
    if let Some(m) = medida.as_ref().filter(|m| amplia(cfg.amplia, m)) {
        let pasos = steps.into_iter().filter(|s| !s.contains(MARCA)).collect();
        return Ok((pasos, Some(m.motivo())));
    }
    let alcance = medida.map_or(Alcance::Todas, |m| m.alcance);
    Ok((aplicar(steps, config, cfg, &alcance), None))
}

/// Whether `medida` reaches the declared `amplia` threshold. Absent
/// threshold or an unmeasured tree never counts as broad.
fn amplia(umbral: Option<f64>, medida: &Medida) -> bool {
    let Some(umbral) = umbral else {
        return false;
    };
    medida.total > 0 && medida.unidades as f64 / medida.total as f64 >= umbral
}

/// The steps for `alcance`: the mark replaced; with `Todas`, the tree-test
/// phases dropped (the whole run already holds them).
#[must_use]
pub fn aplicar(
    steps: Vec<String>,
    config: &ProyectoConfig,
    cfg: &SeleccionCfg,
    alcance: &Alcance,
) -> Vec<String> {
    let texto = match alcance {
        Alcance::Todas => cfg.todas.clone(),
        Alcance::Unidades(us) => us
            .iter()
            .map(|u| cfg.por_unidad.replace("{unidad}", u))
            .collect::<Vec<_>>()
            .join(" "),
    };
    let arbol = crate::delivery::tests_arbol_phases(config);
    steps
        .into_iter()
        .filter(|s| !(*alcance == Alcance::Todas && arbol.contains(s)))
        .map(|s| s.replace(MARCA, &texto))
        .collect()
}

/// The units `base..head` reaches under `cfg`.
pub fn alcance(
    cfg: &SeleccionCfg,
    git: &dyn Git,
    project: &Path,
    base: &str,
    head: &str,
) -> Alcance {
    calcular(cfg, git, project, base, Some(head)).map_or(Alcance::Todas, |m| m.alcance)
}

/// [`alcance`] for the uncommitted worktree: the diff is `base..working tree`
/// (edits not yet committed count), while units and manifests read at `HEAD`,
/// the last commit. Same measurement, one implementation.
pub fn alcance_de_trabajo(
    cfg: &SeleccionCfg,
    git: &dyn Git,
    project: &Path,
    base: &str,
) -> Alcance {
    calcular(cfg, git, project, base, None).map_or(Alcance::Todas, |m| m.alcance)
}

/// A measured selection and the two counts the `amplia` threshold reads.
struct Medida {
    alcance: Alcance,
    /// Units the selection reaches.
    unidades: usize,
    /// Units the head has.
    total: usize,
}

impl Medida {
    fn motivo(&self) -> String {
        format!("{AMPLIA}: {} de {} unidades", self.unidades, self.total)
    }
}

fn calcular(
    cfg: &SeleccionCfg,
    git: &dyn Git,
    project: &Path,
    base: &str,
    head: Option<&str>,
) -> Option<Medida> {
    let dir = cfg.unidades.trim_end_matches('/');
    let prefijo = format!("{dir}/");
    let mut rango = vec!["diff", "--name-only", "--no-renames", base];
    rango.extend(head);
    rango.push("--");
    let cambios = git.correr(project, &rango).ok()?;
    // Unmeasured, not a broad `Medida`: `amplia` would skip the phase.
    if cfg.grafo == "cargo" && cambios.lines().any(shapes_cargo_workspace) {
        return None;
    }
    // Units and manifests read at the last commit even when the diff is
    // the working tree: a unit added by an uncommitted file is not a unit yet.
    let arbol = head.unwrap_or("HEAD");
    let tocados: BTreeSet<String> = cambios
        .lines()
        .filter_map(|l| l.strip_prefix(&prefijo)?.split_once('/').map(|(u, _)| u))
        .map(str::to_string)
        .collect();
    let listado = git
        .correr(project, &["ls-tree", "-d", "--name-only", arbol, &prefijo])
        .ok()?;
    let carpetas: Vec<String> = listado
        .lines()
        .filter_map(|l| l.strip_prefix(&prefijo))
        .map(str::to_string)
        .collect();
    // Units the head still has; a removed one has no tests left to run.
    let tocados: BTreeSet<String> = tocados
        .into_iter()
        .filter(|u| carpetas.contains(u))
        .collect();
    if tocados.is_empty() || carpetas.is_empty() {
        return None;
    }
    let (nombres, grafo) = match cfg.grafo.as_str() {
        "cargo" => grafo_cargo(git, project, arbol, dir, &carpetas)?,
        "ninguno" => (
            carpetas.iter().map(|c| (c.clone(), c.clone())).collect(),
            BTreeMap::new(),
        ),
        _ => return None,
    };
    let semilla: BTreeSet<String> = tocados
        .iter()
        .map(|c| nombres.get(c).cloned())
        .collect::<Option<_>>()?;
    let todas: BTreeSet<&String> = nombres.values().collect();
    let alcanzadas = dependientes(&grafo, semilla);
    let total = todas.len();
    if alcanzadas.len() >= todas.len() || !alcanzadas.iter().all(|u| es_nombre(u)) {
        return Some(Medida {
            alcance: Alcance::Todas,
            unidades: total,
            total,
        });
    }
    Some(Medida {
        unidades: alcanzadas.len(),
        alcance: Alcance::Unidades(alcanzadas),
        total,
    })
}

/// `semilla` plus every unit that depends on one of them, transitively.
/// `grafo` maps a unit to the units it depends on.
#[must_use]
pub fn dependientes(
    grafo: &BTreeMap<String, BTreeSet<String>>,
    semilla: BTreeSet<String>,
) -> BTreeSet<String> {
    let mut out = semilla;
    loop {
        let nuevas: Vec<String> = grafo
            .iter()
            .filter(|(u, deps)| !out.contains(*u) && deps.iter().any(|d| out.contains(d)))
            .map(|(u, _)| u.clone())
            .collect();
        if nuevas.is_empty() {
            return out;
        }
        out.extend(nuevas);
    }
}

/// Whether `path` (from the repository root) shapes the build, the lints or
/// the test run of every crate of a Cargo workspace.
fn shapes_cargo_workspace(path: &str) -> bool {
    matches!(
        path,
        "Cargo.toml" | "Cargo.lock" | "clippy.toml" | ".clippy.toml"
    ) || ["rust-toolchain", ".cargo/", ".config/"]
        .iter()
        .any(|p| path.starts_with(p))
}

/// Folder → package name, and package → workspace packages it depends on
/// (normal, dev, build and target-specific), from each `Cargo.toml` at
/// `head`. `None` when a manifest does not read or parse.
#[allow(clippy::type_complexity)]
fn grafo_cargo(
    git: &dyn Git,
    project: &Path,
    head: &str,
    dir: &str,
    carpetas: &[String],
) -> Option<(BTreeMap<String, String>, BTreeMap<String, BTreeSet<String>>)> {
    let mut nombres = BTreeMap::new();
    let mut crudas: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for c in carpetas {
        let ruta = format!("{head}:{dir}/{c}/Cargo.toml");
        let Ok(texto) = git.correr(project, &["show", &ruta]) else {
            // A folder without a manifest is not a unit.
            continue;
        };
        let m: toml::Value = toml::from_str(&texto).ok()?;
        let nombre = m.get("package")?.get("name")?.as_str()?.to_string();
        crudas.insert(nombre.clone(), deps_de(&m));
        nombres.insert(c.clone(), nombre);
    }
    let paquetes: BTreeSet<String> = nombres.values().cloned().collect();
    let grafo = crudas
        .into_iter()
        .map(|(u, ds)| (u, ds.intersection(&paquetes).cloned().collect()))
        .collect();
    Some((nombres, grafo))
}

/// Package names of every dependency table of a manifest (a renamed entry
/// counts by its `package`).
fn deps_de(m: &toml::Value) -> BTreeSet<String> {
    const TABLAS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];
    let mut tablas: Vec<&toml::Value> = TABLAS.iter().filter_map(|t| m.get(*t)).collect();
    if let Some(targets) = m.get("target").and_then(toml::Value::as_table) {
        for t in targets.values() {
            tablas.extend(TABLAS.iter().filter_map(|k| t.get(*k)));
        }
    }
    tablas
        .into_iter()
        .filter_map(toml::Value::as_table)
        .flat_map(|t| {
            t.iter().map(|(k, v)| {
                v.get("package")
                    .and_then(toml::Value::as_str)
                    .unwrap_or(k)
                    .to_string()
            })
        })
        .collect()
}

/// A name safe to put in a shell command as is.
fn es_nombre(u: &str) -> bool {
    !u.is_empty()
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn g(pares: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
        pares
            .iter()
            .map(|(u, ds)| (u.to_string(), ds.iter().map(|d| d.to_string()).collect()))
            .collect()
    }

    fn set(xs: &[&str]) -> BTreeSet<String> {
        xs.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn dependientes_sigue_la_cadena_inversa() {
        let grafo = g(&[
            ("core", &[]),
            ("log", &["core"]),
            ("engine", &["log"]),
            ("cli", &["engine"]),
            ("hoja", &["core"]),
        ]);
        assert_eq!(
            dependientes(&grafo, set(&["log"])),
            set(&["log", "engine", "cli"])
        );
        assert_eq!(dependientes(&grafo, set(&["cli"])), set(&["cli"]));
    }

    fn cfg() -> SeleccionCfg {
        SeleccionCfg {
            unidades: "crates".into(),
            grafo: "cargo".into(),
            por_unidad: "-p {unidad}".into(),
            todas: "--workspace".into(),
            amplia: None,
        }
    }

    fn med(alcance: Alcance, unidades: usize, total: usize) -> Medida {
        Medida {
            alcance,
            unidades,
            total,
        }
    }

    #[test]
    fn amplia_solo_cuenta_desde_el_umbral_declarado() {
        let nueve = med(Alcance::Todas, 9, 10);
        assert!(amplia(Some(0.8), &nueve));
        assert!(amplia(Some(0.9), &nueve));
        assert!(!amplia(Some(0.95), &nueve));
        assert!(!amplia(None, &nueve), "sin amplia no cambia nada");
        let dos = med(Alcance::Unidades(set(&["a", "b"])), 2, 10);
        assert!(!amplia(Some(0.8), &dos));
        let todas = med(Alcance::Todas, 10, 10);
        assert!(amplia(Some(0.8), &todas), "Alcance::Todas entra");
        assert_eq!(todas.motivo(), "seleccion-amplia: 10 de 10 unidades");
    }

    #[test]
    fn todas_no_repite_los_tests_de_arbol() {
        let config = ProyectoConfig {
            tests_arbol: vec!["-p a --test t".into()],
            ..ProyectoConfig::default()
        };
        let arbol = crate::delivery::tests_arbol_phases(&config);
        let steps = vec![arbol[0].clone(), "nextest {seleccion}".to_string()];
        assert_eq!(
            aplicar(steps.clone(), &config, &cfg(), &Alcance::Todas),
            vec!["nextest --workspace".to_string()]
        );
        assert_eq!(
            aplicar(steps, &config, &cfg(), &Alcance::Unidades(set(&["a", "b"]))),
            vec![arbol[0].clone(), "nextest -p a -p b".to_string()]
        );
    }

    #[test]
    fn deps_de_lee_todas_las_tablas_y_el_renombre() {
        let m: toml::Value = toml::from_str(
            "[package]\nname='x'\n[dependencies]\na={path='../a'}\n[dev-dependencies]\nb='1'\n[target.'cfg(unix)'.dependencies]\nc={path='../c'}\n[build-dependencies]\nalias={package='d', path='../d'}\n",
        )
        .unwrap();
        assert_eq!(deps_de(&m), set(&["a", "b", "c", "d"]));
    }

    #[test]
    fn un_nombre_con_shell_no_pasa() {
        assert!(es_nombre("relay-core_2"));
        assert!(!es_nombre("x;rm"));
        assert!(!es_nombre(""));
    }
}
