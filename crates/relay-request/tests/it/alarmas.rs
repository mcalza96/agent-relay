//! Merge alarms (`alarmas`) over a temporary gestion. Replaces the Python
//! tests of `approvals.alarma_merge_rojo` and `alarma_infra_interrumpida`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_avisos::envio::{self, Envio};
use relay_avisos::testkit::EntornoFalso;
use relay_gate::cola::{Entrada, Nuevo};
use relay_gate::cola_io;
use relay_notify::mailbox::Mailbox;
use relay_request::alarmas::{
    alarma_infra_interrumpida, alarma_merge_rojo, repo_de_pr, retirar_rojos_mergeados, Mundo,
};
use serde_json::Map;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

struct Prueba {
    env: EntornoFalso,
    gestion: PathBuf,
    veredicto: &'static str,
    main_hoy: &'static str,
    despertadas: RefCell<u32>,
}

impl Mundo for Prueba {
    fn entorno(&self) -> &dyn Entorno {
        &self.env
    }
    fn gestion(&self, _: &Entrada) -> PathBuf {
        self.gestion.clone()
    }
    fn atribuir(&self, _: &Entrada, _: &[String]) -> (String, String, String) {
        (self.veredicto.into(), "razón".into(), "m1".into())
    }
    fn main_actual(&self, _: &Entrada) -> Option<String> {
        Some(self.main_hoy.into())
    }
    fn despertar_cola(&self, _: &Path) {
        *self.despertadas.borrow_mut() += 1;
    }
    fn epoch_and_stamp(&self) -> (f64, String) {
        (2000.0, "t2".into())
    }
}

fn gestion() -> (tempfile::TempDir, PathBuf, Entrada) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("inbox");
    std::fs::create_dir_all(&root).unwrap();
    let n = Nuevo {
        proyecto: "/p/app".into(),
        nombre: "app".into(),
        sha: Some("abc".into()),
        tipo: "merge".into(),
        head: Some("abc".into()),
        pr: Some(7),
        ticket: Some("T-7".into()),
        clase: None,
        quien: Some("PM-x".into()),
        etapa: Some("merge".into()),
        extra: Map::new(),
        ahora_ts: 1.0,
        ahora_iso: "t0".into(),
    };
    let fila = cola_io::enqueue(d.path(), n, "t0").unwrap().fila;
    (d, root, fila)
}

fn sin_leer(root: &Path, buzon: &str) -> Vec<String> {
    Mailbox::new(root, buzon)
        .map(|m| m.messages().unwrap_or_default())
        .unwrap_or_default()
        .into_iter()
        .map(|m| m.text)
        .collect()
}

const H1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const H2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Receipt document with full launch identity, written through the single
/// writer: the object feed the alarm obligations read is exactly what the
/// live path records (never a raw `recibo.escrito` row).
fn doc(ticket: &str, pedido: &str, status: &str) -> serde_json::Value {
    serde_json::json!({
        "ticket": ticket, "branch": format!("dev/{pedido}"),
        "base": "cccccccccccccccccccccccccccccccccccccccc",
        "intento": "I-1", "session": "ses-1",
        "status": status, "commit": H1, "por": "test",
    })
}

/// One live receipt write under the inbox `root`.
fn escribir(root: &Path, pedido: &str, datos: &serde_json::Value) {
    let mut datos = datos.clone();
    if let Some(mapa) = datos.as_object_mut() {
        mapa.insert(
            "_ruta".to_string(),
            serde_json::json!(root
                .join(".lanzar")
                .join(format!("{pedido}.delivery"))
                .to_string_lossy()),
        );
    }
    let base = relay_log::conectar(&relay_log::ruta_db(root)).expect("db");
    let mut base = base;
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let n: i64 = base
        .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
        .expect("count");
    relay_log::registrar_recibo(
        &mut base,
        root,
        &id,
        &datos,
        "2026-12-12T00:00:00Z",
        "test",
        &format!("t-{n}"),
    )
    .expect("receipt write");
}

