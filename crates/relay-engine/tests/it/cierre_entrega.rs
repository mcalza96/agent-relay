//! DEV-VIDA-INTENTO point 2: the closure after the delivery. Recording
//! `Entregado` stamps `cierre_en`; past it a live idle dev is stopped
//! through the one stop door, a dev in a turn restarts the count, and a
//! repeated report never extends it.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use relay_engine::avanzar::{pasar, Contexto, Efectos, Proyecto, Regla};
use relay_engine::reglas::{CierreEntrega, PrQuieta};
use relay_engine_entrega::testkit::FakeWorld;
use relay_request::recibo_escritor::{sellar_cierre, CIERRE_EN, CIERRE_HEAD};
use serde_json::{json, Map, Value};

const NOW: f64 = 1_000_000.0;
const GRACE: f64 = 120.0;

#[derive(Default)]
struct Fx {
    receipts: BTreeMap<String, Value>,
}

impl Efectos for Fx {
    fn proyectar(&mut self, d: &Value, campos: Value, quitar: &[&str]) -> Result<Value, String> {
        let id = d["id"].as_str().unwrap().to_string();
        let mut cur = self.receipts.get(&id).cloned().unwrap_or_else(|| d.clone());
        let m = cur.as_object_mut().unwrap();
        for k in quitar {
            m.remove(*k);
        }
        for (k, v) in campos.as_object().unwrap() {
            m.insert(k.clone(), v.clone());
        }
        self.receipts.insert(id, cur.clone());
        Ok(cur)
    }
    fn avisar(&mut self, _b: &str, _t: &str, _h: Option<&str>, _x: &str) {}
    fn estado(&mut self, _t: &str, _x: &str) {}
}

fn delivered(cierre_en: f64) -> Value {
    json!({"id": "r1", "ticket": "T-1", "pm": "PM-q", "project": "/repo",
           "status": "delivered", "commit": "abc", "session": "ses_x",
           "harness": "opencode", CIERRE_EN: cierre_en, CIERRE_HEAD: "abc"})
}

/// One motor pass of the closure rule; returns the receipt and stop count.
fn pass(world: FakeWorld, receipt: Value) -> (Value, u32) {
    let mut fx = Fx::default();
    fx.receipts.insert("r1".into(), receipt.clone());
    let cell = RefCell::new(world);
    {
        let mut ctx = Contexto {
            inbox: Path::new("/g/inbox"),
            ahora: NOW,
            po: "owner",
            efectos: &mut fx,
        };
        let mut rule = CierreEntrega { mundo: &cell };
        let mut rules: [&mut dyn Regla; 1] = [&mut rule];
        pasar(
            &mut ctx,
            &[("r1".into(), receipt)],
            &BTreeMap::from([("r1".to_string(), json!({"id": "r1", "project": "/repo"}))]),
            &|_| Proyecto {
                encendido: true,
                tope_s: 900.0,
            },
            &mut rules,
        );
    }
    let stopped = cell.borrow().stopped.get();
    (fx.receipts["r1"].clone(), stopped)
}

#[test]
fn a_delivered_idle_dev_is_stopped_once_the_grace_expires() {
    let idle = || FakeWorld {
        idle: Some(true),
        alive: true,
        ..Default::default()
    };
    let (_, stopped) = pass(idle(), delivered(NOW + 1.0));
    assert_eq!(stopped, 0, "inside the grace the dev keeps living");
    let (_, stopped) = pass(idle(), delivered(NOW - 1.0));
    assert_eq!(stopped, 1, "past the grace the idle dev is stopped");
    let mut detenido = delivered(NOW - 1.0);
    detenido["detencion"] = json!(relay_engine::detencion::DETENIDO);
    let (_, stopped) = pass(idle(), detenido);
    assert_eq!(stopped, 0, "a proven stop is not repeated");
}

