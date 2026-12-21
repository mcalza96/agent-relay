//! One launcher tick (RUST-91A-LANZADOR L3): quota, pause, exhausted
//! harness, refusals and the claim, over a fake world.
#![allow(clippy::unwrap_used)]

use relay_engine::lanzables::Fila;
use relay_engine::lanzador::elegir::Candidato;
use relay_engine::lanzador::uno::{uno, Resultado, Tick};
use relay_engine::reglas::{lanzar_first, lanzar_tick};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Default)]
struct Mundo {
    lleno: bool,
    pausa: Option<Option<String>>,
    cola: Vec<Value>,
    log: Vec<String>,
    esperando: std::collections::BTreeSet<String>,
}

impl Tick for Mundo {
    fn reconciliar(&mut self) {}
    fn vivos(&mut self) -> (usize, usize) {
        (3, 1)
    }
    fn puede(&mut self, _: usize) -> (bool, Option<String>) {
        (!self.lleno, self.lleno.then(|| "sin cupo".into()))
    }
    fn cupo_lleno(&mut self, v: usize, d: usize, r: Option<&str>) {
        self.log.push(format!("lleno {v}/{d} {}", r.unwrap_or("")));
    }
    fn cupo_libre(&mut self) {}
    fn cola(&mut self) -> Vec<Candidato> {
        self.cola
            .iter()
            .map(|d| Candidato::nuevo("x".into(), d.clone()))
            .collect()
    }
    fn pausa(&mut self) -> Option<Option<String>> {
        self.pausa.clone()
    }
    fn harness(&self, c: &Candidato) -> String {
        c.campo("harness").unwrap_or("opencode").into()
    }
    fn cuota_agotada(&self, h: &str) -> bool {
        h == "claude"
    }
    fn omitir(&mut self, m: &str) {
        self.log.push(m.into());
    }
    fn waiting(&mut self, c: &mut Candidato) -> bool {
        let id = c.campo("id").unwrap_or("").to_string();
        if self.esperando.contains(&id) {
            self.log.push(format!("espera {id}"));
            return true;
        }
        false
    }
    fn rechazo(&mut self, c: &mut Candidato, _: &str) -> Option<String> {
        (c.campo("ticket") == Some("MALO")).then(|| "sin prompt".into())
    }
    fn bloquear(&mut self, c: &mut Candidato, e: &str) -> bool {
        self.log
            .push(format!("bloquea {} {e}", c.campo("id").unwrap()));
        true
    }
    fn reclamar(&mut self, c: &mut Candidato) -> Result<(), String> {
        let id = c.campo("id").unwrap().to_string();
        self.log.push(format!("reclama {id}"));
        // The claim takes the request out of the queue, like the row does.
        self.cola
            .retain(|e| e.get("id").and_then(Value::as_str) != Some(id.as_str()));
        Ok(())
    }
    fn proyectar(&mut self, id: &str, cambio: &str) {
        self.log.push(format!("{id} {cambio}"));
    }
    fn reap(&mut self) {}
    fn lanzar(&mut self, c: Candidato) -> Option<String> {
        Some(format!("ses_{}", c.campo("id").unwrap()))
    }
}

#[test]
fn a_tick_skips_paused_exhausted_and_refused_requests_and_claims_the_first_launchable() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        lleno: true,
        ..Mundo::default()
    };
    assert_eq!(uno(&mut m, &mut vista), Resultado::Vacio);
    assert_eq!(m.log, vec!["lleno 3/1 sin cupo"]);
    let mut m = Mundo {
        pausa: Some(Some("PM-a".into())),
        cola: vec![
            json!({"id": "P0", "ticket": "T0", "pm": "PM-b"}),
            json!({"id": "P1", "ticket": "T1", "pm": "PM-a", "harness": "claude"}),
            json!({"id": "P2", "ticket": "T2", "pm": "PM-a", "harness": "claude"}),
            json!({"id": "P3", "ticket": "MALO", "pm": "PM-a"}),
            json!({"id": "P4", "ticket": "T4", "pm": "PM-a", "status": "blocked"}),
            json!({"id": "P5", "ticket": "T5", "pm": "PM-a"}),
        ],
        ..Mundo::default()
    };
    assert_eq!(uno(&mut m, &mut vista), Resultado::Lanzado("ses_P4".into()));
    assert_eq!(
        m.log,
        vec![
            "cuota claude agotada; se omite el harness",
            "bloquea P3 sin prompt",
            "reclama P4",
            "P3 bloqueado",
            "P4 encolado",
        ]
    );
}

