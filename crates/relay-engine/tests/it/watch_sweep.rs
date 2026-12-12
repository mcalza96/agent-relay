//! Session sweep decisions (PY-RESIDUO-SWEEP): characterization of the
//! deleted Python `scripts/sweep/watch.py` + `scripts/core/sweep_primitives.py`
//! policy, fixed in Rust before the Python deletion (owner mandate).
//!
//! Deleted Python tests (all removed 2026-12-08 with the Python suite;
//! their modules die in this ticket) and their replacements:
//!
//! - Replacement: test_vigilar_puerto.py::test_pregunta_colgada_se_cancela_entrega_y_avisa -> hung_form_older_than_five_minutes_on_a_busy_dev_is_a_cancel_candidate
//! - Replacement: test_vigilar_puerto.py::test_pregunta_reciente_no_se_cancela -> hung_form_older_than_five_minutes_on_a_busy_dev_is_a_cancel_candidate
//! - Replacement: test_turno_trabado.py::FormColgadoTest (pm_question_6min / question_4min / dueno_no_se_cancela / segunda_corrida_no_duplica / en_seco / form_sin_id / reloj_propio_del_form_se_ignora) -> hung_form_without_a_resolvable_role_is_notify_only / unmeasurable_or_idle_forms_are_never_candidates / seen_hung_forms_are_not_repeated_and_marks_roundtrip
//! - Replacement: test_vigilar_puerto.py::test_sin_soporte_se_declara_y_no_se_finge -> unsupported_question_listing_omits_and_a_failed_listing_only_marks_its_session
//! - Replacement: test_reap_borrados.py (dev_procesado / dev_sin_parent_pero_lanzado / vieja_se_borra / lectora_de_dos_buzones / vieja_que_es_vigente_de_otro_buzon / reemplazada_reciente / dev_procesado_con_actividad_reciente / en_seco_no_borra / otro_borrado_en_curso) -> processed_idle_devs_are_reap_candidates / replaced_pm_is_a_candidate_current_protected_and_recent_are_not
//! - Replacement: test_reap_borrados.py::test_vieja_con_hijo_sin_procesar_no_se_borra + test_pm_reemplazado_con_hijo_activo_no_se_borra -> replaced_pm_with_a_live_child_survives
//! - Replacement: test_reap_identidad.py::test_reap_omite_archivado_de_dev_ausente -> processed_idle_devs_are_reap_candidates (absent dev case)
//! - Replacement: test_dev_inactivo.py (avisar_terminados) -> already native before this ticket: relay_avisos terminados (`avisos pasar`), no watch behavior left
//! - Replacement: sweep_primitives.linea_aviso_pr / _filas_gates / _gate_resumen -> already native: relay_engine::puente::linea_aviso (motor `aviso.linea`), covered by aviso_pr tests
//! - Replacement: sweep_primitives.huerfano / ruta_vigia -> dead helpers with zero importers since the bridge cuts; the orphan rescue they fed is native in relay_gate::paso. No test: no live behavior to characterize.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use relay_engine::watch_sweep::{
    append_marks, cancel_key, hung_forms, iso_to_ms, no_role_key, reap_plan, seen_marks, FormInfo,
    FormList, HungForm, ReapView, SessionInfo, SessionState,
};

const NOW_MS: i64 = 1_796_342_400_000; // 2026-12-04T00:00:00Z
const SIX_MIN_AGO: &str = "2026-12-03T23:54:00Z";
const FOUR_MIN_AGO: &str = "2026-12-03T23:56:00Z";
const TWO_HOURS_AGO: &str = "2026-12-03T22:00:00Z";
const TEN_MIN_AGO: &str = "2026-12-03T23:50:00Z";

fn ses(id: &str, mailbox: Option<&str>, role: Option<&str>) -> SessionInfo {
    SessionInfo {
        id: id.to_string(),
        mailbox: mailbox.map(str::to_string),
        role: role.map(str::to_string),
        parent: None,
    }
}

fn child(id: &str, parent: &str, role: Option<&str>) -> SessionInfo {
    SessionInfo {
        parent: Some(parent.to_string()),
        ..ses(id, None, role)
    }
}

fn states(rows: &[(&str, bool, Option<&str>)]) -> HashMap<String, SessionState> {
    rows.iter()
        .map(|(id, busy, since)| {
            (
                (*id).to_string(),
                SessionState {
                    busy: *busy,
                    since_iso: since.map(str::to_string),
                },
            )
        })
        .collect()
}

