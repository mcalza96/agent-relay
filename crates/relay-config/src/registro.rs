//! Registro de proyectos (`proyectos.toml`): repo y gestión por proyecto.
//!
//! Espejo de solo lectura de `scripts/core/projects.py`: cada proyecto trae
//! `repo` y `gestion`; las gestiones pausadas no se barren. El `casa` (de
//! `AGENT_RELAY_DIR` o `~/.agent-relay`) lo resuelve quien llama: aquí solo
//! entra la ruta del archivo, sin `std::env`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::Error;

/// Un proyecto registrado: repo y gestión, nada más.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntradaRegistro {
    pub repo: String,
    pub gestion: String,
}

/// Una gestión pausada: el fondo no la barre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pausado {
    pub gestion: String,
}

/// El registro: proyectos y pausas. Solo se lee; escribe `relay init`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Registro {
    #[serde(default)]
    pub proyecto: Vec<EntradaRegistro>,
    #[serde(default)]
    pub pausado: Vec<Pausado>,
}

impl Registro {
    /// Proyectos ordenados por repo, como `projects.lista`.
    #[must_use]
    pub fn lista(&self) -> Vec<&EntradaRegistro> {
        let mut salida: Vec<&EntradaRegistro> = self.proyecto.iter().collect();
        salida.sort_by(|a, b| a.repo.cmp(&b.repo));
        salida
    }

    /// ¿Está pausada esta gestión? Compara por ruta absoluta, como Python.
    #[must_use]
    pub fn pausada(&self, gestion: &str) -> bool {
        self.pausado.iter().any(|p| p.gestion == gestion)
    }
}

/// Lee el registro; sin archivo rige vacío (igual que `projects.leer`).
pub fn leer_registro(camino: &Path) -> Result<Registro, Error> {
    let texto = match std::fs::read_to_string(camino) {
        Ok(texto) => texto,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Registro::default()),
        Err(e) => {
            return Err(Error::Io {
                ruta: camino.display().to_string(),
                motivo: e.to_string(),
            });
        }
    };
    toml::from_str(&texto).map_err(|e| Error::Registro {
        ruta: camino.display().to_string(),
        motivo: e.to_string(),
    })
}