/// The merge-queue steps receipts never carry, through the typed writer.
fn merge_queue(root: &Path, pedido: &str) {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).expect("db");
    let mut base = base;
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let actor = relay_core::evento::Actor::nuevo("test").expect("actor");
    let en = relay_core::evento::Instante::nuevo("2026-12-12T00:00:00Z").expect("instant");
    for (k, evento) in [
        relay_core::evento::Evento::EncoladaMerge {
            pedido: id.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        relay_core::evento::Evento::Mergeada {
            pedido: id,
            actor: actor.clone(),
            en,
            nota: None,
        },
    ]
    .iter()
    .enumerate()
    {
        relay_log::registrar(&mut base, evento, &format!("m-{k}"), None).expect("typed event");
    }
}

/// Walk `pedido` to a delivery at `head` (PR fields stay out: a delivery
/// document never names the PR).
fn entregar(root: &Path, pedido: &str, head: &str) {
    for status in ["pending", "lanzado"] {
        escribir(root, pedido, &doc("T-7", pedido, status));
    }
    let mut d = doc("T-7", pedido, "en_gate");
    d["commit"] = serde_json::json!(head);
    escribir(root, pedido, &d);
}

/// Walk `pedido` from a delivery to an open PR.
fn abrir_pr(root: &Path, pedido: &str, pr: u64, head: &str, repo: &str) {
    let mut d = doc("T-7", pedido, "verified");
    d["commit"] = serde_json::json!(head);
    escribir(root, pedido, &d);
    let mut d = doc("T-7", pedido, "registrado");
    d["commit"] = serde_json::json!(head);
    d["pr"] = serde_json::json!(pr);
    d["pr_head"] = serde_json::json!(head);
    d["pr_repo"] = serde_json::json!(repo);
    escribir(root, pedido, &d);
}

/// Walk `pedido` from an open PR to a close.
fn cerrar(root: &Path, pedido: &str, pr: u64, head: &str, repo: &str) {
    let mut d = doc("T-7", pedido, "firmado");
    d["commit"] = serde_json::json!(head);
    d["pr"] = serde_json::json!(pr);
    d["pr_head"] = serde_json::json!(head);
    d["pr_repo"] = serde_json::json!(repo);
    escribir(root, pedido, &d);
    merge_queue(root, pedido);
    let mut d = doc("T-7", pedido, "closed");
    d["pr"] = serde_json::json!(pr);
    d["pr_head"] = serde_json::json!(head);
    d["pr_repo"] = serde_json::json!(repo);
    escribir(root, pedido, &d);
}

fn compromisos_abiertos(root: &Path) -> Vec<relay_log::compromiso::Encargo> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).expect("db");
    relay_log::compromiso::abiertos(&base).expect("rows")
}

/// Unread rows starting with `[bloqueo]`, in any of the test mailboxes.
fn rojos(root: &Path) -> Vec<String> {
    ["PM-x", "tecnica", "PO", "asistente"]
        .iter()
        .flat_map(|b| {
            Mailbox::new(root, b)
                .and_then(|m| m.messages())
                .unwrap_or_default()
        })
        .filter(|m| m.unread())
        .map(|m| m.text)
        .filter(|t| t.starts_with("[bloqueo]"))
        .collect()
}

/// A second gate row for the same PR and head (another attempt, another id).
/// Cloned, not enqueued: the queue dedups the same live request.
fn otra_fila(fila: &Entrada) -> Entrada {
    let mut f = fila.clone();
    f.id = format!("{}-reintento", fila.id);
    f
}

fn prueba(d: &Path, veredicto: &'static str, main_hoy: &'static str) -> Prueba {
    Prueba {
        env: entorno(),
        gestion: d.to_path_buf(),
        veredicto,
        main_hoy,
        despertadas: RefCell::new(0),
    }
}

const DETALLE: &str = "rojo · tests fallidos: a.B > t1";
const INFRA: &str = "sin-resultados: junit vacío";

/// Stamp the claimed-row start the run log derives from: with the
/// fixture sha (`abc`), the derived name is `abc-20261213023934.log`.
fn con_inicio(mut fila: Entrada) -> Entrada {
    fila.resto.insert(
        "inicio".into(),
        serde_json::json!("2026-12-13T02:39:34-03:00"),
    );
    fila
}

/// The run-log path derived for a `con_inicio` fixture row.
fn ruta_log_esperada(gestion: &Path) -> String {
    gestion
        .join(".sesiones")
        .join("gate-logs")
        .join("abc-20261213023934.log")
        .display()
        .to_string()
}

