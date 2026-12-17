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

/// Whether byte `b` glues to a word: `_`, an ASCII alphanumeric, or any
/// byte ≥ 0x80 (part of a non-ASCII character).
fn es_vecino_palabra(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphanumeric() || b >= 0x80
}

/// Uppercase hyphenated ids in prose, deduplicated and sorted.
///
/// An id counts only with a `-` and not glued to a word byte
/// (`es_vecino_palabra`) on either side.
#[must_use]
pub fn ids_en_prosa(texto: &str) -> Vec<String> {
    let bytes = texto.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(len) = largo_id(&bytes[i..]) {
            let ini = i;
            let j = i + len;
            if texto[ini..j].contains('-') {
                let antes = ini > 0 && es_vecino_palabra(bytes[ini - 1]);
                let despues = j < bytes.len() && es_vecino_palabra(bytes[j]);
                if !antes && !despues && !out.contains(&texto[ini..j].to_string()) {
                    out.push(texto[ini..j].to_string());
                }
            }
            i = j.max(ini + 1);
        } else {
            i += 1;
        }
    }
    out.sort();
    out
}

/// A ticket token: `[A-Za-z0-9][A-Za-z0-9._-]*` (`auto_close.TICKET_RE`).
#[must_use]
pub fn es_ticket(texto: &str) -> bool {
    texto
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric())
        && texto
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// The ticket of a pedido id: its first `--` segment, when it is a ticket token.
#[must_use]
pub fn ticket_de_pedido(pedido_id: &str) -> Option<String> {
    let ticket = pedido_id.split("--").next().unwrap_or("");
    es_ticket(ticket).then(|| ticket.to_string())
}

/// The PM of a pedido id: its second `--` segment, when it is a ticket token.
#[must_use]
pub fn pm_de_pedido(pedido_id: &str) -> Option<String> {
    let mut partes = pedido_id.split("--");
    partes.next()?;
    let pm = partes.next().unwrap_or("");
    es_ticket(pm).then(|| pm.to_string())
}

#[cfg(test)]
mod tests {
    use super::{es_id, ids_en_prosa, largo_id, pm_de_pedido, ticket_de_pedido};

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

    #[test]
    fn ids_en_prosa_planos_y_ordenados() {
        assert_eq!(
            ids_en_prosa("Depende de FOO-1, BAR-2."),
            vec!["BAR-2".to_string(), "FOO-1".to_string()]
        );
        assert_eq!(
            ids_en_prosa("ZZZ-9 AAA-1 MMM-5"),
            vec![
                "AAA-1".to_string(),
                "MMM-5".to_string(),
                "ZZZ-9".to_string()
            ]
        );
    }

    #[test]
    fn ids_en_prosa_repetido_una_sola_vez() {
        assert_eq!(ids_en_prosa("FOO-1 y otra vez FOO-1"), vec!["FOO-1"]);
    }

    #[test]
    fn ids_en_prosa_pegado_a_palabra_ascii_rechazado() {
        for texto in ["_FOO-1", "FOO-1_", "xFOO-1", "9FOO-1", "FOO-1x", "FOO-1_2"] {
            assert!(ids_en_prosa(texto).is_empty(), "{texto}");
        }
    }

    #[test]
    fn ids_en_prosa_pegado_a_no_ascii_rechazado() {
        for texto in ["éFOO-1", "FOO-1é", "ÁRBOL FOO-1é"] {
            assert!(ids_en_prosa(texto).is_empty(), "{texto}");
        }
        // Separado por un espacio, el mismo id sí cuenta.
        assert_eq!(ids_en_prosa("é FOO-1"), vec!["FOO-1"]);
    }

    #[test]
    fn ids_en_prosa_sin_guion_ignorado() {
        assert!(ids_en_prosa("Depende de PRED y FOO").is_empty());
        assert!(ids_en_prosa("").is_empty());
    }

    #[test]
    fn pedido_id_da_ticket_y_pm() {
        assert_eq!(ticket_de_pedido("T-1--PM-x--001").as_deref(), Some("T-1"));
        assert_eq!(pm_de_pedido("T-1--PM-x--001").as_deref(), Some("PM-x"));
        assert_eq!(ticket_de_pedido("").as_deref(), None);
        assert_eq!(pm_de_pedido("T-1").as_deref(), None);
        assert_eq!(ticket_de_pedido("--PM-x").as_deref(), None);
    }
}
