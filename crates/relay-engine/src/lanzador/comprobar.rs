//! The real [`Comprobaciones`] of `prepare` (RUST-91A-LANZADOR L3): fresh
//! `origin/main`, the launchable row (`request.check_launch`), a line
//! brought up to date, the canonical entries and the base checks, and the
//! worktree seed.

use super::preparar::{sembrar, Comprobaciones};
use relay_dist::canonicas::{errores, validar_auto_hospedada, validar_consumidor, Instalacion};
use relay_git::arbol::Git;
use serde_json::Value;
use std::path::{Path, PathBuf};

const MAIN: &str = "refs/remotes/origin/main^{commit}";

/// The installed skill (`SCRUM_SKILL` or `~/.agents/skills/scrum-kanban-agents`).
#[must_use]
pub fn skill() -> PathBuf {
    std::env::var("SCRUM_SKILL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || {
                relay_core::entorno::casa()
                    .unwrap_or_default()
                    .join(".agents/skills/scrum-kanban-agents")
            },
            PathBuf::from,
        )
}

/// `installation.modo_auto_hospedado`: only `SCRUM_SELF_HOSTED` naming the
/// project authorizes it.
#[must_use]
pub fn auto_hospedado(project: &Path) -> bool {
    let Ok(esperado) = project.canonicalize() else {
        return false;
    };
    let crudo = std::env::var("SCRUM_SELF_HOSTED").unwrap_or_default();
    crudo
        .split([',', ';', '\n', ':'])
        .map(|p| p.trim().trim_matches(['"', '\'']))
        .filter(|t| !t.is_empty())
        .filter(|t| !["1", "true", "sí", "si", "yes", "on"].contains(&t.to_lowercase().as_str()))
        .any(|t| Path::new(t).canonicalize().is_ok_and(|c| c == esperado))
}

/// `config.ruta_binario`: `Some(pyz)` when the project runs the binary.
pub(crate) fn pyz(project: &Path) -> Option<PathBuf> {
    let crudo = relay_config::proyecto::leer(project).ok()?.relay?;
    if crudo.ends_with(".pyz") {
        return Some(project.join(crudo));
    }
    (crudo.to_lowercase() == "binario").then(|| project.join("relay.pyz"))
}

pub struct Reales<'a, G: Git> {
    pub root: &'a Path,
    pub git: &'a G,
}

impl<G: Git> Reales<'_, G> {
    fn g(&self, dir: &Path, args: &[&str]) -> Result<String, String> {
        self.git.correr(dir, args).map_err(|e| e.to_string())
    }

    /// Hint when local `main` has commits `origin/main` lacks: the launcher
    /// validates `origin/main`, so entries committed but not pushed do not
    /// count yet (MEC_OP 12-11: every dev blocked after init).
    fn sin_push(&self, project: &Path) -> String {
        sin_push_hint(
            self.g(
                project,
                &[
                    "rev-list",
                    "--count",
                    "refs/remotes/origin/main..refs/heads/main",
                ],
            )
            .ok()
            .as_deref(),
        )
    }
}

/// The hint for `count` local commits not on `origin/main` (empty for none).
#[must_use]
pub fn sin_push_hint(count: Option<&str>) -> String {
    match count.and_then(|c| c.trim().parse::<u64>().ok()) {
        Some(n) if n > 0 => format!(
            " — main local lleva {n} commit(s) sin push y el lanzador valida origin/main: \
             git push origin main"
        ),
        _ => String::new(),
    }
}

impl<G: Git> Comprobaciones for Reales<'_, G> {
    fn main_fresco(&self, project: &Path) -> Result<String, String> {
        self.g(project, &["fetch", "origin", "main"])?;
        self.g(project, &["rev-parse", MAIN])
    }

    fn lanzable(&self, gestion: &Path, entry: &Value) -> Result<(), String> {
        match crate::launch_check::check_launch(
            gestion,
            entry.get("id").and_then(Value::as_str).unwrap_or(""),
            entry.get("ticket").and_then(Value::as_str),
            entry.get("linea").and_then(Value::as_str),
            entry
                .get("retry")
                .is_some_and(|r| r.as_bool() == Some(true)),
        ) {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn linea_al_dia(&self, entry: &Value, project: &Path, main: &str) -> Result<String, String> {
        let nombre = entry.get("linea").and_then(Value::as_str).unwrap_or("");
        let ln = relay_request::lineas::leer(self.root, nombre)?;
        let campo = |k: &str| ln.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let mismo = Path::new(&campo("project")).canonicalize().ok() == project.canonicalize().ok();
        if !mismo || ln.get("pm") != entry.get("pm") {
            return Err(format!("la línea {nombre} es de otro PM o proyecto"));
        }
        let rama = campo("branch");
        let punta = self.g(
            project,
            &["rev-parse", &format!("refs/heads/{rama}^{{commit}}")],
        )?;
        if self
            .g(project, &["merge-base", "--is-ancestor", main, &punta])
            .is_err()
        {
            relay_request::lineas_sync::sincronizar_linea(self.root, nombre, true)?;
        }
        Ok(rama)
    }

    fn validar_base(&self, project: &Path, base: &str, main: &str) -> Result<(), String> {
        let adapters = skill().join("adapters");
        let pyz = pyz(project);
        let auto = auto_hospedado(project);
        let gestion = relay_config::gestion_declarada(project);
        let i = Instalacion {
            adapters: &adapters,
            pyz: pyz.as_deref(),
            binario: pyz.is_some(),
            auto_hospedado: auto,
            gestion: &gestion,
        };
        let faltan = errores(project, &i);
        if !faltan.is_empty() {
            return Err(format!(
                "instala las entradas canónicas antes de lanzar: {}",
                faltan.join(", ")
            ));
        }
        if auto {
            validar_auto_hospedada(project, base, main, &adapters, &skill())
        } else {
            validar_consumidor(project, main, pyz.is_some(), &adapters)
        }
        .map_err(|e| format!("{e}{}", self.sin_push(project)))
    }

    fn sembrar(&self, project: &Path, dir: &Path) {
        let _ = sembrar(project, dir);
    }
}

#[cfg(test)]
mod pruebas {
    use super::sin_push_hint;

    #[test]
    fn unpushed_main_names_the_push() {
        assert!(sin_push_hint(Some("3\n")).contains("3 commit(s) sin push"));
        assert!(sin_push_hint(Some("3")).contains("git push origin main"));
        assert_eq!(sin_push_hint(Some("0")), "");
        assert_eq!(sin_push_hint(None), "");
    }
}
