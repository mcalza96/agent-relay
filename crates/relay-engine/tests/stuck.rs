//! RECIBO-ATASCADO: no receipt stays forever in a transitory state.
//!
//! Every transitory receipt (`encolado`, `lanzado`, `en_gate`) has one
//! owner-wide deadline; past it without progress the receipt leaves limbo on
//! its own (to `descartado` with reason `atascado: <state> <timeout>`) and the
//! PM gets one notice naming it.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use relay_engine::avanzar::{pasar, Contexto, Efectos, Falla, Proyecto, Regla};
use relay_engine::reglas::{Mundo, Stuck};
use relay_engine::{cola_lanzar, stuck};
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

#[derive(Default)]
struct Fake {
    alive: bool,
}

impl Mundo for Fake {
    fn relay(&mut self, _args: &[&str]) -> Result<String, Falla> {
        Ok(String::new())
    }
    fn sesion_viva(&self, _receipt: &Value) -> bool {
        self.alive
    }
    fn tope_detenido_s(&self, _project: &str) -> f64 {
        1800.0
    }
    fn tope_gate_s(&self, _project: &str) -> f64 {
        900.0
    }
    fn linea(&self, _name: &str) -> Option<Value> {
        None
    }
    fn existe(&self, _dir: &str) -> bool {
        true
    }
    fn estado_fila(&self, _entry: &Value) -> Option<String> {
        None
    }
    fn conversacion(&self, _project: &str, _name: &str, _pr: u64) -> Result<(Value, Value), Falla> {
        Err(Falla::Error("no conversation".into()))
    }
    fn pr_abierta(&self, _project: &str, _pr: u64) -> Option<bool> {
        None
    }
    fn head_real(&self, _project: &str, _pr: u64) -> Result<String, Falla> {
        Err(Falla::Error("no head".into()))
    }
    fn firmas(&self) -> Vec<Value> {
        Vec::new()
    }
    fn filas_gate(&self, _project: &str) -> Option<Vec<Value>> {
        Some(Vec::new())
    }
    fn arbol_de_main(&self, _project: &str, _head: &str) -> Option<String> {
        None
    }
    fn asegurar(
        &mut self,
        _name: &str,
        _receipts: &[(String, Value)],
    ) -> Result<(u64, String), Falla> {
        Err(Falla::Error("no PR".into()))
    }
    fn comentar(&mut self, _project: &str, _pr: u64, _text: &str) -> Result<(), Falla> {
        Ok(())
    }
    fn cerrar_pr(&mut self, _project: &str, _pr: u64, _comment: &str) -> Result<(), String> {
        Ok(())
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
    world: Fake,
    receipts: Vec<(String, Value)>,
    entries: Vec<(String, Value)>,
    now: f64,
    effects: Effects,
) -> (Fake, Effects) {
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
            inbox: Path::new("/g/inbox"),
            ahora: now,
            po: "owner",
            efectos: &mut effects,
        };
        let mut stuck_rule = Stuck {
            mundo: &cell,
            inbox: PathBuf::from("/g/inbox"),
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
        Fake::default(),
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
        Fake::default(),
        one("r1", Value::Null),
        entries,
        NOW + 3600.0,
        effects,
    );
    assert_eq!(effects.notices.len(), 1, "exactly one notice ever");
    assert_eq!(effects.receipts["r1"]["status"], "descartado");
}

/// A `lanzado` receipt with no live session past the deadline leaves limbo
/// with reason and notice; its dependent stops being blocked.
#[test]
fn launched_receipt_without_live_session_leaves_limbo_and_unblocks_dependent() {
    let age = stuck::STUCK_TIMEOUT_S + 100.0;
    let receipts = one("blocker", receipt("blocker", "lanzado", age));
    let entries = vec![("blocker".into(), entry("blocker", "T-9", json!({})))];
    assert!(cola_lanzar::abierto("lanzado", false));
    let (_, effects) = run(Fake::default(), receipts, entries, NOW, Effects::default());
    let swept = &effects.receipts["blocker"];
    assert_eq!(swept["status"], "descartado");
    assert!(swept["motivo"]
        .as_str()
        .unwrap()
        .starts_with("atascado: lanzado"));
    assert_eq!(effects.notices.len(), 1);
    assert!(effects.notices[0].2.contains("blocker"));
    // The row derives from receipts: a discarded blocker no longer blocks.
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

/// A live dev and a fresh receipt keep theirs: the sweep only takes dead ends.
#[test]
fn live_dev_fresh_receipt_or_live_gate_keep_theirs() {
    let age = stuck::STUCK_TIMEOUT_S + 100.0;
    // Live session: the dev still owns the receipt.
    let (_, effects) = run(
        Fake { alive: true },
        one("r1", receipt("r1", "lanzado", age)),
        vec![("r1".into(), entry("r1", "T-9", json!({})))],
        NOW,
        Effects::default(),
    );
    assert_eq!(effects.receipts["r1"]["status"], "lanzado");
    assert!(effects.notices.is_empty());
    // Fresh receipt: the deadline has not passed.
    let (_, effects) = run(
        Fake::default(),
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
        gate_live: true,
        started: Some(NOW - age),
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
        assert!(
            stuck::timeout_for(state).is_some(),
            "{state} has no deadline"
        );
        assert!(stuck::is_transitory(state), "{state} is not transitory");
        assert!(
            stuck::reason_for(state).unwrap().starts_with("atascado:"),
            "{state} reason"
        );
    }
    // One home: every transitory spelling resolves to the same timeout.
    let timeout = stuck::STUCK_TIMEOUT_S;
    for state in stuck::TRANSITORY_STATES {
        assert_eq!(stuck::timeout_for(state), Some(timeout));
    }
    // The full catalog: each state the machine reads or writes either needs
    // a deadline (transitory) or explicitly needs none (everything else).
    let mut catalog: Vec<&str> = Vec::new();
    catalog.extend(stuck::TRANSITORY_STATES.iter().copied());
    catalog.extend(relay_log::consultas::ESTADOS.iter().copied());
    catalog.extend(cola_lanzar::ABIERTOS.iter().copied());
    catalog.extend(cola_lanzar::CON_RECIBO.iter().copied());
    catalog.extend(cola_lanzar::TERMINALES.iter().copied());
    catalog.extend(cola_lanzar::LEGADO.iter().copied());
    catalog.extend(cola_lanzar::VIVOS.iter().copied());
    for state in catalog {
        let needs = stuck::is_transitory(state);
        assert_eq!(
            stuck::timeout_for(state).is_some(),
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
        assert_eq!(stuck::timeout_for(state), None, "{state}");
    }
}
