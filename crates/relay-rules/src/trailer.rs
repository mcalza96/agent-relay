//! `Cierra:` trailer and PR-title close rules (RUST-64).
//!
//! Pure half of `board/closes_trailer.py` (`leer` parse), `board/pr_close.py`
//! (`declara_parte`, the title match, the `(parte n/m)` rule) and the two
//! pedido-id parsers of `board/auto_close.py` (`ticket_de_pedido`,
//! `pm_de_pedido`). The caller gathers: `git log` text, the forge PR list
//! with per-PR `en_main`, and the declared `## Partes` count. Spanish
//! wording is kept byte-identical; there is no `regex` crate in the
//! workspace (RUST-00 freezes `Cargo.toml`), so the three small patterns
//! are matched by hand.

use std::collections::BTreeSet;

/// Tickets closed by a `Cierra: <TICKET>` line in `git log --format=%x00%B` text.
///
/// Any body line counts, not only git's last-paragraph trailers: a squash merge
/// from the web splits `Cierra:` from `Co-authored-by` with blank lines (#1183).
/// The subject line never counts, and only ticket-shaped values are taken.
pub fn tickets_con_cierra(salida_log: &str) -> BTreeSet<String> {
    salida_log
        .split('\0')
        .flat_map(|mensaje| mensaje.trim_start_matches('\n').lines().skip(1))
        .filter_map(|linea| linea.trim().strip_prefix("Cierra:"))
        .flat_map(str::split_whitespace)
        .filter(|t| es_ticket(t))
        .map(str::to_string)
        .collect()
}

