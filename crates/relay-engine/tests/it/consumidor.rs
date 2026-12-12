//! The consumer event (`consumidor::asegurar`) over a temporary root and a
//! fake machine. Replaces the Python tests of `core.consumer.asegurar`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::consumidor::{asegurar, ruta, Evento, Maquina, Resultado};
use std::cell::RefCell;
use std::path::Path;

#[derive(Default)]
struct Falsa {
    ahora: f64,
    vivos: Vec<i32>,
    matados: RefCell<Vec<i32>>,
    lanzados: RefCell<Vec<Vec<String>>>,
}

impl Maquina for Falsa {
    fn epoch(&self) -> f64 {
        self.ahora
    }
    fn vivo(&self, pid: i32) -> bool {
        self.vivos.contains(&pid)
    }
    fn matar(&self, pid: i32) {
        self.matados.borrow_mut().push(pid);
    }
    fn lanzar(&self, argv: &[String], _env: &[(String, String)], _cwd: &Path) -> bool {
        self.lanzados.borrow_mut().push(argv.to_vec());
        true
    }
    fn yo(&self) -> u32 {
        1
    }
}

fn evento<'a>(raiz: &'a Path, argv: &'a [String]) -> Evento<'a> {
    Evento {
        nombre: "gate-drenador",
        raiz,
        argv,
        log: None,
        env: &[],
        candado: None,
    }
}

fn log(raiz: &Path) -> String {
    std::fs::read_to_string(ruta(raiz, "gate-drenador", "log")).unwrap_or_default()
}

#[test]
fn without_a_lease_it_launches_and_bumps_the_generation() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let argv = vec!["/bin/true".to_string()];
    let m = Falsa::default();
    assert_eq!(asegurar(&evento(d.path(), &argv), &m), Resultado::Lanza(1));
    assert_eq!(asegurar(&evento(d.path(), &argv), &m), Resultado::Lanza(2));
    assert_eq!(m.lanzados.borrow().len(), 2);
    assert!(log(d.path()).contains("lanza g=2"));
}

#[test]
fn a_live_lease_in_force_is_busy_and_launches_nothing() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let plazo = ruta(d.path(), "gate-drenador", "plazo");
    std::fs::write(&plazo, r#"{"pid": 77, "inicio": 0, "fin": 500}"#).unwrap();
    let argv = vec!["/bin/true".to_string()];
    let m = Falsa {
        ahora: 100.0,
        vivos: vec![77],
        ..Falsa::default()
    };
    assert_eq!(
        asegurar(&evento(d.path(), &argv), &m),
        Resultado::Ocupado(1)
    );
    assert!(m.lanzados.borrow().is_empty());
    assert!(log(d.path()).contains("ocupado g=1"));
}

#[test]
fn an_expired_live_owner_is_killed_and_relieved() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let plazo = ruta(d.path(), "gate-drenador", "plazo");
    std::fs::write(&plazo, r#"{"pid": 77, "inicio": 0, "fin": 50}"#).unwrap();
    let argv = vec!["/bin/true".to_string()];
    let m = Falsa {
        ahora: 100.0,
        vivos: vec![77],
        ..Falsa::default()
    };
    assert_eq!(
        asegurar(&evento(d.path(), &argv), &m),
        Resultado::Relevo(1, "plazo vencido")
    );
    assert_eq!(*m.matados.borrow(), vec![77]);
    assert_eq!(m.lanzados.borrow().len(), 1);
    assert!(log(d.path()).contains("relevo g=1 (plazo vencido)"));
}

#[test]
fn code_from_a_dev_worktree_is_refused() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let raiz = d.path().join("ses");
    let wt = d.path().join("wt");
    let gd = d.path().join("gitdir");
    std::fs::create_dir_all(&raiz).unwrap();
    std::fs::create_dir_all(wt.join("bin")).unwrap();
    std::fs::create_dir_all(&gd).unwrap();
    std::fs::write(gd.join("scrum-dev.json"), "{}").unwrap();
    std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gd.display())).unwrap();
    std::fs::write(wt.join("bin/relay"), "").unwrap();
    let argv = vec![wt.join("bin/relay").to_string_lossy().into_owned()];
    let m = Falsa::default();
    let r = asegurar(&evento(&raiz, &argv), &m);
    assert!(
        matches!(r, Resultado::Negado(ref t) if t.starts_with("negado: código de worktree de dev")),
        "{r:?}"
    );
    assert!(m.lanzados.borrow().is_empty());
}

#[test]
fn a_missing_root_is_invalid() {
    let argv = vec!["/bin/true".to_string()];
    let m = Falsa::default();
    assert_eq!(
        asegurar(&evento(Path::new("/no/existe/x"), &argv), &m),
        Resultado::RaizInvalida
    );
}
