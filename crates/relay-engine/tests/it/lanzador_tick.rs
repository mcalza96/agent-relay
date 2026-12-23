//! One launcher tick (RUST-91A-LANZADOR L3): quota, pause, exhausted
//! harness, refusals and the claim, over a fake world.
#![allow(clippy::unwrap_used)]

use relay_engine::lanzables::Fila;
use relay_engine::lanzador::elegir::Candidato;
use relay_engine::lanzador::uno::{uno_excluding, Resultado, Tick};
use relay_engine::reglas::{lanzar_first, lanzar_tick};
use relay_engine_base::cupo::Tipo;
use serde_json::{json, Value};
use std::collections::BTreeSet;

struct Mundo {
    /// Live requests and cap per lane (`Tipo::indice`): devs, then lenses.
    vivos: [usize; 2],
    tope: [usize; 2],
    desconocidos: usize,
    pausa: Option<String>,
    espera: Option<String>,
    falla_reclamar: std::collections::BTreeSet<String>,
    /// Ids whose launch fails in `lanzar` (and returns to the queue front,
    /// like the real `devolver` after a launch with no session).
    falla_lanzar: std::collections::BTreeSet<String>,
    /// Every launch attempt, in order.
    intentos: Vec<String>,
    cola: Vec<Value>,
    log: Vec<String>,
    esperando: std::collections::BTreeSet<String>,
    /// Quota probes (`vivos` + `puede`) this world paid.
    cupo_sondeos: usize,
    reconciliados: usize,
    activas: usize,
}

impl Default for Mundo {
    fn default() -> Self {
        Self {
            vivos: [0, 0],
            tope: [6, 3],
            desconocidos: 0,
            pausa: None,
            espera: None,
            falla_reclamar: std::collections::BTreeSet::new(),
            falla_lanzar: std::collections::BTreeSet::new(),
            intentos: Vec::new(),
            cola: Vec::new(),
            log: Vec::new(),
            esperando: std::collections::BTreeSet::new(),
            cupo_sondeos: 0,
            reconciliados: 0,
            activas: 0,
        }
    }
}

impl Tick for Mundo {
    fn reconciliar(&mut self) {
        self.reconciliados += 1;
    }
    fn espera_servicio(&mut self) -> Option<String> {
        self.espera.clone()
    }
    fn cola_quieta(&mut self, omitidos: &[relay_engine_base::lanzador::tick::Omitido]) {
        let firma = omitidos
            .iter()
            .map(|o| format!("{}: {}", o.id, o.motivo))
            .collect::<Vec<_>>()
            .join("; ");
        self.log.push(format!("quieta {firma}"));
    }
    fn cola_activa(&mut self) {
        self.activas += 1;
    }
    fn vivos(&mut self, tipo: Tipo) -> (usize, usize) {
        self.cupo_sondeos += 1;
        (self.vivos[tipo.indice()], self.desconocidos)
    }
    fn puede(&mut self, tipo: Tipo, vivos: usize) -> (bool, Option<String>) {
        self.cupo_sondeos += 1;
        let tope = self.tope[tipo.indice()];
        let puede = vivos < tope;
        (
            puede,
            (!puede).then(|| format!("sin cupo de máquina ({vivos}/{tope})")),
        )
    }
    fn cupo_lleno(&mut self, tipo: Tipo, v: usize, d: usize, r: Option<&str>) {
        self.log.push(format!(
            "lleno {} {v}/{d} {}",
            tipo.clave(),
            r.unwrap_or("")
        ));
    }
    fn cupo_libre(&mut self, _: Tipo) {}
    fn cola(&mut self) -> Vec<Candidato> {
        self.cola
            .iter()
            .map(|d| Candidato::nuevo("x".into(), d.clone()))
            .collect()
    }
    fn pausa(&mut self) -> Option<String> {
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
        if self.falla_reclamar.contains(&id) {
            return Err("reserva ocupada".into());
        }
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
        let id = c.campo("id").unwrap().to_string();
        self.intentos.push(id.clone());
        if self.falla_lanzar.contains(&id) {
            // A launch with no session returns the request to the queue
            // (front, as its original arrival kept it there).
            self.cola.insert(0, c.datos.clone());
            return None;
        }
        Some(format!("ses_{id}"))
    }
}

