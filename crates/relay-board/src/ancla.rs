//! Project/line/PM anchor for `relay ancla` (RUST-ANCLA).
//!
//! Native port of `board/focus.py::anchor`/`anchor_pm`/`pm_lines` plus
//! `core/turn.py::ancla_texto`. Path resolution lives in
//! `super::ancla_ruta`, the PO line map in `super::ancla_mapa`; both are
//! re-exported here so `relay-cli` keeps a single import path.
//!
//! Byte parity notes: `str.strip("|")` is `trim_matches('|')`; Python
//! `len(s)` on a row is chars; `{x!r}` renders single-quoted.

use std::path::{Path, PathBuf};

use relay_core::entorno::Entorno;

pub use super::ancla_mapa::mapa_lineas;
pub use super::ancla_ruta::{
    absoluta, buzon_po, es_pm, focus_dir, leer, norma, raiz_gestion, raiz_pendientes, raiz_roles,
    Error, PROJECT,
};

/// Value of a `**Name:** value` line, or `None` (`board/focus.py::header`).
#[must_use]
pub fn encabezado(texto: &str, nombre: &str) -> Option<String> {
    let marca = format!("**{nombre}:**");
    for linea in texto.lines() {
        if let Some(resto) = linea.strip_prefix(&marca) {
            return Some(resto.trim().to_string());
        }
    }
    None
}

/// `**State:**` value, or `None`.
#[must_use]
pub fn estado(texto: &str) -> Option<String> {
    encabezado(texto, "State")
}

/// End of the anchor: `## Archived` or a legacy `## Log` line.
///
/// Single home of the `ancla`/`focus` homonym (NR-HOMONIMOS-A1): the marker
/// is machine-written in this exact form (`foco_mantener` writes
/// `"\n## Archived\n\n"`), so indented, `###`-deep or lowercase variants
/// do not split the anchor.
pub(crate) fn es_fin_ancla(linea: &str) -> bool {
    let Some(resto) = linea.strip_prefix("##") else {
        return false;
    };
    let Some(primero) = resto.chars().next() else {
        return false;
    };
    if !primero.is_whitespace() {
        return false;
    }
    matches!(resto.trim(), "Archived" | "Log")
}

/// Every line above `## Archived` (`board/focus.py::anchor_lines`).
#[must_use]
pub fn lineas_ancla(texto: &str) -> Vec<&str> {
    let lineas: Vec<&str> = texto.lines().collect();
    let fin = lineas
        .iter()
        .position(|l| es_fin_ancla(l))
        .unwrap_or(lineas.len());
    lineas[..fin].to_vec()
}

/// `<!-- path -->` plus the anchor, trailing whitespace stripped.
#[must_use]
pub fn texto_ancla(path: &Path, texto: &str) -> String {
    format!(
        "<!-- {} -->\n{}",
        path.display(),
        lineas_ancla(texto).join("\n").trim_end()
    )
}

/// Lines of a mailbox from the `focus/lines` registry
/// (`board/focus.py::pm_lines`). A declared `**PM:**` wins; without one,
/// the file named like the mailbox (or its line suffix) counts.
#[must_use]
pub fn lineas_pm(foco: &Path, buzon: &str) -> Vec<String> {
    let mut archivos: Vec<PathBuf> = Vec::new();
    if let Ok(entradas) = std::fs::read_dir(foco.join("lines")) {
        for entrada in entradas.flatten() {
            let ruta = entrada.path();
            if ruta.extension().is_some_and(|e| e == "md")
                && !ruta
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                archivos.push(ruta);
            }
        }
    }
    archivos.sort();
    let mut declaradas = Vec::new();
    let mut por_nombre = Vec::new();
    for ruta in &archivos {
        let Some(nombre) = ruta.file_stem().and_then(|n| n.to_str()) else {
            continue;
        };
        let contenido = leer(ruta).ok().flatten().unwrap_or_default();
        let pm = pm_declarado(&contenido);
        if let Some(declarado) = pm {
            if declarado == buzon {
                declaradas.push(nombre.to_string());
            }
        } else if buzon == nombre || buzon.ends_with(&format!("-{nombre}")) {
            por_nombre.push(nombre.to_string());
        }
    }
    if declaradas.is_empty() {
        por_nombre
    } else {
        declaradas
    }
}

/// `**PM:** <buzon>` header of a line file, or `None`.
fn pm_declarado(texto: &str) -> Option<String> {
    for linea in texto.lines() {
        if let Some(resto) = linea.strip_prefix("**PM:**") {
            let valor: String = resto
                .chars()
                .skip_while(|c| c.is_whitespace())
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.' || *c == '-')
                .collect();
            if !valor.is_empty() {
                return Some(valor);
            }
            return None;
        }
    }
    None
}