/// Create the derived log file of a `con_inicio` fixture row: the notice
/// cites it only because it exists.
fn crear_log_derivado(gestion: &Path) {
    let ruta = PathBuf::from(ruta_log_esperada(gestion));
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(&ruta, "").unwrap();
}

#[test]
fn a_red_main_already_has_waits_without_asking_the_pm() {
    let (d, root, mut fila) = gestion();
    fila.resto.insert("fusion".into(), serde_json::json!("abc"));
    let fila = con_inicio(fila);
    crear_log_derivado(d.path());
    let m = prueba(d.path(), "main-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.starts_with("[bloqueo] #7 main rojo, en espera"), "{t}");
    assert!(t.contains(&ruta_log_esperada(d.path())), "{t}");
    let p = cola_io::leer(d.path()).unwrap().remove(0);
    assert_eq!(p.estado, "espera");
    assert_eq!(p.espera_main_sha.as_deref(), Some("m1"));
    assert_eq!(*m.despertadas.borrow(), 1);
    assert!(sin_leer(&root, "PM-x").is_empty());
    assert!(alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .is_none());
}

#[test]
fn an_infra_red_main_that_moved_requeues_the_pr() {
    let (d, root, mut fila) = gestion();
    fila.resto.insert("fusion".into(), serde_json::json!("abc"));
    let fila = con_inicio(fila);
    crear_log_derivado(d.path());
    let m = prueba(d.path(), "main-rojo", "m2");
    let t = alarma_merge_rojo(&root, &fila, "rojo", INFRA, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("main rojo, reencolado"), "{t}");
    assert!(t.contains(&ruta_log_esperada(d.path())), "{t}");
    let p = cola_io::leer(d.path()).unwrap().remove(0);
    assert_eq!(p.estado, "encolado");
    assert_eq!(p.resto["reencolado_main_sha"], "m2");
}

#[test]
fn a_test_red_main_does_not_requeue_on_main_move() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m2");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("main rojo, sin reencola"), "{t}");
    assert!(t.contains(fila.id.as_str()), "{t}");
    let p = cola_io::leer(d.path()).unwrap().remove(0);
    assert!(p.resto.get("reencolado_main_sha").is_none());
    assert_eq!(*m.despertadas.borrow(), 0);
    assert!(alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .is_none());
}

#[test]
fn a_pr_red_reaches_only_the_pm_once() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert_eq!(
        t,
        format!("[bloqueo] #7 merge rojo · 1 tests · {}", fila.id)
    );
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    // AVISO-MERGE-CORTO: one send per fact, no `estado` duplicate.
    assert!(!d.path().join(".sesiones/estado-avisos.jsonl").exists());
    assert!(alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .is_none());
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
}

#[test]
fn a_lock_refusal_asks_the_authorization_holder() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rechazado", "Candados: 2 assert borrados", &m)
        .unwrap()
        .unwrap();
    assert!(
        t.contains("Pide autorización con `mergear --pr 7 --candados-ok"),
        "{t}"
    );
    assert_eq!(sin_leer(&root, "tecnica").len(), 1);
    assert!(!d.path().join(".sesiones/estado-avisos.jsonl").exists());
}

/// AVISO-UNO-POR-HECHO (a): a lock rejection with no PM leaves one message
/// in the supervisor's mailbox (the authorization copy and the technical copy
/// share the row of the merge fact) and none in the owner's.
#[test]
fn a_lock_refusal_leaves_one_message_in_the_supervisor_and_none_for_the_owner() {
    let (d, root, mut fila) = gestion();
    fila.quien = None;
    let m = Prueba {
        env: EntornoFalso {
            destinos: vec!["PO".to_string()],
            destinos_por_clase: std::collections::BTreeMap::from([
                ("autorizacion".to_string(), vec!["tecnica".to_string()]),
                ("bloqueo".to_string(), vec!["tecnica".to_string()]),
            ]),
            supervisor: Some("tecnica".to_string()),
            asistente: "asistente".to_string(),
            ..EntornoFalso::default()
        },
        gestion: d.path().to_path_buf(),
        veredicto: "pr-rojo",
        main_hoy: "m1",
        despertadas: RefCell::new(0),
    };
    alarma_merge_rojo(&root, &fila, "rechazado", "Candados: 2 assert borrados", &m)
        .unwrap()
        .unwrap();
    assert_eq!(sin_leer(&root, "tecnica").len(), 1);
    assert!(sin_leer(&root, "asistente").is_empty());
    assert!(sin_leer(&root, "PO").is_empty());
}