/// LANZAR-SIN-PM: the only cap is the machine quota. Seven requests of the
/// same line (same PM) all launch, one per tick, with quota free.
#[test]
fn seven_requests_of_one_line_launch_with_machine_quota_free() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        cola: (0..7)
            .map(|i| json!({"id": format!("P{i}"), "ticket": format!("T{i}"), "pm": "PM-linea"}))
            .collect(),
        ..Mundo::default()
    };
    let mut lanzados = Vec::new();
    while let Resultado::Lanzado(sid) = uno(&mut m, &mut vista) {
        lanzados.push(sid);
    }
    assert_eq!(lanzados.len(), 7, "no per-PM cap: {lanzados:?}");
}

fn fila(ticket: &str, motivo: Option<&str>) -> Fila {
    Fila {
        ticket: ticket.into(),
        pm: Some("PM-rust".into()),
        motivo: motivo.map(str::to_string),
        avisar: None,
        cumplidas: Vec::new(),
        alertas: Vec::new(),
        espera_ajena: false,
    }
}

/// Contract of the motor `lanzar` rule (corte A): one launchable row with
/// room launches exactly one with its claim; a blocked board or a full
/// quota (folded into the motives as `sin cupo`) launches nothing, without
/// even running the tick; a second tick never relaunches the same request.
#[test]
fn motor_launch_tick_launches_one_receipt_and_never_twice() {
    let filas = vec![fila("T-0", Some("pedido P0 abierto")), fila("T-1", None)];
    assert_eq!(lanzar_first(&filas), Some("T-1"));
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        cola: vec![json!({"id": "P1", "ticket": "T-1"})],
        ..Mundo::default()
    };
    assert_eq!(
        lanzar_tick(&mut m, &filas, &mut vista, false),
        Resultado::Lanzado("ses_P1".into())
    );
    assert_eq!(m.log, vec!["reclama P1"]);
    // Second tick: the claim took P1 out of the queue, nothing relaunches.
    m.cola.clear();
    assert_eq!(
        lanzar_tick(&mut m, &filas, &mut vista, false),
        Resultado::Vacio
    );
    assert_eq!(m.log, vec!["reclama P1"]);
    // Blocked board, and full quota folded into the motives: no tick at all.
    for motivo in ["pedido P1 abierto", "sin cupo"] {
        let mut m = Mundo {
            cola: vec![json!({"id": "P1", "ticket": "T-1"})],
            ..Mundo::default()
        };
        let filas = vec![fila("T-1", Some(motivo))];
        assert_eq!(lanzar_first(&filas), None);
        assert_eq!(
            lanzar_tick(&mut m, &filas, &mut vista, false),
            Resultado::Vacio
        );
        assert!(m.log.is_empty(), "a blocked tick launches nothing");
    }
}

/// 2026-12-09: a PM enqueued seven requests while the quota was full; its
/// consumer gave up, and the motor skipped the tick because every row of
/// the projection was blocked (an enqueued request is not launchable
/// again). The queue itself now wakes the tick.
#[test]
fn an_enqueued_request_launches_on_the_motor_tick_with_a_blocked_board() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        cola: vec![json!({"id": "P1", "ticket": "T-1"})],
        ..Mundo::default()
    };
    let filas = vec![fila("T-1", Some("pedido P1 abierto"))];
    assert_eq!(
        lanzar_tick(&mut m, &filas, &mut vista, true),
        Resultado::Lanzado("ses_P1".into())
    );
    assert_eq!(m.log, vec!["reclama P1"]);
}

