//! Per-test gate notices (GATE-INFORME-TESTS): the PO learns which tests
//! are slow or flaky, once per test, only with data and only over the
//! thresholds of `[gate_tests]`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::aviso_tests;
use relay_engine::daemon::Avisar;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Recorded PO notices: `(po, ticket, event, text)`.
#[derive(Default)]
struct Graba {
    avisos: Vec<(String, String, String, String)>,
}

impl Avisar for Graba {
    fn avisar(
        &mut self,
        _raiz: &Path,
        po: &str,
        ticket: &str,
        evento: Option<&str>,
        texto: &str,
        _cuando: &str,
    ) {
        self.avisos.push((
            po.to_string(),
            ticket.to_string(),
            evento.unwrap_or("").to_string(),
            texto.to_string(),
        ));
    }
}

const CUANDO: &str = "2026-12-14 12:00 +0000";

struct Mundo {
    _d: tempfile::TempDir,
    repo: PathBuf,
    gestion: PathBuf,
    inbox: PathBuf,
}

fn mundo() -> Mundo {
    let d = tempfile::tempdir().unwrap();
    let repo = d.path().join("demo");
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    let gestion = d.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".relay")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    Mundo {
        _d: d,
        repo,
        gestion,
        inbox,
    }
}

fn ahora() -> f64 {
    relay_core::tiempo::parsear_iso("2026-12-14T12:00:00Z").unwrap()
}

fn fila(tree: &str, pruebas: Value, fallos: Value) -> Value {
    json!({
        "proyecto": "demo",
        "modo": "completa",
        "inicio": "2026-12-13T10:00:00Z",
        "tree": tree,
        "sha": tree,
        "etapa": "mergear",
        "duracion_s": 100,
        "espera_s": 5,
        "suite_s": 90.0,
        "preparacion_s": 10.0,
        "tests": {"corridos": 2, "fallidos": 1, "errores": 0, "saltados": 0},
        "pruebas": pruebas,
        "fallos": fallos,
    })
}

fn wobbly(estado: &str) -> Value {
    json!({"nombre": "suite::wobbly", "segundos": 0.5, "estado": estado, "flaky": 0})
}

fn registrar(m: &Mundo, row: &Value) {
    let mut base = relay_log::conectar(&relay_log::ruta_db(&m.inbox)).unwrap();
    relay_log::gate::registrar(&mut base, row).unwrap();
}

fn pasar(m: &Mundo, g: &mut Graba) -> Vec<String> {
    let base = relay_log::conectar(&relay_log::ruta_db(&m.inbox)).unwrap();
    aviso_tests::pasar(
        &base,
        &m.inbox,
        &m.repo.to_string_lossy(),
        &m.gestion.to_string_lossy(),
        ahora(),
        CUANDO,
        g,
    )
}

/// A test that fails in one run and passes in another over the same tree
/// notifies the PO once, with its per-test object; the open commitment
/// silences the next pass.
#[test]
fn flaky_notifies_once_then_the_open_commitment_silences() {
    let m = mundo();
    registrar(
        &m,
        &fila("tree1", json!([wobbly("fallo")]), json!(["suite > wobbly"])),
    );
    registrar(
        &m,
        &fila(
            "tree1",
            json!([wobbly("ok"), {"nombre": "suite::fast", "segundos": 0.1, "estado": "ok", "flaky": 0}]),
            json!([]),
        ),
    );
    let mut g = Graba::default();
    let lineas = pasar(&m, &mut g);
    assert_eq!(g.avisos.len(), 1, "{lineas:?}");
    let (po, ticket, evento, texto) = &g.avisos[0];
    assert!(!po.is_empty());
    assert!(texto.contains("[encargo]"), "{texto}");
    assert!(texto.contains("suite::wobbly"), "{texto}");
    assert!(
        texto.contains("--objeto test:demo:suite::wobbly"),
        "{texto}"
    );
    assert_eq!(evento, "tests-informe");
    assert!(ticket.contains("test:demo:suite::wobbly"), "{ticket}");

    // No repeat while its encargo is open.
    let mut g2 = Graba::default();
    let lineas2 = pasar(&m, &mut g2);
    assert!(g2.avisos.is_empty(), "{lineas2:?}");
}

/// Thresholds rule: a silenced flaky kind and a high slow share send
/// nothing, even with flaky data in the window.
#[test]
fn thresholds_silence_the_notice() {
    let m = mundo();
    std::fs::write(
        m.repo.join(".agent-relay").join("proyecto.toml"),
        "[gate_tests]\nnotify_flaky = false\nslow_share_pct = 99.0\n",
    )
    .unwrap();
    registrar(
        &m,
        &fila("tree1", json!([wobbly("fallo")]), json!(["suite > wobbly"])),
    );
    registrar(&m, &fila("tree1", json!([wobbly("ok")]), json!([])));
    let mut g = Graba::default();
    let lineas = pasar(&m, &mut g);
    assert!(g.avisos.is_empty(), "{lineas:?}");
}

/// No JUnit data in the window: `sin dato` stays silent, never estimated.
#[test]
fn without_junit_nothing_goes_out() {
    let m = mundo();
    registrar(
        &m,
        &json!({
            "proyecto": "demo",
            "modo": "completa",
            "inicio": "2026-12-13T10:00:00Z",
            "tree": "tree1",
            "motivo": "sin-resultados",
        }),
    );
    let mut g = Graba::default();
    let lineas = pasar(&m, &mut g);
    assert!(g.avisos.is_empty(), "{lineas:?}");
    assert!(lineas.is_empty(), "{lineas:?}");
}
