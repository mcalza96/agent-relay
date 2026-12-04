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
            Self::Tecnico => "pm",
            Self::Resultado => "pm",
            Self::Estado => "po",
            Self::Bloqueo => "po",
        }
    }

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

    /// Every class, for table tests.
    #[must_use]
    pub fn todas() -> [Clase; 8] {
        [
            Self::Firma,
            Self::Autorizacion,
            Self::Decision,
            Self::AlDueno,
            Self::Tecnico,
            Self::Resultado,
            Self::Estado,
            Self::Bloqueo,
        ]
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
        let filas: Vec<(&str, &str, &str)> = Clase::todas()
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
                ("tecnico", "pm", "buzon-despierta"),
                ("resultado", "pm", "buzon-silencioso"),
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
