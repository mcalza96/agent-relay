//! Limpieza del texto generado (REGISTRO-TRAS-MERGE A).
//!
//! `limpiar` implementa las tres expresiones de Python a mano, en el mismo
//! orden (UUID, sesión, ruta) y con el mismo colapso de blancos. Sin `regex`
//! (el workspace no la trae y no se toca).

/// This file, as the workspace names it: part of the generator.
pub(crate) const FUENTE: &str = file!();

fn es_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

/// Quita un UUID `8-4-4-4-12` con frontera de palabra, como `\b…\b`.
fn sin_uuid(texto: &str) -> String {
    let b = texto.as_bytes();
    let mut out = String::with_capacity(texto.len());
    let mut i = 0;
    while i < b.len() {
        let resto = &b[i..];
        let es_uuid = resto.len() >= 36
            && resto[..8].iter().all(|c| es_hex(*c))
            && resto[8] == b'-'
            && resto[9..13].iter().all(|c| es_hex(*c))
            && resto[13] == b'-'
            && resto[14..18].iter().all(|c| es_hex(*c))
            && resto[18] == b'-'
            && resto[19..23].iter().all(|c| es_hex(*c))
            && resto[23] == b'-'
            && resto[24..36].iter().all(|c| es_hex(*c))
            && (i == 0 || !relay_core::texto::es_palabra_ascii(b[i - 1]))
            && (i + 36 >= b.len() || !relay_core::texto::es_palabra_ascii(b[i + 36]));
        if es_uuid {
            i += 36;
        } else {
            // Copia un carácter UTF-8 completo.
            let c = texto[i..].chars().next().unwrap_or('\0');
            out.push(c);
            i += c.len_utf8().max(1);
        }
    }
    out
}

/// Quita `ses_<id>` con frontera inicial, como `\bses_[A-Za-z0-9_-]+\b`.
fn sin_sesion(texto: &str) -> String {
    let b = texto.as_bytes();
    let mut out = String::with_capacity(texto.len());
    let mut i = 0;
    while i < b.len() {
        let resto = &b[i..];
        let marca = resto.len() > 4
            && resto.starts_with(b"ses_")
            && (i == 0 || !relay_core::texto::es_palabra_ascii(b[i - 1]));
        if marca {
            let mut j = i + 4;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || b[j] == b'-') {
                j += 1;
            }
            if j > i + 4 {
                i = j;
                continue;
            }
        }
        let c = texto[i..].chars().next().unwrap_or('\0');
        out.push(c);
        i += c.len_utf8().max(1);
    }
    out
}

fn inicio_ruta(b: &[u8]) -> Option<usize> {
    for prefijo in ["/Users", "/home", "/private", "/var/folders"] {
        if b.starts_with(prefijo.as_bytes()) {
            return Some(prefijo.len());
        }
    }
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
        return Some(3);
    }
    None
}

fn fin_ruta(c: char) -> bool {
    !(c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ';' | ')' | ','))
}

/// Quita rutas de máquina (`/Users…`, `/home…`, `/private…`,
/// `/var/folders…`, `X:\…`) hasta el blanco o signo, como en Python.
fn sin_rutas(texto: &str) -> String {
    let mut out = String::with_capacity(texto.len());
    let mut resto = texto;
    while !resto.is_empty() {
        let b = resto.as_bytes();
        if inicio_ruta(b).is_some() {
            let mut fin = 0;
            for c in resto.chars() {
                if !fin_ruta(c) {
                    break;
                }
                fin += c.len_utf8();
            }
            resto = &resto[fin..];
        } else {
            let c = resto.chars().next().unwrap_or('\0');
            out.push(c);
            resto = &resto[c.len_utf8().max(1)..];
        }
    }
    out
}

/// Texto de la fuente sin IDs de sesión, rutas de máquina ni buzones.
#[must_use]
pub fn limpiar(texto: &str) -> String {
    sin_rutas(&sin_sesion(&sin_uuid(texto)))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