#[test]
fn a_tick_skips_exhausted_and_refused_requests_and_claims_the_first_launchable() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        vivos: [6, 0],
        desconocidos: 1,
        cola: vec![json!({"id": "P0", "ticket": "T0"})],
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Vacio
    );
    assert_eq!(m.log, vec!["lleno devs 6/1 sin cupo de máquina (6/6)"]);
    let mut m = Mundo {
        cola: vec![
            json!({"id": "P1", "ticket": "T1", "pm": "PM-a", "harness": "claude"}),
            json!({"id": "P2", "ticket": "T2", "pm": "PM-a", "harness": "claude"}),
            json!({"id": "P3", "ticket": "MALO", "pm": "PM-a"}),
            json!({"id": "P4", "ticket": "T4", "pm": "PM-a", "status": "blocked"}),
            json!({"id": "P5", "ticket": "T5", "pm": "PM-a"}),
        ],
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Lanzado("ses_P4".into())
    );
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
    while let Resultado::Lanzado(sid) = uno_excluding(&mut m, &mut vista, &BTreeSet::new()) {
        lanzados.push(sid);
    }
    assert_eq!(lanzados.len(), 7, "no per-PM cap: {lanzados:?}");
}

/// REVISORES-FUERA-DEL-CUPO: with the dev quota full (6 live) a pending lens
/// still starts: the review lane has its own cap.
#[test]
fn a_full_dev_quota_does_not_hold_a_pending_lens() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        vivos: [6, 0],
        cola: vec![json!({"id": "REV-T--abc--inverso", "rol": "revisor", "ticket": "T"})],
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Lanzado("ses_REV-T--abc--inverso".into())
    );
    assert_eq!(m.log, vec!["reclama REV-T--abc--inverso"]);
}

/// ... and with the review round full (3 live lenses) the next dev starts.
#[test]
fn a_full_review_round_does_not_hold_the_next_dev() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        vivos: [5, 3],
        cola: vec![json!({"id": "P6", "ticket": "T6"})],
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Lanzado("ses_P6".into())
    );
    assert_eq!(m.log, vec!["reclama P6"]);
}

fn fila(ticket: &str, motivo: Option<&str>) -> Fila {
    Fila {
        ticket: ticket.into(),
        motivo: motivo.map(str::to_string),
        avisar: None,
        cumplidas: Vec::new(),
        espera_ajena: false,
    }
}

/// Contract of the motor `lanzar` rule (corte A): one launchable row with
/// room launches exactly one with its claim; a blocked board or a full
/// quota (folded into the motives as `sin cupo`) launches nothing but
/// still reconciles its lanes; a second tick never relaunches the same request.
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
        assert_eq!(
            m.reconciliados, 1,
            "a blocked tick still records the lens verdicts on disk"
        );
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

/// DEPENDIENTE-SE-LANZA-SOLO: a waiting order is skipped without blocking
/// and launches once its wait is gone; a discarded predecessor is noticed by
/// the real tick (espera_dependencia), not by this fake. The motor's pass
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
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Lanzado("ses_P1".into())
    );
    assert_eq!(
        m.log,
        vec!["espera P0", "reclama P1"],
        "a wait does not block; the discard notice belongs to the real tick"
    );
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Vacio,
        "P0 stays queued"
    );
    m.esperando.clear();
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Lanzado("ses_P0".into())
    );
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

/// The pause the real reader finds with `texto` as `inbox/.pausa` (`None`:
/// no file).
fn pausa_escrita(texto: Option<&[u8]>) -> Option<String> {
    let inbox = tempfile::tempdir().unwrap();
    if let Some(texto) = texto {
        std::fs::write(inbox.path().join(".pausa"), texto).unwrap();
    }
    relay_engine_base::despertar_cuota::pausa(inbox.path()).map(|p| p.to_string())
}

