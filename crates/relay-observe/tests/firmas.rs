//! `signatures` parity (RUST-84B): the Rust matches the captured Python.
//!
//! The `parity_*` snapshots pin the Python output over
//! `fixtures/firmas.json` (captured from `scripts/core/signatures.py`
//! before bridging it); the unit tests port
//! `scripts/tests/unit/observe/test_firmas.py` detector by detector
//! (the two `HookMetricasTest` methods stay in Python: they cover
//! `session_archive`, which is not ported here).
#![forbid(unsafe_code)]

use relay_observe::firmas::{
    bloqueo_guard, bloqueo_no_parsean, bloqueo_primera_vez, compactacion, error_herramienta,
    error_turno, linea_bloqueo, normalizar_clave_bloqueo, normalizar_comando, repeticion, Firma,
    REGLAS_GUARD,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn ev(comando: &str, salida: &str, exit: Option<i64>) -> Value {
    json!({"comando": comando, "salida": salida, "exit": exit,
           "herramienta": "bash", "error": ""})
}

fn tool_ev(nombre: &str, comando: &str, salida: &str, exit: Option<i64>, error: &str) -> Value {
    json!({"comando": comando, "salida": salida, "exit": exit,
           "herramienta": nombre, "error": error})
}

const CMD: &str = "python3 scripts/dev_worktree.py entregar --pedido X --commit abc";

const LOG: &str = "2026-11-18T10:00:00 ses_a \"sleep 30; cat out\" sleep-umbral detalle\n\
                   2026-11-18T10:01:00 ses_a \"sleep 60\" sleep-umbral detalle\n\
                   2026-11-18T10:02:00 ses_b \"sleep 30; cat out\" sleep-umbral detalle\n\
                   2026-11-18T10:03:00 ses_a \"sleep 30 &\" segundo-plano detalle\n";

const LINEA_VIEJA: &str = "2026-11-18T15:36:36.665Z ses_e10b44900ffe0ksUSybTH9Z5OZ \"python3 -c \" \
                           import sys, unittest from unittest import mock sys.path.insert(0, 'scripts') \
                           sys.path.insert(0, 'scri\" segundo-plano";

const LINEA_ESCAPADA: &str =
    "2026-11-19T01:00:00Z ses_nueva \"python3 -c 'print(\\\"hola\\\")'\" sleep-umbral detalle";

// --- Repeticion (ports test_firmas.py::RepeticionTest) ---

/// Ports `test_positivo_misma_accion_y_observacion_x3`.
#[test]
fn repeticion_misma_accion_y_observacion_x3() {
    let eventos = vec![
        ev(
            "pytest /tmp/x/.scrum-worktrees/costos/T1--a/cotizacionTab.py",
            "FAILED",
            Some(1),
        ),
        ev(
            "pytest /tmp/x/.scrum-worktrees/costos/T1--a/cotizacionTab.py",
            "FAILED",
            Some(1),
        ),
        ev(
            "pytest /tmp/x/.scrum-worktrees/costos/T1--a/cotizacionTab.py",
            "FAILED",
            Some(1),
        ),
    ];
    let out = repeticion(&eventos, 3);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].clase, "repeticion");
    assert_eq!(out[0].n, 3);
    assert_eq!(out[0].clave, "pytest <wt> obs:8d33f306");
    assert!(!out[0].clave.contains("T1--a"));
}

/// Ports `test_negativo_bajo_umbral`.
#[test]
fn repeticion_bajo_umbral() {
    let eventos = vec![
        ev("pytest a.py", "FAILED", Some(1)),
        ev("pytest a.py", "FAILED", Some(1)),
    ];
    assert_eq!(repeticion(&eventos, 3), vec![]);
}

/// Ports `test_negativo_misma_accion_distinta_observacion`.
#[test]
fn repeticion_misma_accion_distinta_observacion() {
    let eventos: Vec<Value> = (0..3)
        .map(|i| ev("pytest a.py", &format!("FAILED {i}"), Some(1)))
        .collect();
    assert_eq!(repeticion(&eventos, 3), vec![]);
}