/// REVISION-ANTES-DE-FIRMA (addendum): the dev fair share and the reviewer
/// lane decide apart. With the dev share full the review round still
/// launches; a full reviewer lane launches nothing.
#[test]
fn the_review_lane_launches_outside_the_dev_fair_share() {
    struct DosCarriles {
        cola: Vec<Value>,
        lanzados: Vec<String>,
        revisores_llenos: bool,
        llenos: Vec<String>,
    }
    impl Tick for DosCarriles {
        fn reconciliar(&mut self) {}
        fn vivos(&mut self) -> (usize, usize) {
            (6, 0)
        }
        fn puede(&mut self, _: usize) -> (bool, Option<String>) {
            (true, None)
        }
        fn cupo(&mut self, c: &Candidato, _: usize) -> (bool, Option<String>) {
            if c.campo("rol") == Some("revisor") {
                if self.revisores_llenos {
                    return (false, Some("cupo de revisores lleno (2/2)".into()));
                }
                return (true, None);
            }
            (false, Some("parte justa llena (6/6)".into()))
        }
        fn cupo_lleno(&mut self, _: usize, _: usize, razon: Option<&str>) {
            self.llenos.push(razon.unwrap_or("").to_string());
        }
        fn cupo_libre(&mut self) {}
        fn cola(&mut self) -> Vec<Candidato> {
            self.cola
                .iter()
                .map(|d| Candidato::nuevo("x".into(), d.clone()))
                .collect()
        }
        fn pausa(&mut self) -> Option<Option<String>> {
            None
        }
        fn harness(&self, _: &Candidato) -> String {
            "opencode".into()
        }
        fn cuota_agotada(&self, _: &str) -> bool {
            false
        }
        fn omitir(&mut self, _: &str) {}
        fn rechazo(&mut self, _: &mut Candidato, _: &str) -> Option<String> {
            None
        }
        fn bloquear(&mut self, _: &mut Candidato, _: &str) -> bool {
            false
        }
        fn reclamar(&mut self, c: &mut Candidato) -> Result<(), String> {
            let id = c.campo("id").unwrap().to_string();
            self.cola
                .retain(|e| e.get("id").and_then(Value::as_str) != Some(id.as_str()));
            Ok(())
        }
        fn proyectar(&mut self, _: &str, _: &str) {}
        fn reap(&mut self) {}
        fn lanzar(&mut self, c: Candidato) -> Option<String> {
            self.lanzados.push(c.campo("id").unwrap().into());
            Some("ses".into())
        }
    }
    let dev = json!({"id": "P-dev", "ticket": "T1", "pm": "PM"});
    let revisor = json!({"id": "REV-P-1--aaaa--inverso", "rol": "revisor",
                         "revisado": "P-1", "head": "aaaa", "ticket": "T1", "pm": "PM"});
    let mut m = DosCarriles {
        cola: vec![dev.clone(), revisor.clone()],
        lanzados: Vec::new(),
        revisores_llenos: false,
        llenos: Vec::new(),
    };
    assert_eq!(
        uno(&mut m, &mut BTreeSet::new()),
        Resultado::Lanzado("ses".into())
    );
    assert_eq!(m.lanzados, ["REV-P-1--aaaa--inverso"]);
    assert_eq!(m.llenos, ["parte justa llena (6/6)"]);
    let mut m = DosCarriles {
        cola: vec![revisor],
        lanzados: Vec::new(),
        revisores_llenos: true,
        llenos: Vec::new(),
    };
    assert_eq!(uno(&mut m, &mut BTreeSet::new()), Resultado::Vacio);
    assert!(m.lanzados.is_empty());
    assert_eq!(m.llenos, ["cupo de revisores lleno (2/2)"]);
}

/// DEPENDIENTE-SE-LANZA-SOLO: a waiting order is skipped silently (never
/// blocked nor noticed) and launches once its wait is gone; the motor's pass
/// drains every released order, the quota re-checked on each tick.
#[test]
fn a_waiting_order_is_skipped_silently_and_released_orders_drain() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        cola: vec![
            json!({"id": "P0", "ticket": "T0"}),
            json!({"id": "P1", "ticket": "T1"}),
        ],
        esperando: BTreeSet::from(["P0".to_string()]),
        ..Mundo::default()
    };
    assert_eq!(uno(&mut m, &mut vista), Resultado::Lanzado("ses_P1".into()));
    assert_eq!(
        m.log,
        vec!["espera P0", "reclama P1"],
        "a wait neither blocks nor notifies"
    );
    assert_eq!(uno(&mut m, &mut vista), Resultado::Vacio, "P0 stays queued");
    m.esperando.clear();
    assert_eq!(uno(&mut m, &mut vista), Resultado::Lanzado("ses_P0".into()));
    let mut m = Mundo {
        cola: vec![
            json!({"id": "P2", "ticket": "T2"}),
            json!({"id": "P3", "ticket": "T3"}),
        ],
        ..Mundo::default()
    };
    let filas = vec![fila("T-2", None)];
    assert_eq!(
        lanzar_tick(&mut m, &filas, &mut vista, true),
        Resultado::Lanzado("ses_P3".into())
    );
    assert_eq!(m.log, vec!["reclama P2", "reclama P3"]);
}