/// PAUSA-UN-LECTOR: whoever owns it, and even when nobody can be read as its
/// owner, a pause launches no request, its owner's included.
#[test]
fn a_pause_holds_every_request() {
    let sin_pm = json!({"id": "P0", "ticket": "T0"});
    let del_dueno = json!({"id": "P0", "ticket": "T0", "pm": "PM-x"});
    for (texto, pedido, motivo) in [
        (&b"claude TICKET"[..], &sin_pm, "paused by claude"),
        (b"PM-x TICKET why", &del_dueno, "paused by PM-x"),
        (b"", &sin_pm, "paused: inbox/.pausa names no owner"),
        (b"\xff\xfe", &sin_pm, "paused: inbox/.pausa is unreadable"),
    ] {
        let mut m = Mundo {
            pausa: pausa_escrita(Some(texto)),
            cola: vec![pedido.clone()],
            ..Mundo::default()
        };
        assert_eq!(
            uno_excluding(&mut m, &mut BTreeSet::new(), &BTreeSet::new()),
            Resultado::Vacio,
            "{motivo}"
        );
        assert_eq!(m.log.len(), 1, "{:?}", m.log);
        assert!(
            m.log[0].starts_with(&format!("quieta P0: {motivo}")),
            "{:?}",
            m.log
        );
        assert_eq!(m.cupo_sondeos, 0, "a paused pass probes no quota");
    }
    let mut m = Mundo {
        pausa: pausa_escrita(None),
        cola: vec![sin_pm],
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut BTreeSet::new(), &BTreeSet::new()),
        Resultado::Lanzado("ses_P0".into())
    );
}

/// LANZAR-OCIOSO-BARATO: an idle pass whose every order waits on an open
/// predecessor resolves each wait once and probes no quota at all (the
/// probes re-check every queued order and count the other projects);
/// releasing the wait probes again and launches.
#[test]
fn an_all_waiting_pass_probes_no_quota() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        cola: vec![
            json!({"id": "P0", "ticket": "T0"}),
            json!({"id": "P1", "ticket": "T1"}),
        ],
        esperando: BTreeSet::from(["P0".to_string(), "P1".to_string()]),
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Vacio
    );
    assert_eq!(
        m.cupo_sondeos, 0,
        "an idle pass with every order waiting probes no quota"
    );
    assert_eq!(
        m.log,
        vec![
            "espera P0",
            "espera P1",
            "quieta P0: predecesor abierto; P1: predecesor abierto"
        ],
        "each wait is resolved once and noted once"
    );
    m.esperando.clear();
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Lanzado("ses_P0".into())
    );
    assert!(
        m.cupo_sondeos > 0,
        "a released order probes the quota again"
    );
}

/// COLA-QUIETA-CON-MOTIVO punto 1: a claim error on the first pedido is
/// recorded with its id, the walk goes on to the next one (which launches),
/// and the failed pedido stays queued for the next pass.
#[test]
fn reclamar_falla_registra_el_error_y_lanza_el_siguiente() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        cola: vec![
            json!({"id": "P0", "ticket": "T0"}),
            json!({"id": "P1", "ticket": "T1"}),
        ],
        falla_reclamar: BTreeSet::from(["P0".to_string()]),
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Lanzado("ses_P1".into())
    );
    assert_eq!(
        m.log,
        vec![
            "reclama P1",
            "quieta P0: error al reservar: reserva ocupada"
        ]
    );
    assert_eq!(
        m.cola,
        vec![json!({"id": "P0", "ticket": "T0"})],
        "the failed pedido stays queued"
    );
    assert_eq!(m.activas, 1, "the launch closed the quiet episode");
}

