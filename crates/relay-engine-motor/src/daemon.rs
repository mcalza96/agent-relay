//! Motor tick: one pass over every registered project.
//!
//! Each tick writes a heartbeat per project, warns the PO of a project
//! silent for more than N minutes (once, plus once on recovery), drains
//! the notice outbox and watches lease deadlines with the sleep-discounted
//! clock. The clock (`ahora`), the sleep source and the alarm sink are
//! injected: tests run the whole pass simulated.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use relay_config::{leer_registro, raiz_inbox};
use relay_core::reloj::FuenteReposo;
use relay_core::tiempo::instante_de;

use relay_engine_base::instalacion::DIR_ESTADO;
use relay_engine_base::plazos::{Accion, Arriendo, Plazo, Plazos};

/// Default silence before warning the PO, in minutes.
pub const SIN_LATIDO_MIN: u64 = 30;

/// Live `relay` processes over this count open one storm alarm per episode.
pub const RELAY_PROCESOS_ALARMA: usize = 200;

/// Where the alarm goes. The live sink sends through the same mailbox
/// path as `relay inbox send`, so dedup keys make it fire once.
pub trait Avisar {
    /// Warns `po` (a mailbox name) with a labeled notice.
    fn avisar(
        &mut self,
        raiz_inbox: &Path,
        po: &str,
        ticket: &str,
        evento: Option<&str>,
        texto: &str,
        cuando: &str,
    );
}

/// Tick report: what one pass did, per project.
#[derive(Debug, Default)]
pub struct ReporteTick {
    /// Repos touched, sorted.
    pub proyectos: Vec<String>,
    /// Heartbeats written.
    pub latidos: u32,
    /// Alarms delivered (silence plus recovery).
    pub alarmas: u32,
    /// Deadline actions, `(lease id, action)`.
    pub acciones: Vec<(String, Accion)>,
    /// Whole-pass wall time.
    pub dur_ms: u64,
    /// Wall time per phase (`alarmas`, `drenar`, `reconciliar`, `reglas`)
    /// plus the `drenar` split (`drain_notices`, `stuck`, `prune`,
    /// `preview`).
    pub ms: BTreeMap<String, u64>,
    /// Process CPU time (user + system) per `drenar` stretch, in
    /// milliseconds (`drenar` plus its four sub-stretches): wall time
    /// tells how long a stretch waits, this tells how much it computes.
    pub cpu_ms: BTreeMap<String, u64>,
    /// Step effects applied without error.
    pub efectos_ok: u32,
    /// Step effects that failed (each logged once).
    pub efectos_fallidos: u32,
    /// Step effects skipped by the failure memory.
    pub efectos_omitidos: u32,
    /// Why this pass ran (PASADA-CUENTA-REAL): `respaldo` (periodic full
    /// pass), `vencimiento` (a term expired; see `vence_objeto`) or
    /// `evento` (scoped pass over new order events).
    pub motivo: String,
    /// Object of the expired term that woke a `vencimiento` pass.
    pub vence_objeto: Option<String>,
    /// Normal waits of the steps, counted apart from failures.
    pub esperas: u32,
    /// One line per failed rule or effect, naming it.
    pub fallos: Vec<String>,
    /// Tickets the steps acted on (applied, failed or waiting).
    pub objetos: Vec<String>,
    /// Wall time per rule name, milliseconds, all projects.
    pub ms_regla: BTreeMap<String, u64>,
    /// Wall time per project, milliseconds.
    pub ms_proyecto: BTreeMap<String, u64>,
    /// Time inside child processes, milliseconds, all steps.
    pub ms_hijo: u64,
    /// Launch-lock wait, milliseconds, all steps.
    pub ms_candado: u64,
}

/// Whole milliseconds of a duration, saturating.
fn ms_totales(duracion: Duration) -> u64 {
    duracion.as_millis().min(u128::from(u64::MAX)) as u64
}

/// Whole milliseconds of a CPU reading, saturating.
fn cpu_ms_totales(ms: f64) -> u64 {
    ms.max(0.0).min(u64::MAX as f64) as u64
}

/// Process CPU time (user + system) in milliseconds, for the
/// per-substretch split of `drenar`: the one clock in `relay-core`, with
/// no per-caller copy.
fn cpu_now_ms() -> f64 {
    relay_core::proceso::uso_propio().cpu_ms
}

/// Tick knobs.
pub struct Tick<'a> {
    /// `~/.agent-relay` (or `AGENT_RELAY_DIR`, resolved by the caller).
    pub casa: &'a Path,
    /// Simulated or real now, epoch seconds.
    pub ahora: f64,
    /// Scheduled wait between full passes, in seconds: the caller's
    /// `--cada`. A wall-clock jump only counts as a suspension beyond
    /// this wait plus `relay_core::wake::SUSPEND_MARGIN_SECS`; the
    /// normal wait is not sleep.
    pub scheduled_wait_s: f64,
    /// Silence minutes when the project sets none.
    pub sin_latido_min: u64,
    /// Drain the notice outbox when its database exists.
    pub drenar: bool,
    /// Sleep source of the pass.
    pub fuente: &'a dyn FuenteReposo,
    /// Alarm sink.
    pub avisos: &'a mut dyn Avisar,
    /// Live `relay` processes seen by the caller (one bounded `ps`).
    pub relay_procesos: usize,
    /// Storm alarm threshold (config `relay_procesos_alarma`).
    pub relay_umbral: usize,
    /// Sleep assertion while work remains (`None` leaves it alone);
    /// production passes the file hold of `casa`, tests a fake.
    pub sleep_hold: Option<&'a mut dyn relay_core::wake::SleepHold>,
    /// Receipts already in main; `None` skips the step.
    pub reconciliar: Option<&'a mut dyn crate::reconciliar::Paso>,
    /// Motor rules: integrate, register, resume; `None` skips.
    pub motor: Option<&'a mut dyn crate::reconciliar::Paso>,
    /// Machine temp roots the orphan build-dir sweep scans; production
    /// passes [`relay_core::fs::temp_roots`], tests their own dir or none
    /// (a test never walks the machine's real temp roots).
    pub tmp_roots: &'a [PathBuf],
}

/// Seconds between two orphan build-dir sweeps (TMP-HUERFANOS). The sweep
/// only removes dirs idle for hours, so a pass every ten minutes frees the
/// same disk; walking a temp root of 15k entries on every tick does not.
pub const TMP_BARRIDO_S: f64 = 600.0;

/// GATE-LOGS-14-DIAS: age, in days, after which a gate log file in
/// `gate-logs/` is deleted by the full pass. A named constant, not a
/// config key.
pub const GATE_LOGS_DIAS: i64 = 14;

/// Whether the orphan sweep is due at `ahora`, and marks it done when it
/// is (`<casa>/<estado>/tmp-huerfanos.json`). An unreadable mark is due.
fn barrido_tmp_toca(casa: &Path, ahora: f64) -> bool {
    let marca = casa.join(DIR_ESTADO).join("tmp-huerfanos.json");
    let previo = std::fs::read_to_string(&marca)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("ts")?.as_f64());
    if previo.is_some_and(|p| (0.0..TMP_BARRIDO_S).contains(&(ahora - p))) {
        return false;
    }
    let _ = relay_core::fs::write_atomic(&marca, serde_json::json!({"ts": ahora}).to_string());
    true
}

/// Motor state dir of a gestion (`<gestion>/.sesiones/motor`).
fn dir_estado_gestion(gestion: &str) -> PathBuf {
    Path::new(gestion).join(".sesiones").join(DIR_ESTADO)
}

/// Appends motor lines to `<casa>/motor.log`, best-effort.
fn anotar_log(casa: &Path, lineas: &[String]) {
    if lineas.is_empty() {
        return;
    }
    use std::io::Write;
    if let Ok(mut log) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(casa.join("motor.log"))
    {
        let _ = writeln!(log, "{}", lineas.join("\n"));
    }
}

