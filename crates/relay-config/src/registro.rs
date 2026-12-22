//! Registro de proyectos (`proyectos.toml`): repo y gestión por proyecto.
//!
//! Espejo de `scripts/core/projects.py`: cada proyecto trae `repo` y
//! `gestion`; las gestiones pausadas no se barren. El `casa` (de
//! `AGENT_RELAY_DIR` o `~/.agent-relay`) lo resuelve quien llama: aquí solo
//! entra la ruta del archivo, sin `std::env`. Lee quien sea; escribe
//! `relay setup`, a través de [`registrar_proyecto`].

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

/// El registro: proyectos y pausas. Se lee aquí; lo escribe `relay setup`
/// ([`registrar_proyecto`]).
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

/// `ruta` as an absolute path for the registry: canonicalized (symlinks
/// followed, Windows verbatim prefix dropped) when it exists, the verbatim
/// stripped spelling when it is already absolute, `None` otherwise.
fn ruta_absoluta(ruta: &Path) -> Option<std::path::PathBuf> {
    relay_core::fs::canonical(ruta).ok().or_else(|| {
        ruta.is_absolute()
            .then(|| relay_core::fs::sin_verbatim(ruta))
    })
}

/// Adds `[[proyecto]]` with absolute `repo` and `gestion` to the registry at
/// `camino`, creating the file and its directory when missing. What was
/// already there (comments, other projects, `[[pausado]]`) is kept byte for
/// byte: the new entry is appended and written through a temporary file in
/// the same directory plus a rename.
///
/// `Ok(true)` when the entry was added, `Ok(false)` when that exact pair was
/// already registered and the file was left untouched. Paths compare through
/// [`relay_core::fs::misma_ruta`], never as text, so a symlink or the Windows
/// spelling of a registered path does not duplicate the entry. When the repo
/// is already registered with a different gestion, or the file cannot be
/// read, the error names the file and the entry and nothing is changed.
pub fn registrar_proyecto(camino: &Path, repo: &Path, gestion: &Path) -> Result<bool, Error> {
    let registro = leer_registro(camino)?;
    let (Some(repo), Some(gestion)) = (ruta_absoluta(repo), ruta_absoluta(gestion)) else {
        return Err(Error::Registro {
            ruta: camino.display().to_string(),
            motivo: format!(
                "repo {} and gestion {} must be absolute paths",
                repo.display(),
                gestion.display()
            ),
        });
    };
    for entrada in &registro.proyecto {
        if relay_core::fs::misma_ruta(&repo, Path::new(&entrada.repo)) {
            if relay_core::fs::misma_ruta(&gestion, Path::new(&entrada.gestion)) {
                return Ok(false);
            }
            return Err(Error::Registro {
                ruta: camino.display().to_string(),
                motivo: format!(
                    "repo {} already registered with gestion {}; fix that entry or \
                     register the project with that gestion",
                    entrada.repo, entrada.gestion
                ),
            });
        }
    }
    let anterior = match std::fs::read_to_string(camino) {
        Ok(texto) => texto,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(Error::Io {
                ruta: camino.display().to_string(),
                motivo: e.to_string(),
            });
        }
    };
    let entrada = EntradaRegistro {
        repo: repo.to_string_lossy().into_owned(),
        gestion: gestion.to_string_lossy().into_owned(),
    };
    let cuerpo = toml::to_string(&entrada).map_err(|e| Error::Registro {
        ruta: camino.display().to_string(),
        motivo: format!("cannot serialize the entry for repo {} ({e})", entrada.repo),
    })?;
    let mut nuevo = anterior;
    if !nuevo.is_empty() {
        if !nuevo.ends_with('\n') {
            nuevo.push('\n');
        }
        if !nuevo.ends_with("\n\n") {
            nuevo.push('\n');
        }
    }
    nuevo.push_str("[[proyecto]]\n");
    nuevo.push_str(&cuerpo);
    let padre = camino.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(padre) = padre {
        std::fs::create_dir_all(padre).map_err(|e| Error::Io {
            ruta: camino.display().to_string(),
            motivo: format!("cannot create {} ({e})", padre.display()),
        })?;
    }
    let nombre = camino
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "proyectos.toml".to_string());
    let tmp = match padre {
        Some(padre) => padre.join(format!(".{nombre}.{}.tmp", std::process::id())),
        None => std::path::PathBuf::from(format!(".{nombre}.{}.tmp", std::process::id())),
    };
    let escribir = |destino: &Path, texto: &str| -> Result<(), Error> {
        std::fs::write(destino, texto).map_err(|e| Error::Io {
            ruta: camino.display().to_string(),
            motivo: format!("cannot write {} ({e})", destino.display()),
        })
    };
    if let Err(e) = escribir(&tmp, &nuevo) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // The rename goes through the shared primitive, which waits out a
    // Windows handle still open on the tree.
    if let Err(e) = relay_core::fs::rename(&tmp, camino) {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Io {
            ruta: camino.display().to_string(),
            motivo: format!(
                "cannot replace {} with {} ({e})",
                camino.display(),
                tmp.display()
            ),
        });
    }
    Ok(true)
}
