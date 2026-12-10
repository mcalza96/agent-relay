#![allow(clippy::expect_used)]
//! Exactly-once drain and escalate-once obligations (RUST-32).
//!
//! Criterion 1: for any event sequence, each (order, event, recipient)
//! yields exactly one message. Criterion 2: a due obligation escalates once
//! even when `pasar` runs N times. Criterion 3 (EVENTOS-T1c, MD-7): a red
//! merge verdict publishes its `agent-relay/gate` status once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use proptest::prelude::*;
use rusqlite::Connection;
use tempfile::TempDir;

use relay_avisos::drenar::{pasar, Ejecutor};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha};

const T0: i64 = 1_800_000_000;
const PEDIDO: &str = "P-9";
const RAMA: &str = "dev/P-9--PM-rust";

fn instante(epoch: i64) -> Instante {
    // `fmt_cuando` prints minutes; the event needs seconds too.
    let f = relay_avisos::fmt_cuando(epoch);
    let iso = f.replace(" +0000", ":00Z").replacen(' ', "T", 1);
    Instante::nuevo(iso).expect("fixed test instant")
}

fn evento_lanzado(n: u64) -> Evento {
    Evento::Lanzado {
        pedido: PedidoId::nuevo(PEDIDO).expect("id"),
        intento: IntentoId::nuevo(format!("I-{n}")).expect("id"),
        base: Sha::nuevo("a".repeat(40)).expect("sha"),
        rama: RAMA.to_string(),
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(T0),
    }
}

fn evento_arrancado() -> Evento {
    Evento::Arrancado {
        pedido: PedidoId::nuevo(PEDIDO).expect("id"),
        intento: IntentoId::nuevo("I-0").expect("id"),
        sesion: SesionId::nuevo("S-1").expect("id"),
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(T0),
    }
}

fn evento_entregado() -> Evento {
    Evento::Entregado {
        pedido: PedidoId::nuevo(PEDIDO).expect("id"),
        intento: IntentoId::nuevo("I-0").expect("id"),
        head: Sha::nuevo("b".repeat(40)).expect("sha"),
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(T0),
    }
}

fn evento_revision() -> Evento {
    Evento::ARevision {
        pedido: PedidoId::nuevo(PEDIDO).expect("id"),
        arbol: ArbolId::nuevo("c".repeat(40)).expect("sha"),
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(T0),
    }
}

fn evento_pr(head: &str) -> Evento {
    Evento::PrAbierta {
        pedido: PedidoId::nuevo(PEDIDO).expect("id"),
        pr: NumeroPr::nuevo(7).expect("pr"),
        head: Sha::nuevo(head).expect("sha"),
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(T0),
    }
}

struct Mundo {
    _tmp: TempDir,
    raiz: PathBuf,
    base: Connection,
    origen: u64,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = TempDir::new().expect("tempdir");
        let raiz = tmp.path().join("inbox");
        std::fs::create_dir_all(&raiz).expect("inbox dir");
        let ruta = relay_log::ruta_db(&raiz);
        let base = relay_log::esquema::conectar(&ruta).expect("eventos.db");
        Self {
            _tmp: tmp,
            raiz,
            base,
            origen: 0,
        }
    }

    fn registra(&mut self, evento: &Evento) -> bool {
        self.origen += 1;
        // Genesis: the first `Lanzado` needs a seed projection (same as
        // `relay request transition`).
        if matches!(evento, Evento::Lanzado { .. }) {
            let id = evento.pedido().clone();
            if relay_log::leer(&self.base, &id).unwrap_or(None).is_none() {
                let rama = match evento {
                    Evento::Lanzado { rama, .. } => rama.clone(),
                    _ => String::new(),
                };
                let semilla = relay_core::estado::Pedido::nuevo(
                    id,
                    relay_core::ids::Ticket::nuevo(PEDIDO).expect("ticket"),
                    rama,
                );
                let tx = self.base.transaction().expect("tx");
                let at = instante(T0);
                relay_log::sembrar(&tx, &semilla, at.as_str()).expect("sembrar");
                tx.commit().expect("commit");
            }
        }
        relay_log::registrar(
            &mut self.base,
            evento,
            &format!("origen-{}", self.origen),
            None,
        )
        .is_ok()
    }

    fn filas_outbox(&self) -> usize {
        self.base
            .query_row("SELECT COUNT(*) FROM outbox", [], |f| f.get::<_, i64>(0))
            .unwrap_or(0) as usize
    }

    fn pasa(&mut self, ahora: i64) -> relay_avisos::Reporte {
        pasar(
            &self.base,
            &self.raiz,
            ahora,
            &Publica(RefCell::default()),
            &|_: &str| false,
        )
        .expect("pasar")
    }

    /// Escalation + notice rows per mailbox, counted in the notify outboxes.
    fn mensajes_por_clave(&self) -> HashMap<String, usize> {
        let mut mapa = HashMap::new();
        let Ok(buzones) = std::fs::read_dir(self.raiz.join(".relay")) else {
            return mapa;
        };
        for entrada in buzones.flatten() {
            let nombre = entrada.file_name().to_string_lossy().into_owned();
            if !nombre.ends_with(".avisos.db") {
                continue;
            }
            let Ok(db) = Connection::open(entrada.path()) else {
                continue;
            };
            let Ok(mut stmt) = db.prepare("SELECT event FROM outbox") else {
                continue;
            };
            let Ok(filas) = stmt.query_map([], |f| f.get::<_, String>(0)) else {
                continue;
            };
            for clave in filas.flatten() {
                *mapa.entry(clave).or_insert(0) += 1;
            }
        }
        mapa
    }
}

