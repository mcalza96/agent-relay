//! `relay orca`: the Orca surface (ORCA-ADAPTER).
//!
//! `vistas <inbox>` opens one Orca tab per session registered in
//! `.pm-sessions.json`, running the view command the harness adapter
//! declares (`comando_vista`, e.g. `opencode -s {sesion}`). Idempotent by
//! tab title: a second run opens nothing new. Orca only shows the session;
//! the wake path never goes through here.

use crate::args::flag;
use relay_harness::orca::Orca;
use relay_harness::sesiones;
use relay_harness::superficie::{Hospedar, Superficie};
use std::path::{Path, PathBuf};

const USO: &str = "usage: relay orca vistas INBOX [--cwd DIR]";

/// Harness a legacy plain-string registry entry belongs to (the entry only
/// carries the id; opencode is the default port).
const HARNESS_LEGADO: &str = "opencode";

/// The view command `adapters/<harness>/adapter.toml` declares, if any.
fn comando_vista(adapters: &Path, harness: &str) -> Option<String> {
    let texto = std::fs::read_to_string(adapters.join(harness).join("adapter.toml")).ok()?;
    let tabla: toml::Table = texto.parse().ok()?;
    tabla
        .get("comando_vista")
        .and_then(toml::Value::as_str)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
}

/// `(harness, sesion)` of one registry entry; `creating` entries have no id.
fn vista_de_registro(entry: &serde_json::Value) -> Option<(String, String)> {
    if sesiones::truthy(entry.get("creating")) {
        return None;
    }
    let id = sesiones::entry_id(entry)?.to_string();
    let harness = entry
        .get("harness")
        .and_then(serde_json::Value::as_str)
        .filter(|h| !h.is_empty())
        .unwrap_or(HARNESS_LEGADO)
        .to_string();
    Some((harness, id))
}

pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("vistas") => vistas(&args[1..]),
        _ => {
            eprintln!("{USO}");
            2
        }
    }
}

fn vistas(args: &[String]) -> i32 {
    let Some(inbox) = args.first().filter(|a| !a.starts_with("--")) else {
        eprintln!("{USO}");
        return 2;
    };
    let inbox: PathBuf = match relay_core::inbox::require_inbox_arg(Some(inbox), USO) {
        Ok(r) => r,
        Err(texto) => return crate::salida::uso(&texto),
    };
    let cwd = flag(args, "--cwd")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let Some(orca) = Orca::del_entorno() else {
        eprintln!("orca no está en PATH: instala Orca o corre sin superficie");
        return 1;
    };
    let registros = match sesiones::load(&inbox) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{inbox:?}: {e}", inbox = inbox.display());
            return 1;
        }
    };
    let adapters =
        relay_engine::firmante::dir_adapters(&relay_engine::lanzador::comprobar::skill());
    let mut abiertas = 0;
    for (buzon, entry) in &registros {
        let Some((harness, sesion)) = vista_de_registro(entry) else {
            continue;
        };
        let Some(plantilla) = comando_vista(&adapters, &harness) else {
            eprintln!("[aviso] {harness} no declara comando_vista: sin vista para {buzon}");
            continue;
        };
        let comando = plantilla.replace("{sesion}", &sesion);
        let titulo = format!("vista {buzon}");
        match orca.abrir(&Hospedar {
            directorio: &cwd,
            titulo: &titulo,
            comando: &comando,
        }) {
            Ok(true) => {
                abiertas += 1;
                println!("abierta {titulo}: {comando}");
            }
            Ok(false) => println!("ya abierta {titulo}"),
            Err(e) => eprintln!("[aviso] {titulo}: {e}"),
        }
    }
    if registros.is_empty() {
        println!("{}: sin sesiones registradas", inbox.display());
    } else if abiertas == 0 {
        println!("sin vistas nuevas");
    }
    0
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn la_vista_sale_del_adapter_y_se_llena_con_la_sesion() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("opencode");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("adapter.toml"),
            "variables_sesion = []\ncomando_vista = \"opencode -s {sesion}\"\n",
        )
        .unwrap();
        assert_eq!(
            comando_vista(tmp.path(), "opencode"),
            Some("opencode -s {sesion}".to_string())
        );
        assert_eq!(comando_vista(tmp.path(), "claude"), None);
    }

    #[test]
    fn la_entrada_legada_es_de_opencode_y_las_creando_no_tienen_vista() {
        let legada = serde_json::json!("ses_123");
        assert_eq!(
            vista_de_registro(&legada),
            Some((HARNESS_LEGADO.to_string(), "ses_123".to_string()))
        );
        let con_harness = serde_json::json!({"harness": "claude", "id": "abc"});
        assert_eq!(
            vista_de_registro(&con_harness),
            Some(("claude".to_string(), "abc".to_string()))
        );
        let creando = serde_json::json!({"harness": "opencode", "creating": true});
        assert_eq!(vista_de_registro(&creando), None);
    }
}
