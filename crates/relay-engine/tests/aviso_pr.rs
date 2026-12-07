//! The «PR listo» notice of `registrar-pr` (replaces the Python tests of
//! `register._avisar_pr_al_po`, `parte_candados`, `encargo_candados`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_engine::aviso_pr::{avisar, Aviso};
use relay_git::arbol::GitCli;
use relay_rules::presign::Salida;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

struct Mundo;

impl Entorno for Mundo {
    fn destinos(&self, _: &str, _: Option<&str>, _: Option<u64>) -> Vec<String> {
        vec!["PO".to_string()]
    }
    fn asistente(&self) -> String {
        "asistente".to_string()
    }
    fn ventana_s(&self) -> f64 {
        60.0
    }
    fn ahora(&self) -> f64 {
        1000.0
    }
    fn cuando(&self) -> String {
        "2026-12-07T12:00:00-03:00".to_string()
    }
    fn despertar(&self, _: &str) {}
}

#[allow(dead_code)]
fn salida(detalles: usize, avisos: usize, devoluciones: usize) -> Salida {
    let v = |n: usize, p: &str| (0..n).map(|i| format!("{p}{i}")).collect();
    Salida {
        ok: devoluciones == 0,
        detalles: v(detalles, "d"),
        avisos: v(avisos, "a"),
        devoluciones: v(devoluciones, "x"),
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn commit(repo: &Path, archivo: &str, texto: &str) -> String {
    let ruta = repo.join(archivo);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", archivo]);
    git(repo, &["rev-parse", "HEAD"])
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "user.email", "t@t"]);
    git(d.path(), &["config", "user.name", "t"]);
    d
}

fn buzones(root: &Path) -> String {
    let mut out = String::new();
    for e in std::fs::read_dir(root).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "md") {
            out.push_str(&format!("== {}\n", e.file_name().to_string_lossy()));
            out.push_str(&std::fs::read_to_string(e.path()).unwrap());
        }
    }
    out
}

fn llamar(root: &Path, entry: &Value, data: &Value) -> Option<String> {
    avisar(&Aviso {
        root,
        entry,
        data,
        git: &GitCli,
        entorno: &Mundo,
    })
    .unwrap()
}

#[test]
fn avisa_una_vez_por_head() {
    let d = repo();
    let p = d.path();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-9--PM-x--1", "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 9, "pr_head": head, "pr_repo": "o/r"});
    let primero = llamar(root, &entry, &data);
    let texto = buzones(root);
    assert!(primero.is_some(), "{texto}");
    assert!(texto.contains("[encargo] PR #9"), "{texto}");
    assert!(texto.contains(&format!("[pr:o/r#9@{head}]")), "{texto}");
    assert!(texto.contains("(pedido T-9--PM-x--1,)"), "{texto}");
    assert_eq!(
        llamar(root, &entry, &data),
        None,
        "same head: no second notice"
    );
    assert_eq!(buzones(root), texto);
}

#[test]
fn un_assert_borrado_pide_candados_al_pm() {
    let d = repo();
    let p = d.path();
    let base = commit(
        p,
        "tests/test_a.py",
        "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n",
    );
    let head = commit(p, "tests/test_a.py", "def test_a():\n    assert 1 == 1\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-8--PM-x--1", "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 8, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(root, &entry, &data).is_some());
    let texto = buzones(root);
    assert!(texto.contains("candados: "), "{texto}");
    assert!(
        texto.contains(&format!("aprobar --pr 8 --sha {head} --candados-ok")),
        "{texto}"
    );
    assert!(
        texto.contains("--pide candados-ok --ticket T-8--PM-x--1"),
        "{texto}"
    );
    assert!(
        texto.contains("--reemplazo tests/test_a.py::assert 2 == 2"),
        "{texto}"
    );
}

#[test]
fn con_candados_ok_no_se_pide_nada() {
    let d = repo();
    let p = d.path();
    let base = commit(
        p,
        "tests/test_a.py",
        "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n",
    );
    let head = commit(p, "tests/test_a.py", "def test_a():\n    assert 1 == 1\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-7--PM-x--1", "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_head": head, "pr_repo": "o/r", "candados_ok": "M-1: ok"});
    assert!(llamar(root, &entry, &data).is_some());
    assert!(!buzones(root).contains("candados"), "{}", buzones(root));
}

