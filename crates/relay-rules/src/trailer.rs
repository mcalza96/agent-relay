//! PR-title close rules and sha validation (RUST-64).
//!
//! Pure half of `board/pr_close.py` (`declara_parte`, the `(parte n/m)`
//! rule) plus `SHA_RE`. The caller gathers the forge PR list and the declared
//! `## Partes` count. Spanish wording is kept byte-identical; there is no
//! `regex` crate in the workspace (RUST-00 freezes `Cargo.toml`), so the
//! small pattern is matched by hand.

/// `SHA_RE`: `[0-9a-fA-F]{7,40}` anchored at both ends.
#[must_use]
pub fn sha_valido(sha: &str) -> bool {
    (7..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A `(n, m)` digit-span pair plus the index past `)`.
type TramoParte = ((usize, usize), (usize, usize), usize);

/// Parse `(\s*digits\s*/\s*digits\s*)` at `bytes[i..]`; the digit spans.
fn parte_en(bytes: &[u8], mut j: usize) -> Option<TramoParte> {
    let salta = |j: &mut usize| {
        while *j < bytes.len() && bytes[*j].is_ascii_whitespace() {
            *j += 1;
        }
    };
    salta(&mut j);
    let n0 = j;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    let n1 = j;
    if n0 == n1 {
        return None;
    }
    salta(&mut j);
    if j >= bytes.len() || bytes[j] != b'/' {
        return None;
    }
    j += 1;
    salta(&mut j);
    let m0 = j;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    let m1 = j;
    if m0 == m1 {
        return None;
    }
    salta(&mut j);
    if j < bytes.len() && bytes[j] == b')' {
        Some(((n0, n1), (m0, m1), j))
    } else {
        None
    }
}

/// `(parte n/m)` anywhere in the title (`PARTE_RE`, case-insensitive).
/// `PARTE_RE` only skips literal spaces (`\s` in the pattern), like here.
fn busca_parte(titulo: &str) -> Option<(String, String)> {
    let bytes = titulo.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'(' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if titulo
            .get(j..j + 5)
            .is_none_or(|t| !t.eq_ignore_ascii_case("parte"))
        {
            i += 1;
            continue;
        }
        j += 5;
        if j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            if let Some(((n0, n1), (m0, m1), _)) = parte_en(bytes, j) {
                if let (Some(n), Some(m)) = (titulo.get(n0..n1), titulo.get(m0..m1)) {
                    return Some((n.to_string(), m.to_string()));
                }
            }
        }
        i += 1;
    }
    None
}

/// `declara_parte(titulo, ticket)`: the qualifier declared in the title, if
/// any. After an exact ticket match, the first `(...)` group; otherwise the
/// `(parte n/m)` mark, normalized.
#[must_use]
pub fn declara_parte(titulo: &str, ticket: &str) -> Option<String> {
    if let Some(resto) = titulo.strip_prefix(ticket) {
        if resto.is_empty() || resto.starts_with(':') || resto.starts_with(char::is_whitespace) {
            let mut r = resto;
            while r.starts_with(char::is_whitespace) {
                r = &r[r.chars().next().map_or(0, |c| c.len_utf8())..];
            }
            if let Some(dentro) = r.strip_prefix('(') {
                let fin = dentro.find(['(', ')'])?;
                if dentro.as_bytes().get(fin) == Some(&b')') {
                    let tramo = dentro[..fin].trim();
                    if !tramo.is_empty() {
                        return Some(tramo.to_string());
                    }
                }
            }
        }
    }
    let (n, m) = busca_parte(titulo)?;
    Some(format!("parte {n}/{m}"))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn sha_pide_hex_de_7_a_40() {
        assert!(sha_valido(&"a".repeat(40)));
        assert!(sha_valido("abc1234"));
        assert!(!sha_valido("abc123"));
        assert!(!sha_valido(&"a".repeat(41)));
        assert!(!sha_valido("xyz1234"));
    }

    #[test]
    fn declara_calificativo_y_parte() {
        assert_eq!(
            declara_parte("RUST-64 (parte 2/2): x", "RUST-64").as_deref(),
            Some("parte 2/2")
        );
        assert_eq!(
            declara_parte("RUST-64: x (parte 1/2)", "RUST-64").as_deref(),
            Some("parte 1/2")
        );
        assert_eq!(declara_parte("RUST-64: x", "RUST-64"), None);
    }
}
