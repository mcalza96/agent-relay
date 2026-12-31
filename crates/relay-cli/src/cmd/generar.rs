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
    eprintln!("uso: relay generar [proyecto] [--podar-base]");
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

/// Writes `texto` at `ruta` only when it differs, announcing `nombre`.
fn escribir_si_cambia(ruta: &Path, texto: &str, nombre: &str, cambios: &mut Vec<String>) {
    if std::fs::read_to_string(ruta).ok().as_deref() == Some(texto) {
        return;
    }
    match std::fs::write(ruta, texto) {
        Ok(()) => cambios.push(nombre.to_string()),
        Err(e) => eprintln!("relay generar: no se escribe {}: {e}", ruta.display()),
    }
}

/// Writes the generated command docs in the skill root
/// (SKILL-COMANDOS-GENERADOS): `references/commands.md` complete and the
/// daily block between marks in `SKILL.md`, both from the one command
/// table the binary itself is built from. A missing marker leaves a note,
/// never a failed `generar`.
fn sincronizar_comandos(skill: &Path, cambios: &mut Vec<String>) {
    escribir_si_cambia(
        &skill.join("references/commands.md"),
        &relay_dist::comandos::referencia(),
        "references/commands.md",
        cambios,
    );
    let ruta = skill.join("SKILL.md");
    let texto = match std::fs::read_to_string(&ruta) {
        Ok(texto) => texto,
        Err(e) => {
            eprintln!("relay generar: no se lee {}: {e}", ruta.display());
            return;
        }
    };
    match relay_dist::comandos::con_bloque_diario(&texto) {
        Ok(nuevo) => escribir_si_cambia(&ruta, &nuevo, "SKILL.md", cambios),
        Err(motivo) => eprintln!("relay generar: {motivo}"),
    }
}

