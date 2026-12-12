//! Gestion, PO and repo resolution (CONS-PRIMITIVAS): the single
//! definitions of `gestion_de`, `po_de` and `repo_de` every crate used to
//! copy, plus the named variants whose semantics actually differed.

use std::path::{Component, Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};

use crate::proyecto::{self, ProyectoConfig};
use crate::roles;

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The gestion a root belongs to: its parent when the root is `inbox`,
/// else the root itself.
#[must_use]
pub fn gestion_de(raiz: &Path) -> PathBuf {
    if raiz.file_name().is_some_and(|n| n == "inbox") {
        raiz.parent().map(Path::to_path_buf).unwrap_or(raiz.into())
    } else {
        raiz.to_path_buf()
    }
}

/// Gestion of `repo`: the dir itself when it carries `inbox/`, else the
/// closest ancestor that does, else `repo` itself.
#[must_use]
pub fn gestion_hasta(repo: &Path) -> PathBuf {
    let mut base: Option<&Path> = Some(repo);
    while let Some(dir) = base {
        if dir.join("inbox").is_dir() {
            return dir.to_path_buf();
        }
        base = dir.parent();
    }
    repo.to_path_buf()
}

/// The management folder of `project`: the declared one (`SCRUM_GESTION`,
/// `GESTION` or the config's `gestion`), or itself.
#[must_use]
pub fn gestion_declarada(project: &Path) -> PathBuf {
    let sistema = Sistema;
    let declarada = sistema
        .var("SCRUM_GESTION")
        .or_else(|| sistema.var("GESTION"))
        .filter(|g| !g.trim().is_empty())
        .or_else(|| proyecto::leer(project).ok().and_then(|c| c.gestion));
    match declarada.as_deref() {
        None | Some("" | "." | "./") => project.to_path_buf(),
        Some(g) if Path::new(g).is_absolute() => PathBuf::from(g),
        Some(g) => project.join(g),
    }
}

/// Gestion resolution behind a `--gestion` flag already extracted by the
/// caller: the flag, else the launcher variables (`SCRUM_GESTION`,
/// `GESTION`, trimmed and returned as-is), else the config's declared
/// gestion (absolute, or joined onto `repo`), else `repo` itself.
#[must_use]
pub fn gestion_de_args(flag: Option<String>, repo: &Path) -> PathBuf {
    if let Some(gestion) = flag {
        return PathBuf::from(gestion);
    }
    let sistema = Sistema;
    for var in ["SCRUM_GESTION", "GESTION"] {
        let crudo = sistema.var(var).unwrap_or_default();
        if !crudo.trim().is_empty() {
            return PathBuf::from(crudo.trim());
        }
    }
    if let Some(gestion) = proyecto::leer(repo)
        .ok()
        .and_then(|c| c.gestion)
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty() && g != "." && g != "./")
    {
        let ruta = PathBuf::from(&gestion);
        if ruta.is_absolute() {
            return ruta;
        }
        return repo.join(ruta);
    }
    repo.to_path_buf()
}

/// Buzon of the PO role over the effective config (`roles.po`); when no
/// mailbox is declared the historic `PO` rules.
#[must_use]
pub fn po_de(config: &ProyectoConfig) -> String {
    let roles_vigentes = config.roles_vigentes();
    roles::buzon_de_rol(&roles_vigentes, "po")
        .unwrap_or(roles::PO_POR_DEFECTO)
        .to_string()
}

/// PO mailbox of the project at `repo`, or the historic `PO` when the
/// config cannot be read.
#[must_use]
pub fn po_de_en(repo: &Path) -> String {
    proyecto::leer(repo)
        .ok()
        .map(|cfg| cfg.roles_vigentes())
        .and_then(|vigentes| roles::buzon_de_rol(&vigentes, "po").map(str::to_string))
        .unwrap_or_else(|| "PO".to_string())
}

/// PO mailbox as the daemon resolved it: the literal `PO` role entry
/// (`buzon_de_rol` with `"PO"`, which does not fall through to the `po`
/// default), else the historic default. Kept as its own variant because
/// unifying it onto [`po_de_en`] would change the daemon's answer for a
/// project that declares a `po` mailbox.
#[must_use]
pub fn po_de_upper(repo: &str) -> String {
    proyecto::leer(Path::new(repo))
        .map(|cfg| cfg.roles_vigentes())
        .ok()
        .and_then(|vigentes| roles::buzon_de_rol(&vigentes, "PO").map(str::to_string))
        .unwrap_or_else(|| roles::PO_POR_DEFECTO.to_string())
}

/// Mailbox of the single role holding `accion` in `repo`, else its PO.
#[must_use]
pub fn po_con_accion(repo: &Path, accion: &str) -> String {
    proyecto::leer(repo)
        .ok()
        .map(|cfg| cfg.roles_vigentes())
        .and_then(|vigentes| roles::buzon_con_accion(&vigentes, accion).map(str::to_string))
        .unwrap_or_else(|| po_de_en(repo))
}

/// The repo under `raiz/*` whose config declares `gestion`, or `gestion`.
#[must_use]
pub fn repo_de(gestion: &Path, raiz: &Path) -> PathBuf {
    let mut repos: Vec<PathBuf> = std::fs::read_dir(raiz)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && (p.join(".agent-relay/proyecto.toml").is_file()
                    || p.join(".agent-relay/local.toml").is_file()
                    || p.join(".scrum.toml").is_file())
        })
        .collect();
    repos.sort();
    for repo in repos {
        let Some(g) = proyecto::leer(&repo)
            .ok()
            .and_then(|c| c.gestion)
            .filter(|d| !d.is_empty())
        else {
            continue;
        };
        if real(&repo.join(g)) == real(gestion) {
            return real(&repo);
        }
    }
    gestion.to_path_buf()
}

/// `<gestion>/.sesiones`, creating only that directory inside an existing
/// gestion (GESTION-SIN-FLAG): a flag-shaped or missing gestion is refused,
/// so a stray `--help` where `<gestion>` was expected never creates a folder.
pub fn sesiones_de(gestion: &Path) -> Result<PathBuf, String> {
    let tiene_flag = gestion
        .components()
        .any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().starts_with('-')));
    if tiene_flag || !gestion.is_dir() {
        return Err(format!(
            "{} no es una carpeta de gestión",
            gestion.display()
        ));
    }
    let dir = gestion.join(".sesiones");
    match std::fs::create_dir(&dir) {
        Ok(()) => Ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(dir),
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}

/// App repo of a gestion through the projects registry (`casa` holds
/// `proyectos.toml`), when registered with a non-empty repo.
#[must_use]
pub fn repo_de_registro(gestion: &Path, casa: &Path) -> Option<String> {
    let registro = crate::registro::leer_registro(&casa.join("proyectos.toml")).ok()?;
    let real_gestion = real(gestion);
    registro.lista().into_iter().find_map(|e| {
        let g = real(Path::new(&e.gestion));
        (g == real_gestion && !e.repo.is_empty()).then(|| e.repo.clone())
    })
}
