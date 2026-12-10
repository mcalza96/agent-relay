#![allow(clippy::expect_used)]

//! Daily bug hunt as a motor job (RUST-56): unit tests of `relay_engine::caza`.

use relay_engine::caza::{
    con_cupo, dia_de, es_rojo, estado_dia, evidencia_buzon, evidencia_gate, evidencia_pr_quieta,
    evidencia_recibo, hash_evidencia, leer_veredicto, recortar, suprimido, texto_bloqueo,
    texto_dia, Dia, CAMPOS,
};

#[test]
fn red_words_match_over_the_status_fields() {
    assert!(es_rojo(&["rojo", "ok"]));
    assert!(es_rojo(&["GATE INTERRUMPIDO"]));
    assert!(es_rojo(&["failed"]));
    assert!(!es_rojo(&["verde", "ok"]));
    assert!(!es_rojo(&[]));
}

#[test]
fn new_red_row_is_evidence_old_rows_are_not() {
    let fila = serde_json::json!({"id": "G-1", "resultado": "rojo"});
    let ev = evidencia_gate("G-1", &fila, &["rojo"], 100.0, 50.0);
    assert!(ev.is_some_and(|e| e.starts_with("gate-cola G-1: ")));
    assert!(evidencia_gate("G-1", &fila, &["verde"], 100.0, 50.0).is_none());
    assert!(evidencia_gate("G-1", &fila, &["rojo"], 10.0, 50.0).is_none());
}

#[test]
fn only_bloqueo_lines_after_the_mark_count() {
    assert!(evidencia_buzon("[BLOQUEO] caza x", 60.0, 50.0).is_some());
    assert!(evidencia_buzon("[aviso] hola", 60.0, 50.0).is_none());
    assert!(evidencia_buzon("[bloqueo] viejo", 10.0, 50.0).is_none());
}

#[test]
fn incoherent_receipts_read_once() {
    assert_eq!(
        evidencia_recibo("T-1", "delivered", false, false, true, false).as_deref(),
        Some("recibo T-1: delivered y verde sin pr")
    );
    assert_eq!(
        evidencia_recibo("T-2", "lanzado", false, false, true, false).as_deref(),
        Some("recibo T-2: lanzado sin dev ni commit")
    );
    assert!(evidencia_recibo("T-1", "delivered", false, false, true, true).is_none());
    assert!(evidencia_recibo("T-1", "delivered", true, false, true, false).is_none());
    assert!(evidencia_recibo("T-1", "delivered", false, true, true, false).is_none());
    assert!(evidencia_recibo("T-3", "encolado", false, false, true, false).is_none());
}

#[test]
fn quiet_open_pr_reports_once_then_stays_seen() {
    let ev = evidencia_pr_quieta("T-4", "12", 40.0, 50.0, false, false);
    assert!(ev.is_some_and(|e| e.contains("PR #12 abierta sin movimiento")));
    assert!(evidencia_pr_quieta("T-4", "12", 40.0, 50.0, false, true).is_none());
    assert!(evidencia_pr_quieta("T-4", "12", 60.0, 50.0, false, false).is_none());
}

#[test]
fn oversized_delta_is_trimmed_and_declared() {
    let ev: Vec<String> = (0..5).map(|i| format!("e{i}")).collect();
    let (cortado, recorte) = recortar(ev, 2);
    assert_eq!(cortado, vec!["e3", "e4"]);
    assert_eq!(recorte, "Delta recortado a las 2 filas más recientes de 5.");
    let (todo, recorte) = recortar(vec!["e1".to_string()], 2);
    assert_eq!((todo, recorte), (vec!["e1".to_string()], String::new()));
}

#[test]
fn malformed_verdict_emits_no_message() {
    for texto in ["", "{}", "[{\"clave\": \"x\"}]", "12"] {
        let (valido, hallazgos, _) = leer_veredicto(texto);
        assert!(!valido, "{texto}");
        assert!(hallazgos.is_empty());
    }
    assert_eq!(leer_veredicto("{}").2, "el veredicto debe ser una lista");
    assert_eq!(leer_veredicto("[{}]").2, "hallazgo incompleto");
}

#[test]
fn complete_verdict_passes_every_required_field() {
    let mut hallazgo = serde_json::Map::new();
    for c in CAMPOS {
        hallazgo.insert((*c).to_string(), serde_json::json!("v"));
    }
    let texto = serde_json::to_string(&vec![hallazgo]).expect("json");
    let (valido, hallazgos, detalle) = leer_veredicto(&texto);
    assert!(valido);
    assert_eq!(hallazgos.len(), 1);
    assert!(detalle.is_empty());
}

#[test]
fn evidence_head_is_stable_and_hex() {
    let (a, b) = (hash_evidencia("literal"), hash_evidencia("literal"));
    assert_eq!(a, b);
    assert_eq!(a.len(), 64);
    assert_ne!(a, hash_evidencia("otra"));
}

#[test]
fn open_ticket_suppresses_the_finding() {
    assert!(suprimido("caza CLAVE-1: síntoma", &["CLAVE-1".to_string()]));
    assert!(!suprimido(
        "caza CLAVE-2: síntoma",
        &["CLAVE-1".to_string()]
    ));
}

#[test]
fn notice_line_names_key_symptom_and_cause() {
    assert_eq!(
        texto_bloqueo("C-1", "gate rojo", "flaky"),
        "[bloqueo] caza C-1: gate rojo (flaky)"
    );
}

#[test]
fn day_state_roundtrips_and_fails_closed() {
    assert_eq!(estado_dia(None), Dia::default());
    assert_eq!(estado_dia(Some("basura")), Dia::default());
    let dia = Dia {
        sesiones: vec!["s1".to_string()],
        offsets: [("a".to_string(), 3u64)].into_iter().collect(),
    };
    let texto = texto_dia(&dia);
    assert_eq!(estado_dia(Some(&texto)), dia);
}

#[test]
fn day_is_the_local_calendar_day() {
    // 2026-12-06 00:00 -0300 == 03:00 UTC.
    assert_eq!(dia_de(1796526000.0, -10800), "2026-12-06");
    assert_eq!(dia_de(1796525999.0, -10800), "2026-12-05");
}

#[test]
fn day_cap_blocks_a_new_session() {
    assert!(con_cupo(0, 1));
    assert!(!con_cupo(1, 1));
    assert!(!con_cupo(2, 1));
}