fn leidas(raiz: &Path, buzon: &str) -> usize {
    let ruta = raiz.join(format!("{buzon}.md"));
    let texto = std::fs::read_to_string(ruta).unwrap_or_default();
    texto.lines().filter(|l| l.starts_with("| M-")).count()
}

/// A full review chain drains to exactly one message per (order, event,
/// recipient); the review obligation lapses once the PR opens.
#[test]
fn cadena_revision_entrega_un_mensaje_por_clave() {
    let mut mundo = Mundo::nuevo();
    for evento in [
        evento_lanzado(0),
        evento_arrancado(),
        evento_entregado(),
        evento_revision(),
        evento_pr(&"d".repeat(40)),
    ] {
        mundo.registra(&evento);
    }
    let antes = mundo.pasa(T0);
    assert_eq!(antes.entregados, 2, "pm + po, got {antes:?}");
    assert_eq!(antes.escalados, 0, "nothing due yet, got {antes:?}");
    let durante = mundo.pasa(T0 + 30 * 60);
    assert_eq!(
        durante.entregados, 0,
        "resend delivers nothing, got {durante:?}"
    );
    // The review obligation lapsed (the order left EnRevision); the signature
    // obligation is due and escalates exactly once.
    assert_eq!(durante.escalados, 1, "only po/firma, got {durante:?}");
    assert_eq!(durante.omitidas, 1, "pm/revision lapsed, got {durante:?}");
    let despues = mundo.pasa(T0 + 30 * 60 + 1);
    assert_eq!(despues.entregados, 0);
    assert_eq!(
        despues.escalados, 0,
        "escalation does not repeat, got {despues:?}"
    );
    for (clave, n) in mundo.mensajes_por_clave() {
        assert_eq!(n, 1, "clave {clave} delivered {n} times");
    }
    assert_eq!(leidas(&mundo.raiz, "PM-rust"), 1);
    assert_eq!(leidas(&mundo.raiz, "PO"), 2);
    insta::assert_snapshot!(durante.lineas.join("\n"), @"
PO: M-3
avisos: 0 entregados, 1 escalados, 1 omitidos
");
}

/// A due obligation escalates once even when the pass runs N times.
#[test]
fn obligacion_vencida_escala_una_vez() {
    let mut mundo = Mundo::nuevo();
    for evento in [
        evento_lanzado(0),
        evento_arrancado(),
        evento_entregado(),
        evento_revision(),
    ] {
        mundo.registra(&evento);
    }
    let pronto = mundo.pasa(T0 + 30 * 60 - 1);
    assert_eq!(pronto.escalados, 0, "not due yet, got {pronto:?}");
    let justo = mundo.pasa(T0 + 30 * 60);
    assert_eq!(justo.escalados, 1, "due now, got {justo:?}");
    for _ in 0..5 {
        let otra = mundo.pasa(T0 + 30 * 60 + 100);
        assert_eq!(otra.escalados, 0, "no repeat, got {otra:?}");
    }
    for (clave, n) in mundo.mensajes_por_clave() {
        assert_eq!(n, 1, "clave {clave} delivered {n} times");
    }
    assert_eq!(leidas(&mundo.raiz, "PM-rust"), 2);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]
    /// Any event sequence: each (order, event, recipient) yields exactly one
    /// message, however many times the pass runs.
    #[test]
    fn cualquier_secuencia_un_mensaje_por_clave(
        pasos in prop::collection::vec(0..7u8, 1..20),
    ) {
        let mut mundo = Mundo::nuevo();
        mundo.registra(&evento_lanzado(0));
        let cabezas = ["d".repeat(40), "e".repeat(40)];
        for (i, paso) in pasos.iter().enumerate() {
            let evento = match paso % 7 {
                0 => evento_arrancado(),
                1 => evento_entregado(),
                2 => evento_revision(),
                3 => evento_pr(&cabezas[i % 2]),
                4 => Evento::EncoladaMerge {
                    pedido: PedidoId::nuevo(PEDIDO).expect("id"),
                    actor: Actor::nuevo("test").expect("actor"),
                    en: instante(T0),
                },
                5 => evento_pr(&cabezas[(i + 1) % 2]),
                _ => evento_lanzado(i as u64 + 1),
            };
            mundo.registra(&evento);
        }
        mundo.pasa(T0);
        mundo.pasa(T0 + 3600);
        mundo.pasa(T0 + 7200);
        // Vacuous sequences (nothing ever emitted) prove nothing.
        prop_assume!(mundo.filas_outbox() > 0);
        for (clave, n) in mundo.mensajes_por_clave() {
            prop_assert!(n == 1, "clave {} delivered {} times", clave, n);
        }
    }
}

