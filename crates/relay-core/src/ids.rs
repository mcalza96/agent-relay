//! IDs como newtypes: un pedido, un buzon y una sesion no se confunden.
//!
//! Ningun ID implementa `From<String>`: solo se construyen validando con
//! `nuevo` (o `parse`), asi un `String` suelto nunca ocupa el lugar de otro.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Lo que puede fallar al construir un ID desde texto o ruta.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ErrorId {
    /// El texto viene vacio o solo con espacios.
    #[error("id vacio")]
    Vacio,
    /// El texto trae controles, es muy largo o no cumple el formato del ID.
    #[error("id invalido: {0}")]
    Invalido(String),
    /// La ruta no es absoluta.
    #[error("la raiz del proyecto debe ser absoluta: {0}")]
    NoAbsoluta(String),
}

fn texto_plano(valor: &str, que: &str) -> Result<(), ErrorId> {
    if valor.is_empty() || valor.trim().is_empty() {
        return Err(ErrorId::Vacio);
    }
    if valor.len() > 256 || valor.chars().any(|c| c.is_control()) {
        return Err(ErrorId::Invalido(que.to_string()));
    }
    Ok(())
}

fn sin_espacios(valor: &str, que: &str) -> Result<(), ErrorId> {
    texto_plano(valor, que)?;
    if valor.chars().any(char::is_whitespace) {
        return Err(ErrorId::Invalido(que.to_string()));
    }
    Ok(())
}

fn hexadecimal(valor: &str, que: &str) -> Result<(), ErrorId> {
    if !(7..=64).contains(&valor.len())
        || !valor.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(ErrorId::Invalido(que.to_string()));
    }
    Ok(())
}

/// Declara un ID de texto con validacion al nacer y sin `From<String>`.
macro_rules! id_texto {
    ($nombre:ident, valida: $valida:path) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $nombre(String);

        impl $nombre {
            /// Construye validando; falla con [`ErrorId`] en vez de un default.
            pub fn nuevo(valor: impl Into<String>) -> Result<Self, ErrorId> {
                let texto = valor.into();
                $valida(&texto, stringify!($nombre))?;
                Ok(Self(texto))
            }

            /// Vista prestada, sin duenyo.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl<'de> Deserialize<'de> for $nombre {
            fn deserialize<D>(d: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                let texto = String::deserialize(d)?;
                Self::nuevo(texto).map_err(serde::de::Error::custom)
            }
        }

        impl fmt::Display for $nombre {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $nombre {
            type Err = ErrorId;

            fn from_str(valor: &str) -> Result<Self, Self::Err> {
                Self::nuevo(valor.to_string())
            }
        }

        impl AsRef<str> for $nombre {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

id_texto!(PedidoId, valida: texto_plano);
id_texto!(IntentoId, valida: texto_plano);
id_texto!(Ticket, valida: sin_espacios);
id_texto!(Buzon, valida: texto_plano);
id_texto!(SesionId, valida: texto_plano);
id_texto!(Sha, valida: hexadecimal);
id_texto!(ArbolId, valida: hexadecimal);

/// Numero de PR en el forjador: `u64` con cero prohibido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NumeroPr(u64);

impl NumeroPr {
    /// Construye validando que no sea cero.
    pub fn nuevo(valor: u64) -> Result<Self, ErrorId> {
        if valor == 0 {
            return Err(ErrorId::Invalido("NumeroPr".to_string()));
        }
        Ok(Self(valor))
    }

    /// El numero como entero.
    #[must_use]
    pub fn get(self) -> u64 {
        self.0
    }
}

impl<'de> Deserialize<'de> for NumeroPr {
    fn deserialize<D>(d: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let valor = u64::deserialize(d)?;
        Self::nuevo(valor).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for NumeroPr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl FromStr for NumeroPr {
    type Err = ErrorId;

    fn from_str(valor: &str) -> Result<Self, Self::Err> {
        let numero: u64 = valor
            .parse()
            .map_err(|_| ErrorId::Invalido("NumeroPr".to_string()))?;
        Self::nuevo(numero)
    }
}

/// Raiz del proyecto: siempre absoluta, se valida al construirse.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RaizProyecto(PathBuf);

impl RaizProyecto {
    /// Construye solo si la ruta es absoluta.
    pub fn nueva(ruta: impl AsRef<Path>) -> Result<Self, ErrorId> {
        let ruta = ruta.as_ref();
        if !ruta.is_absolute() {
            return Err(ErrorId::NoAbsoluta(ruta.display().to_string()));
        }
        Ok(Self(ruta.to_path_buf()))
    }

    /// Vista prestada de la ruta.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl<'de> Deserialize<'de> for RaizProyecto {
    fn deserialize<D>(d: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let texto = String::deserialize(d)?;
        Self::nueva(texto).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for RaizProyecto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.display())
    }
}

impl FromStr for RaizProyecto {
    type Err = ErrorId;

    fn from_str(valor: &str) -> Result<Self, Self::Err> {
        Self::nueva(valor)
    }
}

impl AsRef<Path> for RaizProyecto {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}
