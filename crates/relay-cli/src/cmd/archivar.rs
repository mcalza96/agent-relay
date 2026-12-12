//! `relay archivar` (RUST-70-STATUS, RUST-72-ARCHIVO): native archive.
//!
//! `archivar REPO [--dry-run] [--tableros]` moves what is done out of the
//! files agents read every turn (mailboxes, STATUS, focus directives).
//! Nothing is committed; the caller commits. `--dry-run` lists without
//! writing.

use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};

fn uso() -> i32 {
    eprintln!("uso: relay archivar REPO [--dry-run] [--tableros]");
    2
}

/// Now for age checks: `RELAY_AHORA` (tests) or the wall clock.
fn ahora_epoch() -> f64 {
    if let Some(fijo) = Sistema.var("RELAY_AHORA_EPOCH") {
        if let Ok(e) = fijo.trim().parse::<f64>() {
            return e;
        }
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn parse_fecha(s: &str) -> Option<f64> {
    // `AAAA-MM-DD HH:MM +ZZZZ` → epoch, best effort.
    let t = s.trim();
    if t.len() < 16 {
        return None;
    }
    let (fecha, resto) = (t.get(..10)?, t.get(11..)?);
    let (y, m, d) = (
        fecha.get(..4)?.parse::<i64>().ok()?,
        fecha.get(5..7)?.parse::<i64>().ok()?,
        fecha.get(8..10)?.parse::<i64>().ok()?,
    );
    let (hh, mm) = (
        resto.get(..2)?.parse::<i64>().ok()?,
        resto.get(3..5)?.parse::<i64>().ok()?,
    );
    let dias = relay_core::entorno::dias_desde_civil(y, m, d);
    let zona: i64 = resto.get(6..11).and_then(|z| z.parse().ok()).unwrap_or(0);
    let zona_s = (zona / 100) * 3600 + (zona % 100) * 60;
    Some((dias * 86400 + hh * 3600 + mm * 60 - zona_s) as f64)
}

/// `mailboxes`: rows already read, not the newest, older than 48 h.
///
/// Since FUENTE-UNICA-S3 the rows come from the `mensaje.*` facts and the
/// move goes through `Mailbox::archive` (facts + view regeneration); no
/// mailbox file is opened here.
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
            let Some(t) = parse_fecha(&sello) else {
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
    let ahora = ahora_epoch();
    let mut hechos = Vec::new();
    hechos.extend(buzones(&gestion, ahora, seco));
    hechos.extend(super::archivar_piernas::podar_registros(
        &gestion, ahora, seco,
    ));
    if tableros {
        hechos.extend(super::archivar_tableros::estados(&repo, &gestion, seco));
        hechos.extend(super::archivar_tableros::directivas(&gestion, seco));
    }
    // FUENTE-UNICA-R4: the receipt prune (`poda_recibos`) is cut with the
    // projector write cut; the log and durations legs remain.
    hechos.extend(super::archivar_cola::lanzar_log(&gestion, ahora, seco));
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
