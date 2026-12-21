//! MOTOR-SIN-PASADA T1: the motor's event wake. A first look only sets
//! the cursor; afterwards only order events past it name tickets, and a
//! full pass (`al_dia`) moves the cursor so no scoped pass repeats it.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine_servicio::novedades::{Alcance, Cursores};
use serde_json::json;
use std::path::Path;

fn casa_con_un_proyecto(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let casa = dir.join("casa");
    let repo = dir.join("repo");
    let gestion = dir.join("gestion");
    std::fs::create_dir_all(&casa).expect("casa");
    std::fs::create_dir_all(&repo).expect("repo");
    std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            repo.display(),
            gestion.display()
        ),
    )
    .expect("registro");
    (casa, gestion)
}

fn evento(gestion: &Path, n: u32, pedido: &str, tipo: &str) {
    let base = relay_log::conectar(&relay_log::ruta_db(&gestion.join("inbox"))).expect("base");
    base.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES (?1, NULL, ?2, '{}', 'test', '2026-12-16T00:00:00Z', ?3)",
        rusqlite::params![pedido, tipo, format!("t#{n}")],
    )
    .expect("inserta");
}

#[test]
fn only_new_order_events_wake_a_scoped_pass() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (casa, gestion) = casa_con_un_proyecto(dir.path());
    evento(&gestion, 1, "VIEJO--PM-a--1", "Lanzado");
    let mut cursores = Cursores::nuevo();
    assert!(
        cursores.novedades(&casa).is_empty(),
        "the first look only sets the cursor: the full pass covered the past"
    );
    evento(&gestion, 2, "X--PM-a--2", "EncoladaMerge");
    evento(&gestion, 3, "Y--PM-a--3", "mensaje.enviado");
    let novedades = cursores.novedades(&casa);
    assert_eq!(novedades.len(), 1, "{novedades:?}");
    assert_eq!(novedades[0].gestion, gestion);
    assert_eq!(
        novedades[0].alcance,
        Alcance(["X".to_string()].into_iter().collect()),
        "mailbox traffic names no ticket"
    );
    assert!(cursores.novedades(&casa).is_empty(), "nothing new: no pass");
    evento(&gestion, 4, "Z--PM-a--4", "Cerrado");
    cursores.al_dia(&casa);
    assert!(
        cursores.novedades(&casa).is_empty(),
        "a full pass covered Z: no scoped pass repeats it"
    );
}

#[test]
fn a_receipt_is_in_scope_by_its_ticket_or_its_id_prefix() {
    let alcance = Alcance(["T".to_string()].into_iter().collect());
    assert!(alcance.incluye("T--PM-a--1", &json!({})));
    assert!(alcance.incluye("otro-id", &json!({"ticket": "T"})));
    assert!(!alcance.incluye("U--PM-a--1", &json!({})));
    assert!(!alcance.incluye("T--PM-a--1", &json!({"ticket": "U"})));
}

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Records the receipt of every effect it is asked to apply.
#[derive(Default)]
struct Anota {
    tickets: Vec<String>,
}

impl relay_engine_motor::reconciliar::Ejecutor for Anota {
    fn aplicar(
        &mut self,
        _efecto: &relay_engine_motor::reconciliar::Efecto,
        datos: &serde_json::Value,
    ) -> Result<(), String> {
        let ticket = datos.get("ticket").and_then(|t| t.as_str()).unwrap_or("");
        self.tickets.push(ticket.to_string());
        Ok(())
    }

    fn proyectar(
        &mut self,
        _id: &str,
        _datos: &serde_json::Value,
        _campos: serde_json::Value,
    ) -> Result<(), String> {
        Ok(())
    }
}

/// Every commit is on main: every delivered receipt closes.
struct TodoEnMain;

impl relay_engine_motor::reconciliar::Vista for TodoEnMain {
    fn sha_on_main(&self, _proyecto: &str, _valor: &str) -> Option<String> {
        Some(SHA.to_string())
    }

    fn pr_cerrada(&self, _datos: &serde_json::Value) -> Option<(u64, String)> {
        None
    }

    fn relevo(&self, _datos: &serde_json::Value, _pr: u64, _head: &str) -> Option<u64> {
        None
    }

    fn merge_en_cola(&self, _datos: &serde_json::Value) -> bool {
        false
    }
}

fn entrega(inbox: &Path, id: &str, ticket: &str) {
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).expect("lanzar");
    let datos = json!({"id": id, "project": "/p", "status": "delivered",
                       "commit": "c".repeat(40), "ticket": ticket, "pm": "PM-x",
                       "pr_head": SHA});
    std::fs::write(dir.join(format!("{id}.delivery")), datos.to_string()).expect("recibo");
}

/// A scoped reconcile pass decides only over the receipts of its tickets;
/// the same pass unscoped decides over all of them.
#[test]
fn a_scoped_reconcile_touches_only_its_tickets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let inbox = dir.path().join("inbox");
    entrega(&inbox, "T1--PM-x--1", "T1");
    entrega(&inbox, "T2--PM-x--2", "T2");
    let alcance = Alcance(["T2".to_string()].into_iter().collect());
    let mut acotado = Anota::default();
    let mut memoria = relay_engine_motor::reconciliar::MemoriaFallos::nuevo();
    relay_engine_motor::reconciliar::pasar_en(
        &inbox,
        &TodoEnMain,
        &mut acotado,
        1_765_000_000.0,
        &mut memoria,
        Some(&alcance),
    );
    assert_eq!(acotado.tickets, vec!["T2".to_string()]);
    let mut completo = Anota::default();
    let mut memoria = relay_engine_motor::reconciliar::MemoriaFallos::nuevo();
    relay_engine_motor::reconciliar::pasar_en(
        &inbox,
        &TodoEnMain,
        &mut completo,
        1_765_000_000.0,
        &mut memoria,
        None,
    );
    let mut todos = completo.tickets.clone();
    todos.sort();
    todos.dedup();
    assert_eq!(todos, vec!["T1".to_string(), "T2".to_string()]);
}
