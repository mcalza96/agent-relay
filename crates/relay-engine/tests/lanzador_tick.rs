//! One launcher tick (RUST-91A-LANZADOR L3): quota, pause, exhausted
//! harness, refusals and the claim, over a fake world.
#![allow(clippy::unwrap_used)]

use relay_engine::lanzador::elegir::Candidato;
use relay_engine::lanzador::uno::{uno, Resultado, Tick};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Default)]
struct Mundo {
    lleno: bool,
    pausa: Option<Option<String>>,
    cola: Vec<Value>,
    log: Vec<String>,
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
    fn rechazo(&mut self, c: &mut Candidato, _: &str) -> Option<String> {
        (c.campo("ticket") == Some("MALO")).then(|| "sin prompt".into())
    }
    fn bloquear(&mut self, c: &mut Candidato, e: &str) -> bool {
        self.log
            .push(format!("bloquea {} {e}", c.campo("id").unwrap()));
        true
    }
    fn reclamar(&mut self, c: &mut Candidato) -> Result<(), String> {
        self.log.push(format!("reclama {}", c.campo("id").unwrap()));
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
