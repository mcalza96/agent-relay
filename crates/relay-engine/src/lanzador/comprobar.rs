//! The real [`Comprobaciones`] of `prepare` (RUST-91A-LANZADOR L3): fresh
//! `origin/main`, a line brought up to date, the canonical entries and the
//! base checks, and the worktree seed.

use crate::lanzador::preparar::{sembrar, Comprobaciones};
use relay_dist::canonicas::{errores, validar_auto_hospedada, validar_consumidor, Instalacion};
use relay_git::arbol::Git;
use std::path::{Path, PathBuf};

const MAIN: &str = "refs/remotes/origin/main^{commit}";

/// The installed skill (`AGENT_RELAY_SKILL` or `~/.agents/skills/agent-relay`).
#[must_use]
pub fn skill() -> PathBuf {
    relay_core::fs::skill_dir()
}

/// `installation.modo_auto_hospedado`: only `AGENT_RELAY_SELF_HOSTED` naming the
/// project authorizes it.
#[must_use]
pub fn auto_hospedado(project: &Path) -> bool {
    let Ok(esperado) = relay_core::fs::canonical(project) else {
        return false;
    };
    let crudo = std::env::var("AGENT_RELAY_SELF_HOSTED").unwrap_or_default();
    crudo
        .split([',', ';', '\n', ':'])
        .map(|p| p.trim().trim_matches(['"', '\'']))
        .filter(|t| !t.is_empty())
        .filter(|t| !["1", "true", "sí", "si", "yes", "on"].contains(&t.to_lowercase().as_str()))
        .any(|t| relay_core::fs::canonical(Path::new(t)).is_ok_and(|c| c == esperado))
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

fn relativo_a_base(ruta: &str, bases: &[&Path]) -> String {
    let p = Path::new(ruta);
    for base in bases {
        if let Ok(rel) = p.strip_prefix(base) {
            return rel.to_string_lossy().into_owned();
        }
    }
    // `has_root`, not `is_relative`: on Windows a path without a drive
    // (`/a/b`) is not absolute, and it would travel whole.
    if !p.has_root() {
        ruta.to_string()
    } else {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "…".to_string())
    }
}

/// Short notice for missing canonical entries: exact count, a capped
/// sample of relative paths, the command that installs them
/// (`relay install <proyecto>`, the first of `bases` — the project in
/// `validar_base` — quoted with `relay_core::citar` so it survives
/// being copied into a shell) and the command that lists them all
/// (`relay setup --check`, whose `install-entries` row runs the same
/// entries check — `cmd/setup.rs` via `cmd/dist.rs::chequeo_install`).
/// The sample paths are never absolute (stale copies arrive absolute
/// under the gestion folder) and never the full list: the same refusal
/// is reported once per pedido, so the list would repeat verbatim. The
/// 320 budget keeps the text under 400 chars even with the launcher's
/// own prefix/suffix around this error.
#[must_use]
pub fn aviso_faltantes(faltan: &[String], bases: &[&Path]) -> String {
    const MAX: usize = 320;
    const TOPE: usize = 5;
    let rels: Vec<String> = faltan.iter().map(|f| relativo_a_base(f, bases)).collect();
    let total = rels.len();
    let cola_install = match bases.first() {
        Some(proyecto) => format!(
            " — corre `relay install {}`",
            relay_core::citar(&proyecto.display().to_string())
        ),
        None => String::new(),
    };
    let montar = |muestra: &[String]| {
        let mas = if muestra.len() < total {
            format!(", y {} más", total - muestra.len())
        } else {
            String::new()
        };
        format!(
            "instala las entradas canónicas antes de lanzar: faltan {total} ({}{mas}){cola_install} — lista completa: relay setup --check",
            muestra.join(", ")
        )
    };
    let mut muestra: Vec<String> = Vec::new();
    for rel in rels.iter().take(TOPE) {
        let mut prueba = muestra.clone();
        prueba.push(rel.clone());
        if montar(&prueba).len() <= MAX {
            muestra = prueba;
        } else {
            break;
        }
    }
    if muestra.is_empty() {
        if let Some(primera) = rels.first() {
            let mut trunc = primera.clone();
            while !trunc.is_empty() && montar(&[format!("{trunc}…")]).len() > MAX {
                trunc.pop();
            }
            muestra.push(format!("{trunc}…"));
        }
    }
    montar(&muestra)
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

    fn validar_base(&self, project: &Path, base: &str, main: &str) -> Result<(), String> {
        let adapters = skill().join("adapters");
        let auto = auto_hospedado(project);
        let gestion = relay_config::gestion_declarada(project);
        let i = Instalacion {
            adapters: &adapters,
            gestion: &gestion,
        };
        let faltan = errores(project, &i);
        if !faltan.is_empty() {
            return Err(aviso_faltantes(&faltan, &[project, gestion.as_path()]));
        }
        if auto {
            validar_auto_hospedada(project, base, main, &adapters, &skill())
        } else {
            validar_consumidor(project, main, &adapters)
        }
        .map_err(|e| format!("{e}{}", self.sin_push(project)))
    }

    fn sembrar(&self, project: &Path, dir: &Path) {
        let _ = sembrar(project, dir);
    }
}

