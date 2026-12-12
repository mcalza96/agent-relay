//! Line scanners without a regex crate: mirrors of the Python `re` uses.
//!
//! `ASSERTION`, `_PRIVADO` and `_IMPORT_PRIVADO` become byte scans with the
//! same word-boundary semantics; import aliases and statement counts come
//! from one small tokenizer (Python-grammar subset, no external parser:
//! tickets may not touch the workspace manifest).

/// Left boundary: start or non-word char before `i`.
fn borde_izq(bytes: &[u8], i: usize) -> bool {
    i == 0 || !relay_core::texto::es_palabra_ascii(bytes[i - 1])
}

/// Right boundary at `i` (first char after the match).
fn borde_der(bytes: &[u8], i: usize) -> bool {
    i >= bytes.len() || !relay_core::texto::es_palabra_ascii(bytes[i])
}

/// Mirror of `ASSERTION = \b(assert\w*|expect)\s*[.(]|\.should\b|\bassert\s`.
pub fn es_afirmacion(linea: &str) -> bool {
    let b = linea.as_bytes();
    let mut i = 0;
    while i < b.len() {
        // `\.should\b`
        if b[i] == b'.' && linea[i + 1..].starts_with("should") && borde_der(b, i + 7) {
            return true;
        }
        // `\bassert\s`
        if b[i..].starts_with(b"assert") && borde_izq(b, i) {
            let j = i + 6;
            if j < b.len() && (b[j] as char).is_whitespace() {
                return true;
            }
            // `\b(assert\w*|expect)\s*[.(]`
            let mut j = i + 6;
            while j < b.len() && relay_core::texto::es_palabra_ascii(b[j]) {
                j += 1;
            }
            let mut k = j;
            while k < b.len() && (b[k] as char).is_whitespace() {
                k += 1;
            }
            if borde_izq(b, i) && k < b.len() && (b[k] == b'.' || b[k] == b'(') {
                return true;
            }
        }
        if b[i..].starts_with(b"expect") && borde_izq(b, i) {
            let mut j = i + 6;
            while j < b.len() && relay_core::texto::es_palabra_ascii(b[j]) {
                j += 1;
            }
            let mut k = j;
            while k < b.len() && (b[k] as char).is_whitespace() {
                k += 1;
            }
            if k < b.len() && (b[k] == b'.' || b[k] == b'(') {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// All `_PRIVADO` matches of one added line: `(nombre, coincidencia)`.
/// Pattern: `\b([a-z_]\w*)\._[a-z]\w*`.
pub fn accesos_en_linea(linea: &str) -> Vec<(String, String)> {
    let b = linea.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i + 3 < b.len() {
        if b[i] == b'.' && b[i + 1] == b'_' && b[i + 2].is_ascii_lowercase() {
            let mut a = i;
            while a > 0 && relay_core::texto::es_palabra_ascii(b[a - 1]) {
                a -= 1;
            }
            let nombre = &linea[a..i];
            if !nombre.is_empty()
                && (nombre.as_bytes()[0].is_ascii_lowercase() || nombre.as_bytes()[0] == b'_')
                && borde_izq(b, a)
            {
                let mut j = i + 2;
                while j < b.len() && relay_core::texto::es_palabra_ascii(b[j]) {
                    j += 1;
                }
                out.push((nombre.to_string(), linea[a..j].to_string()));
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// The `import ...` tail of one added line (`_IMPORT_PRIVADO` group 1).
/// Pattern per line: `\bfrom\s+[\w.]+\s+import\s+([^#\n]+)`.
pub fn cola_import(linea: &str) -> Option<String> {
    let b = linea.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i..].starts_with(b"from")
            && borde_izq(b, i)
            && (i + 4 >= b.len() || (b[i + 4] as char).is_whitespace())
        {
            let mut j = i + 4;
            while j < b.len() && (b[j] as char).is_whitespace() {
                j += 1;
            }
            let k = j;
            while j < b.len() && (relay_core::texto::es_palabra_ascii(b[j]) || b[j] == b'.') {
                j += 1;
            }
            if j == k {
                i += 1;
                continue;
            }
            let mut l = j;
            while l < b.len() && (b[l] as char).is_whitespace() {
                l += 1;
            }
            if l + 6 <= b.len()
                && &b[l..l + 6] == b"import"
                && (l + 6 >= b.len() || (b[l + 6] as char).is_whitespace())
            {
                let mut m = l + 6;
                while m < b.len() && (b[m] as char).is_whitespace() {
                    m += 1;
                }
                let cola: String = linea[m..].split('#').next().unwrap_or("").to_string();
                if cola.trim().is_empty() {
                    return None;
                }
                return Some(cola);
            }
            i = j;
            continue;
        }
        i += 1;
    }
    None
}

/// Split a comma list ignoring top-level parentheses (import name lists).
pub fn partir_nombres(cola: &str) -> Vec<String> {
    let limpio = cola.trim().trim_start_matches('(').trim_end_matches(')');
    let mut partes = vec![];
    let mut honda = 0i32;
    let mut actual = String::new();
    for c in limpio.chars() {
        match c {
            '(' => {
                honda += 1;
                actual.push(c);
            }
            ')' => {
                honda -= 1;
                actual.push(c);
            }
            ',' if honda == 0 => {
                partes.push(actual.trim().to_string());
                actual.clear();
            }
            _ => actual.push(c),
        }
    }
    if !actual.trim().is_empty() {
        partes.push(actual.trim().to_string());
    }
    partes
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn afirmacion_casos() {
        assert!(es_afirmacion("    assert 1 == 1"));
        assert!(es_afirmacion("self.assertEqual(a, b)"));
        assert!(es_afirmacion("expect(x).toBe(1)"));
        assert!(es_afirmacion("rule.should(matter)"));
        assert!(es_afirmacion("assertX(1)"));
        assert!(!es_afirmacion("x = 1"));
        assert!(!es_afirmacion("desassertificar = 1"));
        assert!(!es_afirmacion("assertion = True"));
    }

    #[test]
    fn accesos_casos() {
        assert_eq!(
            accesos_en_linea("VALOR = g._oculto(1)"),
            vec![("g".to_string(), "g._oculto".to_string())]
        );
        assert!(accesos_en_linea("x = 1").is_empty());
        assert!(accesos_en_linea("A._B").is_empty());
    }

    #[test]
    fn cola_import_casos() {
        assert_eq!(
            cola_import("from gate.runner import _oculto, otro").as_deref(),
            Some("_oculto, otro")
        );
        assert!(cola_import("import gate.runner").is_none());
        assert_eq!(partir_nombres("a, b as c"), vec!["a", "b as c"]);
    }
}