// --- Espera fuera de repeticion (ports EsperaFueraDeRepeticionTest) ---

/// Ports `test_sondeo_no_da_firma_aunque_repita`.
#[test]
fn repeticion_sondeo_no_da_firma() {
    for cmd in ["true", "echo listo", "ps -p 123", "sleep 45"] {
        let eventos = vec![ev(cmd, "x", Some(0)); 4];
        assert_eq!(repeticion(&eventos, 3), vec![], "{cmd}");
    }
}

/// Ports `test_comando_real_sigue_dando_firma`.
#[test]
fn repeticion_comando_real_sigue_dando_firma() {
    let eventos = vec![ev("pytest a.py", "FAILED", Some(1)); 3];
    let out = repeticion(&eventos, 3);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].n, 3);
}

// --- ErrorHerramienta (ports test_firmas.py::ErrorHerramientaTest) ---

/// Ports `test_positivo_uso_absorbe_uso_cli`.
#[test]
fn error_herramienta_uso_absorbe_uso_cli() {
    let eventos = vec![tool_ev(
        "shell",
        CMD,
        "error: unrecognized arguments: --pedido",
        Some(2),
        "",
    )];
    let out = error_herramienta(&eventos);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].clase, "error_herramienta");
    assert_eq!(out[0].clave, "dev_worktree.py entregar:uso");
    assert_eq!(out[0].n, 1);
}

/// Ports `test_positivo_edit_oldstring`.
#[test]
fn error_herramienta_edit_oldstring() {
    let eventos = vec![tool_ev(
        "edit",
        "edit {...}",
        "",
        None,
        "Could not find oldString in /tmp/x.py",
    )];
    let out = error_herramienta(&eventos);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].clave, "edit:oldString");
}

/// Ports `test_negativo_exit_no_cero_sin_error_ni_uso`.
#[test]
fn error_herramienta_exit_no_cero_sin_error_ni_uso() {
    let eventos = vec![tool_ev("shell", "pytest a.py", "1 failed", Some(1), "")];
    assert_eq!(error_herramienta(&eventos), vec![]);
}

/// Ports `test_negativo_exit_cero`.
#[test]
fn error_herramienta_exit_cero() {
    let eventos = vec![tool_ev(
        "shell",
        CMD,
        "usage: dev_worktree.py ...",
        Some(0),
        "",
    )];
    assert_eq!(error_herramienta(&eventos), vec![]);
}

/// Ports `test_positivo_bloqueo_shell_da_tipo_bloqueo`.
#[test]
fn error_herramienta_bloqueo_shell() {
    let eventos = vec![tool_ev(
        "shell",
        "sleep 45",
        "",
        None,
        "bloqueado: sleep-umbral (sleep 45 > 5)",
    )];
    let out = error_herramienta(&eventos);
    assert_eq!(out[0].clave, "sleep 45:bloqueo-sleep-umbral");
}

// --- ErrorTurno (ports test_firmas.py::ErrorTurnoTest) ---

/// Ports `test_positivo_cuota_agrupa_por_tipo`.
#[test]
fn error_turno_cuota_agrupa_por_tipo() {
    let errores = vec![
        json!("provider.go-limit"),
        json!("provider.go-limit"),
        json!("aborted"),
    ];
    let out = error_turno(&errores);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].clave, "aborted");
    assert_eq!(out[0].n, 1);
    assert_eq!(out[1].clave, "provider.go-limit");
    assert_eq!(out[1].n, 2);
    assert!(out
        .iter()
        .all(|f| f.clase == "error_turno" && f.evidencia.is_empty()));
}

/// Ports `test_negativo_sin_errores` (empty and missing stay empty).
#[test]
fn error_turno_sin_errores() {
    assert_eq!(error_turno(&[]), vec![]);
}

// --- BloqueoGuard (ports test_firmas.py::BloqueoGuardTest) ---

fn bloqueos(texto: &str) -> Value {
    Value::String(texto.to_string())
}