/// The motor applies one rule per receipt and pass. An open PR waiting for
/// its signature stays in the quiet-PR rule for hours; once that wait is on
/// record, the rule has nothing to do and the closure must get its turn.
#[test]
fn a_pr_waiting_for_its_signature_does_not_keep_the_idle_dev_alive() {
    let world = FakeWorld {
        idle: Some(true),
        alive: true,
        open_prs: Some(BTreeSet::from([5])),
        ..Default::default()
    };
    let mut receipt = delivered(NOW - 1.0);
    receipt["pr"] = json!(5);
    receipt["pr_head"] = json!("abc");
    let mut fx = Fx::default();
    fx.receipts.insert("r1".into(), receipt);
    let cell = RefCell::new(world);
    let mut pass = |ahora: f64| {
        let receipts = [("r1".to_string(), fx.receipts["r1"].clone())];
        let mut ctx = Contexto {
            inbox: Path::new("/g/inbox"),
            ahora,
            po: "owner",
            efectos: &mut fx,
        };
        let mut quiet = PrQuieta::new(&cell);
        let mut closure = CierreEntrega { mundo: &cell };
        pasar(
            &mut ctx,
            &receipts,
            &BTreeMap::from([("r1".to_string(), json!({"id": "r1", "project": "/repo"}))]),
            &|_| Proyecto {
                encendido: true,
                tope_s: 900.0,
            },
            &mut [&mut quiet, &mut closure],
        );
        cell.borrow().stopped.get()
    };
    assert_eq!(pass(NOW), 0, "the first pass records the wait");
    assert_eq!(pass(NOW + 60.0), 1, "the next one closes the idle dev");
}

#[test]
fn a_dev_in_a_turn_restarts_the_count_and_is_never_cut() {
    let (receipt, stopped) = pass(
        FakeWorld {
            idle: Some(false),
            alive: true,
            ..Default::default()
        },
        delivered(NOW - 30.0),
    );
    assert_eq!(stopped, 0);
    assert_eq!(receipt[CIERRE_EN], json!(NOW + GRACE));
}

#[test]
fn a_dead_dev_or_an_undelivered_receipt_is_left_alone() {
    let (receipt, stopped) = pass(FakeWorld::default(), delivered(NOW - 30.0));
    assert_eq!(
        (stopped, receipt[CIERRE_EN].clone()),
        (0, json!(NOW - 30.0))
    );
    let mut working = delivered(NOW - 30.0);
    working["status"] = json!("lanzado");
    let (_, stopped) = pass(
        FakeWorld {
            idle: Some(true),
            alive: true,
            ..Default::default()
        },
        working,
    );
    assert_eq!(stopped, 0, "the closure only follows a delivery");
}

fn stamp(receipt: Value, now: f64) -> Map<String, Value> {
    let mut m = receipt.as_object().unwrap().clone();
    sellar_cierre(&mut m, now, || GRACE);
    m
}

#[test]
fn recording_the_delivery_stamps_the_closure_and_a_repeat_does_not_extend_it() {
    let first = stamp(
        json!({"id": "r1", "status": "en_gate", "commit": "abc"}),
        NOW,
    );
    assert_eq!(first[CIERRE_EN], json!(NOW + GRACE));
    assert_eq!(first[CIERRE_HEAD], json!("abc"));
    // A repeated report of the same head, later: the closure stays.
    let again = stamp(Value::Object(first.clone()), NOW + 100.0);
    assert_eq!(again[CIERRE_EN], json!(NOW + GRACE));
    // A new delivery (new head) gets its own grace.
    let mut redo = first.clone();
    redo.insert("pr_head".into(), json!("def"));
    let redo = stamp(Value::Object(redo), NOW + 100.0);
    assert_eq!(redo[CIERRE_EN], json!(NOW + 100.0 + GRACE));
    // No delivery, no stamp.
    let working = stamp(
        json!({"id": "r1", "status": "lanzado", "commit": "abc"}),
        NOW,
    );
    assert!(working.get(CIERRE_EN).is_none());
}
