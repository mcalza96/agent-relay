#![allow(clippy::expect_used)]
//! Exactly-once drain (RUST-32).
//!
//! Criterion 1: for any event sequence, each (order, event, recipient)
//! yields exactly one message, however many times the pass runs.
//! Criterion 2 (EVENTOS-T1c, MD-7): a red merge verdict publishes its
//! `agent-relay/gate` status once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use proptest::prelude::*;
use rusqlite::Connection;
use tempfile::TempDir;

use relay_avisos::drenar::{pasar, Ejecutor};
use relay_core::evento::{Actor, ApprovalSource, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha};

const T0: i64 = 1_800_000_000;
const PEDIDO: &str = "P-9";
const RAMA: &str = "dev/P-9--PM-rust";
const AVISO_PO: &str = "P-9:PrAbierta->Escalated:po";

fn instante(epoch: i64) -> Instante {
    // `fmt_cuando` prints minutes; the event needs seconds too.
    let f = relay_core::fmt_cuando(epoch);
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

/// One migrated store, built once per process and copied per case.
///
/// `conectar` on a fresh file runs the whole schema migration, and this
/// fixture used to pay it per case: measured on this machine, setup was
/// 23 s of the proptest's ~37 s (its ~710 attempts to accept 64 sequences,
/// most rejected as vacuous), against ~6 s registering events and ~7 s in
/// the drain passes. The copy is already at the current schema version,
/// so each case opens it directly instead of migrating again.
fn plantilla_db() -> &'static [u8] {
    static PLANTILLA: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    PLANTILLA.get_or_init(|| {
        let tmp = TempDir::new().expect("template tempdir");
        let raiz = tmp.path().join("inbox");
        std::fs::create_dir_all(&raiz).expect("template inbox dir");
        let ruta = relay_log::ruta_db(&raiz);
        let base = relay_log::esquema::conectar(&ruta).expect("template eventos.db");
        // Last close checkpoints the WAL into the main file.
        drop(base);
        std::fs::read(&ruta).expect("template db bytes")
    })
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
        if let Some(padre) = ruta.parent() {
            std::fs::create_dir_all(padre).expect("db dir");
        }
        std::fs::write(&ruta, plantilla_db()).expect("copied eventos.db");
        // Durability a throwaway fixture does not need: with the default
        // `synchronous=FULL` every commit of `registrar`/`pasar` fsyncs,
        // and that, not the drain logic, was the seconds. The mailbox
        // files under `raiz` stay real: they are what the drain writes.
        let base = Connection::open(&ruta).expect("eventos.db");
        base.execute_batch(
            "PRAGMA journal_mode=MEMORY;
             PRAGMA foreign_keys=ON;
             PRAGMA synchronous=OFF;
             PRAGMA cache_size=-512;
             PRAGMA mmap_size=0;
             PRAGMA journal_size_limit=4194304;",
        )
        .expect("pragmas");
        base.busy_timeout(relay_log::esquema::ESPERA_ESCRITURA)
            .expect("busy timeout");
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

    /// One table notice for the PO, as `relay_log::registrar` writes an
    /// `Efecto::Avisar` (the review chain itself notifies nobody).
    fn aviso_po(&self) {
        let cuerpo = serde_json::json!({"pedido": PEDIDO, "tipo": "Escalado",
                                        "destinatario": "po"});
        self.base
            .execute(
                "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts)
                 VALUES(?1, 'po', ?2, NULL)",
                rusqlite::params![AVISO_PO, cuerpo.to_string()],
            )
            .expect("outbox row");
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

    /// Sent-message rows (`mensaje.enviado` events). Every key reservation
    /// in `buzon_claves` pairs with exactly one such row; the per-key
    /// count alone cannot see a duplicate send, because the reservation
    /// table's primary key already forbids a second row per key.
    fn enviados(&self) -> usize {
        self.base
            .query_row(
                "SELECT COUNT(*) FROM eventos WHERE tipo = 'mensaje.enviado'",
                [],
                |f| f.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize
    }

    /// Escalation + notice rows per mailbox, counted in the single outbox.
    fn mensajes_por_clave(&self) -> HashMap<String, usize> {
        let mut mapa = HashMap::new();
        let mut stmt = self
            .base
            .prepare("SELECT clave FROM buzon_claves")
            .expect("claves");
        let filas = stmt.query_map([], |f| f.get::<_, String>(0)).expect("rows");
        for clave in filas.flatten() {
            *mapa.entry(clave).or_insert(0) += 1;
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
/// recipient), however many times the pass runs.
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
    mundo.aviso_po();
    let antes = mundo.pasa(T0);
    // AVISOS-RESULTADO-A-EVENTO: the chain itself notifies nobody; only
    // the escalation notice is delivered.
    assert_eq!(antes.entregados, 1, "po only, got {antes:?}");
    assert_eq!(antes.escalados, 0, "nothing due yet, got {antes:?}");
    let durante = mundo.pasa(T0 + 30 * 60);
    assert_eq!(
        durante.entregados, 0,
        "resend delivers nothing, got {durante:?}"
    );
    assert_eq!(
        durante.escalados, 0,
        "nothing escalates again, got {durante:?}"
    );
    assert_eq!(durante.omitidas, 0, "nothing skipped, got {durante:?}");
    let despues = mundo.pasa(T0 + 30 * 60 + 1);
    assert_eq!(despues.entregados, 0);
    assert_eq!(
        despues.escalados, 0,
        "escalation does not repeat, got {despues:?}"
    );
    for (clave, n) in mundo.mensajes_por_clave() {
        assert_eq!(n, 1, "clave {clave} delivered {n} times");
    }
    assert_eq!(leidas(&mundo.raiz, "PM-rust"), 0);
    assert_eq!(leidas(&mundo.raiz, "PO"), 1);
    insta::assert_snapshot!(durante.lineas.join("\n"), @"
avisos: 0 entregados, 0 escalados, 0 omitidos
");
}

/// A mailbox whose destination moves between passes (the registry changed):
/// the same event key now resolves to another recipient.
struct Buzon<'a>(&'a RefCell<String>);

impl Ejecutor for Buzon<'_> {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        (rol == "po").then(|| self.0.borrow().clone())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

fn pendientes(base: &Connection) -> Vec<(String, String)> {
    let mut stmt = base
        .prepare("SELECT clave, destinatario FROM outbox WHERE entregado_ts IS NULL")
        .expect("query");
    stmt.query_map([], |f| Ok((f.get(0)?, f.get(1)?)))
        .expect("rows")
        .flatten()
        .collect()
}

/// AVISOS-BUZON-ENTREGADO: a notice to a mailbox is stamped delivered when it
/// is sent, so moving that role's mailbox does not resend the history to the
/// new one.
#[test]
fn mover_el_buzon_de_un_rol_no_reenvia_lo_entregado() {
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
    mundo.aviso_po();
    let po = RefCell::new("PO".to_string());
    let motor = Buzon(&po);
    let pasa = |motor: &dyn Ejecutor| {
        pasar(&mundo.base, &mundo.raiz, T0, motor, &|_: &str| false).expect("pass")
    };
    pasa(&motor);
    assert_eq!(leidas(&mundo.raiz, "PO"), 1, "the po notice lands in PO");
    *po.borrow_mut() = "PO-nuevo".to_string();
    pasa(&motor);
    assert_eq!(
        leidas(&mundo.raiz, "PO-nuevo"),
        0,
        "a delivered notice is not resent to the new mailbox; pending: {:?}",
        pendientes(&mundo.base)
    );
    assert_eq!(
        pendientes(&mundo.base),
        Vec::new(),
        "nothing is left pending"
    );
}

/// AVISOS-BUZON-ENTREGADO: a notice that failed to send stays unmarked, so
/// the next pass retries it.
#[test]
fn un_aviso_que_falla_sigue_pendiente_y_se_reintenta() {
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
    mundo.aviso_po();
    let po = RefCell::new("PO/invalido".to_string());
    let motor = Buzon(&po);
    pasar(&mundo.base, &mundo.raiz, T0, &motor, &|_: &str| false)
        .expect_err("an invalid mailbox fails the pass");
    assert_eq!(
        pendientes(&mundo.base),
        vec![(AVISO_PO.to_string(), "po".to_string())],
        "the failed notice stays pending"
    );
    *po.borrow_mut() = "PO".to_string();
    pasar(&mundo.base, &mundo.raiz, T0 + 1, &motor, &|_: &str| false).expect("retry");
    assert_eq!(leidas(&mundo.raiz, "PO"), 1, "the retry lands");
    assert_eq!(pendientes(&mundo.base), Vec::new(), "now delivered");
}

proptest! {
    // 16 accepted cases (was 64): most random sequences emit nothing and
    // are rejected below, so each accepted case costs several full
    // attempts (fixture + registrations + three passes). The fixture now
    // shares one migrated store and writes without fsync, and vacuous
    // sequences are rejected before any pass; the passes that remain are
    // dominated by product sweeps outside this criterion (mailbox bounce,
    // commitments, finished devs), which this ticket describes but does
    // not change. Reducing the accepted cases was the last lever left,
    // and 32 still measured over the 5 s target on the dev machine.
    #![proptest_config(ProptestConfig { cases: 16, ..ProptestConfig::default() })]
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
        // Vacuous sequences (nothing ever emitted) prove nothing. Reject
        // before the passes: on a fresh store no pass can create the
        // first notice from an empty outbox (`registrar` never opens a
        // commitment, and there are no mailboxes, board rows or launch
        // records for the other sweeps to act on).
        prop_assume!(mundo.filas_outbox() > 0);
        mundo.pasa(T0);
        mundo.pasa(T0 + 3600);
        mundo.pasa(T0 + 7200);
        let por_clave = mundo.mensajes_por_clave();
        for (clave, n) in &por_clave {
            prop_assert!(*n == 1, "clave {} delivered {} times", clave, n);
        }
        // One sent-message row per reserved key (see `enviados`).
        let reservadas: usize = por_clave.values().sum();
        prop_assert!(
            mundo.enviados() == reservadas,
            "sent {} messages for {} reserved keys",
            mundo.enviados(),
            reservadas
        );
    }
}

fn evento_approved(source: ApprovalSource) -> Evento {
    Evento::Approved {
        pedido: PedidoId::nuevo(PEDIDO).expect("id"),
        head: Sha::nuevo("d".repeat(40)).expect("sha"),
        source,
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(T0),
        harness: None,
        sesion: None,
        nota: None,
        sin_revisores: None,
    }
}

fn evento_encolada_merge() -> Evento {
    Evento::EncoladaMerge {
        pedido: PedidoId::nuevo(PEDIDO).expect("id"),
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(T0),
    }
}

fn evento_mergeada() -> Evento {
    Evento::Mergeada {
        pedido: PedidoId::nuevo(PEDIDO).expect("id"),
        actor: Actor::nuevo("test").expect("actor"),
        en: instante(T0),
        nota: None,
    }
}

/// VIGIA-SUPERVISOR (a): a PR outside the protected zone that reaches
/// `Approved { Reviewers }` and merges writes nothing to the supervisor's
/// mailbox. The normal path is an event, not a notice.
#[test]
fn un_pr_fuera_de_zona_aprobado_por_revisores_y_mergeado_no_escribe_al_po() {
    let mut mundo = Mundo::nuevo();
    for evento in [
        evento_lanzado(0),
        evento_arrancado(),
        evento_entregado(),
        evento_revision(),
        evento_pr(&"d".repeat(40)),
        evento_approved(ApprovalSource::Reviewers),
        evento_encolada_merge(),
        evento_mergeada(),
    ] {
        assert!(mundo.registra(&evento), "{}", evento.nombre());
    }
    mundo.pasa(T0);
    mundo.pasa(T0 + 30 * 60);
    assert_eq!(
        leidas(&mundo.raiz, "PO"),
        0,
        "the supervisor hears nothing on the normal path"
    );
}

struct Publica(RefCell<Vec<(String, String, bool)>>);

impl Ejecutor for Publica {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        // Like the real roles resolver, `po` always resolves.
        match rol {
            "po" => Some("PO".to_string()),
            "tecnica" => Some("claude".to_string()),
            _ => None,
        }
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
/// since `T0`.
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
            harness: None,
            sesion: None,
            nota: None,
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

/// The red verdict's status publishes once however many passes run; the
/// red is a result, not a table notice (AVISOS-RESULTADO-A-EVENTO).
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
    assert_eq!(
        leidas(&mundo.raiz, "claude"),
        0,
        "a red verdict sends no table notice"
    );
    assert_eq!(
        leidas(&mundo.raiz, "tecnica"),
        0,
        "never a literal role mailbox"
    );
}
