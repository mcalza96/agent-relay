//! The strict validation of this repo's own config, plus the tolerant
//! judged-tree reader (GATE-CONFIG-HEAD).
//!
//! The gate used to parse the head's `proyecto.toml` with the installed
//! (older) binary, whose strict `deny_unknown_fields` rejected every new
//! key — so a new key and the field that reads it could not land in one
//! commit (G-3529 `unknown field mapa`, G-3539 `unknown field consulta in
//! mapa`). Now the gate reads tolerantly and the strict check runs here,
//! with the head's own code, inside the gate's `cargo test`: a new key
//! travels with its field, and a misspelled key still fails.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;

fn ruta_propio() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.agent-relay/proyecto.toml")
}

/// Criterion: this repo's own `.agent-relay/proyecto.toml` parses with the
/// strict reader, so a new key committed together with its struct field
/// passes here (with the head's code) while the tolerant gate read accepts
/// the same tree from an older binary.
#[test]
fn el_proyecto_propio_parsea_en_estricto() {
    let ruta = ruta_propio();
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    let config = relay_config::proyecto::desde_texto(&texto, &ruta)
        .expect("own proyecto.toml parses strict");
    assert!(config.gate.is_some(), "known keys arrive intact");
    assert!(config.gate_entrega.is_some(), "known keys arrive intact");
    assert!(
        config.entrega.and_then(|e| e.mapas).is_some(),
        "[entrega.mapas] stays active in this project"
    );
}

/// ENCARGO-PIDE-MAPAS: this repo's own `[entrega.mapas]` declares the
/// `diff` command the launch prompt asks the dev to run after the last
/// change, next to the `orientar` command it already declared.
#[test]
fn el_proyecto_propio_declara_el_diff_de_mapas() {
    let ruta = ruta_propio();
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    let config =
        relay_config::proyecto::desde_texto(&texto, &ruta).expect("own proyecto.toml parses");
    let mapas = config
        .entrega
        .and_then(|e| e.mapas)
        .expect("[entrega.mapas] is declared");
    assert_eq!(
        mapas.diff.first().map(String::as_str),
        Some("mcview --diff main"),
        "[entrega.mapas] diff stays declared in this project"
    );
    assert!(
        mapas
            .orientar
            .first()
            .is_some_and(|o| o.contains("--orient")),
        "the orientation command stays declared"
    );
}

/// DUDAS-ANTES-DE-ENTREGAR: `[entrega] dudas` reads as the maximum of
/// doubts asked for; absent (or the whole table absent) and explicit
/// `0` both read as asking nothing, and a non-integer value is a clear
/// config error naming the key.
#[test]
fn dudas_ausente_o_cero_no_pide_nada_y_un_entero_se_lee() {
    let ruta = ruta_propio();
    let sin_tabla = relay_config::proyecto::desde_texto("gate = \"true\"\n", &ruta)
        .expect("sin [entrega] parsea");
    assert_eq!(sin_tabla.entrega.map_or(0, |e| e.dudas_efectivas()), 0);
    let con_cero =
        relay_config::proyecto::desde_texto("[entrega]\ndudas = 0\n", &ruta).expect("con 0");
    assert_eq!(
        con_cero
            .entrega
            .expect("[entrega] declared")
            .dudas_efectivas(),
        0
    );
    let con_tres =
        relay_config::proyecto::desde_texto("[entrega]\ndudas = 3\n", &ruta).expect("con 3");
    assert_eq!(
        con_tres
            .entrega
            .expect("[entrega] declared")
            .dudas_efectivas(),
        3
    );
    for malo in ["dudas = \"tres\"\n", "dudas = 1.5\n", "dudas = -1\n"] {
        let err = relay_config::proyecto::desde_texto(&format!("[entrega]\n{malo}"), &ruta)
            .expect_err("un valor no entero se rechaza");
        assert!(err.to_string().contains("dudas"), "{err}");
    }
}

/// DUDAS-ANTES-DE-ENTREGAR: this repo activates the key with
/// `dudas = 3`, and its `[entrega]` documentation names the key.
#[test]
fn el_proyecto_propio_activa_las_dudas_con_tres() {
    let ruta = ruta_propio();
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    let config =
        relay_config::proyecto::desde_texto(&texto, &ruta).expect("own proyecto.toml parses");
    assert_eq!(
        config
            .entrega
            .expect("[entrega] is declared")
            .dudas_efectivas(),
        3,
        "[entrega] dudas = 3 stays active in this project"
    );
    assert!(
        texto.contains("`dudas`"),
        "the [entrega] documentation names the dudas key"
    );
}

