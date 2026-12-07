//! Opening a PM integration line: its worktree on `pm/<name>`, the cycle's
//! marker and the `.lineas/<name>.json` record.
//!
//! Port of `worktree.lines.open_line` (RUST-66 tramo 3e). The caller binds
//! the project and fetches origin/main outside the launch lock
//! (GATE-FUERA-CANDADO); everything else runs here under that lock.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use relay_avisos::identidad::{Registro, REGISTRO_SESIONES};
use relay_git::{Git, GitCli};
use serde_json::{json, Map, Value};

use crate::lineas::{registro_activo, ruta, GitCliLinea};
use crate::lineas_descarte::candado_lanzar;
use crate::lineas_sync::gitdir;

const MARKER: &str = "scrum-dev.json";

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn escribir(ruta: &Path, datos: &Value, bonito: bool) -> Result<(), String> {
    let mut cuerpo = if bonito {
        serde_json::to_string_pretty(datos)
    } else {
        serde_json::to_string(datos)
    }
    .map_err(|e| e.to_string())?;
    if bonito {
        cuerpo.push('\n');
    }
    let tmp = PathBuf::from(format!("{}.tmp", ruta.display()));
    std::fs::write(&tmp, cuerpo).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, ruta).map_err(|e| e.to_string())
}

/// Where a line's worktree lives: `<parent>/.scrum-worktrees/<repo>/linea-<name>`.
#[must_use]
pub fn directorio(project: &Path, nombre: &str) -> PathBuf {
    let repo = project
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    project
        .parent()
        .unwrap_or(project)
        .join(".scrum-worktrees")
        .join(repo)
        .join(format!("linea-{nombre}"))
}

/// Opens line `nombre` for `pm` on `project` from `base` (`{linea, nueva: true}`),
/// or returns the active record when it is already this PM's (`nueva: false`). `alta` is the command that
/// registers the PM's session, quoted in the refusal when it has none.
pub fn abrir(
    root: &Path,
    nombre: &str,
    pm: &str,
    project: &str,
    base: &str,
    alta: &str,
) -> Result<Value, String> {
    let _candado = candado_lanzar(root)?;
    let path = ruta(root, nombre)?;
    if path.is_file() {
        let actual: Value = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))?;
        if registro_activo(&actual, &GitCliLinea) {
            if texto(&actual, "pm") != pm || texto(&actual, "project") != project {
                return Err(format!(
                    "la línea {nombre} ya es de {}",
                    texto(&actual, "pm")
                ));
            }
            return Ok(json!({"linea": actual, "nueva": false}));
        }
    }
    // 2026-11-18: a PM without a registered session is stopped with the
    // command that creates it, at the moment it is needed.
    let registro = Registro::leer(root).map_err(|e| e.to_string())?;
    if registro.entrada(pm).is_none() {
        return Err(format!(
            "{pm} no tiene sesión registrada en {}. Créala tú, no se le pide al dueño: {alta}",
            root.join(REGISTRO_SESIONES).display()
        ));
    }
    let proyecto = Path::new(project);
    let directory = directorio(proyecto, nombre);
    let branch = format!("pm/{nombre}");
    if directory.exists() {
        return Err(format!("ya existe {}", directory.display()));
    }
    if GitCli
        .correr(
            proyecto,
            &[
                "rev-parse",
                "-q",
                "--verify",
                &format!("refs/heads/{branch}"),
            ],
        )
        .is_ok()
    {
        return Err(format!(
            "la rama {branch} ya existe; ciérrala con cerrar --linea o elige otro nombre"
        ));
    }
    if let Some(padre) = directory.parent() {
        std::fs::create_dir_all(padre).map_err(|e| e.to_string())?;
    }
    let dir = directory.to_string_lossy().to_string();
    for args in [
        vec!["worktree", "add", "-b", &branch, &dir, base],
        vec![
            "worktree",
            "lock",
            "--reason",
            "línea abierta pendiente de su PR",
            &dir,
        ],
    ] {
        GitCli.correr(proyecto, &args).map_err(|e| e.to_string())?;
    }
    let raiz = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let gestion = raiz.parent().unwrap_or(&raiz).to_string_lossy().to_string();
    let mut datos = Map::new();
    for (k, v) in [
        ("id", format!("linea-{nombre}")),
        ("project", project.to_string()),
        ("branch", branch),
        ("base", base.to_string()),
        ("gestion", gestion),
        ("directory", dir),
        ("linea", nombre.to_string()),
        ("pm", pm.to_string()),
    ] {
        datos.insert(k.to_string(), json!(v));
    }
    let datos = Value::Object(datos);
    let gd = gitdir(&directory).ok_or("el worktree de la línea no tiene gitdir")?;
    escribir(&gd.join(MARKER), &datos, true)?;
    if let Some(padre) = path.parent() {
        std::fs::create_dir_all(padre).map_err(|e| e.to_string())?;
    }
    escribir(&path, &datos, false)?;
    Ok(json!({"linea": datos, "nueva": true}))
}
