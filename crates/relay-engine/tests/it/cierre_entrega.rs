//! DEV-VIDA-INTENTO point 2: the closure after the delivery. Recording
//! `Entregado` stamps `cierre_en`; past it a live idle dev is stopped
//! through the one stop door, a dev in a turn restarts the count, and a
//! repeated report never extends it.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;

use relay_engine::avanzar::{pasar, Contexto, Efectos, Falla, Proyecto, Regla};
use relay_engine::reglas::{CierreEntrega, Mundo};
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

/// `ocioso`: what `dev_ocioso` answers (`None` = the dev does not live).
#[derive(Default)]
struct World {
    ocioso: Option<bool>,
    stopped: Cell<u32>,
}

impl Mundo for World {
    fn relay(&mut self, _a: &[&str]) -> Result<String, Falla> {
        Ok(String::new())
    }
    fn sesion_viva(&self, _d: &Value) -> bool {
        self.ocioso.is_some()
    }
    fn dev_ocioso(&self, _d: &Value) -> Option<bool> {
        self.ocioso
    }
    fn tope_cierre_s(&self, _p: &str) -> f64 {
        GRACE
    }
    fn detener_dev(&self, _id: &str, _d: &Value) -> Result<(), String> {
        self.stopped.set(self.stopped.get() + 1);
        Ok(())
    }
    fn tope_detenido_s(&self, _p: &str) -> f64 {
        1800.0
    }
    fn tope_gate_s(&self, _p: &str) -> f64 {
        900.0
    }
    fn existe(&self, _d: &str) -> bool {
        true
    }
    fn estado_fila(&self, _e: &Value) -> Option<String> {
        None
    }
    fn conversacion(&self, _p: &str, _n: &str, _pr: u64) -> Result<(Value, Value), Falla> {
        Err(Falla::Error("none".into()))
    }
    fn pr_abierta(&self, _p: &str, _pr: u64) -> Option<bool> {
        None
    }
    fn head_real(&self, _p: &str, _pr: u64) -> Result<String, Falla> {
        Err(Falla::Error("none".into()))
    }
    fn firmas(&self) -> Vec<Value> {
        Vec::new()
    }
    fn filas_gate(&self, _p: &str) -> Option<Vec<Value>> {
        Some(Vec::new())
    }
    fn arbol_de_main(&self, _p: &str, _h: &str) -> Option<String> {
        None
    }
    fn asegurar(&mut self, _n: &str, _r: &[(String, Value)]) -> Result<(u64, String), Falla> {
        Err(Falla::Error("none".into()))
    }
    fn comentar(&mut self, _p: &str, _pr: u64, _t: &str) -> Result<(), Falla> {
        Ok(())
    }
    fn cerrar_pr(&mut self, _p: &str, _pr: u64, _c: &str) -> Result<(), String> {
        Ok(())
    }
}

fn delivered(cierre_en: f64) -> Value {
    json!({"id": "r1", "ticket": "T-1", "pm": "PM-q", "project": "/repo",
           "status": "delivered", "commit": "abc", "session": "ses_x",
           "harness": "opencode", CIERRE_EN: cierre_en, CIERRE_HEAD: "abc"})
}

/// One motor pass of the closure rule; returns the receipt and stop count.
fn pass(world: World, receipt: Value) -> (Value, u32) {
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
    let idle = || World {
        ocioso: Some(true),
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

#[test]
fn a_dev_in_a_turn_restarts_the_count_and_is_never_cut() {
    let (receipt, stopped) = pass(
        World {
            ocioso: Some(false),
            ..Default::default()
        },
        delivered(NOW - 30.0),
    );
    assert_eq!(stopped, 0);
    assert_eq!(receipt[CIERRE_EN], json!(NOW + GRACE));
}

#[test]
fn a_dead_dev_or_an_undelivered_receipt_is_left_alone() {
    let (receipt, stopped) = pass(World::default(), delivered(NOW - 30.0));
    assert_eq!(
        (stopped, receipt[CIERRE_EN].clone()),
        (0, json!(NOW - 30.0))
    );
    let mut working = delivered(NOW - 30.0);
    working["status"] = json!("lanzado");
    let (_, stopped) = pass(
        World {
            ocioso: Some(true),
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