/// The command docs belong to the skill repo, not to each generated
/// project: only a `generar` run on the skill root itself rewrites them.
fn escribir_comandos_skill(proyecto: &Path, cambios: &mut Vec<String>) {
    let Some(skill) = skill() else {
        return;
    };
    fn canonica(ruta: &Path) -> PathBuf {
        relay_core::fs::canonical(ruta).unwrap_or_else(|_| ruta.to_path_buf())
    }
    if canonica(proyecto) != canonica(&skill) {
        return;
    }
    sincronizar_comandos(&skill, cambios);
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
pub(crate) fn toml_texto(valor: &str) -> String {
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

/// `texto` with the generated block (markers included) removed; a
/// text without both markers comes back unchanged.
fn retirar_bloque_primitivas(texto: &str) -> String {
    let lineas: Vec<&str> = texto.lines().collect();
    let Some(ini) = lineas.iter().position(|l| l.trim() == MARCA_INI) else {
        return texto.to_string();
    };
    let Some(fin_rel) = lineas[ini..].iter().position(|l| l.trim() == MARCA_FIN) else {
        return texto.to_string();
    };
    let fin = ini + fin_rel;
    let mut salida: Vec<String> = lineas[..ini].iter().map(|l| l.to_string()).collect();
    salida.extend(lineas[fin + 1..].iter().map(|l| l.to_string()));
    let mut texto = salida.join("\n");
    texto.push('\n');
    texto
}

fn escribir_mcview(ruta: &Path, texto: &str, nuevo: &str, cambios: &mut Vec<String>) {
    if nuevo == texto {
        return;
    }
    match std::fs::write(ruta, nuevo) {
        Ok(()) => cambios.push("mcview.toml".to_string()),
        Err(e) => eprintln!("relay generar: no se escribe {}: {e}", ruta.display()),
    }
}

/// HECHOS-REGISTRO §2: derives the mcview primitives from `[fuentes]`
/// (one definition) and, with `podar`, prunes the committed deviation
/// baseline to what still exists — the list only shrinks. Fail-open: a missing
/// `mcview.toml`, a missing mcview or a failed run leaves the tree as
/// it was and never fails `generar`.
fn sincronizar_primitivas(proyecto: &Path, podar: bool, cambios: &mut Vec<String>) {
    let Ok(cfg) = relay_config::proyecto::leer(proyecto) else {
        return;
    };
    let ruta = proyecto.join("mcview.toml");
    if cfg.fuentes.is_empty() {
        if let Ok(texto) = std::fs::read_to_string(&ruta) {
            let nuevo = retirar_bloque_primitivas(&texto);
            escribir_mcview(&ruta, &texto, &nuevo, cambios);
        }
        return;
    }
    let Ok(texto) = std::fs::read_to_string(&ruta) else {
        return;
    };
    let nuevo = con_bloque_primitivas(&texto, &bloque_primitivas_toml(&cfg));
    escribir_mcview(&ruta, &texto, &nuevo, cambios);
    sincronizar_base(proyecto, podar, cambios);
}

/// Creates `.agent-relay/primitivas-base.txt` the first time, and prunes
/// it only with `podar` (`relay generar --podar-base`), from a live
/// `mcview --primitives --json` run: intersection with what exists,
/// never growth. Skipped silently without mcview.
///
/// BASE-SIN-PODA-EN-PR (owner 2026-12-21): a plain `generar` leaves an
/// existing baseline alone. Every PR that ran `generar` pruned its own
/// lines of the sorted list, so two PRs pruning neighbouring lines
/// collided on merge (NOMBRE-2-ENV #2282, 2026-12-21). A stale line is
/// inert: delivery reports only deviations the baseline lacks.
fn sincronizar_base(proyecto: &Path, podar: bool, cambios: &mut Vec<String>) {
    let existe = proyecto
        .join(relay_engine_lanzador::mapa::BASE_PRIMITIVAS)
        .is_file();
    if existe && !podar {
        return;
    }
    let corrida = relay_engine_lanzador::mapa::primitivas_de_entrega_con(
        "mcview",
        &proyecto.to_string_lossy(),
        "primitivas-base.txt.inexistente",
        std::time::Duration::from_secs(15),
    );
    if corrida.motivo.is_some() {
        return;
    }
    let ruta = proyecto.join(".agent-relay").join(
        relay_engine_lanzador::mapa::BASE_PRIMITIVAS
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
            relay_engine_lanzador::mapa::podar_base(&previas, &corrida.nuevos)
        }
        Err(_) => relay_engine_lanzador::mapa::lineas_base(&corrida.nuevos),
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
    let propio = match std::fs::read_to_string(proyecto.join(ruta_config)) {
        Ok(texto) => Some(texto),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("sin config que migrar: {}", proyecto.display());
            return 0;
        }
        Err(e) => {
            eprintln!(
                "relay generar: cannot read {} ({e})",
                proyecto.join(ruta_config).display()
            );
            return 1;
        }
    };
    if let Err(e) = relay_config::proyecto::leer_estricto(&proyecto) {
        eprintln!("relay generar: {e}");
        return 1;
    }
    let valor = match relay_gate::arbol_config::fusionar_config(propio.as_deref(), None) {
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
    escribir_comandos_skill(&proyecto, &mut cambios);
    let podar = args.iter().any(|a| a == "--podar-base");
    sincronizar_primitivas(&proyecto, podar, &mut cambios);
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

    /// BASE-SIN-PODA-EN-PR: a plain `generar` never rewrites an existing
    /// baseline (no mcview run, no change listed), so PRs stop colliding
    /// on it; only `--podar-base` prunes.
    #[test]
    fn plain_generar_leaves_an_existing_baseline_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ruta = dir
            .path()
            .join(relay_engine_lanzador::mapa::BASE_PRIMITIVAS);
        std::fs::create_dir_all(ruta.parent().expect("parent")).expect("dir");
        let antes = "zeta|a.rs|f|x\nalfa|b.rs|g|y\n";
        std::fs::write(&ruta, antes).expect("baseline");
        let mut cambios = Vec::new();
        sincronizar_base(dir.path(), false, &mut cambios);
        assert_eq!(std::fs::read_to_string(&ruta).expect("read"), antes);
        assert!(cambios.is_empty(), "{cambios:?}");
    }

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

    /// Con `[fuentes]` vacío, `sincronizar_primitivas` retira el
    /// bloque generado entre marcas y conserva el resto de
    /// `mcview.toml`.
    #[test]
    fn con_fuentes_vacias_el_bloque_generado_se_retira() -> Result<(), Box<dyn std::error::Error>> {
        let d = tempfile::tempdir()?;
        let carpeta = d.path().join(".agent-relay");
        std::fs::create_dir_all(&carpeta)?;
        std::fs::write(carpeta.join("proyecto.toml"), "[fuentes]\n")?;
        let ruta = d.path().join("mcview.toml");
        let texto = format!(
            "antes\n\n{MARCA_INI}\n\n[primitives.inventada]\n\
             canonical = \"caja_inventada::lector\"\nraw = [\"m\"]\n{MARCA_FIN}\n\n[[locks]]\nname = \"x\"\n"
        );
        std::fs::write(&ruta, &texto)?;
        let mut cambios = Vec::new();
        sincronizar_primitivas(d.path(), false, &mut cambios);
        let salida = std::fs::read_to_string(&ruta)?;
        assert!(!salida.contains(MARCA_INI), "sin marca inicial: {salida}");
        assert!(!salida.contains(MARCA_FIN), "sin marca final: {salida}");
        assert!(
            !salida.contains("primitives.inventada"),
            "el bloque generado ya no está: {salida}"
        );
        assert!(
            salida.contains("antes") && salida.contains("[[locks]]"),
            "el resto del archivo queda: {salida}"
        );
        assert_eq!(
            cambios,
            ["mcview.toml"],
            "el retiro se anuncia: {cambios:?}"
        );
        Ok(())
    }

    /// SKILL-COMANDOS-GENERADOS: `generar` on the skill root writes
    /// `references/commands.md` complete and replaces only the daily
    /// block between marks in `SKILL.md`; a second run changes nothing.
    #[test]
    fn generar_sincroniza_comandos_en_la_skill() -> Result<(), Box<dyn std::error::Error>> {
        let d = tempfile::tempdir()?;
        std::fs::create_dir_all(d.path().join("references"))?;
        let ruta = d.path().join("SKILL.md");
        std::fs::write(
            &ruta,
            format!(
                "## Comandos de `relay`\n\n{}\nrelay viejo\n{}\n\nfin\n",
                relay_dist::comandos::MARCA_INI,
                relay_dist::comandos::MARCA_FIN
            ),
        )?;
        let mut cambios = Vec::new();
        sincronizar_comandos(d.path(), &mut cambios);
        assert_eq!(
            cambios,
            ["references/commands.md", "SKILL.md"],
            "{cambios:?}"
        );
        let referencia = std::fs::read_to_string(d.path().join("references/commands.md"))?;
        assert_eq!(referencia, relay_dist::comandos::referencia());
        assert!(referencia.contains("## Internos"), "{referencia}");
        let skill = std::fs::read_to_string(&ruta)?;
        assert!(skill.contains("- `relay panel`"), "{skill}");
        assert!(!skill.contains("- `relay motor`"), "{skill}");
        assert!(skill.ends_with("fin\n"), "{skill}");
        let mut cambios = Vec::new();
        sincronizar_comandos(d.path(), &mut cambios);
        assert!(cambios.is_empty(), "idempotente: {cambios:?}");
        Ok(())
    }
}
