//! KERNEL-50MB: the kernel stays inside a fixed memory budget.
//!
//! Seeds a management with ~1,000 requests and ~100k events (mostly
//! `mensaje.*` / `aviso.*` rows), runs full motor passes and measures the
//! Rust heap (counting allocator) plus SQLite's own memory (page cache,
//! which bypasses the Rust allocator). Fails when the resting memory goes
//! over 40 MB or one pass peaks more than 15 MB above the resting level.
//!
//! The measurement runs in a child process (this same test binary, one
//! thread) so parallel tests cannot pollute the process-wide counters.
//! With `--features dhat-heap` the allocator is dhat's, for the report table.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::estado::Pedido;
use relay_core::ids::{PedidoId, Ticket};
use relay_engine::daemon::{tick, Avisar, Tick};
use relay_engine::legacy_pass::{ChildOutcome, ChildRunner};
use relay_engine::motor_real::PasoMotor;
use relay_engine::reconciliar::{MemoriaFallos, PasoReal};
use std::alloc::{GlobalAlloc, Layout};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const AHORA: f64 = 1_765_000_000.0;
const PEDIDOS: usize = 1_000;
const EVENTOS: usize = 100_000;
const PASADAS: usize = 4;
const REPOSO_MAX: i64 = 40 * 1024 * 1024;
const PICO_MAX: i64 = 15 * 1024 * 1024;
const HIJO: &str = "KERNEL_BUDGET_CHILD";

#[cfg(feature = "dhat-heap")]
type Base = dhat::Alloc;
#[cfg(not(feature = "dhat-heap"))]
type Base = std::alloc::System;

#[cfg(feature = "dhat-heap")]
const BASE: Base = dhat::Alloc;
#[cfg(not(feature = "dhat-heap"))]
const BASE: Base = std::alloc::System;

static ACTUAL: AtomicUsize = AtomicUsize::new(0);
static PICO: AtomicUsize = AtomicUsize::new(0);

/// Allocator that tracks live and peak bytes on top of the base allocator.
struct Contador;