/// ENTREGA-CHEQUEO-WINDOWS: this repo's own `gate_entrega` declares the
/// guarded Windows check before clippy and not `quick`, so a delivery is
/// judged by it while the worktree pre-runs (quick phases only) are not.
#[test]
fn delivery_declares_windows_check_before_clippy_and_not_quick() {
    let ruta = ruta_propio();
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    let config =
        relay_config::proyecto::desde_texto(&texto, &ruta).expect("own proyecto.toml parses");
    let fases = config
        .gate_entrega
        .expect("own gate_entrega declared")
        .fases();
    let windows = "if scripts/gate-fases.sh windows; then cargo check --workspace --all-targets --target x86_64-pc-windows-gnu; fi";
    let pos_windows = fases
        .iter()
        .position(|(cmd, quick)| cmd == windows && !quick)
        .expect("guarded windows check declared, not quick");
    let pos_clippy = fases
        .iter()
        .position(|(cmd, _)| cmd.contains("cargo clippy"))
        .expect("clippy phase declared");
    assert!(
        pos_windows < pos_clippy,
        "windows check runs before clippy: {fases:?}"
    );
    // The full `gate` carries the same guarded command.
    let gate = relay_config::proyecto::desde_texto(&texto, &ruta)
        .expect("own proyecto.toml parses")
        .gate
        .expect("own gate declared");
    let gate_cmds: Vec<String> = match gate {
        relay_config::proyecto::StrOLista::Texto(s) => vec![s],
        relay_config::proyecto::StrOLista::Lista(v) => v,
    };
    assert!(
        gate_cmds.iter().any(|c| c == windows),
        "gate carries the same guarded windows command"
    );
}

/// ENTREGA-CHEQUEO-WINDOWS: the stale comments that said delivery never
/// runs the Windows check are gone, and this repo declares no `gate_fusion`
/// repeating a phase `gate_entrega` already carries.
#[test]
fn own_config_does_not_repeat_windows_check_via_gate_fusion() {
    let ruta = ruta_propio();
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    assert!(
        texto.contains("ENTREGA-CHEQUEO-WINDOWS"),
        "the delivery windows-check section is documented"
    );
    assert!(
        !texto.contains("The Windows check moves to the"),
        "no stale comment moves the windows check away from delivery"
    );
    assert!(
        !texto.contains("delivery (`entregar`) never runs it"),
        "no stale comment says delivery never runs the windows check"
    );
    let config =
        relay_config::proyecto::desde_texto(&texto, &ruta).expect("own proyecto.toml parses");
    let fusion: Vec<String> = match &config.gate_fusion {
        None => Vec::new(),
        Some(relay_config::proyecto::StrOLista::Texto(s)) => vec![s.clone()],
        Some(relay_config::proyecto::StrOLista::Lista(v)) => v.clone(),
    };
    assert!(
        fusion.iter().all(|c| !c.contains("gate-fases.sh windows")),
        "gate_fusion does not repeat the windows check: {fusion:?}"
    );
}

/// HECHOS-REGISTRO: this repo declares its fact/source registry, and
/// the rendered registry carries every declared owner.
#[test]
fn el_registro_de_hechos_propio_esta_declarado() {
    let ruta = ruta_propio();
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    let config =
        relay_config::proyecto::desde_texto(&texto, &ruta).expect("own proyecto.toml parses");
    assert!(!config.hechos.is_empty(), "[hechos] declared");
    assert!(!config.fuentes.is_empty(), "[fuentes] declared");
    let registro = config.registro_hechos();
    for (hecho, dueno) in &config.hechos {
        assert!(
            registro.contains(&format!("{hecho} = {dueno}")),
            "registry cites {hecho}: {registro}"
        );
    }
    for (fuente, cfg) in &config.fuentes {
        assert!(
            registro.contains(fuente) && registro.contains(&cfg.dueno),
            "registry cites {fuente}: {registro}"
        );
    }
}

/// Criterion: a misspelled key fails the strict reader — at the top level,
/// nested in a table (the G-3539 shape), and inside `[topes]`.
#[test]
fn una_clave_mal_escrita_falla_en_estricto() {
    let origen = Path::new("proyecto.toml");
    assert!(
        relay_config::proyecto::desde_texto("gata = \"true\"\n", origen).is_err(),
        "top-level typo fails strict"
    );
    assert!(
        relay_config::proyecto::desde_texto(
            "[mapa]\nconsulta = \"x\"\nconsultaa = \"y\"\n",
            origen
        )
        .is_err(),
        "nested typo fails strict"
    );
    assert!(
        relay_config::proyecto::desde_texto("[topes]\ngate_topees = 3\n", origen).is_err(),
        "[topes] typo fails strict"
    );
}

const CON_DESCONOCIDAS: &str = r#"
gate = "true"
gate_entrega = [ { cmd = "make check", quick = true, fase_nueva = 1 } ]
clave_nueva = [1, 2]

[mapa]
consulta = "owner"
timeout_s = 9

[topes]
gate_tope_s = 123
tope_nuevo = 5

[roles.po]
harness = "grok"
campo_nuevo = "x"

