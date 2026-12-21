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

/// Start marker of the generated mcview primitives block
/// (HECHOS-REGISTRO): everything between the markers is derived from
/// `[fuentes]` and rewritten by `relay generar`; hand edits there are
/// lost on the next run, by design (one definition, in `proyecto.toml`).
const MARCA_INI: &str = "# >>> generado por `relay generar` desde [fuentes] \
    de .agent-relay/proyecto.toml (HECHOS-REGISTRO); no editar entre marcas.";
const MARCA_FIN: &str = "# <<< generado desde [fuentes] (HECHOS-REGISTRO)";

/// A TOML basic string for `valor` (quotes and backslashes escaped).
fn toml_texto(valor: &str) -> String {
    let mut salida = String::from("\"");
    for c in valor.chars() {
        match c {
            '"' => salida.push_str("\\\""),
            '\\' => salida.push_str("\\\\"),
            c if c.is_control() => salida.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => salida.push(c),
        }
    }
    salida.push('"');
    salida
}

/// The `[primitives]` block derived from `[fuentes]`: one mcview
/// primitive per source, `canonical` its owner module, `raw` its
/// markers. Same shape as the hand-declared `primitives.git_cli`.
fn bloque_primitivas_toml(cfg: &relay_config::ProyectoConfig) -> String {
    let mut salida = String::from(MARCA_INI);
    salida.push('\n');
    for (nombre, fuente) in &cfg.fuentes {
        let marcas: Vec<String> = fuente.marcas.iter().map(|m| toml_texto(m)).collect();
        salida.push_str(&format!(
            "\n[primitives.{nombre}]\ncanonical = {}\nraw = [{}]\n",
            toml_texto(&fuente.dueno),
            marcas.join(", ")
        ));
    }
    salida.push_str(MARCA_FIN);
    salida.push('\n');
    salida
}

/// `texto` with the generated block replaced between its markers, or
/// inserted before the `[[locks]]` table (mcview reads `[primitives]`
/// only ahead of the locks), or appended when neither exists.
fn con_bloque_primitivas(texto: &str, bloque: &str) -> String {
    let lineas: Vec<&str> = texto.lines().collect();
    if let Some(ini) = lineas.iter().position(|l| l.trim() == MARCA_INI) {
        if let Some(fin) = lineas[ini..].iter().position(|l| l.trim() == MARCA_FIN) {
            let fin = ini + fin;
            let mut salida: Vec<String> = lineas[..ini].iter().map(|l| l.to_string()).collect();
            salida.push(bloque.trim_end().to_string());
            salida.extend(lineas[fin + 1..].iter().map(|l| l.to_string()));
            let mut texto = salida.join("\n");
            texto.push('\n');
            return texto;
        }
    }
    let atajo = lineas
        .iter()
        .position(|l| {
            let t = l.trim_start();
            t.starts_with("[[locks]]") || t.starts_with("# Locks on the delivery flow")
        })
        .unwrap_or(lineas.len());
    let mut salida: Vec<String> = lineas[..atajo].iter().map(|l| l.to_string()).collect();
    if salida.last().is_some_and(|l| !l.trim().is_empty()) {
        salida.push(String::new());
    }
    salida.push(bloque.trim_end().to_string());
    salida.extend(lineas[atajo..].iter().map(|l| l.to_string()));
    let mut texto = salida.join("\n");
    texto.push('\n');
    texto
}

