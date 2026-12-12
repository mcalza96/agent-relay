//! `relay sesiones` (RUST-55): the session registry, natively.
//!
//! Direct verbs read the projection (`show`) or normalize it (`migrate`).
#![forbid(unsafe_code)]

use relay_harness::sesiones::{self, LegacyRow};
use serde_json::Value;
use std::path::Path;

/// Own harness for the inbox: `[roles.dev]` of its gestion, fail-closed.
pub(crate) fn propio(root: &Path) -> Result<String, String> {
    let gestion = root
        .parent()
        .ok_or_else(|| "sin gestión sobre el buzón".to_string())?;
    let config =
        relay_config::leer(gestion).map_err(|e| format!("sin harness propio declarado ({e})"))?;
    relay_config::roles::harness(&config.roles_vigentes(), "dev")
        .map(str::to_string)
        .ok_or_else(|| "default dev harness not declared in the project config".to_string())
}

fn stem_harness(nombre: &str) -> Option<String> {
    if !nombre.starts_with('.') || !nombre.ends_with("-sessions.json") {
        return None;
    }
    let stem = nombre[1..nombre.len() - "-sessions.json".len()].to_string();
    sesiones::valid_harness(&stem).then_some(stem)
}

/// Legacy rows plus the paths to delete, mirroring `_entradas_legado`.
fn legacy_rows(root: &Path, own: &str) -> (Vec<LegacyRow>, Vec<String>) {
    let mut rows = Vec::new();
    let mut delete = Vec::new();
    let Ok(entradas) = std::fs::read_dir(root) else {
        return (rows, delete);
    };
    for entrada in entradas.flatten() {
        let nombre = entrada.file_name().to_string_lossy().into_owned();
        let Some(stem) = stem_harness(&nombre) else {
            continue;
        };
        if nombre == sesiones::REGISTRY {
            continue;
        }
        let camino = entrada.path();
        delete.push(camino.to_string_lossy().into_owned());
        let harness = if stem == "pm" { own.to_string() } else { stem };
        let Ok(texto) = std::fs::read_to_string(&camino) else {
            continue;
        };
        let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&texto) else {
            continue;
        };
        let Ok(mtime) = entrada.metadata().and_then(|m| m.modified()).map(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
        }) else {
            continue;
        };
        let Ok(mtime_ms) = mtime else { continue };
        for (buzon, entrada) in &mapa {
            if buzon.is_empty() {
                continue;
            }
            let plano = relay_avisos::identidad::plain(buzon);
            match entrada {
                Value::String(sid) if !sid.is_empty() => rows.push(LegacyRow {
                    plain: plano,
                    harness: harness.clone(),
                    sid: sid.clone(),
                    mtime_ms,
                }),
                Value::Object(ficha)
                    if !sesiones::truthy(ficha.get("creating"))
                        && ficha
                            .get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty()) =>
                {
                    rows.push(LegacyRow {
                        plain: plano,
                        harness: harness.clone(),
                        sid: ficha["id"].as_str().unwrap_or("").to_string(),
                        mtime_ms,
                    });
                }
                _ => {}
            }
        }
    }
    (rows, delete)
}

fn show(root: &Path) -> i32 {
    match sesiones::load(root) {
        Ok(records) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&records).unwrap_or_else(|_| "{}".to_string())
            );
            0
        }
        Err(e) => {
            eprintln!("relay sesiones show: {e}");
            1
        }
    }
}

fn migrate(root: &Path) -> i32 {
    let own = match propio(root) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("relay sesiones migrate: {e}");
            return 1;
        }
    };
    let (rows, delete) = legacy_rows(root, &own);
    let mut records = match sesiones::load(root) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("relay sesiones migrate: {e}");
            return 1;
        }
    };
    if sesiones::merge_legacy(&mut records, &own, &rows) || !delete.is_empty() {
        if let Err(e) = sesiones::save(root, &records) {
            eprintln!("relay sesiones migrate: {e}");
            return 1;
        }
        for path in &delete {
            std::fs::remove_file(path).ok();
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&records).unwrap_or_else(|_| "{}".to_string())
    );
    0
}

pub fn run(args: &[String]) -> i32 {
    let mut resto: Vec<&str> = args.iter().map(String::as_str).collect();
    resto.retain(|a| *a != "--json");
    match resto.as_slice() {
        ["show", root] | [root] => show(Path::new(root)),
        ["migrate", root] => migrate(Path::new(root)),
        _ => {
            eprintln!("uso: relay sesiones <show|migrate> <inbox> [--json]");
            2
        }
    }
}
