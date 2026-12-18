//! Typed authorization: the sender only names the type (RUST-31).
//!
//! The destination is resolved here, never in the CLI or the adapters. When
//! no role with a mailbox holds `autoriza:<tipo>`, the message goes through
//! the owner assistant: fail-closed, never assumed authorized. A rejection
//! carries the recipe that tells how to fix it.

use std::fmt;
use std::str::FromStr;

use crate::Error;

/// The three authorized message classes travel as an enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tipo {
    SinRojo,
    CandadosOk,
    Tope,
}

impl Tipo {
    /// Wire name, after `autoriza:`.
    #[must_use]
    pub fn nombre(&self) -> &'static str {
        match self {
            Self::SinRojo => "sin-rojo",
            Self::CandadosOk => "candados-ok",
            Self::Tope => "tope",
        }
    }
}

impl FromStr for Tipo {
    type Err = Error;

    fn from_str(valor: &str) -> Result<Self, Self::Err> {
        match valor {
            "sin-rojo" => Ok(Self::SinRojo),
            "candados-ok" => Ok(Self::CandadosOk),
            "tope" => Ok(Self::Tope),
            otro => Err(Error::Desconocido(otro.to_string())),
        }
    }
}

impl fmt::Display for Tipo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.nombre())
    }
}

/// Rejection that teaches how to fix it: the recipe, not just the refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denegado {
    receta: String,
}

impl Denegado {
    /// Builds the rejection with its fix recipe.
    #[must_use]
    pub fn nuevo(receta: impl Into<String>) -> Self {
        Self {
            receta: receta.into(),
        }
    }

    /// How to get the request accepted.
    #[must_use]
    pub fn receta(&self) -> &str {
        &self.receta
    }
}

impl fmt::Display for Denegado {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "denegado: {}", self.receta)
    }
}

/// Authorization answers `Permitido` or `Denegado{receta}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Goes to this mailbox.
    Permitido { destino: String },
    /// Refused, with the recipe.
    Denegado(Denegado),
}

/// Full paths, one per line: validation runs before collapsing the text.
#[must_use]
pub fn rutas(motivo: &str) -> Vec<String> {
    motivo
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with('/') && l.len() > 1)
        .map(str::to_string)
        .collect()
}

fn pide_tope_prohibido(motivo: &str) -> bool {
    let lower = motivo.to_lowercase();
    lower.contains("frontera.txt")
        || lower.contains("subir el tope")
        || lower.contains("elevar el tope")
        || lower.contains("aumentar el tope")
        || lower.contains("tope de frontera")
}

/// Validates a request before resolving its destination.
pub fn validar(
    tipo: &str,
    ticket: Option<&str>,
    motivo: Option<&str>,
) -> Result<(Tipo, String, String), Denegado> {
    let tipo: Tipo = tipo.parse().map_err(|_| {
        Denegado::nuevo(format!(
            "--pide '{tipo}' desconocido; usa uno de candados-ok, sin-rojo, tope"
        ))
    })?;
    let ticket = ticket.unwrap_or("").trim();
    if ticket.is_empty() {
        return Err(Denegado::nuevo(format!(
            "--pide {} necesita --ticket <ID>",
            tipo.nombre()
        )));
    }
    let motivo = motivo.unwrap_or("").trim();
    if motivo.is_empty() {
        return Err(Denegado::nuevo(format!(
            "--pide {} necesita el motivo",
            tipo.nombre()
        )));
    }
    if tipo == Tipo::Tope && pide_tope_prohibido(motivo) {
        return Err(Denegado::nuevo(
            "--pide tope no autoriza subir el tope de frontera.txt; \
             pide mover la lógica a un módulo nuevo"
                .to_string(),
        ));
    }
    Ok((tipo, ticket.to_string(), motivo.to_string()))
}

/// Mailbox holding `autoriza:<tipo>`, or `None` (fail-closed to the owner).
///
/// FLUJO-BLOQUEO-SOLO-PM: the callers pass the full `roles_con_autoriza` list
/// (that function filters no role); the PO exclusion applies only at the
/// dev-`[bloqueo]` copy site. With no authorizer left the answer is `None`
/// and the bridge routes through `al-dueno`, never dropping the request.
///
/// `candados-ok` without replacements never authorizes raising a frozen cap.
pub fn destino<'a>(
    tipo: Tipo,
    reemplazos: &[&str],
    buzones_con_autoriza: &'a [String],
) -> Option<&'a str> {
    if tipo == Tipo::CandadosOk && reemplazos.is_empty() {
        return None;
    }
    buzones_con_autoriza.first().map(String::as_str)
}

