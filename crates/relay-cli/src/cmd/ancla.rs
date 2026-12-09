//! `relay ancla` (RUST-70-STATUS): static anchor plus pending block.
//!
//! Ports `board/pending.py::ancla_con_pendientes` + `pendientes_bloque` plus
//! `cli/relay.py::cmd_ancla`/`ancla_flags`: the turn anchor (project, or the
//! turn line / buzon lines) plus the `[pendientes]` block capped at 2 KB,
//! plus `[ancla]` size flags over the same files. Read-only.

use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};

/// Byte cap of the pending block (D3).
pub const TOPE_BLOQUE: usize = 2 * 1024;
const ETIQUETA: &str = "[pendientes]";
const NO_CALCULADO: &str = "[pendientes] no calculado";

fn uso() -> i32 {
    eprintln!("uso: relay ancla [PROYECTO]");
    2
}

/// Head of `texto` capped by bytes; the tail says how many lines are missing.
fn recorta(texto: &str) -> String {
    let lineas: Vec<&str> = texto.lines().collect();
    let mut visibles: Vec<&str> = Vec::new();
    for linea in &lineas {
        let propuesta = visibles
            .iter()
            .copied()
            .chain(std::iter::once(*linea))
            .collect::<Vec<_>>()
            .join("\n");
        if propuesta.len() > TOPE_BLOQUE {
            break;
        }
        visibles.push(linea);
    }
    if visibles.len() == lineas.len() {
        return visibles.join("\n");
    }
    loop {
        let faltan = lineas.len() - visibles.len();
        let cola = format!("… y {faltan} más: `relay pendientes`");
        let propuesta = visibles
            .iter()
            .copied()
            .chain(std::iter::once(cola.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        if propuesta.len() <= TOPE_BLOQUE {
            return propuesta;
        }
        if visibles.is_empty() {
            let b = cola.as_bytes();
            let n = b.len().min(TOPE_BLOQUE);
            return String::from_utf8_lossy(&b[..n]).into_owned();
        }
        visibles.pop();
    }
}

/// Turn anchor: line, else buzon lines, else project (like `turn.ancla_texto`).
fn ancla_texto(proyecto: &Path) -> String {
    let linea = Sistema.var("PM_LINE").filter(|s| !s.trim().is_empty());
    let buzon = Sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim();
    if let Some(l) = linea {
        let l = l.trim().to_string();
        if l.contains(',') {
            let primeras: Vec<&str> = l
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if primeras.len() == 1 {
                return super::focus::ancla(proyecto, Some(primeras[0]));
            }
            let mut partes = vec![super::focus::ancla(proyecto, None)];
            for nombre in primeras {
                partes.push(super::focus::ancla(proyecto, Some(nombre)));
            }
            return partes.join("\n\n");
        }
        return super::focus::ancla(proyecto, Some(&l));
    }
    // `roles.es_pm`: the PO mailbox or a `PM-<line>` mailbox.
    let es_pm = !buzon.is_empty()
        && (buzon == "PO" || buzon.ends_with("/PO") || buzon == "po" || buzon.starts_with("PM-"));
    if es_pm && buzon != "PO" && !buzon.ends_with("/PO") && buzon != "po" {
        return super::focus::ancla_pm(proyecto, buzon);
    }
    if !buzon.is_empty() && buzon != "PO" && !buzon.ends_with("/PO") && buzon != "po" {
        return super::focus::ancla(proyecto, None);
    }
    // PO (or no buzon): project plus the line map when known.
    let mut salida = super::focus::ancla(proyecto, None);
    // Map over the resolved focus dir.
    let mapa = super::focus::mapa_lineas(proyecto);
    if !mapa.is_empty() {
        salida.push_str("\n\n");
        salida.push_str(&mapa);
    }
    salida
}

/// `[ancla]` flags over the same files the anchor included (D6).
fn flags(proyecto: &Path) -> Vec<String> {
    let foco = super::focus::dir_foco(proyecto);
    let mut rutas = vec![foco.join("PROJECT.md")];
    let linea = Sistema.var("PM_LINE").filter(|s| !s.trim().is_empty());
    let buzon = Sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
    // Same file set as `ancla_texto`: line, else buzon lines.
    if let Some(l) = linea {
        for nombre in l.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            rutas.push(foco.join("lines").join(format!("{nombre}.md")));
        }
    } else if !buzon.trim().is_empty() {
        // Resolve buzon lines without the roles registry: declared `**PM:**`
        // first, else name-matching (same rule as `focus::lineas_pm`).
        let mut ls: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(foco.join("lines")) {
            let mut cand: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            cand.sort();
            for ruta in cand {
                if ruta.extension().is_none_or(|x| x != "md") {
                    continue;
                }
                let nombre = ruta
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let texto = std::fs::read_to_string(&ruta).unwrap_or_default();
                let mut declarada = false;
                for ln in texto.lines() {
                    if let Some(r) = ln.trim().strip_prefix("**PM:**") {
                        if r.trim() == buzon.trim() {
                            declarada = true;
                        }
                        break;
                    }
                }
                if declarada
                    || buzon.trim() == nombre
                    || buzon.trim().ends_with(&format!("-{nombre}"))
                {
                    ls.push(ruta);
                }
            }
        }
        rutas.extend(ls);
    }
    let mut salida = Vec::new();
    for ruta in rutas {
        if !ruta.is_file() {
            continue;
        }
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        let nombre = ruta
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for f in relay_board::focus::check_texto(&ruta.display().to_string(), &texto) {
            // Keep the Python shape: `[ancla] <file>: <flag without path>`.
            let corto = f.split_once(": ").map(|(_, r)| r).unwrap_or(&f);
            salida.push(format!("[ancla] {nombre}: {corto}"));
        }
        // Anchor size topes (60 lines / 12000 bytes, like `check`).
        let ancla = relay_board::focus::anchor_lines(&texto);
        if ancla.len() > 60 {
            salida.push(format!(
                "[ancla] {nombre}: anchor is {} lines (max 60)",
                ancla.len()
            ));
        }
        if ancla.join("\n").len() > 12000 {
            salida.push(format!(
                "[ancla] {nombre}: anchor is {} bytes (max 12000)",
                ancla.join("\n").len()
            ));
        }
    }
    salida
}

pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--payload-json") {
        // Bridge for the wakers: `bloque` and `texto` over the inbox root.
        let i = args.iter().position(|a| a == "--payload-json").unwrap();
        let crudo = args.get(i + 1).cloned().unwrap_or_default();
        let payload: serde_json::Value = match serde_json::from_str(&crudo) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("relay ancla: --payload-json no es JSON ({e})");
                return 1;
            }
        };
        let op = payload.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let root = payload
            .get("root")
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let buzon = payload
            .get("buzon")
            .and_then(|v| v.as_str())
            .unwrap_or("PO");
        let respuesta = match op {
            "bloque" | "texto" => {
                let inbox = if root.join("inbox").is_dir() {
                    root.join("inbox")
                } else {
                    root.clone()
                };
                let gestion = if root.join("inbox").is_dir() {
                    root
                } else {
                    root.parent().map(Path::to_path_buf).unwrap_or(root)
                };
                let hoy = super::pendientes::hoy_texto();
                let ahora = super::pendientes::ahora_epoch();
                let texto = super::pendientes_puente::texto_pendientes(
                    &inbox, &gestion, buzon, &hoy, ahora, args,
                );
                let bloque = format!("{ETIQUETA}\n{}", texto.trim());
                let bloque = recorta(&bloque);
                if op == "bloque" {
                    serde_json::json!({"bloque": bloque})
                } else {
                    serde_json::json!({"texto": texto})
                }
            }
            _ => {
                eprintln!("relay ancla: op desconocida {op}");
                return 1;
            }
        };
        match serde_json::to_string(&respuesta) {
            Ok(s) => {
                println!("{s}");
                0
            }
            Err(e) => {
                eprintln!("relay ancla: no se pudo serializar ({e})");
                1
            }
        }
    } else {
        let proyecto = args
            .first()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        for a in args.iter().skip(1) {
            if a.starts_with('-') {
                return uso();
            }
        }
        // Resolve the inbox root to the gestion like `turn.raiz_pendientes`:
        // the anchor prints over the project dir; the block over its gestion.
        let gestion = if proyecto.join("inbox").is_dir() {
            proyecto.clone()
        } else {
            super::pendientes::gestion_de(&[], Some(&proyecto.display().to_string()))
        };
        let buzon = Sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
        let buzon = if buzon.trim().is_empty() {
            "PO".to_string()
        } else {
            buzon.trim().to_string()
        };
        let inbox = gestion.join("inbox");
        let hoy = super::pendientes::hoy_texto();
        let ahora = super::pendientes::ahora_epoch();
        let texto =
            super::pendientes_puente::texto_pendientes(&inbox, &gestion, &buzon, &hoy, ahora, &[]);
        let bloque = recorta(&format!("{ETIQUETA}\n{}", texto.trim()));
        println!("{}\n\n{}", ancla_texto(&proyecto).trim_end(), bloque);
        for f in flags(&proyecto) {
            println!("{f}");
        }
        let _ = NO_CALCULADO;
        0
    }
}
