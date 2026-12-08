//! `signatures` parity (RUST-84B): the Rust matches the captured Python.
//!
//! `fixtures/firmas.json` holds 46 cases captured from `scripts/core/signatures.py`
//! before bridging it; the `parity_*` snapshots pin the Rust output per op.
#![forbid(unsafe_code)]

use relay_observe::firmas::{
    bloqueo_guard, bloqueo_no_parsean, bloqueo_primera_vez, compactacion, error_herramienta,
    error_turno, normalizar_clave_bloqueo, normalizar_comando, repeticion, Firma, REGLAS_GUARD,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn lista(p: &Value, clave: &str) -> Vec<Value> {
    p.get(clave)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn corre(caso: &Value) -> Value {
    let js = |f: Vec<Firma>| Value::Array(f.into_iter().map(|x| x.json()).collect());
    let p = caso.get("payload").expect("payload");
    let (bloqueos, sid) = (
        p.get("bloqueos").cloned().unwrap_or(Value::Null),
        p.get("sid").and_then(Value::as_str),
    );
    match caso.get("op").and_then(Value::as_str).expect("op") {
        "repetition" => {
            let umbral = p.get("umbral").and_then(Value::as_u64).unwrap_or(3) as usize;
            js(repeticion(&lista(p, "eventos"), umbral))
        }
        "tool_error" => js(error_herramienta(&lista(p, "eventos"))),
        "turn_error" => js(error_turno(&lista(p, "errores"))),
        "compaction" => js(compactacion(
            &p.get("eventos").cloned().unwrap_or(Value::Null),
        )),
        "guard_block" => js(bloqueo_guard(&bloqueos, sid)),
        "guard_unparsed" => json!(bloqueo_no_parsean(&bloqueos, sid)),
        "guard_first_seen" => json!(bloqueo_primera_vez(&bloqueos, sid)),
        otro => panic!("unknown op {otro}"),
    }
}

/// Every fixture case equals the captured Python output; outputs are snapshotted per op.
#[test]
fn paridad_con_python() {
    let ruta = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/firmas.json");
    let casos: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(ruta).unwrap()).unwrap();
    let (mut malas, mut por_op) = (Vec::new(), BTreeMap::<String, Vec<Value>>::new());
    for caso in &casos {
        let obtenido = corre(caso);
        if &obtenido != caso.get("expected").expect("expected") {
            malas.push(caso["nombre"].clone());
        }
        por_op
            .entry(caso["op"].as_str().unwrap().into())
            .or_default()
            .push(obtenido);
    }
    assert!(malas.is_empty(), "divergen de Python: {malas:?}");
    for (op, salidas) in &por_op {
        insta::assert_snapshot!(
            format!("parity_{op}"),
            serde_json::to_string_pretty(salidas).unwrap()
        );
    }
}

/// Normalizers and the guard-rule catalog (the Rust copy must equal the Python one).
#[test]
fn normalizadores_y_catalogo() {
    assert_eq!(
        normalizar_comando("pytest /tmp/x/.scrum-worktrees/costos/T1/a.py"),
        "pytest <wt>"
    );
    assert_eq!(
        normalizar_comando("cat /Users/u/f.txt /home/h/g.txt"),
        "cat <wt> <wt>"
    );
    assert_eq!(normalizar_comando(&"x".repeat(300)).chars().count(), 200);
    assert_eq!(normalizar_clave_bloqueo("p"), "sin-regla");
    assert_eq!(normalizar_clave_bloqueo("sleep-umbral"), "sleep-umbral");
    let mut propias = REGLAS_GUARD.to_vec();
    propias.sort_unstable();
    let esperadas = "away-owner-only copia-repo error-plugin escritura-principal espera-vacia \
        git-add-todo git-checkout git-cierre-administrado git-clean git-commit-todo git-reset-hard \
        git-stash integrar-a-main kill-ajeno kill-lsof-bloqueado kill-protegido launchctl-barrido \
        mensaje-dolar mergear-solo-po pkill-bloqueado pm-sesion-directa publicar-solo-dueno \
        question segundo-plano servidor-duplicado sesion-relevada sesion-solo-po skill-forzar-po \
        skill-instalada sleep-loop sleep-umbral status-solo-statuspy subagente-rol tope-servidores";
    assert_eq!(
        propias,
        esperadas
            .split(' ')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    );
}