/// Mark of a BLOQUEO-AL-DECISOR copy, set apart so the copy rule never
/// copies the copy again.
pub const COPIA_BLOQUEO: &str = "(copia BLOQUEO-AL-DECISOR)";

/// Whether `texto` is a BLOQUEO-AL-DECISOR copy: an echo of the original,
/// never an answer to it.
#[must_use]
pub fn es_copia(texto: &str) -> bool {
    texto.contains(COPIA_BLOQUEO)
}

/// `(mailbox, M-NNN)` of the original a copy was made from, or `None`.
///
/// The copy carries it as `(orig <mailbox> <M-NNN>)`, a readable mark both
/// the Python and the Rust matchers link (M-2924).
#[must_use]
pub fn origen_de_copia(texto: &str) -> Option<(String, String)> {
    let desde = texto.find("(orig ")?;
    let resto = &texto[desde + "(orig ".len()..];
    let fin = resto.find(')')?;
    let mut partes = resto[..fin].split_whitespace();
    match (partes.next(), partes.next(), partes.next()) {
        (Some(buzon), Some(mid), None)
            if mid
                .strip_prefix("M-")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some((buzon.to_string(), mid.to_string()))
        }
        _ => None,
    }
}

/// `(mailbox, id)` pairs linked to `(buzon, mid)` through BLOQUEO-AL-DECISOR
/// copies (M-2924).
///
/// `pares` holds `(mailbox, id, text)` of every message. Only the copy mark
/// links to its declared origin; without a mark the group is the pair alone.
#[must_use]
pub fn grupo_copia(pares: &[(&str, &str, &str)], buzon: &str, mid: &str) -> Vec<(String, String)> {
    use std::collections::{HashMap, HashSet};
    let mut vinculos: HashMap<(String, String), Vec<(String, String)>> = HashMap::new();
    let mut enlazar = |a: (String, String), b: (String, String)| {
        vinculos.entry(a.clone()).or_default().push(b.clone());
        vinculos.entry(b).or_default().push(a);
    };
    for (b, i, texto) in pares {
        if !es_copia(texto) {
            continue;
        }
        if let Some((ob, om)) = origen_de_copia(texto) {
            enlazar((b.to_string(), i.to_string()), (ob, om));
        }
    }
    let inicio = (buzon.to_string(), mid.to_string());
    let mut vistos = HashSet::from([inicio.clone()]);
    let mut pila = vec![inicio];
    while let Some(actual) = pila.pop() {
        if let Some(vecinos) = vinculos.get(&actual) {
            for vecino in vecinos {
                if vistos.insert(vecino.clone()) {
                    pila.push(vecino.clone());
                }
            }
        }
    }
    let mut fuera: Vec<(String, String)> = vistos.into_iter().collect();
    fuera.sort();
    fuera
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn all_types_come_from_actions() {
        let nombres: Vec<&str> = [Tipo::SinRojo, Tipo::CandadosOk, Tipo::Tope]
            .iter()
            .map(Tipo::nombre)
            .collect();
        assert_eq!(nombres, vec!["sin-rojo", "candados-ok", "tope"]);
    }

    #[test]
    fn refusal_teaches_how_to_fix_it() {
        let err = validar("tope", Some("AX-1"), Some("subir el tope")).expect_err("must refuse");
        assert!(err.receta().contains("frontera.txt"));
        let err = validar("files", Some("AX-1"), Some("mira\n/ruta/a.py")).expect_err("unknown");
        assert!(err.receta().contains("desconocido"), "{}", err.receta());
        let err = validar("otro", Some("AX-1"), Some("x")).expect_err("must refuse");
        assert!(err.receta().contains("desconocido"));
    }

    #[test]
    fn candados_without_a_replacement_authorizes_nothing() {
        let con = vec!["claude".to_string()];
        assert_eq!(destino(Tipo::CandadosOk, &[], &con), None);
        assert_eq!(destino(Tipo::CandadosOk, &["a.rs"], &con), Some("claude"));
        assert_eq!(destino(Tipo::Tope, &[], &[]), None);
    }
}
