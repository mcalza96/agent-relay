//! FUENTE-UNICA-R5: the launcher serves its queue from the transitions
//! table (`relay_log::consultas` / `show_queue` / `show_deliveries`): every
//! reader enumerates there and every file movement is a projection through
//! the single writer (`lanzador::reserva::escribir`).
//!
//! Parity first: each test pins the behavior the file walk had (FIFO order,
//! claim movement, orphan return, quota liveness, branch reuse, open-request
//! lookup) staging rows the old walk could not see (projected, then the
//! file dropped), so every test is red on the pre-R5 code by assertion and
//! green once the queue is served from the table.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use relay_core::ids::PedidoId;

/// Project `datos` for `id` at `suffix` (R2: staged as history through
/// `importar_recibo`); the file stays. Returns the projected path.
fn project(root: &Path, id: &str, status: &str, suffix: &str, ts: &str, extra: Value) -> PathBuf {
    let pid = PedidoId::nuevo(id).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let ruta = root.join(".lanzar").join(format!("{id}{suffix}"));
    let mut datos = extra;
    datos["id"] = json!(id);
    datos["status"] = json!(status);
    datos["_sufijo"] = json!(suffix);
    datos["_ruta"] = json!(ruta.to_string_lossy().to_string());
    relay_log::importar_recibo(
        &mut base,
        root,
        &pid,
        &datos,
        ts,
        "dev-test",
        &format!("fuente-unica-r5/{id}"),
    )
    .unwrap();
    ruta
}

/// Project `datos` for `id` at `suffix`, then drop its file: the row stays
/// without one.
fn stage_row(root: &Path, id: &str, status: &str, suffix: &str, ts: &str, extra: Value) {
    let ruta = project(root, id, status, suffix, ts, extra);
    let _ = std::fs::remove_file(&ruta); // R4: the projector writes no file any more
    assert!(!ruta.is_file(), "staged row keeps no file");
}

/// The one queue write the real world uses (`reserva::escribir`): the
/// document goes to the destination `ruta` through `registrar_recibo`, so
/// the row suffix tracks the file it lands on.
fn escribir_real(root: &Path, ruta: &Path, datos: &Value, n: &mut u64) {
    let nombre = ruta.file_name().unwrap().to_string_lossy().into_owned();
    let id = nombre
        .split(".json")
        .next()
        .unwrap_or("")
        .split(".delivery")
        .next()
        .unwrap_or("");
    let pid = PedidoId::nuevo(id).unwrap();
    let mut carga: serde_json::Map<String, Value> = datos
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, _)| !k.starts_with('_'))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for sufijo in [
        ".json.claim",
        ".json.blocked",
        ".json.discarded",
        ".json",
        ".delivery",
    ] {
        if nombre.ends_with(sufijo) {
            carga.insert("_sufijo".into(), json!(sufijo));
            break;
        }
    }
    carga.insert("id".into(), json!(id));
    carga.insert("_ruta".into(), json!(ruta.to_string_lossy().to_string()));
    *n += 1;
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    relay_log::registrar_recibo(
        &mut base,
        root,
        &pid,
        &Value::Object(carga),
        "2026-12-10T01:00:00Z",
        "lanzador",
        &format!("fuente-unica-r5-write/{id}#{n}"),
    )
    .unwrap();
}

fn inbox() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    (tmp, root)
}

fn row_suffix(root: &Path, id: &str) -> Option<String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    relay_log::consultas::row_suffix(&base, id)
}

/// Item 7 (`elegir::cola_pendiente`): the pending queue is served from the
/// table, FIFO by projection time; a blocked row never appears as pending
/// and a live file keeps its place by mtime.
#[test]
fn the_pending_queue_is_served_from_the_base_in_fifo_order() {
    use relay_engine::lanzador::elegir::cola_pendiente;
    let (_tmp, root) = inbox();
    stage_row(
        &root,
        "Q-OLD",
        "pending",
        ".json",
        "2026-12-10T00:00:01Z",
        json!({"ticket": "T-OLD"}),
    );
    stage_row(
        &root,
        "Q-BLOCKED",
        "blocked",
        ".json.blocked",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T-BLOCKED"}),
    );
    std::fs::write(
        root.join(".lanzar").join("Q-NEW.json"),
        json!({"id": "Q-NEW", "ticket": "T-NEW", "status": "pending"}).to_string(),
    )
    .unwrap();
    let cola = cola_pendiente(&root);
    let ids: Vec<&str> = cola.iter().map(|c| c.campo("id").unwrap()).collect();
    assert_eq!(ids, ["Q-OLD", "Q-NEW"], "{ids:?}");
}

