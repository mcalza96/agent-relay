//! RECIBO-ATASCADO: no receipt stays forever in a transitory state.
//!
//! Every transitory receipt (`encolado`, `lanzado`, `en_gate`) has one
//! owner-wide deadline; past it without progress the receipt leaves limbo on
//! its own (to `descartado` with reason `atascado: <state> <timeout>`) and the
//! PM gets one notice naming it.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use relay_engine::avanzar::{pasar, Contexto, Efectos, Proyecto, Regla};
use relay_engine::reglas::Stuck;
use relay_engine::stuck;
use relay_engine_base::cola_lanzar;
use relay_engine_entrega::testkit::FakeWorld;
use serde_json::{json, Value};

const NOW: f64 = 1_000_000.0;

#[derive(Default)]
struct Effects {
    receipts: BTreeMap<String, Value>,
    notices: Vec<(String, String, String)>,
    states: Vec<String>,
}

impl Efectos for Effects {
    fn proyectar(
        &mut self,
        receipt: &Value,
        fields: Value,
        remove: &[&str],
    ) -> Result<Value, String> {
        let id = receipt["id"].as_str().unwrap().to_string();
        let mut current = self
            .receipts
            .get(&id)
            .cloned()
            .unwrap_or_else(|| receipt.clone());
        let map = current.as_object_mut().unwrap();
        for key in remove {
            map.remove(*key);
        }
        for (key, value) in fields.as_object().unwrap() {
            map.insert(key.clone(), value.clone());
        }
        self.receipts.insert(id, current.clone());
        Ok(current)
    }

    fn avisar(&mut self, mailbox: &str, ticket: &str, _fact: Option<&str>, text: &str) {
        self.notices
            .push((mailbox.into(), ticket.into(), text.into()));
    }

    fn estado(&mut self, _ticket: &str, text: &str) {
        self.states.push(text.into());
    }
}

fn entry(id: &str, ticket: &str, extra: Value) -> Value {
    let mut entry = json!({"id": id, "ticket": ticket, "pm": "PM-q", "project": "/repo",
                           "branch": format!("dev/{id}"), "base": "abc",
                           "ts": NOW - stuck::STUCK_TIMEOUT_S - 3600.0});
    for (key, value) in extra.as_object().unwrap() {
        entry[key] = value.clone();
    }
    entry
}

fn receipt(id: &str, status: &str, age_s: f64) -> Value {
    json!({"id": id, "ticket": "T-9", "pm": "PM-q", "project": "/repo",
           "status": status, "created": NOW - age_s})
}

fn run(
    world: FakeWorld,
    receipts: Vec<(String, Value)>,
    entries: Vec<(String, Value)>,
    now: f64,
    effects: Effects,
) -> (FakeWorld, Effects) {
    run_in(
        world,
        receipts,
        entries,
        now,
        effects,
        Path::new("/g/inbox"),
    )
}

fn run_in(
    world: FakeWorld,
    receipts: Vec<(String, Value)>,
    entries: Vec<(String, Value)>,
    now: f64,
    effects: Effects,
    inbox: &Path,
) -> (FakeWorld, Effects) {
    let mut effects = effects;
    for (id, receipt) in &receipts {
        effects
            .receipts
            .entry(id.clone())
            .or_insert_with(|| receipt.clone());
    }
    let current: Vec<(String, Value)> = receipts
        .into_iter()
        .map(|(id, _)| (id.clone(), effects.receipts[&id].clone()))
        .collect();
    let entries: BTreeMap<String, Value> = entries.into_iter().collect();
    let cell = RefCell::new(world);
    {
        let mut context = Contexto {
            inbox,
            ahora: now,
            po: "owner",
            efectos: &mut effects,
        };
        let mut stuck_rule = Stuck {
            mundo: &cell,
            inbox: inbox.to_path_buf(),
        };
        let mut rules: [&mut dyn Regla; 1] = [&mut stuck_rule];
        pasar(
            &mut context,
            &current,
            &entries,
            &|_| Proyecto {
                encendido: true,
                tope_s: 900.0,
            },
            &mut rules,
        );
    }
    (cell.into_inner(), effects)
}

fn one(id: &str, receipt: Value) -> Vec<(String, Value)> {
    vec![(id.to_string(), receipt)]
}

/// A scratch mailbox: `inbox` with its launch queue; the gestion is its
/// parent, where the gate queue lives.
fn mailbox() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    (dir, inbox)
}

fn write_gate(gestion: &Path, rows: &[Value]) {
    let dir = gestion.join(".sesiones");
    std::fs::create_dir_all(&dir).unwrap();
    let text = rows
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(dir.join("gate-cola.jsonl"), text).unwrap();
}

/// RFC 3339 UTC stamp of an epoch instant, for seeding `eventos.ts`.
fn iso_de(epoch: f64) -> String {
    let total = epoch as i64;
    let days = total.div_euclid(86_400);
    let rest = total.rem_euclid(86_400);
    let (year, month, day) = relay_core::tiempo::civil_desde_dias(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
    )
}

/// Seed attempt-start events (`Lanzado`/`Reintentado`/`Arrancado`) of a
/// pedido in the mailbox base, oldest first.
fn seed_attempt_starts(inbox: &Path, id: &str, stamps: &[(f64, &str, &str)]) {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).unwrap();
    for (n, (epoch, tipo, intento)) in stamps.iter().enumerate() {
        base.execute(
            "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen) \
             VALUES(?1, ?2, ?3, '{}', 'test-stuck', ?4, ?5)",
            rusqlite::params![
                id,
                intento,
                tipo,
                iso_de(*epoch),
                format!("test-stuck/{id}/{n}")
            ],
        )
        .unwrap();
    }
}

/// An old `encolado` receipt waits legitimately while its queue file sustains
/// it (quota, dependency): every live suffix keeps it. With no queue file —
/// or only a discarded one — behind it, age alone lets it go.
#[test]
fn old_queued_receipt_with_a_live_queue_file_keeps_its_receipt() {
    let age = stuck::STUCK_TIMEOUT_S + 3600.0;
    for suffix in [".json", ".json.claim", ".json.blocked"] {
        let (_dir, inbox) = mailbox();
        std::fs::write(
            inbox.join(".lanzar").join(format!("r1{suffix}")),
            r#"{"id":"r1","ticket":"T-9"}"#,
        )
        .unwrap();
        let (_, effects) = run_in(
            FakeWorld::default(),
            one("r1", receipt("r1", "encolado", age)),
            vec![("r1".into(), entry("r1", "T-9", json!({})))],
            NOW,
            Effects::default(),
            &inbox,
        );
        assert_eq!(effects.receipts["r1"]["status"], "encolado", "{suffix}");
        assert!(effects.notices.is_empty(), "{suffix}");
        // Pure decision agrees: a held queue is a legitimate wait.
        let held = stuck::Input {
            state: "encolado",
            session_alive: false,
            work_on_disk: false,
            queue_held: true,
            gate_live: false,
            gate_verdict: None,
            recent_activity: false,
            started: Some(NOW - age),
            attempt_cap_s: stuck::STUCK_TIMEOUT_S,
            sesion_ya_reanudada: false,
            corte_en_margen: false,
            trabajo_vivo: false,
            now: NOW,
        };
        assert_eq!(stuck::decide(&held, &receipt("r1", "encolado", age)), None);
    }
    // A discarded queue file sustains nothing: the same old receipt goes.
    let (_dir, inbox) = mailbox();
    std::fs::write(
        inbox.join(".lanzar").join("r1.json.discarded"),
        r#"{"id":"r1","ticket":"T-9"}"#,
    )
    .unwrap();
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt("r1", "encolado", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({})))],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "descartado");
    assert!(effects.receipts["r1"]["motivo"]
        .as_str()
        .unwrap()
        .starts_with("atascado: encolado"));
    assert_eq!(effects.notices.len(), 1);
}

/// FUENTE-UNICA-R3 item 9: a receipt with no stamp anywhere and no file
/// still gets its stuck clock from the base row `ts`; without the base it
/// would never expire (no file mtime to read).
#[test]
fn fileless_receipt_takes_its_stuck_clock_from_the_base_row() {
    let (_dir, inbox) = mailbox();
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('r1', ?1, 'h', '.delivery', '1970-01-01T00:00:00Z')",
        [json!({"id": "r1", "status": "encolado"}).to_string()],
    )
    .unwrap();
    drop(base);
    // No created/ts/fecha on either side: only the row clock can expire it.
    let receipt = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q", "project": "/repo",
                         "status": "encolado"});
    let entry = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q", "project": "/repo",
                       "branch": "dev/r1", "base": "abc"});
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt),
        vec![("r1".into(), entry)],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "descartado");
    assert!(effects.receipts["r1"]["motivo"]
        .as_str()
        .unwrap()
        .starts_with("atascado: encolado"));
}

