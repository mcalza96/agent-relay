//! Enrutador del binario `relay` (RUST-00).
//!
//! Un subcomando migrado se atiende nativo. Uno no migrado hace
//! `exec python3 <repo>/scripts/cli/relay.py <argv>` con el mismo argv,
//! el stdin heredado y el mismo código de salida; `RELAY_DESDE_RUST=1`
//! impide el bucle (`scripts/relay.py` no re-ejecuta el binario).
//!
//! Hoy `MIGRADOS` está vacío: todo se enruta a Python. Cada ticket posterior
//! mueve un subcomando a nativo y lo anota ahí.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Subcomandos ya migrados a nativo. Vacío en RUST-00.
pub const MIGRADOS: &[&str] = &[];

pub const INTERPRETE: &str = "python3";

/// Marca que impide el bucle relay→Python→relay. La pone el binario al
/// enrutar; `scripts/relay.py` la respeta y sigue en Python.
pub const MARCA_DESDE_RUST: &str = "RELAY_DESDE_RUST";

/// Subcomandos con parser propio en `scripts/cli/relay.py` (`PROPIOS`): también
/// están sin migrar y se enrutan igual. Van aparte para que se vea que la
/// lista completa de `relay --help` es `COMANDOS + PROPIOS`.
pub const PROPIOS: &[&str] = &[
    "ancla",
    "config",
    "fusionar-registro",
    "gate",
    "generar",
    "hotspots",
    "init",
    "metricas",
    "quien",
    "registrar",
    "registro",
    "verificar",
];

/// Subcomandos de hoy: `turn.modulos()` medido en RUST-00 (40; misma lista
/// que `crates/relay-cli/tests/fixtures/cli_baseline.json`). Un nombre listado aquí
/// existe como subcomando clap; los que `main.rs` atiende nativo (RUST-82
/// `metricas`, RUST-84A-1 `check_report`, ...) se interceptan antes de
/// enrutar, el resto se enruta a Python.
pub const COMANDOS: &[&str] = &[
    "archivar",
    "autorizacion",
    "away",
    "barrido",
    "barrido_maquina",
    "build",
    "candados",
    "check_report",
    "costo_fondo",
    "despertar",
    "despliegue",
    "dev_worktree",
    "estado",
    "focus",
    "frontera",
    "gate_cola",
    "harness",
    "inbox",
    "install",
    "lanzar",
    "medir",
    "motor",
    "observa",
    "panel",
    "pendientes",
    "proyectos",
    "publicar",
    "recursos",
    "roles",
    "skill_al_dia",
    "stale_worktrees",
    "status",
    "trinquete",
    "update",
    "wake",
];

/// ¿Está migrado este subcomando a nativo?
pub fn es_migrado(subcomando: &str) -> bool {
    MIGRADOS.contains(&subcomando)
}

/// Raíz del repo o de la skill instalada: el primer ancestro (del ejecutable,
/// luego del cwd) que contiene `scripts/cli/relay.py`. `RELAY_REPO` la fija
/// (solo tests).
pub fn raiz_repo() -> Option<PathBuf> {
    if let Ok(fija) = env::var("RELAY_REPO") {
        let base = PathBuf::from(fija);
        if base.join("scripts").join("cli").join("relay.py").is_file() {
            return Some(base);
        }
        return None;
    }
    let mut puntos: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = env::current_exe() {
        puntos.push(exe);
    }
    if let Ok(cwd) = env::current_dir() {
        puntos.push(cwd);
    }
    puntos.into_iter().find_map(|punto| {
        let mut base: Option<&Path> = Some(&punto);
        while let Some(dir) = base {
            if dir.join("scripts").join("cli").join("relay.py").is_file() {
                return Some(dir.to_path_buf());
            }
            base = dir.parent();
        }
        None
    })
}

/// argv para Python: `[python3, cli/relay.py, subcomando, resto...]`.
pub fn argv_python(cli: &Path, subcomando: &str, resto: &[String]) -> Vec<String> {
    let mut argv = Vec::with_capacity(resto.len() + 3);
    argv.push(INTERPRETE.to_string());
    argv.push(cli.to_string_lossy().into_owned());
    argv.push(subcomando.to_string());
    argv.extend(resto.iter().cloned());
    argv
}

/// Comando listo para `exec`: hereda stdio y entorno, pone
/// `RELAY_DESDE_RUST=1` y antepone el directorio `scripts/` a `PYTHONPATH`
/// (invocar `cli/relay.py` directo no deja `core` importable sin él).
/// `None` si no se encuentra `scripts/cli/relay.py`.
pub fn comando(subcomando: &str, resto: &[String]) -> Option<Command> {
    comando_en(&raiz_repo()?, subcomando, resto)
}

/// [`comando`] over a given skill root (a gate child runs on a snapshot).
pub fn comando_en(raiz: &Path, subcomando: &str, resto: &[String]) -> Option<Command> {
    let cli = raiz.join("scripts").join("cli").join("relay.py");
    let argv = argv_python(&cli, subcomando, resto);
    let scripts = cli.parent()?.parent()?.to_path_buf();
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.env(MARCA_DESDE_RUST, "1");
    let pasado = env::var("PYTHONPATH").unwrap_or_default();
    let junto = if pasado.is_empty() {
        scripts.to_string_lossy().into_owned()
    } else {
        format!("{}:{pasado}", scripts.display())
    };
    cmd.env("PYTHONPATH", junto);
    Some(cmd)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn f0_nada_migrado_todo_se_enruta() {
        assert!(MIGRADOS.is_empty(), "en RUST-00 todo se enruta a Python");
        for cmd in COMANDOS.iter().chain(PROPIOS) {
            assert!(!es_migrado(cmd), "{cmd} no puede estar migrado en RUST-00");
        }
    }

    /// Claves de la fixture plana `{"comando": codigo, ...}` sin serde.
    fn claves_baseline(texto: &str) -> Vec<&str> {
        let mut claves = Vec::new();
        let mut resto = texto;
        while let Some(inicio) = resto.find('"') {
            let despues = &resto[inicio + 1..];
            match despues.find('"') {
                Some(fin) => {
                    if despues[fin + 1..].trim_start().starts_with(':') {
                        claves.push(&despues[..fin]);
                    }
                    resto = &despues[fin + 1..];
                }
                None => break,
            }
        }
        claves
    }

    #[test]
    fn comandos_cubren_la_linea_base() {
        let raiz = raiz_repo().expect("el test corre dentro del repo");
        let texto = std::fs::read_to_string(
            raiz.join("crates")
                .join("relay-cli")
                .join("tests")
                .join("fixtures")
                .join("cli_baseline.json"),
        )
        .expect("existe la fixture cli_baseline.json");
        for cmd in claves_baseline(&texto) {
            assert!(
                COMANDOS.contains(&cmd),
                "{cmd} está en la línea base pero el binario no lo lista"
            );
        }
    }

    #[test]
    fn argv_python_llega_intacto() {
        let resto = vec![
            "--help".to_string(),
            "valor con espacios".to_string(),
            "--flag=con=iguales".to_string(),
        ];
        let argv = argv_python(Path::new("/r/scripts/cli/relay.py"), "inbox", &resto);
        assert_eq!(
            argv,
            vec![
                "python3".to_string(),
                "/r/scripts/cli/relay.py".to_string(),
                "inbox".to_string(),
                "--help".to_string(),
                "valor con espacios".to_string(),
                "--flag=con=iguales".to_string(),
            ]
        );
    }
}
