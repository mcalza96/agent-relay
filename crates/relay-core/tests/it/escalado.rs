#![allow(clippy::expect_used)]
//! ESTADO-ESCALADO driven through the serialized contract.
//!
//! Everything here goes through JSON: the event, the order and the effects.
//! That keeps the test compiling on a tree without the new state, so on main
//! it fails by assertion (a missing event, a state that is not `Escalated`),
//! never by an import error or an unwrap.

use relay_core::{aplicar, Evento, Pedido, Transicion};
use serde_json::{json, Value};

fn pedido_en(estado: Value) -> Option<Pedido> {
    serde_json::from_value(json!({
        "id": "P-ESC",
        "ticket": "ESC-1",
        "rama": "dev/ESC-1",
        "pr": 7,
        "intentos": [],
        "estado": estado,
    }))
    .ok()
}

fn pr_abierta() -> Option<Pedido> {
    pedido_en(json!({"PrAbierta": {"pr": 7, "head": "ab12cd34"}}))
}

fn escalado_de(clase: &str) -> Option<Pedido> {
    let mut p = pr_abierta()?;
    p = aplicar_evento(&p, escalado(clase))?.nuevo_pedido().clone();
    Some(p)
}

fn evento(v: Value) -> Option<Evento> {
    serde_json::from_value(v).ok()
}

fn escalado(clase: &str) -> Value {
    json!({"Escalated": {
        "pedido": "P-ESC",
        "class": clase,
        "detail": "evidencia",
        "actor": "motor",
        "en": "2026-12-19T12:00:00Z",
    }})
}

fn aplicar_evento(p: &Pedido, v: Value) -> Option<Transicion> {
    let e = evento(v)?;
    aplicar(p, &e).ok()
}

fn estado_nombre(p: &Option<Pedido>) -> Option<&str> {
    p.as_ref().map(|p| p.estado().nombre())
}

#[test]
fn un_pedido_con_pr_abierta_se_estaciona_escalado() {
    let p = pr_abierta().and_then(|p| {
        aplicar_evento(&p, escalado("reviewers_disagree")).map(|t| t.nuevo_pedido().clone())
    });
    assert_eq!(estado_nombre(&p), Some("Escalated"));
}

#[test]
fn el_escalamiento_pide_un_solo_compromiso_con_su_clase() {
    let efectos = pr_abierta()
        .and_then(|p| aplicar_evento(&p, escalado("reviewers_disagree")))
        .and_then(|t| serde_json::to_value(t.efectos()).ok())
        .unwrap_or(Value::Null);
    let primero = efectos
        .as_array()
        .and_then(|a| a.first())
        .and_then(|e| e.get("Escalar"))
        .cloned();
    assert_eq!(
        primero.and_then(|e| e.get("class").cloned()),
        Some(json!("reviewers_disagree"))
    );
}

#[test]
fn resolve_approve_firma_como_supervisor() {
    let p = escalado_de("reviewers_disagree").and_then(|p| {
        aplicar_evento(
            &p,
            json!({"Approved": {
                "pedido": "P-ESC",
                "head": "ab12cd34",
                "source": "supervisor",
                "actor": "supervisor",
                "en": "2026-12-19T12:01:00Z",
            }}),
        )
        .map(|t| t.nuevo_pedido().clone())
    });
    assert_eq!(estado_nombre(&p), Some("Approved"));
    // The approved order is the one the queue takes next.
    let encolado = p.and_then(|p| {
        aplicar_evento(
            &p,
            json!({"EncoladaMerge": {
                "pedido": "P-ESC",
                "actor": "supervisor",
                "en": "2026-12-19T12:02:00Z",
            }}),
        )
        .map(|t| t.nuevo_pedido().clone())
    });
    assert_eq!(estado_nombre(&encolado), Some("EnColaMerge"));
}

#[test]
fn resolve_return_devuelve_con_causa_supervisor() {
    let p = escalado_de("low_confidence").and_then(|p| {
        aplicar_evento(
            &p,
            json!({"Devuelto": {
                "pedido": "P-ESC",
                "motivo": "rehaz el enfoque",
                "actor": "supervisor",
                "en": "2026-12-19T12:01:00Z",
                "cause": "supervisor",
            }}),
        )
        .map(|t| t.nuevo_pedido().clone())
    });
    assert_eq!(estado_nombre(&p), Some("Devuelto"));
}

#[test]
fn resolve_discard_termina_el_pedido() {
    let p = escalado_de("unclassified_failure").and_then(|p| {
        aplicar_evento(
            &p,
            json!({"Descartado": {
                "pedido": "P-ESC",
                "motivo": "no va",
                "actor": "supervisor",
                "en": "2026-12-19T12:01:00Z",
            }}),
        )
        .map(|t| t.nuevo_pedido().clone())
    });
    assert_eq!(estado_nombre(&p), Some("Descartado"));
}

#[test]
fn las_cinco_clases_se_leen_y_se_guardan() {
    let clases = [
        "reviewers_disagree",
        "low_confidence",
        "rework_not_converging",
        "locks_cover_live_code",
        "unclassified_failure",
    ];
    for clase in clases {
        let leida = evento(escalado(clase))
            .and_then(|e| serde_json::to_value(e).ok())
            .and_then(|v| v.get("Escalated").cloned())
            .and_then(|e| e.get("class").cloned());
        assert_eq!(leida, Some(json!(clase)), "clase {clase}");
    }
}

#[test]
fn una_clase_desconocida_no_se_inventa() {
    let leida = evento(escalado("porque-si"));
    assert_eq!(leida.as_ref().map(Evento::nombre), None);
}