fn form(id: Option<&str>, since: Option<&str>) -> FormInfo {
    FormInfo {
        id: id.map(str::to_string),
        since_iso: since.map(str::to_string),
    }
}

#[test]
fn iso_to_ms_parses_z_and_offsets_and_rejects_the_unmeasurable() {
    // fondo.iso_z of the pre-bridge parity fixture, re-measured.
    assert_eq!(iso_to_ms(Some("2026-12-04T00:00:00Z")), Some(NOW_MS));
    assert_eq!(
        iso_to_ms(Some("2026-12-04T00:00:00.5Z")),
        Some(NOW_MS + 500)
    );
    assert_eq!(iso_to_ms(Some("2026-12-04T02:30:00+02:30")), Some(NOW_MS));
    assert_eq!(iso_to_ms(Some("not-a-date")), None);
    assert_eq!(iso_to_ms(Some("")), None);
    assert_eq!(iso_to_ms(None), None);
}

#[test]
fn hung_form_older_than_five_minutes_on_a_busy_dev_is_a_cancel_candidate() {
    let sessions = vec![ses("dev1", Some("PM-a"), Some("dev"))];
    let st = states(&[("dev1", true, None)]);
    let forms = |_: &str| {
        FormList::List(vec![
            form(Some("q-old"), Some(SIX_MIN_AGO)),
            form(Some("q-new"), Some(FOUR_MIN_AGO)),
        ])
    };
    let out = hung_forms(
        &sessions,
        &|sid| st.get(sid).cloned(),
        &forms,
        &BTreeSet::new(),
        &BTreeSet::new(),
        NOW_MS,
    );
    assert_eq!(
        out,
        vec![HungForm::Cancel {
            session: "dev1".to_string(),
            mailbox: "PM-a".to_string(),
            form: "q-old".to_string(),
            minutes: 6.0,
            key: cancel_key("dev1", "q-old"),
        }]
    );
}

#[test]
fn hung_form_without_a_resolvable_role_is_notify_only_not_cancelled() {
    let sessions = vec![
        ses("owner1", Some("PO"), Some("dueno")),
        ses("pm-known", Some("PM-b"), Some("pm")),
        ses("norole", None, None),
    ];
    let st = states(&[
        ("owner1", true, None),
        ("pm-known", true, None),
        ("norole", true, None),
    ]);
    let forms = |_: &str| FormList::List(vec![form(Some("q1"), Some(SIX_MIN_AGO))]);
    let registered: BTreeSet<String> = ["pm-known".to_string()].into_iter().collect();
    let out = hung_forms(
        &sessions,
        &|sid| st.get(sid).cloned(),
        &forms,
        &registered,
        &BTreeSet::new(),
        NOW_MS,
    );
    assert_eq!(
        out,
        vec![
            HungForm::NotifyOnly {
                session: "owner1".to_string(),
                mailbox: "PO".to_string(),
                form: "q1".to_string(),
                minutes: 6.0,
                key: no_role_key("owner1", "q1"),
            },
            HungForm::Cancel {
                session: "pm-known".to_string(),
                mailbox: "PM-b".to_string(),
                form: "q1".to_string(),
                minutes: 6.0,
                key: cancel_key("pm-known", "q1"),
            },
            HungForm::NotifyOnly {
                session: "norole".to_string(),
                mailbox: "?".to_string(),
                form: "q1".to_string(),
                minutes: 6.0,
                key: no_role_key("norole", "q1"),
            },
        ]
    );
}

#[test]
fn unmeasurable_or_idle_forms_are_never_candidates() {
    let sessions = vec![
        ses("dev-noclock", Some("PM-a"), Some("dev")),
        ses("dev-noid", Some("PM-a"), Some("dev")),
        ses("dev-idle", Some("PM-a"), Some("dev")),
        ses("dev-gone", Some("PM-a"), Some("dev")),
    ];
    let st = states(&[
        ("dev-noclock", true, None),
        ("dev-noid", true, None),
        ("dev-idle", false, None),
    ]);
    let forms = |sid: &str| match sid {
        "dev-noclock" => FormList::List(vec![form(Some("q1"), None)]),
        "dev-noid" => FormList::List(vec![form(None, Some(SIX_MIN_AGO))]),
        _ => FormList::List(vec![form(Some("q2"), Some(SIX_MIN_AGO))]),
    };
    let out = hung_forms(
        &sessions,
        &|sid| st.get(sid).cloned(),
        &forms,
        &BTreeSet::new(),
        &BTreeSet::new(),
        NOW_MS,
    );
    assert!(out.is_empty(), "{out:?}");
}

