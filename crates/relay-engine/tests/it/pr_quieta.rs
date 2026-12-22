//! PR-QUIETA: no open PR waits hours without a next step and an owner.
//!
//! One engine rule (`PrQuieta`, next to `Stuck` in `reglas.rs`, pure
//! decision in `pr_quieta.rs`) derives the step and its owner from facts:
//! a red gate (the PM reworks/relaunches), a requested signature nobody
//! gave (the PO signs), a green gate plus the signature with no merge
//! queued (the PM follows the merge up). Closed receipts with an empty
//! diff against main never reach the rule (the pass skips final
//! receipts); the `barrer` sweep closes their PR on the forge itself.
//! Past the quiet tope (`[topes].pr_quieta_min`, 30 min) with no new fact
//! the rule opens ONE `[encargo]` with `--objeto pr:<N>` to the owner
//! naming the step and the configured window; a new fact drops the watch
//! silently, never a timeout.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use relay_engine::avanzar::{pasar, Contexto, Efectos, Proyecto, Regla};
use relay_engine::reglas::PrQuieta;
use relay_engine::revisores::EsperaPr;
use relay_engine_base::pr_quieta::{self, Dueno, Paso};
use relay_engine_entrega::testkit::FakeWorld;
use serde_json::{json, Value};

const NOW: f64 = 1_000_000.0;
const GATE_TOPE_S: f64 = 900.0;
const QUIET_S: f64 = 30.0 * 60.0;

#[derive(Default)]
struct Fx {
    receipts: BTreeMap<String, Value>,
    notices: Vec<(String, String, String)>,
    states: Vec<String>,
}

impl Efectos for Fx {
    fn proyectar(
        &mut self,
        datos: &Value,
        campos: Value,
        quitar: &[&str],
    ) -> Result<Value, String> {
        let id = datos["id"].as_str().unwrap().to_string();
        let mut actual = self
            .receipts
            .get(&id)
            .cloned()
            .unwrap_or_else(|| datos.clone());
        let m = actual.as_object_mut().unwrap();
        for k in quitar {
            m.remove(*k);
        }
        for (k, v) in campos.as_object().unwrap() {
            m.insert(k.clone(), v.clone());
        }
        self.receipts.insert(id, actual.clone());
        Ok(actual)
    }
    fn avisar(&mut self, buzon: &str, ticket: &str, _hecho: Option<&str>, texto: &str) {
        self.notices
            .push((buzon.into(), ticket.into(), texto.into()));
    }
    fn estado(&mut self, _ticket: &str, texto: &str) {
        self.states.push(texto.into());
    }
}

fn launch_entry(id: &str, project: &str) -> Value {
    json!({"id": id, "ticket": "T-1", "pm": "PM-x", "project": project,
           "branch": format!("dev/{id}"), "base": "abc"})
}