/// The prune of final receipts (the ticket's pass): terminal receipts
/// whose worktree outlived their transition, plus the orphan sweep over
/// the project's managed worktrees — one shared cap per pass. Same
/// guards both ways; every keep is reported with its reason as a log
/// line (a fact, never a mailbox row).
fn poda_finales(raiz: &Path, repo: &str, ahora: f64) -> relay_engine::recursos::PruneOutcome {
    let puerto = relay_engine::recursos::puerto_real(raiz);
    relay_engine::recursos::prune_finals(
        raiz,
        Path::new(repo),
        &relay_git::arbol::GitCli,
        Some(&puerto),
        ahora,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
}

/// Routes a prune outcome: its lines to `motor.log`. A kept worktree
/// stays that recorded line; it writes no mailbox row
/// (AVISOS-SOLO-ACCION).
fn informar_poda(salida: &relay_engine::recursos::PruneOutcome) -> Vec<String> {
    salida.lines.clone()
}

/// GATE-LOGS-14-DIAS: deletes the regular files of `gate-logs/` (the one
/// shared join, [`relay_gate::delivery::ruta_log`]) whose modification
/// time is older than [`GATE_LOGS_DIAS`] days at `ahora`. A missing
/// folder reads as 0, as does any unreadable entry. Subdirectories and
/// symlinks are never followed or removed, and a file that cannot be
/// deleted is skipped without stopping the sweep. Returns how many
/// files were deleted.
fn borrar_gate_logs_viejos(gestion: &Path, ahora: f64) -> usize {
    let dir = relay_gate::delivery::ruta_log(gestion, "");
    let Ok(entradas) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let corte = ahora - GATE_LOGS_DIAS as f64 * 86_400.0;
    let mut borrados = 0;
    for entrada in entradas.flatten() {
        let Ok(tipo) = entrada.file_type() else {
            continue;
        };
        if !tipo.is_file() {
            continue;
        }
        let camino = entrada.path();
        let Ok(meta) = std::fs::symlink_metadata(&camino) else {
            continue;
        };
        let Ok(modificado) = meta.modified() else {
            continue;
        };
        let epoch = match modificado.duration_since(std::time::SystemTime::UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        };
        if epoch < corte && std::fs::remove_file(&camino).is_ok() {
            borrados += 1;
        }
    }
    borrados
}

/// Pending machine work while the sleep assertion holds
/// (MAQUINA-DESPIERTA): a queued gate, a live dev, a launchable pedido or
/// an open deadline lease in any project. Local reads only; an unreadable
/// project reads as idle.
fn trabajo_pendiente(validas: &[&relay_config::EntradaRegistro]) -> bool {
    validas.iter().any(|entrada| {
        let gestion = Path::new(&entrada.gestion);
        let raiz = raiz_inbox(gestion);
        !relay_gate::cola_io::leer(gestion)
            .unwrap_or_default()
            .is_empty()
            || !arriendos_de(&entrada.gestion).is_empty()
            || !relay_engine::lanzador::elegir::cola_pendiente(&raiz).is_empty()
            || !relay_engine::lanzador::vivos::vivos_en(&raiz, &|_| None, None).is_empty()
    })
}

/// Last heartbeat epoch: `None` when there is no `latido.json` at all
/// (a newly registered project has nothing to compare against), `0.0`
/// when the file exists but is unreadable (that still counts as silence).
fn ultimo_latido(estado: &Path) -> Option<f64> {
    match std::fs::read_to_string(estado.join("latido.json")) {
        Ok(texto) => Some(
            serde_json::from_str::<serde_json::Value>(&texto)
                .ok()
                .and_then(|v| v.get("ts")?.as_f64())
                .unwrap_or(0.0),
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(0.0),
    }
}

/// Whether the silence alarm is open.
fn alarma_abierta(estado: &Path) -> bool {
    let texto = std::fs::read_to_string(estado.join("alarma.json")).unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&texto)
        .ok()
        .and_then(|v| v.get("avisada")?.as_bool())
        .unwrap_or(false)
}

fn marcar_alarma(estado: &Path, abierta: bool) {
    let _ = relay_core::fs::write_atomic(
        &estado.join("alarma.json"),
        serde_json::json!({"avisada": abierta}).to_string(),
    );
}

/// Machine-wide storm latch: one alarm per episode, not one per tick.
fn tormenta_path(casa: &Path) -> PathBuf {
    casa.join(DIR_ESTADO).join("tormenta.json")
}

fn tormenta_abierta(casa: &Path) -> bool {
    let texto = std::fs::read_to_string(tormenta_path(casa)).unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&texto)
        .ok()
        .and_then(|v| v.get("avisada")?.as_bool())
        .unwrap_or(false)
}

fn marcar_tormenta(casa: &Path, abierta: bool) {
    let _ = relay_core::fs::write_atomic(
        &tormenta_path(casa),
        serde_json::json!({"avisada": abierta}).to_string(),
    );
}

/// Silence minutes of the project (`.agent-relay/motor.toml`), or default.
fn latido_min(repo: &str, defecto: u64) -> u64 {
    let texto = std::fs::read_to_string(Path::new(repo).join(".agent-relay").join("motor.toml"))
        .unwrap_or_default();
    toml::from_str::<toml::Value>(&texto)
        .ok()
        .and_then(|v| v.get("sin_latido_min")?.as_integer())
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n > 0)
        .unwrap_or(defecto)
}

/// Short project name for alarm keys.
fn nombre_proyecto(repo: &str) -> String {
    Path::new(repo)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("proyecto")
        .to_string()
}

/// Lease files watched: `<sesiones>/.consumidores/*.plazo` plus
/// `<inbox>/.lanzar/*.plazo` (the tick lease).
fn arriendos_de(gestion: &str) -> Vec<Plazo> {
    let mut vistos = Vec::new();
    let dirs = [
        Path::new(gestion).join(".sesiones").join(".consumidores"),
        raiz_inbox(Path::new(gestion)).join(".lanzar"),
    ];
    for dir in dirs {
        let Ok(entradas) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entrada in entradas.flatten() {
            let camino = entrada.path();
            if camino.extension().and_then(|e| e.to_str()) != Some("plazo") {
                continue;
            }
            if let Some(arriendo) = Arriendo::leer(&camino) {
                vistos.push(Plazo {
                    id: camino.to_string_lossy().into_owned(),
                    fin_base: arriendo.fin,
                    dueno: Some(arriendo.pid),
                });
            }
        }
    }
    vistos
}

/// Cuts an expired live owner, best-effort.
fn cortar(pid: i32) {
    relay_core::proceso::senal_suave(pid);
}

/// The two pass steps of one project, full or scoped.
struct Pasos<'p, 'a> {
    pasos: [Option<&'p mut (dyn crate::reconciliar::Paso + 'a)>; 2],
    alcance: Option<&'p relay_engine_servicio::novedades::Alcance>,
    casa: &'p Path,
    raiz: &'p Path,
    repo: &'p str,
    ahora: f64,
    cuando: &'p str,
}

/// Runs reconcile then the motor rules over one project, sharing the
/// pass's open-PR listing (one `abiertas` per project per pass), logging
/// applied work and delivering the steps' notices.
fn correr_pasos(
    p: Pasos<'_, '_>,
    avisos: &mut dyn Avisar,
    reporte: &mut ReporteTick,
    ms_reconciliar: &mut Duration,
    ms_reglas: &mut Duration,
) {
    let listadas = relay_engine_servicio::forja_memo::ListadoForja::de_pasada();
    for paso in p.pasos.into_iter().flatten() {
        paso.forja_compartida(std::rc::Rc::clone(&listadas));
        let marca_paso = Instant::now();
        let salida = match p.alcance {
            None => paso.pasar(p.raiz, p.repo, p.ahora, p.cuando),
            Some(a) => paso.pasar_acotado(p.raiz, p.repo, p.ahora, p.cuando, a),
        };
        match paso.evento() {
            "motor-avanzar" => *ms_reglas += marca_paso.elapsed(),
            _ => *ms_reconciliar += marca_paso.elapsed(),
        }
        reporte.efectos_ok += salida.ok;
        reporte.efectos_fallidos += salida.fallidos;
        reporte.efectos_omitidos += salida.omitidos;
        reporte.esperas += salida.esperas;
        reporte.fallos.extend(salida.fallos);
        reporte.objetos.extend(salida.objetos);
        reporte.ms_hijo += salida.ms_hijo;
        reporte.ms_candado += salida.ms_candado;
        for (regla, ms) in salida.ms_regla {
            *reporte.ms_regla.entry(regla).or_default() += ms;
        }
        anotar_log(p.casa, &salida.lineas);
        let evento = paso.evento();
        for (buzon, ticket, hecho, texto) in salida.avisos {
            // The fact keys the mailbox idempotence; a producer without one
            // keeps the step event.
            let evento = hecho.as_deref().or(Some(evento));
            avisos.avisar(p.raiz, &buzon, &ticket, evento, &texto, p.cuando);
            reporte.alarmas += 1;
        }
    }
}

