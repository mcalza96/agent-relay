//! Class routing table: one row per class (RUST-31).
//!
//! No sender picks a mailbox: it declares a class and this table decides the
//! recipient role and the mode. The wire names stay Spanish for parity with
//! the mailbox mark (`{clase:x}`) the Python bridge still reads.

use std::fmt;
use std::str::FromStr;

use crate::Error;

/// The four authorized message classes travel as an enum; the routing table
/// holds every class the bridge may send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Clase {
    Firma,
    Autorizacion,
    Decision,
    AlDueno,
    Tecnico,
    Resultado,
    Estado,
    Bloqueo,
}

impl Clase {
    /// Wire name, as stored in the trailing mailbox mark.
    #[must_use]
    pub fn nombre(&self) -> &'static str {
        match self {
            Self::Firma => "firma",
            Self::Autorizacion => "autorizacion",
            Self::Decision => "decision",
            Self::AlDueno => "al-dueno",
            Self::Tecnico => "tecnico",
            Self::Resultado => "resultado",
            Self::Estado => "estado",
            Self::Bloqueo => "bloqueo",
        }
    }

    /// Recipient role for the class.
    #[must_use]
    pub fn rol(&self) -> &'static str {
        match self {
            Self::Firma => "firma",
            Self::Autorizacion => "tecnica",
            Self::Decision => "po",
            Self::AlDueno => "al-dueno",
            Self::Tecnico => "po",
            Self::Resultado => "po",
            Self::Estado => "po",
            // Supervisor único: técnico, resultado y bloqueo van al
            // supervisor (el rol `po` que mergea), nunca a un buzón PM.
            Self::Bloqueo => "po",
        }
    }

    /// Every class, in table order.
    pub const ALL: [Self; 8] = [
        Self::Firma,
        Self::Autorizacion,
        Self::Decision,
        Self::AlDueno,
        Self::Tecnico,
        Self::Resultado,
        Self::Estado,
        Self::Bloqueo,
    ];

    /// Delivery mode for the class.
    #[must_use]
    pub fn modo(&self) -> Modo {
        match self {
            Self::Firma
            | Self::Autorizacion
            | Self::Decision
            | Self::AlDueno
            | Self::Tecnico
            | Self::Bloqueo => Modo::Despierta,
            Self::Resultado => Modo::Silencioso,
            Self::Estado => Modo::Consultable,
        }
    }
}

impl FromStr for Clase {
    type Err = Error;

    fn from_str(valor: &str) -> Result<Self, Self::Err> {
        match valor {
            "firma" => Ok(Self::Firma),
            "autorizacion" => Ok(Self::Autorizacion),
            "decision" => Ok(Self::Decision),
            "al-dueno" => Ok(Self::AlDueno),
            "tecnico" => Ok(Self::Tecnico),
            "resultado" => Ok(Self::Resultado),
            "estado" => Ok(Self::Estado),
            "bloqueo" => Ok(Self::Bloqueo),
            otro => Err(Error::Desconocido(otro.to_string())),
        }
    }
}

impl fmt::Display for Clase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.nombre())
    }
}

/// One row of the PO mailbox table: a class the PO mailbox may receive,
/// and the command the PO is expected to run to answer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoRow {
    /// The admitted class.
    pub clase: Clase,
    /// The expected answering command, as a template.
    pub comando: &'static str,
}

/// PO-ONLY-ACTION: the PO mailbox takes only a signature request, an owner
/// notice (one box may hold the `po` and signing roles, and the owner's
/// assistant falls back to it: dropping either would lose it silently), a
/// decision request, an escalation and an authorization request (the `--pide` authorizer is
/// often the PO box itself, shared with the `tecnica` role, so dropping
/// it there would lose the request). Every other class stays a recorded
/// fact (the event is already in the log) and writes no mailbox row. The
/// sender side of an escalation is the `[bloqueo]` command the holder
/// runs to reach the PO; the PO answers a decision (or closes an
/// escalation) with the same `inbox send` shape, addressed back to the
/// sender.
pub const PO_ROWS: [PoRow; 5] = [
    PoRow {
        clase: Clase::Firma,
        comando: "relay dev_worktree aprobar <inbox> --pr <N> --sha <SHA>",
    },
    PoRow {
        clase: Clase::AlDueno,
        comando: "relay inbox ack <inbox> <box> <id>",
    },
    PoRow {
        clase: Clase::Decision,
        comando: "relay inbox send <inbox> --to <sender> --re <id> \"[decisión] ...\"",
    },
    PoRow {
        clase: Clase::Bloqueo,
        comando: "relay inbox send <inbox> --to <sender> --re <id> \"[bloqueo] ...\"",
    },
    PoRow {
        clase: Clase::Autorizacion,
        comando: "relay inbox send <inbox> --to <sender> --re <id> \"[autorizacion] ...\"",
    },
];