/// MERGE-MOTIVO-PERDIDO: a precheck refusal names the rejecting rule
/// verbatim instead of `merge rojo · 0 tests`.
#[test]
fn a_precheck_refusal_names_the_rejecting_rule_verbatim() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let motivo = "test-types rule 2 (D-334): name with incident id (m1447) at tests/test_m1447.py:2. Rename without the id.";
    let t = alarma_merge_rojo(&root, &fila, "rechazado", motivo, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("test-types rule 2 (D-334)"), "{t}");
    assert!(!t.contains("0 tests"), "{t}");
    assert!(!t.contains("merge rojo"), "{t}");
    assert!(!t.contains('\n'), "{t}");
    assert!(t.len() <= 160, "{t}");
    assert!(t.contains(fila.id.as_str()), "{t}");
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    // Idempotent: the same refusal notices once.
    assert!(alarma_merge_rojo(&root, &fila, "rechazado", motivo, &m)
        .unwrap()
        .is_none());
}

#[test]
fn a_closed_pr_fulfils_the_obligation_its_red_opened() {
    let (d, root, mut fila) = gestion();
    // The queue already points at the delivered head: the obligation opens
    // on it, so the later close (not the delivery) fulfils it.
    fila.head = Some(H1.to_string());
    entregar(&root, "T-7--PM-x--1", H1);
    abrir_pr(&root, "T-7--PM-x--1", 7, H1, "owner/app");
    let m = prueba(d.path(), "pr-rojo", "m1");
    alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1, "{filas:?}");
    let e = filas.into_iter().next().unwrap();
    assert_eq!(
        e.objeto.as_deref(),
        Some(format!("pr:owner/app#7@{H1}").as_str()),
        "the repo comes from the typed object feed"
    );
    assert_eq!(
        relay_log::compromiso::movimiento(&base, &e).expect("q"),
        relay_log::compromiso::Movimiento::Quieto
    );
    cerrar(&root, "T-7--PM-x--1", 7, H1, "owner/app");
    // COMPROMISO-CIERRA-EN-TERMINAL: the merge event itself closed the row.
    let cierre: Option<String> = base
        .query_row(
            "SELECT cierre FROM compromiso WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NOT NULL",
            [e.para.as_str(), e.id.as_str()],
            |f| f.get(0),
        )
        .ok();
    assert_eq!(cierre.as_deref(), Some("hecho: Mergeada (T-7--PM-x--1)"));
}

#[test]
fn a_red_pr_opens_a_pr_obligation_that_ack_does_not_close() {
    let (d, root, mut fila) = gestion();
    // The queue already points at the delivered head: the obligation opens
    // on it, so only a newer head (not this delivery) fulfils it.
    fila.head = Some(H1.to_string());
    entregar(&root, "T-7--PM-x--1", H1);
    abrir_pr(&root, "T-7--PM-x--1", 7, H1, "owner/app");
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("merge rojo"), "{t}");
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);

    let filas = compromisos_abiertos(&root);
    assert_eq!(filas.len(), 1, "{filas:?}");
    let e = filas.into_iter().next().unwrap();
    assert_eq!(e.para, "PM-x");
    assert_eq!(
        e.objeto.as_deref(),
        Some(format!("pr:owner/app#7@{H1}").as_str())
    );
    assert_eq!(e.de, "mergear");
    // COMPROMISO C4: the alarm text is the merged fact `siguiente` replays.
    assert!(
        e.hechos
            .as_deref()
            .is_some_and(|h| h.contains("merge rojo")),
        "{:?}",
        e.hechos
    );

    // The ack only marks the message read: the obligation stays open.
    let buzon = Mailbox::new(&root, "PM-x").expect("mailbox");
    let ids: Vec<String> = buzon
        .messages()
        .expect("messages")
        .into_iter()
        .map(|x| x.id)
        .collect();
    buzon
        .ack(&ids, "2026-12-07T12:01:00-03:00", "PM-x")
        .expect("ack");
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).expect("db");
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1
    );
    assert_eq!(
        relay_log::compromiso::movimiento(&base, &e).expect("q"),
        relay_log::compromiso::Movimiento::Quieto
    );

    // A newly registered head of the same PR fulfils it, in the write that
    // registers it (COMPROMISO-UNO-POR-OBJETO): no pass reads it later.
    entregar(&root, "T-7--PM-x--2", H2);
    abrir_pr(&root, "T-7--PM-x--2", 7, H2, "owner/app");
    assert!(relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .is_empty());
    let cierre: String = base
        .query_row(
            "SELECT cierre FROM compromiso WHERE para = ?1 AND id = ?2",
            [e.para.as_str(), e.id.as_str()],
            |f| f.get(0),
        )
        .expect("closed row");
    assert_eq!(cierre, format!("pr 7 registrada en {}", &H2[..12]));
}

