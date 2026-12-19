//! Surface port (ORCA-ADAPTER): a surface only HOSTS a harness process in a
//! visible place (a terminal tab of an external UI). It never carries
//! identity, life or control: the harness keeps those, and the surface is
//! optional (without one the launcher starts the dev as always).
//!
//! The engine names no surface: [`crate::fabrica::superficie_con`] is the one
//! name-to-implementation map, exactly like the harness one.

#![forbid(unsafe_code)]

use std::path::Path;

/// A tab the surface already has open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pestana {
    pub id: String,
    pub titulo: String,
}

/// What hosting one command needs.
#[derive(Debug, Clone)]
pub struct Hospedar<'a> {
    /// Directory the command runs in (the dev worktree or the PM checkout).
    pub directorio: &'a Path,
    /// Tab title; also the idempotency key of [`Superficie::abrir`].
    pub titulo: &'a str,
    /// Shell command line the tab runs.
    pub comando: &'a str,
}

/// The shell command line a tab runs: the dev environment, the harness argv
/// and the prompt. `env` takes the assignments as its own arguments, so a
/// value never needs to be understood by the shell beyond quoting.
#[must_use]
pub fn comando(env: &[(String, String)], argv: &[String], prompt: &str) -> String {
    use relay_core::texto::citar;
    let mut partes = vec!["env".to_string()];
    partes.extend(env.iter().map(|(k, v)| citar(&format!("{k}={v}"))));
    partes.extend(argv.iter().map(|a| citar(a)));
    if !prompt.is_empty() {
        partes.push(citar(prompt));
    }
    partes.join(" ")
}

/// The surface port: host one command in a visible tab, find it, close it.
pub trait Superficie {
    /// Name the config declares (`orca`).
    fn nombre(&self) -> &'static str;

    /// Creates a tab for `h`. One per call: a dev retry is a new tab.
    fn crear(&self, h: &Hospedar<'_>) -> Result<(), String>;

    /// Titles currently open.
    fn pestanas(&self) -> Result<Vec<Pestana>, String>;

    /// Creates `h` only when no tab carries its title; `Ok(false)` when one
    /// already does (idempotent, for views).
    fn abrir(&self, h: &Hospedar<'_>) -> Result<bool, String> {
        if self.pestanas()?.iter().any(|p| p.titulo == h.titulo) {
            return Ok(false);
        }
        self.crear(h)?;
        Ok(true)
    }

    /// Closes the tab titled `titulo`; `Ok(false)` when none was open.
    fn cerrar(&self, titulo: &str) -> Result<bool, String> {
        let Some(p) = self.pestanas()?.into_iter().find(|p| p.titulo == titulo) else {
            return Ok(false);
        };
        self.cerrar_id(&p.id)?;
        Ok(true)
    }

    /// Closes the tab with this surface id.
    fn cerrar_id(&self, id: &str) -> Result<(), String>;
}
