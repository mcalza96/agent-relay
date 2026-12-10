//! Session registry parity: the Rust projection reproduces Python.
//!
//! Fixtures mirror `/tmp/par55` captures taken from `wakeup/sessions.py`
//! and `wakeup/wake.py` before the port (registry bytes, migrate merge,
//! resolver, validation messages, configure plan, rotation gate).

use relay_harness::sesiones::{
    current_id, entry_id, is_home, merge_legacy, resolve, session, truthy, valid_harness,
    LegacyRow, Resolved, SessionEvent,
};
use relay_harness::sesiones_decision::{plan, should_rotate, valid_id, Plan, PlanEvidence};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn records(value: Value) -> BTreeMap<String, Value> {
    serde_json::from_value(value).unwrap()
}

fn fixture_registry() -> Value {
    json!({
        "PM-a": {"harness": "opencode", "id": "ses_111", "linea": "norte"},
        "PM-b": "ses_222",
        "PM-c": {"id": "ses_333"},
        "PM-viejo": {"creating": true, "harness": "opencode", "id": "ses_999"},
        "PO": {"harness": "opencode", "id": "ses_000",
               "proceso": {"inicio": 456.0, "pid": 123}},
    })
}

/// Python `json.dumps(registry, indent=2, sort_keys=True)` plus newline.
const REGISTRY_BYTES: &str = "{\n  \"PM-a\": {\n    \"harness\": \"opencode\",\n    \"id\": \"ses_111\",\n    \"linea\": \"norte\"\n  },\n  \"PM-b\": \"ses_222\",\n  \"PM-c\": {\n    \"id\": \"ses_333\"\n  },\n  \"PM-viejo\": {\n    \"creating\": true,\n    \"harness\": \"opencode\",\n    \"id\": \"ses_999\"\n  },\n  \"PO\": {\n    \"harness\": \"opencode\",\n    \"id\": \"ses_000\",\n    \"proceso\": {\n      \"inicio\": 456.0,\n      \"pid\": 123\n    }\n  }\n}\n";

#[test]
fn show_reproduces_the_python_registry_bytes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(relay_harness::sesiones::REGISTRY),
        REGISTRY_BYTES,
    )
    .unwrap();
    let loaded = relay_harness::sesiones::load(dir.path()).unwrap();
    assert_eq!(loaded, records(fixture_registry()));
    let out = tempfile::tempdir().unwrap();
    relay_harness::sesiones::save(out.path(), &loaded).unwrap();
    let bytes =
        std::fs::read_to_string(out.path().join(relay_harness::sesiones::REGISTRY)).unwrap();
    assert_eq!(bytes, REGISTRY_BYTES);
}

#[test]
fn migrate_absorbs_the_newest_legacy_first() {
    let mut merged = records(fixture_registry());
    let changed = merge_legacy(
        &mut merged,
        "opencode",
        &[
            LegacyRow {
                plain: "PM-d".to_string(),
                harness: "foo".to_string(),
                sid: "ses_444".to_string(),
                mtime_ms: 1000,
            },
            LegacyRow {
                plain: "PM-a".to_string(),
                harness: "foo".to_string(),
                sid: "ses_X".to_string(),
                mtime_ms: 1000,
            },
            LegacyRow {
                plain: "PM-e".to_string(),
                harness: "opencode".to_string(),
                sid: "ses_555".to_string(),
                mtime_ms: 2000,
            },
        ],
    );
    assert!(changed);
    // Python `migrar` capture: existing wins, newest legacy fills the gaps,
    // plain ids and harness-less cards name the own harness.
    assert_eq!(merged.get("PM-a").and_then(entry_id), Some("ses_111"));
    assert_eq!(
        merged.get("PM-b").cloned(),
        Some(json!({"harness": "opencode", "id": "ses_222"}))
    );
    assert_eq!(
        merged.get("PM-c").cloned(),
        Some(json!({"harness": "opencode", "id": "ses_333"}))
    );
    assert_eq!(
        merged.get("PM-d").cloned(),
        Some(json!({"harness": "foo", "id": "ses_444"}))
    );
    assert_eq!(
        merged.get("PM-e").cloned(),
        Some(json!({"harness": "opencode", "id": "ses_555"}))
    );
    // A second pass over the merged map changes nothing.
    assert!(!merge_legacy(&mut merged, "opencode", &[]));
}