#[cfg(test)]
mod pruebas {
    use super::{aviso_faltantes, sin_push_hint};
    use std::path::Path;

    #[test]
    fn aviso_faltantes_con_51_entradas_mide_menos_de_400_y_nombra_el_comando() {
        let faltan: Vec<String> = (0..51)
            .map(|i| format!("/proyecto/.motor/plugin/entrada-{i:02}.js"))
            .collect();
        let bases: Vec<&Path> = vec![Path::new("/proyecto")];
        let t = aviso_faltantes(&faltan, &bases);
        assert!(t.len() < 400, "{} chars: {t}", t.len());
        assert!(t.contains("faltan 51"), "{t}");
        assert!(t.contains(".motor/plugin/entrada-00.js"), "{t}");
        assert!(t.contains(", y 46 más"), "{t}");
        assert!(t.contains("lista completa: relay setup --check"), "{t}");
        assert!(t.contains("corre `relay install /proyecto`"), "{t}");
        assert!(
            !t.contains("/proyecto/.motor"),
            "la muestra va sin rutas absolutas: {t}"
        );
    }

    #[test]
    fn aviso_faltantes_relativiza_la_gestion_y_trunca_una_ruta_enorme() {
        let bases: Vec<&Path> = vec![Path::new("/proyecto"), Path::new("/gestion")];
        let t = aviso_faltantes(&["/gestion/adapters/implante.js".to_string()], &bases);
        assert!(t.contains("faltan 1 (adapters/implante.js)"), "{t}");
        assert!(!t.contains("más"), "{t}");
        // Una base que no calca (p. ej. ruta resuelta por enlace) nunca
        // deja pasar la ruta absoluta: queda solo el nombre de fichero.
        let t = aviso_faltantes(&["/otro/lugar/entrada.js".to_string()], &bases);
        assert!(t.contains("faltan 1 (entrada.js)"), "{t}");
        assert!(!t.contains("/otro"), "{t}");
        let enorme = format!("/proyecto/{}", "x".repeat(500));
        let t = aviso_faltantes(&[enorme], &bases);
        assert!(t.len() <= 320, "{} chars: {t}", t.len());
        assert!(t.contains("relay setup --check"), "{t}");
    }

    /// COMANDOS-COPIABLES 2: el rechazo por entradas faltantes nombra
    /// `relay install <proyecto>` con la ruta citada para la shell.
    #[test]
    fn aviso_faltantes_nombra_relay_install_con_la_ruta_citada() {
        let proyecto = Path::new("/tmp/proyecto de D'Paolo/app viaje");
        let bases: Vec<&Path> = vec![proyecto, Path::new("/tmp/gestion inventada")];
        let faltan = vec!["/tmp/proyecto de D'Paolo/app viaje/adapters/implante.js".to_string()];
        let t = aviso_faltantes(&faltan, &bases);
        assert!(
            t.contains("corre `relay install '/tmp/proyecto de D'\\''Paolo/app viaje'`"),
            "debe nombrar relay install con la ruta citada: {t}"
        );
        assert!(t.len() < 400, "{} chars: {t}", t.len());
    }

    #[test]
    fn unpushed_main_names_the_push() {
        assert!(sin_push_hint(Some("3\n")).contains("3 commit(s) sin push"));
        assert!(sin_push_hint(Some("3")).contains("git push origin main"));
        assert_eq!(sin_push_hint(Some("0")), "");
        assert_eq!(sin_push_hint(None), "");
    }
}
