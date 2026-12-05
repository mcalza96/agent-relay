//! RUST-63: `relay motor --payload-json` sirve las ops de PR mergeada.
//!
//! Falla en main con una aserción sobre el resultado (ahí la op no existe
//! y el puente sale 1 con `op desconocida`); con el cambio sale 0 con el
//! veredicto. Sin `unwrap`/`expect`: el fallo se afirma, no se lanza.

use std::path::PathBuf;
use std::process::Command;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn motor(carga: &str) -> (i32, String) {
    let salida = Command::new(binario())
        .args(["motor", "--payload-json", carga])
        .output()
        .map_err(|e| format!("el binario relay corre ({e})"));
    match salida {
        Ok(salida) => (
            salida.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&salida.stdout).to_string(),
        ),
        Err(detalle) => (-1, detalle),
    }
}

#[test]
fn pr_mergeada_veredicto_desde_el_binario() {
    let vista = serde_json::json!({
        "state": "MERGED",
        "headRefOid": "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2",
        "mergeCommit": {"oid": "e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5"},
    });
    let carga = serde_json::json!({
        "op": "pr.mergeada",
        "vista": vista,
        "cabezas": ["b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2"],
    })
    .to_string();
    let (codigo, texto) = motor(&carga);
    assert_eq!(codigo, 0, "motor pr.mergeada sale 0: {texto}");
    let respuesta: serde_json::Value = serde_json::from_str(&texto).unwrap_or_default();
    assert_eq!(
        respuesta.get("mergeada"),
        Some(&serde_json::Value::Bool(true))
    );
}

#[test]
fn pr_lista_mergeadas_se_valida_en_el_binario() {
    let carga = serde_json::json!({
        "op": "pr.lista_mergeadas",
        "respuesta": [{"number": 101, "title": "x", "mergeCommit": {"oid": "a"}}],
    })
    .to_string();
    let (codigo, texto) = motor(&carga);
    assert_eq!(codigo, 0, "motor pr.lista_mergeadas sale 0: {texto}");
    let carga = serde_json::json!({
        "op": "pr.lista_mergeadas",
        "respuesta": ["no soy un dict"],
    })
    .to_string();
    let (codigo, _) = motor(&carga);
    assert_eq!(codigo, 1, "la lista inválida se rechaza");
}
