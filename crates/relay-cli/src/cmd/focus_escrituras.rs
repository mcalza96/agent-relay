//! `focus_escrituras` (RUST-70-STATUS): the `relay focus claim|archivar` writes plus the bridge ops.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::focus::{ancla, ancla_pm, dir_foco, leer, mapa_lineas, uso};

pub(crate) fn cmd_claim(args: &[String]) -> i32 {
    let mut prefijo: Option<String> = None;
    let mut quien: Option<String> = None;
    let mut repo = ".".to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--by" => {
                quien = args.get(i + 1).cloned();
                i += 2;
            }
            "--repo" => {
                repo = args.get(i + 1).cloned().unwrap_or_default();
                i += 2;
            }
            "--files" => {
                i += 2;
            }
            a if !a.starts_with('-') && prefijo.is_none() => {
                prefijo = Some(a.to_string());
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    let (Some(p), Some(_q)) = (prefijo, quien) else {
        eprintln!("uso: relay focus claim PREFIX --by QUIEN [--repo REPO] [--files GLOB]");
        return 2;
    };
    // Collect existing numbers from focus texts under the repo.
    let foco = dir_foco(Path::new(&repo));
    let mut textos: Vec<String> = Vec::new();
    for ruta in [foco.join("PROJECT.md")].into_iter().chain(
        std::fs::read_dir(foco.join("lines"))
            .into_iter()
            .flat_map(|rd| {
                rd.filter_map(|e| e.ok().map(|e| e.path()))
                    .collect::<Vec<_>>()
            }),
    ) {
        if let Some(t) = leer(&ruta) {
            textos.push(t);
        }
    }
    let refs: Vec<&str> = textos.iter().map(String::as_str).collect();
    let numeros = relay_board::foco_mantener::numeros_de(&refs, &p);
    let siguiente = relay_board::foco_mantener::siguiente_numero(&numeros);
    println!("{p}-{siguiente}");
    0
}

pub(crate) fn cmd_archivar(args: &[String]) -> i32 {
    let mut path: Option<String> = None;
    let seco = args.iter().any(|a| a == "--dry-run");
    for a in args {
        if !a.starts_with('-') && path.is_none() {
            path = Some(a.clone());
        }
    }
    let Some(p) = path else {
        eprintln!("uso: relay focus archivar PATH [--dry-run]");
        return 2;
    };
    let root = PathBuf::from(&p);
    let foco = if root.join("PROJECT.md").is_file() {
        root
    } else {
        dir_foco(&root)
    };
    let mut cambios = Vec::new();
    // Every focus file: move executed/superseded rows under ## Archived.
    let mut archivos = vec![foco.join("PROJECT.md")];
    if let Ok(rd) = std::fs::read_dir(foco.join("lines")) {
        let mut ls: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        ls.sort();
        archivos.extend(ls);
    }
    for ruta in archivos {
        let Some(texto) = leer(&ruta) else { continue };
        let (nuevo, movidas) = relay_board::foco_mantener::archivar_texto(&texto, "");
        if movidas == 0 {
            continue;
        }
        if !seco && std::fs::write(&ruta, nuevo).is_err() {
            eprintln!("error: no se pudo escribir {}", ruta.display());
            return 1;
        }
        let rel = ruta
            .strip_prefix(&foco)
            .map(|q| q.display().to_string())
            .unwrap_or_else(|_| ruta.display().to_string());
        cambios.push(format!("{rel}: {movidas} directivas a ## Archived"));
    }
    for c in cambios {
        println!("{c}");
    }
    0
}

/// Bridge ops for the live Python readers (`clase`, `errores`, ...).
pub(crate) fn puente(args: &[String]) -> i32 {
    let Some(i) = args.iter().position(|a| a == "--payload-json") else {
        return uso();
    };
    let crudo = args.get(i + 1).cloned().unwrap_or_default();
    let payload: Value = match serde_json::from_str(&crudo) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("relay focus: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(|v| v.as_str()).unwrap_or("");
    let respuesta = match op {
        "clase" => {
            // `clase_ticket`: only a header-valid ticket with PO validation
            // is `bug`; `buzones` carries the role mailboxes (Python side).
            let texto = payload.get("texto").and_then(|v| v.as_str()).unwrap_or("");
            let buzon: Vec<String> = payload
                .get("buzones")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let clase = relay_board::focus::clase_ticket(texto, &buzon);
            json!({"clase": clase})
        }
        "errores_cabecera" => {
            let texto = payload.get("texto").and_then(|v| v.as_str()).unwrap_or("");
            json!({"errores": relay_board::focus::errores_cabecera(texto)})
        }
        "tickets" => {
            let texto = payload.get("texto").and_then(|v| v.as_str()).unwrap_or("");
            json!({"tickets": relay_board::focus::tickets_header(texto)})
        }
        "ancla_texto" => {
            let ruta = payload.get("ruta").and_then(|v| v.as_str()).unwrap_or("");
            let texto = payload.get("texto").and_then(|v| v.as_str()).unwrap_or("");
            json!({"ancla": relay_board::focus::anchor_text(ruta, texto)})
        }
        "anchor" => {
            // Static anchor for a root: line, else buzon lines, else project
            // (like `turn.ancla_texto`, for the wakers and the static half).
            let root = payload.get("root").and_then(|v| v.as_str()).unwrap_or(".");
            let linea = payload
                .get("linea")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string);
            let buzon = payload
                .get("buzon")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let raiz = PathBuf::from(root);
            let ancla = if let Some(l) = linea {
                ancla(&raiz, Some(l.trim()))
            } else if !buzon.trim().is_empty() {
                let es_po =
                    buzon.trim() == "PO" || buzon.trim().ends_with("/PO") || buzon.trim() == "po";
                if es_po {
                    let mut salida = ancla(&raiz, None);
                    let mapa = mapa_lineas(&raiz);
                    if !mapa.is_empty() {
                        salida.push_str("\n\n");
                        salida.push_str(&mapa);
                    }
                    salida
                } else {
                    ancla_pm(&raiz, buzon.trim())
                }
            } else {
                ancla(&raiz, None)
            };
            json!({"ancla": ancla})
        }
        _ => {
            eprintln!("relay focus: op desconocida {op}");
            return 1;
        }
    };
    match serde_json::to_string(&respuesta) {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(e) => {
            eprintln!("relay focus: no se pudo serializar ({e})");
            1
        }
    }
}
