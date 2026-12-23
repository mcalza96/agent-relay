//! Launch shapes of both [`CliHarness`] instances, each with a fake binary.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_harness::cli_harness::{sesion_claude, CliHarness};
use relay_harness::lanzar_opencode::{Arranque, Lanzar};

fn claude_falso() -> CliHarness {
    CliHarness::claude("/fake/claude", "/s/adapters/claude/hook.js".into())
}

#[test]
fn lanzar_claude_lleva_el_guard_y_el_buzon_en_settings() {
    let h = claude_falso();
    let a = Arranque {
        binario: "/fake/claude",
        titulo: "dev T [P-1]",
        buzon: "PM-x",
        modelo: Some("opus"),
        ..Default::default()
    };
    let cmd = h.comando(&a).unwrap();
    assert_eq!(
        &cmd[..5],
        ["/fake/claude", "--bg", "-n", "dev T [P-1]", "--settings"]
    );
    assert_eq!(&cmd[6..], ["--autocompact", "100k", "--model", "opus"]);
    let ajustes: serde_json::Value = serde_json::from_str(&cmd[5]).unwrap();
    assert_eq!(ajustes["env"]["AGENT_RELAY_BUZON"], "PM-x");
    let gancho = &ajustes["hooks"]["PreToolUse"][0];
    assert_eq!(gancho["matcher"], "Edit|Write|MultiEdit|Bash");
    let comando = gancho["hooks"][0]["command"].as_str().unwrap();
    assert!(comando.starts_with("node --input-type=module -e "));
    assert!(comando.contains("file:///s/adapters/claude/hook.js"));
    assert!(comando.contains("g.default.guard()"));
}

#[test]
fn cada_sabor_lee_el_id_de_sesion_de_su_cli() {
    let claude = claude_falso();
    assert_eq!(
        claude.sesion_de_linea(r#"{"session_id": "s1"}"#).as_deref(),
        Some("s1")
    );
    assert_eq!(
        claude.sesion_de_linea(r#"{"sessionId": "s2"}"#).as_deref(),
        Some("s2")
    );
    let agente = |corto: &str| (corto == "ab12").then(|| "ses-full".to_string());
    assert_eq!(
        sesion_claude("run: claude logs ab12 to follow", &agente).as_deref(),
        Some("ses-full")
    );
    assert_eq!(sesion_claude("claude logs zz99", &agente), None);
    assert_eq!(claude.sesion_de_linea("ruido"), None);
}

#[test]
fn solo_grok_detecta_su_cuota_en_la_salida() {
    let claude = claude_falso();
    assert!(!claude.cuota_agotada("usage limit reached, try again at Dec 9, 2026 3:30 PM"));
    // Literal grok 2.0.21 output when the account runs out (GROK-ENSAYO).
    let grok = grok_falso();
    assert!(grok.cuota_agotada(
        r#"{"type":"error","message":"You've hit your usage limit: Premium gives you more Agent usage, plus Grok Bot, Grok, and X."}"#
    ));
    assert!(!grok.cuota_agotada("Error: network down"));
}

fn grok_falso() -> CliHarness {
    CliHarness::grok("/fake/grok", "/s/adapters/grok/hook.js".into())
}

/// A grok harness whose guard file lands in a temp dir, never in `~/.grok`.
fn grok_con_hooks(dir: &tempfile::TempDir) -> CliHarness {
    grok_falso().con_hooks_grok(dir.path().join("hooks"))
}

#[test]
fn lanzar_grok_es_headless_con_sesion_modelo_cwd_y_buzon() {
    let tmp = tempfile::tempdir().unwrap();
    let h = grok_con_hooks(&tmp);
    let a = Arranque {
        binario: "/fake/grok",
        titulo: "dev T [P-1]",
        buzon: "dev-T",
        modelo: Some("grok-4.7"),
        directorio: Some("/w/tree"),
        ..Default::default()
    };
    let cmd = h.comando(&a).unwrap();
    assert_eq!(&cmd[..2], ["env", "AGENT_RELAY_BUZON=dev-T"]);
    // grok drops hooks from the GROK_CONFIG overlay: the guard is a file hook.
    assert!(
        !cmd.iter().any(|x| x.starts_with("GROK_CONFIG=")),
        "{cmd:?}"
    );
    let archivo = tmp.path().join("hooks").join("agent-relay.json");
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&archivo).unwrap()).unwrap();
    let grupo = &config["hooks"]["PreToolUse"][0];
    assert_eq!(grupo["matcher"], "Bash|Read|Edit|Write");
    let hook = grupo["hooks"][0]["command"].as_str().unwrap();
    assert!(hook.starts_with("node --input-type=module -e "), "{hook}");
    assert!(hook.contains("file:///s/adapters/grok/hook.js"), "{hook}");
    // ESTADO-POR-HOOKS-OPENCODE: the Stop edge hands the adapter grok's pid.
    let parada = config["hooks"]["Stop"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert!(
        parada.starts_with("AGENT_RELAY_HOOK_PID=$PPID "),
        "{parada}"
    );
    assert_eq!(cmd[2], "/fake/grok");
    let pos = |flag: &str| {
        cmd.iter()
            .position(|x| x == flag)
            .unwrap_or_else(|| panic!("{flag} missing in {cmd:?}"))
    };
    let sesion = &cmd[pos("--session-id") + 1];
    assert_eq!(
        sesion.split('-').map(str::len).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12],
        "{sesion}"
    );
    assert!(
        sesion.split('-').nth(2).unwrap().starts_with('4'),
        "{sesion}"
    );
    assert_eq!(&cmd[pos("--output-format") + 1], "json");
    assert_eq!(&cmd[pos("--permission-mode") + 1], "bypassPermissions");
    assert_eq!(&cmd[pos("-m") + 1], "grok-4.7");
    assert_eq!(&cmd[pos("--cwd") + 1], "/w/tree");
    assert_eq!(
        cmd.last().unwrap(),
        "-p",
        "arrancar appends the prompt after -p"
    );
}

