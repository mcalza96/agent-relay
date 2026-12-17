//! The assertion-line scanner (`ASSERTION`): the single owner, read by the
//! presign and by the gate's lock scan.

fn es_borde(palabra: u8) -> bool {
    !(palabra.is_ascii_alphanumeric() || palabra == b'_')
}

/// Index by bytes: `i` walks every byte, so slicing the `str` at `i` panics
/// inside a multi-byte char (`·`, M-6490). `j` stops at a lead byte, a boundary.
/// `ASSERTION = \b(assert\w*|expect)\s*[.(]|\.should\b|\bassert\s`.
pub fn es_afirmacion(linea: &str) -> bool {
    let bytes = linea.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'.'
            && bytes[i + 1..].starts_with(b"should")
            && (i == 0 || es_borde(bytes[i - 1]))
        {
            let fin = i + 1 + "should".len();
            if fin >= bytes.len() || es_borde(bytes[fin]) {
                return true;
            }
        }
        let largo = if bytes[i..].starts_with(b"assert") || bytes[i..].starts_with(b"expect") {
            6
        } else {
            0
        };
        if largo > 0 && (i == 0 || es_borde(bytes[i - 1])) {
            let mut j = i + largo;
            while j < bytes.len() && !es_borde(bytes[j]) {
                j += 1;
            }
            let resto = linea[j..].trim_start();
            if resto.starts_with('(') || resto.starts_with('.') {
                return true;
            }
            // Bare `assert <expr>`: the space is the separator, so it must be
            // read before trimming (`\bassert\s` in Python).
            if largo == 6
                && j == i + 6
                && bytes[i..i + 6] == *b"assert"
                && linea[j..].chars().next().is_some_and(|c| c.is_whitespace())
            {
                return true;
            }
        }
        i += 1;
    }
    false
}