/// `TICKET_RE`: `^[A-Za-z0-9][A-Za-z0-9._-]*$`.
#[must_use]
pub fn es_ticket(texto: &str) -> bool {
    let mut letras = texto.chars();
    if !letras.next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    texto
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// The ticket is the pedido-id prefix before the first `--`.
#[must_use]
pub fn ticket_de_pedido(pedido_id: &str) -> Option<String> {
    let ticket = pedido_id.split("--").next().unwrap_or("");
    es_ticket(ticket).then(|| ticket.to_string())
}

/// The PM is the second `--` segment of the pedido id.
#[must_use]
pub fn pm_de_pedido(pedido_id: &str) -> Option<String> {
    let mut partes = pedido_id.split("--");
    partes.next()?;
    let pm = partes.next().unwrap_or("");
    es_ticket(pm).then(|| pm.to_string())
}

/// `SHA_RE`: `[0-9a-fA-F]{7,40}` anchored at both ends.
#[must_use]
pub fn sha_valido(sha: &str) -> bool {
    (7..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `_id_re(ticket)`: the title starts with the ticket and the next char is
/// `:` or whitespace (exact-ID match: `MOTOR-XY` never closes `MOTOR-X`).
#[must_use]
pub fn id_al_inicio(titulo: &str, ticket: &str) -> bool {
    titulo.strip_prefix(ticket).is_some_and(|resto| {
        resto
            .chars()
            .next()
            .is_none_or(|c| c == ':' || c.is_whitespace())
    })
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

/// `_cierra_titulo`: with 2+ declared parts only the last one closes;
/// otherwise any `(parte n/m)` with `n >= m` closes, like a bare title.
#[must_use]
pub fn cierra_titulo(titulo: &str, declaradas: usize) -> bool {
    match busca_parte(titulo) {
        Some((n, m)) => {
            let (Ok(n), Ok(m)) = (n.parse::<u64>(), m.parse::<u64>()) else {
                return false;
            };
            if declaradas >= 2 {
                n == declaradas as u64 && m == declaradas as u64
            } else {
                n >= m
            }
        }
        None => declaradas < 2,
    }
}

/// A gathered merge candidate: the forge PR plus what the caller checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidata {
    /// PR title.
    pub titulo: String,
    /// Merge-commit sha, already validated (`_sha`); `None` skips the PR.
    pub sha: Option<String>,
    /// The merge commit is in `origin/main` (`status._sha_en_main`).
    pub en_main: bool,
}

/// `ganador`: first PR that closes `ticket`, or `None` without forge.
/// Order is the forge order, like the Python loop.
#[must_use]
pub fn ganadora(candidatas: &[Candidata], ticket: &str, declaradas: usize) -> Option<usize> {
    candidatas.iter().position(|c| {
        c.sha.as_deref().is_some_and(sha_valido)
            && id_al_inicio(&c.titulo, ticket)
            && cierra_titulo(&c.titulo, declaradas)
            && c.en_main
    })
}

/// `razon`: why the row closes.
#[must_use]
pub fn motivo_cierre(numero: Option<u64>) -> String {
    match numero {
        Some(n) => format!("PR mergeada #{n}"),
        None => "PR mergeada".to_string(),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn un_titulo_que_es_solo_el_id_cierra() {
        assert!(id_al_inicio("RUST-56-SKILL-AL-DIA", "RUST-56-SKILL-AL-DIA"));
        assert!(!id_al_inicio(
            "RUST-56-SKILL-AL-DIAX",
            "RUST-56-SKILL-AL-DIA"
        ));
        let c = Candidata {
            titulo: "RUST-82-METRICAS".into(),
            sha: Some("a".repeat(40)),
            en_main: true,
        };
        assert_eq!(ganadora(&[c], "RUST-82-METRICAS", 0), Some(0));
    }

    #[test]
    fn cierra_cuenta_en_cualquier_parrafo_y_nunca_en_el_titulo() {
        let squash = "\0RUST-65: proptest (#1183)\n\nBody.\n\nCierra: RUST-65-MOTOR\n\n\
                      Claude-Session: x\n\nCo-authored-by: C <c@x>\n";
        let trailer = "\0X parte final\n\nCierra: RUST-64-CERRAR\nCo-Authored-By: C\n";
        let titulo = "\0Cierra: T-9 en el título no cuenta\n";
        let mencion = "\0T-1 parte 2\n\nesto dice Cierra: T-8 a media línea\n";
        let tickets = tickets_con_cierra(&format!("{squash}{trailer}{titulo}{mencion}"));
        assert_eq!(
            tickets,
            BTreeSet::from(["RUST-64-CERRAR".to_string(), "RUST-65-MOTOR".to_string()])
        );
        assert!(tickets_con_cierra("").is_empty());
    }

    #[test]
    fn pedido_id_da_ticket_y_pm() {
        assert_eq!(ticket_de_pedido("T-1--PM-x--001").as_deref(), Some("T-1"));
        assert_eq!(pm_de_pedido("T-1--PM-x--001").as_deref(), Some("PM-x"));
        assert_eq!(ticket_de_pedido("").as_deref(), None);
        assert_eq!(pm_de_pedido("T-1").as_deref(), None);
        assert_eq!(ticket_de_pedido("--PM-x").as_deref(), None);
    }

    #[test]
    fn sha_pide_hex_de_7_a_40() {
        assert!(sha_valido(&"a".repeat(40)));
        assert!(sha_valido("abc1234"));
        assert!(!sha_valido("abc123"));
        assert!(!sha_valido(&"a".repeat(41)));
        assert!(!sha_valido("xyz1234"));
    }

    #[test]
    fn id_exacta_sin_prefijos() {
        assert!(id_al_inicio("MOTOR-X: algo", "MOTOR-X"));
        assert!(id_al_inicio("MOTOR-X algo", "MOTOR-X"));
        assert!(!id_al_inicio("MOTOR-XY: algo", "MOTOR-X"));
        assert!(!id_al_inicio("OTRO: MOTOR-X", "MOTOR-X"));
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

    #[test]
    fn titulo_cierra_segun_partes() {
        assert!(cierra_titulo("T-1: x", 0));
        assert!(cierra_titulo("T-1 (parte 2/2)", 0));
        assert!(!cierra_titulo("T-1 (parte 1/2)", 0));
        assert!(cierra_titulo("T-1 (parte 2/2)", 2));
        assert!(!cierra_titulo("T-1 (parte 1/2)", 2));
        assert!(!cierra_titulo("T-1: x", 2));
    }

    #[test]
    fn ganadora_pide_sha_en_main_y_marca() {
        let prs = vec![
            Candidata {
                titulo: "T-1 (parte 1/2)".to_string(),
                sha: Some("a".repeat(40)),
                en_main: true,
            },
            Candidata {
                titulo: "T-1: listo".to_string(),
                sha: Some("b".repeat(40)),
                en_main: true,
            },
        ];
        assert_eq!(ganadora(&prs, "T-1", 2), None);
        let prs = vec![
            Candidata {
                titulo: "T-1: listo".to_string(),
                sha: Some("zzz".to_string()),
                en_main: true,
            },
            Candidata {
                titulo: "T-1: listo".to_string(),
                sha: Some("b".repeat(40)),
                en_main: false,
            },
            Candidata {
                titulo: "T-1: listo".to_string(),
                sha: Some("b".repeat(40)),
                en_main: true,
            },
        ];
        assert_eq!(ganadora(&prs, "T-1", 0), Some(2));
        assert_eq!(motivo_cierre(Some(7)), "PR mergeada #7");
        assert_eq!(motivo_cierre(None), "PR mergeada");
    }
}