/// Items 2/3 (`reserva::reclamar`): claiming a table-served candidate is one
/// transition — the row suffix and the claim file move together.
#[test]
fn claiming_moves_the_row_suffix_to_claim() {
    use relay_engine::lanzador::elegir::cola_pendiente;
    use relay_engine::lanzador::reserva::reclamar;
    let (_tmp, root) = inbox();
    let id = "T1--PM-x--20261210000000-1";
    stage_row(
        &root,
        id,
        "pending",
        ".json",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T1", "pm": "PM-x", "intentos": 1}),
    );
    let mut c = cola_pendiente(&root)
        .into_iter()
        .find(|c| c.campo("id") == Some(id))
        .expect("the base row joins the pending queue");
    let ruta = reclamar(&root, &mut c, 4242, "2026-12-10T00:01:00Z").unwrap();
    assert_eq!(ruta, root.join(".lanzar").join(format!("{id}.json.claim")));
    assert!(
        !root.join(".lanzar").join(format!("{id}.json")).exists(),
        "the pending file is retired by the transition"
    );
    // FUENTE-UNICA-R4: the claim transition lands in the row only.
    let v: Value = {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
        let docs = relay_log::mostrar_recibos(Some(&base), &root, &[pid]).unwrap();
        docs.get(id).cloned().flatten().expect("claim row")
    };
    assert_eq!(v["status"], json!("launching"));
    assert_eq!(v["fase"], json!("reservado"));
    assert_eq!(v["launcher_pid"], json!(4242));
    assert_eq!(row_suffix(&root, id).as_deref(), Some(".json.claim"));
}

/// Item 5 (`reconciliar`): a fileless orphan claim returns to the queue as a
/// transition (`.json` row + file, claim retired) with its single notice.
#[test]
fn a_fileless_orphan_claim_returns_to_the_queue_as_a_transition() {
    use relay_engine_base::lanzador::reconciliar::{reconciliar, Reconcilio};
    #[derive(Default)]
    struct Doble {
        root: PathBuf,
        avisos: Vec<String>,
        n: u64,
    }
    impl Reconcilio for Doble {
        fn respaldo(&mut self, _: &Value) -> (Option<String>, bool) {
            (None, true)
        }
        fn registrar(&mut self, _: &Value, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn pid_vivo(&self, _: u64) -> bool {
            false
        }
        fn escribir(&mut self, ruta: &Path, e: &Value) -> Result<(), String> {
            // The real single writer, exactly like `TickReal`.
            escribir_real(&self.root.clone(), ruta, e, &mut self.n);
            Ok(())
        }
        fn avisar_pm(&mut self, _: &Value, t: &str) {
            self.avisos.push(t.into());
        }
        fn avisar_error(&mut self, _: &Value, m: &str) {
            self.avisos.push(m.into());
        }
    }
    let (_tmp, root) = inbox();
    let id = "T-1--PM-x--1";
    stage_row(
        &root,
        id,
        "launching",
        ".json.claim",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T-1", "pm": "PM-x", "launcher_pid": 999_999,
               "fase": "reservado", "intentos": 0}),
    );
    let mut r = Doble {
        root: root.clone(),
        ..Doble::default()
    };
    reconciliar(&mut r, &root, 1e10);
    assert_eq!(r.avisos.len(), 1, "{:?}", r.avisos);
    // FUENTE-UNICA-R4: the returned claim is a row transition, no file.
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let devuelto: Value = relay_log::mostrar_recibo(&base, &root, &pid)
        .unwrap()
        .expect("returned claim row");
    assert_eq!(devuelto["status"], json!("pending"));
    assert_eq!(devuelto["intentos"], json!(1));
    assert!(
        !root
            .join(".lanzar")
            .join(format!("{id}.json.claim"))
            .exists(),
        "the claim file is retired by the transition"
    );
    assert_eq!(row_suffix(&root, id).as_deref(), Some(".json"));
}

