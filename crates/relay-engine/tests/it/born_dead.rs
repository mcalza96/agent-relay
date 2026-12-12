//! Characterization of the retired Python `worktree.state.nacio_muerta`
//! (PY-RESIDUO-WORKTREE): the born-dead decision over one harness
//! observation (`estado`/`ultimo_turno`), now the `vida.born_dead` op.
//! Every expectation was first run against the Python function itself
//! (23 cases, fake port, 900 s threshold).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::puente;
use relay_engine::vida_lecturas::born_dead;
use serde_json::json;

const NOW: &str = "2026-01-01T12:00:00+00:00";
/// 1000 s before NOW, at exactly the 900 s threshold, and 10 s before.
const STALE: &str = "2026-01-01T11:43:20+00:00";
const EDGE: &str = "2026-01-01T11:45:00+00:00";
const FRESH: &str = "2026-01-01T11:59:50+00:00";

fn dead(visto: serde_json::Value, turno: Option<serde_json::Value>) -> bool {
    born_dead(&visto, turno.as_ref(), 900.0, NOW)
}

#[test]
fn wait_path_is_born_dead_only_at_or_past_the_threshold() {
    assert!(dead(
        json!({"wait": 500, "mensajes": 0, "actividad": STALE}),
        None
    ));
    assert!(dead(
        json!({"wait": 400, "mensajes": 0, "actividad": EDGE}),
        None
    ));
    assert!(!dead(
        json!({"wait": 500, "mensajes": 0, "actividad": "2026-01-01T11:45:01+00:00"}),
        None
    ));
}

#[test]
fn wait_path_rejects_a_short_bool_or_text_wait() {
    assert!(!dead(
        json!({"wait": 399, "mensajes": 0, "actividad": STALE}),
        None
    ));
    assert!(!dead(
        json!({"wait": true, "mensajes": 0, "actividad": STALE}),
        None
    ));
    assert!(!dead(
        json!({"wait": "500", "mensajes": 0, "actividad": STALE}),
        None
    ));
}

#[test]
fn the_message_count_and_the_stamp_gate_both_paths() {
    assert!(!dead(
        json!({"wait": 500, "mensajes": 1, "actividad": STALE}),
        None
    ));
    assert!(dead(json!({"wait": 500, "actividad": STALE}), None));
    assert!(dead(
        json!({"wait": 500, "mensajes": 0, "desde": STALE}),
        None
    ));
    assert!(!dead(json!({"wait": 500, "mensajes": 0}), None));
    assert!(!dead(
        json!({"wait": 500, "mensajes": 0, "actividad": "garbage"}),
        None
    ));
}

#[test]
fn turn_path_reads_the_last_turn_when_there_is_no_wait() {
    assert!(dead(
        json!({"actividad": STALE}),
        Some(json!({"mensajes": 0, "cuando": STALE}))
    ));
    // Any observable work on the turn means the session did work.
    for turno in [
        json!({"outcome": "succeeded", "mensajes": 0, "cuando": STALE}),
        json!({"herramientas": ["x"], "mensajes": 0, "cuando": STALE}),
        json!({"shell": "ls", "mensajes": 0, "cuando": STALE}),
    ] {
        let etiqueta = turno.to_string();
        assert!(
            !dead(json!({"actividad": STALE}), Some(turno)),
            "{etiqueta}"
        );
    }
    assert!(!dead(
        json!({"actividad": STALE}),
        Some(json!({"mensajes": 2, "cuando": STALE}))
    ));
}

#[test]
fn turn_path_falls_back_to_the_seen_stamp_and_a_fresh_turn_wins() {
    assert!(dead(json!({"desde": STALE}), Some(json!({"mensajes": 0}))));
    assert!(!dead(
        json!({"actividad": STALE}),
        Some(json!({"mensajes": 0, "cuando": FRESH}))
    ));
    // Without `wait` there is no turn to judge: not born dead.
    assert!(!dead(json!({"actividad": STALE}), None));
}

#[test]
fn a_naive_stamp_takes_the_zone_of_now() {
    let ahora = "2026-01-01T12:00:00+03:00"; // 09:00 UTC
    let visto = |actividad: &str| json!({"wait": 500, "mensajes": 0, "actividad": actividad});
    // 07:30 naive reads as 04:30 UTC: 4.5 h stale at a 900 s threshold.
    assert!(born_dead(&visto("2026-01-01T07:30:00"), None, 900.0, ahora));
    // 11:59 naive reads as 08:59 UTC: 60 s stale, still alive.
    assert!(!born_dead(
        &visto("2026-01-01T11:59:00"),
        None,
        900.0,
        ahora
    ));
}

#[test]
fn zone_suffixes_and_the_space_separator_read_like_fromisoformat() {
    assert!(dead(
        json!({"wait": 500, "mensajes": 0, "actividad": "2026-01-01T11:26:40Z"}),
        None
    ));
    assert!(dead(
        json!({"wait": 500, "mensajes": 0, "actividad": "2026-01-01 11:26:40+00:00"}),
        None
    ));
    assert!(!born_dead(
        &json!({"wait": 500, "mensajes": 0, "actividad": STALE}),
        None,
        900.0,
        "garbage"
    ));
}

#[test]
fn the_op_reads_the_default_900_second_threshold_from_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_string_lossy().into_owned();
    let at = |actividad: &str| {
        puente::atender(&json!({
            "op": "vida.born_dead", "root": root,
            "visto": {"wait": 500, "mensajes": 0, "actividad": actividad},
            "ahora_iso": NOW,
        }))
        .expect("total op")["born_dead"]
            .as_bool()
            .expect("bool")
    };
    assert!(at(STALE));
    assert!(!at("2026-01-01T11:45:01+00:00"));
    // A malformed payload answers false, never an error.
    let roto = puente::atender(&json!({"op": "vida.born_dead"})).expect("total op");
    assert_eq!(roto["born_dead"], json!(false));
}