/// Ports `test_positivo_lineas_de_la_sesion_sin_segundo_plano`.
#[test]
fn bloqueo_guard_lineas_de_la_sesion() {
    let out = bloqueo_guard(&bloqueos(LOG), Some("ses_a"));
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].clase, "bloqueo_guard");
    assert_eq!(out[0].clave, "sleep-umbral");
    assert_eq!(out[0].n, 2);
    assert_eq!(out[0].evidencia, vec!["sleep 30; cat out", "sleep 60"]);
}

/// Ports `test_negativo_otra_sesion`.
#[test]
fn bloqueo_guard_otra_sesion() {
    assert_eq!(bloqueo_guard(&bloqueos(LOG), Some("ses_z")), vec![]);
}

/// Ports `test_negativo_solo_segundo_plano`.
#[test]
fn bloqueo_guard_solo_segundo_plano() {
    let log = bloqueos("2026-11-18T10:03:00 ses_a \"sleep 30 &\" segundo-plano detalle\n");
    assert_eq!(bloqueo_guard(&log, Some("ses_a")), vec![]);
}

/// Ports `test_negativo_regla_segundo_plano_sin_ampersand`.
#[test]
fn bloqueo_guard_segundo_plano_sin_ampersand() {
    let log = bloqueos(
        "2026-11-18T18:57:45.979Z ses_a \"cd /Users/mcalzadilla/.scrum-worktrees/agent-relay/\
         DREAM-F2--PM-calidad--20261118155414-44110 && python3 -m unittest dis\" segundo-plano\n",
    );
    assert_eq!(bloqueo_guard(&log, Some("ses_a")), vec![]);
}

// --- ClaveRegla (ports test_firmas.py::ClaveReglaTest) ---

/// Ports `test_candado_misma_regla_comandos_distintos_una_firma`.
#[test]
fn bloqueo_guard_misma_regla_una_firma() {
    let log = bloqueos(
        "2026-11-18T10:00:00 ses_a \"sleep 30; cat out\" sleep-umbral d\n\
         2026-11-18T10:01:00 ses_a \"sleep 60\" sleep-umbral d\n",
    );
    let out = bloqueo_guard(&log, Some("ses_a"));
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].clave, "sleep-umbral");
    assert_eq!(out[0].n, 2);
    assert_eq!(out[0].evidencia, vec!["sleep 30; cat out", "sleep 60"]);
}

/// Ports `test_candado_regla_fuera_de_catalogo_no_agrega`.
#[test]
fn bloqueo_guard_regla_fuera_de_catalogo() {
    let log = bloqueos(
        "2026-11-18T10:00:00 ses_a \"import os\" import d\n\
         2026-11-18T10:01:00 ses_a \"import python3 -c pass\" import d\n",
    );
    assert_eq!(bloqueo_guard(&log, Some("ses_a")), vec![]);
    assert_eq!(bloqueo_no_parsean(&log, Some("ses_a")), 2);
}

// --- CatalogoReglas (ports test_firmas.py::CatalogoReglasTest) ---

/// Ports `test_candado_linea_vieja_no_genera_import`.
#[test]
fn bloqueo_guard_linea_vieja_no_genera_import() {
    let sid = "ses_e10b44900ffe0ksUSybTH9Z5OZ";
    assert_eq!(bloqueo_guard(&bloqueos(LINEA_VIEJA), Some(sid)), vec![]);
    assert_eq!(bloqueo_no_parsean(&bloqueos(LINEA_VIEJA), Some(sid)), 1);
}

/// Ports `test_candado_linea_escapada_actual_parsea_pero_una_sola_no_da_firma`.
#[test]
fn bloqueo_guard_linea_escapada_parsea() {
    let (sid, cmd, regla) = linea_bloqueo(LINEA_ESCAPADA).expect("escaped line parses");
    assert_eq!(sid, "ses_nueva");
    assert_eq!(regla, "sleep-umbral");
    assert_eq!(cmd, "python3 -c 'print(\"hola\")'");
    assert_eq!(
        bloqueo_guard(&bloqueos(LINEA_ESCAPADA), Some("ses_nueva")),
        vec![]
    );
    assert_eq!(
        bloqueo_primera_vez(&bloqueos(LINEA_ESCAPADA), Some("ses_nueva")),
        1
    );
    let doble = format!(
        "{LINEA_ESCAPADA}\n{}",
        LINEA_ESCAPADA.replace("01:00:00", "01:01:00")
    );
    let out = bloqueo_guard(&bloqueos(&doble), Some("ses_nueva"));
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].n, 2);
}