#[test]
fn repo_de_pr_reads_the_repo_from_the_typed_object_feed() {
    let (_d, root, _) = gestion();
    assert_eq!(repo_de_pr(&root, 7), None, "no pedido names the PR yet");
    // A delivery alone names no PR: the repo stays unknown.
    entregar(&root, "T-7--PM-x--1", H1);
    assert_eq!(repo_de_pr(&root, 7), None);
    assert_eq!(repo_de_pr(&root, 8), None, "another PR stays unknown");
    // Opening the PR records its repo; a later head keeps it.
    abrir_pr(&root, "T-7--PM-x--1", 7, H1, "owner/app");
    assert_eq!(repo_de_pr(&root, 7).as_deref(), Some("owner/app"));
    assert_eq!(repo_de_pr(&root, 8), None);
}

#[test]
fn a_rejected_pr_opens_a_pr_obligation_on_the_pm() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rechazado", "Candados: 2 assert borrados", &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("Pide autorización"), "{t}");
    let filas = compromisos_abiertos(&root);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].para, "PM-x");
    assert_eq!(filas[0].objeto.as_deref(), Some("pr:7@abc"));
}

#[test]
fn a_main_red_without_requeue_notices_the_pm_and_opens_an_obligation() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m2");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("main rojo, sin reencola"), "{t}");
    // The `estado` notice stays consultable: no PO mailbox row.
    assert!(sin_leer(&root, "PO").is_empty());
    // But the PM gets a technical notice that opens the obligation.
    let pm = sin_leer(&root, "PM-x");
    assert_eq!(pm.len(), 1, "{pm:?}");
    assert!(pm[0].starts_with("[bloqueo]"), "{}", pm[0]);
    assert!(!pm[0].contains('\n'), "{}", pm[0]);
    assert!(pm[0].len() <= 160, "{}", pm[0]);
    assert!(pm[0].contains(fila.id.as_str()), "{}", pm[0]);
    let filas = compromisos_abiertos(&root);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].para, "PM-x");
    assert_eq!(filas[0].objeto.as_deref(), Some("pr:7@abc"));
}

#[test]
fn an_infra_interruption_notices_once() {
    let (_d, root, fila) = gestion();
    let t = alarma_infra_interrumpida(&root, &fila, "sin-resultados: junit vacío\nmás", &entorno())
        .unwrap()
        .unwrap();
    assert_eq!(
        t,
        "[aviso] interrumpido por infraestructura, reintentado: sin-resultados: junit vacío; sin firma ni devolución al PM"
    );
    assert!(alarma_infra_interrumpida(&root, &fila, "otra", &entorno())
        .unwrap()
        .is_none());
}

#[test]
fn an_inconclusive_attribution_reaches_the_pm_short() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "no-concluyente", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert_eq!(
        t,
        format!("[bloqueo] #7 merge rojo · 1 tests · {}", fila.id)
    );
    assert!(!t.contains("falla solo con tu PR"), "{t}");
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    assert_eq!(cola_io::leer(d.path()).unwrap()[0].estado, "encolado");
}

