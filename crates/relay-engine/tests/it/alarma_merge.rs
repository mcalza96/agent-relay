//! The red-merge alarm world (`alarma_merge`): which base the attribution
//! runs on. Replaces the Python sync-only and old-base cases of
//! `test_atribucion_viva` (G-1982, G-2236, ...).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::alarma_merge::MundoAlarma;
use relay_gate::cola::Entrada;
use serde_json::json;
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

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
    git(p, &["init", "-q", "-b", "main"]);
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

/// `cola.reencola_espera` reads the gate book of the project: a wait whose
/// main still fails its test stays; without that failure it goes back to
/// the queue. Replaces `test_rojo_atribuido.EsperaTest`. The book is now
/// append-only events, so the two halves run as two scenarios.
fn escenario_espera(con_rojo: bool) -> (tempfile::TempDir, std::path::PathBuf, String) {
    use relay_gate::cola::Nuevo;
    use relay_gate::cola_io;
    let d = tempfile::tempdir().unwrap();
    let (p, g) = (d.path().join("app"), d.path().join("gestion"));
    std::fs::create_dir_all(g.join(".sesiones")).unwrap();
    std::fs::create_dir_all(&p).unwrap();
    git(&p, &["init", "-q", "-b", "main"]);
    git(&p, &["config", "user.email", "t@t"]);
    git(&p, &["config", "user.name", "t"]);
    let main = commit(&p, "a");
    git(&p, &["update-ref", "refs/remotes/origin/main", &main]);
    if con_rojo {
        let arbol = git(&p, &["rev-parse", "HEAD^{tree}"]);
        let rojo = json!({"proyecto": "app", "resultado": "rojo", "modo": "completa", "tree": arbol,
                          "tests": {"corridos": 1}, "fallos": ["t::a"]});
        relay_log::gate::record_at(&g, &rojo).unwrap();
    }
    let n = Nuevo {
        proyecto: p.display().to_string(),
        nombre: "app".into(),
        sha: Some("abc".into()),
        tipo: "merge".into(),
        head: Some("abc".into()),
        pr: Some(7),
        ticket: Some("T-7".into()),
        clase: None,
        quien: Some("PM-x".into()),
        etapa: Some("merge".into()),
        extra: serde_json::Map::new(),
        ahora_ts: 1.0,
        ahora_iso: "t0".into(),
    };
    let id = cola_io::enqueue(&g, n, "t0").unwrap().fila.id;
    cola_io::wait(&g, &id, "viejo", vec!["t::a".into()], "t1").unwrap();
    (d, g, id)
}

#[test]
fn a_wait_returns_only_when_the_book_no_longer_fails_its_test_on_main() {
    use relay_gate::cola_io;
    let (_d, g, _id) = escenario_espera(true);
    assert_eq!(
        relay_engine::alarma_merge::reencolar_espera(&g, None).unwrap(),
        Vec::<String>::new()
    );
    let (_d2, g2, id2) = escenario_espera(false);
    assert_eq!(
        relay_engine::alarma_merge::reencolar_espera(&g2, None).unwrap(),
        vec![id2]
    );
    assert_eq!(cola_io::leer(&g2).unwrap()[0].estado, "encolado");
}
