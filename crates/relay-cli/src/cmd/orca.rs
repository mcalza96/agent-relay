//! `relay orca vistas <inbox>` (ORCA-ADAPTER): one visible Orca tab per
//! registered PM session, so the owner can watch a PM work.
//!
//! The wake does not change: agent-relay keeps waking each PM through its
//! harness. This command only opens, idempotently by title (`PM <buzon>`),
//! a tab running the view command the PM's harness adapter declares
//! (`vista = […]` in `adapters/<harness>/adapter.toml`, `{sesion}` filled
//! with the registered id) in the app's main checkout. A harness that
//! declares no view is skipped. The surface itself comes from the port
//! (`relay_harness::fabrica::superficie_con`).

use relay_harness::superficie::{asegurar_vista, comando_vista, Superficie};
use std::path::Path;

const USO: &str = "uso: relay orca vistas <inbox>\n  \
    Opens one Orca tab per mailbox in <inbox>/.pm-sessions.json whose harness \
    declares a view command (`vista` in its adapter.toml), titled `PM <buzon>`, \
    in the app's main checkout. Idempotent: a live tab with that title is kept.";

pub fn run(args: &[String]) -> i32 {
    match (args.first().map(String::as_str), args.get(1)) {
        (Some("vistas"), Some(inbox)) if !inbox.starts_with('-') => {
            let Some(orca) = relay_harness::fabrica::superficie_con("orca") else {
                return crate::salida::falla("relay orca", "surface not registered");
            };
            vistas(
                orca.as_ref(),
                Path::new(inbox),
                &relay_core::fs::skill_dir(),
            )
        }
        _ => crate::salida::uso(USO),
    }
}

/// Ensures the view tabs of every registered session of `inbox` on `s`,
/// with the view commands the adapters under `skill` declare.
fn vistas(s: &dyn Superficie, inbox: &Path, skill: &Path) -> i32 {
    if !s.disponible() {
        return crate::salida::falla(
            "relay orca vistas",
            &format!("{} is not available (is the app running?)", s.nombre()),
        );
    }
    let registro = match relay_harness::sesiones::load(inbox) {
        Ok(r) => r,
        Err(e) => return crate::salida::falla("relay orca vistas", &e.to_string()),
    };
    let adapters =
        relay_engine_base::firmante::adapters(&relay_engine_base::firmante::dir_adapters(skill));
    let gestion = relay_config::gestion_de(inbox);
    let checkout = crate::despertar::repo_principal_gestion(&gestion);
    let mut codigo = 0;
    for (buzon, fila) in &registro {
        let sesion = fila
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let harness = match fila.get("harness").and_then(serde_json::Value::as_str) {
            None | Some("") => crate::despertar::HARNESS_OPENCODE,
            Some(h) => h,
        };
        let titulo = format!("PM {buzon}");
        let comando = adapters
            .iter()
            .find(|a| a.nombre == harness)
            .and_then(|a| comando_vista(&a.vista, sesion));
        let (Some(comando), false) = (comando, sesion.is_empty()) else {
            println!("{titulo}: skipped ({harness} declares no view or no session)");
            continue;
        };
        match asegurar_vista(s, &checkout, &titulo, &comando) {
            Ok(true) => println!("{titulo}: opened"),
            Ok(false) => println!("{titulo}: already open"),
            Err(e) => {
                eprintln!("{titulo}: {e}");
                codigo = 1;
            }
        }
    }
    codigo
}
