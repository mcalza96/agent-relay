//! The STATUS/focus archive legs. `closed` rows beyond the newest move
//! to `STATUS-archivo.md`; executed/superseded directives move under
//! `## Archived`. `--dry-run` lists without writing.

use std::path::{Path, PathBuf};

pub(crate) fn estados(repo: &Path, gestion: &Path, seco: bool) -> Vec<String> {
    let mut hechos = Vec::new();
    let mut rutas: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(gestion) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_dir()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
            {
                for nombre in ["STATUS.md", "STATUS-*.md"] {
                    if nombre.contains('*') {
                        if let Ok(rd2) = std::fs::read_dir(&p) {
                            for f in rd2.filter_map(|f| f.ok()) {
                                let q = f.path();
                                if q.file_name().is_some_and(|n| {
                                    let s = n.to_string_lossy();
                                    s.starts_with("STATUS-") && s.ends_with(".md")
                                }) && !q.to_string_lossy().ends_with("-archivo.md")
                                {
                                    rutas.push(q);
                                }
                            }
                        }
                    } else {
                        let q = p.join(nombre);
                        if q.is_file() {
                            rutas.push(q);
                        }
                    }
                }
            }
        }
    }
    rutas.sort();
    for ruta in rutas {
        if ruta.to_string_lossy().ends_with("-archivo.md") {
            continue;
        }
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        let (mover, avisos) = relay_board::archivar::filas_movibles(&texto);
        for a in avisos {
            let rel = ruta
                .strip_prefix(repo)
                .map(|q| q.display().to_string())
                .unwrap_or_else(|_| ruta.display().to_string());
            eprintln!("warn: {rel}:{a}");
        }
        if mover.is_empty() {
            continue;
        }
        let lineas: Vec<&str> = texto.lines().collect();
        let Some(parent) = ruta.parent() else {
            continue;
        };
        let archivo = parent.join("STATUS-archivo.md");
        let cabecera = {
            let epica = ruta
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // Header line + separator from the live file.
            let tabla = relay_board::archivar::tabla_de(&texto);
            let (h, s) = tabla
                .map(|t| (t.cabecera, t.cabecera + 1))
                .unwrap_or((0, 1));
            format!(
                "# Archivo de {epica}\n{}\n\nFilas closed que salieron de STATUS.md. Nunca se editan.\n\n{}\n{}\n",
                relay_board::escribir::GENERATED_HEADER,
                lineas.get(h).unwrap_or(&""),
                lineas.get(s).unwrap_or(&"")
            )
        };
        let mover_lineas: Vec<String> = mover.iter().map(|i| lineas[*i].to_string()).collect();
        if !seco {
            let existente = std::fs::read_to_string(&archivo).unwrap_or_default();
            let mut vistos: std::collections::HashSet<String> =
                existente.lines().map(str::to_string).collect();
            let mut nuevas = Vec::new();
            for l in &mover_lineas {
                if vistos.insert(l.clone()) {
                    nuevas.push(l.clone());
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
                let _ = std::fs::write(&archivo, salida);
            }
            // Remove moved lines from the live file.
            let mover_set: std::collections::HashSet<usize> = mover.into_iter().collect();
            let mut quedan: Vec<&str> = Vec::new();
            for (i, l) in lineas.iter().enumerate() {
                if !mover_set.contains(&i) {
                    quedan.push(l);
                }
            }
            let quedan_str: Vec<String> = quedan.iter().map(|l| l.to_string()).collect();
            let mut salida = relay_board::escribir::with_generated_header(&quedan_str).join("\n");
            if texto.ends_with('\n') {
                salida.push('\n');
            }
            let _ = std::fs::write(&ruta, salida);
        }
        let rel = ruta
            .strip_prefix(repo)
            .map(|q| q.display().to_string())
            .unwrap_or_else(|_| ruta.display().to_string());
        hechos.push(format!(
            "{rel}: {} filas closed a STATUS-archivo.md",
            mover_lineas.len()
        ));
    }
    hechos
}

/// `directives`: focus rows with `executed`/`superseded` move to `## Archived`.
pub(crate) fn directivas(gestion: &Path, seco: bool) -> Vec<String> {
    let mut hechos = Vec::new();
    let foco = gestion.join("focus");
    if !foco.is_dir() {
        return hechos;
    }
    let mut archivos: Vec<PathBuf> = Vec::new();
    let proyecto = foco.join("PROJECT.md");
    if proyecto.is_file() {
        archivos.push(proyecto);
    }
    if let Ok(rd) = std::fs::read_dir(foco.join("lines")) {
        let mut ls: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        ls.sort();
        archivos.extend(ls);
    }
    // Recursive focus files (like `glob focus/**/*.md`).
    if let Ok(todo) = glob_focus(&foco) {
        for q in todo {
            if !archivos.contains(&q) {
                archivos.push(q);
            }
        }
    }
    archivos.sort();
    archivos.dedup();
    for ruta in archivos {
        if ruta.to_string_lossy().ends_with("-archivo.md") {
            continue;
        }
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        let (nuevo, movidas) = relay_board::foco_mantener::archivar_texto(&texto, "");
        if movidas == 0 {
            continue;
        }
        if !seco {
            let _ = std::fs::write(&ruta, nuevo);
        }
        let rel = ruta
            .strip_prefix(gestion)
            .map(|q| q.display().to_string())
            .unwrap_or_else(|_| ruta.display().to_string());
        hechos.push(format!("{rel}: {movidas} directivas a ## Archived"));
    }
    hechos
}

fn glob_focus(foco: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    let mut out = Vec::new();
    let mut pila = vec![foco.to_path_buf()];
    while let Some(dir) = pila.pop() {
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            let p = e.path();
            if p.is_dir() {
                pila.push(p);
            } else if p.extension().is_some_and(|x| x == "md") {
                out.push(p);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estados_moves_closed_rows_beyond_the_newest_five_to_the_archive() {
        let base = tempfile::tempdir().expect("tempdir");
        let gestion = base.path().join("gestion");
        let epic = gestion.join("epic-ejemplo");
        std::fs::create_dir_all(&epic).expect("mkdir");
        let mut texto =
            String::from("# Tablero de ejemplo\n\n| ID | State | Updated |\n| --- | --- | --- |\n");
        for n in 1..=7 {
            texto.push_str(&format!("| T-{n} | closed | 2026-01-0{n} |\n"));
        }
        let status = epic.join("STATUS.md");
        std::fs::write(&status, &texto).expect("write STATUS");

        let hechos = estados(base.path(), &gestion, false);

        assert_eq!(hechos.len(), 1, "{hechos:?}");
        assert!(
            hechos[0].contains("filas closed a STATUS-archivo.md"),
            "{hechos:?}"
        );
        let archivo = std::fs::read_to_string(epic.join("STATUS-archivo.md")).expect("archive");
        assert!(
            archivo.contains("T-1") && archivo.contains("T-2"),
            "{archivo}"
        );
        assert!(!archivo.contains("T-7"), "{archivo}");
        let vivo = std::fs::read_to_string(&status).expect("live STATUS");
        assert!(!vivo.contains("T-1"), "{vivo}");
        assert!(vivo.contains("T-7"), "{vivo}");
    }
}
