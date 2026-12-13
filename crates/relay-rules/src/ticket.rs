//! The one parser: a process ticket (`Ticket::parsear`).
//!
//! Ports the ticket reads scattered over `pr_boundary._es_epic_rust` and
//! `pr_boundary._clase_bug` into a single typed value. Input is the raw
//! markdown; I/O (reading the file, STATUS rows) stays caller-side.

use crate::Error;
use serde::{Deserialize, Serialize};

/// A parsed process ticket: what the rules need, nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    /// First `# ID` heading token (`RUST-43-REGLAS`), when present.
    pub id: Option<String>,
    /// `clase:` value (`mejora`, `bug`, ...), both `clase:` and `**clase:**`.
    pub clase: Option<String>,
    /// `Depende de:` ticket ids, comma separated.
    pub depende_de: Vec<String>,
}

impl Ticket {
    /// Parse the ticket markdown. Never fails closed on prose: unknown
    /// sections are ignored; only malformed structure errors.
    pub fn parsear(texto: &str) -> Result<Self, Error> {
        let mut ticket = Self {
            id: None,
            clase: None,
            depende_de: Self::deps_declaradas(texto).unwrap_or_default(),
        };
        for linea in texto.lines() {
            let recortada = linea.trim();
            if ticket.id.is_none() && recortada.starts_with("# ") {
                let resto = recortada[2..].trim();
                let id = resto.split([' ', '·', ':']).next().unwrap_or("").trim();
                if !id.is_empty() {
                    ticket.id = Some(id.to_string());
                }
                continue;
            }
            if ticket.clase.is_none() {
                if let Some(valor) = campo_en(linea, "clase") {
                    ticket.clase = Some(valor);
                }
            }
        }
        Ok(ticket)
    }

    /// Dependencies declared in the body (`**Depende de:**`,
    /// `**Depends on:**` or `**Deps:**`), first declaration wins.
    /// `Some(vec![])` is an explicit «none» (`—`); `None` is no line.
    #[must_use]
    pub fn deps_declaradas(texto: &str) -> Option<Vec<String>> {
        for linea in texto.lines() {
            for nombre in ["depende de", "depends on", "deps"] {
                if let Some(valor) = campo_en(linea, nombre) {
                    return Some(depende_lista(&valor));
                }
            }
        }
        None
    }

    /// `True` for a `bug` class ticket (`_clase_bug`).
    pub fn es_bug(&self) -> bool {
        self.clase
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("bug"))
    }

    /// `True` when the ticket file lives two levels under an `epic-rust`
    /// directory (`_es_epic_rust` path half: `ruta.parent.parent.name`).
    pub fn ruta_es_epic_rust(ruta: &str) -> bool {
        let partes: Vec<&str> = ruta.split('/').filter(|p| !p.is_empty()).collect();
        partes.len() >= 3 && partes[partes.len() - 3] == "epic-rust"
    }

    /// `True` when the ticket text declares `clase: bug` (`_clase_bug`).
    pub fn texto_es_bug(texto: &str) -> bool {
        texto
            .lines()
            .any(|linea| campo(linea, "clase").is_some_and(|v| v.eq_ignore_ascii_case("bug")))
    }
}

/// `nombre: valor` on the line or on one of its `·`-separated segments
/// (ticket headers pack `Épica/Fase/PM/Depende de` on a single line).
fn campo_en(linea: &str, nombre: &str) -> Option<String> {
    campo(linea, nombre).or_else(|| linea.split('·').find_map(|s| campo(s, nombre)))
}

/// Comma-separated ticket list; an em-dash (or «ninguno»/«nada»/«none»)
/// means none. The segment ends at the next bold field or packed `·`
/// field, and only the leading id of each item counts (trailing prose
/// such as «en main» is not a dependency).
fn depende_lista(valor: &str) -> Vec<String> {
    let valor = valor.trim();
    let valor = valor.split("**").next().unwrap_or("").trim();
    let valor = valor.split('·').next().unwrap_or("").trim();
    let primero = valor.split_whitespace().next().unwrap_or("");
    if valor.starts_with('—')
        || valor.starts_with('-')
        || ["ninguno", "nada", "none"]
            .iter()
            .any(|n| primero.eq_ignore_ascii_case(n))
    {
        return vec![];
    }
    valor
        .split([',', ';'])
        .filter_map(|parte| parte.split_whitespace().next())
        .map(|parte| parte.trim_matches(['*', '·', '`']).to_string())
        .filter(|parte| !parte.is_empty())
        .collect()
}
fn campo(linea: &str, nombre: &str) -> Option<String> {
    let recortada = linea.trim();
    let sin_marcas = recortada.trim_start_matches('*').trim_start();
    let (clave, valor) = sin_marcas.split_once(':')?;
    if clave.trim().trim_matches('*').trim().to_lowercase() != nombre {
        return None;
    }
    let valor = valor.trim().trim_matches('*').trim();
    if valor.is_empty() {
        None
    } else {
        Some(valor.to_string())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn parsea_clase_simple_y_depende() {
        let ticket = Ticket::parsear(
            "# RUST-20-LOG · registro\n\nclase: mejora\n\n**Depende de:** RUST-10, RUST-11\n",
        )
        .expect("parsea");
        assert_eq!(ticket.id.as_deref(), Some("RUST-20-LOG"));
        assert_eq!(ticket.clase.as_deref(), Some("mejora"));
        assert_eq!(ticket.depende_de, vec!["RUST-10", "RUST-11"]);
        assert!(!ticket.es_bug());
    }

    #[test]
    fn deps_declaradas_acepta_depends_on_y_deps() {
        for (texto, esperado) in [
            (
                "# T-1\n\n**Depends on:** RUST-10, RUST-11\n",
                vec!["RUST-10", "RUST-11"],
            ),
            ("# T-1\n\n**Deps:** RUST-10\n", vec!["RUST-10"]),
            (
                "**Depends on:** RUST-10 en main, RUST-11\n",
                vec!["RUST-10", "RUST-11"],
            ),
        ] {
            let esperado: Vec<String> = esperado.iter().map(|s| s.to_string()).collect();
            assert_eq!(Ticket::deps_declaradas(texto), Some(esperado));
            assert_eq!(
                Ticket::parsear(texto).expect("parsea").depende_de,
                Ticket::deps_declaradas(texto).expect("declara")
            );
        }
        assert_eq!(
            Ticket::deps_declaradas("# T-1\n\n**Depends on:** —\n"),
            Some(vec![])
        );
        assert_eq!(Ticket::deps_declaradas("# T-1\n\nsin línea\n"), None);
    }

    #[test]
    fn parsea_clase_con_asteriscos() {
        let ticket = Ticket::parsear("# T-1 · x\n\n**clase:** bug\n").expect("parsea");
        assert_eq!(ticket.clase.as_deref(), Some("bug"));
        assert!(ticket.es_bug());
        assert!(Ticket::texto_es_bug("# T-1\n\n**clase:** bug\n"));
    }

    #[test]
    fn ruta_epic_rust_por_padre() {
        assert!(Ticket::ruta_es_epic_rust(
            "gestion/epic-rust/tickets/RUST-1.md"
        ));
        assert!(!Ticket::ruta_es_epic_rust(
            "gestion/epic-otro/tickets/RUST-1.md"
        ));
        assert!(!Ticket::ruta_es_epic_rust("RUST-1.md"));
    }
}
