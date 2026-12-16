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

use crate::instalacion::DIR_ESTADO;
use crate::plazos::{Accion, Arriendo, Plazo, Plazos};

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
    /// Wall time per phase (`alarmas`, `drenar`, `reconciliar`, `reglas`).
    pub ms: BTreeMap<String, u64>,
    /// Step effects applied without error.
    pub efectos_ok: u32,
    /// Step effects that failed (each logged once).
    pub efectos_fallidos: u32,
    /// Step effects skipped by the failure memory.
    pub efectos_omitidos: u32,
}

/// Whole milliseconds of a duration, saturating.
fn ms_totales(duracion: Duration) -> u64 {
    duracion.as_millis().min(u128::from(u64::MAX)) as u64
}

/// Tick knobs.
pub struct Tick<'a> {
    /// `~/.agent-relay` (or `AGENT_RELAY_DIR`, resolved by the caller).
    pub casa: &'a Path,
    /// Simulated or real now, epoch seconds.
    pub ahora: f64,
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
    /// Legacy pass (`relay barrido --pass`); `None` skips the step.
    pub legacy: Option<crate::legacy_pass::LegacyPass<'a>>,
    /// Receipts already in main; `None` skips the step.
    pub reconciliar: Option<&'a mut dyn crate::reconciliar::Paso>,
    /// Motor rules: integrate, register, resume; `None` skips.
    pub motor: Option<&'a mut dyn crate::reconciliar::Paso>,
}

/// Motor state dir of a gestion (`<gestion>/.sesiones/motor`).
fn dir_estado(gestion: &str) -> PathBuf {
    Path::new(gestion).join(".sesiones").join(DIR_ESTADO)
}

/// Atomic best-effort JSON write; a failure never stops the tick.
fn guardar_json(camino: &Path, texto: &str) {
    if let Some(padre) = camino.parent() {
        if std::fs::create_dir_all(padre).is_err() {
            return;
        }
    }
    let tmp = camino.with_extension("tmp");
    if std::fs::write(&tmp, texto).is_ok() {
        let _ = std::fs::rename(&tmp, camino);
    }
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
/// guards both ways; every keep is reported with its reason, and newly
/// kept worktrees also notify their owning PM once.
fn poda_finales(raiz: &Path, repo: &str, ahora: f64) -> crate::recursos::PruneOutcome {
    let puerto = crate::recursos::puerto_real(raiz);
    crate::recursos::prune_finals(
        raiz,
        Path::new(repo),
        &relay_git::arbol::GitCli,
        Some(&puerto),
        ahora,
        crate::recursos::PRUNE_PASS_CAP,
    )
}

/// Routes a prune outcome: lines to `motor.log`, kept-worktree notices to
/// their owning PM.
fn informar_poda(
    salida: &crate::recursos::PruneOutcome,
    raiz: &Path,
    avisos: &mut dyn Avisar,
    cuando: &str,
    reporte: &mut ReporteTick,
) -> Vec<String> {
    for aviso in &salida.notices {
        avisos.avisar(
            raiz,
            &aviso.pm,
            &aviso.ticket,
            Some("motor-poda"),
            &aviso.text,
            cuando,
        );
        reporte.alarmas += 1;
    }
    salida.lines.clone()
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
            || !crate::lanzador::elegir::cola_pendiente(&raiz).is_empty()
            || !crate::lanzador::vivos::vivos_en(&raiz, &|_| None).is_empty()
    })
}