/// Both discard paths share one function: a stuck sweep writes exactly the
/// shared terminal fields plus its own clock stamp (`encolado` stands in
/// for the discard path; a dead `lanzado` moves to `Caido` instead).
#[test]
fn a_stuck_sweep_writes_the_shared_discard_fields() {
    let age = stuck::STUCK_TIMEOUT_S + 100.0;
    let (_, effects) = run(
        FakeWorld::default(),
        one("r1", receipt("r1", "encolado", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({})))],
        NOW,
        Effects::default(),
    );
    let swept = &effects.receipts["r1"];
    let reason = stuck::reason_for("encolado").unwrap();
    assert_eq!(swept["status"], stuck::DISCARDED_STATUS);
    assert_eq!(swept["motivo"].as_str().unwrap(), reason);
    let mut expected = stuck::discard_fields(&reason);
    expected.insert("avisado_ts".into(), NOW.into());
    let got = swept.as_object().unwrap();
    for (key, value) in &expected {
        assert_eq!(got.get(key), Some(value), "{key}");
    }
}

/// A dead `lanzado` shares one function too: the Caido sweep writes exactly
/// the shared Caido fields plus its own clock stamp.
#[test]
fn a_caido_sweep_writes_the_shared_caido_fields() {
    let age = stuck::DEAD_DEV_GRACE_S + 100.0;
    let (_, effects) = run(
        FakeWorld::default(),
        one("r1", receipt("r1", "lanzado", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({"ts": NOW - age})))],
        NOW,
        Effects::default(),
    );
    let swept = &effects.receipts["r1"];
    let reason = stuck::reason_for("lanzado").unwrap();
    assert_eq!(swept["status"], stuck::CAIDO_STATUS);
    assert_eq!(swept["motivo"].as_str().unwrap(), reason);
    let mut expected = stuck::caido_fields(&reason);
    expected.insert("avisado_ts".into(), NOW.into());
    let got = swept.as_object().unwrap();
    for (key, value) in &expected {
        assert_eq!(got.get(key), Some(value), "{key}");
    }
}

/// An old `en_gate` receipt with a green verdict and no live row waits for
/// register/signature: it keeps its receipt however old. A red verdict with
/// no new row, or no verdict at all, lets it go.
#[test]
fn old_en_gate_receipt_with_a_green_verdict_and_no_live_row_keeps_its_receipt() {
    let age = stuck::STUCK_TIMEOUT_S + 3600.0;
    // Rule level: a terminal `ok` entrega row for the pedido keeps it.
    let (_dir, inbox) = mailbox();
    write_gate(
        inbox.parent().unwrap(),
        &[
            json!({"id": "G-7", "seq": 7, "tipo": "entrega", "estado": "ok",
                 "ticket": "T-9", "request_id": "r1"}),
        ],
    );
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt("r1", "en_gate", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({})))],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "en_gate");
    assert!(effects.notices.is_empty());
    // Pure decision: green keeps, red and nothing let go.
    let old = receipt("r1", "en_gate", age);
    let input = |verdict| stuck::Input {
        state: "en_gate",
        session_alive: false,
        work_on_disk: false,
        queue_held: false,
        gate_live: false,
        gate_verdict: verdict,
        recent_activity: false,
        started: Some(NOW - age),
        attempt_cap_s: stuck::STUCK_TIMEOUT_S,
        sesion_ya_reanudada: false,
        corte_en_margen: false,
        trabajo_vivo: false,
        now: NOW,
    };
    assert_eq!(
        stuck::decide(&input(Some(stuck::GateVerdict::Green)), &old),
        None
    );
    assert!(stuck::decide(&input(Some(stuck::GateVerdict::Red)), &old).is_some());
    assert!(stuck::decide(&input(None), &old).is_some());
}

/// Case 72913: the gate died without a verdict (`interrumpido`, no record):
/// the old `en_gate` receipt leaves limbo with reason and notice.
#[test]
fn en_gate_whose_gate_died_without_a_verdict_is_swept() {
    let age = stuck::STUCK_TIMEOUT_S + 3600.0;
    let (_dir, inbox) = mailbox();
    write_gate(
        inbox.parent().unwrap(),
        &[
            json!({"id": "G-3101", "seq": 1, "tipo": "entrega", "estado": "interrumpido",
                 "ticket": "T-9", "request_id": "r1",
                 "detalle": "worker muerto: sin veredicto"}),
        ],
    );
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt("r1", "en_gate", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({})))],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "descartado");
    assert!(effects.receipts["r1"]["motivo"]
        .as_str()
        .unwrap()
        .starts_with("atascado: en_gate"));
    assert_eq!(effects.notices.len(), 1);
}

/// The verdict map: only real judgements count, newest first.
#[test]
fn gate_verdict_maps_only_real_judgements_newest_first() {
    use relay_gate::cola::Entrada;
    fn row(seq: u64, estado: &str, verdict: Option<&str>) -> Entrada {
        serde_json::from_value(json!({"id": format!("G-{seq}"), "seq": seq, "tipo": "entrega",
            "estado": estado, "ticket": "T-9", "request_id": "r1",
            "veredicto": verdict.map(|estado| json!({"estado": estado, "detalle": "d", "ts": 1.0}))}))
        .unwrap()
    }
    let green = Some(stuck::GateVerdict::Green);
    let red = Some(stuck::GateVerdict::Red);
    assert_eq!(stuck::gate_verdict(&[], "r1"), None);
    assert_eq!(stuck::gate_verdict(&[row(1, "ok", None)], "r1"), green);
    assert_eq!(stuck::gate_verdict(&[row(1, "rojo", None)], "r1"), red);
    assert_eq!(stuck::gate_verdict(&[row(1, "error", None)], "r1"), red);
    // A dead gate without a record judges nothing (case 72913).
    assert_eq!(
        stuck::gate_verdict(&[row(1, "interrumpido", None)], "r1"),
        None
    );
    // The newest row rules: a retry supersedes the old red, and vice versa.
    assert_eq!(
        stuck::gate_verdict(&[row(1, "rojo", None), row(2, "ok", None)], "r1"),
        green
    );
    assert_eq!(
        stuck::gate_verdict(&[row(1, "ok", None), row(2, "rojo", None)], "r1"),
        red
    );
    // The run's own record wins over a stale row state.
    assert_eq!(
        stuck::gate_verdict(&[row(1, "error", Some("ok"))], "r1"),
        green
    );
    // Merges, forwarding pointers and other pedidos judge nothing here.
    let merge: Entrada = serde_json::from_value(
        json!({"id": "G-9", "seq": 9, "tipo": "merge", "estado": "ok", "request_id": "r1"}),
    )
    .unwrap();
    assert_eq!(stuck::gate_verdict(&[merge], "r1"), None);
    assert_eq!(
        stuck::gate_verdict(&[row(1, "ok", None), row(2, "reemplazado", None)], "r1"),
        green
    );
    assert_eq!(stuck::gate_verdict(&[row(1, "ok", None)], "otro"), None);
    // The verdict also rides under `origen` (retired rows).
    let via_origen: Entrada = serde_json::from_value(
        json!({"id": "G-3", "seq": 3, "tipo": "entrega", "estado": "rojo",
               "origen": {"request_id": "r1"}}),
    )
    .unwrap();
    assert_eq!(stuck::gate_verdict(&[via_origen], "r1"), red);
}

/// An old red delivery receipt in `en_gate` ends `descartado` with reason and
/// notice, with no human involved.
#[test]
fn old_red_en_gate_receipt_is_discarded_with_reason_and_one_notice() {
    let age = stuck::STUCK_TIMEOUT_S + 3600.0;
    let mut red = receipt("r1", "en_gate", age);
    red["rojo"] = json!({"base": "b", "head": "h"});
    red["commit"] = json!("c1");
    let entries = vec![("r1".into(), entry("r1", "T-9", json!({})))];
    let (_, effects) = run(
        FakeWorld::default(),
        one("r1", red),
        entries.clone(),
        NOW,
        Effects::default(),
    );
    let swept = &effects.receipts["r1"];
    assert_eq!(swept["status"], "descartado");
    assert_eq!(
        swept["motivo"].as_str().unwrap(),
        stuck::reason_for("en_gate").unwrap()
    );
    assert_eq!(effects.notices.len(), 1);
    assert_eq!(effects.notices[0].0, "PM-q");
    assert_eq!(effects.notices[0].1, "T-9");
    assert!(
        effects.notices[0].2.contains("r1"),
        "the notice names the receipt"
    );
    // A second pass over the swept receipt sends nothing again.
    let (_, effects) = run(
        FakeWorld::default(),
        one("r1", Value::Null),
        entries,
        NOW + 3600.0,
        effects,
    );
    assert_eq!(effects.notices.len(), 1, "exactly one notice ever");
    assert_eq!(effects.receipts["r1"]["status"], "descartado");
}

