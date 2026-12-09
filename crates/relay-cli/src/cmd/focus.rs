//! `relay focus` (RUST-70-STATUS, absorbs RUST-71-FOCO): native focus files.
//!
//! `anchor|check|claim|archivar` with the Python flags; `--payload-json`
//! serves the live Python readers that stay (`clase`, `errores_cabecera`,
//! `tickets`, `avance`). IO lives here; pure transforms live in
//! `relay-board::focus` / `foco_mantener`.

use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};

pub(crate) fn uso() -> i32 {
    eprintln!(
        "uso: relay focus <anchor|check|claim|archivar> PATH [--line LINE] [--max-anchor-lines N] [--max-anchor-bytes N] [--stale-days N] [--by QUIEN] [--repo REPO] [--files GLOB] [--dry-run]"
    );
    2
}

/// Read a file, `None` when missing.
pub(crate) fn leer(ruta: &Path) -> Option<String> {
    std::fs::read_to_string(ruta).ok()
}

/// `focus/` for a path: the path itself with `PROJECT.md`, else the sibling
/// `<gestion>/focus` when it exists, else the path (like `focus.focus_dir`).
pub(crate) fn dir_foco(path: &Path) -> PathBuf {
    if path.join("PROJECT.md").is_file() {
        return path.to_path_buf();
    }
    // Gestion layout: `<g>/focus/PROJECT.md` lives next to `inbox/` and
    // `epic-*/` even without a config marker (fixtures, `SCRUM_GESTION`).
    if path.join("focus").join("PROJECT.md").is_file() {
        return path.join("focus");
    }
    // Climb to a dir carrying a config marker, then use its `focus/` sibling.
    let mut base: Option<&Path> = Some(path);
    while let Some(dir) = base {
        let tiene_config = [".agent-relay", ".scrum.toml", ".scrum-worktrees"]
            .iter()
            .any(|n| dir.join(n).exists());
        if tiene_config {
            let foco = dir.join("focus");
            if foco.is_dir() {
                return foco;
            }
            return path.to_path_buf();
        }
        base = dir.parent();
    }
    path.to_path_buf()
}

/// Lines of a mailbox from `focus/lines`: declared `**PM:** pm` first, else
/// name-matching (`pm_lines`).
fn lineas_pm(root: &Path, pm: &str) -> Vec<String> {
    let foco = dir_foco(root);
    let mut declaradas = Vec::new();
    let mut por_nombre = Vec::new();
    let Ok(rd) = std::fs::read_dir(foco.join("lines")) else {
        return Vec::new();
    };
    let mut rutas: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    rutas.sort();
    for ruta in rutas {
        if ruta.extension().is_none_or(|x| x != "md") {
            continue;
        }
        let nombre = ruta
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let texto = leer(&ruta).unwrap_or_default();
        let mut declarada = None;
        for linea in texto.lines() {
            let t = linea.trim();
            if let Some(resto) = t.strip_prefix("**PM:**") {
                if resto.trim() == pm {
                    declarada = Some(nombre.clone());
                }
                break;
            }
        }
        if let Some(n) = declarada {
            declaradas.push(n);
        } else if pm == nombre || pm.ends_with(&format!("-{nombre}")) {
            por_nombre.push(nombre);
        }
    }
    if declaradas.is_empty() {
        por_nombre
    } else {
        declaradas
    }
}

fn es_po(buzon: &str) -> bool {
    buzon == "PO" || buzon.ends_with("/PO") || buzon == "po"
}

/// The project objective, or `None` when unwritten.
pub(crate) fn proyecto_texto(foco: &Path) -> Option<(PathBuf, String)> {
    let ruta = foco.join("PROJECT.md");
    leer(&ruta).map(|t| (ruta, t))
}

/// Anchor of one file: `<!-- path -->` plus lines above `## Archived`.
pub(crate) fn ancla_archivo(ruta: &Path, texto: &str) -> String {
    relay_board::focus::anchor_text(&ruta.display().to_string(), texto)
}

/// `anchor(root, line)`: project plus the given line(s), with `[focus]`
/// warnings (never fails, like Python).
pub(crate) fn ancla(root: &Path, linea: Option<&str>) -> String {
    if root.is_file() {
        let Some(texto) = leer(root) else {
            return format!(
                "[focus] {} not found. Ask the PO for the objective before any ticket.",
                root.display()
            );
        };
        return ancla_archivo(root, &texto);
    }
    let foco = dir_foco(root);
    let mut avisos = Vec::new();
    let mut partes = Vec::new();
    match proyecto_texto(&foco) {
        Some((ruta, texto)) => partes.push(ancla_archivo(&ruta, &texto)),
        None => avisos.push(format!(
            "no {}: the project objective is not written down. Ask the PO for it.",
            foco.join("PROJECT.md").display()
        )),
    }
    let lineas: Vec<String> = match linea {
        Some(l) => vec![l.to_string()],
        None => Vec::new(),
    };
    for l in &lineas {
        let ruta = foco.join("lines").join(format!("{l}.md"));
        match leer(&ruta) {
            None => avisos.push(format!(
                "no {}: line {l:?} has no focus yet. Copy templates/FOCUS.md there and write the PO's words as D-1.",
                ruta.display()
            )),
            Some(t) => {
                let estado = relay_board::focus::header(&t, "State").unwrap_or_default();
                if estado != "active" {
                    let estado_txt = if estado.is_empty() { "without state" } else { &estado };
                    avisos.push(format!("line {l:?} is {estado_txt}, not active."));
                }
                partes.push(ancla_archivo(&ruta, &t));
            }
        }
    }
    [
        avisos
            .iter()
            .map(|w| format!("[focus] {w}"))
            .collect::<Vec<_>>(),
        partes,
    ]
    .concat()
    .join("\n\n")
}

