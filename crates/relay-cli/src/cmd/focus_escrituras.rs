//! `focus_escrituras` (RUST-70-STATUS): the `relay focus claim|archivar` writes plus the bridge ops.

use std::path::{Path, PathBuf};

use super::focus::{dir_foco, leer};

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
