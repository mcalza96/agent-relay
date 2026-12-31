//! Text primitives (CONS-PRIMITIVAS): the single `es_palabra`
//! family every crate used to copy, in its three semantic variants, and
//! the one-line motive `primera_linea` and the 12-char sha `corto`.

/// `shlex.quote`: quotes only when the text needs it (POSIX single quotes,
/// so nothing inside is expanded).
#[must_use]
pub fn citar(texto: &str) -> String {
    let seguro = !texto.is_empty()
        && texto
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@%+=:,./-_".contains(&b));
    if seguro {
        texto.to_string()
    } else {
        format!("'{}'", texto.replace('\'', "'\\''"))
    }
}

/// Word char for token-boundary scans: alphanumeric (Unicode) or `_`.
#[must_use]
pub fn es_palabra(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// ASCII byte variant for byte-slice scans: `is_ascii_alphanumeric` or `_`.
/// Kept distinct from [`es_palabra`]: a non-ASCII byte is not a word byte.
#[must_use]
pub fn es_palabra_ascii(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Extended variant for shell-token scans: [`es_palabra`] plus `.` and `-`,
/// so dotted/dashed names stay one token.
#[must_use]
pub fn es_palabra_extendida(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '-')
}

/// First line of a trimmed detail (a gate, git or policy message), or
/// `vacio` when there is none: the one-line motive notices and queue rows
/// carry.
#[must_use]
pub fn primera_linea(t: &str, vacio: &str) -> String {
    t.trim()
        .lines()
        .next()
        .filter(|l| !l.is_empty())
        .unwrap_or(vacio)
        .to_string()
}

/// The first 12 bytes of a sha (or the whole text when shorter), as every
/// message shows it.
#[must_use]
pub fn corto(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

/// Line endings as LF: CRLF and lone CR become LF, so the same text
/// checked out with CRLF (`core.autocrlf=true`, the Windows default)
/// compares and hashes equal to the LF original.
#[must_use]
pub fn normalizar_finales(texto: &str) -> String {
    texto.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn crlf_y_cr_pasan_a_lf() {
        assert_eq!(normalizar_finales("a\r\nb\rc\n"), "a\nb\nc\n");
        assert_eq!(normalizar_finales("\r\n\r"), "\n\n");
        assert_eq!(normalizar_finales("sin finales"), "sin finales");
        assert_eq!(normalizar_finales("ya\nlf\n"), "ya\nlf\n");
    }
}
