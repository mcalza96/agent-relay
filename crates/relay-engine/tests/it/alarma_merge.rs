//! The red-merge alarm world (`alarma_merge`): which base the attribution
//! runs on. Replaces the Python sync-only and old-base cases of
//! `test_atribucion_viva` (G-1982, G-2236, ...).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::git::correr as git;
use relay_engine_entrega::alarma_merge::MundoAlarma;
use relay_gate::cola::Entrada;
use serde_json::json;
use std::path::Path;

fn commit(dir: &Path, n: &str) -> String {
    std::fs::write(dir.join(n), n).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", n]);
    git(dir, &["rev-parse", "HEAD"])
}

fn fila(extra: serde_json::Value) -> Entrada {
    let mut v = json!({"id": "G-1", "tipo": "merge", "estado": "rojo"});
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(v).unwrap()
}

#[test]
fn the_gate_base_wins_and_an_old_base_is_recomputed_against_the_fusion() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    relay_core::testkit::repo::iniciar(p).unwrap();
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    let comun = commit(p, "a");
    let main = commit(p, "b");
    git(p, &["update-ref", "refs/remotes/origin/main", &main]);
    git(p, &["checkout", "-q", "-b", "pr", &comun]);
    let fusion = commit(p, "c");

    let con_gate = fila(json!({"gate_base": "g", "base": main, "fusion": fusion}));
    assert_eq!(MundoAlarma::base(&con_gate, p).unwrap(), "g");
    let vieja = fila(json!({"base": main, "fusion": fusion}));
    assert_eq!(MundoAlarma::base(&vieja, p).unwrap(), comun);
    let sin_base = fila(json!({"fusion": fusion}));
    assert_eq!(MundoAlarma::base(&sin_base, p).unwrap(), comun);
    assert_eq!(MundoAlarma::base(&fila(json!({})), p).unwrap(), main);
}