/// A `lanzado` receipt with no live session past the grace moves to `Caido`
/// by event with reason and notice; its dependent stops being blocked.
#[test]
fn launched_receipt_without_live_session_leaves_limbo_and_unblocks_dependent() {
    let age = stuck::DEAD_DEV_GRACE_S + 100.0;
    let receipts = one("blocker", receipt("blocker", "lanzado", age));
    let entries = vec![(
        "blocker".into(),
        entry("blocker", "T-9", json!({"ts": NOW - age})),
    )];
    assert!(cola_lanzar::abierto("lanzado", false));
    let (_, effects) = run(
        FakeWorld::default(),
        receipts,
        entries,
        NOW,
        Effects::default(),
    );
    let swept = &effects.receipts["blocker"];
    assert_eq!(swept["status"], stuck::CAIDO_STATUS);
    assert!(swept["motivo"]
        .as_str()
        .unwrap()
        .starts_with("atascado: lanzado"));
    assert_eq!(effects.notices.len(), 1);
    assert!(effects.notices[0].2.contains("blocker"));
    assert!(effects.notices[0].2.contains("Caido"));
    // The row derives from receipts: a Caido blocker no longer blocks.
    assert!(!cola_lanzar::abierto(
        swept["status"].as_str().unwrap(),
        false
    ));
    assert_eq!(
        cola_lanzar::pedido_abierto(
            &[],
            &[cola_lanzar::EntradaCola {
                id: "blocker".into(),
                ticket: Some("T-9".into()),
                estado: swept["status"].as_str().unwrap().into(),
            }],
            "T-9",
            false,
        ),
        None,
        "no open request left for the ticket"
    );
}

/// A live dev under its per-attempt cap and a fresh receipt keep theirs:
/// the sweep only takes dead ends.
#[test]
fn live_dev_fresh_receipt_or_live_gate_keep_theirs() {
    let age = stuck::STUCK_TIMEOUT_S + 100.0;
    // Live session under the cap: the dev still owns the receipt.
    let (_, effects) = run(
        FakeWorld {
            alive: true,
            work: false,
            activity: false,
            ..FakeWorld::default()
        },
        one("r1", receipt("r1", "lanzado", age)),
        vec![(
            "r1".into(),
            entry(
                "r1",
                "T-9",
                json!({"ts": NOW - stuck::STUCK_TIMEOUT_S + 60.0}),
            ),
        )],
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
    // Fresh receipt: the deadline has not passed.
    let (_, effects) = run(
        FakeWorld::default(),
        one("r2", receipt("r2", "encolado", 60.0)),
        vec![("r2".into(), entry("r2", "T-9", json!({"ts": NOW - 60.0})))],
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r2"]["status"], "encolado");
    assert!(effects.notices.is_empty());
    // Pure decision: a live gate row keeps an old `en_gate` receipt, a dead
    // one lets it go.
    let receipt = receipt("r3", "en_gate", age);
    let live = stuck::Input {
        state: "en_gate",
        session_alive: false,
        work_on_disk: false,
        queue_held: false,
        gate_live: true,
        gate_verdict: None,
        recent_activity: false,
        started: Some(NOW - age),
        attempt_cap_s: stuck::STUCK_TIMEOUT_S,
        sesion_ya_reanudada: false,
        corte_en_margen: false,
        trabajo_vivo: false,
        now: NOW,
    };
    assert_eq!(stuck::decide(&live, &receipt), None);
    let dead = stuck::Input {
        gate_live: false,
        ..live
    };
    assert_eq!(dead.state, "en_gate");
    assert!(stuck::decide(&dead, &receipt).is_some());
    // An already swept receipt is never notified twice.
    let mut swept = receipt.clone();
    swept["motivo"] = json!(stuck::reason_for("en_gate").unwrap());
    assert_eq!(stuck::decide(&dead, &swept), None);
}

/// Every transitory state has its owner-wide deadline in one place: the
/// sweep of the state catalog leaves no transitory state without one.
#[test]
fn every_transitory_state_has_a_deadline_in_one_place() {
    // The three owner-wide transitory states, in both spellings.
    for state in [
        "encolado",
        "lanzado",
        "en_gate",
        "queued",
        "launched",
        "launching",
        "in_gate",
    ] {
        assert!(stuck::canonical(state).is_some(), "{state} has no deadline");
        assert!(
            stuck::reason_for(state).unwrap().starts_with("atascado:"),
            "{state} reason"
        );
    }
    // One home: every transitory spelling resolves to the same canonical name.
    for state in ["encolado", "lanzado", "en_gate"] {
        assert_eq!(stuck::canonical(state), Some(state));
    }
    // The full catalog: each state the machine reads or writes either needs
    // a deadline (transitory) or explicitly needs none (everything else).
    let mut catalog: Vec<&str> = vec!["encolado", "lanzado", "en_gate"];
    catalog.extend(cola_lanzar::ABIERTOS.iter().copied());
    catalog.extend(cola_lanzar::CON_RECIBO.iter().copied());
    catalog.extend(cola_lanzar::TERMINALES.iter().copied());
    catalog.extend(cola_lanzar::LEGADO.iter().copied());
    catalog.extend(cola_lanzar::VIVOS.iter().copied());
    for state in catalog {
        let needs = stuck::canonical(state).is_some();
        assert_eq!(
            stuck::reason_for(state).is_some(),
            needs,
            "{state}: deadline coverage disagrees with transitory set"
        );
    }
    // Terminal and resting states never get one.
    for state in [
        "closed",
        "descartado",
        "discarded",
        "superseded",
        "dropped",
        "bloqueado",
        "blocked",
        "entregado",
        "delivered",
        "registrado",
        "firmado",
        "mergeado",
        "cerrado",
        "sin_entrega",
        "excepcion",
    ] {
        assert_eq!(stuck::reason_for(state), None, "{state}");
    }
}

/// CAIDO-LIBERA-TARGET: the Caido sweep frees the same `<worktree>/target`
/// the manual discard frees, keeping worktree and code, and reports the
/// bytes on the terminal receipt. Without `target` nothing fails.
#[test]
fn a_stuck_sweep_frees_target_and_keeps_the_code() {
    let wt = tempfile::tempdir().unwrap();
    let dir = wt.path().join("wt");
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::write(dir.join("target").join("blob.o"), vec![7u8; 512]).unwrap();
    std::fs::write(dir.join("codigo.rs"), b"fn main() {}").unwrap();
    let age = stuck::DEAD_DEV_GRACE_S + 100.0;
    let (_, effects) = run(
        FakeWorld::default(),
        one("r1", receipt("r1", "lanzado", age)),
        vec![(
            "r1".into(),
            entry(
                "r1",
                "T-9",
                json!({"directory": dir.to_string_lossy(), "ts": NOW - age}),
            ),
        )],
        NOW,
        Effects::default(),
    );
    let swept = &effects.receipts["r1"];
    assert_eq!(swept["status"], stuck::CAIDO_STATUS);
    assert!(
        swept["target_liberado"].as_u64().is_some_and(|n| n >= 512),
        "{swept}"
    );
    assert!(!dir.join("target").exists(), "target goes");
    assert!(dir.join("codigo.rs").is_file(), "code stays");
    assert!(dir.is_dir(), "the worktree stays");

    // Without `target` the sweep still lands terminal with zero reported.
    let wt2 = tempfile::tempdir().unwrap();
    let dir2 = wt2.path().join("wt");
    std::fs::create_dir_all(&dir2).unwrap();
    let (_, effects) = run(
        FakeWorld::default(),
        one("r2", receipt("r2", "lanzado", age)),
        vec![(
            "r2".into(),
            entry(
                "r2",
                "T-9",
                json!({"directory": dir2.to_string_lossy(), "ts": NOW - age}),
            ),
        )],
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r2"]["status"], stuck::CAIDO_STATUS);
    assert_eq!(effects.receipts["r2"]["target_liberado"], json!(0));
    assert!(dir2.is_dir(), "no target, no failure");
}

/// DEV-INTERRUMPIDO-CAIDO: a `lanzado` whose dev is dead and whose worktree
/// holds no work moves to `Caido` by event after the 10 min grace (not 6 h),
/// with the `sin dev` reason and one notice to the PM.
#[test]
fn dead_dev_without_work_past_the_grace_is_swept_with_the_dead_reason() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0; // 11 min
    let (_, effects) = run(
        FakeWorld::default(),
        one("r1", receipt("r1", "lanzado", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({"ts": NOW - age})))],
        NOW,
        Effects::default(),
    );
    let swept = &effects.receipts["r1"];
    assert_eq!(swept["status"], stuck::CAIDO_STATUS);
    assert_eq!(
        swept["motivo"].as_str().unwrap(),
        format!(
            "atascado: lanzado sin dev {}s",
            stuck::DEAD_DEV_GRACE_S as u64
        )
    );
    assert!(stuck::already_swept(swept));
    assert_eq!(effects.notices.len(), 1);
    assert_eq!(effects.notices[0].0, "PM-q");
    assert_eq!(effects.notices[0].1, "T-9");
    assert!(effects.notices[0].2.contains("r1"), "the notice names it");
    assert!(
        effects.notices[0].2.contains("Caido"),
        "the notice names Caido"
    );
    assert!(
        effects.notices[0].2.contains("--retry"),
        "relaunch is one command"
    );
}

/// DEV-MUERTO-PRONTO: inside the grace a dead `lanzado` is kept — the
/// session may still be starting or being reported alive.
#[test]
fn dead_dev_inside_the_grace_keeps_its_receipt() {
    let age = stuck::DEAD_DEV_GRACE_S - 300.0; // 5 min
    let (_, effects) = run(
        FakeWorld::default(),
        one("r1", receipt("r1", "lanzado", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({"ts": NOW - age})))],
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
}

/// DEV-INTERRUMPIDO-CAIDO: a dead `lanzado` with work on disk (commits past
/// base or uncommitted changes) moves to `Caido` by event, never to a
/// discard: the worktree and branch stay and the PM gets one `[encargo]`
/// naming the rescued path; a second sweep does not repeat it.
#[test]
fn dead_dev_with_work_on_disk_keeps_its_receipt_and_notifies_once() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0; // 11 min
    let wt = tempfile::tempdir().unwrap();
    let dir = wt.path().join("wt");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("codigo.rs"), b"fn main() {}").unwrap();
    let entries = vec![(
        "r1".into(),
        entry(
            "r1",
            "T-9",
            json!({"ts": NOW - age, "directory": dir.to_string_lossy()}),
        ),
    )];
    let world = FakeWorld {
        alive: false,
        work: true,
        activity: false,
        ..FakeWorld::default()
    };
    let (_, effects) = run(
        world,
        one("r1", receipt("r1", "lanzado", age)),
        entries.clone(),
        NOW,
        Effects::default(),
    );
    let swept = &effects.receipts["r1"];
    assert_eq!(swept["status"], stuck::CAIDO_STATUS);
    assert!(swept["motivo"]
        .as_str()
        .unwrap()
        .starts_with("atascado: lanzado"));
    assert!(stuck::already_swept(swept));
    assert_eq!(effects.notices.len(), 1);
    assert_eq!(effects.notices[0].0, "PM-q");
    assert_eq!(effects.notices[0].1, "T-9");
    assert!(
        effects.notices[0].2.starts_with("[encargo]"),
        "{}",
        effects.notices[0].2
    );
    assert!(effects.notices[0].2.contains("r1"));
    assert!(effects.notices[0].2.contains("T-9"));
    assert!(
        effects.notices[0].2.contains(&*dir.to_string_lossy()),
        "the notice names the rescued path"
    );
    assert!(
        effects.notices[0].2.contains("--retry"),
        "relaunch is one command"
    );
    assert!(dir.is_dir(), "the worktree stays");
    assert!(dir.join("codigo.rs").is_file(), "the code stays");
    // A second sweep over the Caido receipt sends nothing again.
    let (_, effects) = run(
        FakeWorld {
            alive: false,
            work: true,
            activity: false,
            ..FakeWorld::default()
        },
        one("r1", Value::Null),
        entries,
        NOW + 3600.0,
        effects,
    );
    assert_eq!(effects.notices.len(), 1, "exactly one encargo ever");
    assert_eq!(effects.receipts["r1"]["status"], stuck::CAIDO_STATUS);
}

