//! Tree checks of `registrar-pr` (RUST-66 B, owner 2026-12-07: «frontera y
//! freno como checks»). The project declares them in `checks_registro`; the
//! binary runs them in a clean tree of the head, like the gate runs its
//! phases, but as a dev run: no slot is held and no gate priority is
//! exported, so a check that neither compiles nor tests never waits on a
//! held slot. A red one stops the registration with its own words.

use relay_gate::tree::{run, Disco, Setup};
use relay_git::arbol::Git;
use std::collections::BTreeMap;
use std::path::Path;

/// What the checks see besides the tree.
#[derive(Debug, Clone)]
pub struct Contexto<'a> {
    pub base: &'a str,
    pub head: &'a str,
    pub inbox: &'a Path,
    pub candados_ok: Option<&'a str>,
    pub estado_ok: Option<&'a str>,
    /// Free-disk measurement and floor of the tree run: the queue passes
    /// [`Disco::Maquina`]; tests inject, so no test reads the host disk.
    pub disco: Disco,
}

/// Last non-empty lines of a red check: the rejection quotes the check.
fn cola(salida: &str, n: usize) -> String {
    let lineas: Vec<&str> = salida
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with("[fase-roja]"))
        .collect();
    lineas[lineas.len().saturating_sub(n)..].join(" · ")
}

/// The checks the head itself declares. They run in the head's tree, so
/// the head's list is the one that names its files: a PR that ports a
/// check (and deletes the module main's list calls) is judged by its own
/// port. `None` when the head declares no list: main's stands. A PR that
/// edits the list shows it in its diff, which the PO signs.
fn del_head(project: &Path, git: &dyn Git, head: &str) -> Option<Vec<String>> {
    let texto = git
        .correr(
            project,
            &["show", &format!("{head}:.agent-relay/proyecto.toml")],
        )
        .ok()?;
    let valor: toml::Value = toml::from_str(&texto).ok()?;
    let lista = valor
        .get("checks_registro")
        .or_else(|| valor.get("project").and_then(|t| t.get("checks_registro")))?;
    lista
        .as_array()?
        .iter()
        .map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// Runs the declared checks over `c.head`; `Ok(())` when none is declared
/// or all are green, `Err(motivo)` naming the red check otherwise.
pub fn exigir(project: &Path, git: &dyn Git, c: &Contexto<'_>) -> Result<(), String> {
    let checks = match del_head(project, git, c.head) {
        Some(checks) => checks,
        None => relay_config::proyecto::leer(project)
            .map(|cfg| cfg.checks_registro)
            .unwrap_or_default(),
    };
    if checks.is_empty() {
        return Ok(());
    }
    let extra: BTreeMap<String, String> = [
        ("GATE_BASE", c.base),
        ("GATE_HEAD", c.head),
        ("RELAY_INBOX", &c.inbox.display().to_string()),
        ("RELAY_CANDADOS_OK", c.candados_ok.unwrap_or("")),
        ("RELAY_ESTADO_OK", c.estado_ok.unwrap_or("")),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let setup = Setup {
        project: project.to_path_buf(),
        gestion: relay_config::gestion_declarada(project),
        tool: project.to_path_buf(),
        tip: c.head.to_string(),
        phases: checks.clone(),
        extra,
        timeout_s: 600.0,
        disco: c.disco,
        ..Setup::default()
    };
    let corrida = run(&setup, git, false).map_err(|e| format!("checks: no corrió ({e})"))?;
    if corrida.run.code == 0 {
        return Ok(());
    }
    // Phases stop at the first red: the last timed one is the red check.
    let rojo = checks
        .get(corrida.run.timings.len().saturating_sub(1))
        .map_or("?", String::as_str);
    let nombre = rojo
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    Err(if corrida.run.timed_out {
        format!("check `{nombre}` sin veredicto: pasó el tope de 600 s")
    } else {
        format!("check `{nombre}` en rojo: {}", cola(&corrida.run.output, 6))
    })
}
