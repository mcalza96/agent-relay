//! Ticket-id recognizer: the single `[A-Z]+[0-9]*(-[A-Z0-9]+)*` shape.
//!
//! [`largo_id`] is the prefix recognizer extraction callers share;
//! [`es_id`] is the whole-string validator (the board registration rule:
//! at least one hyphen group and nothing after the id).

/// Scan a ticket-id prefix in `bytes`: `(length, hyphen groups)`.
///
/// `None` when the first byte is not an uppercase ASCII letter. A `-`
/// not followed by `[A-Z0-9]` ends the prefix before the dash, so the
/// length is the longest valid prefix (`T-RUST-` scans as `T-RUST`).
fn escaneo(bytes: &[u8]) -> Option<(usize, usize)> {
    if !bytes.first().is_some_and(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let mut j = 0;
    while j < bytes.len() && bytes[j].is_ascii_uppercase() {
        j += 1;
    }
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    let mut grupos = 0;
    while bytes.get(j) == Some(&b'-') {
        let grupo = bytes[j + 1..]
            .iter()
            .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            .count();
        if grupo == 0 {
            break;
        }
        j += 1 + grupo;
        grupos += 1;
    }
    Some((j, grupos))
}

/// Bytes occupied by the ticket id at the start of `bytes`, if any.
///
/// The hyphen tail is optional here (`PRED` scans as 4); callers that
/// only count hyphenated ids check their slice for `-`.
#[must_use]
pub fn largo_id(bytes: &[u8]) -> Option<usize> {
    escaneo(bytes).map(|(j, _)| j)
}

/// Whether `texto` is exactly one ticket id: a [`largo_id`] prefix with
/// at least one hyphen group covering the whole string.
#[must_use]
pub fn es_id(texto: &str) -> bool {
    escaneo(texto.as_bytes()).is_some_and(|(j, grupos)| grupos > 0 && j == texto.len())
}

#[cfg(test)]
mod tests {
    use super::{es_id, largo_id};

    #[test]
    fn ticket_id_table() {
        // (input, largo_id, es_id)
        let casos: &[(&str, Option<usize>, bool)] = &[
            ("T-RUST-04Q2", Some(11), true),
            ("NR-CLI-MAPA", Some(11), true),
            ("A1", Some(2), false),
            ("X-", Some(1), false),
            ("-X", None, false),
            ("t-rust", None, false),
            ("T--A", Some(1), false),
            // Trailing dash: valid prefix, whole-string invalid.
            ("T-RUST-", Some(6), false),
            // Bare head: prefix only, never a whole-string id.
            ("PRED", Some(4), false),
        ];
        for (texto, largo, valido) in casos {
            assert_eq!(largo_id(texto.as_bytes()), *largo, "{texto}");
            assert_eq!(es_id(texto), *valido, "{texto}");
        }
    }
}
