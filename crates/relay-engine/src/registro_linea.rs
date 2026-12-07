//! LINEA-SOLO-CODIGO (RUST-66 B): ports `register._exigir_linea_solo_codigo`.
//! A line's PR carries only `integrar`, `sincronizar` and `revertir`
//! commits on its first-parent history; main's commits enter by the second
//! parent and `Reintegra` counts as integrating.

use crate::registro_git::ancestro;
use relay_git::arbol::Git;
use serde_json::Value;
use std::path::Path;

const ADMITIDOS: [&str; 4] = ["Integra ", "Reintegra ", "Sincroniza ", "Revierte integra "];

fn campo<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The line record `root/.lineas/<name>.json` (`records.line`).
pub fn linea(root: &Path, name: &str) -> Result<Value, String> {
    let ruta = root.join(".lineas").join(format!("{name}.json"));
    let texto = std::fs::read_to_string(&ruta).map_err(|_| {
        format!("la línea {name} no existe; ábrela con dev_worktree.py linea abrir")
    })?;
    serde_json::from_str(&texto).map_err(|e| format!("{}: {e}", ruta.display()))
}

/// Rejects a line whose first-parent history has a direct commit.
pub fn exigir_solo_codigo(root: &Path, name: &str, git: &dyn Git) -> Result<(), String> {
    let ln = linea(root, name)?;
    let project = Path::new(campo(&ln, "project"));
    let rama = campo(&ln, "branch");
    let base = campo(&ln, "base");
    let head = git
        .correr(project, &["rev-parse", &format!("refs/heads/{rama}")])
        .map_err(|e| e.to_string())?;
    let head = head.trim();
    if head == base {
        return Ok(());
    }
    let repite = format!("`relay registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`");
    if !ancestro(git, project, base, head)? {
        return Err(format!(
            "la línea {name} no desciende de su base {}: ábrela de nuevo e integra solo con \
             `relay integrar` y `relay linea sincronizar`, y repite {repite}",
            base.get(..12).unwrap_or(base)
        ));
    }
    let log = git
        .correr(
            project,
            &[
                "log",
                "--first-parent",
                "--format=%H %s",
                &format!("{base}..{head}"),
            ],
        )
        .map_err(|e| e.to_string())?;
    for fila in log.lines() {
        let (sha, asunto) = fila.split_once(' ').unwrap_or((fila, ""));
        if ADMITIDOS.iter().any(|p| asunto.starts_with(p)) {
            continue;
        }
        return Err(format!(
            "la línea {name} trae un commit directo {} («{asunto}»): solo se admite \
             `Integra ... en {rama}`, `Sincroniza {rama} con main ...` o `Revierte integra ...`. \
             Descarta la línea con `relay linea descartar {} --linea {name} --motivo \"<motivo>\"`, \
             vuelve a abrirla e integra solo con `relay integrar` y `relay linea sincronizar`, \
             y repite {repite}",
            sha.get(..12).unwrap_or(sha),
            root.display()
        ));
    }
    Ok(())
}
