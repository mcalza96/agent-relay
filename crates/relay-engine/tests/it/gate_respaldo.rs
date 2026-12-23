//! GATE-PASO backstop: every motor pass re-wakes the gate drainer of each
//! gestion with queued rows, so a dead, hung or slow child never stalls the
//! queue with no bound. An empty queue wakes nothing and spawns no process.
//!
//! Criteria:
//! - a gestion with an `encolado` row wakes the drainer on the pass;
//! - a gestion with no queue (or no `encolado` row) spawns no process;
//! - the wake is the same detached `gate_cola paso <gestion>` the enqueue
//!   path uses: the pass never waits for the child.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::Map;

use relay_engine_motor::motor_real::PasoMotor;
use relay_engine_motor::reconciliar::{Paso, SalidaPaso};
use relay_engine_servicio::child_runner::ChildRunner;
use relay_gate::cola::Nuevo;
use relay_gate::cola_io;

fn nuevo(ticket: &str) -> Nuevo {
    Nuevo {
        proyecto: "/p/app".to_string(),
        nombre: "app".to_string(),
        sha: Some("aaa".to_string()),
        tipo: "entrega".to_string(),
        head: None,
        pr: None,
        ticket: Some(ticket.to_string()),
        clase: Some("mejora".to_string()),
        quien: Some("PM-x".to_string()),
        etapa: Some("entrega".to_string()),
        extra: Map::new(),
        ahora_ts: 1_700_000_000.0,
        ahora_iso: "2024-01-01T00:00:00+00:00".to_string(),
    }
}

/// The backstop wakes a gestion that holds a queued row.
#[test]
fn backstop_wakes_a_gestion_with_queued_rows() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("T-1"), "t").unwrap();
    let llamadas = Cell::new(0);
    relay_engine_entrega::gate_respaldo::pasar_con(dir.path(), &|_| {
        llamadas.set(llamadas.get() + 1);
    });
    assert_eq!(llamadas.get(), 1, "one wake per pass with queued rows");
}

/// The backstop spawns nothing for an empty queue.
#[test]
fn backstop_ignores_an_empty_queue() {
    let dir = tempfile::tempdir().unwrap();
    let llamadas = Cell::new(0);
    relay_engine_entrega::gate_respaldo::pasar_con(dir.path(), &|_| {
        llamadas.set(llamadas.get() + 1);
    });
    assert_eq!(llamadas.get(), 0, "no wake without queued rows");
}

/// Running rows with a live owner do not wake: their finish already wakes the drainer.
#[test]
fn backstop_ignores_a_queue_without_queued_rows() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("T-1"), "t").unwrap();
    let mut filas = cola_io::leer(dir.path()).unwrap();
    filas[0].estado = "corriendo".to_string();
    filas[0]
        .resto
        .insert("dueno".into(), std::process::id().into());
    cola_io::escribir(dir.path(), &filas).unwrap();
    let llamadas = Cell::new(0);
    relay_engine_entrega::gate_respaldo::pasar_con(dir.path(), &|_| {
        llamadas.set(llamadas.get() + 1);
    });
    assert_eq!(llamadas.get(), 0, "no wake without queued rows");
}

/// A running row whose owner died is stuck until a step rescues it, and
/// nothing else wakes one: mcview G-428 sat alone in its queue 20 minutes.
#[test]
fn backstop_wakes_for_a_running_row_with_a_dead_owner() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("T-1"), "t").unwrap();
    let mut filas = cola_io::leer(dir.path()).unwrap();
    filas[0].estado = "corriendo".to_string();
    filas[0].resto.insert("dueno".into(), i32::MAX.into());
    cola_io::escribir(dir.path(), &filas).unwrap();
    let llamadas = Cell::new(0);
    relay_engine_entrega::gate_respaldo::pasar_con(dir.path(), &|_| {
        llamadas.set(llamadas.get() + 1);
    });
    assert_eq!(llamadas.get(), 1, "the orphan row wakes the drainer");
}

