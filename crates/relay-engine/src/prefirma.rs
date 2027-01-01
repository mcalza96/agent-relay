//! The git side of the PR presign (RUST-66 B). The three checks themselves
//! are `relay_rules::presign::chequear`; the deleted assertions are read by
//! `relay_gate::borrados`, the reader the merge uses.

use crate::merge_previo::previa_fusion;
use relay_gate::borrados::{self, Lectura, MAIN};
use relay_git::arbol::Git;
use relay_rules::presign::{self, Entrada, Salida};
use std::path::Path;

/// Nothing to measure (no repo, no head yet): passes with no details.
fn vacio() -> Salida {
    Salida {
        ok: true,
        detalles: Vec::new(),
        devoluciones: Vec::new(),
        avisos: Vec::new(),
    }
}

/// The project's test globs (`receipt_contract.tests_glob`).
pub fn globs_de(project: &Path) -> String {
    relay_config::proyecto::leer(project)
        .ok()
        .and_then(|c| c.tests_glob)
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string())
}

/// What the locks are measured against, as the merge does: `origin/main`,
/// or `respaldo` in a repo without that ref. A git failure is never "no ref".
fn main_de(git: &dyn Git, project: &Path, respaldo: &str) -> Result<String, String> {
    let main = git
        .correr(project, &["for-each-ref", "--format=%(objectname)", MAIN])
        .map_err(|e| e.to_string())?;
    let main = if main.is_empty() { respaldo } else { &main };
    if main.is_empty() {
        return Err("no origin/main and no recorded base to compare with".to_string());
    }
    Ok(main.to_string())
}

/// The three presign checks against today's main: the merge of `head` onto
/// it, and the assertions its net work deletes or changes. `base` is only the
/// fallback of a repo without `origin/main`: it is an ancestor of `head`, so a
/// merge onto it never conflicts and would hide a clash until registration.
/// `Err` is "not verified": git could not answer. It is never a pass, nor a
/// finding against the PR.
pub fn chequear(git: &dyn Git, project: &Path, base: &str, head: &str) -> Result<Salida, String> {
    if !project.join(".git").exists() {
        return Ok(vacio());
    }
    let main = main_de(git, project, base)?;
    medir(git, project, &main, head)
}

fn medir(git: &dyn Git, project: &Path, main: &str, head: &str) -> Result<Salida, String> {
    let globs = globs_de(project);
    let Lectura {
        diff,
        hallados,
        funciones: _,
    } = borrados::leer(git, project, main, head, &globs)?;
    let (_, conflictos) = previa_fusion(git, project, main, head)?;
    let archivos = relay_rules::diff::parse_diff(&diff);
    let entrada = Entrada {
        es_test: archivos
            .keys()
            .map(|r| (r.clone(), relay_rules::red::es_test(r, &globs)))
            .collect(),
        conflictos,
        borrados_resumen: relay_gate::candados::resumen(
            &hallados,
            relay_gate::candados::ARCHIVOS_EN_RESUMEN,
        ),
        borrados: hallados
            .into_iter()
            .map(|h| (h.referencia, h.ruta, h.linea))
            .collect(),
        archivos,
    };
    Ok(presign::chequear(&entrada))
}

fn campo<'a>(v: &'a serde_json::Value, k: &str) -> Option<&'a str> {
    v.get(k)
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
}

/// What the PR does to main (`origin/main`, else the receipt base) over the
/// registered head. Without a real repo or a head there is nothing to
/// measure and it passes empty; `Err` is "not verified", as in [`chequear`].
pub fn prefirma_de_pr(
    git: &dyn Git,
    entry: &serde_json::Value,
    data: &serde_json::Value,
) -> Result<Salida, String> {
    let project = campo(entry, "project").or_else(|| campo(data, "project"));
    let head = campo(data, "pr_head").or_else(|| campo(data, "commit"));
    let (Some(project), Some(head)) = (project.map(Path::new), head) else {
        return Ok(vacio());
    };
    if !project.join(".git").exists() {
        return Ok(vacio());
    }
    let base = campo(data, "base").or_else(|| campo(entry, "base"));
    let main = main_de(git, project, base.unwrap_or_default())?;
    medir(git, project, &main, head)
}

/// The assertions the net work of `head` deletes, as the merge reads them
/// ([`borrados::leer`]). `Err` is a git failure: the caller must not approve.
pub fn borrados_de_pr(
    git: &dyn Git,
    project: &Path,
    base_recibo: &str,
    head: &str,
) -> Result<Vec<relay_gate::candados::Hallazgo>, String> {
    lectura_de_pr(git, project, base_recibo, head).map(|l| l.hallados)
}

/// The whole net-work reading of `head` (diff, deleted assertions and
/// deleted functions) in one git pass. `Err` is a git failure: the caller
/// must not approve.
pub fn lectura_de_pr(
    git: &dyn Git,
    project: &Path,
    base_recibo: &str,
    head: &str,
) -> Result<Lectura, String> {
    let main = main_de(git, project, base_recibo)?;
    borrados::leer(git, project, &main, head, &globs_de(project))
}
