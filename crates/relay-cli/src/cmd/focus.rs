//! `relay focus`: native focus files.
//!
//! `anchor|check|claim|archivar|agregar`. Two levels: project (`focus/PROJECT.md`) and
//! epic (`epic-*/EPIC.md`). The old line level (`focus/lines/`) is ignored
//! with one warning. IO lives here; pure transforms live in
//! `relay-board::focus` / `foco_mantener`.

use std::path::{Path, PathBuf};

const USO: &str = "uso: relay focus <anchor|check|claim|archivar|agregar|resultados|resultado|reglas> PATH [--epic EPIC] [--max-anchor-lines N] [--max-anchor-bytes N] [--repo REPO] [--files GLOB] [--dry-run] [--revisado]";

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
    // `epic-*/` even without a config marker (fixtures, `AGENT_RELAY_GESTION`).
    if path.join("focus").join("PROJECT.md").is_file() {
        return path.join("focus");
    }
    // Climb to a dir carrying a config marker, then use its `focus/` sibling.
    let mut base: Option<&Path> = Some(path);
    while let Some(dir) = base {
        let tiene_config = [".agent-relay", relay_core::fs::WORKTREES]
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

/// Gestion root of a resolved focus dir: the `focus/` parent, else the dir.
/// A bare `focus` has the empty path as parent: the gestion is `.`.
pub(crate) fn gestion_del_foco(foco: &Path) -> PathBuf {
    if foco.file_name().is_some_and(|n| n == "focus") {
        return match foco.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
    }
    foco.to_path_buf()
}

/// `EPIC.md` of every `epic-*` dir under the gestion, sorted.
pub(crate) fn epicas(gestion: &Path) -> Vec<PathBuf> {
    relay_board::filas::tableros(gestion, "EPIC.md")
}

/// The epic a path belongs to: its `EPIC.md`, or the one of its `epic-*`
/// ancestor.
pub(crate) fn epica_de(path: &Path) -> Option<PathBuf> {
    if path.file_name().is_some_and(|n| n == "EPIC.md") && path.is_file() {
        return Some(path.to_path_buf());
    }
    for anc in path.ancestors() {
        if anc.is_dir()
            && anc
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
        {
            let f = anc.join("EPIC.md");
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// `EPIC.md` for a name given on the command line (`epic-x`, `epic-x/EPIC.md`
/// or an absolute path). Relative names resolve under the gestion.
pub(crate) fn epica_nombrada(gestion: &Path, nombre: &str) -> PathBuf {
    let ruta = Path::new(nombre);
    let base = if ruta.is_absolute() {
        ruta.to_path_buf()
    } else {
        gestion.join(ruta)
    };
    if base.extension().is_some_and(|e| e == "md") {
        base
    } else {
        base.join("EPIC.md")
    }
}

/// The single warning for a legacy `focus/lines/`, or `None`.
pub(crate) fn aviso_lineas(foco: &Path) -> Option<String> {
    let lineas = foco.join("lines");
    lineas.is_dir().then(|| {
        format!(
            "[focus] {} is ignored: there is no line level; its directives live in the epic's EPIC.md.",
            relay_core::fs::ruta_externa(&lineas)
        )
    })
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

/// Project anchor plus the epic's, over an already-resolved focus dir.
pub(crate) fn ancla_en_foco(foco: &Path, epica: Option<&Path>) -> String {
    let mut avisos = Vec::new();
    let mut partes = Vec::new();
    if let Some(aviso) = aviso_lineas(foco) {
        avisos.push(aviso.trim_start_matches("[focus] ").to_string());
    }
    match proyecto_texto(foco) {
        Some((ruta, texto)) => partes.push(ancla_archivo(&ruta, &texto)),
        None => avisos.push(format!(
            "no {}: the project objective is not written down. Ask the PO for it.",
            foco.join("PROJECT.md").display()
        )),
    }
    if let Some(ruta) = epica {
        match leer(ruta) {
            None => avisos.push(format!(
                "no {}: the epic anchor is not written down.",
                ruta.display()
            )),
            Some(texto) => {
                let estado = relay_board::focus::header(&texto, "State").unwrap_or_default();
                if estado != "active" {
                    let estado_txt = if estado.is_empty() {
                        "without state"
                    } else {
                        &estado
                    };
                    avisos.push(format!(
                        "epic {:?} is {estado_txt}, not active.",
                        ruta.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ));
                }
                partes.push(ancla_archivo(ruta, &texto));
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

/// `anchor(root, epic)`: the project and, when given, the epic.
pub(crate) fn ancla(root: &Path, epica: Option<&Path>) -> String {
    if root.is_file() {
        let Some(texto) = leer(root) else {
            return format!(
                "[focus] {} not found. Ask the PO for the objective before any ticket.",
                root.display()
            );
        };
        return ancla_archivo(root, &texto);
    }
    ancla_en_foco(&dir_foco(root), epica)
}

fn cmd_anchor(args: &[String]) -> i32 {
    let mut path: Option<String> = None;
    let mut epica_arg: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--epic" => {
                epica_arg = args.get(i + 1).cloned();
                i += 2;
            }
            a if !a.starts_with('-') && path.is_none() => {
                path = Some(a.to_string());
                i += 1;
            }
            _ => return crate::salida::uso("uso: relay focus anchor PATH [--epic EPIC]"),
        }
    }
    let Some(p) = path else {
        return crate::salida::uso("uso: relay focus anchor PATH [--epic EPIC]");
    };
    let root = PathBuf::from(&p);
    let foco = dir_foco(&root);
    let gestion = gestion_del_foco(&foco);
    let epica = match epica_arg {
        Some(nombre) => Some(epica_nombrada(&gestion, &nombre)),
        None => epica_de(&root),
    };
    println!("{}", ancla(&root, epica.as_deref()));
    0
}

/// `reglas <gestion> ticket`: the `ticket`-only rules whole, from the
/// project and the active epics (the rows `relay ancla` only names).
fn cmd_reglas(args: &[String]) -> i32 {
    let (Some(ruta), Some(momento)) = (args.first(), args.get(1)) else {
        return crate::salida::uso("uso: relay focus reglas <gestion> ticket");
    };
    if momento != "ticket" || args.len() > 2 {
        return crate::salida::uso("uso: relay focus reglas <gestion> ticket");
    }
    let root = PathBuf::from(ruta);
    let foco = dir_foco(&root);
    let gestion = gestion_del_foco(&foco);
    let filas = crate::ancla::filas_reglas_ticket(&foco, &gestion);
    let texto = crate::ancla::texto_reglas_ticket(&filas);
    if !texto.is_empty() {
        println!("{texto}");
    }
    0
}

pub fn run(args: &[String]) -> i32 {
    let Some(sub) = args.first().map(String::as_str) else {
        return crate::salida::uso(USO);
    };
    match sub {
        "anchor" => cmd_anchor(&args[1..]),
        "check" => super::focus_revision::cmd_check(&args[1..]),
        "claim" => super::focus_escrituras::cmd_claim(&args[1..]),
        "archivar" => super::focus_escrituras::cmd_archivar(&args[1..]),
        "agregar" => super::focus_escrituras::cmd_agregar(&args[1..]),
        "resultados" => super::focus_resultados::cmd_resultados(&args[1..]),
        "resultado" => super::focus_resultados::cmd_resultado(&args[1..]),
        "reglas" => cmd_reglas(&args[1..]),
        _ => crate::salida::uso(USO),
    }
}