/// A dead `lanzado` with retries left is relaunched `--retry` from its
/// branch tip by the motor itself, with the closed cause, and nobody is
/// told: no notice to the PM and none to the PO.
#[test]
fn dead_dev_with_retries_left_relaunches_automatically_without_notifying() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0;
    let receipt = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q", "project": "/repo",
                         "status": "lanzado", "session": "ses-1", "created": NOW - age});
    let world = FakeWorld {
        alive: false,
        work: true,
        ..FakeWorld::default()
    };
    let (world, effects) = run(
        world,
        one("r1", receipt),
        vec![(
            "r1".into(),
            entry(
                "r1",
                "T-9",
                json!({"ts": NOW - age, "prompt": "/g/prompts/T-9.md", "session": "ses-1",
                       "harness": "opencode", "modelo": "modelo-x"}),
            ),
        )],
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r1"]["status"], stuck::CAIDO_STATUS);
    assert_eq!(effects.receipts["r1"]["causa"], "sin-avance");
    assert!(
        effects.notices.is_empty(),
        "nobody is told: {:?}",
        effects.notices
    );
    assert_eq!(world.calls.len(), 1, "one relaunch: {:?}", world.calls);
    let call = &world.calls[0];
    assert!(call.starts_with("inbox lanzar "), "{call}");
    assert!(call.contains("--ticket T-9"), "{call}");
    assert!(call.contains("--prompt /g/prompts/T-9.md"), "{call}");
    // Under launchd (cwd `/`) an enqueue without `--repo` is rejected a
    // priori, and a `--modelo` born launch must come back on its model,
    // not on `[roles.dev]`: the dead attempt's fields ride along.
    assert!(
        call.contains(
            "--repo /repo --harness opencode --modelo modelo-x --retry --causa sin-avance"
        ),
        "{call}"
    );
}

/// The third death with the same cause is not relaunched again: one single
/// escalation to the PO names the command, and a later sweep repeats
/// nothing (the receipt already landed `Caido`).
#[test]
fn third_dead_dev_with_the_same_cause_escalates_once_to_the_po() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0;
    let (_dir, inbox) = mailbox();
    let receipt = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q", "project": "/repo",
                         "status": "lanzado", "session": "ses-1", "created": NOW - age});
    let entries = vec![(
        "r1".into(),
        entry(
            "r1",
            "T-9",
            json!({"ts": NOW - age, "prompt": "/g/prompts/T-9.md", "session": "ses-1"}),
        ),
    )];
    let world = FakeWorld {
        alive: false,
        work: true,
        auto_retries: stuck::TOPE_REINTENTOS_AUTO,
        ..FakeWorld::default()
    };
    let (world, effects) = run_in(
        world,
        one("r1", receipt),
        entries.clone(),
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], stuck::CAIDO_STATUS);
    assert!(
        world.calls.is_empty(),
        "no third relaunch: {:?}",
        world.calls
    );
    assert_eq!(
        effects.notices.len(),
        1,
        "one escalation: {:?}",
        effects.notices
    );
    assert_eq!(effects.notices[0].0, "owner", "to the PO");
    assert!(
        effects.notices[0].2.contains(
            "--ticket T-9 --prompt /g/prompts/T-9.md --repo /repo --retry --causa sin-avance"
        ),
        "names the command: {}",
        effects.notices[0].2
    );
    // A later sweep over the landed receipt escalates nothing again.
    let swept = effects.receipts["r1"].clone();
    let (world, effects) = run_in(
        FakeWorld {
            alive: false,
            work: true,
            auto_retries: stuck::TOPE_REINTENTOS_AUTO,
            ..FakeWorld::default()
        },
        one("r1", swept),
        entries,
        NOW + 3600.0,
        Effects::default(),
        &inbox,
    );
    assert!(world.calls.is_empty());
    assert!(effects.notices.is_empty(), "still one escalation ever");
}