/// An approval nobody woke the drainer for (the reviewers' round records
/// only the fact) wakes it once per pass until the enqueue sweep reads it:
/// PR #2330 sat approved and unqueued on 2026-12-22.
#[test]
fn backstop_wakes_for_an_approval_the_sweep_has_not_read() {
    use relay_core::evento::{Actor, ApprovalSource, Evento, Instante};
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    let sha = "a".repeat(40);
    crate::recibo_tipado::escribir(
        &inbox,
        &serde_json::json!({"id": "T-1", "ticket": "T", "branch": "dev/T", "base": sha,
            "intento": "I-1", "session": "ses-1", "status": "delivered",
            "commit": sha, "por": "dev-x", "pr": 7, "pr_head": sha, "project": "/p/app"}),
    );
    let wakes = || {
        let n = Cell::new(0);
        relay_engine_entrega::gate_respaldo::pasar_con(dir.path(), &|_| n.set(n.get() + 1));
        n.get()
    };
    assert_eq!(wakes(), 0, "an open PR without approval wakes nothing");

    let mut base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    relay_log::registrar(
        &mut base,
        &Evento::Approved {
            pedido: relay_core::ids::PedidoId::nuevo("T-1").unwrap(),
            head: relay_core::ids::Sha::nuevo(sha.as_str()).unwrap(),
            source: ApprovalSource::Reviewers,
            actor: Actor::nuevo("revisor").unwrap(),
            en: Instante::nuevo("2026-12-22T05:42:17Z").unwrap(),
            harness: None,
            sesion: None,
            nota: None,
            sin_revisores: None,
        },
        relay_log::Origen::numerado("test"),
        None,
    )
    .unwrap();
    assert_eq!(wakes(), 1, "the unread approval wakes the drainer");

    let leido = relay_log::consultas::ultimo_id_evento(&base).unwrap();
    let cursor = relay_engine_base::consumidor::ruta(&inbox, "encolar", "cursor");
    std::fs::create_dir_all(cursor.parent().unwrap()).unwrap();
    std::fs::write(&cursor, leido.to_string()).unwrap();
    assert_eq!(wakes(), 0, "a read approval does not wake again");
}

/// Child runner that never runs: the pass under test launches nothing.
struct RunnerOk;

impl ChildRunner for RunnerOk {
    fn run_pass(
        &mut self,
        _argv: &[String],
        _timeout_secs: u64,
    ) -> Result<relay_engine_servicio::child_runner::ChildOutcome, String> {
        Ok(relay_engine_servicio::child_runner::ChildOutcome {
            code: 0,
            output: String::new(),
            timed_out: false,
        })
    }
}

const AHORA: f64 = 1_765_000_000.0;

/// Scratch motor world: a repo with the motor on, its gestion and inbox.
struct Mundo {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    gestion: PathBuf,
    inbox: PathBuf,
    relay: PathBuf,
    marcador: PathBuf,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = relay_core::fs::canonical(tmp.path()).unwrap();
        let repo = base.join("repo");
        let gestion = base.join("gestion");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
        std::fs::write(
            repo.join(".agent-relay").join("proyecto.toml"),
            "motor = true\n",
        )
        .unwrap();
        // Fake `relay`: records its argv, so the test sees the wake
        // without running a real gate child. An extensionless shebang
        // script is not spawnable on Windows: the double goes through
        // testkit (`write_double`: `.cmd` there).
        let relay = relay_core::testkit::bin::write_double(
            &base,
            "relay-falso",
            "#!/bin/sh\necho \"$@\" >> \"$0.marker\"\n",
            "@echo off\r\necho %*>>\"%~f0.marker\"\r\n",
        );
        let marcador = PathBuf::from(format!("{}.marker", relay.display()));
        Mundo {
            _tmp: tmp,
            repo,
            gestion,
            inbox,
            relay,
            marcador,
        }
    }

    fn pasar(&self) -> SalidaPaso {
        let mut runner = RunnerOk;
        let mut paso = PasoMotor {
            runner: &mut runner,
            relay: self.relay.clone(),
            listadas: None,
        };
        paso.pasar(
            &self.inbox,
            &self.repo.to_string_lossy(),
            AHORA,
            "2026-12-10T00:00:00Z",
        )
    }

    fn espero_marcador(&self) -> String {
        let tope = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(texto) = std::fs::read_to_string(&self.marcador) {
                if !texto.is_empty() {
                    return texto;
                }
            }
            assert!(Instant::now() < tope, "the pass never woke the drainer");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// A queue with enqueued rows and no wakeup starts on the next motor pass:
/// the pass runs the same detached `gate_cola paso <gestion>`.
#[test]
fn motor_pass_starts_a_queued_row_with_no_wakeup() {
    let mundo = Mundo::nuevo();
    cola_io::enqueue(&mundo.gestion, nuevo("T-1"), "t").unwrap();
    mundo.pasar();
    let texto = mundo.espero_marcador();
    assert!(
        texto.contains(&format!("gate_cola paso {}", mundo.gestion.display())),
        "the pass wakes the drainer of the gestion: {texto:?}"
    );
}

/// An empty queue spawns no process on the motor pass.
#[test]
fn motor_pass_spawns_no_process_for_an_empty_queue() {
    let mundo = Mundo::nuevo();
    mundo.pasar();
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        !mundo.marcador.is_file(),
        "no wake means no child on an empty queue"
    );
    assert!(
        !mundo
            .gestion
            .join(".sesiones")
            .join("gate-paso.log")
            .is_file(),
        "no wake attempt is even logged on an empty queue"
    );
}