#[test]
fn seen_hung_forms_are_not_repeated_and_marks_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let sessions = vec![
        ses("dev1", Some("PM-a"), Some("dev")),
        ses("owner1", Some("PO"), Some("dueno")),
    ];
    let st = states(&[("dev1", true, None), ("owner1", true, None)]);
    let forms = |_: &str| FormList::List(vec![form(Some("q1"), Some(SIX_MIN_AGO))]);
    let mut seen: BTreeSet<String> = [cancel_key("dev1", "q1"), no_role_key("owner1", "q1")]
        .into_iter()
        .collect();
    let out = hung_forms(
        &sessions,
        &|sid| st.get(sid).cloned(),
        &forms,
        &BTreeSet::new(),
        &seen,
        NOW_MS,
    );
    assert!(out.is_empty(), "{out:?}");

    assert!(seen_marks(tmp.path()).is_empty());
    append_marks(tmp.path(), &[cancel_key("dev1", "q1")]);
    append_marks(tmp.path(), &[no_role_key("owner1", "q1")]);
    seen = seen_marks(tmp.path());
    assert_eq!(seen.len(), 2);
    assert!(seen.contains(&cancel_key("dev1", "q1")));
}

#[test]
fn unsupported_question_listing_omits_and_a_failed_listing_only_marks_its_session() {
    let sessions = vec![
        ses("dev-bad", Some("PM-a"), Some("dev")),
        ses("dev-ok", Some("PM-a"), Some("dev")),
    ];
    let st = states(&[("dev-bad", true, None), ("dev-ok", true, None)]);
    let failing = |sid: &str| match sid {
        "dev-bad" => FormList::Failed("boom".to_string()),
        _ => FormList::List(vec![form(Some("q1"), Some(SIX_MIN_AGO))]),
    };
    let out = hung_forms(
        &sessions,
        &|sid| st.get(sid).cloned(),
        &failing,
        &BTreeSet::new(),
        &BTreeSet::new(),
        NOW_MS,
    );
    assert_eq!(
        out,
        vec![
            HungForm::ListFailed {
                session: "dev-bad".to_string(),
                message: "boom".to_string(),
            },
            HungForm::Cancel {
                session: "dev-ok".to_string(),
                mailbox: "PM-a".to_string(),
                form: "q1".to_string(),
                minutes: 6.0,
                key: cancel_key("dev-ok", "q1"),
            },
        ]
    );

    let unsupported = |_: &str| FormList::Unsupported("sin preguntas".to_string());
    let out = hung_forms(
        &sessions,
        &|sid| st.get(sid).cloned(),
        &unsupported,
        &BTreeSet::new(),
        &BTreeSet::new(),
        NOW_MS,
    );
    assert_eq!(
        out,
        vec![HungForm::Omitted {
            message: "sin preguntas".to_string(),
        }]
    );
}

