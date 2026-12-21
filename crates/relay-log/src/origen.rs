//! El origen de un evento (`eventos.origen`, UNIQUE), asignado dentro de
//! su escritura.
//!
//! Un origen numerado solo lleva el prefijo: el escritor lee el próximo
//! id (`MAX(id) + 1`, en [`crate::consultas`]) ya dentro de su
//! transacción `Immediate`, donde ningún otro escritor puede intercalarse,
//! y guarda `<prefijo>#<id>`. Leer ese número antes de abrir la
//! transacción dejaba a dos procesos en el mismo segundo con el mismo
//! origen y el segundo caía contra el UNIQUE.
//!
//! Un origen fijo se guarda tal cual: es idempotencia real, cuando el
//! mismo hecho repetido debe chocar contra el UNIQUE en vez de escribir
//! una fila nueva (un reintento con el mismo origen no duplica).

use rusqlite::Connection;

use crate::Error;

/// De dónde viene un evento: fijo (idempotencia) o numerado por la escritura.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origen {
    /// El texto exacto, tal cual lo pasa quien llama.
    Fijo(String),
    /// Prefijo: la escritura le agrega `#<id>` con el id leído en su transacción.
    Numerado(String),
}

impl Origen {
    /// Origen exacto e idempotente: se conserva tal cual.
    pub fn fijo(texto: impl Into<String>) -> Self {
        Self::Fijo(texto.into())
    }

    /// Prefijo al que la escritura agrega `#<id>` dentro de su transacción.
    pub fn numerado(prefijo: impl Into<String>) -> Self {
        Self::Numerado(prefijo.into())
    }

    /// El texto del origen (para un numerado, solo su prefijo): contexto de error.
    #[must_use]
    pub fn prefijo(&self) -> &str {
        match self {
            Self::Fijo(texto) | Self::Numerado(texto) => texto,
        }
    }

    /// El origen de la escritura `indice` de un acto que registra varios
    /// eventos: un fijo conserva su sufijo `#<indice>` histórico; un
    /// numerado resuelve cada evento por separado en la transacción.
    pub(crate) fn para_evento(&self, indice: usize) -> Self {
        match self {
            Self::Fijo(texto) if indice > 0 => Self::Fijo(format!("{texto}#{indice}")),
            otro => otro.clone(),
        }
    }

    /// Resuelve el texto a guardar leyendo el id dentro de la transacción
    /// del escritor. Es el único lugar que numera orígenes.
    pub(crate) fn resolver(&self, tx: &Connection) -> Result<String, Error> {
        match self {
            Self::Fijo(texto) => Ok(texto.clone()),
            Self::Numerado(prefijo) => Ok(format!(
                "{prefijo}#{}",
                crate::consultas::next_event_id(tx)?
            )),
        }
    }
}

impl From<&str> for Origen {
    fn from(texto: &str) -> Self {
        Self::Fijo(texto.to_string())
    }
}

impl From<&String> for Origen {
    fn from(texto: &String) -> Self {
        Self::Fijo(texto.clone())
    }
}
