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
            depende_de: vec![],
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
            if ticket.depende_de.is_empty() {
                if let Some(valor) = campo_en(linea, "depende de") {
                    ticket.depende_de = depende_lista(&valor);
                }
            }
        }
        Ok(ticket)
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

/// Comma-separated ticket list; an em-dash means none.
fn depende_lista(valor: &str) -> Vec<String> {
    let valor = valor.trim();
    if valor.starts_with('—') {
        return vec![];
    }
    valor
        .split(',')
        .map(|parte| parte.trim().trim_matches(['*', '·']).trim().to_string())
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