[[mapa.preparar]]
listo = "l"
comando = "c"
extra = "e"

[nueva_tabla]
x = 1
"#;

/// Criterion: the tolerant reader ignores unknown keys at any depth —
/// top level, nested tables, `[topes]`, role entries, an untagged phase
/// table and every element of an array of tables — and delivers every
/// known key intact.
#[test]
fn la_tolerante_ignora_desconocidas_y_entrega_conocidas() {
    let origen = Path::new("arbol.toml");
    let config = relay_config::proyecto::desde_texto_tolerante(CON_DESCONOCIDAS, origen)
        .expect("the tolerant reader ignores unknown keys");
    assert_eq!(
        config.gate,
        Some(relay_config::StrOLista::Texto("true".to_string()))
    );
    assert_eq!(
        config.gate_entrega.expect("declared").fases(),
        vec![("make check".to_string(), true)],
        "the phase table's known fields survive its unknown one"
    );
    let mapa = config.mapa.expect("[mapa] is known");
    assert_eq!(mapa.consulta.as_deref(), Some("owner"));
    assert_eq!(mapa.timeout_s, 9);
    assert_eq!(config.topes.gate_tope_s, 123.0);
    assert_eq!(
        config.roles["po"].harness.as_deref(),
        Some("grok"),
        "role entries prune nested unknowns too"
    );
    assert_eq!(mapa.preparar[0].listo, "l");
}

/// Criterion: with a new key and its field in one commit, the tolerant gate
/// read does not reject (simulated here with a key this binary does not
/// know yet, at the exact G-3539 nesting) and the strict test over the
/// head's own config passes.
#[test]
fn la_clave_nueva_no_rompe_al_gate_y_el_estricto_la_acepta_con_su_campo() {
    let origen = Path::new("head.toml");
    let config = relay_config::proyecto::desde_texto_tolerante(
        "gate = \"true\"\n[mapa]\nconsulta = \"x\"\nracha = 3\n",
        origen,
    )
    .expect("the tolerant gate read accepts the new nested key");
    let mapa = config.mapa.expect("known table");
    assert_eq!(mapa.consulta.as_deref(), Some("x"));
    assert_eq!(mapa.racha, 3);
    // The strict half: with the field in the struct, the head's own config
    // (which carries today's keys and fields together) parses strict.
    let ruta = ruta_propio();
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    relay_config::proyecto::desde_texto(&texto, &ruta)
        .expect("strict accepts the head config with its fields");
}

/// CONFIANZA-CALIBRADA: `[revisores] confianza_min` reads as the declared
/// level; without the key it stays `high` (the behaviour before the key
/// existed), and an unknown level fails the strict reader.
#[test]
fn confianza_min_absent_is_high_and_declared_reads() {
    let origen = Path::new("proyecto.toml");
    let sin_clave =
        relay_config::proyecto::desde_texto("[revisores]\nn = 2\nlentes = [\"inverso\"]\n", origen)
            .expect("config without confianza_min parses");
    let rev = sin_clave.revisores.expect("[revisores] declared");
    assert_eq!(rev.confianza_min, None, "absent key stays absent");
    assert_eq!(
        rev.confianza_min().as_str(),
        "high",
        "absent key means high"
    );

    for (declarado, esperado) in [("medium", "medium"), ("low", "low"), ("high", "high")] {
        let texto = format!("[revisores]\nconfianza_min = \"{declarado}\"\n");
        let config =
            relay_config::proyecto::desde_texto(&texto, origen).expect("declared level parses");
        let rev = config.revisores.expect("[revisores] declared");
        assert_eq!(
            rev.confianza_min.map(|c| c.as_str()),
            Some(esperado),
            "declared {declarado} reads back"
        );
        assert_eq!(rev.confianza_min().as_str(), esperado);
    }

    assert!(
        relay_config::proyecto::desde_texto("[revisores]\nconfianza_min = \"alto\"\n", origen)
            .is_err(),
        "an unknown level fails strict"
    );

    // This project declares `medium`: a unanimous medium round approves.
    let ruta = ruta_propio();
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    let propio =
        relay_config::proyecto::desde_texto(&texto, &ruta).expect("own proyecto.toml parses");
    let rev = propio.revisores.expect("own [revisores] declared");
    assert_eq!(rev.confianza_min().as_str(), "medium");
}

/// Invariance: on a config with no unknown keys, tolerant and strict deliver
/// the very same config.
#[test]
fn sin_desconocidas_la_tolerante_iguala_a_la_estricta() {
    let origen = Path::new("conocido.toml");
    let texto = "gate = \"true\"\n[mapa]\nconsulta = \"x\"\n";
    let estricta = relay_config::proyecto::desde_texto(texto, origen).expect("strict parses");
    let tolerante =
        relay_config::proyecto::desde_texto_tolerante(texto, origen).expect("tolerant parses");
    assert_eq!(estricta, tolerante);
}
