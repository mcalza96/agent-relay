//! The presign hook of `registrar-pr` (replaces the Python tests of
//! `prefirma.aplicar`, `routing.marca_prefirma`, `texto_con_prefirma` and
//! `devolucion_prefirma`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::testkit::EntornoFalso;
use relay_core::testkit::repo::git::run as git;
use relay_engine_entrega::prefirma_aplicar::{aplicar, marca, marca_de_recibo, Presign};
use relay_git::arbol::{Git, GitCli};
use relay_git::Error;
use relay_rules::presign::Salida;
use serde_json::json;
use std::path::Path;

fn salida(detalles: usize, avisos: usize, devoluciones: usize) -> Salida {
    let v = |n: usize, p: &str| (0..n).map(|i| format!("{p}{i}")).collect();
    Salida {
        ok: devoluciones == 0,
        detalles: v(detalles, "d"),
        avisos: v(avisos, "a"),
        devoluciones: v(devoluciones, "x"),
    }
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
    relay_core::testkit::repo::init(d.path()).unwrap();
    d
}

#[test]
fn la_marca_es_compacta_y_sin_chequeo_no_hay_marca() {
    let marca = |d, a| marca(&Presign::Checked(salida(d, a, 0)));
    assert_eq!(marca(0, 0), None);
    assert_eq!(marca(7, 0).as_deref(), Some("prefirma: ok"));
    assert_eq!(marca(7, 2).as_deref(), Some("prefirma: ok, 2 avisos"));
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
        relay_log::importar_recibo(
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

    let r = aplicar(root, &entry, &data, &GitCli, &entorno()).unwrap();
    assert!(r.is_none(), "a returned PR emits no notice");
    let pm = std::fs::read_to_string(root.join("PM-x.md")).unwrap();
    assert!(
        pm.contains(
            "[bloqueo] prefirma: la PR #7 vuelve al supervisor; merge-tree: conflicto en a.txt"
        ),
        "{pm}"
    );
    assert!(!root.join("PO.md").exists());
    // PREFIRMA-MARCA-TRAS-DEVOLUCION: a returned PR leaves NO presign mark on
    // the receipt; the delayed signature request reads it back and must not
    // skip the presign for a PR that already went to its PM.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("T-1--PM-x--1").unwrap();
    let docs = relay_log::mostrar_recibos(Some(&base), root, &[pid]).unwrap();
    let datos: serde_json::Value = docs
        .get("T-1--PM-x--1")
        .cloned()
        .flatten()
        .expect("projected receipt");
    assert_eq!(datos["prefirma"]["devuelta"], head, "{datos}");
    assert!(datos["prefirma"].get("detalles").is_none(), "{datos}");
    assert_eq!(marca_de_recibo(&datos), None, "{datos}");
    assert_eq!(datos["status"], "delivered");
}

#[test]
fn una_marca_de_un_head_anterior_no_sobrevive_a_la_devolucion() {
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
    // The receipt already carries the presign mark of an earlier head,
    // projected like a real launch does (row + file).
    {
        let pid = relay_core::ids::PedidoId::nuevo("T-1--PM-x--1").unwrap();
        let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
        let datos = json!({"id": "T-1--PM-x--1", "status": "delivered",
                           "_sufijo": ".delivery",
                           "_ruta": recibo.to_string_lossy().to_string(),
                           "pr_head": "earlier",
                           "prefirma": {"head": "earlier", "detalles": ["d0"], "avisos": []}});
        relay_log::importar_recibo(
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
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("T-1--PM-x--1").unwrap();
    let antes = relay_log::mostrar_recibos(Some(&base), root, std::slice::from_ref(&pid))
        .unwrap()
        .get("T-1--PM-x--1")
        .cloned()
        .flatten()
        .expect("projected receipt");
    assert_eq!(
        marca_de_recibo(&antes).as_deref(),
        Some("prefirma: ok"),
        "{antes}"
    );
    let entry =
        json!({"id": "T-1--PM-x--1", "project": p.to_str().unwrap(), "base": main, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_head": head});

    let r = aplicar(root, &entry, &data, &GitCli, &entorno()).unwrap();
    assert!(r.is_none(), "a returned PR emits no notice");

    let docs = relay_log::mostrar_recibos(Some(&base), root, &[pid]).unwrap();
    let datos: serde_json::Value = docs
        .get("T-1--PM-x--1")
        .cloned()
        .flatten()
        .expect("projected receipt");
    assert_eq!(datos["prefirma"]["devuelta"], head, "{datos}");
    assert!(datos["prefirma"].get("detalles").is_none(), "{datos}");
    assert_eq!(marca_de_recibo(&datos), None, "{datos}");
    assert_eq!(datos["status"], "delivered");
}

#[test]
fn la_devolucion_no_se_repite_para_el_mismo_head() {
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
    {
        let pid = relay_core::ids::PedidoId::nuevo("T-1--PM-x--1").unwrap();
        let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
        let datos = json!({"id": "T-1--PM-x--1", "status": "delivered",
                           "_sufijo": ".delivery",
                           "_ruta": recibo.to_string_lossy().to_string(),
                           "prefirma": {"detalles": ["d0"], "avisos": []}});
        relay_log::importar_recibo(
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
    let devoluciones = |root: &Path| {
        std::fs::read_to_string(root.join("PM-x.md"))
            .unwrap_or_default()
            .matches("[bloqueo] prefirma:")
            .count()
    };
    let eventos = |root: &Path| -> i64 {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(root)).unwrap();
        base.query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = 'T-1--PM-x--1'",
            [],
            |f| f.get(0),
        )
        .unwrap()
    };

    let r = aplicar(root, &entry, &data, &GitCli, &entorno()).unwrap();
    assert!(r.is_none(), "a returned PR emits no notice");
    assert_eq!(devoluciones(root), 1);
    let tras_primera = eventos(root);

    // The second pass over the same head (even with the caller's original
    // data, which carries no return record) must not re-run the presign,
    // resend the return or write a new receipt event.
    let r = aplicar(root, &entry, &data, &GitCli, &entorno()).unwrap();
    assert!(r.is_none(), "a returned PR emits no notice");
    assert_eq!(devoluciones(root), 1, "the return is sent once per head");
    assert_eq!(eventos(root), tras_primera, "no new receipt event");

    let base = relay_log::connect_if_present(&relay_log::ruta_db(root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("T-1--PM-x--1").unwrap();
    let docs = relay_log::mostrar_recibos(Some(&base), root, &[pid]).unwrap();
    let datos: serde_json::Value = docs
        .get("T-1--PM-x--1")
        .cloned()
        .flatten()
        .expect("projected receipt");
    assert_eq!(datos["prefirma"]["devuelta"], head, "{datos}");
    assert_eq!(marca_de_recibo(&datos), None, "{datos}");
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

    let r = aplicar(root, &entry, &data, &GitCli, &entorno()).unwrap();
    assert!(r.is_none(), "a returned PR emits no notice");
    let pm = std::fs::read_to_string(root.join("PM-x.md")).unwrap();
    assert!(
        pm.contains(
            "[bloqueo] prefirma: la PR #7 vuelve al supervisor; merge-tree: conflicto en a.txt"
        ),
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
        &entorno(),
    )
    .unwrap()
    .unwrap();
    let Presign::Checked(r) = r else {
        panic!("{r:?}");
    };
    assert!(r.ok && r.devoluciones.is_empty());
}

/// Real git whose net diff fails.
struct SinDiff;

impl Git for SinDiff {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, Error> {
        if args.starts_with(&["diff", "--unified=3"]) {
            return Err(Error::Git {
                args: args.join(" "),
                detalle: "transient".to_string(),
            });
        }
        GitCli.correr(repo, args)
    }
}

// PREFIRMA-DIFF-NETO: a git failure neither approves nor returns the PR. It
// drops the mark of the earlier head, tells the signer it is not verified,
// and the next pass over the same head checks again.
#[test]
fn a_git_failure_is_told_as_not_verified_and_checked_again() {
    let d = repo();
    let p = d.path();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let id = "T-1--PM-x--1";
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let mut con = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let datos = json!({"id": id, "status": "delivered", "_sufijo": ".delivery",
                       "_ruta": root.join(format!(".lanzar/{id}.delivery")).to_string_lossy(),
                       "pr_head": head,
                       "prefirma": {"head": "earlier", "detalles": ["d0"], "avisos": []}});
    relay_log::importar_recibo(
        &mut con,
        root,
        &pid,
        &datos,
        "2026-12-10T00:00:00Z",
        "dev-test",
        "prefirma-fixture/T-1--PM-x--1",
    )
    .unwrap();
    let recibo = || relay_engine_base::receipt_base::show(root, id).unwrap();
    assert_eq!(marca_de_recibo(&recibo()), None, "a mark of another head");

    let entry = json!({"id": id, "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_repo": "o/r", "pr_head": head});
    let r = aplicar(root, &entry, &data, &SinDiff, &entorno()).unwrap();
    assert!(matches!(r, Some(Presign::Unverified(_))), "{r:?}");
    let m = marca(&r.unwrap()).unwrap();
    assert!(m.starts_with("prefirma: not verified (git diff"), "{m}");
    assert!(recibo().get("prefirma").is_none(), "{}", recibo());
    assert!(!root.join("PM-x.md").exists(), "nothing returned to the PM");

    let r = aplicar(root, &entry, &data, &GitCli, &entorno()).unwrap();
    assert!(matches!(r, Some(Presign::Checked(_))), "{r:?}");
    assert_eq!(marca_de_recibo(&recibo()).as_deref(), Some("prefirma: ok"));

    // The signature request carries the failure, never an "ok".
    let otro = tempfile::tempdir().unwrap();
    relay_engine_entrega::aviso_pr::avisar(&relay_engine_entrega::aviso_pr::Aviso {
        root: otro.path(),
        entry: &entry,
        data: &data,
        git: &SinDiff,
        entorno: &entorno(),
        prefirma: None,
    })
    .unwrap()
    .expect("the signer is told");
    let buzones: String = std::fs::read_dir(otro.path())
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    assert!(buzones.contains("prefirma: not verified"), "{buzones}");
    assert!(!buzones.contains("prefirma: ok"), "{buzones}");
}

fn entorno() -> EntornoFalso {
    EntornoFalso {
        destinos: vec!["PO".to_string()],
        ..EntornoFalso::default()
    }
}