/// AVISO-MERGE-CORTO Done 1: two reds of the same PR leave one unread row
/// (the second); after the merge its unread reds are gone.
#[test]
fn two_reds_of_one_pr_leave_the_second_and_merge_retires_them() {
    let (d, root, fila1) = gestion();
    let fila2 = otra_fila(&fila1);
    assert_ne!(fila1.id, fila2.id);
    let m = prueba(d.path(), "pr-rojo", "m1");
    // `frontera` only in a failing test's name: tecnico, never autorizacion.
    let t1 = alarma_merge_rojo(
        &root,
        &fila1,
        "rojo",
        "rojo · tests fallidos: a.B > test_frontera_borde",
        &m,
    )
    .unwrap()
    .unwrap();
    assert!(!t1.contains("test_frontera"), "{t1}");
    assert!(sin_leer(&root, "tecnica").is_empty(), "{t1}");
    assert_eq!(rojos(&root).len(), 1);
    let t2 = alarma_merge_rojo(
        &root,
        &fila2,
        "rojo",
        "rojo · tests fallidos: a.B > test_otro",
        &m,
    )
    .unwrap()
    .unwrap();
    assert_ne!(t1, t2);
    let pm = sin_leer(&root, "PM-x");
    assert_eq!(pm.len(), 2);
    assert_eq!(pm[1], format!("{t2} {{clase:bloqueo}}"));
    assert!(pm[0].contains("reemplazado por"), "{}", pm[0]);
    assert_eq!(rojos(&root).len(), 1);
    // The merge does what `cerrar_tras_merge` does: its keyed notice, then
    // the retirement of the PR's unread reds pointing at it.
    let (hecho, objeto, head) = relay_avisos::envio::hecho_merge(7, "abc", "ok");
    let mid = envio::enviar(
        &root,
        &Envio {
            clase: "resultado",
            remitente: "mergear",
            texto: "[encargo] T-7 integrado",
            ticket: Some("T-7"),
            pr: Some(7),
            pm: Some("PM-x"),
            hecho: Some(&hecho),
            objeto: Some(&objeto),
            head: Some(&head),
        },
        &entorno(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        retirar_rojos_mergeados(&root, 7, &mid, "2026-12-20T00:00:00Z"),
        1
    );
    assert!(rojos(&root).is_empty());
}

/// AVISO-MERGE-CORTO Done 2: the authorization class comes from the gate's
/// rejection reason (before `tests fallidos:`), never from test names.
#[test]
fn frontera_only_in_a_test_name_is_not_authorization() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    alarma_merge_rojo(
        &root,
        &fila,
        "rojo",
        "gate rechazado (1); tests fallidos: x.Y > test_frontera_z",
        &m,
    )
    .unwrap()
    .unwrap();
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    assert!(sin_leer(&root, "tecnica").is_empty());
}

/// …while a frontera/candados rule in the reason asks the holder.
#[test]
fn frontera_in_the_reason_asks_the_authorization_holder() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    alarma_merge_rojo(&root, &fila, "rechazado", "frontera: el PR toca base", &m)
        .unwrap()
        .unwrap();
    assert_eq!(sin_leer(&root, "tecnica").len(), 1);
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
}

/// AVISO-MERGE-CORTO Done 3: every red notice is one line ≤ 160 chars
/// naming its gate row.
#[test]
fn every_red_notice_is_one_short_line_naming_its_gate_row() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let mut pares = vec![(
        fila.id.clone(),
        alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
            .unwrap()
            .unwrap(),
    )];
    let (e, root2, fila2) = gestion();
    let m2 = prueba(e.path(), "pr-rojo", "m1");
    pares.push((
        fila2.id.clone(),
        alarma_merge_rojo(
            &root2,
            &fila2,
            "rechazado",
            "Candados: 2 assert borrados",
            &m2,
        )
        .unwrap()
        .unwrap(),
    ));
    let (f, root3, fila3) = gestion();
    let m3 = prueba(f.path(), "main-rojo", "m1");
    pares.push((
        fila3.id.clone(),
        alarma_merge_rojo(&root3, &fila3, "rojo", DETALLE, &m3)
            .unwrap()
            .unwrap(),
    ));
    let (g, root4, fila4) = gestion();
    let m4 = prueba(g.path(), "main-rojo", "m2");
    pares.push((
        fila4.id.clone(),
        alarma_merge_rojo(&root4, &fila4, "rojo", DETALLE, &m4)
            .unwrap()
            .unwrap(),
    ));
    assert_eq!(pares.len(), 4);
    for (id, t) in &pares {
        assert!(t.starts_with("[bloqueo]"), "{t}");
        assert!(!t.contains('\n'), "{t}");
        assert!(t.len() <= 160, "{t}");
        assert!(t.contains(id.as_str()), "{t}");
    }
}

