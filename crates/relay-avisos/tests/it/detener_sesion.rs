#![allow(clippy::expect_used)]
//! SESION-DETENER-AL-CERRAR: a dropped or discarded attempt stops its
//! session once through the executor; a harness that cannot interrupt
//! leaves a reason line and stops nothing. REVISOR-MUERE-CON-PEDIDO: a
//! discarded order stops its reviewers once through the same executor.

use std::cell::RefCell;

use rusqlite::Connection;
use tempfile::TempDir;

use relay_avisos::drenar::{pasar, Ejecutor};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{IntentoId, PedidoId, SesionId, Sha};

const T0: i64 = 1_800_000_000;
const PEDIDO: &str = "P-9";

fn instante() -> Instante {
    let f = relay_core::fmt_cuando(T0);
    let iso = f.replace(" +0000", ":00Z").replacen(' ', "T", 1);
    Instante::nuevo(iso).expect("instant")
}

fn pid() -> PedidoId {
    PedidoId::nuevo(PEDIDO).expect("id")
}

fn actor() -> Actor {
    Actor::nuevo("test").expect("actor")
}

fn lanzado() -> Evento {
    Evento::Lanzado {
        pedido: pid(),
        intento: IntentoId::nuevo("I-0").expect("id"),
        base: Sha::nuevo("a".repeat(40)).expect("sha"),
        rama: "dev/P-9--PM-rust".to_string(),
        actor: actor(),
        en: instante(),
    }
}

fn arrancado() -> Evento {
    Evento::Arrancado {
        pedido: pid(),
        intento: IntentoId::nuevo("I-0").expect("id"),
        sesion: SesionId::nuevo("S-1").expect("id"),
        actor: actor(),
        en: instante(),
    }
}

fn caido() -> Evento {
    Evento::Caido {
        pedido: pid(),
        intento: IntentoId::nuevo("I-0").expect("id"),
        motivo: "died".to_string(),
        actor: actor(),
        en: instante(),
        causa: None,
    }
}

fn descartado() -> Evento {
    Evento::Descartado {
        pedido: pid(),
        motivo: "out".to_string(),
        actor: actor(),
        en: instante(),
    }
}

struct Mundo {
    _tmp: TempDir,
    raiz: std::path::PathBuf,
    base: Connection,
}

impl Mundo {
    /// An order with a running attempt whose session is `S-1`, then `fin`.
    fn con(fin: Evento) -> Self {
        let tmp = TempDir::new().expect("tempdir");
        let raiz = tmp.path().join("inbox");
        std::fs::create_dir_all(&raiz).expect("inbox dir");
        let mut base =
            relay_log::esquema::conectar(&relay_log::ruta_db(&raiz)).expect("eventos.db");
        let semilla = relay_core::estado::Pedido::nuevo(
            pid(),
            relay_core::ids::Ticket::nuevo(PEDIDO).expect("ticket"),
            "dev/P-9--PM-rust".to_string(),
        );
        let tx = base.transaction().expect("tx");
        relay_log::sembrar(&tx, &semilla, instante().as_str()).expect("sembrar");
        tx.commit().expect("commit");
        for (n, e) in [lanzado(), arrancado(), fin].iter().enumerate() {
            relay_log::registrar(&mut base, e, &format!("origen-{n}"), None).expect("registrar");
        }
        Self {
            _tmp: tmp,
            raiz,
            base,
        }
    }

    fn pasa(&self, motor: &Motor, paso: i64) -> relay_avisos::Reporte {
        pasar(&self.base, &self.raiz, T0 + paso, motor, &|_: &str| false).expect("pasar")
    }
}

/// Executor double: records stop requests; `rechaza` makes it refuse.
struct Motor {
    detenidas: RefCell<Vec<(String, String)>>,
    revisores: RefCell<Vec<String>>,
    rechaza: Option<&'static str>,
}

impl Motor {
    fn nuevo(rechaza: Option<&'static str>) -> Self {
        Self {
            detenidas: RefCell::new(Vec::new()),
            revisores: RefCell::new(Vec::new()),
            rechaza,
        }
    }
}

impl Ejecutor for Motor {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        (rol == "tecnica").then(|| "claude".to_string())
    }
    fn detener_sesion(&self, pedido: &str, sesion: &str) -> Result<(), String> {
        if let Some(motivo) = self.rechaza {
            return Err(motivo.to_string());
        }
        self.detenidas
            .borrow_mut()
            .push((pedido.to_string(), sesion.to_string()));
        Ok(())
    }
    fn detener_revisores(&self, pedido: &str) -> Result<(), String> {
        if let Some(motivo) = self.rechaza {
            return Err(motivo.to_string());
        }
        self.revisores.borrow_mut().push(pedido.to_string());
        Ok(())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

fn una_vez(fin: Evento) {
    let mundo = Mundo::con(fin);
    let motor = Motor::nuevo(None);
    mundo.pasa(&motor, 0);
    assert_eq!(
        *motor.detenidas.borrow(),
        vec![(PEDIDO.to_string(), "S-1".to_string())]
    );
    // A second pass over the same attempt does nothing and does not fail.
    mundo.pasa(&motor, 1);
    mundo.pasa(&motor, 2);
    assert_eq!(motor.detenidas.borrow().len(), 1);
}

#[test]
fn dropped_attempt_stops_its_session_once() {
    una_vez(caido());
}

#[test]
fn discarded_order_stops_its_session_once() {
    una_vez(descartado());
}

#[test]
fn harness_without_interrupt_leaves_a_reason_line() {
    let mundo = Mundo::con(caido());
    let motor = Motor::nuevo(Some("harness cannot interrupt"));
    let reporte = mundo.pasa(&motor, 0);
    assert!(motor.detenidas.borrow().is_empty());
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l.contains("detener: P-9") && l.contains("harness cannot interrupt")),
        "lines: {:?}",
        reporte.lineas
    );
}

#[test]
fn discarded_order_stops_its_reviewers_once() {
    let mundo = Mundo::con(descartado());
    let motor = Motor::nuevo(None);
    let reporte = mundo.pasa(&motor, 0);
    assert_eq!(*motor.revisores.borrow(), vec![PEDIDO.to_string()]);
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l == "revisores detenidos: P-9"),
        "lines: {:?}",
        reporte.lineas
    );
    mundo.pasa(&motor, 1);
    assert_eq!(motor.revisores.borrow().len(), 1, "delivered once");
}

#[test]
fn reviewers_that_cannot_be_stopped_stay_pending() {
    let mundo = Mundo::con(descartado());
    let reporte = mundo.pasa(&Motor::nuevo(Some("still running")), 0);
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l.contains("revisores: P-9") && l.contains("still running")),
        "lines: {:?}",
        reporte.lineas
    );
    let motor = Motor::nuevo(None);
    mundo.pasa(&motor, 1);
    assert_eq!(
        *motor.revisores.borrow(),
        vec![PEDIDO.to_string()],
        "retried"
    );
}
