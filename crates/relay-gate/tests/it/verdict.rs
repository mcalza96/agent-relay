#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Queue harvest without a verdict row: nothing changes, no green is invented.

use relay_gate::cola_estado;

#[test]
fn without_a_verdict_row_nothing_changes_and_no_green_is_invented() {
    // Criterio 3: el interrumpido con sin-resultados y sin fila de veredicto
    // (ni libro ni fila de infra del mismo tree) sigue pidiendo reintento.
    use serde_json::json;
    let sha = "2ea428e9bb5d33ccd2db9b4d86f1745cc6b52fc0";
    let fila: relay_gate::cola::Entrada = serde_json::from_value(json!({"id": "G-3006",
        "seq": 3006, "tipo": "entrega", "estado": "interrumpido", "sha": sha,
        "encolado": "2026-12-08T19:30:34-03:00",
        "detalle": "sin-resultados: gate incremental sin resultados"}))
    .unwrap();
    let infra = vec![
        json!({"sha": sha, "sha_dev": sha, "inicio": "2026-12-08T22:41:56+00:00",
        "resultado": "rojo", "modo": "incremental",
        "motivo": "sin-resultados", "tests": null, "fallos": null}),
    ];
    let mut filas = vec![fila];
    assert!(cola_estado::cosechar(&mut filas, &infra).is_empty());
    assert_eq!(filas[0].estado, "interrumpido");
    assert!(filas[0].resto["detalle"]
        .as_str()
        .unwrap()
        .contains("sin-resultados"));
    let vacio: Vec<serde_json::Value> = Vec::new();
    assert!(cola_estado::cosechar(&mut filas, &vacio).is_empty());
    assert_eq!(filas[0].estado, "interrumpido");
}