/// AVISO-ROJO-COMANDO: no alarm text names a `relay <sub>` the binary
/// does not have. The names and `gate_cola`'s subcommands come from the
/// one command table the binary builds its surface from.
#[test]
fn ningun_aviso_nombra_un_subcomando_que_no_existe() {
    let subs: Vec<String> = relay_dist::comandos::COMANDOS
        .iter()
        .map(|c| c.nombre.to_string())
        .collect();
    assert!(subs.contains(&"gate_cola".to_string()), "{subs:?}");
    let ayuda_gate_cola = relay_dist::comandos::COMANDOS
        .iter()
        .find(|c| c.nombre == "gate_cola")
        .map(|c| c.uso)
        .expect("la ayuda de gate_cola");
    let subs_gate_cola: Vec<String> = ayuda_gate_cola
        .split("): ")
        .nth(1)
        .map(|resto| resto.split('|').map(str::to_string).collect())
        .expect("los subcomandos de gate_cola en la ayuda");
    assert_eq!(subs_gate_cola, ["paso", "ejecutar"]);

    // Every `relay <sub>` an alarm names, with the token after it.
    fn limpia(t: &str) -> &str {
        t.trim_matches(|c| "`.,;:()".contains(c))
    }
    fn relays(texto: &str) -> Vec<(String, String)> {
        let tokens: Vec<&str> = texto.split_whitespace().collect();
        let mut vistos = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            if limpia(t) == "relay" {
                let sub = tokens.get(i + 1).map_or("", |s| limpia(s)).to_string();
                let tras = tokens.get(i + 2).map_or("", |s| limpia(s)).to_string();
                vistos.push((sub, tras));
            }
        }
        vistos
    }

    let mut textos: Vec<String> = Vec::new();
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m1");
    textos.push(
        alarma_merge_rojo(&root, &con_inicio(fila.clone()), "rojo", DETALLE, &m)
            .unwrap()
            .unwrap(),
    );
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m2");
    textos.push(
        alarma_merge_rojo(&root, &con_inicio(fila.clone()), "rojo", INFRA, &m)
            .unwrap()
            .unwrap(),
    );
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m2");
    textos.push(
        alarma_merge_rojo(&root, &con_inicio(fila.clone()), "rojo", DETALLE, &m)
            .unwrap()
            .unwrap(),
    );
    textos.extend(sin_leer(&root, "PM-x"));
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    textos.push(
        alarma_merge_rojo(&root, &con_inicio(fila.clone()), "rojo", DETALLE, &m)
            .unwrap()
            .unwrap(),
    );
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    textos.push(
        alarma_merge_rojo(
            &root,
            &con_inicio(fila),
            "rechazado",
            "Candados: 2 assert borrados",
            &m,
        )
        .unwrap()
        .unwrap(),
    );

    assert_eq!(textos.len(), 6, "{textos:?}");
    for texto in &textos {
        for (sub, tras) in relays(texto) {
            assert!(
                subs.contains(&sub),
                "el aviso nombra un subcomando que el binario no tiene: {sub} en {texto}"
            );
            if sub == "gate_cola" {
                assert!(
                    subs_gate_cola.contains(&tras),
                    "el aviso nombra un sub de gate_cola que no existe: {tras} en {texto}"
                );
            }
        }
    }
}

#[test]
fn a_pr_merged_outside_the_queue_notifies_nobody() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m1");
    let detalle = "PR #7 ya no está abierta (mergeada o cerrada fuera de la cola): sin gate";
    assert!(alarma_merge_rojo(&root, &fila, "reemplazado", detalle, &m)
        .unwrap()
        .is_none());
    assert!(sin_leer(&root, "PM-x").is_empty());
    assert_eq!(*m.despertadas.borrow(), 0);
}