/// Anchors a PM of `lineas` must hold (`board/focus.py::anchor`).
/// `raiz` is a folder with `PROJECT.md` and `lines/*.md`, or a single
/// focus file. Never raises: problems come back as `[focus]` warnings.
pub fn ancla(ent: &dyn Entorno, raiz: &Path, lineas: &[String]) -> Result<String, Error> {
    if !raiz.is_dir() {
        return match leer(raiz)? {
            None => Ok(format!(
                "[focus] {} not found. Ask the PO for the objective before any ticket.",
                raiz.display()
            )),
            Some(texto) => Ok(texto_ancla(raiz, &texto)),
        };
    }
    let foco = focus_dir(ent, raiz)?;
    ancla_en(&foco, lineas)
}

/// Anchor over an already-resolved focus dir (pure part of `anchor`).
pub fn ancla_en(foco: &Path, lineas: &[String]) -> Result<String, Error> {
    let mut avisos = Vec::new();
    let mut partes = Vec::new();
    let proyecto = foco.join(PROJECT);
    match leer(&proyecto)? {
        None => avisos.push(format!(
            "[focus] no {}: the project objective is not written down. Ask the PO for it.",
            proyecto.display()
        )),
        Some(texto) => partes.push(texto_ancla(&proyecto, &texto)),
    }
    for linea in lineas {
        let ruta = foco.join("lines").join(format!("{linea}.md"));
        match leer(&ruta)? {
            None => avisos.push(format!(
                "[focus] no {}: line '{linea}' has no focus yet. Copy templates/FOCUS.md there \
                 and write the PO's words as D-1.",
                ruta.display()
            )),
            Some(texto) => {
                let actual = estado(&texto);
                if actual.as_deref() != Some("active") {
                    avisos.push(format!(
                        "[focus] line '{linea}' is {}, not active.",
                        actual.as_deref().unwrap_or("without state")
                    ));
                }
                partes.push(texto_ancla(&ruta, &texto));
            }
        }
    }
    avisos.extend(partes);
    Ok(avisos.join("\n\n"))
}

/// The anchor of the turn: project, and its line when the environment
/// gives one (`core/turn.py::ancla_texto` over `board/focus.py`).
pub fn texto_turno(
    ent: &dyn Entorno,
    proyecto: &Path,
    buzon: &str,
    linea: Option<&str>,
    po: &str,
) -> Result<String, Error> {
    let foco = focus_dir(ent, proyecto)?;
    if let Some(linea) = linea {
        return ancla_en(&foco, &[linea.to_string()]);
    }
    if es_pm(buzon, po) {
        return ancla_pm(ent, proyecto, &foco, buzon, po);
    }
    ancla_en(&foco, &[])
}

/// The anchors of a mailbox: project plus its lines
/// (`board/focus.py::anchor_pm`).
pub fn ancla_pm(
    ent: &dyn Entorno,
    raiz: &Path,
    foco: &Path,
    buzon: &str,
    po: &str,
) -> Result<String, Error> {
    let es_po = buzon == po;
    let lineas: Vec<String> = if es_po {
        Vec::new()
    } else {
        lineas_pm(foco, buzon)
    };
    if lineas.is_empty() {
        let base = ancla_en(foco, &[])?;
        let mapa = if es_po {
            mapa_lineas(ent, raiz, foco)?
        } else {
            String::new()
        };
        if !mapa.is_empty() {
            return Ok(format!("{base}\n\n{mapa}"));
        }
        return Ok(format!(
            "[focus] {buzon} no tiene línea: agrega `**PM:** {buzon}` a su archivo en \
             focus/lines/ o pide al PO que la cree.\n\n{base}"
        ));
    }
    ancla_en(foco, &lineas)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn fin_ancla_solo_marca_exacta() {
        assert!(es_fin_ancla("## Archived"));
        assert!(es_fin_ancla("## Log"));
        assert!(es_fin_ancla("## Archived  "));
        assert!(!es_fin_ancla("## archived"));
        assert!(!es_fin_ancla("##Archived"));
        assert!(!es_fin_ancla("### Archived"));
        assert!(!es_fin_ancla("  ## Archived"));
        assert!(!es_fin_ancla("## Archive"));
        assert_eq!(lineas_ancla("a\n## Archived\nb"), vec!["a"]);
    }
}
