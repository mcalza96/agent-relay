//! Owner citations and derived cells: `[decisión-dueño] M-NNN` kept verbatim.
#![forbid(unsafe_code)]

use super::{rechazo, Error, MAX_CELDA};

/// Find `[decisión-dueño] M-NNN` style citations and `decisiones/*.md` paths.
///
/// The workspace has no `regex` crate (RUST-00 freezes `Cargo.toml`), so the
/// two small patterns are matched by hand, in cell order.
#[must_use]
pub fn citas(texto: &str) -> Vec<String> {
    let bytes = texto.as_bytes();
    let mut salida = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            if let Some(fin) = fin_decision(&bytes[i..]) {
                if let Some(cita) = texto.get(i..i + fin) {
                    salida.push(cita.to_string());
                }
                i += fin.max(1);
            } else {
                i += 1;
            }
        } else if calza_decisiones(&bytes[i..]) {
            if let Some(fin) = fin_ruta(&bytes[i..]) {
                if let Some(cita) = texto.get(i..i + fin) {
                    salida.push(cita.to_string());
                }
                i += fin.max(1);
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    salida
}

fn es_o(bytes: &[u8]) -> Option<usize> {
    // `[oó]`, either case.
    if bytes.first() == Some(&b'o') || bytes.first() == Some(&b'O') {
        Some(1)
    } else if bytes.starts_with("ó".as_bytes()) || bytes.starts_with("Ó".as_bytes()) {
        Some(2)
    } else {
        None
    }
}

fn es_enie(bytes: &[u8]) -> Option<usize> {
    // `due[ñn]`: the owner's exception also matches a plain ASCII `n`.
    if bytes.starts_with("ñ".as_bytes()) || bytes.starts_with("Ñ".as_bytes()) {
        Some(2)
    } else if bytes.first() == Some(&b'n') || bytes.first() == Some(&b'N') {
        Some(1)
    } else {
        None
    }
}

fn calza_ascii_ci(hay: &[u8], quiero: &[u8]) -> bool {
    hay.len() >= quiero.len()
        && hay[..quiero.len()]
            .iter()
            .zip(quiero.iter())
            .all(|(&a, &b)| {
                a == b
                    || a.is_ascii_alphabetic()
                        && b.is_ascii_alphabetic()
                        && a.to_ascii_lowercase() == b
            })
}

/// End (exclusive) of a `[decisión-dueño] M-NNN` citation, if one opens here.
fn fin_decision(resto: &[u8]) -> Option<usize> {
    // `[decisi[oó]n-dueñ[ou]]\s*M-\d+`, case-insensitive.
    let mut p = 1usize;
    if !calza_ascii_ci(&resto[p..], b"decisi") {
        return None;
    }
    p += 6;
    p += es_o(&resto[p..])?;
    if !calza_ascii_ci(&resto[p..], b"n-due") {
        return None;
    }
    p += 5;
    p += es_enie(&resto[p..])?;
    if resto.get(p) != Some(&b'o')
        && resto.get(p) != Some(&b'O')
        && resto.get(p) != Some(&b'u')
        && resto.get(p) != Some(&b'U')
    {
        return None;
    }
    p += 1;
    if resto.get(p) != Some(&b']') {
        return None;
    }
    p += 1;
    while resto.get(p).is_some_and(|c| *c == b' ' || *c == b'\t') {
        p += 1;
    }
    if (resto.get(p) != Some(&b'm') && resto.get(p) != Some(&b'M'))
        || resto.get(p + 1) != Some(&b'-')
    {
        return None;
    }
    p += 2;
    let ini = p;
    while resto.get(p).is_some_and(u8::is_ascii_digit) {
        p += 1;
    }
    (p > ini).then_some(p)
}

fn calza_decisiones(resto: &[u8]) -> bool {
    calza_ascii_ci(resto, b"decisiones/")
}

/// Byte length of a `decisiones/….md` match: longest allowed run cut back to
/// the last `.md`, mirroring the greedy regex.
fn fin_ruta(resto: &[u8]) -> Option<usize> {
    if !calza_decisiones(resto) {
        return None;
    }
    let mut p = b"decisiones/".len();
    while p < resto.len()
        && (resto[p].is_ascii_alphanumeric()
            || resto[p] == b'_'
            || resto[p] == b'.'
            || resto[p] == b'/'
            || resto[p] == b'-')
    {
        p += 1;
    }
    let consumido = &resto[..p];
    // Greedy backtrack: last `.md` inside the run, not followed by a word char.
    let mut ultimo: Option<usize> = None;
    let mut q = 0;
    while q + 3 <= consumido.len() {
        if &consumido[q..q + 3] == b".md"
            && consumido
                .get(q + 3)
                .is_none_or(|&c| !(c.is_ascii_alphanumeric() || c == b'_'))
        {
            ultimo = Some(q + 3);
        }
        q += 1;
    }
    // Without a `.md` end there is no match (same as the regex).
    ultimo
}

/// A derived cell: `<estado> (auto: <motivo>) <hoy>`, citations kept.
pub fn texto_auto(
    derivado: &str,
    motivo: &str,
    hoy: &str,
    anterior: &str,
) -> Result<String, Error> {
    let mut texto = format!("{derivado} (auto: {motivo}) {hoy}");
    let mut vistas: Vec<String> = citas(&texto);
    for cita in citas(anterior) {
        if !vistas.contains(&cita) {
            vistas.push(cita.clone());
            texto.push(' ');
            texto.push_str(&cita);
        }
    }
    if texto.chars().count() > MAX_CELDA {
        return Err(rechazo(format!(
            "la celda de estado quedaría en {} caracteres (máximo {MAX_CELDA}); la historia va al reporte del ticket",
            texto.chars().count()
        )));
    }
    Ok(texto.replace('|', "\\|"))
}