/// Knobs of an event-scoped pass (MOTOR-SIN-PASADA T1).
pub struct TickAcotado<'a> {
    /// `~/.agent-relay`.
    pub casa: &'a Path,
    /// Now, epoch seconds.
    pub ahora: f64,
    /// Projects with new order events and the tickets they name.
    pub novedades: &'a [relay_engine_servicio::novedades::Novedad],
    /// Why this pass ran: `evento` or `vencimiento` (PASADA-CUENTA-REAL).
    pub motivo: &'a str,
    /// Object of the expired term that woke a `vencimiento` pass.
    pub vence_objeto: Option<&'a str>,
    /// Alarm sink.
    pub avisos: &'a mut dyn Avisar,
    /// Receipts already in main, scoped; `None` skips.
    pub reconciliar: Option<&'a mut dyn crate::reconciliar::Paso>,
    /// Motor rules, scoped; `None` skips.
    pub motor: Option<&'a mut dyn crate::reconciliar::Paso>,
}

/// One pass over the projects with new order events (or one expired
/// term, VENCIMIENTO-ACOTADO), only over the tickets they name: deliver
/// the notices the transitions queued, reconcile and advance those
/// receipts, then run their scoped commitments ladder. No heartbeat,
/// alarm, lease, cache trim, board sweep or other time-driven sweep: the
/// periodic [`tick`] keeps them.
pub fn tick_acotado(cfg: TickAcotado<'_>) -> ReporteTick {
    let TickAcotado {
        casa,
        ahora,
        novedades,
        motivo,
        vence_objeto,
        avisos,
        mut reconciliar,
        mut motor,
    } = cfg;
    // One gather per project for every consumer of this pass.
    let _pasada = relay_engine::proyeccion::diffs::Pasada::abrir();
    let mut reporte = ReporteTick {
        motivo: motivo.to_string(),
        vence_objeto: vence_objeto.map(str::to_string),
        ..ReporteTick::default()
    };
    let inicio = Instant::now();
    let (mut ms_drenar, mut ms_reconciliar, mut ms_reglas) =
        (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let cuando = instante_de(ahora);
    for novedad in novedades {
        let marca_proyecto = Instant::now();
        let nombre = nombre_proyecto(&novedad.repo);
        reporte.proyectos.push(nombre.clone());
        let raiz = raiz_inbox(&novedad.gestion);
        let marca_drenar = Instant::now();
        let ruta = relay_log::ruta_db(&raiz);
        if ruta.is_file() {
            if let Ok(base) = relay_log::conectar(&ruta) {
                let efectos = relay_engine::efectos_motor::EfectosMotor::new(&raiz);
                if let Ok(entrega) =
                    relay_avisos::drenar::entregar_avisos(&base, &raiz, ahora as i64, &efectos)
                {
                    for buzon in &entrega.despertar {
                        relay_avisos::drenar::Ejecutor::despertar(&efectos, buzon);
                    }
                }
            }
        }
        ms_drenar += marca_drenar.elapsed();
        correr_pasos(
            Pasos {
                pasos: [reconciliar.as_deref_mut(), motor.as_deref_mut()],
                alcance: Some(&novedad.alcance),
                casa,
                raiz: &raiz,
                repo: &novedad.repo,
                ahora,
                cuando: &cuando,
            },
            &mut *avisos,
            &mut reporte,
            &mut ms_reconciliar,
            &mut ms_reglas,
        );
        // VENCIMIENTO-ACOTADO: the scoped commitments ladder of this
        // project's named tickets runs on the same scoped pass (after the
        // rules, so a fact they just wrote is seen), never a full pass.
        if ruta.is_file() {
            if let Ok(base) = relay_log::conectar(&ruta) {
                let efectos = relay_engine::efectos_motor::EfectosMotor::new(&raiz);
                let terminado =
                    |de: &str| relay_engine::destinatario_envio::dev_terminado(&raiz, de);
                match relay_avisos::drenar::pasar_acotado(
                    &base,
                    &raiz,
                    ahora as i64,
                    &efectos,
                    &terminado,
                    &novedad.alcance.0,
                ) {
                    Ok(rep) => {
                        anotar_log(casa, &rep.lineas);
                        reporte.alarmas += u32::try_from(rep.escalados).unwrap_or(u32::MAX);
                    }
                    // Never dropped silently: the failure is named in
                    // motor.log and the account, and this pass ends — the
                    // motor does not retry it at once (its next look is at
                    // the periodic full pass).
                    Err(e) => {
                        let linea = format!("pasar_acotado {nombre}: {e}");
                        anotar_log(casa, std::slice::from_ref(&linea));
                        reporte.fallos.push(linea);
                    }
                }
            }
        }
        *reporte.ms_proyecto.entry(nombre).or_default() += ms_totales(marca_proyecto.elapsed());
    }
    reporte.ms.insert("drenar".into(), ms_totales(ms_drenar));
    reporte
        .ms
        .insert("reconciliar".into(), ms_totales(ms_reconciliar));
    reporte.ms.insert("reglas".into(), ms_totales(ms_reglas));
    reporte.dur_ms = ms_totales(inicio.elapsed());
    reporte
}

/// One pass over every registered project.
pub fn tick(cfg: Tick<'_>) -> ReporteTick {
    let Tick {
        casa,
        ahora,
        scheduled_wait_s,
        sin_latido_min,
        drenar,
        fuente,
        avisos,
        relay_procesos,
        relay_umbral,
        sleep_hold,
        mut reconciliar,
        mut motor,
        tmp_roots,
    } = cfg;
    // One gather and one order map per project for every consumer of this
    // pass: drain board, stuck tickets, machine quota and launcher
    // (MOTOR-PASADA-COMPARTIDA).
    let _pasada = relay_engine::proyeccion::diffs::Pasada::abrir();
    let mut reporte = ReporteTick {
        motivo: "respaldo".to_string(),
        ..ReporteTick::default()
    };
    let inicio = Instant::now();
    let mut ms_drenar = Duration::ZERO;
    let mut ms_drain_notices = Duration::ZERO;
    let mut ms_prune = Duration::ZERO;
    let mut ms_preview = Duration::ZERO;
    let mut cpu_drain_notices = 0.0;
    let mut cpu_prune = 0.0;
    let mut cpu_preview = 0.0;
    let mut ms_pendiente = Duration::ZERO;
    let mut cpu_pendiente = 0.0;
    let mut ms_reconciliar = Duration::ZERO;
    let mut ms_reglas = Duration::ZERO;
    let mut ms_alarmas = Duration::ZERO;
    let registro = leer_registro(&casa.join("proyectos.toml")).unwrap_or_default();
    let cuando = instante_de(ahora);
    let validas: Vec<_> = registro
        .lista()
        .into_iter()
        .filter(|entrada| Path::new(&entrada.repo).is_dir() && !registro.pausada(&entrada.gestion))
        .collect();
    let pausadas: Vec<_> = registro
        .lista()
        .into_iter()
        .filter(|entrada| Path::new(&entrada.repo).is_dir() && registro.pausada(&entrada.gestion))
        .collect();
    // Sleep assertion while work remains (MAQUINA-DESPIERTA): held when a
    // gate queues, a dev lives, a pedido awaits spawn or a lease is open;
    // released on an idle machine.
    if let Some(hold) = sleep_hold {
        relay_core::wake::sync_hold(hold, trabajo_pendiente(&validas), std::process::id());
    }
    // Build-cache cap (PODA-PAREJA): once per tick, machine-wide, LRU trim
    // over every registered project's caches. No cap declared, no trim.
    if let Some(max) = relay_engine::lanzador::cupo_maquina::cache_cap_bytes(casa) {
        let proyectos: Vec<(PathBuf, PathBuf)> = registro
            .lista()
            .iter()
            .map(|e| (PathBuf::from(&e.repo), PathBuf::from(&e.gestion)))
            .collect();
        let lineas = relay_engine::recursos::trim_build_caches(
            max,
            relay_engine::lanzador::cupo_maquina::cache_candidates(&proyectos),
        );
        anotar_log(casa, &lineas);
    }
    // Orphan build dirs in the machine temp roots (TMP-HUERFANOS): tagged
    // dirs older than the machine threshold with no holder go whole, once
    // every TMP_BARRIDO_S, machine-wide like the cache trim above.
    if !tmp_roots.is_empty() && barrido_tmp_toca(casa, ahora) {
        let proyectos: Vec<(PathBuf, PathBuf)> = registro
            .lista()
            .iter()
            .map(|e| (PathBuf::from(&e.repo), PathBuf::from(&e.gestion)))
            .collect();
        let lineas = relay_engine::recursos::prune_tmp_orphans(casa, &proyectos, tmp_roots, ahora);
        anotar_log(casa, &lineas);
    }
    // Process storm: one alarm per episode over the live `relay` processes,
    // addressed to the first project; the latch clears silently below it.
    let marca_tormenta = Instant::now();
    if relay_procesos > relay_umbral {
        if !tormenta_abierta(casa) {
            if let Some(primera) = validas.first() {
                let po = relay_config::po_que_mergea(&primera.repo);
                let raiz = raiz_inbox(Path::new(&primera.gestion));
                let ticket = format!("motor-{}", nombre_proyecto(&primera.repo));
                avisos.avisar(
                    &raiz,
                    &po,
                    &ticket,
                    Some("motor-procesos"),
                    &format!(
                        "[aviso] process storm: {relay_procesos} relay processes over {relay_umbral}"
                    ),
                    &cuando,
                );
                marcar_tormenta(casa, true);
                reporte.alarmas += 1;
            }
        }
    } else if tormenta_abierta(casa) {
        marcar_tormenta(casa, false);
    }
    ms_alarmas += marca_tormenta.elapsed();
    // Last tick of the machine, for the sleep discount.
    let ultimo_path = casa.join(DIR_ESTADO).join("ultimo.json");
    let ultimo: f64 = std::fs::read_to_string(&ultimo_path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("ts")?.as_f64())
        .unwrap_or(ahora);
    let mut plazos = Plazos::cargar(&casa.join(DIR_ESTADO).join("plazos.json"));
    // Pre-register every watched lease so the sleep discounts below land
    // on leases first seen after a restart: a fresh estado would otherwise
    // drop the shift and the deadline would fire for hours nobody served.
    {
        let mut vistos = Vec::new();
        for entrada in &validas {
            vistos.extend(arriendos_de(&entrada.gestion));
        }
        plazos.registrar(vistos);
    }
    plazos.descontar_reposo(ultimo, ahora, fuente);
    // Wall-clock jump the sleep source missed (MAQUINA-DESPIERTA): a Mac
    // that slept with no pmset trail still shifts open deadlines by the
    // excess over the scheduled wait, so no expired alarm fires for
    // hours nobody could serve. The scheduled wait itself never counts.
    {
        let cubierto: f64 =
            relay_core::reloj::recortar(&fuente.intervalos(ultimo, ahora), ultimo, ahora)
                .iter()
                .map(|(ini, fin)| fin - ini)
                .sum();
        if let Some(tramo) =
            relay_core::wake::suspend_span(ultimo, ahora, cubierto, scheduled_wait_s)
        {
            plazos.shift(tramo);
            anotar_log(
                casa,
                &[format!(
                    "suspensión: el reloj saltó {tramo:.0} s entre ticks; plazos desplazados"
                )],
            );
        }
    }
    for entrada in &validas {
        let marca_proyecto = Instant::now();
        let nombre = nombre_proyecto(&entrada.repo);
        reporte.proyectos.push(nombre.clone());
        let estado = dir_estado_gestion(&entrada.gestion);
        let po = relay_config::po_que_mergea(&entrada.repo);
        let raiz = raiz_inbox(Path::new(&entrada.gestion));
        let ticket = format!("motor-{nombre}");
        // 1-2. Silent-machine alarm first (over the *previous* heartbeat),
        // then the heartbeat of this pass.
        let marca_alarmas = Instant::now();
        let previo = ultimo_latido(&estado);
        let min = latido_min(&entrada.repo, sin_latido_min);
        // No previous heartbeat (new project): nothing to compare
        // against, so this pass writes the first heartbeat silently.
        let callado = previo.is_some_and(|p| ahora - p > min as f64 * 60.0);
        if previo.is_none() {
            // fall through: no silence alarm and no recovery notice
        } else if callado {
            if !alarma_abierta(&estado) {
                avisos.avisar(
                    &raiz,
                    &po,
                    &ticket,
                    Some("motor-sin-latido"),
                    &format!("[aviso] revisa el motor: {nombre} lleva mas de {min} min sin latido"),
                    &cuando,
                );
                marcar_alarma(&estado, true);
                reporte.alarmas += 1;
            }
        } else if alarma_abierta(&estado) {
            avisos.avisar(
                &raiz,
                &po,
                &ticket,
                Some("motor-latido"),
                &format!("[aviso] retoma el motor: {nombre} volvio a latir"),
                &cuando,
            );
            marcar_alarma(&estado, false);
            reporte.alarmas += 1;
        }
        // 1. Heartbeat of the project, after the silence check above.
        let _ = relay_core::fs::write_atomic(
            &estado.join("latido.json"),
            serde_json::json!({"ts": ahora}).to_string(),
        );
        reporte.latidos += 1;
        ms_alarmas += marca_alarmas.elapsed();
        // 3. Outbox drain, best-effort: a missing database is not an error.
        // Each of the four jobs keeps its own wall and CPU time, so the
        // pass JSON shows which one weighs and whether it is CPU or wait.
        let marca_drenar = Instant::now();
        if drenar {
            let ruta = relay_log::ruta_db(&raiz);
            if ruta.is_file() {
                if let Ok(base) = relay_log::conectar(&ruta) {
                    let efectos = relay_engine::efectos_motor::EfectosMotor::new(&raiz);
                    let terminado =
                        |de: &str| relay_engine::destinatario_envio::dev_terminado(&raiz, de);
                    let marca = Instant::now();
                    let cpu = cpu_now_ms();
                    let _ = relay_avisos::drenar::pasar(
                        &base,
                        &raiz,
                        ahora as i64,
                        &efectos,
                        &terminado,
                    );
                    ms_drain_notices += marca.elapsed();
                    cpu_drain_notices += cpu_now_ms() - cpu;
                    let mut lineas = Vec::new();
                    // 3b. Terminal requests whose worktree outlived the
                    // transition effect (live session at the time) free it
                    // once the guards allow, and the orphan sweep retires
                    // managed worktrees no receipt reaches any more — one
                    // shared cap per pass; keeps stay log lines (facts).
                    let marca = Instant::now();
                    let cpu = cpu_now_ms();
                    lineas.extend(informar_poda(&poda_finales(&raiz, &entrada.repo, ahora)));
                    ms_prune += marca.elapsed();
                    cpu_prune += cpu_now_ms() - cpu;
                    // 3c. PR preview waits: poll the deploy status, tell the
                    // PO once the preview is ready (PREVIEW-LISTA-AVISA).
                    let marca = Instant::now();
                    let cpu = cpu_now_ms();
                    lineas.extend(crate::preview_espera::pasar(
                        &raiz,
                        ahora as i64,
                        &cuando,
                        &relay_git::github::GhCli,
                        &mut *avisos,
                    ));
                    ms_preview += marca.elapsed();
                    cpu_preview += cpu_now_ms() - cpu;
                    // 3d. Retention (EVENTOS-RETENCION): read messages and
                    // notices older than the term are deleted in batches,
                    // without writing any event.
                    if let Ok(r) =
                        relay_log::retiro::retirar(&base, ahora as i64, relay_log::retiro::DIAS)
                    {
                        if r.mensajes + r.avisos > 0 {
                            lineas.push(format!(
                                "retiro: {} messages, {} notices deleted",
                                r.mensajes, r.avisos
                            ));
                        }
                    }
                    // 3e. Pending wake backstop (DESPERTAR-EN-BORDE): the
                    // idle edge of the session is the mechanism; a pending
                    // mark older than the margin is retried here so a lost
                    // edge cannot park mail forever.
                    let marca = Instant::now();
                    let cpu = cpu_now_ms();
                    let vencidos = relay_engine_servicio::despertar::retomar_vencidos(
                        &raiz,
                        ahora,
                        relay_engine_servicio::despertar::PENDIENTE_MIN_S,
                        &mut |buzon| {
                            relay_avisos::drenar::Ejecutor::despertar(&efectos, buzon);
                        },
                    );
                    if !vencidos.is_empty() {
                        lineas.push(format!(
                            "pendiente: retomo {} despertar(es) con mas de {} min",
                            vencidos.len(),
                            (relay_engine_servicio::despertar::PENDIENTE_MIN_S / 60.0) as u64
                        ));
                    }
                    ms_pendiente += marca.elapsed();
                    cpu_pendiente += cpu_now_ms() - cpu;
                    if !lineas.is_empty() {
                        use std::io::Write;
                        if let Ok(mut log) = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(casa.join("motor.log"))
                        {
                            let _ = writeln!(log, "{}", lineas.join("\n"));
                        }
                    }
                }
            }
        }
        ms_drenar += marca_drenar.elapsed();
        // 3b. Receipts merged outside `mergear` close or discard;
        // 3c. then the motor rules advance the open ones. Both steps share
        // the pass's open-PR listing: one `abiertas` per project per pass
        // for `conversacion`, `pr_de_forja` and `relevo` together.
        correr_pasos(
            Pasos {
                pasos: [reconciliar.as_deref_mut(), motor.as_deref_mut()],
                alcance: None,
                casa,
                raiz: &raiz,
                repo: &entrada.repo,
                ahora,
                cuando: &cuando,
            },
            &mut *avisos,
            &mut reporte,
            &mut ms_reconciliar,
            &mut ms_reglas,
        );
        // 4. Sleep-discounted deadlines: warn once, cut once. A fired
        // launcher-retry deadline wakes that inbox's launcher instead of
        // alarming: the tick records a fresh deadline when it refuses again
        // or clears it when the launch goes through.
        let marca_plazos = Instant::now();
        plazos.registrar(arriendos_de(&entrada.gestion));
        for accion in plazos.tick(ahora) {
            let id = match &accion {
                Accion::Vence(id) | Accion::Escala(id) => id.clone(),
            };
            if id.ends_with(relay_engine_base::lanzador::reintento::REINTENTO_PLAZO) {
                if matches!(accion, Accion::Vence(_)) {
                    relay_engine_base::lanzador::reintento::al_vencer(&id);
                }
                reporte.acciones.push((id, accion));
                continue;
            }
            match &accion {
                Accion::Vence(id) => {
                    avisos.avisar(
                        &raiz,
                        &po,
                        &ticket,
                        Some("motor-plazo"),
                        &format!("[aviso] revisa el motor: el plazo {id} vencio"),
                        &cuando,
                    );
                    reporte.alarmas += 1;
                }
                Accion::Escala(id) => {
                    if let Some(dueno) = plazos_dueno(id) {
                        if relay_core::proceso::viva(dueno) {
                            cortar(dueno);
                        }
                    }
                    avisos.avisar(
                        &raiz,
                        &po,
                        &ticket,
                        Some("motor-escala"),
                        &format!("[aviso] revisa el motor: el plazo {id} se relevo"),
                        &cuando,
                    );
                    reporte.alarmas += 1;
                }
            }
            let id = match &accion {
                Accion::Vence(id) | Accion::Escala(id) => id.clone(),
            };
            reporte.acciones.push((id, accion));
        }
        ms_alarmas += marca_plazos.elapsed();
        // The logs the JS adapters append to cannot rotate themselves.
        for log in [".bloqueos.log", ".turn-end.log"] {
            let _ = relay_core::rotation::rotate_if_due(
                &raiz.join(log),
                &relay_core::rotation::MAILBOX_LOG,
            );
        }
        // GATE-LOGS-14-DIAS: the full pass also deletes the gate logs
        // older than GATE_LOGS_DIAS days. Only valid (unpaused) projects
        // reach this point; the paused sweep below never touches them.
        let _ = borrar_gate_logs_viejos(Path::new(&entrada.gestion), ahora);
        // Machine-load sample: one row per minute for `relay pulso`.
        relay_engine_lanzador::carga_pase::muestrear(Path::new(&entrada.gestion), ahora);
        *reporte.ms_proyecto.entry(nombre).or_default() += ms_totales(marca_proyecto.elapsed());
    }
    // Paused projects (PODA-PAREJA point 4): no heartbeat, no rules and no
    // launch, but the prune of final receipts still runs — freeing disk is
    // exactly what a paused project needs from the motor. Its cost joins
    // the `prune` sub-stretch of the pass.
    for entrada in &pausadas {
        let raiz = raiz_inbox(Path::new(&entrada.gestion));
        let marca = Instant::now();
        let cpu = cpu_now_ms();
        let salida = poda_finales(&raiz, &entrada.repo, ahora);
        let lineas = informar_poda(&salida);
        ms_prune += marca.elapsed();
        cpu_prune += cpu_now_ms() - cpu;
        anotar_log(casa, &lineas);
    }
    let _ = plazos.guardar(&casa.join(DIR_ESTADO).join("plazos.json"));
    let _ =
        relay_core::fs::write_atomic(&ultimo_path, serde_json::json!({"ts": ahora}).to_string());
    reporte.dur_ms = ms_totales(inicio.elapsed());
    reporte.ms = BTreeMap::from([
        ("alarmas".to_string(), ms_totales(ms_alarmas)),
        ("drenar".to_string(), ms_totales(ms_drenar)),
        ("drain_notices".to_string(), ms_totales(ms_drain_notices)),
        ("prune".to_string(), ms_totales(ms_prune)),
        ("preview".to_string(), ms_totales(ms_preview)),
        ("pendiente".to_string(), ms_totales(ms_pendiente)),
        ("reconciliar".to_string(), ms_totales(ms_reconciliar)),
        ("reglas".to_string(), ms_totales(ms_reglas)),
    ]);
    let cpu_drenar = cpu_drain_notices + cpu_prune + cpu_preview + cpu_pendiente;
    reporte.cpu_ms = BTreeMap::from([
        ("drenar".to_string(), cpu_ms_totales(cpu_drenar)),
        (
            "drain_notices".to_string(),
            cpu_ms_totales(cpu_drain_notices),
        ),
        ("prune".to_string(), cpu_ms_totales(cpu_prune)),
        ("preview".to_string(), cpu_ms_totales(cpu_preview)),
        ("pendiente".to_string(), cpu_ms_totales(cpu_pendiente)),
    ]);
    reporte.proyectos.sort();
    reporte.proyectos.dedup();
    reporte
}

/// Owner pid re-read from the lease file at escalation time.
fn plazos_dueno(id: &str) -> Option<i32> {
    Arriendo::leer(Path::new(id)).map(|a| a.pid)
}

#[cfg(test)]
mod pasada_compartida {
    #![allow(clippy::unwrap_used)]
    //! MOTOR-PASADA-COMPARTIDA: one full pass gathers each project's
    //! launch projection and scans its order map once, however many
    //! consumers (drain board, stuck tickets, machine quota, launcher) ask.

    use super::{tick, tick_acotado, Avisar, Tick, TickAcotado};
    use crate::reconciliar::{Paso, SalidaPaso};
    use relay_engine_base::proyeccion::conteo;
    use relay_engine_servicio::child_runner::{ChildOutcome, ChildRunner};
    use std::path::{Path, PathBuf};

    /// Clock of the pass under test.
    const AHORA: i64 = 1_800_000_000;

    struct SinAvisos;
    impl Avisar for SinAvisos {
        fn avisar(&mut self, _: &Path, _: &str, _: &str, _: Option<&str>, _: &str, _: &str) {}
    }

    struct RunnerOk;
    impl ChildRunner for RunnerOk {
        fn run_pass(&mut self, _: &[String], _: u64) -> Result<ChildOutcome, String> {
            Ok(ChildOutcome {
                code: 0,
                output: String::new(),
                timed_out: false,
            })
        }
    }

    /// A fake step with a scripted account (PASADA-CUENTA-REAL).
    struct PasoGuion {
        ok: u32,
        fallidos: u32,
        esperas: u32,
    }

    impl PasoGuion {
        fn salida(&self) -> SalidaPaso {
            SalidaPaso {
                ok: self.ok,
                fallidos: self.fallidos,
                esperas: self.esperas,
                objetos: vec!["T-1".to_string()],
                fallos: if self.fallidos > 0 {
                    vec!["guion-x T-1--PM-a--1: rojo".to_string()]
                } else {
                    Vec::new()
                },
                ms_regla: [("guion-x".to_string(), 7)].into(),
                ms_hijo: 5,
                ms_candado: 3,
                ..SalidaPaso::default()
            }
        }
    }

    impl Paso for PasoGuion {
        fn evento(&self) -> &'static str {
            "motor-avanzar"
        }
        fn pasar(&mut self, _inbox: &Path, _repo: &str, _ahora: f64, _cuando: &str) -> SalidaPaso {
            self.salida()
        }
        fn pasar_acotado(
            &mut self,
            _inbox: &Path,
            _repo: &str,
            _ahora: f64,
            _cuando: &str,
            _alcance: &relay_engine_servicio::novedades::Alcance,
        ) -> SalidaPaso {
            self.salida()
        }
    }

    /// A registered project whose only ticket is a seed (never launches).
    fn proyecto(dir: &Path, nombre: &str) -> (PathBuf, PathBuf) {
        let repo = dir.join(format!("{nombre}-repo"));
        let gestion = dir.join(format!("{nombre}-gestion"));
        std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
        std::fs::write(repo.join(".agent-relay/proyecto.toml"), "motor = true\n").unwrap();
        relay_core::testkit::repo::init(&repo).unwrap();
        let epic = gestion.join("epic-x");
        std::fs::create_dir_all(epic.join("tickets")).unwrap();
        std::fs::create_dir_all(gestion.join("inbox/.lanzar")).unwrap();
        std::fs::write(
            epic.join("STATUS.md"),
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
             |---|---|---|---|---|---|---|\n\
             | S-1 | pm/a |  | pending |  |  |  |\n",
        )
        .unwrap();
        std::fs::write(epic.join("tickets/S-1.md"), "# S-1\nestado: semilla\n").unwrap();
        let base = relay_log::conectar(&relay_log::ruta_db(&gestion.join("inbox"))).unwrap();
        // The day's low-disk notice counts as sent: on a machine under the
        // floor the pass would otherwise size the real home with `du`.
        let dia = &relay_core::fmt_cuando(AHORA)[..10];
        relay_log::buzon::reservar(&base, "claude", &format!("disco-bajo:{dia}")).unwrap();
        (repo, gestion)
    }

    #[test]
    fn one_pass_gathers_each_project_once() {
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        let proyectos: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|n| proyecto(tmp.path(), n))
            .collect();
        let registro: String = proyectos
            .iter()
            .map(|(r, g)| {
                format!(
                    "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                    r.display(),
                    g.display()
                )
            })
            .collect();
        std::fs::write(casa.join("proyectos.toml"), registro).unwrap();
        conteo::reiniciar();
        let mut runner = RunnerOk;
        let mut motor = crate::motor_real::PasoMotor {
            runner: &mut runner,
            relay: PathBuf::from("relay"),
            listadas: None,
        };
        let fuente: Vec<(f64, f64)> = Vec::new();
        let _ = tick(Tick {
            casa: &casa,
            ahora: AHORA as f64,
            scheduled_wait_s: 60.0,
            sin_latido_min: super::SIN_LATIDO_MIN,
            drenar: true,
            fuente: &fuente,
            avisos: &mut SinAvisos,
            relay_procesos: 0,
            relay_umbral: super::RELAY_PROCESOS_ALARMA,
            sleep_hold: None,
            reconciliar: None,
            motor: Some(&mut motor),
            tmp_roots: &[],
        });
        let cuentas: Vec<(usize, usize)> = proyectos
            .iter()
            .map(|(_, g)| (conteo::cuantas("leer", g), conteo::cuantas("mapa_orden", g)))
            .collect();
        eprintln!("gathers and order-map scans per project: {cuentas:?}");
        for (leidas, mapas) in cuentas {
            assert_eq!(leidas, 1, "one gather per project per pass");
            assert_eq!(mapas, 1, "one order-map scan per project per pass");
        }
    }

    /// PASADA-CUENTA-REAL: the full pass names its `respaldo` motive,
    /// counts a pass without effects as zero correct, and a failed rule
    /// as one failure named in the account, waits apart.
    #[test]
    fn full_pass_counts_real_effects_and_names_respaldo() {
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        let (repo, gestion) = proyecto(tmp.path(), "a");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                repo.display(),
                gestion.display()
            ),
        )
        .unwrap();
        let fuente: Vec<(f64, f64)> = Vec::new();
        let mut guion = PasoGuion {
            ok: 0,
            fallidos: 0,
            esperas: 0,
        };
        let correr = |guion: &mut PasoGuion| {
            tick(Tick {
                casa: &casa,
                ahora: AHORA as f64,
                scheduled_wait_s: 60.0,
                sin_latido_min: super::SIN_LATIDO_MIN,
                drenar: true,
                fuente: &fuente,
                avisos: &mut SinAvisos,
                relay_procesos: 0,
                relay_umbral: super::RELAY_PROCESOS_ALARMA,
                sleep_hold: None,
                reconciliar: None,
                motor: Some(guion),
                tmp_roots: &[],
            })
        };
        let sin_efectos = correr(&mut guion);
        assert_eq!(sin_efectos.motivo, "respaldo", "{sin_efectos:?}");
        assert_eq!(sin_efectos.efectos_ok, 0, "{sin_efectos:?}");
        assert_eq!(sin_efectos.efectos_fallidos, 0, "{sin_efectos:?}");

        guion.fallidos = 1;
        guion.esperas = 2;
        let reporte = correr(&mut guion);
        assert_eq!(reporte.efectos_fallidos, 1, "{reporte:?}");
        assert_eq!(reporte.esperas, 2, "{reporte:?}");
        assert!(
            reporte
                .fallos
                .iter()
                .any(|f| f.contains("guion-x") && f.contains("T-1--PM-a--1")),
            "the account names the failed rule: {:?}",
            reporte.fallos
        );
        assert_eq!(reporte.objetos, vec!["T-1".to_string()], "{reporte:?}");
        assert_eq!(reporte.ms_regla.get("guion-x"), Some(&7), "{reporte:?}");
        assert_eq!(reporte.ms_hijo, 5, "{reporte:?}");
        assert_eq!(reporte.ms_candado, 3, "{reporte:?}");
        assert!(
            !reporte.ms_proyecto.is_empty(),
            "per-project time is accounted: {reporte:?}"
        );
    }

    /// PASADA-CUENTA-REAL: an event-scoped pass names its `evento` motive
    /// and carries the same truthful account.
    #[test]
    fn event_scoped_pass_names_evento_motivo() {
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        let (repo, gestion) = proyecto(tmp.path(), "a");
        let novedad = relay_engine_servicio::novedades::Novedad {
            gestion: gestion.clone(),
            repo: repo.to_string_lossy().into_owned(),
            alcance: relay_engine_servicio::novedades::Alcance(["S-1".to_string()].into()),
        };
        let mut guion = PasoGuion {
            ok: 0,
            fallidos: 1,
            esperas: 0,
        };
        let reporte = tick_acotado(TickAcotado {
            casa: &casa,
            ahora: AHORA as f64,
            novedades: &[novedad],
            motivo: "evento",
            vence_objeto: None,
            avisos: &mut SinAvisos,
            reconciliar: None,
            motor: Some(&mut guion),
        });
        assert_eq!(reporte.motivo, "evento", "{reporte:?}");
        assert_eq!(reporte.efectos_fallidos, 1, "{reporte:?}");
        assert_eq!(reporte.efectos_ok, 0, "{reporte:?}");
    }

    /// VENCIMIENTO-ACOTADO (review round 1): an error of the scoped
    /// commitments ladder is not dropped — it is named in `motor.log` and
    /// in the pass account, and the pass still ends (no immediate retry).
    #[test]
    fn scoped_pass_logs_a_commitments_error_instead_of_dropping_it() {
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        let (repo, gestion) = proyecto(tmp.path(), "a");
        {
            let base = relay_log::conectar(&relay_log::ruta_db(&gestion.join("inbox"))).unwrap();
            relay_log::compromiso::abrir(
                &base,
                "PM-x",
                "M-1",
                "lanzador",
                "2026-01-01T00:00:00Z",
                Some("ticket:S-1"),
                1,
            )
            .unwrap();
            // `obtener` reads `cierre`; without the column the ladder
            // errors after `vencidos` has named the due row.
            base.execute_batch("ALTER TABLE compromiso RENAME COLUMN cierre TO cierre_x")
                .unwrap();
        }
        let novedad = relay_engine_servicio::novedades::Novedad {
            gestion: gestion.clone(),
            repo: repo.to_string_lossy().into_owned(),
            alcance: relay_engine_servicio::novedades::Alcance(["S-1".to_string()].into()),
        };
        let mut guion = PasoGuion {
            ok: 0,
            fallidos: 0,
            esperas: 0,
        };
        let reporte = tick_acotado(TickAcotado {
            casa: &casa,
            ahora: AHORA as f64,
            novedades: &[novedad],
            motivo: "vencimiento",
            vence_objeto: Some("ticket:S-1"),
            avisos: &mut SinAvisos,
            reconciliar: None,
            motor: Some(&mut guion),
        });
        assert!(
            reporte.fallos.iter().any(|f| f.contains("pasar_acotado")),
            "the account names the scoped ladder failure: {:?}",
            reporte.fallos
        );
        let log = std::fs::read_to_string(casa.join("motor.log")).unwrap_or_default();
        assert!(
            log.contains("pasar_acotado"),
            "motor.log names the scoped ladder failure: {log}"
        );
    }

    /// A write between two readers of one pass (a STATUS edit, a ticket
    /// file, a receipt row) gathers again; no write, no second gather.
    #[test]
    fn a_changed_input_gathers_again_within_the_pass() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, g) = proyecto(tmp.path(), "a");
        let entrada = relay_engine::proyeccion::armar::Entrada {
            gestion: &g,
            casa: None,
            ahora_min: None,
            estados: None,
        };
        conteo::reiniciar();
        let _pasada = relay_engine::proyeccion::diffs::Pasada::abrir();
        let primera = relay_engine::proyeccion::armar::lanzables(&entrada);
        let _ = relay_engine::proyeccion::armar::lanzables(&entrada);
        assert_eq!(conteo::cuantas("leer", &g), 1, "same inputs, one gather");
        std::fs::write(
            g.join("epic-x/STATUS.md"),
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
             |---|---|---|---|---|---|---|\n\
             | S-1 | pm/a |  | pending |  |  |  |\n\
             | S-2 | pm/a |  | pending |  |  |  |\n",
        )
        .unwrap();
        let segunda = relay_engine::proyeccion::armar::lanzables(&entrada);
        assert_eq!(
            conteo::cuantas("leer", &g),
            2,
            "a STATUS edit gathers again"
        );
        assert_eq!((primera.len(), segunda.len()), (1, 2));
        assert_eq!(conteo::cuantas("mapa_orden", &g), 1, "tickets unchanged");
        std::fs::write(g.join("epic-x/tickets/S-2.md"), "# S-2\nestado: semilla\n").unwrap();
        let tercera = relay_engine::proyeccion::armar::lanzables(&entrada);
        assert_eq!(
            conteo::cuantas("mapa_orden", &g),
            2,
            "a new ticket file rescans"
        );
        assert_eq!(conteo::cuantas("leer", &g), 3);
        let semilla = |filas: &[relay_engine::lanzables::evaluar::Fila]| {
            filas.iter().any(|f| {
                f.ticket == "S-2" && f.motivo.as_deref().is_some_and(|m| m.contains("semilla"))
            })
        };
        assert!(!semilla(&segunda) && semilla(&tercera), "{tercera:?}");
        let base = relay_log::conectar(&relay_log::ruta_db(&g.join("inbox"))).unwrap();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('S-2--PM-a--1', '{}', 'h', '.delivery', 't')",
            [],
        )
        .unwrap();
        let _ = relay_engine::proyeccion::armar::lanzables(&entrada);
        assert_eq!(
            conteo::cuantas("leer", &g),
            4,
            "a receipt row gathers again"
        );
        drop(_pasada);
        let _ = relay_engine::proyeccion::armar::lanzables(&entrada);
        assert_eq!(
            conteo::cuantas("leer", &g),
            5,
            "outside a pass every read gathers"
        );
    }

    /// LANZAMIENTOS-UNA-LECTURA: the readers of one pass (the gather, then a
    /// direct launch read like the motor rules make) share a single reading
    /// of the launch records; a launch written inside the pass renews it, so
    /// the next reader sees the new dev; outside the pass reads are fresh.
    #[test]
    fn one_pass_reads_launches_once_and_a_launch_renews() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, g) = proyecto(tmp.path(), "a");
        let inbox = g.join("inbox");
        let entrada = relay_engine::proyeccion::armar::Entrada {
            gestion: &g,
            casa: None,
            ahora_min: None,
            estados: None,
        };
        relay_log::reset_launch_read_counts();
        let _pasada = relay_engine::proyeccion::diffs::Pasada::abrir();
        let _ = relay_engine::proyeccion::armar::lanzables(&entrada);
        let _ = relay_log::launches_at(&inbox);
        let _ = relay_engine::proyeccion::armar::lanzables(&entrada);
        assert_eq!(
            relay_log::launch_read_count(&inbox),
            1,
            "one launch reading for the whole pass"
        );
        // A launch inside the pass: a receipt carrying a session.
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(\
             'S-1--PM-a--1', ?1, 'h-lanzamiento', '.delivery', '2026-12-01T00:00:00Z')",
            rusqlite::params![
                r#"{"id":"S-1--PM-a--1","ticket":"S-1","session":"sess-nuevo","status":"lanzado"}"#
            ],
        )
        .unwrap();
        drop(base);
        let entradas = relay_log::launches_at(&inbox);
        assert!(
            entradas
                .iter()
                .any(|e| e.get("session").and_then(|v| v.as_str()) == Some("sess-nuevo")),
            "the next reader sees the new dev: {entradas:?}"
        );
        assert_eq!(
            relay_log::launch_read_count(&inbox),
            2,
            "the launch renews the shared reading"
        );
        let _ = relay_log::launches_at(&inbox);
        assert_eq!(relay_log::launch_read_count(&inbox), 2);
        drop(_pasada);
        let _ = relay_log::launches_at(&inbox);
        assert_eq!(
            relay_log::launch_read_count(&inbox),
            3,
            "outside the pass every read is fresh"
        );
    }

    fn registro_en(casa: &Path, repo: &Path, gestion: &Path, pausada: bool) {
        let mut texto = format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            repo.display(),
            gestion.display()
        );
        if pausada {
            texto.push_str(&format!(
                "\n[[pausado]]\ngestion = '{}'\n",
                gestion.display()
            ));
        }
        std::fs::write(casa.join("proyectos.toml"), texto).unwrap();
    }

    fn correr_tick(casa: &Path) -> super::ReporteTick {
        let fuente: Vec<(f64, f64)> = Vec::new();
        tick(Tick {
            casa,
            ahora: AHORA as f64,
            scheduled_wait_s: 60.0,
            sin_latido_min: super::SIN_LATIDO_MIN,
            drenar: true,
            fuente: &fuente,
            avisos: &mut SinAvisos,
            relay_procesos: 0,
            relay_umbral: super::RELAY_PROCESOS_ALARMA,
            sleep_hold: None,
            reconciliar: None,
            motor: None,
            tmp_roots: &[],
        })
    }

    fn envejecer(ruta: &Path, dias_atras: i64) {
        let cuando = std::time::UNIX_EPOCH
            + std::time::Duration::from_secs((AHORA - dias_atras * 86_400) as u64);
        relay_core::fs::fijar_mtime(ruta, cuando).unwrap();
    }

    fn escribir_gate_log(gestion: &Path, nombre: &str, dias_atras: i64) -> PathBuf {
        let ruta = relay_gate::delivery::ruta_log(gestion, nombre);
        std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
        std::fs::write(&ruta, "log\n").unwrap();
        envejecer(&ruta, dias_atras);
        ruta
    }

    /// GATE-LOGS-14-DIAS point 1: the full pass deletes only the logs
    /// older than the named 14-day constant; subdirectories, symlinks
    /// and files outside `gate-logs/` stay.
    #[test]
    fn full_pass_deletes_gate_logs_older_than_14_days_only() {
        assert_eq!(super::GATE_LOGS_DIAS, 14);
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        let (repo, gestion) = proyecto(tmp.path(), "a");
        registro_en(&casa, &repo, &gestion, false);
        let viejo = escribir_gate_log(&gestion, "viejo.log", 15);
        let reciente = escribir_gate_log(&gestion, "reciente.log", 13);
        let subcarpeta = relay_gate::delivery::ruta_log(&gestion, "subcarpeta");
        std::fs::create_dir_all(&subcarpeta).unwrap();
        envejecer(&subcarpeta, 15);
        let fuera = gestion.join("fuera.log");
        std::fs::write(&fuera, "fuera\n").unwrap();
        envejecer(&fuera, 15);
        #[cfg(unix)]
        let (enlace, destino) = {
            let destino = gestion.join("destino.log");
            std::fs::write(&destino, "destino\n").unwrap();
            envejecer(&destino, 15);
            let enlace = relay_gate::delivery::ruta_log(&gestion, "enlace.log");
            std::os::unix::fs::symlink(&destino, &enlace).unwrap();
            (enlace, destino)
        };
        let _ = correr_tick(&casa);
        assert!(!viejo.exists(), "15-day log deleted by the pass");
        assert!(reciente.exists(), "13-day log kept by the pass");
        assert!(subcarpeta.is_dir(), "subdirectory kept");
        assert!(fuera.exists(), "file outside gate-logs kept");
        #[cfg(unix)]
        {
            assert!(destino.exists(), "symlink target kept");
            assert!(
                std::fs::symlink_metadata(&enlace)
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "symlink kept"
            );
        }
    }

    /// GATE-LOGS-14-DIAS point 2 (missing side): a gestion without the
    /// folder passes without error and the sweep counts 0.
    #[test]
    fn a_gestion_without_gate_logs_folder_passes_without_error() {
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        let (repo, gestion) = proyecto(tmp.path(), "a");
        registro_en(&casa, &repo, &gestion, false);
        assert!(!relay_gate::delivery::ruta_log(&gestion, "").exists());
        let reporte = correr_tick(&casa);
        assert_eq!(reporte.motivo, "respaldo", "{reporte:?}");
        assert_eq!(super::borrar_gate_logs_viejos(&gestion, AHORA as f64), 0);
    }

    /// GATE-LOGS-14-DIAS: a paused project deletes nothing.
    #[test]
    fn a_paused_project_deletes_no_gate_log() {
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        let (repo, gestion) = proyecto(tmp.path(), "a");
        registro_en(&casa, &repo, &gestion, true);
        let viejo = escribir_gate_log(&gestion, "viejo.log", 15);
        let _ = correr_tick(&casa);
        assert!(viejo.exists(), "paused project keeps its gate logs");
    }

    /// GATE-LOGS-14-DIAS point 4: a gate log that cannot be deleted
    /// (read-only folder) does not stop the pass — the next project is
    /// still swept in the same pass.
    #[cfg(unix)]
    #[test]
    fn an_undeletable_gate_log_does_not_stop_the_full_pass() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        let (repo_a, gestion_a) = proyecto(tmp.path(), "a");
        let (repo_b, gestion_b) = proyecto(tmp.path(), "b");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n\
                 [[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                repo_a.display(),
                gestion_a.display(),
                repo_b.display(),
                gestion_b.display()
            ),
        )
        .unwrap();
        let bloqueado = escribir_gate_log(&gestion_a, "bloqueado.log", 15);
        let dir_a = bloqueado.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&dir_a, std::fs::Permissions::from_mode(0o555)).unwrap();
        let borrable = escribir_gate_log(&gestion_b, "viejo.log", 15);
        let reporte = correr_tick(&casa);
        std::fs::set_permissions(&dir_a, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(bloqueado.exists(), "undeletable log stays");
        assert!(!borrable.exists(), "next project still swept");
        assert_eq!(reporte.proyectos.len(), 2, "{reporte:?}");
    }
}

