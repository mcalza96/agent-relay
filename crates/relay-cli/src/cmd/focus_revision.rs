//! `focus_revision` (RUST-70-STATUS): the `relay focus check` flags over focus files and the board.

use std::path::{Path, PathBuf};

use super::focus::leer;
use relay_core::entorno::{Entorno, Sistema};

pub(crate) fn cmd_check(args: &[String]) -> i32 {
    let mut archivo: Option<String> = None;
    let mut max_lineas = 60;
    let mut max_bytes = 12000;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--max-anchor-lines" => {
                max_lineas = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(60);
                i += 2;
            }
            "--max-anchor-bytes" => {
                max_bytes = args
                    .get(i + 1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(12000);
                i += 2;
            }
            "--stale-days" => {
                i += 2; // consumed below via tomar
            }
            a if !a.starts_with('-') && archivo.is_none() => {
                archivo = Some(a.to_string());
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    let stale_dias: i64 = args
        .iter()
        .position(|a| a == "--stale-days")
        .and_then(|k| args.get(k + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(14);
    let Some(f) = archivo else {
        eprintln!("uso: relay focus check FILE [--max-anchor-lines N] [--max-anchor-bytes N] [--stale-days N]");
        return 2;
    };
    let ruta = PathBuf::from(&f);
    let mut flags: Vec<String> = Vec::new();
    // One file or the whole folder.
    let archivos: Vec<PathBuf> = if ruta.is_dir() {
        let mut v = Vec::new();
        let proyecto = ruta.join("PROJECT.md");
        if proyecto.is_file() {
            v.push(proyecto);
        }
        if let Ok(rd) = std::fs::read_dir(ruta.join("lines")) {
            let mut ls: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            ls.sort();
            v.extend(ls);
        }
        v
    } else {
        vec![ruta.clone()]
    };
    for archivo in &archivos {
        let texto = leer(archivo).unwrap_or_default();
        let nombre = archivo.display().to_string();
        for flag in relay_board::focus::check_texto(&nombre, &texto) {
            // `check_texto` already prefixes `{nombre}:`; keep it as the FLAG.
            flags.push(format!("FLAG {flag}"));
        }
        // Anchor size topes (Python `check`).
        let ancla = relay_board::focus::anchor_lines(&texto);
        if ancla.len() > max_lineas {
            flags.push(format!(
                "FLAG {}: anchor is {} lines (max {max_lineas}): archive superseded directives, or the work has too many open fronts (rule 7)",
                archivo.display(),
                ancla.len()
            ));
        }
        if ancla.join("\n").len() > max_bytes {
            flags.push(format!(
                "FLAG {}: anchor is {} bytes (max {max_bytes}): archive executed and superseded directives; never summarize the human's words to fit",
                archivo.display(),
                ancla.join("\n").len()
            ));
        }
        // Stale active lines.
        if archivo != &ruta.join("PROJECT.md") {
            let estado = relay_board::focus::header(&texto, "State").unwrap_or_default();
            if estado == "active" {
                // Newest `| ... | YYYY-MM-DD |` date in the anchor.
                let mut fechas: Vec<&str> = Vec::new();
                for linea in ancla {
                    for celda in linea.split('|').map(str::trim) {
                        if celda.len() == 10
                            && celda.as_bytes()[4] == b'-'
                            && celda.as_bytes()[7] == b'-'
                        {
                            fechas.push(celda);
                        }
                    }
                }
                if let Some(nueva) = fechas.iter().max() {
                    // Days between newest directive and today (fixed `hoy` in tests).
                    let hoy = Sistema
                        .var("RELAY_HOY")
                        .or_else(|| Sistema.var("RELAY_AHORA"))
                        .unwrap_or_default();
                    let hoy_dia = hoy.get(..10).unwrap_or("2026-12-01");
                    let edad = dias_entre(nueva, hoy_dia).unwrap_or(0);
                    if edad > stale_dias {
                        flags.push(format!(
                            "FLAG {}: active, but its newest directive is {edad} days old: ask the PO whether it is still active, paused, or closed",
                            archivo.display()
                        ));
                    }
                }
            }
        }
    }
    // Board flags over the sibling gestion (like `check_dir`).
    let gestion = if ruta.is_dir() {
        ruta.parent().map(Path::to_path_buf)
    } else {
        ruta.parent()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| ruta.parent().map(Path::to_path_buf))
    };
    if let Some(g) = &gestion {
        let tablero = crate::status::tablero_de(g);
        for f in relay_board::filas::revisar(g) {
            let _ = &tablero;
            flags.push(format!("FLAG tablero: {f}"));
        }
    }
    // Decisions without a citing row (`decisiones_sin_fila`): vigente
    // decisions newer than the newest focus directive, uncited in focus.
    if let Some(g) = &gestion {
        let dd = g.join("decisiones");
        if dd.is_dir() {
            let mut citado = String::new();
            let mut ultima = String::new();
            for archivo in &archivos {
                if let Some(t) = leer(archivo) {
                    citado.push_str(&t);
                    citado.push('\n');
                    for linea in relay_board::focus::anchor_lines(&t) {
                        for celda in linea.split('|').map(str::trim) {
                            if celda.len() >= 10
                                && celda.as_bytes()[4] == b'-'
                                && celda.as_bytes()[7] == b'-'
                                && celda.get(..10).is_some_and(|d| {
                                    d.chars().all(|c| c.is_ascii_digit() || c == '-')
                                })
                            {
                                let fecha = celda.get(..10).unwrap_or("").to_string();
                                if fecha > ultima {
                                    ultima = fecha;
                                }
                            }
                        }
                    }
                }
            }
            if let Ok(rd) = std::fs::read_dir(&dd) {
                let mut decisiones: Vec<PathBuf> =
                    rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
                decisiones.sort();
                for ruta_dec in decisiones {
                    if ruta_dec.extension().is_none_or(|x| x != "md") {
                        continue;
                    }
                    let Some(texto) = leer(&ruta_dec) else {
                        continue;
                    };
                    let estado = decision_header(&texto, "estado").unwrap_or_default();
                    if estado.trim() != "vigente" {
                        continue;
                    }
                    let mut fecha = decision_header(&texto, "fecha")
                        .unwrap_or_default()
                        .get(..10)
                        .unwrap_or("")
                        .to_string();
                    let tallo = ruta_dec
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if fecha.is_empty() || !fecha.chars().all(|c| c.is_ascii_digit() || c == '-') {
                        // Fallback to a date in the stem, like Python.
                        fecha = tallo.clone();
                    }
                    if fecha.is_empty() || fecha <= ultima {
                        continue;
                    }
                    if citado.contains(&tallo) {
                        continue;
                    }
                    // `M-<n>` mentioned in focus counts as cited.
                    let mut citada = false;
                    let mut resto = texto.as_str();
                    while let Some(i) = resto.find("M-") {
                        let despues = &resto[i + 2..];
                        let fin = despues
                            .char_indices()
                            .take_while(|(_, c)| c.is_ascii_digit())
                            .map(|(j, c)| j + c.len_utf8())
                            .last()
                            .unwrap_or(0);
                        if fin > 0 {
                            let mid = format!("M-{}", &despues[..fin]);
                            if citado.contains(&mid) {
                                citada = true;
                                break;
                            }
                            resto = &despues[fin..];
                        } else {
                            resto = despues;
                        }
                    }
                    if citada {
                        continue;
                    }
                    flags.push(format!("FLAG {tallo}.md ({fecha}) sin fila que lo cite"));
                }
            }
        }
    }
    for f in flags {
        println!("{f}");
    }
    0
}

pub(crate) fn decision_header(texto: &str, nombre: &str) -> Option<String> {
    for linea in texto.lines() {
        let t = linea.trim();
        if t.to_lowercase().starts_with(&format!("{nombre}:")) {
            return Some(t[nombre.len() + 1..].trim().to_string());
        }
    }
    None
}

fn dias_entre(desde: &str, hasta: &str) -> Option<i64> {
    let a = dias(desde)?;
    let b = dias(hasta)?;
    Some(b - a)
}

fn dias(fecha: &str) -> Option<i64> {
    let (y, m, d) = (
        fecha.get(..4)?.parse::<i64>().ok()?,
        fecha.get(5..7)?.parse::<i64>().ok()?,
        fecha.get(8..10)?.parse::<i64>().ok()?,
    );
    let (y, m) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m - 3) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}
