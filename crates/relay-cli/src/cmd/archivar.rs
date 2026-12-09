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
    let (y, m) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m - 3) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let dias = era * 146097 + doe - 719468;
    let zona: i64 = resto.get(6..11).and_then(|z| z.parse().ok()).unwrap_or(0);
    let zona_s = (zona / 100) * 3600 + (zona % 100) * 60;
    Some((dias * 86400 + hh * 3600 + mm * 60 - zona_s) as f64)
}

/// Gestion of a repo path: the dir itself when it carries `inbox/`, else the
/// current dir (like `gestion.raiz_gestion` for fixtures).
fn gestion_de(repo: &Path) -> PathBuf {
    if repo.join("inbox").is_dir() {
        return repo.to_path_buf();
    }
    // Climb to a dir with `inbox/` (gestion layout).
    let mut base: Option<&Path> = Some(repo);
    while let Some(dir) = base {
        if dir.join("inbox").is_dir() {
            return dir.to_path_buf();
        }
        base = dir.parent();
    }
    repo.to_path_buf()
}

/// `mailboxes`: rows already read, not the newest, older than 48 h.
fn buzones(gestion: &Path, ahora: f64, seco: bool) -> Vec<String> {
    let root = gestion.join("inbox");
    let Ok(rd) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut nombres: Vec<String> = Vec::new();
    for e in rd.filter_map(|e| e.ok()) {
        let nombre = e.file_name().to_string_lossy().into_owned();
        if nombre.ends_with(".md")
            && !nombre.starts_with('.')
            && e.path().is_file()
            && nombre != "ARCHIVO.md"
        {
            // Mailbox files are `<buzon>.md` with the inbox header.
            if let Ok(texto) = std::fs::read_to_string(e.path()) {
                if texto.contains("| Id |") {
                    nombres.push(nombre.trim_end_matches(".md").to_string());
                }
            }
        }
    }
    nombres.sort();
    let mut hechos = Vec::new();
    for nombre in nombres {
        let ruta = root.join(format!("{nombre}.md"));
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        let Ok(mb) = relay_notify::mailbox::Mailbox::new(&root, &nombre) else {
            continue;
        };
        let mensajes = mb.messages().unwrap_or_default();
        let tope = mensajes
            .iter()
            .filter_map(|m| m.id.strip_prefix("M-").and_then(|n| n.parse::<u64>().ok()))
            .max()
            .unwrap_or(0);
        let mut viejos: Vec<(String, String)> = Vec::new(); // (mes, fila)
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
            viejos.push((m.sent.get(..7).unwrap_or("1970-01").to_string(), m.row()));
        }
        if viejos.is_empty() {
            continue;
        }
        // Group by month like Python (`append_new` dedups by id).
        let mut por_mes: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for (mes, fila) in viejos {
            por_mes.entry(mes).or_default().push(fila);
        }
        let total: usize = por_mes.values().map(Vec::len).sum();
        if !seco {
            for (mes, filas) in &por_mes {
                let destino = root.join("archivo").join(format!("{nombre}-{mes}.md"));
                let _ = std::fs::create_dir_all(destino.parent().unwrap());
                let cabecera = format!("# Buzon {nombre} (archivo {mes})\n\n| Id | De | Fecha | Texto | Leido |\n|---|---|---|---|---|\n");
                let existente = std::fs::read_to_string(&destino).unwrap_or_default();
                let mut vistos: std::collections::HashSet<String> =
                    existente.lines().map(str::to_string).collect();
                let mut nuevas = Vec::new();
                for f in filas {
                    if vistos.insert(f.clone()) {
                        nuevas.push(f.clone());
                    }
                }
                if !nuevas.is_empty() {
                    let mut salida = String::new();
                    if existente.is_empty() {
                        salida.push_str(&cabecera);
                    } else {
                        salida.push_str(&existente);
                        if !salida.ends_with('\n') {
                            salida.push('\n');
                        }
                    }
                    salida.push_str(&nuevas.join("\n"));
                    salida.push('\n');
                    let _ = std::fs::write(&destino, salida);
                }
            }
            // Remove archived rows from the live file (keep the header).
            let ids_viejos: std::collections::HashSet<String> = por_mes
                .values()
                .flatten()
                .filter_map(|fila| fila.split('|').nth(1).map(|c| c.trim().to_string()))
                .collect();
            let mut quedan: Vec<String> = Vec::new();
            for linea in texto.lines() {
                let t = linea.trim();
                if t.starts_with('|') {
                    if let Some(id) = t.split('|').nth(1).map(str::trim) {
                        if ids_viejos.contains(id) {
                            continue;
                        }
                    }
                }
                quedan.push(linea.to_string());
            }
            let _ = std::fs::write(&ruta, quedan.join("\n") + "\n");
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
    let gestion = gestion_de(&repo);
    let ahora = ahora_epoch();
    let mut hechos = Vec::new();
    hechos.extend(buzones(&gestion, ahora, seco));
    hechos.extend(super::archivar_piernas::podar_registros(
        &gestion, ahora, seco,
    ));
    if tableros {
        // The STATUS rows leave first: a row moved here makes its receipt
        // eligible for the queue prune in the same pass (like Python).
        hechos.extend(super::archivar_tableros::estados(&repo, &gestion, seco));
        hechos.extend(super::archivar_tableros::directivas(&gestion, seco));
    }
    hechos.extend(super::archivar_cola::poda_recibos(&gestion, ahora, seco));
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
