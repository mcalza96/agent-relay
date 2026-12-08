#![allow(clippy::expect_used)]
//! EVENTOS-T1c (MD-7): the drain runs the red merge verdict's effects.
//!
//! The `agent-relay/gate` status is published once however many passes run,
//! and the technical role resolves through the registry, not a literal box.

use std::cell::RefCell;

use rusqlite::Connection;
use tempfile::TempDir;

use relay_avisos::drenar::{pasar_con, Ejecutor};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha};

const PEDIDO: &str = "P-GATE";
const RAMA: &str = "dev/P-GATE--PM-rust";
const T0: i64 = 1_800_000_000;

struct Falso {
    publicados: RefCell<Vec<(String, String, bool)>>,
}

impl Ejecutor for Falso {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        (rol == "tecnica").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, pedido: &str, head: &str, verde: bool) -> Result<(), String> {
        self.publicados
            .borrow_mut()
            .push((pedido.to_string(), head.to_string(), verde));
        Ok(())
    }
}

fn id() -> PedidoId {
    PedidoId::nuevo(PEDIDO).expect("id")
}
fn actor() -> Actor {
    Actor::nuevo("test").expect("actor")
}
fn en() -> Instante {
    Instante::nuevo("2027-01-15T08:00:00Z").expect("instant")
}
fn sha(c: &str) -> Sha {
    Sha::nuevo(c.repeat(40)).expect("sha")
}

fn cadena() -> Vec<Evento> {
    let intento = IntentoId::nuevo("I-0").expect("id");
    vec![
        Evento::Lanzado {
            pedido: id(),
            intento: intento.clone(),
            base: sha("a"),
            rama: RAMA.into(),
            actor: actor(),
            en: en(),
        },
        Evento::Arrancado {
            pedido: id(),
            intento: intento.clone(),
            sesion: SesionId::nuevo("S-1").expect("id"),
            actor: actor(),
            en: en(),
        },
        Evento::Entregado {
            pedido: id(),
            intento,
            head: sha("b"),
            actor: actor(),
            en: en(),
        },
        Evento::ARevision {
            pedido: id(),
            arbol: ArbolId::nuevo("c".repeat(40)).expect("arbol"),
            actor: actor(),
            en: en(),
        },
        Evento::PrAbierta {
            pedido: id(),
            pr: NumeroPr::nuevo(7).expect("pr"),
            head: sha("b"),
            actor: actor(),
            en: en(),
        },
        Evento::Firmada {
            pedido: id(),
            head: sha("b"),
            actor: actor(),
            en: en(),
        },
        Evento::EncoladaMerge {
            pedido: id(),
            actor: actor(),
            en: en(),
        },
        Evento::GateTerminado {
            pedido: id(),
            head: sha("b"),
            verde: false,
            actor: actor(),
            en: en(),
        },
    ]
}

fn base_con_cadena(raiz: &std::path::Path) -> Connection {
    let mut base = relay_log::esquema::conectar(&relay_log::ruta_db(raiz)).expect("eventos.db");
    let semilla = relay_core::estado::Pedido::nuevo(
        id(),
        relay_core::ids::Ticket::nuevo(PEDIDO).expect("ticket"),
        RAMA.to_string(),
    );
    let tx = base.transaction().expect("tx");
    relay_log::sembrar(&tx, &semilla, en().as_str()).expect("seed");
    tx.commit().expect("commit");
    for (n, evento) in cadena().iter().enumerate() {
        relay_log::registrar(&mut base, evento, &format!("o-{n}"), None)
            .unwrap_or_else(|e| panic!("{}: {e}", evento.nombre()));
    }
    base
}

fn mensajes(raiz: &std::path::Path, buzon: &str) -> usize {
    let texto = std::fs::read_to_string(raiz.join(format!("{buzon}.md"))).unwrap_or_default();
    texto.lines().filter(|l| l.starts_with("| M-")).count()
}

#[test]
fn red_verdict_publishes_its_status_once_and_reaches_the_registry_role() {
    let tmp = TempDir::new().expect("tempdir");
    let raiz = tmp.path().join("inbox");
    std::fs::create_dir_all(&raiz).expect("inbox");
    let base = base_con_cadena(&raiz);
    let falso = Falso {
        publicados: RefCell::new(Vec::new()),
    };
    for paso in 0..3 {
        pasar_con(&base, &raiz, T0 + paso, &falso).expect("pass");
    }
    assert_eq!(
        *falso.publicados.borrow(),
        vec![(PEDIDO.to_string(), "b".repeat(40), false)]
    );
    assert!(
        mensajes(&raiz, "claude") >= 1,
        "the technical role gets the notice"
    );
    assert_eq!(
        mensajes(&raiz, "tecnica"),
        0,
        "never a literal role mailbox"
    );
}

#[test]
fn without_an_executor_the_status_waits_for_the_engine() {
    let tmp = TempDir::new().expect("tempdir");
    let raiz = tmp.path().join("inbox");
    std::fs::create_dir_all(&raiz).expect("inbox");
    let base = base_con_cadena(&raiz);
    let reporte = relay_avisos::drenar::pasar(&base, &raiz, T0).expect("pass");
    assert!(
        reporte.lineas.iter().any(|l| l.contains("sin publicar")),
        "{:?}",
        reporte.lineas
    );
    assert!(!raiz.join(".relay").join("estados_publicados").exists());
}