#[test]
fn resolve_and_chokepoint_match_python() {
    let map = records(fixture_registry());
    assert_eq!(
        resolve(&map, "PM-a", "opencode"),
        Resolved::Pair {
            harness: "opencode".to_string(),
            sid: "ses_111".to_string()
        }
    );
    assert_eq!(
        resolve(&map, "PM-b", "opencode"),
        Resolved::Pair {
            harness: "opencode".to_string(),
            sid: "ses_222".to_string()
        }
    );
    assert_eq!(resolve(&map, "PM-zz", "opencode"), Resolved::Missing);
    assert_eq!(
        resolve(&records(json!({"PM-x": ""})), "PM-x", "opencode"),
        Resolved::Blank
    );
    assert_eq!(
        resolve(
            &records(json!({"PM-y": {"harness": "codex"}})),
            "PM-y",
            "opencode"
        ),
        Resolved::Blank
    );
    assert_eq!(
        session(&map, "PM-a", "opencode", "opencode"),
        Some("ses_111".to_string())
    );
    assert_eq!(
        session(&map, "PM-b", "opencode", "opencode"),
        Some("ses_222".to_string())
    );
    assert_eq!(session(&map, "PM-b", "claude", "opencode"), None);
    assert_eq!(session(&map, "PM-zz", "opencode", "opencode"), None);
    // `creating` cards never count; eligible gates `current`.
    assert_eq!(
        current_id(map.get("PM-a"), true),
        Some("ses_111".to_string())
    );
    assert_eq!(current_id(map.get("PM-viejo"), true), None);
    assert_eq!(current_id(map.get("PM-a"), false), None);
    assert_eq!(current_id(None, true), None);
    assert!(truthy(Some(&json!(true))));
    assert!(!truthy(Some(&json!(false))));
    assert!(!truthy(None));
}

fn evidence() -> PlanEvidence {
    PlanEvidence {
        managed: true,
        previous: Some("ses_111".to_string()),
        creating: false,
        replaces: None,
        adopt: None,
        replace: None,
        replace_exists: false,
        replace_busy: false,
        previous_eligible: true,
        eligible_readers: vec![],
        taken: false,
        adopt_eligible: false,
        candidates: vec!["ses_111".to_string(), "ses_900".to_string()],
    }
}

