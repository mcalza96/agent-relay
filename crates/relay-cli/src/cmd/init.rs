//! `relay init <gestion>`: create a management directory from nothing.
//!
//! Native and idempotent. It makes `inbox/`, the event store
//! (`inbox/.relay/eventos.db`, schema included) and the mailbox of every role
//! declared in `proyecto.toml` (plus the PO and technical ones). When the
//! management already exists it touches nothing and says so.

use std::path::Path;

const USO: &str = "uso: relay init <gestion>";

/// Mailbox names to create: every declared role mailbox, PO and technical included.
fn buzones(config: &relay_config::ProyectoConfig) -> Vec<String> {
    let roles = config.roles_vigentes();
    let mut nombres: Vec<String> = ["po", "tecnica"]
        .iter()
        .filter_map(|r| relay_config::roles::buzon_de_rol(&roles, r).map(str::to_string))
        .collect();
    nombres.extend(roles.values().filter_map(|e| e.buzon.clone()));
    nombres.sort();
    nombres.dedup();
    nombres
}

pub fn ejecutar(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return crate::salida::uso(USO);
    }
    let Some(destino) = args.iter().find(|a| !a.starts_with('-')) else {
        return crate::salida::uso(USO);
    };
    let gestion = Path::new(destino);
    let inbox = gestion.join("inbox");
    let db = relay_log::ruta_db(&inbox);
    // Una sola lectura de la config: los buzones y el aviso de
    // AVISO-SIN-GATE-ENTREGA salen de ella. El aviso va a stderr y no
    // cambia el código de salida.
    let config =
        relay_config::leer(gestion).unwrap_or_else(|_| relay_config::ProyectoConfig::vacia());
    let nombres = buzones(&config);
    let aviso = relay_config::aviso_sin_gate_entrega(&config);
    if db.exists() {
        if let Some(aviso) = &aviso {
            eprintln!("{aviso}");
        }
        println!(
            "relay init: {} already initialised; nothing touched",
            gestion.display()
        );
        return 0;
    }
    if let Err(e) = std::fs::create_dir_all(inbox.join(".relay")) {
        return crate::salida::falla(
            "relay init",
            &format!("cannot create {}: {e}", inbox.display()),
        );
    }
    if let Err(e) = relay_log::conectar(&db) {
        return crate::salida::falla("relay init", &format!("cannot create the event store: {e}"));
    }
    for nombre in &nombres {
        let dir = inbox.join(nombre);
        if dir.exists() {
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(dir.join(".relay")) {
            return crate::salida::falla(
                "relay init",
                &format!("cannot create mailbox {nombre}: {e}"),
            );
        }
    }
    if let Some(aviso) = &aviso {
        eprintln!("{aviso}");
    }
    println!(
        "relay init: created {} (event store + mailboxes: {})",
        gestion.display(),
        nombres.join(", ")
    );
    0
}

pub fn run(args: &[String]) -> i32 {
    ejecutar(args)
}