/// `anchor_pm(root, pm)`: the PO gets the project (plus the line map); a PM
/// gets its lines, or the project plus the warning to declare one.
pub(crate) fn ancla_pm(root: &Path, pm: &str) -> String {
    if es_po(pm) {
        let mut salida = ancla(root, None);
        let mapa = mapa_lineas(root);
        if !mapa.is_empty() {
            salida.push_str("\n\n");
            salida.push_str(&mapa);
        }
        return salida;
    }
    let lineas = lineas_pm(root, pm);
    if lineas.is_empty() {
        let base = ancla(root, None);
        return format!(
            "[focus] {pm} no tiene línea: agrega `**PM:** {pm}` a su archivo en focus/lines/ o pide al PO que la cree.\n\n{base}"
        );
    }
    let mut partes = Vec::new();
    for l in &lineas {
        partes.push(ancla(
            &dir_foco(root).join("lines").join(format!("{l}.md")),
            None,
        ));
    }
    // `anchor(root, lines)` prints project plus each line; reuse it directly.
    ancla(root, Some(&lineas.join(",")))
}

/// Line → PM → state → active tickets → PR, computed at print time.
pub(crate) fn mapa_lineas(root: &Path) -> String {
    let foco = dir_foco(root);
    let dir_lineas = foco.join("lines");
    let Ok(rd) = std::fs::read_dir(&dir_lineas) else {
        return String::new();
    };
    let mut rutas: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    rutas.sort();
    if rutas.is_empty() {
        return String::new();
    }
    let mut filas: Vec<[String; 5]> = Vec::new();
    for ruta in &rutas {
        let nombre = ruta
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let texto = leer(ruta).unwrap_or_default();
        let pm = relay_board::focus::header(&texto, "PM").unwrap_or(nombre.clone());
        let estado =
            relay_board::focus::header(&texto, "State").unwrap_or_else(|| "sin estado".to_string());
        filas.push([nombre, pm, estado, String::new(), "—".to_string()]);
    }
    const MAX_MAPA: usize = 40;
    let sobran = filas.len().saturating_sub(MAX_MAPA - 3);
    let tope = if sobran > 0 {
        MAX_MAPA - 2 - 1
    } else {
        filas.len().min(MAX_MAPA - 2)
    };
    let mut salida = vec![
        "Mapa de líneas (generado al imprimir, no guardado):".to_string(),
        String::new(),
        "| Línea | PM | Estado | Tickets activos | PR |".to_string(),
        "|---|---|---|---|---|".to_string(),
    ];
    for f in filas.iter().take(tope) {
        salida.push(format!("| {} |", f.join(" | ")));
    }
    if sobran > 0 {
        salida.push(format!("| +{sobran} | … | | | |"));
    }
    salida.join("\n")
}

fn cmd_anchor(args: &[String]) -> i32 {
    let mut path: Option<String> = None;
    let mut linea: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--line" => {
                linea = args.get(i + 1).cloned();
                i += 2;
            }
            a if !a.starts_with('-') && path.is_none() => {
                path = Some(a.to_string());
                i += 1;
            }
            _ => {
                eprintln!("uso: relay focus anchor PATH [--line LINE]");
                return 2;
            }
        }
    }
    let Some(p) = path else {
        eprintln!("uso: relay focus anchor PATH [--line LINE]");
        return 2;
    };
    // `--line ui,otra` behaves like the Python list form.
    let root = PathBuf::from(&p);
    if let Some(l) = linea {
        let primeras: Vec<&str> = l
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if primeras.len() == 1 {
            println!("{}", ancla(&root, Some(primeras[0])));
        } else {
            let mut partes = vec![ancla(&root, None)];
            for nombre in primeras {
                partes.push(ancla(&root, Some(nombre)));
            }
            println!("{}", partes.join("\n\n"));
        }
    } else {
        // No `--line`: the turn's line, else the buzon's lines, like `turn`.
        let entorno_linea = Sistema.var("PM_LINE").filter(|s| !s.trim().is_empty());
        let buzon = Sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
        if let Some(l) = entorno_linea {
            println!("{}", ancla(&root, Some(l.trim())));
        } else if !buzon.trim().is_empty() {
            println!("{}", ancla_pm(&root, buzon.trim()));
        } else {
            println!("{}", ancla(&root, None));
        }
    }
    0
}

pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--payload-json") {
        return super::focus_escrituras::puente(args);
    }
    let Some(sub) = args.first().map(String::as_str) else {
        return uso();
    };
    match sub {
        "anchor" => cmd_anchor(&args[1..]),
        "check" => super::focus_revision::cmd_check(&args[1..]),
        "claim" => super::focus_escrituras::cmd_claim(&args[1..]),
        "archivar" => super::focus_escrituras::cmd_archivar(&args[1..]),
        _ => uso(),
    }
}