/// MERGE-REENCOLAR-MISMO-HEAD: un rojo ajeno a la PR (solo falla fuera de
/// la selección verde de entrega sobre el head) no relanza dev: el aviso
/// pide reencolar el mismo head.
#[test]
fn a_foreign_red_asks_to_requeue_the_same_head() {
    let (d, root, fila) = gestion();
    relay_log::gate::record_at(
        d.path(),
        &serde_json::json!({
            "inicio": "2026-12-07T12:00:00-03:00", "proyecto": "app", "ticket": "T-7",
            "pr": 7, "clase": "mejora", "sha": "abc", "tree": "t", "etapa": "entrega",
            "modo": "incremental", "resultado": "ok-incremental",
            "tests": ["otro.Modulo.test_rompe"], "fallos": [],
        }),
    )
    .unwrap();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("tests ajenos a la PR"), "{t}");
    assert!(t.contains("reencola con `mergear --pr 7`"), "{t}");
    assert!(t.contains("sin lanzar dev"), "{t}");
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
}

/// MERGE-REENCOLAR-MISMO-HEAD: un rojo en un test que la PR sí toca avisa
/// como hoy, sin pedir reencola.
#[test]
fn a_touched_red_notices_as_before() {
    let (d, root, fila) = gestion();
    relay_log::gate::record_at(
        d.path(),
        &serde_json::json!({
            "inicio": "2026-12-07T12:00:00-03:00", "proyecto": "app", "ticket": "T-7",
            "pr": 7, "clase": "mejora", "sha": "abc", "tree": "t", "etapa": "entrega",
            "modo": "incremental", "resultado": "ok-incremental",
            "tests": ["a.B.t1"], "fallos": [],
        }),
    )
    .unwrap();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert_eq!(
        t,
        format!("[bloqueo] #7 merge rojo · 1 tests · {}", fila.id)
    );
}

/// ROJO-LEE-FUSION: the notice cites the real log of the fusion the book
/// judged (the book keys its row by the fusion, not by the PR head).
#[test]
fn a_merge_red_cites_the_book_log_of_its_fusion() {
    let (d, root, mut fila) = gestion();
    fila.resto
        .insert("fusion".into(), serde_json::json!("ffffff9999999999"));
    fila.resto
        .insert("encolado".into(), serde_json::json!("2026-12-07T10:00:00"));
    relay_log::gate::record_at(
        d.path(),
        &serde_json::json!({
            "inicio": "2026-12-07T10:05:00", "proyecto": "app", "ticket": "T-7",
            "pr": 7, "clase": "mejora", "sha": "ffffff9999999999", "tree": "t",
            "etapa": "mergear", "modo": "incremental", "resultado": "rojo",
            "tests": [], "fallos": ["a.B.t1"], "log": "/logs/fusion-real.log",
        }),
    )
    .unwrap();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("/logs/fusion-real.log"), "{t}");
}

/// ROJO-LEE-FUSION: without a book log the notice cites the derived log
/// path (over the tested tree) only when that file exists; otherwise it
/// cites the row id, never a path that does not exist.
#[test]
fn a_merge_red_without_book_cites_the_derived_log_only_when_it_exists() {
    let (d, root, mut fila) = gestion();
    fila.resto
        .insert("fusion".into(), serde_json::json!("ffffff9999999999"));
    let fila = con_inicio(fila);
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains(&fila.id), "{t}");
    assert!(!t.contains("gate-logs"), "{t}");
    // The same notice with the derived file on disk cites the file.
    let (d, root, mut fila) = gestion();
    fila.resto
        .insert("fusion".into(), serde_json::json!("ffffff9999999999"));
    let fila = con_inicio(fila);
    let ruta = relay_gate::delivery::ruta_log(
        d.path(),
        &format!(
            "{}.log",
            relay_gate::delivery::log_stem("ffffff9999999999", "2026-12-13T02:39:34-03:00")
        ),
    );
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(&ruta, "").unwrap();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains(&ruta.display().to_string()), "{t}");
}

fn entorno() -> EntornoFalso {
    EntornoFalso {
        destinos: vec!["PO".to_string()],
        destinos_por_clase: std::collections::BTreeMap::from([
            ("autorizacion".to_string(), vec!["tecnica".to_string()]),
            ("bloqueo".to_string(), vec!["PM-x".to_string()]),
        ]),
        ..EntornoFalso::default()
    }
}
