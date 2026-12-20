//! `focus_escrituras`: the `relay focus claim|archivar` writes.

use std::path::{Path, PathBuf};

use super::focus::{
    aviso_lineas, dir_foco, epica_de, epica_nombrada, epicas, gestion_del_foco, leer,
};

pub(crate) fn cmd_claim(args: &[String]) -> i32 {
    if crate::args::flag_present(args, "--by") {
        return crate::salida::uso(
            "uso: relay focus claim PREFIX [--repo REPO] [--files GLOB] (--by was removed: the writer is the session)",
        );
    }
    let prefijo = crate::args::posicional(args, &["--by", "--repo", "--files"]);
    let repo = crate::args::tomar(args, "--repo").unwrap_or_else(|| {
        if crate::args::flag_present(args, "--repo") {
            String::new()
        } else {
            ".".to_string()
        }
    });
    let Some(p) = prefijo else {
        return crate::salida::uso("uso: relay focus claim PREFIX [--repo REPO] [--files GLOB]");
    };
    let foco = dir_foco(Path::new(&repo));
    if let Some(aviso) = aviso_lineas(&foco) {
        eprintln!("{aviso}");
    }
    // Collect existing numbers from the project and epic focus texts.
    let mut textos: Vec<String> = Vec::new();
    for ruta in [foco.join("PROJECT.md")]
        .into_iter()
        .chain(epicas(&gestion_del_foco(&foco)))
    {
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
    let seco = args.iter().any(|a| a == "--dry-run");
    let epica_arg = crate::args::tomar(args, "--epic");
    let Some(p) = crate::args::posicional(args, &["--epic"]) else {
        return crate::salida::uso("uso: relay focus archivar PATH [--epic EPIC] [--dry-run]");
    };
    let root = PathBuf::from(&p);
    let foco = if root.join("PROJECT.md").is_file() {
        root.clone()
    } else {
        dir_foco(&root)
    };
    if let Some(aviso) = aviso_lineas(&foco) {
        eprintln!("{aviso}");
    }
    let mut cambios = Vec::new();
    // Every focus file: move executed/superseded rows under ## Archived.
    let mut archivos = vec![foco.join("PROJECT.md")];
    match epica_arg {
        Some(nombre) => archivos.push(epica_nombrada(&gestion_del_foco(&foco), &nombre)),
        None => match epica_de(&root) {
            Some(epica) => archivos.push(epica),
            None => archivos.extend(epicas(&gestion_del_foco(&foco))),
        },
    }
    for ruta in archivos {
        let Some(texto) = leer(&ruta) else { continue };
        let (nuevo, movidas) = relay_board::foco_mantener::archivar_texto(&texto, "");
        if movidas == 0 {
            continue;
        }
        if !seco && std::fs::write(&ruta, nuevo).is_err() {
            return crate::salida::falla(
                "error",
                &format!("no se pudo escribir {}", ruta.display()),
            );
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
