#![allow(clippy::expect_used)]
//! WORKTREE-AL-CERRAR: a terminal transition queues its worktree retire in
//! the outbox and the drainer delivers it once.

use rusqlite::Connection;
use tempfile::TempDir;

use relay_avisos::drenar::{entregar_avisos, Ejecutor};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{PedidoId, Ticket};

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

fn descartado() -> Evento {
    Evento::Descartado {
        pedido: pid(),
        motivo: "out".to_string(),
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(),
    }
}

struct Mundo {
    _tmp: TempDir,
    raiz: std::path::PathBuf,
    base: Connection,
}

impl Mundo {
    /// A seeded order that reaches `discarded` in one event.
    fn nuevo() -> Self {
        let tmp = TempDir::new().expect("tempdir");
        let raiz = tmp.path().join("inbox");
        std::fs::create_dir_all(&raiz).expect("inbox dir");
        let mut base =
            relay_log::esquema::conectar(&relay_log::ruta_db(&raiz)).expect("eventos.db");
        let semilla = relay_core::estado::Pedido::nuevo(
            pid(),
            Ticket::nuevo(PEDIDO).expect("ticket"),
            "dev/P-9--PM-rust".to_string(),
        );
        let tx = base.transaction().expect("tx");
        relay_log::sembrar(&tx, &semilla, instante().as_str()).expect("sembrar");
        tx.commit().expect("commit");
        relay_log::registrar(&mut base, &descartado(), "origen-0", None).expect("registrar");
        Self {
            _tmp: tmp,
            raiz,
            base,
        }
    }

    fn pasa(&self, paso: i64) -> Vec<String> {
        let motor = Escritor;
        entregar_avisos(&self.base, &self.raiz, T0 + paso, &motor)
            .expect("entregar")
            .lineas
    }

    /// Delivery stamps of the retire rows, oldest first.
    fn entregas(&self) -> Vec<Option<String>> {
        let mut stmt = self
            .base
            .prepare(
                "SELECT entregado_ts FROM outbox WHERE destinatario = 'retirar-worktree' ORDER BY rowid",
            )
            .expect("query");
        stmt.query_map([], |f| f.get(0))
            .expect("filas")
            .map(|f| f.expect("fila"))
            .collect()
    }
}

/// Executor double: owns no worktree, so the trait default answers.
struct Escritor;

impl Ejecutor for Escritor {
    fn buzon_de_rol(&self, _: &str) -> Option<String> {
        None
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

/// Executor double that counts the PR closes it was asked for.
#[derive(Default)]
struct Forja {
    cierres: std::cell::Cell<usize>,
}

impl Ejecutor for Forja {
    fn buzon_de_rol(&self, _: &str) -> Option<String> {
        None
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
    fn cerrar_pr(&self, _pedido: &str) -> Result<(), String> {
        self.cierres.set(self.cierres.get() + 1);
        Ok(())
    }
}

#[test]
fn discarded_order_queues_its_retire_and_it_is_delivered_once() {
    let mundo = Mundo::nuevo();
    assert_eq!(mundo.entregas(), vec![None], "una fila pendiente");
    let primera = mundo.pasa(0);
    assert!(
        primera.iter().any(|l| l == "retirar: P-9"),
        "lines: {primera:?}"
    );
    assert_eq!(mundo.entregas(), vec![Some(relay_core::fmt_cuando(T0))]);
    // A second pass over the delivered row does nothing.
    let segunda = mundo.pasa(1);
    assert!(
        !segunda.iter().any(|l| l.starts_with("retirar:")),
        "lines: {segunda:?}"
    );
}

/// CAUSAS-Y-DESCARTE: the discard queues the PR close too, and the drainer
/// asks the forge once; a second pass over the delivered row asks nothing.
#[test]
fn discarded_order_queues_its_pr_close_and_it_is_delivered_once() {
    let mundo = Mundo::nuevo();
    let entregas = || -> Vec<Option<String>> {
        let mut stmt = mundo
            .base
            .prepare(
                "SELECT entregado_ts FROM outbox WHERE destinatario = 'cerrar-pr' ORDER BY rowid",
            )
            .expect("query");
        stmt.query_map([], |f| f.get(0))
            .expect("filas")
            .map(|f| f.expect("fila"))
            .collect()
    };
    assert_eq!(entregas(), vec![None], "una fila pendiente");
    let forja = Forja::default();
    entregar_avisos(&mundo.base, &mundo.raiz, T0, &forja).expect("entregar");
    assert_eq!(forja.cierres.get(), 1, "una sola petición de cierre");
    assert_eq!(entregas(), vec![Some(relay_core::fmt_cuando(T0))]);
    entregar_avisos(&mundo.base, &mundo.raiz, T0 + 1, &forja).expect("entregar");
    assert_eq!(forja.cierres.get(), 1, "la fila entregada no se repite");
}
