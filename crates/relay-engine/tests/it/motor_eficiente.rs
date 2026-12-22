//! MOTOR-EFICIENTE: the motor stops retrying dead effects, reaps its
//! children and logs one metrics line per pass.
//!
//! Criteria: unique origins per transition, no close without SHA, failure
//! memory, reaped children (unit test in `relay_core::proceso`) and tick
//! counters.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::testkit::repo::Repo;
use relay_engine_motor::daemon::{tick, Avisar, ReporteTick, Tick};
use relay_engine_motor::reconciliar::{
    decidir, pasar_con_memoria, Efecto, Ejecutor, EjecutorReal, MemoriaFallos, Paso, PasoReal,
    SalidaPaso, Vista,
};
use relay_engine_servicio::legacy_pass::{ChildOutcome, ChildRunner};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const AHORA: f64 = 1_765_000_000.0;

/// Child runner that never runs: receipt projections do not need it.
struct RunnerOk;

impl ChildRunner for RunnerOk {
    fn run_pass(&mut self, _argv: &[String], _timeout_secs: u64) -> Result<ChildOutcome, String> {
        Ok(ChildOutcome {
            code: 0,
            output: String::new(),
            timed_out: false,
        })
    }
}

/// Scratch inbox; when `MOTOR_FIXTURE_DIR` is set the inbox lives there so
/// the report can query its database with `sqlite3` after the run.
struct Banco {
    _tmp: tempfile::TempDir,
    inbox: PathBuf,
}

fn banco(nombre: &str) -> Banco {
    let tmp = tempfile::tempdir().unwrap();
    let raiz =
        std::env::var("MOTOR_FIXTURE_DIR").map_or_else(|_| tmp.path().to_path_buf(), PathBuf::from);
    let inbox = raiz.join(nombre).join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    Banco { _tmp: tmp, inbox }
}

fn proyectar_en(
    inbox: &Path,
    runner: &mut RunnerOk,
    id: &str,
    datos: &Value,
    campos: Value,
) -> Result<(), String> {
    let mut ejecutor = EjecutorReal {
        runner,
        relay: PathBuf::from("relay"),
        inbox: inbox.to_path_buf(),
        cuando: "2026-12-10T00:00:00Z".to_string(),
        candado_ms: 0,
    };
    ejecutor.proyectar(id, datos, campos)
}

fn cuenta_origenes(inbox: &Path) -> i64 {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).unwrap();
    base.query_row(
        "SELECT COUNT(DISTINCT origen) FROM eventos WHERE origen LIKE 'motor-reconciliar%'",
        [],
        |fila| fila.get(0),
    )
    .unwrap()
}

fn cuenta_tipos(inbox: &Path, tipo: &str) -> i64 {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).unwrap();
    base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE tipo = ?1",
        [tipo],
        |fila| fila.get(0),
    )
    .unwrap()
}

fn entrega(id: &str) -> Value {
    json!({"id": id, "status": "delivered", "project": "/x"})
}

/// A delivered receipt on disk: the photo `proyectar` compares against.
fn sembrar_entrega(inbox: &Path, id: &str) -> Value {
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{id}.delivery")), entrega(id).to_string()).unwrap();
    entrega(id)
}

#[test]
fn two_supersede_projections_share_no_origin() {
    let banco = banco("fixture-dos");
    let mut runner = RunnerOk;
    for id in ["ME1--PM-x--1", "ME2--PM-x--2"] {
        let foto = sembrar_entrega(&banco.inbox, id);
        proyectar_en(
            &banco.inbox,
            &mut runner,
            id,
            &foto,
            json!({"status": "superseded", "motivo": "ticket cerrado"}),
        )
        .unwrap_or_else(|err| panic!("{id}: {err}"));
    }
    let base = relay_log::conectar(&relay_log::ruta_db(&banco.inbox)).unwrap();
    base.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    // CONS-MAQUINA: each projection is a typed walk (genesis … Devuelto)
    // under numbered origins — every row's origin is distinct, and each
    // order got exactly one `Devuelto`.
    assert_eq!(
        cuenta_tipos(&banco.inbox, "Devuelto"),
        2,
        "one Devuelto per order"
    );
    assert_eq!(
        cuenta_origenes(&banco.inbox),
        cuenta_tipos(&banco.inbox, "Lanzado")
            + cuenta_tipos(&banco.inbox, "Arrancado")
            + cuenta_tipos(&banco.inbox, "Entregado")
            + cuenta_tipos(&banco.inbox, "Devuelto"),
        "no two event rows share an origin"
    );
}