/// The expected answering command for a class admitted to the PO mailbox,
/// or `None` when the class must stay a fact there.
#[must_use]
pub fn po_command(clase: &str) -> Option<&'static str> {
    let clase = clase.parse::<Clase>().ok()?;
    PO_ROWS.iter().find(|f| f.clase == clase).map(|f| f.comando)
}

/// Whether the PO mailbox may receive `clase`. Unknown classes never do.
#[must_use]
pub fn po_allows(clase: &str) -> bool {
    po_command(clase).is_some()
}

/// Delivery mode of a class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    Despierta,
    Silencioso,
    Consultable,
}

impl Modo {
    /// Wire name.
    #[must_use]
    pub fn nombre(&self) -> &'static str {
        match self {
            Self::Despierta => "buzon-despierta",
            Self::Silencioso => "buzon-silencioso",
            Self::Consultable => "consultable",
        }
    }
}

/// Unknown class: error before writing anything.
pub fn validar_clase(clase: &str) -> Result<Clase, Error> {
    clase.parse()
}

/// Mode of a known class.
pub fn modo_de(clase: &str) -> Result<Modo, Error> {
    Ok(validar_clase(clase)?.modo())
}

/// The only wake rule for system senders: the mode of the class.
///
/// A class with no table row never wakes (fail-closed).
#[must_use]
pub fn despierta_por_modo(clase: Option<&str>) -> bool {
    clase
        .and_then(|c| c.parse::<Clase>().ok())
        .is_some_and(|c| c.modo() == Modo::Despierta)
}

/// Trailing mark that `enviar` leaves; `None` when absent.
#[must_use]
pub fn clase_de(texto: &str) -> Option<String> {
    let inicio = texto.rfind("{clase:")?;
    let resto = &texto[inicio + 7..];
    let fin = resto.find('}')?;
    let clase = &resto[..fin];
    if clase.parse::<Clase>().is_ok() {
        Some(clase.to_string())
    } else {
        None
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn tabla_una_fila_por_clase() {
        let clases = [
            Clase::Firma,
            Clase::Autorizacion,
            Clase::Decision,
            Clase::AlDueno,
            Clase::Tecnico,
            Clase::Resultado,
            Clase::Estado,
            Clase::Bloqueo,
        ];
        let filas: Vec<(&str, &str, &str)> = clases
            .iter()
            .map(|c| (c.nombre(), c.rol(), c.modo().nombre()))
            .collect();
        assert_eq!(
            filas,
            vec![
                ("firma", "firma", "buzon-despierta"),
                ("autorizacion", "tecnica", "buzon-despierta"),
                ("decision", "po", "buzon-despierta"),
                ("al-dueno", "al-dueno", "buzon-despierta"),
                ("tecnico", "po", "buzon-despierta"),
                ("resultado", "po", "buzon-silencioso"),
                ("estado", "po", "consultable"),
                ("bloqueo", "po", "buzon-despierta"),
            ]
        );
    }

    #[test]
    fn clase_fuera_de_la_tabla_falla_antes_de_escribir() {
        let err = validar_clase("aviso").expect_err("unknown class must fail");
        assert!(matches!(err, Error::Desconocido(_)));
        assert!(!despierta_por_modo(Some("aviso")));
        assert!(!despierta_por_modo(None));
    }

    #[test]
    fn marca_final_y_modo() {
        assert_eq!(
            clase_de("hola {clase:tecnico}"),
            Some("tecnico".to_string())
        );
        assert_eq!(clase_de("sin marca"), None);
        assert_eq!(clase_de("x {clase:otra}"), None);
        assert_eq!(modo_de("resultado").expect("known"), Modo::Silencioso);
        assert!(despierta_por_modo(Some("bloqueo")));
        assert!(!despierta_por_modo(Some("resultado")));
    }
}

/// Senders of the system (`messaging.store.SISTEMA`): their wake rule is the class mode.
pub const SISTEMA: [&str; 17] = [
    "check",
    "wake",
    "barrido",
    "lanzador",
    "registrar-pr",
    "vigilante",
    "vigia",
    "gate-cola",
    "mergear",
    "aprobar",
    "dev_worktree",
    "pr-watch",
    "motor",
    "main-rojo",
    "relay",
    "lanzables",
    "tablero",
];
const DESPIERTAN: [&str; 8] = [
    "encargo",
    "decisión-dueño",
    "al-dueño",
    "bloqueo",
    "listo",
    "técnica",
    "aceptación",
    "oportunidades",
];
const INFORMATIVAS: [&str; 3] = ["aviso", "respuesta", "reporte"];
const AVISO_IMPERATIVOS: [&str; 7] = [
    "haz", "avanza", "pide", "corrige", "lanza", "revisa", "cierra",
];

/// `[aviso]` whose first four words carry an imperative (`_aviso_imperativo`).
fn aviso_imperativo(texto: &str) -> bool {
    let t = texto.trim_start();
    let Some(resto) = t
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("[aviso]"))
        .map(|_| &t[7..])
    else {
        return false;
    };
    resto.split_whitespace().take(4).any(|p| {
        let limpio: String = p
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_lowercase() || "áéíóúñ".contains(*c))
            .collect();
        AVISO_IMPERATIVOS.contains(&limpio.as_str())
    })
}