/// Port of `test_candados_registro_main`: an assert rewritten on main and
/// brought into the PR by a sync is not the PR's deletion, so no candados.
#[test]
fn un_assert_que_trae_main_por_sync_no_pide_candados() {
    let d = repo();
    let p = d.path();
    commit(p, "tests/test_a.py", "def test_a():\n    assert x == 1\n");
    let main1 = commit(p, "tests/test_b.py", "def test_b():\n    assert z == 2\n");
    git(p, &["checkout", "-q", "-b", "pr"]);
    commit(
        p,
        "tests/test_nuevo.py",
        "def test_nuevo():\n    assert n == 3\n",
    );
    git(p, &["checkout", "-q", "main"]);
    let main2 = commit(p, "tests/test_b.py", "def test_b():\n    assert z != 0\n");
    git(p, &["update-ref", "refs/remotes/origin/main", &main2]);
    git(p, &["checkout", "-q", "pr"]);
    git(p, &["merge", "-q", "-m", "sync con main", "main"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-7--PM-x--1", "project": p.to_str().unwrap(), "base": main1, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(root, &entry, &data).is_some());
    let texto = buzones(root);
    assert!(!texto.contains("--pide candados-ok"), "{texto}");
    assert!(!texto.contains("candados: "), "{texto}");
}

/// Port of `test_tecnica_directa`: with `ui = false` the signature request
/// asks for the technical signature only; the policy itself is
/// `firmar.rs::politica_por_defecto_y_receta`.
#[test]
fn sin_ui_el_encargo_pide_solo_la_firma_tecnica_en_una_linea() {
    let d = repo();
    let p = d.path();
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(p.join(".agent-relay/proyecto.toml"), "ui = false\n").unwrap();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-6--PM-x--1", "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 6, "pr_head": head, "pr_repo": "o/r",
                      "project": p.to_str().unwrap(), "status": "delivered"});
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(root.join(".lanzar/T-6--PM-x--1.delivery"), data.to_string()).unwrap();
    assert!(llamar(root, &entry, &data).is_some());
    let texto = buzones(root);
    // Default roles: po and tecnica share one mailbox, so no separate aviso.
    assert_eq!(texto.matches("[encargo] PR #6").count(), 1, "{texto}");
    assert!(texto.contains("firma tecnica"), "{texto}");
    assert!(!texto.contains("firma po"), "{texto}");
    assert!(!texto.contains("[aviso]"), "{texto}");
    // Port of `test_avisos_cortos`: one line with head, PM, URL and token.
    let fila = texto
        .lines()
        .find(|l| l.contains("[encargo] PR #6"))
        .unwrap();
    for trozo in [
        &head[..12],
        "PM PM-x",
        "https://github.com/o/r/pull/6",
        &format!("[pr:o/r#6@{head}]"),
    ] {
        assert!(fila.contains(trozo), "{trozo}: {fila}");
    }
}

/// Port of `test_congela::test_aviso_de_linea_lista_cada_pedido`: a line PR
/// notice names every live request of the line (the single-request form is
/// `avisa_una_vez_por_head`).
#[test]
fn el_aviso_de_una_linea_nombra_cada_pedido_vivo() {
    let d = repo();
    let p = d.path();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    for id in ["L-1--PM-x--1", "L-2--PM-x--1"] {
        let rec = json!({"id": id, "linea": "L", "status": "delivered",
                         "project": p.to_str().unwrap()});
        std::fs::write(root.join(format!(".lanzar/{id}.delivery")), rec.to_string()).unwrap();
    }
    let entry = json!({"id": "L-1--PM-x--1", "linea": "L", "project": p.to_str().unwrap(),
                       "base": base, "pm": "PM-x"});
    let data = json!({"pr": 5, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(root, &entry, &data).is_some());
    let texto = buzones(root);
    assert!(
        texto.contains("(pedidos L-1--PM-x--1, L-2--PM-x--1)"),
        "{texto}"
    );
}