struct Publica(RefCell<Vec<(String, String, bool)>>);

impl Ejecutor for Publica {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        (rol == "tecnica").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, pedido: &str, head: &str, verde: bool) -> Result<(), String> {
        let fila = (pedido.to_string(), head.to_string(), verde);
        self.0.borrow_mut().push(fila);
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

/// Launch → PR → signed → queued → red merge verdict: the PR is `Devuelto`
/// with the PM's `arreglar_pr` obligation open since `T0`.
fn cadena_roja(mundo: &mut Mundo) {
    let (id, actor, en) = (
        PedidoId::nuevo(PEDIDO).expect("id"),
        Actor::nuevo("test").expect("actor"),
        instante(T0),
    );
    let head = Sha::nuevo("b".repeat(40)).expect("sha");
    let (pedido, a, e, h) = (id.clone(), actor.clone(), en.clone(), head.clone());
    for evento in [
        evento_lanzado(0),
        evento_arrancado(),
        evento_entregado(),
        evento_revision(),
        evento_pr(&"b".repeat(40)),
        Evento::Firmada {
            pedido,
            head: h,
            actor: a,
            en: e,
        },
        Evento::EncoladaMerge {
            pedido: id.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::GateTerminado {
            pedido: id,
            head,
            verde: false,
            actor,
            en,
        },
    ] {
        assert!(mundo.registra(&evento), "{}", evento.nombre());
    }
}

/// A returned PR reminds its PM at the deadline and reaches the technical
/// role (by registry) one term later, each once however many passes run.
#[test]
fn a_returned_pr_reminds_the_pm_then_escalates_to_tecnica_once() {
    let mut mundo = Mundo::nuevo();
    cadena_roja(&mut mundo);
    let tecnica = |m: &Mundo| {
        m.mensajes_por_clave()
            .keys()
            .filter(|k| k.starts_with("obligacion:") && k.ends_with(":tecnica"))
            .count()
    };
    mundo.pasa(T0 + 30 * 60);
    assert_eq!(tecnica(&mundo), 0, "first term: only the PM");
    assert!(leidas(&mundo.raiz, "PM-rust") >= 1);
    mundo.pasa(T0 + 60 * 60 - 1);
    assert_eq!(tecnica(&mundo), 0);
    for _ in 0..3 {
        mundo.pasa(T0 + 60 * 60);
    }
    assert_eq!(tecnica(&mundo), 1, "second term: technical role, once");
    for (clave, n) in mundo.mensajes_por_clave() {
        assert_eq!(n, 1, "clave {clave} delivered {n} times");
    }
}

/// The red verdict's status publishes once however many passes run; the
/// technical role resolves through the registry.
#[test]
fn red_merge_verdict_publishes_its_status_once() {
    let mut mundo = Mundo::nuevo();
    cadena_roja(&mut mundo);
    let motor = Publica(RefCell::new(Vec::new()));
    for paso in 0..3 {
        pasar(&mundo.base, &mundo.raiz, T0 + paso, &motor, &|_: &str| {
            false
        })
        .expect("pass");
    }
    assert_eq!(
        *motor.0.borrow(),
        vec![(PEDIDO.to_string(), "b".repeat(40), false)]
    );
    assert!(
        leidas(&mundo.raiz, "claude") >= 1,
        "the technical role gets the notice"
    );
    assert_eq!(
        leidas(&mundo.raiz, "tecnica"),
        0,
        "never a literal role mailbox"
    );
}