/// Item 4 (`vivos::vivos_en`): a fileless claim row outside the launch log
/// counts for the machine quota like the claim file did.
#[test]
fn a_fileless_claim_counts_for_the_quota() {
    use relay_engine::lanzador::vivos::vivos_en;
    let (_tmp, root) = inbox();
    std::fs::write(
        root.join(".lanzar").join("log"),
        "{\"id\":\"A\",\"ticket\":\"T\",\"session\":\"sa\",\"status\":\"launched\"}\n",
    )
    .unwrap();
    stage_row(
        &root,
        "E",
        "launching",
        ".json.claim",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T"}),
    );
    let corriendo = |e: &Value| (e["id"].as_str() == Some("A")).then_some(true);
    let ids: Vec<String> = vivos_en(&root, &corriendo, None)
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["A", "E"], "{ids:?}");
}

/// A claim that can no longer start a dev holds no slot: a `pending` claim
/// left by the old launcher, or one whose launcher died (CLAIM-RANCIO: one
/// such file in a paused project kept the whole machine at its cap).
#[test]
fn a_dead_or_pending_claim_does_not_count_for_the_quota() {
    use relay_engine::lanzador::vivos::vivos_en;
    let (_tmp, root) = inbox();
    std::fs::write(root.join(".lanzar").join("log"), "").unwrap();
    stage_row(
        &root,
        "VIVO",
        "launching",
        ".json.claim",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T", "launcher_pid": std::process::id()}),
    );
    stage_row(
        &root,
        "MUERTO",
        "launching",
        ".json.claim",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T", "launcher_pid": 999_999_999u64}),
    );
    stage_row(
        &root,
        "VIEJO",
        "pending",
        ".json.claim",
        "2026-11-05T00:00:00Z",
        json!({"ticket": "T"}),
    );
    let corriendo = |_: &Value| None;
    let ids: Vec<String> = vivos_en(&root, &corriendo, None)
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["VIVO"], "{ids:?}");
}