/// Last heartbeat epoch, or 0 without one.
fn ultimo_latido(estado: &Path) -> f64 {
    let texto = std::fs::read_to_string(estado.join("latido.json")).unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&texto)
        .ok()
        .and_then(|v| v.get("ts")?.as_f64())
        .unwrap_or(0.0)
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
    guardar_json(
        &estado.join("alarma.json"),
        &serde_json::json!({"avisada": abierta}).to_string(),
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
    guardar_json(
        &tormenta_path(casa),
        &serde_json::json!({"avisada": abierta}).to_string(),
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
    use nix::sys::signal::{kill, Signal};
    use nix::unistd::Pid;
    let _ = kill(Pid::from_raw(pid), Signal::SIGTERM);
}

/// One pass over every registered project.
pub fn tick(cfg: Tick<'_>) -> ReporteTick {
    let Tick {
        casa,
        ahora,
        sin_latido_min,
        drenar,
        fuente,
        avisos,
        relay_procesos,
        relay_umbral,
        sleep_hold,
        legacy,
        mut reconciliar,
        mut motor,
    } = cfg;
    let mut reporte = ReporteTick::default();
    let inicio = Instant::now();
    let mut ms_drenar = Duration::ZERO;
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
    if let Some(max) = crate::lanzador::cupo_maquina::cache_cap_bytes(casa) {
        let proyectos: Vec<(PathBuf, PathBuf)> = registro
            .lista()
            .iter()
            .map(|e| (PathBuf::from(&e.repo), PathBuf::from(&e.gestion)))
            .collect();
        let lineas = crate::recursos::trim_build_caches(
            max,
            crate::lanzador::cupo_maquina::cache_candidates(&proyectos),
        );
        anotar_log(casa, &lineas);
    }
    // Orphan build dirs in the machine temp roots (TMP-HUERFANOS): tagged
    // dirs older than the machine threshold with no holder go whole, once
    // per tick, machine-wide like the cache trim above.
    {
        let proyectos: Vec<(PathBuf, PathBuf)> = registro
            .lista()
            .iter()
            .map(|e| (PathBuf::from(&e.repo), PathBuf::from(&e.gestion)))
            .collect();
        let lineas = crate::recursos::prune_tmp_orphans(casa, &proyectos);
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
    // hidden span, so no expired alarm fires for hours nobody could serve.
    {
        let cubierto: f64 =
            relay_core::reloj::recortar(&fuente.intervalos(ultimo, ahora), ultimo, ahora)
                .iter()
                .map(|(ini, fin)| fin - ini)
                .sum();
        if let Some(tramo) =
            relay_core::wake::suspend_span(ultimo, ahora, cubierto, relay_core::wake::SLEEP_GAP_MIN)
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
        let nombre = nombre_proyecto(&entrada.repo);
        reporte.proyectos.push(nombre.clone());
        let estado = dir_estado(&entrada.gestion);
        let po = relay_config::po_que_mergea(&entrada.repo);
        let raiz = raiz_inbox(Path::new(&entrada.gestion));
        let ticket = format!("motor-{nombre}");
        // 1-2. Silent-machine alarm first (over the *previous* heartbeat),
        // then the heartbeat of this pass.
        let marca_alarmas = Instant::now();
        let previo = ultimo_latido(&estado);
        let min = latido_min(&entrada.repo, sin_latido_min);
        let callado = ahora - previo > min as f64 * 60.0;
        if callado {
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
        guardar_json(
            &estado.join("latido.json"),
            &serde_json::json!({"ts": ahora}).to_string(),
        );
        reporte.latidos += 1;
        ms_alarmas += marca_alarmas.elapsed();
        // 3. Outbox drain, best-effort: a missing database is not an error.
        let marca_drenar = Instant::now();
        if drenar {
            let ruta = relay_log::ruta_db(&raiz);
            if ruta.is_file() {
                if let Ok(base) = relay_log::conectar(&ruta) {
                    let efectos = crate::efectos_motor::EfectosMotor::new(&raiz);
                    let terminado = |de: &str| crate::destinatario_envio::dev_terminado(&raiz, de);
                    let _ = relay_avisos::drenar::pasar(
                        &base,
                        &raiz,
                        ahora as i64,
                        &efectos,
                        &terminado,
                    );
                    // 3a. Stuck tickets become obligations (EVENTOS-TRABADOS).
                    let mut lineas = crate::trabados_pase::pasar_si_toca(
                        &base,
                        &raiz,
                        Some(casa),
                        ahora as i64,
                        &cuando,
                        &efectos,
                    );
                    // 3b. Terminal requests whose worktree outlived the
                    // transition effect (live session at the time) free it
                    // once the guards allow, and the orphan sweep retires
                    // managed worktrees no receipt reaches any more — one
                    // shared cap per pass, keeps notified to their PM once.
                    lineas.extend(informar_poda(
                        &poda_finales(&raiz, &entrada.repo, ahora),
                        &raiz,
                        &mut *avisos,
                        &cuando,
                        &mut reporte,
                    ));
                    // 3c. PR preview waits: poll the deploy status, tell the
                    // PO once the preview is ready (PREVIEW-LISTA-AVISA).
                    lineas.extend(crate::preview_espera::pasar(
                        &raiz,
                        ahora as i64,
                        &cuando,
                        &relay_git::github::GhCli,
                        &mut *avisos,
                    ));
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
        let listadas = crate::forja_memo::ListadoForja::compartido();
        for paso in [reconciliar.as_deref_mut(), motor.as_deref_mut()]
            .into_iter()
            .flatten()
        {
            paso.forja_compartida(std::rc::Rc::clone(&listadas));
            let marca_paso = Instant::now();
            let salida = paso.pasar(&raiz, &entrada.repo, ahora, &cuando);
            match paso.evento() {
                "motor-avanzar" => ms_reglas += marca_paso.elapsed(),
                _ => ms_reconciliar += marca_paso.elapsed(),
            }
            reporte.efectos_ok += salida.ok;
            reporte.efectos_fallidos += salida.fallidos;
            reporte.efectos_omitidos += salida.omitidos;
            let (salidas, pendientes) = (salida.lineas, salida.avisos);
            if !salidas.is_empty() {
                use std::io::Write;
                if let Ok(mut log) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(casa.join("motor.log"))
                {
                    let _ = writeln!(log, "{}", salidas.join("\n"));
                }
            }
            let evento = paso.evento();
            for (buzon, ticket, texto) in pendientes {
                avisos.avisar(&raiz, &buzon, &ticket, Some(evento), &texto, &cuando);
                reporte.alarmas += 1;
            }
        }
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
            if id.ends_with(crate::lanzador::reintento::REINTENTO_PLAZO) {
                if matches!(accion, Accion::Vence(_)) {
                    crate::lanzador::reintento::al_vencer(&id);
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
    }
    // Paused projects (PODA-PAREJA point 4): no heartbeat, no rules and no
    // launch, but the prune of final receipts still runs — freeing disk is
    // exactly what a paused project needs from the motor.
    for entrada in &pausadas {
        let raiz = raiz_inbox(Path::new(&entrada.gestion));
        let salida = poda_finales(&raiz, &entrada.repo, ahora);
        let lineas = informar_poda(&salida, &raiz, &mut *avisos, &cuando, &mut reporte);
        anotar_log(casa, &lineas);
    }
    let _ = plazos.guardar(&casa.join(DIR_ESTADO).join("plazos.json"));
    guardar_json(&ultimo_path, &serde_json::json!({"ts": ahora}).to_string());
    if let (Some(primera), Some(paso)) = (validas.first(), legacy) {
        let po = relay_config::po_que_mergea(&primera.repo);
        let raiz = raiz_inbox(Path::new(&primera.gestion));
        let ticket = format!("motor-{}", nombre_proyecto(&primera.repo));
        let mut avisa = |evento: &str, texto: &str| {
            avisos.avisar(&raiz, &po, &ticket, Some(evento), texto, &cuando);
        };
        reporte.alarmas += crate::legacy_pass::run_step(
            paso.runner,
            &paso.argv,
            paso.timeout_secs,
            &casa.join("motor.log"),
            &casa.join(DIR_ESTADO).join(crate::legacy_pass::LEGACY_LATCH),
            &mut avisa,
        );
    }
    reporte.dur_ms = ms_totales(inicio.elapsed());
    reporte.ms = BTreeMap::from([
        ("alarmas".to_string(), ms_totales(ms_alarmas)),
        ("drenar".to_string(), ms_totales(ms_drenar)),
        ("reconciliar".to_string(), ms_totales(ms_reconciliar)),
        ("reglas".to_string(), ms_totales(ms_reglas)),
    ]);
    reporte.proyectos.sort();
    reporte.proyectos.dedup();
    reporte
}

/// Owner pid re-read from the lease file at escalation time.
fn plazos_dueno(id: &str) -> Option<i32> {
    Arriendo::leer(Path::new(id)).map(|a| a.pid)
}
