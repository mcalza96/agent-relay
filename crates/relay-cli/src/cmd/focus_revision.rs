//! `focus_revision`: the `relay focus check` flags over focus files and the board.

use std::path::{Path, PathBuf};

use super::focus::{aviso_lineas, dir_foco, epica_de, epicas, gestion_del_foco, leer};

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
                eprintln!(
                    "relay focus check: --stale-days was removed; there is no staleness window"
                );
                return 2;
            }
            a if !a.starts_with('-') && archivo.is_none() => {
                archivo = Some(a.to_string());
                i += 1;
            }
            a if a.starts_with('-') => {
                eprintln!(
                    "uso: relay focus check FILE [--max-anchor-lines N] [--max-anchor-bytes N]"
                );
                return 2;
            }
            _ => {
                i += 1;
            }
        }
    }
    let Some(f) = archivo else {
        eprintln!("uso: relay focus check FILE [--max-anchor-lines N] [--max-anchor-bytes N]");
        return 2;
    };
    let ruta = PathBuf::from(&f);
    let mut flags: Vec<String> = Vec::new();
    // One file or the whole folder: the project plus the epic it names
    // (or every epic of the gestion).
    let foco = dir_foco(&ruta);
    // A legacy line file is ignored whole: the notice, nothing else.
    if ruta.starts_with(foco.join("lines")) {
        if let Some(aviso) = aviso_lineas(&foco) {
            println!("{aviso}");
        }
        return 0;
    }
    let archivos: Vec<PathBuf> = if ruta.is_dir() {
        let mut v = Vec::new();
        let proyecto = foco.join("PROJECT.md");
        if proyecto.is_file() {
            v.push(proyecto);
        }
        match epica_de(&ruta) {
            Some(epica) => v.push(epica),
            None => v.extend(epicas(&gestion_del_foco(&foco))),
        }
        v
    } else {
        vec![ruta.clone()]
    };
    if let Some(aviso) = aviso_lineas(&foco) {
        println!("{aviso}");
    }
    for archivo in &archivos {
        let texto = leer(archivo).unwrap_or_default();
        let nombre = archivo.display().to_string();
        for flag in relay_board::focus::check_texto(&nombre, &texto) {
            // `check_texto` already prefixes `{nombre}:`; keep it as the FLAG.
            flags.push(format!("FLAG {flag}"));
        }
        // Anchor size topes: the one measure `relay ancla` also uses.
        let es_epica = archivo.file_name().is_some_and(|n| n == "EPIC.md");
        let (lineas_medidas, bytes_medidos) =
            relay_board::ancla_check::medida_tamano(&texto, es_epica);
        if lineas_medidas > max_lineas {
            flags.push(format!(
                "FLAG {}: anchor is {} lines (max {max_lineas}): archive superseded directives, or the work has too many open fronts (rule 7)",
                archivo.display(),
                lineas_medidas
            ));
        }
        if bytes_medidos > max_bytes {
            flags.push(format!(
                "FLAG {}: anchor is {} bytes (max {max_bytes}): archive executed and superseded directives; never summarize the human's words to fit",
                archivo.display(),
                bytes_medidos
            ));
        }
    }
    // Board flags over the sibling gestion (like `check_dir`).
    let gestion = if ruta.is_dir()
        || ruta
            .file_name()
            .is_some_and(|n| n == "PROJECT.md" || n == "EPIC.md")
    {
        Some(gestion_del_foco(&foco))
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
                    let tallo = ruta_dec
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    // A valid `fecha:` header wins; without one, the
                    // YYYY-MM-DD the file name carries at its start or its
                    // end. No date anywhere: never flagged as new.
                    let cabecera = decision_header(&texto, "fecha")
                        .unwrap_or_default()
                        .get(..10)
                        .unwrap_or("")
                        .to_string();
                    let fecha = if fecha_valida(&cabecera) {
                        cabecera
                    } else if let Some(en_nombre) = fecha_del_nombre(&tallo) {
                        en_nombre
                    } else {
                        continue;
                    };
                    if fecha <= ultima {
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

/// Whether `texto` is a real `AAAA-MM-DD` date (zero-padded, month and
/// day in range, leap years honored).
fn fecha_valida(texto: &str) -> bool {
    let b = texto.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    if !b
        .iter()
        .enumerate()
        .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return false;
    }
    let anio: u32 = texto[..4].parse().unwrap_or(0);
    let mes: u32 = texto[5..7].parse().unwrap_or(0);
    let dia: u32 = texto[8..10].parse().unwrap_or(0);
    let dias_en_mes = match mes {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if anio.is_multiple_of(4) && (!anio.is_multiple_of(100) || anio.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => return false,
    };
    dia >= 1 && dia <= dias_en_mes
}

/// The `AAAA-MM-DD` a file stem carries at its very start or its very end,
/// or `None` when neither edge holds a valid date. A digit glued to the
/// candidate (`20261-01-01`) disqualifies it: it is part of a longer number.
fn fecha_del_nombre(tallo: &str) -> Option<String> {
    let inicial = tallo.get(..10).filter(|c| {
        fecha_valida(c)
            && tallo
                .get(10..)
                .is_none_or(|resto| !resto.starts_with(|ch: char| ch.is_ascii_digit()))
    });
    if let Some(fecha) = inicial {
        return Some(fecha.to_string());
    }
    let inicio = tallo.len().checked_sub(10)?;
    let fin = tallo.get(inicio..).filter(|c| {
        fecha_valida(c)
            && tallo
                .get(..inicio)
                .is_none_or(|previo| !previo.ends_with(|ch: char| ch.is_ascii_digit()))
    });
    fin.map(str::to_string)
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
