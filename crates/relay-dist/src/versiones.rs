//! Installed/release version reading for `relay update`
//! (UPDATE-COMPLETO), split out of [`super::update`] by the 400-line
//! cap. The installed version comes from the installed binary's own
//! `--version` (the same track as the release tag), falling back to
//! the `SKILL.md` frontmatter.

use std::cmp::Ordering;
use std::path::Path;

/// Short version of a release tag (`v0.3.0` → `0.3.0`).
#[must_use]
pub fn version_de_tag(tag: &str) -> String {
    let tag = tag.trim();
    tag.strip_prefix('v').unwrap_or(tag).to_string()
}

/// Numeric dotted compare (`0.10.0 > 0.9.9`); a non-numeric segment
/// counts as 0 and a missing segment as 0.
#[must_use]
pub fn compara_versiones(a: &str, b: &str) -> Ordering {
    let seg = |s: &str| {
        s.split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let (x, y) = (seg(a), seg(b));
    for i in 0..x.len().max(y.len()) {
        let orden = x
            .get(i)
            .copied()
            .unwrap_or(0)
            .cmp(&y.get(i).copied().unwrap_or(0));
        if orden != Ordering::Equal {
            return orden;
        }
    }
    Ordering::Equal
}

/// Version declared by the installed tree: its own binary's
/// `--version` first (the same track as the release tag), else the
/// `SKILL.md` frontmatter version.
#[must_use]
pub fn version_instalada(skill: &Path) -> Option<String> {
    let binario = relay_core::fs::ruta_programa_instalado(skill);
    if let Ok(salida) = std::process::Command::new(&binario)
        .arg("--version")
        .output()
    {
        if salida.status.success() {
            let texto = String::from_utf8_lossy(&salida.stdout);
            for token in texto.split_whitespace() {
                let token = token.strip_prefix('v').unwrap_or(token);
                if token.contains('.') && token.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    return Some(token.to_string());
                }
            }
        }
    }
    let texto = std::fs::read_to_string(skill.join("SKILL.md")).ok()?;
    let mut dentro = false;
    for linea in texto.lines() {
        let linea = linea.trim();
        if linea == "---" {
            if dentro {
                break;
            }
            dentro = true;
            continue;
        }
        if dentro {
            if let Some(valor) = linea.strip_prefix("version:") {
                let valor = valor.trim().trim_matches('"').trim_matches('\'').trim();
                if !valor.is_empty() {
                    return Some(valor.to_string());
                }
            }
        }
    }
    None
}