/// Ports `test_candado_regla_fuera_de_catalogo_no_genera_firma`.
#[test]
fn bloqueo_guard_regla_inventada() {
    let log = bloqueos("2026-11-19T01:00:00Z ses_a \"hace algo\" regla-inventada d\n");
    assert_eq!(bloqueo_guard(&log, Some("ses_a")), vec![]);
    assert_eq!(bloqueo_no_parsean(&log, Some("ses_a")), 1);
}

// --- BloqueoPrimeraVez (ports test_firmas.py::BloqueoPrimeraVezTest) ---

/// Ports `test_una_sola_linea_no_da_firma_pero_cuenta_primera_vez`.
#[test]
fn bloqueo_primera_vez_una_linea() {
    let log = bloqueos("2026-11-18T10:00:00 ses_a \"sleep 30\" sleep-umbral d\n");
    assert_eq!(bloqueo_guard(&log, Some("ses_a")), vec![]);
    assert_eq!(bloqueo_primera_vez(&log, Some("ses_a")), 1);
}

/// Ports `test_dos_lineas_dan_firma_y_no_primera_vez`.
#[test]
fn bloqueo_primera_vez_dos_lineas() {
    let log = bloqueos(
        "2026-11-18T10:00:00 ses_a \"sleep 30\" sleep-umbral d\n\
         2026-11-18T10:01:00 ses_a \"sleep 60\" sleep-umbral d\n",
    );
    let out = bloqueo_guard(&log, Some("ses_a"));
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].n, 2);
    assert_eq!(bloqueo_primera_vez(&log, Some("ses_a")), 0);
}

/// Ports `test_sin_lineas_ni_firma_ni_primera_vez`.
#[test]
fn bloqueo_primera_vez_sin_lineas() {
    assert_eq!(bloqueo_primera_vez(&bloqueos(""), Some("ses_a")), 0);
}

// --- Compactacion (ports test_firmas.py::CompactacionTest) ---

/// Ports `test_positivo_dos_compactions`.
#[test]
fn compactacion_dos() {
    let eventos = json!([{"tipo": "compaction"}, {"tipo": "compaction"}]);
    let out = compactacion(&eventos);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].clase, "compactacion");
    assert_eq!(out[0].clave, "compaction");
    assert_eq!(out[0].n, 2);
    assert!(out[0].evidencia.is_empty());
}

/// Ports `test_negativo_sin_compactions`.
#[test]
fn compactacion_sin_compactions() {
    assert_eq!(compactacion(&json!([{"tipo": "assistant"}])), vec![]);
    assert_eq!(compactacion(&json!(0)), vec![]);
}

// --- Normalizers (no Python counterpart left: the bridge keeps them) ---

#[test]
fn normalizar_comando_cubre_worktree_y_absolutas() {
    assert_eq!(
        normalizar_comando("pytest /tmp/x/.scrum-worktrees/costos/T1/a.py"),
        "pytest <wt>"
    );
    assert_eq!(
        normalizar_comando("cat /Users/u/f.txt /home/h/g.txt"),
        "cat <wt> <wt>"
    );
    assert_eq!(normalizar_clave_bloqueo("p"), "sin-regla");
    assert_eq!(normalizar_clave_bloqueo("sleep-umbral"), "sleep-umbral");
    let larga = "x".repeat(300);
    assert_eq!(normalizar_comando(&larga).chars().count(), 200);
}

// --- Catalogo (the Rust copy must stay identical to the Python one) ---