/// RELANZAR-ACOTADO ronda 1: the ticket commitment is already open for the
/// dev since the launch (`encolar` opens it, `Caido` does not close it),
/// so the third death must still escalate to the PO — a plain ensure would
/// merge into the dev's row (`is_new = false`) and tell nobody.
#[test]
fn third_dead_dev_with_the_ticket_commitment_already_open_escalates_to_the_po() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0;
    let (_dir, inbox) = mailbox();
    // The commitment `encolar` opens at launch: holder `dev-T-9`, asked by
    // the PM, keyed by the request id (encolar.rs `abrir_compromiso_dev`).
    {
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let facts = relay_avisos::siguiente::Hechos::default();
        let abierto = relay_avisos::compromiso::asegurar_compromiso(
            &base,
            &relay_avisos::compromiso::EnsureRequest {
                holder: "dev-T-9",
                message_id: "r1",
                sender: "PM-q",
                when: "2026-12-21 16:00 -0300",
                object: "ticket:T-9",
                origin: "lanzador",
                facts: &facts,
            },
        )
        .unwrap();
        assert!(abierto.is_new, "encolar opens the ticket row for the dev");
    }
    let receipt = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q", "project": "/repo",
                         "status": "lanzado", "session": "ses-1", "created": NOW - age});
    let entries = vec![(
        "r1".into(),
        entry(
            "r1",
            "T-9",
            json!({"ts": NOW - age, "prompt": "/g/prompts/T-9.md", "session": "ses-1"}),
        ),
    )];
    let world = FakeWorld {
        alive: false,
        work: true,
        auto_retries: stuck::TOPE_REINTENTOS_AUTO,
        ..FakeWorld::default()
    };
    let (world, effects) = run_in(
        world,
        one("r1", receipt),
        entries,
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], stuck::CAIDO_STATUS);
    assert!(
        world.calls.is_empty(),
        "no third relaunch: {:?}",
        world.calls
    );
    assert_eq!(
        effects.notices.len(),
        1,
        "one escalation to the PO even with the dev row open: {:?}",
        effects.notices
    );
    assert_eq!(effects.notices[0].0, "owner", "to the PO");
    assert!(
        effects.notices[0].2.contains(
            "--ticket T-9 --prompt /g/prompts/T-9.md --repo /repo --retry --causa sin-avance"
        ),
        "names the command: {}",
        effects.notices[0].2
    );
    // And the open ticket row now stands on the PO, not on the dead dev.
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    let abierto = relay_log::compromiso::abierta_del_objeto(&base, "ticket:T-9")
        .unwrap()
        .expect("the ticket commitment stays open, on the PO");
    assert_eq!(abierto.para, "owner");
}

/// RELANZAR-ACOTADO ronda 2: the ladder may already have climbed the
/// ticket commitment onto the PO before the third death (the 30 min rung).
/// Re-ensuring it for the PO then merges with `is_new = false`, so the
/// notice cannot be decided by `is_new`: this pedido has no `Escalated`
/// fact yet, and that fact — not the merge — is what tells the PO.
#[test]
fn third_dead_dev_with_the_ticket_commitment_already_on_the_po_escalates_to_the_po() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0;
    let (_dir, inbox) = mailbox();
    {
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let facts = relay_avisos::siguiente::Hechos::default();
        let abierto = relay_avisos::compromiso::asegurar_compromiso(
            &base,
            &relay_avisos::compromiso::EnsureRequest {
                holder: "owner",
                message_id: "aviso-previo",
                sender: "PM-q",
                when: "2026-12-21 16:00 -0300",
                object: "ticket:T-9",
                origin: "lanzador",
                facts: &facts,
            },
        )
        .unwrap();
        assert!(abierto.is_new, "the ticket row already stands on the PO");
        assert_eq!(abierto.encargo.para, "owner");
    }
    let receipt = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q", "project": "/repo",
                         "status": "lanzado", "session": "ses-1", "created": NOW - age});
    let entries = vec![(
        "r1".into(),
        entry(
            "r1",
            "T-9",
            json!({"ts": NOW - age, "prompt": "/g/prompts/T-9.md", "session": "ses-1"}),
        ),
    )];
    let world = FakeWorld {
        alive: false,
        work: true,
        auto_retries: stuck::TOPE_REINTENTOS_AUTO,
        ..FakeWorld::default()
    };
    let (world, effects) = run_in(
        world,
        one("r1", receipt),
        entries,
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], stuck::CAIDO_STATUS);
    assert!(
        world.calls.is_empty(),
        "no third relaunch: {:?}",
        world.calls
    );
    assert_eq!(
        effects.notices.len(),
        1,
        "one escalation to the PO even with its row already open: {:?}",
        effects.notices
    );
    assert_eq!(effects.notices[0].0, "owner", "to the PO");
    assert!(
        effects.notices[0].2.contains(
            "--ticket T-9 --prompt /g/prompts/T-9.md --repo /repo --retry --causa sin-avance"
        ),
        "names the executable command: {}",
        effects.notices[0].2
    );
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    let abierto = relay_log::compromiso::abierta_del_objeto(&base, "ticket:T-9")
        .unwrap()
        .expect("the ticket commitment stays open, on the PO");
    assert_eq!(abierto.para, "owner");
}

/// RELANZAR-ACOTADO ronda 2: without a recorded `project` there is no
/// `--repo` to relaunch with, and `encolar` rejects an enqueue without
/// one under launchd's cwd `/` — so nothing is fired and the legacy
/// notice stands instead of a relaunch doomed to refuse. Exercised on
/// the rule directly: `pasar` skips project-less receipts before any
/// rule runs, so the guard lives below that skip.
#[test]
fn dead_dev_without_a_project_is_not_relaunched_and_gets_the_legacy_notice() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0;
    let mut receipt = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q",
                             "status": "lanzado", "session": "ses-1", "created": NOW - age});
    let entry = entry(
        "r1",
        "T-9",
        json!({"ts": NOW - age, "prompt": "/g/prompts/T-9.md", "session": "ses-1",
               "project": ""}),
    );
    let cell = RefCell::new(FakeWorld {
        alive: false,
        work: true,
        ..FakeWorld::default()
    });
    let mut effects = Effects::default();
    {
        let mut context = Contexto {
            inbox: Path::new("/g/inbox"),
            ahora: NOW,
            po: "owner",
            efectos: &mut effects,
        };
        let mut rule = Stuck {
            mundo: &cell,
            inbox: Path::new("/g/inbox").to_path_buf(),
        };
        rule.avanzar(&mut context, &entry, &mut receipt).unwrap();
    }
    let world = cell.into_inner();
    assert_eq!(receipt["status"], stuck::CAIDO_STATUS);
    assert!(
        world.calls.is_empty(),
        "no relaunch without --repo: {:?}",
        world.calls
    );
    assert_eq!(
        effects.notices.len(),
        1,
        "the legacy notice: {:?}",
        effects.notices
    );
    assert_eq!(effects.notices[0].0, "PM-q", "to the PM");
    assert!(
        effects.notices[0].2.starts_with("[encargo]"),
        "{}",
        effects.notices[0].2
    );
}