#[test]
fn same_supersede_twice_is_already_applied() {
    let banco = banco("fixture-repite");
    let mut runner = RunnerOk;
    let campos = || json!({"status": "superseded", "motivo": "ticket cerrado"});
    let foto = sembrar_entrega(&banco.inbox, "ME3--PM-x--3");
    proyectar_en(&banco.inbox, &mut runner, "ME3--PM-x--3", &foto, campos())
        .unwrap_or_else(|err| panic!("reapply: {err}"));
    let tras_primera = cuenta_origenes(&banco.inbox);
    // Reapplying the same transition over the receipt as the next pass
    // reads it is a no-op: already `Devuelto`, the typed walk is empty and
    // no row is added. (The stale first photo would be refused instead.)
    let releida = relay_log::receipt_at(&banco.inbox, "ME3--PM-x--3").unwrap();
    proyectar_en(
        &banco.inbox,
        &mut runner,
        "ME3--PM-x--3",
        &releida,
        campos(),
    )
    .unwrap_or_else(|err| panic!("reapply: {err}"));
    let base = relay_log::conectar(&relay_log::ruta_db(&banco.inbox)).unwrap();
    base.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    assert_eq!(cuenta_tipos(&banco.inbox, "Devuelto"), 1);
    assert_eq!(
        cuenta_origenes(&banco.inbox),
        tras_primera,
        "reapplying the same transition adds no row"
    );
}

/// Evidence double whose every lookup resolves to an empty SHA.
struct VistaVacia;

impl Vista for VistaVacia {
    fn sha_on_main(&self, _proyecto: &str, _valor: &str) -> Option<String> {
        Some(String::new())
    }

    fn pr_cerrada(&self, _datos: &Value) -> Option<(u64, String)> {
        None
    }

    fn relevo(&self, _datos: &Value, _pr: u64, _head: &str) -> Option<u64> {
        None
    }
}

#[test]
fn decidir_skips_close_without_sha() {
    let recibos = vec![
        (
            "P1".to_string(),
            json!({"id": "P1", "project": "/p", "status": "delivered", "commit": "c".repeat(40)}),
        ),
        (
            "P2".to_string(),
            json!({"id": "P2", "project": "/p", "status": "delivered",
                   "pr_head": "d".repeat(40), "linea": "L"}),
        ),
    ];
    assert!(
        decidir(&recibos, &VistaVacia).is_empty(),
        "an empty SHA closes nothing"
    );
}

/// Executor that always fails and counts its calls.
#[derive(Default)]
struct FallaSiempre {
    llamadas: usize,
}

impl Ejecutor for FallaSiempre {
    fn aplicar(&mut self, _efecto: &Efecto, _datos: &Value) -> Result<(), String> {
        self.llamadas += 1;
        Err("boom".to_string())
    }

    fn proyectar(&mut self, _id: &str, _datos: &Value, _campos: Value) -> Result<(), String> {
        Ok(())
    }
}

struct VistaFija {
    en_main: Vec<String>,
}

impl Vista for VistaFija {
    fn sha_on_main(&self, _proyecto: &str, valor: &str) -> Option<String> {
        self.en_main
            .contains(&valor.to_string())
            .then(|| SHA.to_string())
    }

    fn pr_cerrada(&self, _datos: &Value) -> Option<(u64, String)> {
        None
    }

    fn relevo(&self, _datos: &Value, _pr: u64, _head: &str) -> Option<u64> {
        None
    }

    fn merge_en_cola(&self, _datos: &Value) -> bool {
        false
    }
}

