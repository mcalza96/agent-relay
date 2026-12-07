//! The «Decisiones fuera del ticket» of the registered round (RUST-66 B):
//! ports `register._decisiones_entrega` and `state._reporte`.

use std::path::{Path, PathBuf};

/// Section title the dev writes in the report (`state.DECISIONES`).
pub const DECISIONES: &str = "Decisiones fuera del ticket";

/// `^#{n,m}` followed by `\s`: the heading level of a line, if any.
fn nivel(linea: &str, max: usize) -> Option<usize> {
    let n = linea.chars().take_while(|c| *c == '#').count();
    (n >= 1 && n <= max && linea[n..].starts_with(char::is_whitespace)).then_some(n)
}

/// `(start, content)` of every decisions section.
fn secciones(texto: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut pos = 0;
    let lineas: Vec<(usize, &str)> = texto
        .split_inclusive('\n')
        .map(|l| {
            let p = pos;
            pos += l.len();
            (p, l)
        })
        .collect();
    for (k, (inicio, linea)) in lineas.iter().enumerate() {
        let Some(sin_salto) = linea.strip_suffix('\n') else {
            continue;
        };
        let hashes = sin_salto.chars().take_while(|c| *c == '#').count();
        if !(2..=4).contains(&hashes) || sin_salto[hashes..].trim() != DECISIONES {
            continue;
        }
        let cuerpo: String = lineas[k + 1..]
            .iter()
            .take_while(|(_, l)| nivel(l, 4).is_none())
            .map(|(_, l)| *l)
            .collect();
        out.push((*inicio, cuerpo));
    }
    out
}

fn contenido(cuerpo: &str) -> Option<String> {
    let una: String = cuerpo
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(600)
        .collect();
    let base = una.to_lowercase();
    let base = base.strip_suffix('.').unwrap_or(&base);
    if una.is_empty() || base == "ninguna" || base == "ninguno" {
        return None;
    }
    Some(una)
}

/// The decisions of the round of the registered head, and whether that
/// round was identified (AVISOS-VIEJOS). A SHA mark (full or prefix) picks
/// the `## ` block it is in; without a mark, or a mark in the preamble, the
/// first section counts. Without a report: `(None, true)`.
pub fn decisiones(texto: Option<&str>, shas: &[&str]) -> (Option<String>, bool) {
    let Some(texto) = texto else {
        return (None, true);
    };
    let decs = secciones(texto);
    let Some(primera) = decs.first() else {
        return (None, true);
    };
    let mut marcas = Vec::new();
    for sha in shas.iter().filter(|s| s.len() >= 7) {
        marcas.extend([*sha, &sha[..sha.len().min(12)], &sha[..7]]);
    }
    if let Some(pos) = marcas.iter().filter_map(|m| texto.find(m)).min() {
        let mut cortes = vec![0];
        let mut p = 0;
        for l in texto.split_inclusive('\n') {
            if l.starts_with("##") && l[2..].starts_with(char::is_whitespace) {
                cortes.push(p);
            }
            p += l.len();
        }
        cortes.push(texto.len());
        let i = (0..cortes.len() - 1)
            .filter(|j| cortes[*j] <= pos)
            .max()
            .unwrap_or(0);
        if i > 0 {
            let (desde, hasta) = (cortes[i], cortes[i + 1]);
            return match decs.iter().find(|(s, _)| desde <= *s && *s < hasta) {
                Some((_, c)) => (contenido(c), true),
                None => (None, false),
            };
        }
    }
    (contenido(&primera.1), true)
}

/// The report of the request's ticket (`state._reporte`), if the ticket
/// exists in management: `<epic>/reports/<ticket>.md`.
pub fn ruta_reporte(entry: &serde_json::Value) -> Option<PathBuf> {
    let texto = |k: &str| {
        entry
            .get(k)
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let gestion = Path::new(texto("gestion")?);
    let ticket = texto("ticket")
        .map(str::to_string)
        .or_else(|| texto("id").map(|i| i.split("--").next().unwrap_or(i).to_string()))?;
    let tk = crate::merge_encolar::ruta_ticket(gestion, &ticket)?;
    Some(tk.parent()?.parent()?.join("reports").join(tk.file_name()?))
}