/// HECHOS-REGISTRO §2: derives the mcview primitives from `[fuentes]`
/// (one definition) and prunes the committed deviation baseline to
/// what still exists — the list only shrinks. Fail-open: a missing
/// `mcview.toml`, a missing mcview or a failed run leaves the tree as
/// it was and never fails `generar`.
fn sincronizar_primitivas(proyecto: &Path, cambios: &mut Vec<String>) {
    let Ok(cfg) = relay_config::proyecto::leer(proyecto) else {
        return;
    };
    if cfg.fuentes.is_empty() {
        return;
    }
    let ruta = proyecto.join("mcview.toml");
    let Ok(texto) = std::fs::read_to_string(&ruta) else {
        return;
    };
    let nuevo = con_bloque_primitivas(&texto, &bloque_primitivas_toml(&cfg));
    if nuevo != texto {
        match std::fs::write(&ruta, &nuevo) {
            Ok(()) => cambios.push("mcview.toml".to_string()),
            Err(e) => eprintln!("relay generar: no se escribe {}: {e}", ruta.display()),
        }
    }
    sincronizar_base(proyecto, cambios);
}

/// Prunes (or, first time, creates) `.agent-relay/primitivas-base.txt`
/// from a live `mcview --primitives --json` run: intersection with
/// what exists, never growth. Skipped silently without mcview.
fn sincronizar_base(proyecto: &Path, cambios: &mut Vec<String>) {
    let corrida = relay_engine::mapa::primitivas_de_entrega_con(
        "mcview",
        &proyecto.to_string_lossy(),
        "primitivas-base.txt.inexistente",
        std::time::Duration::from_secs(15),
    );
    if corrida.motivo.is_some() {
        return;
    }
    let ruta = proyecto.join(".agent-relay").join(
        relay_engine::mapa::BASE_PRIMITIVAS
            .rsplit('/')
            .next()
            .unwrap_or("primitivas-base.txt"),
    );
    let lineas: Vec<String> = match std::fs::read_to_string(&ruta) {
        Ok(actual) => {
            let previas: Vec<String> = actual
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            relay_engine::mapa::podar_base(&previas, &corrida.nuevos)
        }
        Err(_) => relay_engine::mapa::lineas_base(&corrida.nuevos),
    };
    let contenido = if lineas.is_empty() {
        String::new()
    } else {
        format!("{}\n", lineas.join("\n"))
    };
    if std::fs::read_to_string(&ruta).ok().as_deref() == Some(contenido.as_str()) {
        return;
    }
    match std::fs::write(&ruta, contenido) {
        Ok(()) => cambios.push("primitivas-base.txt".to_string()),
        Err(e) => eprintln!("relay generar: no se escribe {}: {e}", ruta.display()),
    }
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
    sincronizar_primitivas(&proyecto, &mut cambios);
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

#[cfg(test)]
mod pruebas {
    use super::*;

    /// HECHOS-REGISTRO: the generated block derives from `[fuentes]`
    /// (one definition), escapes markers as TOML strings, sits before
    /// the locks and replaces itself on a second run.
    #[test]
    fn el_bloque_de_primitivas_sale_de_fuentes_y_se_reemplaza() {
        let cfg = relay_config::proyecto::desde_texto(
            "[fuentes]\nfuente_x = { dueno = \"mod_x\", marcas = [\"\\\"marca\\\"\", \"otra\"] }\n",
            Path::new("proyecto.toml"),
        )
        .unwrap_or_default();
        let bloque = bloque_primitivas_toml(&cfg);
        assert!(bloque.contains("[primitives.fuente_x]"), "{bloque}");
        assert!(bloque.contains("canonical = \"mod_x\""), "{bloque}");
        assert!(bloque.contains("\"\\\"marca\\\"\""), "{bloque}");
        let base = "[primitives.git_cli]\ncanonical = \"a::b\"\nraw = []\n\n\
                    [[locks]]\nname = \"x\"\n";
        let una = con_bloque_primitivas(base, &bloque);
        assert!(
            una.find("[primitives.fuente_x]").unwrap_or(usize::MAX)
                < una.find("[[locks]]").unwrap_or(usize::MAX),
            "el bloque va antes de los locks: {una}"
        );
        assert_eq!(
            con_bloque_primitivas(&una, &bloque),
            una,
            "idempotente: {una}"
        );
    }
}
