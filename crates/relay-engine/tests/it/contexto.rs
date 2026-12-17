//! Freeze rules read from `decisiones/*.md` (`contexto::congelamientos`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::contexto::{congelado, congelamientos, demanda_de_barrido};
use std::collections::BTreeSet;

#[test]
fn a_line_with_a_multibyte_char_at_the_prefix_cut_does_not_panic() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let decisiones = dir.path().join("decisiones");
    std::fs::create_dir_all(&decisiones).unwrap_or_else(|e| panic!("mkdir: {e}"));
    // `Estadoñ` puts byte 7 inside `ñ`: slicing `[..7]` used to panic the planner.
    let texto = "Estadoñ: nada\nEstado: vigente\ncongela: scripts/a.py\ncongela-dueño: T-1\n";
    std::fs::write(decisiones.join("M-1.md"), texto).unwrap_or_else(|e| panic!("write: {e}"));
    let reglas = congelamientos(dir.path());
    assert_eq!(reglas.len(), 1);
    assert_eq!(reglas[0].globs, vec!["scripts/a.py".to_string()]);
    assert!(reglas[0].exentos.contains("T-1"));
}

/// Port of `test_congela_en_codigo` (registrar): a live freeze rejects a
/// ticket that touches it, its releaser is exempt, an expired one is ignored.
#[test]
fn a_live_freeze_rejects_except_its_releaser_and_an_expired_one_is_ignored() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let decisiones = dir.path().join("decisiones");
    std::fs::create_dir_all(&decisiones).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let vigente = "Estado: vigente\ncongela: scripts/core/*.py\ncongela-para: LIBERA-1\n";
    std::fs::write(decisiones.join("M-2.md"), vigente).unwrap_or_else(|e| panic!("write: {e}"));
    let caducada = "Estado: caducada\ncongela: scripts/otro.py\n";
    std::fs::write(decisiones.join("M-3.md"), caducada).unwrap_or_else(|e| panic!("write: {e}"));
    let reglas = congelamientos(dir.path());
    let toca = |a: &str| BTreeSet::from([a.to_string()]);
    let motivo = congelado(&reglas, &toca("scripts/core/x.py"), "T-1").unwrap_or_default();
    assert!(motivo.contains("M-2.md"), "{motivo}");
    assert!(motivo.contains("T-1 toca `scripts/core/x.py`"), "{motivo}");
    assert_eq!(
        congelado(&reglas, &toca("scripts/core/x.py"), "LIBERA-1"),
        None
    );
    assert_eq!(congelado(&reglas, &toca("scripts/otro.py"), "T-1"), None);
}

/// Port of `test_demanda_barrido.py` (sweep demand memo): a missing, foreign,
/// expired or stale memo means demand; a fresh memo reports its own value.
#[test]
fn a_missing_foreign_expired_or_stale_memo_means_demand() {
    use sha2::{Digest, Sha256};
    let base = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let memo = base.path().join("memo");
    std::fs::create_dir_all(&memo).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let gestion = base.path().join("gestion");
    std::fs::create_dir_all(&gestion).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let ruta = {
        let real = relay_core::fs::canonical(&gestion)
            .map(|c| c.to_string_lossy().into_owned())
            .unwrap_or_else(|_| gestion.to_string_lossy().into_owned());
        let mut hex = String::new();
        for b in Sha256::digest(real.as_bytes()) {
            hex.push_str(&format!("{b:02x}"));
        }
        memo.join(format!("{}.json", &hex[..24]))
    };
    let turno = 42;
    let ahora = 1_700_000_000.0;
    assert!(demanda_de_barrido(
        &memo,
        gestion.to_str().unwrap(),
        turno,
        Some(ahora)
    ));
    let memo_escribe = |gestion_val: &str, turno_val: i64, ts: f64, demanda: bool| {
        std::fs::write(
            &ruta,
            serde_json::json!({"gestion": gestion_val, "turno": turno_val, "ts": ts, "demanda": demanda}).to_string(),
        )
        .unwrap_or_else(|e| panic!("write: {e}"));
    };
    let real = relay_core::fs::canonical(&gestion)
        .map(|c| c.to_string_lossy().into_owned())
        .unwrap_or_else(|_| gestion.to_string_lossy().into_owned());
    memo_escribe(&real, turno, ahora, false);
    assert!(!demanda_de_barrido(
        &memo,
        gestion.to_str().unwrap(),
        turno,
        Some(ahora)
    ));
    memo_escribe(&real, turno, ahora, true);
    assert!(demanda_de_barrido(
        &memo,
        gestion.to_str().unwrap(),
        turno,
        Some(ahora)
    ));
    memo_escribe("/otra", turno, ahora, false);
    assert!(demanda_de_barrido(
        &memo,
        gestion.to_str().unwrap(),
        turno,
        Some(ahora)
    ));
    memo_escribe(&real, turno, ahora - 121.0, false);
    assert!(demanda_de_barrido(
        &memo,
        gestion.to_str().unwrap(),
        turno,
        Some(ahora)
    ));
    memo_escribe(&real, turno - 2, ahora, false);
    assert!(demanda_de_barrido(
        &memo,
        gestion.to_str().unwrap(),
        turno,
        Some(ahora)
    ));
    assert!(demanda_de_barrido(
        &memo,
        gestion.to_str().unwrap(),
        turno,
        None
    ));
}