fn escribir(inbox: &Path, id: &str, commit: &str) {
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).unwrap();
    let datos = json!({"id": id, "project": "/p", "status": "delivered",
                       "commit": commit, "ticket": "T-1", "pm": "PM-x",
                       "pr_head": SHA});
    std::fs::write(dir.join(format!("{id}.delivery")), datos.to_string()).unwrap();
}

#[test]
fn failed_effect_runs_once_until_receipt_changes() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    escribir(&inbox, "P1", &"c".repeat(40));
    let vista = VistaFija {
        en_main: [SHA.to_string(), "c".repeat(40)].into_iter().collect(),
    };
    let mut ejecutor = FallaSiempre::default();
    let mut memoria = MemoriaFallos::nuevo();
    let primera = pasar_con_memoria(&inbox, &vista, &mut ejecutor, AHORA, &mut memoria);
    assert_eq!(ejecutor.llamadas, 1);
    assert_eq!(primera.fallidos, 1);
    assert_eq!(primera.avisos.len(), 1, "the failure notice fires once");
    let segunda = pasar_con_memoria(&inbox, &vista, &mut ejecutor, AHORA, &mut memoria);
    assert_eq!(ejecutor.llamadas, 1, "same receipt: no re-run");
    assert_eq!(segunda.omitidos, 1);
    assert_eq!(segunda.fallidos, 0);
    assert!(segunda.lineas.is_empty(), "no log line on the skip");
    assert!(segunda.avisos.is_empty(), "no second notice");
    escribir(&inbox, "P1", &"e".repeat(40));
    let _ = pasar_con_memoria(&inbox, &vista, &mut ejecutor, AHORA, &mut memoria);
    assert_eq!(ejecutor.llamadas, 2, "a changed receipt runs again");
}

/// Child runner that fails every effect with a non-zero exit.
struct RunnerFalla {
    llamadas: usize,
}

impl ChildRunner for RunnerFalla {
    fn run_pass(&mut self, _argv: &[String], _timeout_secs: u64) -> Result<ChildOutcome, String> {
        self.llamadas += 1;
        Ok(ChildOutcome {
            code: 1,
            output: "boom".to_string(),
            timed_out: false,
        })
    }
}

/// Two production steps over the same memory: the second skips the effect
/// that failed on the first pass instead of running it again.
#[test]
fn shared_step_memory_skips_the_failed_effect() {
    let mut fixture = Repo::new().unwrap();
    let proyecto = fixture.app().to_path_buf();
    fixture.write("a.txt", "uno\n").unwrap();
    let sha = fixture.commit("base").unwrap();
    fixture
        .git(&["update-ref", "refs/remotes/origin/main", &sha])
        .unwrap();
    let inbox = fixture.base().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    let datos = json!({"id": "P1", "project": proyecto.display().to_string(),
                       "status": "delivered", "commit": sha,
                       "ticket": "T-1", "pm": "PM-x"});
    std::fs::write(inbox.join(".lanzar/P1.delivery"), datos.to_string()).unwrap();
    let repo = proyecto.display().to_string();
    let mut memoria = MemoriaFallos::nuevo();
    let primera = {
        let mut runner = RunnerFalla { llamadas: 0 };
        let salida = {
            let mut paso = PasoReal {
                runner: &mut runner,
                relay: PathBuf::from("relay"),
                memoria: &mut memoria,
                omitidos: 0,
                listadas: None,
            };
            paso.pasar(&inbox, &repo, AHORA, "2026-12-10T00:00:00Z")
        };
        (runner.llamadas, salida.fallidos, salida.omitidos)
    };
    assert_eq!(primera.0, 1, "the first pass runs the effect");
    assert_eq!(primera.1, 1);
    assert_eq!(primera.2, 0);
    let segunda = {
        let mut runner = RunnerFalla { llamadas: 0 };
        let salida = {
            let mut paso = PasoReal {
                runner: &mut runner,
                relay: PathBuf::from("relay"),
                memoria: &mut memoria,
                omitidos: 0,
                listadas: None,
            };
            paso.pasar(&inbox, &repo, AHORA, "2026-12-10T00:00:00Z")
        };
        (runner.llamadas, salida.fallidos, salida.omitidos)
    };
    assert_eq!(segunda.0, 0, "the second pass runs nothing");
    assert_eq!(segunda.1, 0);
    assert_eq!(segunda.2, 1, "the failed effect is skipped");
}