/// Leading `[label]` of a message, lowercased; empty when there is none.
#[must_use]
pub fn etiqueta(texto: &str) -> String {
    texto
        .strip_prefix('[')
        .and_then(|r| r.split_once(']'))
        .filter(|(et, resto)| {
            !et.is_empty() && (resto.is_empty() || resto.starts_with(char::is_whitespace))
        })
        .map(|(et, _)| et.to_lowercase())
        .unwrap_or_default()
}

/// Whether `sender` is a system sender (its messages are never answered).
#[must_use]
pub fn es_sistema(sender: &str) -> bool {
    SISTEMA.contains(&sender)
}

/// The class of a system notice whose writer names none, by its label:
/// `[bloqueo]` blocks, `[al-dueño]` goes to the owner, `[encargo]` asks
/// for an action; anything else is a result that waits to be read.
#[must_use]
pub fn clase_de_aviso(texto: &str) -> Clase {
    match etiqueta(texto).as_str() {
        "bloqueo" => Clase::Bloqueo,
        "al-dueño" | "al-dueno" => Clase::AlDueno,
        "encargo" => Clase::Tecnico,
        _ => Clase::Resultado,
    }
}

/// `texto` with the class mark a system sender needs to wake anyone
/// ([`despierta`] is fail-closed without it); a marked text is kept.
#[must_use]
pub fn marcado(texto: &str) -> String {
    if clase_de(texto).is_some() {
        return texto.to_string();
    }
    format!("{texto} {{clase:{}}}", clase_de_aviso(texto).nombre())
}

/// Whether a message stays silent for wake-up purposes: a system sender
/// whose class does not wake by mode (`despierta_por_modo`, fail-closed).
/// A person or PM message is never silent by this rule.
#[must_use]
pub fn es_silencioso(texto: &str, sender: &str) -> bool {
    es_sistema(sender) && !despierta_por_modo(clase_de(texto).as_deref())
}

/// `messaging.store.despierta`: does a message to a mailbox wake it?
/// System senders follow the class mode; people and the PO, the label.
#[must_use]
pub fn despierta(texto: &str, sender: &str) -> bool {
    if SISTEMA.contains(&sender) {
        return despierta_por_modo(clase_de(texto).as_deref());
    }
    let etiqueta = etiqueta(texto);
    DESPIERTAN.contains(&etiqueta.as_str())
        || !INFORMATIVAS.contains(&etiqueta.as_str())
        || aviso_imperativo(texto)
        || (etiqueta == "respuesta" && cita_mensaje(texto))
}

/// An answer that cites a message (`M-<digits>`) answers a question the
/// recipient asked and may be waiting on: it wakes, unlike a bare report.
fn cita_mensaje(texto: &str) -> bool {
    texto.match_indices("M-").any(|(i, _)| {
        texto[i + 2..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
            && texto[..i]
                .chars()
                .last()
                .is_none_or(|c| !c.is_alphanumeric())
    })
}

#[cfg(test)]
mod tests_despierta {
    use super::despierta;

    #[test]
    fn an_answer_citing_a_message_wakes_and_a_bare_answer_does_not() {
        assert!(despierta("[respuesta] M-7910: D-228 is gone", "claude"));
        assert!(!despierta("[respuesta] D-228 is gone", "claude"));
        assert!(!despierta("[respuesta] see ATM-12", "claude"));
    }

    #[test]
    fn people_wake_by_label_and_informative_ones_only_with_an_imperative() {
        assert!(despierta("[encargo] haz X", "claude"));
        assert!(despierta("[bloqueo] rojo", "dev-T"));
        assert!(despierta("sin etiqueta", "claude"));
        assert!(!despierta("[respuesta] ok", "claude"));
        assert!(!despierta("[aviso] main verde", "claude"));
        assert!(despierta("[aviso] Revisa la PR 12", "claude"));
        assert!(!despierta("[aviso] todo listo; ya está la PR", "claude"));
    }

    #[test]
    fn system_senders_follow_the_class_mode_and_fail_closed() {
        assert!(!despierta("[encargo] sin clase", "gate-cola"));
    }

    #[test]
    fn only_a_system_notice_whose_class_does_not_wake_is_silent() {
        use super::es_silencioso;

        assert!(es_silencioso(
            "[aviso] pedido X: PrAbierta para po {clase:resultado}",
            "motor",
        ));
        assert!(!es_silencioso(
            "[encargo] firma el pedido {clase:firma}",
            "motor",
        ));
        assert!(!es_silencioso(
            "[aviso] pedido X: PrAbierta para po {clase:resultado}",
            "PM-x",
        ));
    }
}
