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

/// Named replacements missing at the PR head.
///
/// Each `--reemplazo <test::name>` must exist at the head; `existe` answers
/// that (the caller greps the head, language-agnostic). Empty means every
/// named replacement exists.
#[must_use]
pub fn faltantes<'a>(reemplazos: &[&'a str], existe: &dyn Fn(&str) -> bool) -> Vec<&'a str> {
    reemplazos.iter().copied().filter(|r| !existe(r)).collect()
}

/// Verified destination for `candados-ok` (APPROVALS-TO-PM).
///
/// Like [`destino`], but a named replacement missing at the head refuses:
/// it routes to the owner (`None`), exactly like a removed assert with no
/// replacement. When every named replacement exists, the registration
/// accepts it and routes to the authorized mailbox with no owner message.
pub fn destino_verificado<'a>(
    reemplazos: &[&str],
    existe: &dyn Fn(&str) -> bool,
    buzones_con_autoriza: &'a [String],
) -> Option<&'a str> {
    if faltantes(reemplazos, existe).is_empty() {
        destino(Tipo::CandadosOk, reemplazos, buzones_con_autoriza)
    } else {
        None
    }
}

/// Routing of a `candados-ok` whose removed asserts test deleted functions
/// (D-340, APPROVALS-TO-PM).
///
/// A removed assert that tests a function the same PR deletes routes to the
/// owner every time (`destination: None`, fail-closed), with the deleted
/// functions listed. With the owner's `relay away` window open it routes to
/// `tecnica` instead, which grants it only when no deleted function has a
/// caller left in the head; each grant is listed in the away report via
/// `otorgadas`. An empty `borradas` is not this case: it keeps prior routing
/// (`destination: None`, nothing granted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RutaBorrado<'a> {
    /// Authorized mailbox, or `None` for the owner.
    pub destino: Option<&'a str>,
    /// Deleted functions granted (for the away report); empty unless granted.
    pub otorgadas: Vec<String>,
}

/// Decides the route of deleted functions tested by removed asserts.
#[must_use]
pub fn destino_funcion_borrada<'a>(
    borradas: &[&str],
    away_abierta: bool,
    tiene_llamadores: &dyn Fn(&str) -> bool,
    buzones_con_autoriza: &'a [String],
) -> RutaBorrado<'a> {
    if borradas.is_empty() || !away_abierta {
        return RutaBorrado {
            destino: None,
            otorgadas: Vec::new(),
        };
    }
    if borradas.iter().any(|f| tiene_llamadores(f)) {
        return RutaBorrado {
            destino: None,
            otorgadas: Vec::new(),
        };
    }
    RutaBorrado {
        destino: buzones_con_autoriza.first().map(String::as_str),
        otorgadas: borradas.iter().map(|s| (*s).to_string()).collect(),
    }
}

/// State of a cited `M-NNN`: ok | otro-tipo | otro-ticket | sin-respuesta | sin-cita.
///
/// Rows are `(mailbox, id, sender, text)` read without the mailbox package;
/// `autorizados` holds the mailboxes with `autoriza:<tipo>`. A repeated
/// `M-NNN` across mailboxes counts by mailbox + id, not by bare id.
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
        let respondida = filas.iter().any(|(b, i, remitente, texto2)| {
            !(b == buzon && i == &mid)
                && autorizados.iter().any(|a| a == remitente)
                && citas(texto2).contains(&mid)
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