/// REVISORES-FUERA-DEL-CUPO: the one live count filters by lane. A review
/// request is a reviewer by its role or by its `REV-` id (the launch log keeps
/// no role); everything else is a dev.
#[test]
fn the_live_count_filters_by_lane() {
    use relay_engine::lanzador::vivos::vivos_en;
    use relay_engine_base::cupo::Tipo;
    let (_tmp, root) = inbox();
    std::fs::write(
        root.join(".lanzar").join("log"),
        "{\"id\":\"D--PM-x--1\",\"ticket\":\"T\",\"session\":\"sd\"}\n\
         {\"id\":\"REV-P--abc--inverso\",\"ticket\":\"T\",\"session\":\"sr\"}\n",
    )
    .unwrap();
    stage_row(
        &root,
        "R2",
        "launching",
        ".json.claim",
        "2026-12-10T00:00:00Z",
        json!({"id": "R2", "rol": "revisor", "ticket": "T"}),
    );
    stage_row(
        &root,
        "D2",
        "launching",
        ".json.claim",
        "2026-12-10T00:00:01Z",
        json!({"id": "D2", "ticket": "T"}),
    );
    let corriendo = |_: &Value| Some(true);
    let ids = |tipo| -> Vec<String> {
        vivos_en(&root, &corriendo, tipo)
            .iter()
            .map(|e| e["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(ids(Some(Tipo::Dev)), ["D--PM-x--1", "D2"]);
    assert_eq!(ids(Some(Tipo::Revisor)), ["REV-P--abc--inverso", "R2"]);
    assert_eq!(ids(None).len(), 4, "every lane when none is asked");
}

/// Item 6 (`rama_pr::reusar`): branch reuse reads the delivery from the
/// table, so a fileless delivered row still lends its PR branch.
#[test]
fn branch_reuse_reads_the_delivery_from_the_base() {
    use relay_engine_base::lanzador::rama_pr::reusar;
    let (_tmp, root) = inbox();
    stage_row(
        &root,
        "P1",
        "delivered",
        ".delivery",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T", "pr": 9, "branch": "dev/P1"}),
    );
    std::fs::write(
        root.join(".lanzar").join("log"),
        "{\"id\":\"P1\",\"ticket\":\"T\",\"session\":\"s\"}\n",
    )
    .unwrap();
    let retry = json!({"id": "P2", "ticket": "T", "retry": true});
    assert_eq!(
        reusar(&root, &retry).unwrap(),
        json!({"rama_pr": "dev/P1", "branch": "dev/P1", "pr_retry": 9})
    );
}

/// Item 1 (`encolar::cola_de` via `abierto`): the open-request lookup sees
/// base queue rows; a retry still ignores the blocked stage.
#[test]
fn the_open_request_lookup_sees_the_base_queue_rows() {
    use relay_engine::lanzador::encolar::{abierto, Puerto};
    struct PuertoNulo;
    impl Puerto for PuertoNulo {
        fn corriendo(&self, _: &Value) -> Option<bool> {
            None
        }
        fn estado(&self, _: &str) -> Option<&'static str> {
            None
        }
        fn turno_ok(&self, _: &str) -> bool {
            false
        }
    }
    let (_tmp, root) = inbox();
    stage_row(
        &root,
        "T-1--PM-x--1",
        "blocked",
        ".json.blocked",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T-1", "pm": "PM-x"}),
    );
    assert_eq!(
        abierto(&root, "T-1", false, &PuertoNulo).as_deref(),
        Some("T-1--PM-x--1")
    );
    assert_eq!(
        abierto(&root, "T-1", true, &PuertoNulo),
        None,
        "a retry does not treat the blocked stage as open"
    );
}

/// Item 2 (`lanzar::Mundo::mover` over `Real`): moving a claim to blocked is
/// a transition — destination file written through the single writer, the
/// claim file retired, the row suffix moved with them.
#[test]
fn moving_a_claim_is_a_transition_through_the_single_writer() {
    use relay_engine::lanzador::real::Real;
    use relay_engine_base::lanzador::lanzar::Mundo;
    use relay_harness::lanzar_opencode::LanzarOpencode;
    let (_tmp, root) = inbox();
    let id = "P1";
    let claim = project(
        &root,
        id,
        "launching",
        ".json.claim",
        "2026-12-10T00:00:00Z",
        json!({"ticket": "T", "pm": "PM-x"}),
    );
    let mut entry = json!({"id": id, "ticket": "T", "pm": "PM-x",
                           "status": "blocked", "error": "sin guard",
                           "_path": claim.to_string_lossy().to_string()});
    let adapter = LanzarOpencode;
    let git = relay_git::arbol::GitCli;
    let mut real = Real {
        root: &root,
        relay: None,
        git: &git,
        adapter: &adapter,
        harness: "opencode",
        binario: "opencode",
        modelo: None,
        tienda: None,
        corriendo: &|_| None,
        dev: None,
        superficie: None,
        hospedado: None,
    };
    real.mover(&mut entry, ".blocked").unwrap();
    let destino = root.join(".lanzar").join(format!("{id}.json.blocked"));
    // FUENTE-UNICA-R4: the blocked transition lands in the row only.
    let v: Value = {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
        let docs = relay_log::mostrar_recibos(Some(&base), &root, &[pid]).unwrap();
        docs.get(id).cloned().flatten().expect("blocked row")
    };
    assert_eq!(v["status"], json!("blocked"));
    assert!(
        !claim.exists(),
        "the claim file is retired by the transition"
    );
    assert_eq!(entry["_path"], json!(destino.to_string_lossy().to_string()));
    assert_eq!(row_suffix(&root, id).as_deref(), Some(".json.blocked"));
}