#[test]
fn processed_idle_devs_are_reap_candidates() {
    let sessions = vec![
        ses("ses-ok", Some("PM-a"), Some("dev")),
        ses("ses-busy", Some("PM-a"), Some("dev")),
        ses("ses-fresh", Some("PM-a"), Some("dev")),
        ses("ses-unproc", Some("PM-a"), Some("dev")),
        ses("ses-nobox", None, Some("dev")),
    ];
    let st = states(&[
        ("ses-ok", false, Some(TWO_HOURS_AGO)),
        ("ses-busy", true, Some(TWO_HOURS_AGO)),
        ("ses-fresh", false, Some(TEN_MIN_AGO)),
        ("ses-unproc", false, Some(TWO_HOURS_AGO)),
        ("ses-nobox", false, Some(TWO_HOURS_AGO)),
        ("ses-launched", false, Some(TWO_HOURS_AGO)),
    ]);
    let processed: BTreeSet<String> = [
        "ses-ok",
        "ses-busy",
        "ses-fresh",
        "ses-nobox",
        "ses-launched",
        "ses-absent",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let launched: HashMap<String, String> = [("ses-launched".to_string(), "PM-z".to_string())]
        .into_iter()
        .collect();
    let plan = reap_plan(&ReapView {
        sessions: &sessions,
        state: &|sid| st.get(sid).cloned(),
        processed: &processed,
        launched: &launched,
        current: &BTreeMap::new(),
        po_mailbox: "PO",
        now_ms: NOW_MS,
        inactivity_min: 60.0,
    });
    let got: Vec<(&str, &str)> = plan
        .devs
        .iter()
        .map(|d| (d.session.as_str(), d.mailbox.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("ses-launched", "PM-z"),
            ("ses-nobox", "PO"),
            ("ses-ok", "PM-a"),
        ]
    );
    assert!(plan.replaced_pms.is_empty());
}

#[test]
fn replaced_pm_is_a_candidate_current_protected_and_recent_are_not() {
    let sessions = vec![
        ses("pm-now", Some("PM-a"), Some("pm")),
        ses("pm-old", Some("PM-a"), Some("pm")),
        ses("pm-two", Some("PM-a"), Some("pm")),
        ses("pm-b-now", Some("PM-b"), Some("pm")),
        ses("pm-recent", Some("PM-b"), Some("pm")),
        ses("pm-shared", Some("PM-c"), Some("pm")),
        ses("pm-two", Some("PM-c"), Some("pm")),
    ];
    let st = states(&[
        ("pm-now", false, Some(TWO_HOURS_AGO)),
        ("pm-old", false, Some(TWO_HOURS_AGO)),
        ("pm-two", false, Some(TWO_HOURS_AGO)),
        ("pm-b-now", false, Some(TWO_HOURS_AGO)),
        ("pm-recent", false, Some(TEN_MIN_AGO)),
        ("pm-shared", false, Some(TWO_HOURS_AGO)),
    ]);
    let current: BTreeMap<String, String> = [
        ("PM-a".to_string(), "pm-now".to_string()),
        ("PM-b".to_string(), "pm-b-now".to_string()),
        ("PM-c".to_string(), "pm-shared".to_string()),
    ]
    .into_iter()
    .collect();
    let plan = reap_plan(&ReapView {
        sessions: &sessions,
        state: &|sid| st.get(sid).cloned(),
        processed: &BTreeSet::new(),
        launched: &HashMap::new(),
        current: &current,
        po_mailbox: "PO",
        now_ms: NOW_MS,
        inactivity_min: 60.0,
    });
    let got: Vec<(&str, &str, &str)> = plan
        .replaced_pms
        .iter()
        .map(|p| {
            (
                p.mailbox.as_str(),
                p.session.as_str(),
                p.replaced_by.as_str(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![("PM-a", "pm-old", "pm-now"), ("PM-a", "pm-two", "pm-now"),]
    );
}

#[test]
fn replaced_pm_with_a_live_child_survives() {
    let sessions = vec![
        ses("pm-now", Some("PM-a"), Some("pm")),
        ses("pm-busy-child", Some("PM-a"), Some("pm")),
        ses("pm-unproc-child", Some("PM-a"), Some("pm")),
        ses("pm-done-child", Some("PM-a"), Some("pm")),
        child("kid-busy", "pm-busy-child", Some("dev")),
        child("kid-unproc", "pm-unproc-child", Some("dev")),
        child("kid-done", "pm-done-child", Some("dev")),
    ];
    let st = states(&[
        ("pm-now", false, Some(TWO_HOURS_AGO)),
        ("pm-busy-child", false, Some(TWO_HOURS_AGO)),
        ("pm-unproc-child", false, Some(TWO_HOURS_AGO)),
        ("pm-done-child", false, Some(TWO_HOURS_AGO)),
        ("kid-busy", true, Some(TWO_HOURS_AGO)),
        ("kid-unproc", false, Some(TWO_HOURS_AGO)),
        ("kid-done", false, Some(TWO_HOURS_AGO)),
    ]);
    // kid-busy is processed too: busy alone must keep the parent alive.
    let processed: BTreeSet<String> = ["kid-busy".to_string(), "kid-done".to_string()]
        .into_iter()
        .collect();
    let current: BTreeMap<String, String> = [("PM-a".to_string(), "pm-now".to_string())]
        .into_iter()
        .collect();
    let plan = reap_plan(&ReapView {
        sessions: &sessions,
        state: &|sid| st.get(sid).cloned(),
        processed: &processed,
        launched: &HashMap::new(),
        current: &current,
        po_mailbox: "PO",
        now_ms: NOW_MS,
        inactivity_min: 60.0,
    });
    let got: Vec<&str> = plan
        .replaced_pms
        .iter()
        .map(|p| p.session.as_str())
        .collect();
    assert_eq!(got, vec!["pm-done-child"]);
}