/// DEV-MUERTO-PRONTO: a `lanzado` with a live dev is never swept by the
/// dead-dev grace nor by the receipt's age; only the per-attempt cap
/// (DEV-VIDA-INTENTO point 4, counted from the launch) ends it.
#[test]
fn live_dev_under_the_attempt_cap_keeps_its_receipt_however_old() {
    let age = 7.0 * 3600.0;
    let launched = stuck::STUCK_TIMEOUT_S - 3600.0;
    let (_, effects) = run(
        FakeWorld {
            alive: true,
            work: false,
            activity: false,
            ..FakeWorld::default()
        },
        one("r1", receipt("r1", "lanzado", age)),
        vec![(
            "r1".into(),
            entry("r1", "T-9", json!({"ts": NOW - launched})),
        )],
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
}

/// DEV-INTERRUMPIDO-CAIDO: the aborted `lanzado` the sweep moves to
/// `sin_entrega` lands `Caido` by event when the single writer records it:
/// `pending -> lanzado -> sin_entrega` projects `Lanzado, Arrancado, Caido`.
#[test]
fn aborted_lanzado_sin_entrega_lands_caido_by_event() {
    use relay_core::ids::PedidoId;
    let id = "T-9-CAIDO--PM-q--001";
    let base_sha = "a".repeat(40);
    // The sweep first: a dead dev past the grace moves to `sin_entrega`.
    let age = stuck::DEAD_DEV_GRACE_S + 60.0;
    let (_, effects) = run(
        FakeWorld::default(),
        one("r1", receipt("r1", "lanzado", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({"ts": NOW - age})))],
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r1"]["status"], stuck::CAIDO_STATUS);
    let motivo = effects.receipts["r1"]["motivo"]
        .as_str()
        .unwrap()
        .to_string();

    // The single writer then: the same `sin_entrega` payload is one `Caido`
    // event from `Trabajando`.
    let (_dir, inbox) = mailbox();
    let mut base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    let pedido = PedidoId::nuevo(id).unwrap();
    let write = |base: &mut rusqlite::Connection, status: &str, motivo: &str, n: i64| {
        let datos = serde_json::json!({
            "id": id, "ticket": "T-9-CAIDO", "branch": format!("dev/{id}"),
            "base": base_sha, "intento": "I-1", "session": "ses-1",
            "commit": base_sha, "por": "dev-test",
            "status": status, "motivo": motivo,
        });
        relay_log::registrar_recibo(
            base,
            &inbox,
            &pedido,
            &datos,
            "2026-12-15T00:00:00Z",
            "dev-test",
            &format!("caido-by-event#{n}"),
        )
        .unwrap()
    };
    write(&mut base, "pending", "", 0);
    write(&mut base, "lanzado", "", 1);
    write(&mut base, "sin_entrega", &motivo, 2);
    let tipos: Vec<String> = base
        .prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id")
        .unwrap()
        .query_map([id], |f| f.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(tipos, ["Lanzado", "Arrancado", "Caido"]);
    let vigente = relay_log::proyeccion::leer(&base, &pedido)
        .unwrap()
        .unwrap();
    assert_eq!(vigente.estado().nombre(), "Caido");
}

/// GATE-RANURA-UNICA: a dev that queued its delivery and then ended is not
/// a dead dev. While its gate row lives, or after a green verdict, the
/// `lanzado` receipt stays. A red verdict keeps it too: the dev delivered
/// and the rework is the PM's (ROJO-NO-ES-CAIDO). Only no gate at all lets
/// it fall to `Caido` past the short grace.
#[test]
fn dead_lanzado_with_a_queued_or_green_gate_keeps_its_receipt() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0;
    let old = receipt("r1", "lanzado", age);
    let input = |gate_live, verdict| stuck::Input {
        state: "lanzado",
        session_alive: false,
        work_on_disk: false,
        queue_held: false,
        gate_live,
        gate_verdict: verdict,
        recent_activity: false,
        started: Some(NOW - age),
        attempt_cap_s: stuck::STUCK_TIMEOUT_S,
        sesion_ya_reanudada: false,
        corte_en_margen: false,
        trabajo_vivo: false,
        now: NOW,
    };
    assert_eq!(stuck::decide(&input(true, None), &old), None);
    assert_eq!(
        stuck::decide(&input(false, Some(stuck::GateVerdict::Green)), &old),
        None
    );
    assert_eq!(
        stuck::decide(&input(false, Some(stuck::GateVerdict::Red)), &old),
        None,
        "a red delivery awaits rework, it is not a dead dev"
    );
    assert!(stuck::decide(&input(false, None), &old).is_some());
}

/// DEV-CAIDO-EN-CORRECCION point 1: a correction reuses the pedido id,
/// so a gate verdict queued by the previous attempt (green or red) does
/// not keep the dev of the attempt in course: dead and past the grace,
/// the rework `lanzado` goes `Caido`.
#[test]
fn a_dead_rework_lanzado_with_only_a_previous_attempts_gate_goes_caido() {
    for estado in ["ok", "rojo"] {
        let (_dir, inbox) = mailbox();
        let first = NOW - 7200.0;
        let second = NOW - 1800.0;
        seed_attempt_starts(
            &inbox,
            "r1",
            &[
                (first, "Lanzado", "I-1"),
                (first + 300.0, "Arrancado", "I-1"),
                (second - 120.0, "Reintentado", "I-2"),
                (second, "Arrancado", "I-2"),
            ],
        );
        write_gate(
            inbox.parent().unwrap(),
            &[
                json!({"id": "G-1", "seq": 1, "tipo": "entrega", "estado": estado,
                     "ticket": "T-9", "request_id": "r1",
                     "encolado_ts": first + 600.0}),
            ],
        );
        let (_, effects) = run_in(
            FakeWorld::default(),
            one("r1", receipt("r1", "lanzado", NOW - first)),
            vec![("r1".into(), entry("r1", "T-9", json!({"ts": first})))],
            NOW,
            Effects::default(),
            &inbox,
        );
        assert_eq!(
            effects.receipts["r1"]["status"],
            stuck::CAIDO_STATUS,
            "{estado}"
        );
        assert!(
            effects.receipts["r1"]["motivo"]
                .as_str()
                .unwrap()
                .starts_with("atascado: lanzado"),
            "{estado}"
        );
    }
}

/// DEV-CAIDO-EN-CORRECCION point 2: the stuck clock of a rework counts
/// from the last attempt's start (its `Arrancado` event), not from the
/// first launch stamps the entry and receipt still carry.
#[test]
fn the_stuck_clock_of_a_rework_counts_from_its_last_attempt_start() {
    let (_dir, inbox) = mailbox();
    let first = NOW - 7200.0;
    let second = NOW - 300.0;
    seed_attempt_starts(
        &inbox,
        "r1",
        &[
            (first, "Lanzado", "I-1"),
            (first + 300.0, "Arrancado", "I-1"),
            (second - 120.0, "Reintentado", "I-2"),
            (second, "Arrancado", "I-2"),
        ],
    );
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt("r1", "lanzado", NOW - first)),
        vec![("r1".into(), entry("r1", "T-9", json!({"ts": first})))],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
}

/// DEV-CAIDO-EN-CORRECCION point 1, positive side: a green gate queued
/// inside the attempt in course still owns its `lanzado`, even after
/// the dev session ended.
#[test]
fn a_lanzado_with_a_green_gate_queued_inside_the_current_attempt_keeps_its_receipt() {
    let (_dir, inbox) = mailbox();
    let first = NOW - 7200.0;
    let second = NOW - 1800.0;
    seed_attempt_starts(
        &inbox,
        "r1",
        &[
            (first, "Lanzado", "I-1"),
            (first + 300.0, "Arrancado", "I-1"),
            (second - 120.0, "Reintentado", "I-2"),
            (second, "Arrancado", "I-2"),
        ],
    );
    write_gate(
        inbox.parent().unwrap(),
        &[
            json!({"id": "G-2", "seq": 2, "tipo": "entrega", "estado": "ok",
                 "ticket": "T-9", "request_id": "r1",
                 "encolado_ts": second + 300.0}),
        ],
    );
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt("r1", "lanzado", NOW - first)),
        vec![("r1".into(), entry("r1", "T-9", json!({"ts": first})))],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
}

/// DEV-CAIDO-EN-CORRECCION point 3: when the gate row carries no
/// enqueue time, or the attempt start cannot be known at all, the
/// pedido is conserved, as before.
#[test]
fn a_lanzado_with_an_unknown_attempt_or_gate_enqueue_time_keeps_its_receipt() {
    // Known attempt start (events), gate row with no `encolado_ts`.
    let (_dir, inbox) = mailbox();
    let first = NOW - 7200.0;
    let second = NOW - 1800.0;
    seed_attempt_starts(
        &inbox,
        "r1",
        &[
            (first, "Lanzado", "I-1"),
            (first + 300.0, "Arrancado", "I-1"),
            (second - 120.0, "Reintentado", "I-2"),
            (second, "Arrancado", "I-2"),
        ],
    );
    write_gate(
        inbox.parent().unwrap(),
        &[
            json!({"id": "G-1", "seq": 1, "tipo": "entrega", "estado": "ok",
                 "ticket": "T-9", "request_id": "r1"}),
        ],
    );
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt("r1", "lanzado", NOW - first)),
        vec![("r1".into(), entry("r1", "T-9", json!({"ts": first})))],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());

    // No attempt stamp anywhere: no events, no receipt/entry stamps,
    // no receipt file and no base row.
    let (_dir, inbox) = mailbox();
    write_gate(
        inbox.parent().unwrap(),
        &[
            json!({"id": "G-1", "seq": 1, "tipo": "entrega", "estado": "ok",
                 "ticket": "T-9", "request_id": "r1",
                 "encolado_ts": NOW - 7200.0}),
        ],
    );
    let receipt = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q", "project": "/repo",
                         "status": "lanzado"});
    let entry = json!({"id": "r1", "ticket": "T-9", "pm": "PM-q", "project": "/repo",
                       "branch": "dev/r1", "base": "abc"});
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt),
        vec![("r1".into(), entry)],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
}