#[cfg(test)]
mod forja_fuera_del_hilo {
    #![allow(clippy::unwrap_used)]
    //! MOTOR-PASADA-COMPARTIDA §2: a slow forge listing never holds a pass
    //! past its bound; the listing arrives as a fact for the next pass.

    use relay_engine_servicio::forja_memo::{ForjaFondo, ListadoForja};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn pull(n: u64) -> relay_git::PullResumida {
        relay_git::PullResumida {
            numero: n,
            rama: "r".into(),
            head: relay_core::ids::Sha::nuevo("a".repeat(40)).unwrap(),
            url: String::new(),
            titulo: String::new(),
            actualizada: String::new(),
        }
    }

    #[test]
    fn a_hung_listing_does_not_hold_the_pass_and_lands_next_pass() {
        let (soltar, espera) = mpsc::channel::<()>();
        let espera = Mutex::new(espera);
        let llamadas = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let contadas = Arc::clone(&llamadas);
        let fondo = ForjaFondo::nuevo(
            Box::new(move |_| {
                contadas.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // The forge hangs until the test lets it answer.
                let _ = espera.lock().unwrap().recv();
                Some(vec![pull(7)])
            }),
            Duration::from_millis(100),
        );
        // Pass 1: the listing hangs; the pass reads «unknown» within the
        // bound and every other reader of the pass shares that answer.
        let pasada = ListadoForja::con_fondo(Arc::clone(&fondo));
        let inicio = Instant::now();
        assert_eq!(pasada.de("/p", || unreachable!("inline")), None);
        assert_eq!(pasada.de("/p", || unreachable!("inline")), None);
        assert!(
            inicio.elapsed() < Duration::from_secs(2),
            "{:?}",
            inicio.elapsed()
        );
        // Pass 2 while it still hangs: no second listing starts.
        let pasada = ListadoForja::con_fondo(Arc::clone(&fondo));
        assert_eq!(pasada.de("/p", || unreachable!("inline")), None);
        assert_eq!(llamadas.load(std::sync::atomic::Ordering::SeqCst), 1);
        // The forge answers: the next pass sees the listing as a fact.
        soltar.send(()).unwrap();
        soltar.send(()).unwrap();
        // Each later pass waits its bound once; within a few the delivered
        // listing is there whatever the thread scheduling.
        let vista = (0..20).find_map(|_| {
            ListadoForja::con_fondo(Arc::clone(&fondo)).de("/p", || unreachable!("inline"))
        });
        assert_eq!(vista.map(|v| v[0].numero), Some(7));
    }

    #[test]
    fn a_prompt_listing_is_fresh_in_the_same_pass() {
        let fondo = ForjaFondo::nuevo(Box::new(|_| Some(vec![pull(3)])), Duration::from_secs(5));
        let pasada = ListadoForja::con_fondo(fondo);
        assert_eq!(
            pasada
                .de("/p", || unreachable!("inline"))
                .map(|v| v[0].numero),
            Some(3)
        );
    }
}
