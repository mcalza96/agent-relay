//! Command and rule normalization (RUST-84B).
//!
//! [`normalizar_comando`] gives the abstract shape of a command (worktree and
//! absolute paths become `<wt>`); [`normalizar_clave_bloqueo`] gives the
//! single point for the `bloqueo_guard` key (the guard rule, never the
//! command). Both mirror `scripts/core/signatures.py` without regex: the
//! workspace pins its dependencies (RUST-00) and carries no regex crate.
#![forbid(unsafe_code)]

use super::sha1;

/// Absolute prefixes the Python `_ABS` pattern covers, longest first so the
/// earliest position wins exactly like the alternation order.
const ABSOLUTAS: &[&str] = &["/private/tmp", "/tmp", "/Users", "/home"];

/// Whether the char splits tokens for the Python `[^\s'"]` classes.
fn es_corte(c: char) -> bool {
    c.is_whitespace() || c == '\'' || c == '"'
}

/// Replaces every `[^\s'"]*\.scrum-worktrees/[^\s'"]*` span with `<wt>`,
/// then the same for each absolute prefix, then collapses whitespace and
/// caps at 200 chars (Python slices chars, not bytes).
pub fn normalizar_comando(cmd: &str) -> String {
    let tras_wt = reemplazar_marca(cmd, ".scrum-worktrees/");
    let mut salida = tras_wt;
    for prefijo in ABSOLUTAS {
        salida = reemplazar_prefijo(&salida, prefijo);
    }
    let mut colapsado = String::with_capacity(salida.len());
    let mut en_blanco = true;
    for c in salida.chars() {
        if c.is_whitespace() {
            if !en_blanco {
                colapsado.push(' ');
                en_blanco = true;
            }
        } else {
            colapsado.push(c);
            en_blanco = false;
        }
    }
    let recortado = colapsado.trim();
    recortado.chars().take(200).collect()
}

/// Scans for `marca`, extends left/right while the char is not a cut, and
/// splices `<wt>` over each span (left-to-right, non-overlapping, like
/// `re.sub`).
fn reemplazar_marca(texto: &str, marca: &str) -> String {
    let marca: Vec<char> = marca.chars().collect();
    let letras: Vec<char> = texto.chars().collect();
    let mut segmentos: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i + marca.len() <= letras.len() {
        if letras[i..i + marca.len()] == marca[..] {
            let mut izquierda = i;
            while izquierda > 0 && !es_corte(letras[izquierda - 1]) {
                izquierda -= 1;
            }
            let mut derecha = i + marca.len();
            while derecha < letras.len() && !es_corte(letras[derecha]) {
                derecha += 1;
            }
            segmentos.push((izquierda, derecha));
            i = derecha;
        } else {
            i += 1;
        }
    }
    let mut salida = String::new();
    let mut pos = 0;
    for (izquierda, derecha) in segmentos {
        salida.extend(letras[pos..izquierda].iter());
        salida.push_str("<wt>");
        pos = derecha;
    }
    salida.extend(letras[pos..].iter());
    salida
}

/// Replaces every `prefijo[^\s'"]*` span with `<wt>`, earliest position wins.
fn reemplazar_prefijo(texto: &str, prefijo: &str) -> String {
    let mut salida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(pos) = resto.find(prefijo) {
        let fin_rel = resto[pos + prefijo.len()..]
            .find(es_corte)
            .map_or(resto.len(), |i| pos + prefijo.len() + i);
        salida.push_str(&resto[..pos]);
        salida.push_str("<wt>");
        resto = &resto[fin_rel..];
    }
    salida.push_str(resto);
    salida
}

/// The single point for the `bloqueo_guard` key: the guard rule, or
/// `sin-regla` when no valid rule can be extracted (an old-line fragment or
/// an invented rule never becomes a key).
pub fn normalizar_clave_bloqueo(regla: &str) -> String {
    let mut colapsado = String::with_capacity(regla.len());
    let mut en_blanco = true;
    for c in regla.chars() {
        if c.is_whitespace() {
            if !en_blanco {
                colapsado.push(' ');
                en_blanco = true;
            }
        } else {
            colapsado.push(c);
            en_blanco = false;
        }
    }
    let clave = colapsado.trim();
    let mut letras = clave.chars();
    let primera = letras.next();
    if clave.chars().count() < 2
        || !matches!(primera, Some(c) if c.is_ascii_alphanumeric())
        || !clave
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return "sin-regla".to_string();
    }
    clave.to_string()
}

/// `sha1(output)` hex digest, first 8 chars: the repetition observation id.
pub fn obs_id(salida: &str) -> String {
    super::sha1::hexadecimal(&sha1::digiere(salida.as_bytes()))[..8].to_string()
}
