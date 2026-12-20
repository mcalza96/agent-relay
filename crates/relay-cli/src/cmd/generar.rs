//! `relay generar [proyecto]`: generated tree, natively (RUST-94).
//!
//! Ports `cmd_generar` from the deleted `scripts/cli/relay.py`: the text
//! comes from `relay-gate::arbol_fuente` (same source, same bytes), and the
//! missing root keys are completed like `_completar_config`. Prints the
//! same `OK` line as Python and exits 0; an unreadable config exits 1;
//! misuse exits 2.
//!
//! Intentional deviations from Python (listed in the R1 report):
//! - No post-generation row repair (`_reparar_tras_generar` needed the motor
//!   bridge): rows re-register with `relay registrar --rol <role>`.
//!
//! The config is validated with the strict reader
//! (`relay_config::proyecto::leer_estricto`) before anything is written: a
//! misspelled key fails here naming it (CONFIG-DESFASE-BINARIO), while every
//! other reader tolerates keys this binary does not know yet.

use std::path::{Path, PathBuf};

fn uso() -> i32 {
    eprintln!("uso: relay generar [proyecto]");
    2
}

/// The skill source: the checkout that owns this binary (a dev tree has
/// `SKILL.md` at its root), else the installed skill. `None` when neither
/// has the skill files.
fn skill() -> Option<PathBuf> {
    relay_core::raiz::raiz_repo()
        .filter(|raiz| raiz.join("SKILL.md").is_file())
        .or_else(|| Some(relay_core::fs::skill_dir()).filter(|s| s.join("SKILL.md").is_file()))
}

/// Writes the dev extract (SKILL-DEV-EXTRACTO) beside the generated tree:
/// one source, the skill, and the launcher embeds the text in the dev
/// prompt. A missing skill or a renamed heading leaves a note, never a
/// failed `generar`.
fn escribir_extracto_dev(proyecto: &Path, cambios: &mut Vec<String>) {
    let Some(skill) = skill() else {
        eprintln!(
            "relay generar: sin skill a mano: no se genera {}",
            relay_dist::extracto::ARCHIVO
        );
        return;
    };
    let texto = match relay_dist::extracto::dev(&skill) {
        Ok(texto) => texto,
        Err(motivo) => {
            eprintln!("relay generar: {motivo}");
            return;
        }
    };
    let ruta = proyecto
        .join(".agent-relay")
        .join(relay_dist::extracto::ARCHIVO);
    if std::fs::read_to_string(&ruta).ok().as_deref() == Some(texto.as_str()) {
        return;
    }
    match std::fs::write(&ruta, texto) {
        Ok(()) => cambios.push(relay_dist::extracto::ARCHIVO.to_string()),
        Err(e) => eprintln!(
            "relay generar: no se escribe {}: {e}",
            relay_dist::extracto::ARCHIVO
        ),
    }
}

/// Adds the missing root keys before the first table, like
/// `_completar_config`; never touches private paths.
fn completar_config(proyecto: &Path, valor: &toml::map::Map<String, toml::Value>) -> Vec<String> {
    let ruta = proyecto.join(".agent-relay").join("proyecto.toml");
    let texto = std::fs::read_to_string(&ruta).unwrap_or_default();
    let mut nuevas = Vec::new();
    let declara = |texto: &str, clave: &str| {
        texto.lines().any(|l| {
            let sin_comentario = l.split('#').next().unwrap_or("");
            let nombre = sin_comentario.trim_start();
            nombre
                .strip_prefix(clave)
                .is_some_and(|resto| resto.trim_start().starts_with('='))
        })
    };
    if !declara(&texto, "gate") {
        if let Some(gate) = valor.get("gate") {
            let json = serde_json::to_string(gate).unwrap_or_default();
            if !json.is_empty() {
                nuevas.push(format!("gate = {json}"));
            }
        }
    }
    if !declara(&texto, "skill_min") {
        let min = valor
            .get("skill_min")
            .and_then(toml::Value::as_str)
            .unwrap_or(relay_gate::arbol_fuente::SKILL_MIN);
        nuevas.push(format!("skill_min = {min:?}"));
    }
    if nuevas.is_empty() {
        return Vec::new();
    }
    let mut lineas: Vec<String> = texto.lines().map(str::to_string).collect();
    let atajo = lineas
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .unwrap_or(lineas.len());
    lineas.splice(atajo..atajo, nuevas.clone());
    let mut salida = lineas.join("\n");
    salida.push('\n');
    if std::fs::write(&ruta, salida).is_err() {
        return Vec::new();
    }
    vec!["proyecto.toml".to_string()]
}

pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return uso();
    }
    let proyecto = args
        .first()
        .filter(|a| !a.starts_with('-'))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let ruta_config = relay_gate::arbol_config::RUTA_CONFIG;
    let propio = std::fs::read_to_string(proyecto.join(ruta_config)).ok();
    let legacy = std::fs::read_to_string(proyecto.join(relay_gate::arbol_config::RUTA_LEGACY)).ok();
    if propio.is_none() {
        println!("sin config que migrar: {}", proyecto.display());
        return 0;
    }
    if let Err(e) = relay_config::proyecto::leer_estricto(&proyecto) {
        eprintln!("relay generar: {e}");
        return 1;
    }
    let valor =
        match relay_gate::arbol_config::fusionar_config(propio.as_deref(), None, legacy.as_deref())
        {
            Ok(v) => v,
            Err(motivo) => {
                eprintln!("relay generar: {motivo}");
                return 1;
            }
        };
    let mut cambios = completar_config(&proyecto, &valor);
    match relay_gate::arbol_config::escribir_vigente(&proyecto) {
        Ok(escritos) => cambios.extend(escritos),
        Err(motivo) => {
            eprintln!("relay generar: {motivo}");
            return 1;
        }
    }
    escribir_extracto_dev(&proyecto, &mut cambios);
    let detalle = if cambios.is_empty() {
        "sin cambios".to_string()
    } else {
        cambios.join(", ")
    };
    println!("OK: .agent-relay/ generado ({detalle})");
    // MAPA-PREPARAR §3: a freshly generated project gets its map
    // tools initialized at the end (no-op when every `listo` exists).
    crate::mapa::preparar_proyecto(&proyecto);
    0
}