#[test]
fn catalogo_reglas_completo() {
    let mut propias: Vec<&str> = REGLAS_GUARD.to_vec();
    propias.sort_unstable();
    let esperadas = vec![
        "away-owner-only",
        "copia-repo",
        "error-plugin",
        "escritura-principal",
        "espera-vacia",
        "git-add-todo",
        "git-checkout",
        "git-cierre-administrado",
        "git-clean",
        "git-commit-todo",
        "git-reset-hard",
        "git-stash",
        "integrar-a-main",
        "kill-ajeno",
        "kill-lsof-bloqueado",
        "kill-protegido",
        "launchctl-barrido",
        "mensaje-dolar",
        "mergear-solo-po",
        "pkill-bloqueado",
        "pm-sesion-directa",
        "publicar-solo-dueno",
        "question",
        "segundo-plano",
        "servidor-duplicado",
        "sesion-relevada",
        "sesion-solo-po",
        "skill-forzar-po",
        "skill-instalada",
        "sleep-loop",
        "sleep-umbral",
        "status-solo-statuspy",
        "subagente-rol",
        "tope-servidores",
    ];
    assert_eq!(propias, esperadas);
}

// --- Parity over the captured Python fixture ---

fn casos() -> Vec<Value> {
    let ruta = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("firmas.json");
    let texto = std::fs::read_to_string(&ruta).expect("firmas fixture");
    serde_json::from_str(&texto).expect("fixture JSON")
}

fn corre(caso: &Value) -> Value {
    fn js(firmas: Vec<Firma>) -> Value {
        Value::Array(firmas.into_iter().map(|f| f.json()).collect())
    }
    let op = caso.get("op").and_then(Value::as_str).expect("op");
    let payload = caso.get("payload").expect("payload");
    match op {
        "repetition" => {
            let eventos = payload
                .get("eventos")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let umbral = payload.get("umbral").and_then(Value::as_u64).unwrap_or(3) as usize;
            js(repeticion(&eventos, umbral))
        }
        "tool_error" => {
            let eventos = payload
                .get("eventos")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            js(error_herramienta(&eventos))
        }
        "turn_error" => {
            let errores = match payload.get("errores") {
                Some(Value::Array(items)) => items.clone(),
                _ => Vec::new(),
            };
            js(error_turno(&errores))
        }
        "compaction" => {
            let entrada = payload.get("eventos").cloned().unwrap_or(Value::Null);
            js(compactacion(&entrada))
        }
        "guard_block" => js(bloqueo_guard(
            &payload.get("bloqueos").cloned().unwrap_or(Value::Null),
            payload.get("sid").and_then(Value::as_str),
        )),
        "guard_unparsed" => json!(bloqueo_no_parsean(
            &payload.get("bloqueos").cloned().unwrap_or(Value::Null),
            payload.get("sid").and_then(Value::as_str),
        )),
        "guard_first_seen" => json!(bloqueo_primera_vez(
            &payload.get("bloqueos").cloned().unwrap_or(Value::Null),
            payload.get("sid").and_then(Value::as_str),
        )),
        otro => panic!("unknown op {otro}"),
    }
}

/// The Rust reproduces the captured Python output case by case.
#[test]
fn paridad_con_python() {
    let mut malas = Vec::new();
    for caso in casos() {
        let obtenido = corre(&caso);
        let esperado = caso.get("expected").expect("expected");
        if &obtenido != esperado {
            malas.push(caso.get("nombre").cloned().unwrap_or(Value::Null));
        }
    }
    assert!(malas.is_empty(), "divergen de Python: {malas:?}");
}

/// Snapshots of the Rust output per op (authored from the Python capture).
#[test]
fn paridad_snapshots() {
    let mut por_op: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for caso in casos() {
        let op = caso
            .get("op")
            .and_then(Value::as_str)
            .expect("op")
            .to_string();
        por_op.entry(op).or_default().push(corre(&caso));
    }
    for (op, salidas) in &por_op {
        let texto = serde_json::to_string_pretty(salidas).expect("pretty");
        insta::assert_snapshot!(format!("parity_{op}"), texto);
    }
}