/// DEV-CAIDO-EN-CORRECCION point 4: an `en_gate` keeps counting every
/// gate row, as before, however old and whichever attempt queued it.
#[test]
fn an_en_gate_keeps_counting_a_previous_attempts_green_gate() {
    let (_dir, inbox) = mailbox();
    let first = NOW - 40_000.0;
    let second = NOW - 30_000.0;
    seed_attempt_starts(
        &inbox,
        "r1",
        &[
            (first, "Lanzado", "I-1"),
            (first + 300.0, "Arrancado", "I-1"),
            (second - 120.0, "Reintentado", "I-2"),
            (second, "Arrancado", "I-2"),
        ],
    );
    write_gate(
        inbox.parent().unwrap(),
        &[
            json!({"id": "G-1", "seq": 1, "tipo": "entrega", "estado": "ok",
                 "ticket": "T-9", "request_id": "r1",
                 "encolado_ts": first + 600.0}),
        ],
    );
    let (_, effects) = run_in(
        FakeWorld::default(),
        one("r1", receipt("r1", "en_gate", NOW - first)),
        vec![("r1".into(), entry("r1", "T-9", json!({"ts": first})))],
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "en_gate");
    assert!(effects.notices.is_empty());
}

/// The pure cutoff: only rows queued since the attempt start count;
/// an unknown enqueue time still counts, and no cutoff changes
/// nothing.
#[test]
fn gate_verdict_desde_only_counts_rows_queued_since_the_attempt_start() {
    use relay_gate::cola::Entrada;
    fn row(seq: u64, estado: &str, encolado_ts: f64) -> Entrada {
        serde_json::from_value(
            json!({"id": format!("G-{seq}"), "seq": seq, "tipo": "entrega",
            "estado": estado, "ticket": "T-9", "request_id": "r1",
            "encolado_ts": encolado_ts}),
        )
        .unwrap()
    }
    let green = Some(stuck::GateVerdict::Green);
    let red = Some(stuck::GateVerdict::Red);
    assert_eq!(
        stuck::gate_verdict_desde(&[row(1, "ok", 100.0)], "r1", Some(200.0)),
        None
    );
    assert_eq!(
        stuck::gate_verdict_desde(&[row(1, "ok", 200.0)], "r1", Some(200.0)),
        green,
        "queued exactly since the attempt started counts"
    );
    assert_eq!(
        stuck::gate_verdict_desde(
            &[row(1, "ok", 100.0), row(2, "rojo", 300.0)],
            "r1",
            Some(200.0)
        ),
        red
    );
    assert_eq!(
        stuck::gate_verdict_desde(&[row(1, "rojo", 0.0)], "r1", Some(200.0)),
        red,
        "no known enqueue time conserves the verdict"
    );
    assert_eq!(
        stuck::gate_verdict_desde(&[row(1, "ok", 100.0)], "r1", None),
        green
    );
    assert_eq!(stuck::gate_verdict(&[row(1, "ok", 100.0)], "r1"), green);
}

/// VIGIA-SIN-FALSO-CAIDO: a `lanzado` with a dead session but recent signs
/// of life (a commit minutes ago, a live `entregar`, worktree activity)
/// never goes Caido — the harness session record is stale, not the dev.
#[test]
fn a_lanzado_with_recent_signs_of_life_never_goes_caido() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0;
    let old = receipt("r1", "lanzado", age);
    let input = |actividad| stuck::Input {
        state: "lanzado",
        session_alive: false,
        work_on_disk: false,
        queue_held: false,
        gate_live: false,
        gate_verdict: None,
        recent_activity: actividad,
        started: Some(NOW - age),
        attempt_cap_s: stuck::STUCK_TIMEOUT_S,
        sesion_ya_reanudada: false,
        corte_en_margen: false,
        trabajo_vivo: false,
        now: NOW,
    };
    assert_eq!(stuck::decide(&input(true), &old), None);
    assert!(stuck::decide(&input(false), &old).is_some());
}

/// DEV-CAIDO-SE-REANUDA point 2, pure decision: a `lanzado` whose session
/// already spent its one watcher resume (refused, or resumed and ended
/// again) goes `Caido` at once — within the dead-dev grace and with
/// recent worktree activity, both of which keep an unmarked dead dev.
/// A resumed session alive again is not fallen: the live branch keeps it.
#[test]
fn a_lanzado_whose_session_was_already_resumed_and_died_goes_caido_at_once() {
    let age = 10.0; // inside DEAD_DEV_GRACE_S, with fresh writes at the cut
    let old = receipt("r1", "lanzado", age);
    let input = |reanudada, viva, trabajo_vivo| stuck::Input {
        state: "lanzado",
        session_alive: viva,
        work_on_disk: false,
        queue_held: false,
        gate_live: false,
        gate_verdict: None,
        recent_activity: true,
        sesion_ya_reanudada: reanudada,
        corte_en_margen: false,
        trabajo_vivo,
        started: Some(NOW - age),
        attempt_cap_s: stuck::STUCK_TIMEOUT_S,
        now: NOW,
    };
    assert!(stuck::decide(&input(true, false, false), &old).is_some());
    assert_eq!(stuck::decide(&input(true, true, false), &old), None);
    assert_eq!(stuck::decide(&input(false, false, false), &old), None);
    // Review: the spent mark skips recent writes/commits only — a live
    // delivery or live work under the worktree keeps the receipt.
    assert_eq!(stuck::decide(&input(true, false, true), &old), None);
}

/// DEV-CAIDO-SE-REANUDA point 2, rule level: the `.reanudados` mark of a
/// refused (or spent) cut resume lands the pedido `Caido` in this same
/// sweep pass, although the worktree shows recent signs of life.
#[test]
fn a_refused_or_second_cut_goes_caido_in_the_same_sweep_even_with_recent_work() {
    let (_dir, inbox) = mailbox();
    std::fs::write(inbox.join(".lanzar").join(".reanudados"), "corte:ses-r1\n").unwrap();
    let mut recibo = receipt("r1", "lanzado", 10.0);
    recibo["session"] = json!("ses-r1");
    let entries = vec![(
        "r1".into(),
        entry("r1", "T-9", json!({"ts": NOW - 10.0, "session": "ses-r1"})),
    )];
    let (_, effects) = run_in(
        FakeWorld {
            activity: true,
            ..Default::default()
        },
        one("r1", recibo),
        entries,
        NOW,
        Effects::default(),
        &inbox,
    );
    let swept = &effects.receipts["r1"];
    assert_eq!(swept["status"], stuck::CAIDO_STATUS);
    assert!(swept["motivo"]
        .as_str()
        .unwrap()
        .starts_with("atascado: lanzado sin dev"));
    assert_eq!(effects.notices.len(), 1, "{:?}", effects.notices);
}

/// DEV-CAIDO-SE-REANUDA review, the queue-before-busy gap: `session.prompt`
/// queues the accepted resume and returns before the session figures
/// occupied, so a sweep inside the margin since the accepted stamp must
/// not read the still-idle session as a fallen dev — same pass, same
/// dead session, receipt kept and no second dev launched.
#[test]
fn an_accepted_cut_resume_inside_its_margin_keeps_its_receipt_in_the_same_sweep() {
    let (_dir, inbox) = mailbox();
    std::fs::write(
        inbox.join(".lanzar").join(".reanudados"),
        format!(
            "corte:ses-r1\ncorte-aceptada:ses-r1:{}\n",
            (NOW - 10.0) as i64
        ),
    )
    .unwrap();
    let mut recibo = receipt("r1", "lanzado", 10.0);
    recibo["session"] = json!("ses-r1");
    let entries = vec![(
        "r1".into(),
        entry("r1", "T-9", json!({"ts": NOW - 10.0, "session": "ses-r1"})),
    )];
    let (_, effects) = run_in(
        FakeWorld {
            activity: true,
            ..Default::default()
        },
        one("r1", recibo),
        entries,
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty(), "{:?}", effects.notices);
}