fn delivered(id: &str, project: &str, pr: u64, head: &str, extra: Value) -> Value {
    let mut d = json!({"id": id, "project": project, "status": "delivered",
                       "commit": "c1", "ticket": "T-1", "pm": "PM-x",
                       "pr": pr, "pr_head": head});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

/// One motor pass with only the quiet-PR rule over `pairs`.
fn run_many(world: FakeWorld, pairs: Vec<(String, Value)>, now: f64, fx: Fx) -> (FakeWorld, Fx) {
    let mut fx = fx;
    for (id, receipt) in &pairs {
        fx.receipts
            .entry(id.clone())
            .or_insert_with(|| receipt.clone());
    }
    let actual: Vec<(String, Value)> = pairs
        .iter()
        .map(|(id, _)| (id.clone(), fx.receipts.get(id).cloned().unwrap()))
        .collect();
    let entries: BTreeMap<String, Value> = actual
        .iter()
        .map(|(id, r)| {
            let project = r.get("project").and_then(Value::as_str).unwrap_or("/repo");
            (id.clone(), launch_entry(id, project))
        })
        .collect();
    let cell = RefCell::new(world);
    {
        let mut ctx = Contexto {
            inbox: Path::new("/g/inbox"),
            ahora: now,
            po: "claude",
            efectos: &mut fx,
        };
        let mut rule = PrQuieta::new(&cell);
        let mut rules: [&mut dyn Regla; 1] = [&mut rule];
        pasar(
            &mut ctx,
            &actual,
            &entries,
            &|_| Proyecto {
                encendido: true,
                tope_s: GATE_TOPE_S,
            },
            &mut rules,
        );
    }
    (cell.into_inner(), fx)
}

/// One motor pass over a single receipt.
fn run(world: FakeWorld, id: &str, receipt: Value, now: f64, fx: Fx) -> (FakeWorld, Fx) {
    run_many(world, vec![(id.to_string(), receipt)], now, fx)
}

fn base() -> pr_quieta::Entrada {
    pr_quieta::Entrada {
        gate_rojo: false,
        gate_verde: false,
        ronda_en_curso: false,
        firmada: false,
        merge_en_cola: false,
    }
}

// ------------------------------------------------------- decision table

/// Every distinct step (and every distinct silence) comes from the table:
// one row per decision the rule can take.
#[test]
#[allow(clippy::type_complexity)]
fn decide_next_step_from_facts() {
    let cases: Vec<(&str, pr_quieta::Entrada, Option<(Paso, Dueno)>)> = vec![
        (
            "red gate",
            pr_quieta::Entrada {
                gate_rojo: true,
                firmada: true,
                ..base()
            },
            Some((Paso::GateRojo, Dueno::Pm)),
        ),
        (
            "a live queue row supersedes an older red of the same head",
            pr_quieta::Entrada {
                gate_rojo: true,
                merge_en_cola: true,
                ..base()
            },
            None,
        ),
        (
            "missing signature",
            base(),
            Some((Paso::FirmaPedida, Dueno::Po)),
        ),
        (
            "a running lens round holds the signature step",
            pr_quieta::Entrada {
                ronda_en_curso: true,
                ..base()
            },
            Some((Paso::LentesEnCurso, Dueno::Nadie)),
        ),
        (
            "ready to merge",
            pr_quieta::Entrada {
                gate_verde: true,
                firmada: true,
                ..base()
            },
            Some((Paso::ListaParaMerge, Dueno::Pm)),
        ),
        (
            "red wins over signature",
            pr_quieta::Entrada {
                gate_rojo: true,
                ..base()
            },
            Some((Paso::GateRojo, Dueno::Pm)),
        ),
        (
            "green but unsigned waits for the signature",
            pr_quieta::Entrada {
                gate_verde: true,
                ..base()
            },
            Some((Paso::FirmaPedida, Dueno::Po)),
        ),
        (
            "gate still running",
            pr_quieta::Entrada {
                firmada: true,
                ..base()
            },
            None,
        ),
        (
            "merge already queued",
            pr_quieta::Entrada {
                gate_verde: true,
                firmada: true,
                merge_en_cola: true,
                ..base()
            },
            None,
        ),
    ];
    for (name, entrada, expected) in cases {
        assert_eq!(pr_quieta::decidir(&entrada), expected, "{name}");
    }
    // The quiet window: configured minutes, fail closed.
    assert_eq!(pr_quieta::tope_s(30.0), 1800.0);
    assert_eq!(pr_quieta::tope_s(0.0), 1800.0, "fail closed");
}

// --------------------------------- one obligation on a quiet PR

/// First sight records the watch without notifying; past the configured
/// tope with the same head and step the rule opens ONE `[encargo]` naming
/// the step, the configured window and the PR object; a third pass on the
/// same quiet PR adds nothing.
#[test]
fn same_step_notifies_once() {
    let world = || FakeWorld {
        open_prs: Some(BTreeSet::from([5])),
        red: true,
        quiet_timeout_s: Some(300.0),
        ..FakeWorld::default()
    };
    let receipt = delivered("r1", "/repo", 5, "h2", json!({}));
    let (w, fx) = run(world(), "r1", receipt, NOW, Fx::default());
    assert!(w.closed.is_empty(), "a quiet PR is never closed");
    assert!(fx.notices.is_empty(), "first sight only records");
    assert_eq!(fx.receipts["r1"]["pr_quieta"]["paso"], "gate-rojo");
    // Same head and step before the configured window: still quiet.
    let (_, fx) = run(world(), "r1", Value::Null, NOW + 5.0 * 60.0 - 1.0, fx);
    assert!(fx.notices.is_empty());
    // Past it: ONE obligation to the PM with the step and the object.
    let (_, fx) = run(world(), "r1", Value::Null, NOW + 5.0 * 60.0 + 1.0, fx);
    assert_eq!(fx.notices.len(), 1, "exactly one obligation");
    assert_eq!(fx.notices[0].0, "PM-x");
    assert_eq!(fx.notices[0].1, "T-1");
    assert!(
        fx.notices[0].2.contains("--objeto pr:5"),
        "names the PR object: {}",
        fx.notices[0].2
    );
    assert!(
        fx.notices[0].2.contains("gate en rojo"),
        "names the step: {}",
        fx.notices[0].2
    );
    assert!(
        fx.notices[0].2.contains("5 min"),
        "names the configured tope: {}",
        fx.notices[0].2
    );
    assert!(!fx.notices[0].2.contains("30 min"), "not the default");
    // A third pass on the same quiet PR adds nothing.
    let (_, fx) = run(world(), "r1", Value::Null, NOW + 2.0 * QUIET_S, fx);
    assert_eq!(fx.notices.len(), 1, "no duplicate notices");
}

/// `registrar-pr` writes a `rojo` red-check record on every registration:
/// with a green gate row it is a signature wait, never «gate en rojo»
/// (#2044 and #2046 were sent to rework with green gates).
#[test]
fn the_registration_red_check_record_is_not_a_red_gate() {
    let world = || FakeWorld {
        open_prs: Some(BTreeSet::from([5])),
        green: true,
        quiet_timeout_s: Some(300.0),
        ..FakeWorld::default()
    };
    let receipt = delivered(
        "r1",
        "/repo",
        5,
        "h2",
        json!({"rojo": {"base": "b1", "head": "h2"}}),
    );
    let (_, fx) = run(world(), "r1", receipt, NOW, Fx::default());
    assert_eq!(fx.receipts["r1"]["pr_quieta"]["paso"], "firma-pedida");
}

/// The step comes from the forge listing and the gate rows alone. A PR the
/// forge no longer lists open is not watched, and an old receipt that still
/// carries retired keys (`merge_queued`, a `cierre-vacio` mark) reads as any
/// other.
#[test]
fn only_the_listing_and_the_rows_decide_the_step() {
    let receipt = delivered(
        "r1",
        "/repo",
        5,
        "h2",
        json!({
            "merge_queued": true,
            "pr_quieta": {"pr": 5, "head": "h2", "paso": "cierre-vacio",
                          "desde": NOW - QUIET_S, "avisado": false},
        }),
    );
    let world = |open: u64| FakeWorld {
        open_prs: Some(BTreeSet::from([open])),
        red: true,
        ..FakeWorld::default()
    };
    let (_, fx) = run(world(5), "r1", receipt.clone(), NOW, Fx::default());
    assert_eq!(fx.receipts["r1"]["pr_quieta"]["paso"], "gate-rojo");
    assert_eq!(fx.receipts["r1"]["pr_quieta"]["desde"], json!(NOW));
    let (_, fx) = run(world(6), "r1", receipt, NOW, Fx::default());
    assert!(fx.receipts["r1"].get("pr_quieta").is_none());
    assert!(fx.notices.is_empty(), "{:?}", fx.notices);
}

/// A red gate row of a head that is back in the merge queue (requeued
/// after a flaky red) is superseded: the queue owns the wait, so no pass
/// opens a «gate en rojo» commitment while the row is live (#1995, G-4130).
#[test]
fn a_live_queue_row_silences_an_older_red() {
    let world = || FakeWorld {
        open_prs: Some(BTreeSet::from([5])),
        red: true,
        queued: true,
        quiet_timeout_s: Some(300.0),
        ..FakeWorld::default()
    };
    let receipt = delivered("r1", "/repo", 5, "h2", json!({}));
    let (_, fx) = run(world(), "r1", receipt, NOW, Fx::default());
    let (_, fx) = run(world(), "r1", Value::Null, NOW + 2.0 * QUIET_S, fx);
    assert!(
        fx.notices.is_empty(),
        "no commitment while queued: {:?}",
        fx.notices
    );
}

/// REVISION-ANTES-DE-FIRMA (addendum 2026-12-21): the `firma-pedida` step
/// and its clock start when the lens round closes (or its wait expires),
/// never at registration. A lens still running 40 quiet minutes after the
/// registration escalates nothing; once the round closes, the clock counts
/// from its close.
#[test]
fn the_signature_clock_starts_when_the_lens_round_closes() {
    let ronda = |debida: bool, desde: Option<f64>| EsperaPr {
        faltan: if debida {
            Vec::new()
        } else {
            vec!["nucleo".into()]
        },
        restan_min: if debida { 0 } else { 8 },
        debida,
        esperas: Vec::new(),
        desde_s: desde,
    };
    let mundo = |espera| FakeWorld {
        open_prs: Some(BTreeSet::from([5])),
        espera: Some(espera),
        quiet_timeout_s: Some(QUIET_S),
        ..FakeWorld::default()
    };
    let receipt = delivered("r1", "/repo", 5, "h2", json!({}));
    // 40 min after registration with the round still running: no
    // `firma-pedida` escalation; the mark only records «lentes en curso».
    let (_, fx) = run(
        mundo(ronda(false, None)),
        "r1",
        receipt,
        NOW + 40.0 * 60.0,
        Fx::default(),
    );
    assert!(fx.notices.is_empty(), "{:?}", fx.notices);
    assert_eq!(fx.receipts["r1"]["pr_quieta"]["paso"], "lentes-en-curso");
    // The round closes at `cierre`: the step appears with the clock there,
    // so 29 min later nothing fires yet (registration is long past)...
    let cierre = NOW + 40.0 * 60.0;
    let (_, fx) = run(
        mundo(ronda(true, Some(cierre))),
        "r1",
        Value::Null,
        cierre + QUIET_S - 60.0,
        fx,
    );
    assert!(fx.notices.is_empty(), "the clock starts at the round close");
    assert_eq!(fx.receipts["r1"]["pr_quieta"]["paso"], "firma-pedida");
    assert_eq!(fx.receipts["r1"]["pr_quieta"]["desde"], json!(cierre));
    // ...past the quiet window counted from `cierre`, it goes out.
    let (_, fx) = run(
        mundo(ronda(true, Some(cierre))),
        "r1",
        Value::Null,
        cierre + QUIET_S + 60.0,
        fx,
    );
    assert_eq!(fx.notices.len(), 1, "{:?}", fx.notices);
    assert_eq!(fx.notices[0].0, "claude");
}

// --------------------------------- sweep of closed receipts

/// Only a proven empty diff with a `closed` receipt and a still-open PR
/// closes it: anything else leaves the forge alone. Receipts are grouped
/// by project, so the two projects below cost one listing each.
#[test]
fn sweep_closes_only_proven_empty_closed_prs() {
    let closed = |id: &str, project: &str, pr: u64, head: &str, status: &str| {
        delivered(
            id,
            project,
            pr,
            head,
            json!({"status": status, "ticket": "T-9", "pm": "PM-z"}),
        )
    };
    let receipts = vec![
        ("a".to_string(), closed("a", "/repo", 7, "h9", "closed")),
        ("b".to_string(), closed("b", "/repo", 8, "h8", "delivered")),
        ("c".to_string(), closed("c", "/repo", 9, "h7", "closed")),
        ("d".to_string(), closed("d", "/other", 3, "h3", "closed")),
        (
            "e".to_string(),
            delivered("e", "/repo", 0, "", json!({"status": "closed"})),
        ),
    ];
    let world = RefCell::new(FakeWorld {
        open_prs: Some(BTreeSet::from([3, 7, 8, 9])),
        empty_diff: Some(BTreeSet::from([
            "h9".to_string(),
            "h8".to_string(),
            "h3".to_string(),
        ])),
        ..FakeWorld::default()
    });
    let mut notices = Vec::new();
    let lines = PrQuieta::barrer(&receipts, &world, "claude", &mut notices);
    // `b` is not closed, `c` is not empty, `e` has no PR: only 7 and 3.
    let mut closed_prs = world.borrow().closed.clone();
    closed_prs.sort_unstable();
    assert_eq!(closed_prs, vec![3, 7]);
    assert_eq!(lines.len(), 2);
    assert_eq!(notices.len(), 2);
    let comment = &world.borrow().comments[0];
    assert!(
        comment.contains("h3") || comment.contains("h9"),
        "names the head: {comment}"
    );
    assert_eq!(world.borrow().listings.get(), 2, "one listing per project");
    assert!(
        notices
            .iter()
            .any(|(_, _, _, texto)| texto.contains("cerrada en GitHub")),
        "the closed PR keeps its notice: {notices:?}"
    );
    // Forge-unknown receipts are never touched: fail closed.
    let unknown = RefCell::new(FakeWorld {
        open_prs: None,
        empty_diff: Some(BTreeSet::from(["h9".to_string()])),
        ..FakeWorld::default()
    });
    let mut notices = Vec::new();
    assert!(PrQuieta::barrer(&receipts[0..1], &unknown, "claude", &mut notices).is_empty());
    assert!(unknown.borrow().closed.is_empty());
    assert!(notices.is_empty());
}

/// The listing was read before the forge merged the PR: the close-time view
/// says it is already done, so no close runs and no notice is written.
#[test]
fn sweep_leaves_a_pr_merged_after_the_listing_alone() {
    let receipt = delivered(
        "a",
        "/repo",
        7,
        "h9",
        json!({"status": "closed", "ticket": "T-9", "pm": "PM-z"}),
    );
    let world = RefCell::new(FakeWorld {
        open_prs: Some(BTreeSet::from([7])),
        empty_diff: Some(BTreeSet::from(["h9".to_string()])),
        merged: BTreeSet::from([7]),
        ..FakeWorld::default()
    });
    let mut notices = Vec::new();
    let lines = PrQuieta::barrer(
        &[("a".to_string(), receipt)],
        &world,
        "claude",
        &mut notices,
    );
    assert!(lines.is_empty());
    assert!(notices.is_empty(), "no notice for a merged PR: {notices:?}");
    assert!(world.borrow().closed.is_empty());
    assert!(world.borrow().comments.is_empty());
}

/// A real close failure (the PR is still open and the forge rejects the
/// close) keeps its `[encargo]`, exactly once.
#[test]
fn sweep_keeps_the_notice_of_a_real_close_failure() {
    let receipt = delivered(
        "a",
        "/repo",
        7,
        "h9",
        json!({"status": "closed", "ticket": "T-9", "pm": "PM-z"}),
    );
    let world = RefCell::new(FakeWorld {
        open_prs: Some(BTreeSet::from([7])),
        empty_diff: Some(BTreeSet::from(["h9".to_string()])),
        close_fails: true,
        ..FakeWorld::default()
    });
    let mut notices = Vec::new();
    let lines = PrQuieta::barrer(
        &[("a".to_string(), receipt)],
        &world,
        "claude",
        &mut notices,
    );
    assert!(lines.is_empty());
    assert_eq!(notices.len(), 1, "one notice: {notices:?}");
    assert!(notices[0].3.contains("[encargo]"));
    assert!(notices[0].3.contains("no pudo cerrar la PR #7"));
}

// --------------------------------- one listing per project per tick

/// A tick with several receipts shares one open-PR listing per project:
/// the forge is never asked per receipt.
#[test]
fn one_forge_listing_per_project_per_tick() {
    let world = FakeWorld {
        open_prs: Some(BTreeSet::from([5, 6, 7])),
        red: true,
        ..FakeWorld::default()
    };
    let pairs = vec![
        ("a".to_string(), delivered("a", "/repo", 5, "h1", json!({}))),
        ("b".to_string(), delivered("b", "/repo", 6, "h2", json!({}))),
        (
            "c".to_string(),
            delivered("c", "/other", 7, "h3", json!({})),
        ),
    ];
    let (world, _) = run_many(world, pairs, NOW, Fx::default());
    assert_eq!(
        world.listings.get(),
        2,
        "one listing per project, not per receipt"
    );
}
