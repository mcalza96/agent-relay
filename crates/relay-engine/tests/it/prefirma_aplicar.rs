//! The presign hook of `registrar-pr` (replaces the Python tests of
//! `prefirma.aplicar`, `routing.marca_prefirma`, `texto_con_prefirma` and
//! `devolucion_prefirma`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_engine::prefirma_aplicar::{aplicar, marca, texto_con};
use relay_git::arbol::GitCli;
use relay_rules::presign::Salida;
use serde_json::json;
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
    fn epoch(&self) -> f64 {
        1000.0
    }
    fn cuando(&self) -> String {
        "2026-12-07T12:00:00-03:00".to_string()
    }
    fn despertar(&self, _: &str) {}
}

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

#[test]
fn la_marca_es_compacta_y_sin_chequeo_no_hay_marca() {
    assert_eq!(marca(&salida(0, 0, 0)), None);
    assert_eq!(marca(&salida(7, 0, 0)).as_deref(), Some("prefirma: ok"));
    assert_eq!(
        marca(&salida(7, 2, 0)).as_deref(),
        Some("prefirma: ok, 2 avisos")
    );
    assert_eq!(
        texto_con("  hola ", &salida(1, 0, 0)),
        "hola · prefirma: ok"
    );
    assert_eq!(texto_con("", &salida(1, 1, 0)), "prefirma: ok, 1 avisos");
    assert_eq!(texto_con("hola", &salida(0, 0, 0)), "hola");
}

#[test]
fn un_conflicto_devuelve_la_pr_al_pm_y_no_avisa_al_po() {
    let d = repo();
    let p = d.path();
    commit(p, "a.txt", "uno\n");
    git(p, &["checkout", "-qb", "pr"]);
    let head = commit(p, "a.txt", "pr\n");
    git(p, &["checkout", "-q", "main"]);
    let main = commit(p, "a.txt", "main\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let recibo = root.join(".lanzar/T-1--PM-x--1.delivery");
    // FUENTE-UNICA-R6 item 4: the presign gate reads the table row
    // (`estado_fila`), so the fixture projects the receipt (row + file),
    // like a real launch does.
    {
        let pid = relay_core::ids::PedidoId::nuevo("T-1--PM-x--1").unwrap();
        let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
        let datos = json!({"id": "T-1--PM-x--1", "status": "delivered",
                           "_sufijo": ".delivery",
                           "_ruta": recibo.to_string_lossy().to_string()});
        relay_log::registrar_recibo(
            &mut base,
            root,
            &pid,
            &datos,
            "2026-12-10T00:00:00Z",
            "dev-test",
            "prefirma-fixture/T-1--PM-x--1",
        )
        .unwrap();
    }
    let entry =
        json!({"id": "T-1--PM-x--1", "project": p.to_str().unwrap(), "base": main, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_head": head});

    let r = aplicar(root, &entry, &data, &GitCli, &Mundo).unwrap();
    assert!(r.is_none(), "a returned PR emits no notice");
    let pm = std::fs::read_to_string(root.join("PM-x.md")).unwrap();
    assert!(
        pm.contains("[bloqueo] prefirma: la PR #7 vuelve al PM; merge-tree: conflicto en a.txt"),
        "{pm}"
    );
    assert!(!root.join("PO.md").exists());
    // FUENTE-UNICA-R4: the prefirma stamp lands in the row, not a file.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("T-1--PM-x--1").unwrap();
    let docs = relay_log::mostrar_recibos(Some(&base), root, &[pid]).unwrap();
    let datos: serde_json::Value = docs
        .get("T-1--PM-x--1")
        .cloned()
        .flatten()
        .expect("projected receipt");
    assert!(
        datos["prefirma"]["detalles"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "{datos}"
    );
    assert_eq!(datos["status"], "delivered");
}

#[test]
fn una_devolucion_abre_obligacion_con_objeto_que_solo_cierra_el_hecho() {
    let d = repo();
    let p = d.path();
    commit(p, "a.txt", "uno\n");
    git(p, &["checkout", "-qb", "pr"]);
    let head = commit(p, "a.txt", "pr\n");
    git(p, &["checkout", "-q", "main"]);
    let main = commit(p, "a.txt", "main\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let recibo = root.join(".lanzar/T-1--PM-x--1.delivery");
    std::fs::write(&recibo, r#"{"id": "T-1--PM-x--1", "status": "delivered"}"#).unwrap();
    let entry =
        json!({"id": "T-1--PM-x--1", "project": p.to_str().unwrap(), "base": main, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_repo": "owner/app", "pr_head": head});

    let r = aplicar(root, &entry, &data, &GitCli, &Mundo).unwrap();
    assert!(r.is_none(), "a returned PR emits no notice");
    let pm = std::fs::read_to_string(root.join("PM-x.md")).unwrap();
    assert!(
        pm.contains("[bloqueo] prefirma: la PR #7 vuelve al PM; merge-tree: conflicto en a.txt"),
        "{pm}"
    );

    let base = relay_log::conectar(&relay_log::ruta_db(root)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1, "{filas:?}");
    let e = filas.into_iter().next().unwrap();
    assert_eq!(e.para, "PM-x");
    assert_eq!(e.de, "registrar-pr");
    assert_eq!(
        e.objeto.as_deref(),
        Some(format!("pr:owner/app#7@{head}").as_str())
    );

    // The ack only marks the message read: the obligation stays open until
    // the PR moves.
    let buzon = relay_notify::mailbox::Mailbox::new(root, "PM-x").expect("mailbox");
    let ids: Vec<String> = buzon
        .messages()
        .expect("messages")
        .into_iter()
        .map(|m| m.id)
        .collect();
    buzon
        .ack(&ids, "2026-12-07T12:01:00-03:00", "PM-x")
        .expect("ack");
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1
    );
    assert_eq!(
        relay_log::compromiso::movimiento(&base, &e).expect("q"),
        relay_log::compromiso::Movimiento::Quieto
    );
}

#[test]
fn sin_hallazgos_devuelve_la_salida_para_el_aviso() {
    let d = repo();
    let p = d.path();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let entry = json!({"id": "T-2--PM-x--1", "project": p.to_str().unwrap(), "base": base});
    let r = aplicar(
        inbox.path(),
        &entry,
        &json!({"pr": 8, "pr_head": head}),
        &GitCli,
        &Mundo,
    )
    .unwrap()
    .unwrap();
    assert!(r.ok && r.devoluciones.is_empty());
}