/// DEV-CAIDO-SE-REANUDA review: the same accepted stamp, past its margin,
/// is a second cut: the sweep lands `Caido` in that same pass even with
/// recent worktree activity.
#[test]
fn an_accepted_cut_resume_past_its_margin_goes_caido_in_the_same_sweep() {
    let (_dir, inbox) = mailbox();
    std::fs::write(
        inbox.join(".lanzar").join(".reanudados"),
        format!(
            "corte:ses-r1\ncorte-aceptada:ses-r1:{}\n",
            (NOW - 3600.0) as i64
        ),
    )
    .unwrap();
    let mut recibo = receipt("r1", "lanzado", 10.0);
    recibo["session"] = json!("ses-r1");
    let entries = vec![(
        "r1".into(),
        entry("r1", "T-9", json!({"ts": NOW - 10.0, "session": "ses-r1"})),
    )];
    let (_, effects) = run_in(
        FakeWorld {
            activity: true,
            ..Default::default()
        },
        one("r1", recibo),
        entries,
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], stuck::CAIDO_STATUS);
    assert_eq!(effects.notices.len(), 1, "{:?}", effects.notices);
}

/// DEV-CAIDO-SE-REANUDA review: the spent mark skips recent writes and a
/// recent commit, never live work. A resumed dev in the shared service
/// reads dead while its delivery runs or its own work lives under the
/// worktree (`trabajo_vivo`): the receipt stays in that same sweep, with
/// no recent activity at all to save it.
#[test]
fn a_second_cut_with_live_work_keeps_its_receipt_in_the_same_sweep() {
    let (_dir, inbox) = mailbox();
    std::fs::write(inbox.join(".lanzar").join(".reanudados"), "corte:ses-r1\n").unwrap();
    let mut recibo = receipt("r1", "lanzado", 10.0);
    recibo["session"] = json!("ses-r1");
    let entries = vec![(
        "r1".into(),
        entry("r1", "T-9", json!({"ts": NOW - 10.0, "session": "ses-r1"})),
    )];
    let (_, effects) = run_in(
        FakeWorld {
            activity: false,
            live_work: true,
            ..Default::default()
        },
        one("r1", recibo),
        entries,
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty(), "{:?}", effects.notices);
}

/// VIGIA-SIN-FALSO-CAIDO, rule level: the sweep probes the signs of life
/// only when it would otherwise take a dead dev, and a dev showing them
/// keeps its receipt with no notice.
#[test]
fn a_dead_lanzado_with_recent_signs_of_life_keeps_its_receipt() {
    let age = stuck::DEAD_DEV_GRACE_S + 60.0; // 11 min
    let entries = vec![("r1".into(), entry("r1", "T-9", json!({"ts": NOW - age})))];
    let (_, effects) = run(
        FakeWorld {
            activity: true,
            ..Default::default()
        },
        one("r1", receipt("r1", "lanzado", age)),
        entries,
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
    assert!(!stuck::already_swept(&effects.receipts["r1"]));
}

/// DEV-VIDA-INTENTO point 4 (test d): a live `lanzado` past the
/// per-attempt cap without signs of life fails: it moves to `Caido`
/// (`sin_entrega`, a final status that holds no slot) and its PM hears it
/// once, naming the cap. The same attempt still showing signs of life
/// keeps its receipt (real progress).
#[test]
fn a_live_lanzado_past_the_attempt_cap_fails_and_frees_its_slot() {
    let age = stuck::STUCK_TIMEOUT_S + 60.0;
    let entries = || vec![("r1".into(), entry("r1", "T-9", json!({"ts": NOW - age})))];
    let (_, effects) = run(
        FakeWorld {
            alive: true,
            ..Default::default()
        },
        one("r1", receipt("r1", "lanzado", age)),
        entries(),
        NOW,
        Effects::default(),
    );
    let swept = &effects.receipts["r1"];
    assert_eq!(swept["status"], stuck::CAIDO_STATUS);
    assert!(swept["motivo"]
        .as_str()
        .unwrap()
        .starts_with(stuck::CAP_REASON_PREFIX));
    assert!(!cola_lanzar::abierto(
        swept["status"].as_str().unwrap(),
        false
    ));
    assert_eq!(effects.notices.len(), 1);
    assert!(
        effects.notices[0].2.contains("per-attempt cap"),
        "{:?}",
        effects.notices
    );
    let (_, effects) = run(
        FakeWorld {
            alive: true,
            activity: true,
            ..Default::default()
        },
        one("r1", receipt("r1", "lanzado", age)),
        entries(),
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
}

/// CORTE-DE-OTRO-INTENTO point 1: a cut mark spent by the previous
/// attempt's session must not drop a retry whose last recorded start is
/// `Reintentado`/`Lanzado` (no `Arrancado` yet, so no session of this
/// attempt to judge): the receipt stays `lanzado` under its normal
/// grace, with a refused mark and with an accepted-but-spent one, even
/// beside the previous attempt's red gate row.
#[test]
fn a_previous_attempts_cut_mark_keeps_a_retry_that_has_not_started_yet() {
    for ultimo in ["Reintentado", "Lanzado"] {
        for aceptada in [false, true] {
            let (_dir, inbox) = mailbox();
            let marcas = if aceptada {
                format!(
                    "corte:ses-ajena\ncorte-aceptada:ses-ajena:{}\n",
                    (NOW - 3600.0) as i64
                )
            } else {
                "corte:ses-ajena\n".to_string()
            };
            std::fs::write(inbox.join(".lanzar").join(".reanudados"), marcas).unwrap();
            let first = NOW - 7200.0;
            seed_attempt_starts(
                &inbox,
                "r-corte-otro",
                &[
                    (first, "Lanzado", "I-1"),
                    (first + 300.0, "Arrancado", "I-1"),
                    (NOW - 1.0, ultimo, "I-2"),
                ],
            );
            write_gate(
                inbox.parent().unwrap(),
                &[
                    json!({"id": "G-1", "seq": 1, "tipo": "entrega", "estado": "rojo",
                         "ticket": "T-CORTE", "request_id": "r-corte-otro",
                         "encolado_ts": first + 600.0}),
                ],
            );
            let mut recibo = receipt("r-corte-otro", "lanzado", NOW - first);
            recibo["session"] = json!("ses-ajena");
            recibo["ticket"] = json!("T-CORTE");
            let entries = vec![(
                "r-corte-otro".into(),
                entry(
                    "r-corte-otro",
                    "T-CORTE",
                    json!({"ts": first, "session": "ses-ajena"}),
                ),
            )];
            let (_, effects) = run_in(
                FakeWorld {
                    activity: true,
                    ..Default::default()
                },
                one("r-corte-otro", recibo),
                entries,
                NOW,
                Effects::default(),
                &inbox,
            );
            assert_eq!(
                effects.receipts["r-corte-otro"]["status"], "lanzado",
                "ultimo={ultimo} aceptada={aceptada}"
            );
            assert!(
                effects.notices.is_empty(),
                "ultimo={ultimo} aceptada={aceptada}: {:?}",
                effects.notices
            );
        }
    }
}

/// CORTE-DE-OTRO-INTENTO point 2: with `Arrancado` as the last recorded
/// start of the attempt in course, its own spent cut mark (accepted
/// resume past its margin: a second cut) still drops it to `Caido` in
/// the same sweep, grace notwithstanding.
#[test]
fn a_spent_cut_mark_still_drops_an_attempt_whose_last_start_is_arrancado() {
    let (_dir, inbox) = mailbox();
    std::fs::write(
        inbox.join(".lanzar").join(".reanudados"),
        format!(
            "corte:ses-propia\ncorte-aceptada:ses-propia:{}\n",
            (NOW - 120.0) as i64
        ),
    )
    .unwrap();
    let first = NOW - 7200.0;
    seed_attempt_starts(
        &inbox,
        "r-corte-propio",
        &[
            (first, "Lanzado", "I-1"),
            (first + 300.0, "Arrancado", "I-1"),
            (NOW - 300.0, "Reintentado", "I-2"),
            (NOW - 240.0, "Arrancado", "I-2"),
        ],
    );
    let mut recibo = receipt("r-corte-propio", "lanzado", NOW - first);
    recibo["session"] = json!("ses-propia");
    recibo["ticket"] = json!("T-CORTE");
    let entries = vec![(
        "r-corte-propio".into(),
        entry(
            "r-corte-propio",
            "T-CORTE",
            json!({"ts": first, "session": "ses-propia"}),
        ),
    )];
    let (_, effects) = run_in(
        FakeWorld {
            activity: true,
            ..Default::default()
        },
        one("r-corte-propio", recibo),
        entries,
        NOW,
        Effects::default(),
        &inbox,
    );
    assert_eq!(
        effects.receipts["r-corte-propio"]["status"],
        stuck::CAIDO_STATUS
    );
    assert_eq!(effects.notices.len(), 1, "{:?}", effects.notices);
}