#[test]
fn grok_minimo_no_instala_el_guard_en_el_home() {
    // El probe de setup solo necesita que el modelo responda: su argv
    // mínimo no puede escribir el guard global en ~/.grok/hooks.
    let tmp = tempfile::tempdir().unwrap();
    let h = grok_con_hooks(&tmp);
    let hooks = tmp.path().join("hooks");
    let a = Arranque {
        binario: "/fake/grok",
        titulo: "relay setup --probar: model probe",
        buzon: "",
        modelo: Some("grok-4.7"),
        ..Default::default()
    };
    assert_eq!(
        h.comando_minimo(&a).unwrap(),
        ["/fake/grok", "-m", "grok-4.7", "-p"]
    );
    let sin_modelo = Arranque {
        binario: "/fake/grok",
        ..Default::default()
    };
    assert_eq!(h.comando_minimo(&sin_modelo).unwrap(), ["/fake/grok", "-p"]);
    assert!(
        !hooks.exists(),
        "la llamada mínima no crea el directorio de hooks"
    );
    assert_eq!(
        std::fs::read_dir(tmp.path()).unwrap().count(),
        0,
        "la llamada mínima no crea archivos"
    );
}

#[test]
fn grok_lee_su_sesion_de_la_linea_json() {
    let h = grok_falso();
    assert_eq!(
        h.sesion_de_linea(r#"{"type":"result","session_id":"0190-abc"}"#)
            .as_deref(),
        Some("0190-abc")
    );
    assert_eq!(
        h.sesion_de_linea(r#"{"sessionId":"0190-def"}"#).as_deref(),
        Some("0190-def")
    );
    assert_eq!(h.sesion_de_linea("ruido"), None);
}

#[test]
fn grok_toma_su_sesion_del_comando() {
    let h = grok_falso();
    let cmd: Vec<String> = ["env", "grok", "--session-id", "0190-x", "-p"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    assert_eq!(h.sesion_del_comando(&cmd).as_deref(), Some("0190-x"));
    assert_eq!(h.sesion_del_comando(&cmd[..2]), None);
}

#[test]
fn el_guard_de_grok_se_reescribe_solo_si_cambia() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hooks");
    let archivo = dir.join("agent-relay.json");
    relay_harness::cli_harness::instalar_guard_grok(&dir, "node uno").unwrap();
    let primero = std::fs::metadata(&archivo).unwrap().modified().unwrap();
    relay_harness::cli_harness::instalar_guard_grok(&dir, "node uno").unwrap();
    assert_eq!(
        std::fs::metadata(&archivo).unwrap().modified().unwrap(),
        primero
    );
    relay_harness::cli_harness::instalar_guard_grok(&dir, "node dos").unwrap();
    assert!(std::fs::read_to_string(&archivo)
        .unwrap()
        .contains("node dos"));
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "sin temporales"
    );
}

// ESTADO-POR-HOOKS: the claude dev settings also carry the state events,
// each running the adapter's `reporte` with the claude pid from `$PPID`.
#[test]
fn lanzar_claude_lleva_los_hooks_de_estado() {
    let h = claude_falso();
    let a = Arranque {
        binario: "/fake/claude",
        titulo: "dev T [P-1]",
        buzon: "PM-x",
        ..Default::default()
    };
    let cmd = h.comando(&a).unwrap();
    let ajustes: serde_json::Value = serde_json::from_str(&cmd[5]).unwrap();
    for evento in [
        "SessionStart",
        "UserPromptSubmit",
        "Stop",
        "StopFailure",
        "SessionEnd",
    ] {
        let comando = ajustes["hooks"][evento][0]["hooks"][0]["command"]
            .as_str()
            .unwrap_or_else(|| panic!("{evento} has no hook: {ajustes}"));
        assert!(
            comando.starts_with("AGENT_RELAY_HOOK_PID=$PPID node "),
            "{comando}"
        );
        assert!(
            comando.contains("file:///s/adapters/claude/hook.js"),
            "{comando}"
        );
        assert!(comando.contains("g.default.reporte()"), "{comando}");
    }
}

/// The launcher the engine builds resolves the short id `claude --bg` prints
/// through `claude agents --json`.
// The double is a `#!/bin/sh` script (WIN-CI-BLOQUEANTE).
#[cfg(unix)]
#[test]
fn the_claude_launcher_resolves_the_short_id_through_the_agent_list() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("claude");
    std::fs::write(
        &bin,
        "#!/bin/sh\n[ \"$*\" = \"agents --json\" ] || exit 1\n\
         echo '[{\"pid\":1},{\"id\":\"ab12\",\"sessionId\":\"ses-full\"}]'\n",
    )
    .unwrap();
    relay_core::fs::make_executable(&bin).unwrap();
    let claude = relay_harness::fabrica::lanzar_con(
        "claude",
        &bin.to_string_lossy(),
        std::path::Path::new("/s"),
    );
    assert_eq!(
        claude.sesion_de_linea("claude logs ab12").as_deref(),
        Some("ses-full")
    );
    assert_eq!(claude.sesion_de_linea("claude logs zz99"), None);
}

/// An API 5xx or the daemon down is the service failing, not the dev: the
/// attempt is not spent.
#[test]
fn claude_reads_an_api_5xx_and_its_daemon_down_as_the_service() {
    use relay_core::evento::CausaCaida;
    use relay_harness::arrancar::SinSesion;
    let claude = relay_harness::fabrica::lanzar_con("claude", "claude", std::path::Path::new("/s"));
    let causa = |salida: &str| {
        claude.causa(&SinSesion {
            salida: salida.to_string(),
            codigo: Some(1),
            agotado: false,
            sesion: None,
        })
    };
    assert_eq!(
        causa("API Error: 529 overloaded"),
        CausaCaida::ServicioCaido
    );
    assert_eq!(
        causa("the daemon is not running"),
        CausaCaida::ServicioCaido
    );
    assert_eq!(causa("panic: no such file"), CausaCaida::ProcesoTerminado);
}
