//! The git side of the D-41 gate (RUST-66 B): ports `close._exigir_capacidades_harness`,
//! `register._cambia_matriz_harness`, `state.es_de_adapter` and
//! `receipt_contract.fuente_puerto`. The pure comparison is
//! `relay_rules::capacidades`. The adapter mark is
//! `adapters/<name>/adapter.toml` ([`relay_dist::entradas::adapter_mark`]);
//! the port is the frozen native source
//! (`relay_rules::capacidades::FUENTE_NATIVA`): RUST-94 deleted
//! `scripts/harness.py`, so a base before the cut still reads it from git
//! while the head falls back to the frozen text (D-41 over old ranges keeps
//! working; past the cut there is no port diff to check).

use relay_dist::entradas::ADAPTER_MARK;
use relay_git::arbol::Git;
use std::collections::BTreeMap;
use std::path::Path;

const ADAPTERS: &str = "adapters";
const PUERTO: &str = "harness.py";

/// The port (`scripts/harness.py`) or one adapter mark
/// (`adapters/<name>/adapter.toml`).
pub fn es_de_adapter(ruta: &str) -> bool {
    let r = ruta.replace('\\', "/");
    if r == format!("scripts/{PUERTO}") {
        return true;
    }
    let partes: Vec<&str> = r.split('/').collect();
    partes.len() == 3 && partes[0] == ADAPTERS && !partes[1].is_empty() && partes[2] == ADAPTER_MARK
}

/// Whether `base...head` touches the port or an adapter (the D-41 matrix runs).
pub fn cambia_matriz(
    git: &dyn Git,
    project: &Path,
    base: &str,
    head: &str,
) -> Result<bool, String> {
    let diff = git
        .correr(
            project,
            &["diff", "--name-only", &format!("{base}...{head}")],
        )
        .map_err(|e| e.to_string())?;
    Ok(diff.lines().any(es_de_adapter))
}

/// The port body at `ref`: the package wins, then the flat file, then the
/// frozen native source (RUST-94 deleted `scripts/harness.py`: a head past
/// the cut reads the same constants the file carried).
fn fuente_puerto(git: &dyn Git, project: &Path, r: &str) -> Option<String> {
    ["harness/__init__.py", PUERTO]
        .iter()
        .find_map(|ruta| {
            git.correr(project, &["show", &format!("{r}:scripts/{ruta}")])
                .ok()
        })
        .or_else(|| Some(relay_rules::capacidades::FUENTE_NATIVA.to_string()))
}

fn fuentes(git: &dyn Git, project: &Path, r: &str) -> Result<BTreeMap<String, String>, String> {
    let rutas = git
        .correr(project, &["ls-tree", "-r", "--name-only", r, ADAPTERS])
        .map_err(|e| e.to_string())?;
    let mut m = BTreeMap::new();
    for ruta in rutas
        .lines()
        .filter(|l| l.ends_with(&format!("/{ADAPTER_MARK}")))
    {
        let Some(nombre) = ruta.split('/').nth(1) else {
            continue;
        };
        let texto = git
            .correr(project, &["show", &format!("{r}:{ruta}")])
            .map_err(|e| e.to_string())?;
        m.insert(nombre.to_string(), texto);
    }
    Ok(m)
}

/// D-41 over what the PR brings: every capability added or modified stays
/// complete. A repo without a port, or a base before the gate existed
/// (owner, 2026-11-22), has nothing to check.
pub fn exigir_capacidades_harness(
    git: &dyn Git,
    project: &Path,
    base: &str,
    head: &str,
) -> Result<(), String> {
    let Some(mb) = relay_git::base_de_trabajo(git, project, base, head) else {
        return Ok(());
    };
    let mb = mb.as_str();
    let (Some(base_source), Some(head_source)) = (
        fuente_puerto(git, project, mb),
        fuente_puerto(git, project, head),
    ) else {
        return Ok(());
    };
    if !base_source.contains("exigir_capacidades_nuevas")
        || (!base_source.contains("TICKET_F2") && head_source.contains("TICKET_F2"))
    {
        return Ok(());
    }
    let diff = git
        .correr(
            project,
            &["diff", "-M", "--name-status", mb, head, "--", ADAPTERS],
        )
        .map_err(|e| e.to_string())?;
    let renombres: BTreeMap<String, String> = diff
        .lines()
        .filter(|l| l.starts_with('R'))
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            let (u, v) = (c.get(1)?.split('/').nth(1)?, c.get(2)?.split('/').nth(1)?);
            Some((v.to_string(), u.to_string()))
        })
        .collect();
    relay_rules::capacidades::exigir_capacidades_nuevas(
        &base_source,
        &head_source,
        &fuentes(git, project, head)?,
        &fuentes(git, project, mb)?,
        &renombres,
    )
}
