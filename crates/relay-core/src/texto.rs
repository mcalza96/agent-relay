//! Word-character predicates (CONS-PRIMITIVAS): the single `es_palabra`
//! family every crate used to copy, in its three semantic variants.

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
