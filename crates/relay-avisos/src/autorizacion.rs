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
///
/// `files` was retired (FILES-SOLO-SOLAPE): Files only estimates overlap at
/// launch and needs no permission, so `--pide files` is refused outright.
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

    /// Every type, for table tests.
    #[must_use]
    pub fn todos() -> [Tipo; 3] {
        [Self::SinRojo, Self::CandadosOk, Self::Tope]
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

/// Fixed mark of a request: type, ticket, head, PM and motive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marca {
    /// Request type.
    pub tipo: Tipo,
    /// Ticket that asks.
    pub ticket: String,
    /// Head the request talks about.
    pub head: String,
    /// Asking PM.
    pub pm: String,
    /// Free motive.
    pub motivo: String,
}

/// Parses the fixed mark of a request, or `None` when absent.
#[must_use]
pub fn parse_marca(texto: &str) -> Option<Marca> {
    let lower = texto.to_lowercase();
    let inicio = lower.find("autorizacion tipo=")?;
    let resto = &texto[inicio + "autorizacion tipo=".len()..];
    let mut tipo = None;
    let mut ticket = None;
    let mut head = None;
    let mut pm = None;
    let mut motivo = None;
    let mut actual = resto;
    for clave in ["tipo=", "ticket=", "head=", "PM=", "motivo="] {
        // The first key was already consumed by the initial search.
        let valor = if clave == "tipo=" {
            actual
        } else {
            let pos = find_clave(actual, clave)?;
            &actual[pos + clave.len()..]
        };
        let fin = if clave == "motivo=" {
            valor.len()
        } else {
            let siguiente = ["tipo=", "ticket=", "head=", "PM=", "motivo="]
                .iter()
                .filter(|c| **c != clave)
                .filter_map(|c| find_clave(valor, c))
                .min();
            siguiente.unwrap_or(valor.len())
        };
        let recorte = valor[..fin].trim().to_string();
        match clave {
            "tipo=" => tipo = Some(recorte),
            "ticket=" => ticket = Some(recorte),
            "head=" => head = Some(recorte),
            "PM=" => pm = Some(recorte),
            _ => motivo = Some(recorte),
        }
        if clave != "motivo=" {
            actual = &valor[fin..];
        }
    }
    Some(Marca {
        tipo: tipo?.parse().ok()?,
        ticket: ticket?,
        head: head?,
        pm: pm?,
        motivo: motivo?,
    })
}

fn find_clave(hay: &str, clave: &str) -> Option<usize> {
    if clave == "PM=" {
        return hay.find("PM=");
    }
    hay.to_lowercase().find(&clave.to_lowercase())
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
    if tipo == "files" {
        return Err(Denegado::nuevo(
            "--pide files no longer exists: Files is only an overlap estimate at launch \
             and needs no permission; delivery is never blocked by it."
                .to_string(),
        ));
    }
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
             pide mover la lógica a un módulo nuevo o agregar el archivo a Files"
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

/// State of a cited `M-NNN`: ok | otro-tipo | otro-ticket | sin-respuesta | sin-cita.
///
/// Rows are `(mailbox, id, sender, text)` read without the mailbox package;
/// `autorizados` holds the mailboxes with `autoriza:<tipo>`. A repeated
/// `M-NNN` across mailboxes counts by mailbox + id, not by bare id.
///
/// M-2924: an answer may cite the BLOQUEO-AL-DECISOR copy instead of the
/// original (and vice versa): the copy declares its origin
/// (`(orig <mailbox> <M-NNN>)`) and citing any group member answers the
/// request. The copy itself never counts as an answer.
#[must_use]
pub fn cita(
    filas: &[(String, String, String, String)],
    tipo: Tipo,
    ticket: Option<&str>,
    motivo: &str,
    autorizados: &[String],
) -> (String, String) {
    let mut solicitadas = std::collections::HashMap::new();
    for (buzon, mid, _remitente, texto) in filas {
        if let Some(marca) = parse_marca(texto) {
            solicitadas.insert(mid.clone(), (buzon.clone(), marca.tipo, marca.ticket));
        }
    }
    for mid in citas(motivo) {
        let Some((buzon, tipo_citado, ticket_citado)) = solicitadas.get(&mid) else {
            continue;
        };
        if *tipo_citado != tipo {
            return ("otro-tipo".to_string(), mid);
        }
        if let Some(ticket) = ticket {
            if ticket_citado != ticket {
                return ("otro-ticket".to_string(), mid);
            }
        }
        let pares: Vec<(&str, &str, &str)> = filas
            .iter()
            .map(|(b, i, _, t)| (b.as_str(), i.as_str(), t.as_str()))
            .collect();
        let respondida = grupo_copia(&pares, buzon, &mid).iter().any(|(pb, pm)| {
            filas.iter().any(|(b, i, remitente, texto2)| {
                // The request is still excluded by mailbox + id, not by bare
                // id; the copy is an echo of the original, never an answer.
                !(b == pb && i == pm)
                    && !es_copia(texto2)
                    && autorizados.iter().any(|a| a == remitente)
                    && citas(texto2).contains(pm)
            })
        });
        return (
            if respondida {
                "ok".to_string()
            } else {
                "sin-respuesta".to_string()
            },
            mid,
        );
    }
    ("sin-cita".to_string(), String::new())
}

fn citas(texto: &str) -> Vec<String> {
    let mut fuera = Vec::new();
    let mut resto = texto;
    while let Some(desde) = resto.find("M-") {
        let digitos: String = resto[desde + 2..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if !digitos.is_empty() {
            fuera.push(format!("M-{digitos}"));
        }
        resto = &resto[desde + 2 + digitos.len().max(1)..];
    }
    fuera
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
        let nombres: Vec<&str> = Tipo::todos().iter().map(Tipo::nombre).collect();
        assert_eq!(nombres, vec!["sin-rojo", "candados-ok", "tope"]);
    }

    #[test]
    fn marca_fija() {
        let marca = parse_marca(
            "[encargo] autorizacion tipo=tope ticket=AX-12 head=abc PM=PM-x motivo=subir nada",
        )
        .expect("fixed mark parses");
        assert_eq!(marca.tipo, Tipo::Tope);
        assert_eq!(marca.ticket, "AX-12");
        assert_eq!(marca.pm, "PM-x");
        assert_eq!(parse_marca("sin marca"), None);
    }

    #[test]
    fn refusal_teaches_how_to_fix_it() {
        let err = validar("tope", Some("AX-1"), Some("subir el tope")).expect_err("must refuse");
        assert!(err.receta().contains("frontera.txt"));
        let err = validar("files", Some("AX-1"), Some("mira\n/ruta/a.py")).expect_err("retired");
        assert!(
            err.receta().contains("no longer exists"),
            "{}",
            err.receta()
        );
        assert!(err.receta().contains("never blocked"), "{}", err.receta());
        let err = validar("otro", Some("AX-1"), Some("x")).expect_err("must refuse");
        assert!(err.receta().contains("desconocido"));
        assert!(!err.receta().contains("files"));
    }

    #[test]
    fn candados_without_a_replacement_authorizes_nothing() {
        let con = vec!["claude".to_string()];
        assert_eq!(destino(Tipo::CandadosOk, &[], &con), None);
        assert_eq!(destino(Tipo::CandadosOk, &["a.rs"], &con), Some("claude"));
        assert_eq!(destino(Tipo::Tope, &[], &[]), None);
    }
}