/// Step double with fixed counters.
struct PasoFalso {
    evento: &'static str,
    salida: SalidaPaso,
}

impl Paso for PasoFalso {
    fn evento(&self) -> &'static str {
        self.evento
    }

    fn pasar(&mut self, _inbox: &Path, _repo: &str, _ahora: f64, _cuando: &str) -> SalidaPaso {
        std::mem::take(&mut self.salida)
    }
}

#[derive(Default)]
struct Graba {
    avisos: Vec<(String, String, String)>,
}

impl Avisar for Graba {
    fn avisar(
        &mut self,
        _raiz: &Path,
        _po: &str,
        ticket: &str,
        evento: Option<&str>,
        texto: &str,
        _cuando: &str,
    ) {
        self.avisos.push((
            ticket.to_string(),
            evento.unwrap_or("").to_string(),
            texto.to_string(),
        ));
    }
}

#[test]
fn reporte_tick_carries_effect_counters_and_timing() {
    let dir = tempfile::tempdir().unwrap();
    let casa = dir.path().join("casa");
    let repo = dir.path().join("repo0");
    let gestion = dir.path().join("gestion0");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            repo.display(),
            gestion.display(),
        ),
    )
    .unwrap();
    let mut reconciliar = PasoFalso {
        evento: "motor-reconciliar",
        salida: SalidaPaso {
            lineas: vec!["reconciliar: Cerrar".to_string()],
            avisos: Vec::new(),
            ok: 1,
            fallidos: 1,
            omitidos: 2,
            ..SalidaPaso::default()
        },
    };
    let mut reglas = PasoFalso {
        evento: "motor-avanzar",
        salida: SalidaPaso {
            lineas: Vec::new(),
            avisos: Vec::new(),
            ok: 3,
            fallidos: 0,
            omitidos: 0,
            ..SalidaPaso::default()
        },
    };
    let mut graba = Graba::default();
    let fuente: Vec<(f64, f64)> = Vec::new();
    let reporte: ReporteTick = tick(Tick {
        casa: &casa,
        ahora: 1000.0,
        scheduled_wait_s: 60.0,
        sin_latido_min: relay_engine_motor::daemon::SIN_LATIDO_MIN,
        drenar: false,
        fuente: &fuente,
        avisos: &mut graba,
        relay_procesos: 0,
        relay_umbral: relay_engine_motor::daemon::RELAY_PROCESOS_ALARMA,
        sleep_hold: None,
        legacy: None,
        reconciliar: Some(&mut reconciliar),
        motor: Some(&mut reglas),
        tmp_roots: &[],
    });
    assert_eq!(reporte.efectos_ok, 4);
    assert_eq!(reporte.efectos_fallidos, 1);
    assert_eq!(reporte.efectos_omitidos, 2);
    for fase in ["alarmas", "drenar", "reconciliar", "reglas"] {
        assert!(
            reporte.ms.contains_key(fase),
            "timing for {fase}: {:?}",
            reporte.ms
        );
    }
    // DRENAR-MEDIDO: the pass JSON carries the three `drenar`
    // sub-stretches, wall time each plus process CPU.
    for tramo in ["drain_notices", "prune", "preview"] {
        assert!(
            reporte.ms.contains_key(tramo),
            "sub-stretch {tramo}: {:?}",
            reporte.ms
        );
        assert!(
            reporte.cpu_ms.contains_key(tramo),
            "sub-stretch CPU {tramo}: {:?}",
            reporte.cpu_ms
        );
    }
    assert!(
        reporte.cpu_ms.contains_key("drenar"),
        "{:?}",
        reporte.cpu_ms
    );
    let _ = reporte.dur_ms;
}
