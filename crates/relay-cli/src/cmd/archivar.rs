//! `relay archivar`: native archive.
//!
//! `archivar REPO [--dry-run] [--tableros]` moves what is done out of the
//! files agents read every turn (mailboxes, STATUS, focus directives).
//! Nothing is committed; the caller commits. `--dry-run` lists without
//! writing.

use std::path::{Path, PathBuf};

fn uso() -> i32 {
    eprintln!("uso: relay archivar REPO [--dry-run] [--tableros]");
    2
}

/// `mailboxes`: rows already read, not the newest, older than 48 h.
///
/// Rows come from the `mensaje.*` facts and the move goes through
/// `Mailbox::archive` (facts + view regeneration); no mailbox file is
/// opened here.
fn buzones(gestion: &Path, ahora: f64, seco: bool) -> Vec<String> {
    let root = gestion.join("inbox");
    let mut nombres = relay_notify::mailbox::mailboxes(&root).unwrap_or_default();
    nombres.sort();
    let mut hechos = Vec::new();
    for nombre in nombres {
        let Ok(mb) = relay_notify::mailbox::Mailbox::new(&root, &nombre) else {
            continue;
        };
        let mensajes = mb.messages().unwrap_or_default();
        let tope = mensajes
            .iter()
            .filter_map(|m| m.id.strip_prefix("M-").and_then(|n| n.parse::<u64>().ok()))
            .max()
            .unwrap_or(0);
        let mut retiradas: Vec<(String, String)> = Vec::new(); // (id, mes)
        for m in &mensajes {
            if m.unread() {
                continue;
            }
            let n: u64 =
                m.id.strip_prefix("M-")
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
            if n == tope {
                continue;
            }
            let sello = if m.read.trim().is_empty() {
                m.sent.clone()
            } else {
                m.read.clone()
            };
            let Some(t) = relay_core::tiempo::parsear_estampa(&sello) else {
                continue;
            };
            if (ahora - t) / 3600.0 <= 48.0 {
                continue;
            }
            retiradas.push((
                m.id.clone(),
                m.sent.get(..7).unwrap_or("1970-01").to_string(),
            ));
        }
        if retiradas.is_empty() {
            continue;
        }
        let total = retiradas.len();
        if !seco {
            let _ = mb.archive(&retiradas);
        }
        hechos.push(format!("{nombre}: {total} filas leídas a inbox/archivo/"));
    }
    hechos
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
    hechos.extend(buzones(&gestion, ahora, seco));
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