/// Queues one launch request (a `.json` row) in `inbox`.
fn encolar_lanzamiento(inbox: &std::path::Path, repo: &std::path::Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).unwrap();
    let datos = serde_json::json!({
        "id": "synth-1--20261221000000-1", "ticket": "synth-1",
        "status": "pending", "retry": false,
        "project": repo.to_string_lossy(),
    });
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.json', '2026-12-21T00:00:10Z')",
        rusqlite::params!["synth-1--20261221000000-1", datos.to_string()],
    )
    .unwrap();
    drop(base);
}

fn tick_log(inbox: &std::path::Path) -> String {
    std::fs::read_to_string(
        inbox
            .join(".lanzar")
            .join(relay_engine_base::lanzador::tick::TICK_LOG),
    )
    .unwrap_or_default()
}

/// With the motor off and a request queued, the pass launches nothing
/// and the motivo lands in tick.log once per episode; a second pass
/// with the same queue adds no line.
#[test]
fn motor_off_pass_logs_the_motivo_once_per_episode() {
    let mundo = Mundo::nuevo();
    std::fs::write(
        mundo.repo.join(".agent-relay/proyecto.toml"),
        "gate = \"true\"\n",
    )
    .unwrap();
    encolar_lanzamiento(&mundo.inbox, &mundo.repo);
    let salida = mundo.pasar();
    assert!(salida.lineas.is_empty(), "the motor off launches nothing");
    mundo.pasar();
    let texto = tick_log(&mundo.inbox);
    let lineas: Vec<&str> = texto
        .lines()
        .filter(|l| l.contains("motor apagado"))
        .collect();
    assert_eq!(lineas.len(), 1, "one motivo line per episode: {texto}");
    assert!(lineas[0].contains("motor = true"), "{texto}");
    assert!(
        lineas[0].contains(
            &mundo
                .repo
                .join(".agent-relay/proyecto.toml")
                .display()
                .to_string()
        ),
        "{texto}"
    );
}

/// With the motor off and an empty queue, the pass writes nothing.
#[test]
fn motor_off_pass_with_an_empty_queue_logs_nothing() {
    let mundo = Mundo::nuevo();
    std::fs::write(
        mundo.repo.join(".agent-relay/proyecto.toml"),
        "gate = \"true\"\n",
    )
    .unwrap();
    mundo.pasar();
    let texto = tick_log(&mundo.inbox);
    assert!(
        !texto.contains("motor apagado"),
        "an empty queue writes no motivo: {texto}"
    );
}

/// An old receipt that still carries `espera_autorizacion` reads without
/// error: the real pass runs every rule over it and leaves the key alone.
#[test]
fn motor_pass_reads_an_old_receipt_with_espera_autorizacion() {
    let mundo = Mundo::nuevo();
    let sha = "a".repeat(40);
    crate::recibo_tipado::escribir(
        &mundo.inbox,
        &serde_json::json!({"id": "T-1", "ticket": "T", "pm": "PM-x", "branch": "dev/T-1",
            "base": sha, "intento": "I-1", "session": "ses-1", "status": "blocked",
            "commit": sha, "espera_autorizacion": "candados-ok",
            "project": mundo.repo.to_string_lossy()}),
    );
    let salida = mundo.pasar();
    assert_eq!(salida.fallos, Vec::<String>::new());
    let reglas: Vec<&str> = salida.ms_regla.keys().map(String::as_str).collect();
    assert_eq!(
        reglas,
        [
            "cierre-entrega",
            "gate_respaldo",
            "lanzar",
            "pr_quieta",
            "registrar",
            "resume",
            "stuck"
        ]
    );
    let recibo = relay_log::receipt_at(&mundo.inbox, "T-1").unwrap();
    assert_eq!(recibo["status"], "blocked");
    assert_eq!(recibo["espera_autorizacion"], "candados-ok");
}
