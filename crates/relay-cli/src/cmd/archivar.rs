//! `relay archivar`: native archive.
//!
//! `archivar REPO [--dry-run] [--tableros]` moves what is done out of the
//! files agents read every turn (STATUS, focus directives). Mailboxes are
//! no longer archived: read messages are retired by the engine slow pass
//! (`relay_log::retiro`).
//! Nothing is committed; the caller commits. `--dry-run` lists without
//! writing.

use std::path::PathBuf;

fn uso() -> i32 {
    eprintln!("uso: relay archivar REPO [--dry-run] [--tableros]");
    2
}

/// `statuses`: `closed` rows beyond the newest 5 move to `STATUS-archivo.md`.
pub fn run(args: &[String]) -> i32 {
    if args.is_empty() || args[0].starts_with('-') {
        return uso();
    }
    let repo = PathBuf::from(&args[0]);
    let seco = args.iter().any(|a| a == "--dry-run");
    let tableros = args.iter().any(|a| a == "--tableros");
    for a in &args[1..] {
        if a != "--dry-run" && a != "--tableros" {
            return uso();
        }
    }
    let gestion = relay_config::gestion_hasta(&repo);
    let ahora = relay_core::entorno::epoch_now_fijo();
    let mut hechos = Vec::new();
    hechos.extend(super::archivar_piernas::podar_registros(
        &gestion, ahora, seco,
    ));
    if tableros {
        hechos.extend(super::archivar_tableros::estados(&repo, &gestion, seco));
        hechos.extend(super::archivar_tableros::directivas(&gestion, seco));
    }
    hechos.extend(super::archivar_cola::duraciones(&gestion, seco));
    println!(
        "{}",
        if hechos.is_empty() {
            "nada que archivar".to_string()
        } else {
            hechos.join("\n")
        }
    );
    0
}