// SAFETY: every call forwards unchanged to the base allocator; the counters
// only observe sizes.
unsafe impl GlobalAlloc for Contador {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = BASE.alloc(layout);
        if !p.is_null() {
            let ahora = ACTUAL.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PICO.fetch_max(ahora, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        BASE.dealloc(ptr, layout);
        ACTUAL.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, nuevo: usize) -> *mut u8 {
        let p = BASE.realloc(ptr, layout, nuevo);
        if !p.is_null() {
            ACTUAL.fetch_sub(layout.size(), Ordering::Relaxed);
            let ahora = ACTUAL.fetch_add(nuevo, Ordering::Relaxed) + nuevo;
            PICO.fetch_max(ahora, Ordering::Relaxed);
        }
        p
    }
}

#[global_allocator]
static GLOBAL: Contador = Contador;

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

struct SinAvisos;

impl Avisar for SinAvisos {
    fn avisar(
        &mut self,
        _raiz: &Path,
        _po: &str,
        _ticket: &str,
        _evento: Option<&str>,
        _texto: &str,
        _cuando: &str,
    ) {
    }
}

fn sqlite_usado() -> i64 {
    // SAFETY: plain counters of the bundled SQLite; no pointers involved.
    unsafe { rusqlite::ffi::sqlite3_memory_used() }
}

fn sqlite_pico() -> i64 {
    // SAFETY: as above; `1` resets the high-water mark.
    unsafe { rusqlite::ffi::sqlite3_memory_highwater(1) }
}

fn sembrar_gestion(inbox: &Path) {
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let tx = base.transaction().expect("tx");
    for n in 0..PEDIDOS {
        let nombre = format!("T-{n}");
        let id = PedidoId::nuevo(nombre.clone()).expect("pedido");
        let ticket = Ticket::nuevo(nombre.clone()).expect("ticket");
        relay_log::sembrar(
            &tx,
            &Pedido::nuevo(id, ticket, format!("dev/{nombre}")),
            "2026-12-10T00:00:00Z",
        )
        .expect("siembra");
    }
    {
        let mut ins = tx
            .prepare(
                "INSERT INTO eventos(pedido,intento,tipo,datos,actor,ts,origen) \
                 VALUES(?1,NULL,?2,?3,'sembrador','2026-12-10T00:00:00Z',?4)",
            )
            .expect("prepare");
        let cuerpo = "x".repeat(700);
        for n in 0..EVENTOS {
            let tipo = match n % 4 {
                0 => "mensaje.entrega",
                1 => "mensaje.lectura",
                2 => "aviso.emitido",
                _ => "aviso.leido",
            };
            let datos = format!("{{\"texto\":\"{cuerpo}\",\"n\":{n}}}");
            ins.execute(rusqlite::params![
                format!("T-{}", n % PEDIDOS),
                tipo,
                datos,
                format!("seed-{n}")
            ])
            .expect("evento");
        }
    }
    tx.commit().expect("commit");
}

fn medir() {
    let tmp = tempfile::tempdir().unwrap();
    let casa = tmp.path().join("casa");
    let repo = tmp.path().join("repo");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    for d in [&casa, &repo, &inbox] {
        std::fs::create_dir_all(d).unwrap();
    }
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .expect("git");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    std::fs::write(repo.join(".agent-relay/proyecto.toml"), "motor = true\n").unwrap();
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
            repo.display(),
            gestion.display()
        ),
    )
    .unwrap();
    sembrar_gestion(&inbox);

    #[cfg(feature = "dhat-heap")]
    let _perfil = match std::env::var("KERNEL_DHAT_FILE") {
        Ok(f) => dhat::Profiler::builder().file_name(f).build(),
        Err(_) => dhat::Profiler::builder().testing().build(),
    };

    let relay: PathBuf = PathBuf::from("relay");
    let mut memoria = MemoriaFallos::default();
    let mut pico_pasada: i64 = 0;
    let mut reposo: i64 = 0;
    for _ in 0..PASADAS {
        let antes = ACTUAL.load(Ordering::Relaxed) as i64 + sqlite_usado();
        PICO.store(ACTUAL.load(Ordering::Relaxed), Ordering::Relaxed);
        sqlite_pico();
        {
            let mut runner = RunnerOk;
            let mut runner2 = RunnerOk;
            let mut reconciliar = PasoReal {
                runner: &mut runner,
                relay: relay.clone(),
                memoria: &mut memoria,
                omitidos: 0,
                listadas: None,
            };
            let mut motor = PasoMotor {
                runner: &mut runner2,
                relay: relay.clone(),
                listadas: None,
            };
            let mut avisos = SinAvisos;
            let fuente: Vec<(f64, f64)> = Vec::new();
            let _ = tick(Tick {
                casa: &casa,
                ahora: AHORA,
                sin_latido_min: relay_engine::daemon::SIN_LATIDO_MIN,
                drenar: true,
                fuente: &fuente,
                avisos: &mut avisos,
                relay_procesos: 0,
                relay_umbral: relay_engine::daemon::RELAY_PROCESOS_ALARMA,
                sleep_hold: None,
                legacy: None,
                reconciliar: Some(&mut reconciliar),
                motor: Some(&mut motor),
            });
        }
        let pico_rust = PICO.load(Ordering::Relaxed) as i64;
        let pico_sql = sqlite_pico();
        eprintln!(
            "kernel-budget: rust peak={} KiB sqlite peak={} KiB",
            pico_rust / 1024,
            pico_sql / 1024
        );
        let pico = pico_rust + pico_sql;
        reposo = ACTUAL.load(Ordering::Relaxed) as i64 + sqlite_usado();
        pico_pasada = pico_pasada.max(pico - antes);
        eprintln!(
            "kernel-budget: resting={} KiB, pass peak over resting={} KiB",
            reposo / 1024,
            (pico - antes) / 1024
        );
    }
    #[cfg(feature = "dhat-heap")]
    {
        let s = dhat::HeapStats::get();
        eprintln!(
            "kernel-budget: dhat max_bytes={} curr_bytes={}",
            s.max_bytes, s.curr_bytes
        );
    }
    assert!(
        reposo <= REPOSO_MAX,
        "resting memory {reposo} B over the {REPOSO_MAX} B budget"
    );
    assert!(
        pico_pasada <= PICO_MAX,
        "pass peak {pico_pasada} B over resting exceeds the {PICO_MAX} B budget"
    );
}

#[test]
fn kernel_stays_inside_the_memory_budget() {
    if std::env::var_os(HIJO).is_some() {
        medir();
        return;
    }
    // A busy temp root: the orphan sweep lists it on every pass, so it must
    // not hold the whole listing in memory. Injected through TMPDIR so no
    // production code changes for the test.
    let raiz = tempfile::tempdir().unwrap();
    for n in 0..200_000 {
        std::fs::write(
            raiz.path()
                .join(format!("plain-file-with-a-long-name-{n:06}.tmp")),
            b"x",
        )
        .unwrap();
    }
    for n in 0..2_000 {
        std::fs::create_dir(raiz.path().join(format!("some-other-tool-dir-{n:05}"))).unwrap();
    }
    let salida = Command::new(std::env::current_exe().unwrap())
        .args([
            "kernel_memory_budget::kernel_stays_inside_the_memory_budget",
            "--exact",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(HIJO, "1")
        .env("TMPDIR", raiz.path())
        .output()
        .expect("child");
    let texto = String::from_utf8_lossy(&salida.stderr).to_string()
        + &String::from_utf8_lossy(&salida.stdout);
    println!("{texto}");
    assert!(salida.status.success(), "budget child failed:\n{texto}");
}