/// COLA-QUIETA-CON-MOTIVO punto 2: every empty exit with a pending queue
/// and room in its lane leaves its reason on record.
#[test]
fn cada_salida_vacia_con_cupo_libre_deja_su_motivo() {
    let mut vista = BTreeSet::new();
    // Service/fetch wait: the tick exits before walking the queue.
    let mut m = Mundo {
        espera: Some("servicio caído".into()),
        cola: vec![
            json!({"id": "P0", "ticket": "T0"}),
            json!({"id": "P1", "ticket": "T1"}),
        ],
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Vacio
    );
    assert_eq!(
        m.log,
        vec![
            "quieta P0: espera de servicio o red: servicio caído; \
             P1: espera de servicio o red: servicio caído"
        ]
    );
    // Exhausted harness quota.
    let mut m = Mundo {
        cola: vec![json!({"id": "P0", "ticket": "T0", "harness": "claude"})],
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Vacio
    );
    assert_eq!(
        m.log,
        vec![
            "cuota claude agotada; se omite el harness",
            "quieta P0: cuota claude agotada",
        ]
    );
    // An open predecessor holds the pedido.
    let mut m = Mundo {
        cola: vec![json!({"id": "P0", "ticket": "T0"})],
        esperando: BTreeSet::from(["P0".to_string()]),
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Vacio
    );
    assert_eq!(m.log, vec!["espera P0", "quieta P0: predecesor abierto"]);
    // A claim error with nobody else behind it.
    let mut m = Mundo {
        cola: vec![json!({"id": "P0", "ticket": "T0"})],
        falla_reclamar: BTreeSet::from(["P0".to_string()]),
        ..Mundo::default()
    };
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Vacio
    );
    assert_eq!(m.log, vec!["quieta P0: error al reservar: reserva ocupada"]);
    // Nothing pending: nothing is written.
    let mut m = Mundo::default();
    assert_eq!(
        uno_excluding(&mut m, &mut vista, &BTreeSet::new()),
        Resultado::Vacio
    );
    assert!(
        m.log.is_empty(),
        "an empty queue writes nothing: {:?}",
        m.log
    );
}

/// LANZAR-FALLO-NO-CORTA points 1 and 3: the first launch fails and the
/// request returns to the queue front, yet the other two launch in the
/// same pass, the failed one is not retried in it, and the pass result
/// still reports the failure (once). The exclusion is pass-scoped: the
/// next pass retries it as usual.
#[test]
fn a_failed_launch_does_not_stop_the_pass_nor_retry_in_it() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        cola: vec![
            json!({"id": "P0", "ticket": "T0"}),
            json!({"id": "P1", "ticket": "T1"}),
            json!({"id": "P2", "ticket": "T2"}),
        ],
        falla_lanzar: BTreeSet::from(["P0".to_string()]),
        ..Mundo::default()
    };
    let filas = vec![fila("T-0", None)];
    assert_eq!(
        lanzar_tick(&mut m, &filas, &mut vista, false),
        Resultado::Fallo("P0".into())
    );
    assert_eq!(
        m.intentos,
        vec!["P0", "P1", "P2"],
        "each request attempted once, in queue order"
    );
    assert_eq!(
        m.cola,
        vec![json!({"id": "P0", "ticket": "T0"})],
        "the failed request stays queued for its later retry"
    );
    m.falla_lanzar.clear();
    assert_eq!(
        lanzar_tick(&mut m, &filas, &mut vista, false),
        Resultado::Lanzado("ses_P0".into())
    );
    assert_eq!(m.intentos, vec!["P0", "P1", "P2", "P0"]);
}

/// LANZAR-FALLO-NO-CORTA point 2: when every launch fails (each returns
/// to the queue front) the pass still ends, with exactly one attempt per
/// request and the first failure as its result.
#[test]
fn when_every_launch_fails_the_pass_ends_with_one_attempt_each() {
    let mut vista = BTreeSet::new();
    let mut m = Mundo {
        cola: vec![
            json!({"id": "P0", "ticket": "T0"}),
            json!({"id": "P1", "ticket": "T1"}),
            json!({"id": "P2", "ticket": "T2"}),
        ],
        falla_lanzar: BTreeSet::from(["P0".to_string(), "P1".to_string(), "P2".to_string()]),
        ..Mundo::default()
    };
    let filas = vec![fila("T-0", None)];
    assert_eq!(
        lanzar_tick(&mut m, &filas, &mut vista, false),
        Resultado::Fallo("P0".into())
    );
    assert_eq!(m.intentos, vec!["P0", "P1", "P2"]);
    assert_eq!(m.cola.len(), 3, "every failed request stays queued");
}