#[test]
fn plan_matches_the_configure_branches() {
    // Keeps the live previous session.
    assert_eq!(
        plan("PM-a", &evidence(), "ses_fresh"),
        Plan::Keep {
            sid: "ses_111".to_string()
        }
    );
    // Refuses outside managed mailboxes.
    assert_eq!(
        plan(
            "PO",
            &PlanEvidence {
                managed: false,
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Refuse("usa el buzón PO o PM-<línea>".to_string())
    );
    // Adopt over a different previous needs `--reemplazar`.
    assert_eq!(
        plan(
            "PM-a",
            &PlanEvidence {
                adopt: Some("ses_900".to_string()),
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Refuse("PM-a ya tiene ses_111. Para cambiarlo usa --reemplazar ses_111".to_string())
    );
    // A previous session gone from the checkout must be replaced.
    assert_eq!(
        plan(
            "PM-a",
            &PlanEvidence {
                previous_eligible: false,
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Refuse(
            "PM-a apunta a ses_111, que ya no está disponible o no vive en el checkout principal. \
             Usa --reemplazar ses_111 con el nuevo ID"
                .to_string()
        )
    );
    // Unknown adoptions never bind.
    assert_eq!(
        plan(
            "PM-n",
            &PlanEvidence {
                previous: None,
                adopt: Some("ses_no".to_string()),
                adopt_eligible: false,
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Refuse("ses_no no acredita una lectura del buzón PM-n".to_string())
    );
    // A pending creation blocks a bare adoption.
    assert_eq!(
        plan(
            "PM-n",
            &PlanEvidence {
                previous: Some("ses_old".to_string()),
                creating: true,
                adopt: Some("ses_900".to_string()),
                adopt_eligible: true,
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Refuse("hay un alta pendiente para ses_old. Usa --reemplazar ses_old".to_string())
    );
    // A wrong `--reemplazar` names the current id.
    assert_eq!(
        plan(
            "PM-a",
            &PlanEvidence {
                replace: Some("ses_otro".to_string()),
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Refuse("el ID actual es ses_111, no ses_otro".to_string())
    );
    // A busy replaced session blocks the relevo.
    assert_eq!(
        plan(
            "PM-a",
            &PlanEvidence {
                replace: Some("ses_111".to_string()),
                replace_exists: true,
                replace_busy: true,
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Refuse("la sesión ses_111 todavía está ocupada".to_string())
    );
    // Existing readers force `--adoptar`.
    assert_eq!(
        plan(
            "PM-n",
            &PlanEvidence {
                previous: None,
                eligible_readers: vec!["ses_111".to_string()],
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Refuse(
            "hay sesiones existentes. Usa --adoptar con el ID verificado: ses_111".to_string()
        )
    );
    // Otherwise a fresh id is staged.
    assert_eq!(
        plan(
            "PM-n",
            &PlanEvidence {
                previous: None,
                ..evidence()
            },
            "ses_fresh"
        ),
        Plan::Stage {
            sid: "ses_fresh".to_string()
        }
    );
}

#[test]
fn rotation_gate_matches_python() {
    // Over the cap, idle, present and free: rotate.
    assert!(should_rotate(
        true,
        true,
        false,
        Some(160_000_000),
        150_000_000.0,
        "inactiva",
        true,
        true
    ));
    // Under the cap, the PO, another state, missing, locked or unmanaged: hold.
    for (cache, po, state, present, free, managed, pm) in [
        (Some(10), false, "inactiva", true, true, true, true),
        (Some(160_000_000), true, "inactiva", true, true, true, true),
        (Some(160_000_000), false, "ocupada", true, true, true, true),
        (
            Some(160_000_000),
            false,
            "inactiva",
            false,
            true,
            true,
            true,
        ),
        (
            Some(160_000_000),
            false,
            "inactiva",
            true,
            false,
            true,
            true,
        ),
        (
            Some(160_000_000),
            false,
            "inactiva",
            true,
            true,
            false,
            true,
        ),
        (
            Some(160_000_000),
            false,
            "inactiva",
            true,
            true,
            true,
            false,
        ),
        (None, false, "inactiva", true, true, true, true),
    ] {
        assert!(
            !should_rotate(managed, pm, po, cache, 150_000_000.0, state, present, free),
            "holds for cache={cache:?} po={po} state={state}"
        );
    }
}

#[test]
fn finish_binds_and_audits_the_relevo() {
    let dir = tempfile::tempdir().unwrap();
    relay_harness::sesiones::save(dir.path(), &records(fixture_registry())).unwrap();
    relay_harness::sesiones_decision::finish(
        dir.path(),
        "PM-a",
        "opencode",
        "ses_new",
        Some("ses_111"),
        true,
        "2026-12-10T00:00:00Z",
    )
    .unwrap();
    let after = relay_harness::sesiones::load(dir.path()).unwrap();
    assert_eq!(
        after.get("PM-a").cloned(),
        Some(json!({"harness": "opencode", "id": "ses_new"}))
    );
    let log = std::fs::read_to_string(dir.path().join(relay_harness::sesiones::EVENT_LOG)).unwrap();
    assert!(log.contains("\"event\":\"Rotated\""));
    assert!(log.contains("\"previous\":\"ses_111\""));
    // A session that never landed stays pending, with the Python message.
    let err = relay_harness::sesiones_decision::finish(
        dir.path(),
        "PM-a",
        "opencode",
        "ses_new",
        Some("ses_111"),
        false,
        "2026-12-10T00:00:00Z",
    )
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "alta pendiente para ses_new. Repite el mismo comando para verificarla"
    );
}

#[test]
fn register_validates_like_python() {
    let dir = tempfile::tempdir().unwrap();
    relay_harness::sesiones::save(dir.path(), &BTreeMap::new()).unwrap();
    let entry = relay_harness::sesiones_decision::register(
        dir.path(),
        "PM-nuevo",
        "codex",
        "ses_777",
        "opencode",
        "2026-12-10T00:00:00Z",
    )
    .unwrap();
    assert_eq!(entry, json!({"harness": "codex", "id": "ses_777"}));
    let log = std::fs::read_to_string(dir.path().join(relay_harness::sesiones::EVENT_LOG)).unwrap();
    assert!(log.contains("\"event\":\"Registered\""));
    assert_eq!(
        relay_harness::sesiones_decision::register(
            dir.path(),
            "PM-x",
            "opencode",
            "ses_1",
            "opencode",
            "t"
        )
        .unwrap_err()
        .to_string(),
        "PM-x: opencode se registra con relay wake --pm, no con registrar"
    );
    assert_eq!(
        relay_harness::sesiones_decision::register(
            dir.path(),
            "PM-x",
            "Malo!",
            "ses_1",
            "opencode",
            "t"
        )
        .unwrap_err()
        .to_string(),
        "harness invalido 'Malo!': usa el nombre del puerto registrado"
    );
    assert_eq!(
        relay_harness::sesiones_decision::register(
            dir.path(),
            "PM-x",
            "codex",
            "",
            "opencode",
            "t"
        )
        .unwrap_err()
        .to_string(),
        "falta el id de sesion (--sesion)"
    );
}

#[test]
fn home_and_ids_follow_python() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("repo").join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join("inbox")).unwrap();
    let inbox = dir.path().join("inbox").to_string_lossy().into_owned();
    assert!(is_home(
        true,
        Some(&inbox),
        dir.path().join("inbox").as_path()
    ));
    assert!(!is_home(
        false,
        Some(&inbox),
        dir.path().join("inbox").as_path()
    ));
    assert!(!is_home(true, None, dir.path().join("inbox").as_path()));
    assert!(!is_home(
        true,
        Some("/otro"),
        dir.path().join("inbox").as_path()
    ));
    assert!(valid_id("ses_abc123"));
    assert!(valid_id("ses_a-b_c"));
    assert!(!valid_id("ses"));
    assert!(!valid_id("otro_1"));
    assert!(!valid_id("ses con espacio"));
    assert!(valid_harness("opencode"));
    assert!(valid_harness("pm"));
    assert!(!valid_harness("Malo!"));
    assert!(!valid_harness(""));
    let projected = {
        let mut map = BTreeMap::new();
        relay_harness::sesiones::project(
            &mut map,
            &SessionEvent::Registered {
                buzon: "PM-a".to_string(),
                session: "ses_1".to_string(),
                harness: "opencode".to_string(),
                at: "t".to_string(),
            },
        );
        relay_harness::sesiones::project(
            &mut map,
            &SessionEvent::Rotated {
                buzon: "PM-a".to_string(),
                previous: "ses_1".to_string(),
                next: "ses_2".to_string(),
                harness: "opencode".to_string(),
                at: "t".to_string(),
            },
        );
        map
    };
    assert_eq!(
        projected.get("PM-a").cloned(),
        Some(json!({"harness": "opencode", "id": "ses_2"}))
    );
}
