//! `relay motor`: the sleep-discounted deadline daemon.
//!
//! `motor` runs the loop under launchd; `motor tick` runs one pass;
//! `motor instalar --seco` prints the single per-machine plist without
//! writing.

use relay_core::entorno::{Entorno, Sistema};
use relay_core::reloj::FuenteReposo;
use relay_engine_base::instalacion;
use relay_engine_motor::daemon::{self, Avisar, Tick};
use relay_notify::mailbox::{Mailbox, SendRequest};
use std::path::{Path, PathBuf};

/// Live alarm sink: through the same mailbox path as `relay inbox send`.
struct Buzon;

impl Avisar for Buzon {
    fn avisar(
        &mut self,
        raiz_inbox: &Path,
        po: &str,
        ticket: &str,
        evento: Option<&str>,
        texto: &str,
        cuando: &str,
    ) {
        // A system sender wakes only through the class mark.
        let texto = relay_avisos::ruteo::marcado(texto);
        let request = SendRequest {
            sender: REMITENTE,
            text: &texto,
            when: cuando,
            ticket,
            event: evento,
        };
        match Mailbox::new(raiz_inbox, po).and_then(|b| b.send(&request)) {
            Ok(enviado) => {
                if !enviado.duplicated && relay_avisos::ruteo::despierta(&texto, REMITENTE) {
                    if let Some(exe) = relay_core::entorno::exe_actual() {
                        relay_engine::avisos_real::despertar_buzon(&exe, raiz_inbox, po);
                    }
                }
            }
            Err(e) => eprintln!("relay motor: no avisa a {po} ({e})"),
        }
    }
}

/// Sender of every engine notice (a system sender: it wakes by class).
const REMITENTE: &str = "motor";

fn casa_de(args: &[String]) -> PathBuf {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--casa" && i + 1 < args.len() {
            return PathBuf::from(&args[i + 1]);
        }
        i += 1;
    }
    if let Some(dir) = relay_core::entorno::casa_de_entorno(&Sistema) {
        return dir;
    }
    let home = Sistema.var("HOME").unwrap_or_default();
    Path::new(&home).join(".agent-relay")
}

fn cada_s(args: &[String]) -> u64 {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--cada" && i + 1 < args.len() {
            if let Ok(n) = args[i + 1].parse::<u64>() {
                if n > 0 {
                    return n;
                }
            }
        }
        i += 1;
    }
    600
}

/// Usage of the command, printed by `--help`/`-h` (stdout, exit 0) and
/// by unknown flags or subcommands (stderr, exit 2). Printing it never
/// touches the casa: no lock, no start, no side effect.
pub(crate) const USO: &str =
    "uso: relay motor [run] [tick] [instalar --seco] [desinstalar] [--casa DIR]";

/// First-argument dispatch, pure so tests pin it: only `Correr` and `Paso`
/// touch the casa. Any dash flag other than help is a usage error, never a
/// start (2026-12-15: `motor --help` ran a second motor for 5.5 h).
#[derive(Debug, PartialEq)]
pub(crate) enum Destino {
    /// The loop: `run`, or no arguments (what launchd runs).
    Correr,
    /// One pass: `tick`.
    Paso,
    /// `instalar` / `install`.
    Instalar,
    /// `desinstalar` / `uninstall`.
    Desinstalar,
    /// `--help` / `-h`.
    Ayuda,
    /// Unknown flag or subcommand, with its exit code and detail.
    Uso { codigo: i32, detalle: String },
}

pub(crate) fn destino(primero: Option<&str>) -> Destino {
    match primero {
        Some("tick") => Destino::Paso,
        Some("instalar") | Some("install") => Destino::Instalar,
        Some("desinstalar") | Some("uninstall") => Destino::Desinstalar,
        Some("run") | None => Destino::Correr,
        Some("--help") | Some("-h") => Destino::Ayuda,
        Some(flag) if flag.starts_with('-') => Destino::Uso {
            codigo: 2,
            detalle: format!("flag desconocido ({flag})"),
        },
        Some(otro) => Destino::Uso {
            codigo: 2,
            detalle: format!("subcomando desconocido ({otro})"),
        },
    }
}

/// Exclusive per-casa motor lock (`<casa>/motor.lock`), taken through the
/// `relay-core` lock primitive. The open file lives as long as the guard,
/// so the OS frees the lock when the process dies, even on crash.
///
/// The holder's pid lives in `<casa>/motor.pid`, not inside the locked
/// file: Windows locks are mandatory, so another motor could not even
/// read the pid out of the file it is waiting on.
#[derive(Debug)]
struct CandadoMotor {
    _archivo: std::fs::File,
}

impl CandadoMotor {
    /// Non-blocking take. `Err` names the live pid when another motor
    /// already holds the casa.
    fn abrir_candado(casa: &Path) -> Result<Self, String> {
        if let Err(e) = std::fs::create_dir_all(casa) {
            return Err(format!("relay motor: no crea {} ({e})", casa.display()));
        }
        let ruta = casa.join("motor.lock");
        let archivo = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&ruta)
            .map_err(|e| format!("relay motor: no abre {} ({e})", ruta.display()))?;
        if relay_core::fs::try_acquire(&archivo).is_err() {
            let pid = std::fs::read_to_string(casa.join("motor.pid"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let pid = if pid.is_empty() {
                "desconocido".to_string()
            } else {
                pid
            };
            return Err(format!(
                "relay motor: otro motor vive en {} (pid {pid})",
                casa.display()
            ));
        }
        // Claim the pid file so the next contender names us. The write
        // races a contender's read (it may see the previous pid or an
        // empty file); the lock itself never races.
        let _ = std::fs::write(casa.join("motor.pid"), std::process::id().to_string());
        Ok(Self { _archivo: archivo })
    }
}

/// MAPA-PREPARAR §3: hourly review of every registered project's
/// `[mapa] preparar` entries — a stat per entry on each tick, the
/// initialization command only when one is missing and the last
/// attempt is over an hour old (the engine's `preparar_si_toca`).
/// Fail-open: an unreadable project or config is skipped silently.
fn preparar_mapa(casa: &Path) {
    let dir = crate::mapa::dir_estado();
    let ahora = relay_core::entorno::epoch_now() as u64;
    for entrada in instalacion::proyectos_de(casa) {
        let Some(repo) = entrada.get("repo") else {
            continue;
        };
        let proyecto = Path::new(repo);
        let Ok(cfg) = relay_config::proyecto::leer(proyecto) else {
            continue;
        };
        let Some(mapa) = cfg.mapa.as_ref() else {
            continue;
        };
        if mapa.preparar.is_empty() {
            continue;
        }
        let _ = relay_engine_lanzador::mapa::preparar_si_toca(Some(mapa), proyecto, &dir, ahora);
    }
}

/// Marker migration at install and motor start, before any pass reads a
/// worktree marker: worktrees marked with the old name become visible to
/// the readers again. Idempotent; a project that fails is warned about
/// and skipped, never stops the others.
fn migrar_marcas(casa: &Path) {
    for entrada in instalacion::proyectos_de(casa) {
        let Some(repo) = entrada.get("repo") else {
            continue;
        };
        if let Err(e) = relay_request::worktree_marca::migrar_marca(Path::new(repo)) {
            eprintln!("relay motor: migración de marca en {repo} ({e})");
        }
    }
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    match destino(args.first().map(String::as_str)) {
        Destino::Paso => {
            let casa = casa_de(&args[1..]);
            let _candado = match CandadoMotor::abrir_candado(&casa) {
                Ok(candado) => candado,
                Err(detalle) => {
                    eprintln!("{detalle}");
                    return 1;
                }
            };
            migrar_marcas(&casa);
            let ahora = relay_core::entorno::epoch_now();
            let fuente = fuente_paso(&casa);
            let mut buzon = Buzon;
            let (relay_procesos, relay_umbral) = recursos_paso(&casa);
            let exe = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
            let mut runner_rec = relay_engine_servicio::child_runner::LiveRunner;
            let mut memoria = relay_engine_motor::reconciliar::MemoriaFallos::nuevo();
            let mut paso = relay_engine_motor::reconciliar::PasoReal {
                runner: &mut runner_rec,
                relay: exe.clone(),
                memoria: &mut memoria,
                omitidos: 0,
                listadas: None,
            };
            let mut runner_motor = relay_engine_servicio::child_runner::LiveRunner;
            let mut reglas = relay_engine_motor::motor_real::PasoMotor {
                runner: &mut runner_motor,
                relay: exe,
                listadas: None,
            };
            let mut hold = relay_core::wake::FileHold::for_casa(&casa);
            let reporte = daemon::tick(Tick {
                casa: &casa,
                ahora,
                scheduled_wait_s: cada_s(&args[1..]) as f64,
                sin_latido_min: daemon::SIN_LATIDO_MIN,
                drenar: true,
                fuente: &fuente,
                avisos: &mut buzon,
                relay_procesos,
                relay_umbral,
                sleep_hold: Some(&mut hold),
                reconciliar: Some(&mut paso),
                motor: Some(&mut reglas),
                tmp_roots: &relay_core::fs::temp_roots(),
            });
            preparar_mapa(&casa);
            println!(
                "tick: {} proyectos, {} latidos, {} alarmas",
                reporte.proyectos.len(),
                reporte.latidos,
                reporte.alarmas
            );
            0
        }
        Destino::Instalar => {
            let resto = &args[1..];
            let casa = casa_de(resto);
            let binario = relay_core::entorno::exe_actual()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "relay".to_string());
            let path_gate = Sistema.var("PATH").unwrap_or_default();
            let home = PathBuf::from(Sistema.var("HOME").unwrap_or_default());
            // One resolution for --seco and the real install: the new env
            // var, else the value the installed plist/unit already carries
            // (under either name), written with the new name.
            let self_hosted = instalacion::self_hosted_para_instalar(
                &home,
                Sistema.var("AGENT_RELAY_SELF_HOSTED").as_deref(),
            );
            if resto.iter().any(|a| a == "--seco") {
                #[cfg(target_os = "linux")]
                crate::motor_install::print_unit(
                    &home,
                    &instalacion::motor_spec(
                        &binario,
                        &casa.to_string_lossy(),
                        &path_gate,
                        &self_hosted,
                    ),
                );
                #[cfg(not(target_os = "linux"))]
                {
                    let plan = instalacion::install_plan(
                        &home,
                        &binario,
                        &casa.to_string_lossy(),
                        &path_gate,
                        &self_hosted,
                        resto.iter().any(|a| a == "--retirar-fondo"),
                    );
                    crate::motor_install::print_plan(&plan);
                }
                let _ = instalacion::proyectos_de(&casa);
                return 0;
            }
            let spec = instalacion::motor_spec(
                &binario,
                &casa.to_string_lossy(),
                &path_gate,
                &self_hosted,
            );
            // Before the service loads: the motor this install starts must
            // already see every worktree under the new marker name.
            migrar_marcas(&casa);
            crate::motor_install::execute(&spec, resto.iter().any(|a| a == "--retirar-fondo"))
        }
        Destino::Desinstalar => {
            let resto = &args[1..];
            let casa = casa_de(resto);
            let binario = relay_core::entorno::exe_actual()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "relay".to_string());
            let home = PathBuf::from(Sistema.var("HOME").unwrap_or_default());
            let self_hosted = instalacion::self_hosted_para_instalar(
                &home,
                Sistema.var("AGENT_RELAY_SELF_HOSTED").as_deref(),
            );
            let spec = instalacion::motor_spec(
                &binario,
                &casa.to_string_lossy(),
                &Sistema.var("PATH").unwrap_or_default(),
                &self_hosted,
            );
            if resto.iter().any(|a| a == "--seco") {
                println!("remove {}", spec.label);
                return 0;
            }
            crate::motor_install::execute_uninstall(&spec)
        }
        Destino::Correr => correr(&casa_de(args), cada_s(args)),
        Destino::Ayuda => {
            println!("{USO}");
            0
        }
        Destino::Uso { codigo, detalle } => {
            eprintln!("{USO}\nrelay motor: {detalle}");
            codigo
        }
    }
}

/// Sleep source of the pass: `sysctl` fast path, else fresh `pmset`.
fn fuente_paso(casa: &Path) -> FuentePaso {
    let cache = raiz_cache(casa);
    let actual = waketime();
    let guardado =
        relay_log::estado::leer(&cache, relay_engine_servicio::reposo_macos::CLAVE_CACHE)
            .and_then(|texto| relay_engine_servicio::reposo_macos::cache_de(&texto));
    if let (Some(actual), Some((wake, pares))) = (actual.clone(), &guardado) {
        if *wake == actual {
            return FuentePaso {
                pares: pares.clone(),
            };
        }
    }
    let pares = pmset()
        .map(|texto| relay_engine_servicio::reposo_macos::parse_log(&texto))
        .unwrap_or_default();
    let (recientes, refrescar) = relay_engine_servicio::reposo_macos::seleccionar(
        actual.as_deref(),
        guardado,
        pares,
        relay_core::entorno::epoch_now(),
    );
    if refrescar {
        if let Some(wake) = actual {
            let _ = relay_log::estado::guardar(
                &cache,
                relay_engine_servicio::reposo_macos::CLAVE_CACHE,
                &relay_engine_servicio::reposo_macos::valor_cache(&wake, &recientes),
            );
        }
    }
    FuentePaso { pares: recientes }
}

fn raiz_cache(casa: &Path) -> PathBuf {
    // The cache is per machine: the first registered gestion owns the row
    // in its `eventos.db`; without a registered gestion the casa does.
    relay_config::leer_registro(&casa.join("proyectos.toml"))
        .ok()
        .and_then(|r| {
            r.lista()
                .into_iter()
                .next()
                .map(|e| PathBuf::from(&e.gestion))
        })
        .unwrap_or_else(|| casa.to_path_buf())
}

fn waketime() -> Option<String> {
    let salida = std::process::Command::new("sysctl")
        .args(["-n", "kern.waketime"])
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    relay_core::tiempo::waketime_de(&String::from_utf8_lossy(&salida.stdout))
}

fn pmset() -> Option<String> {
    let salida = std::process::Command::new("pmset")
        .args(["-g", "log"])
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&salida.stdout).into_owned())
}

/// Storm inputs of the pass: live `relay` processes plus the alarm floor.
///
/// One bounded snapshot; the floor comes from the first registered
/// project's config, defaulting to [`daemon::RELAY_PROCESOS_ALARMA`].
fn recursos_paso(casa: &Path) -> (usize, usize) {
    let comandos: Vec<String> = relay_core::proceso::listar()
        .map(|tabla| {
            tabla
                .iter()
                .map(relay_core::proceso::ProcesoInfo::command_line)
                .collect()
        })
        .unwrap_or_default();
    let lineas: Vec<&str> = comandos.iter().map(String::as_str).collect();
    let n = relay_engine_base::ops::contar_relay(&lineas);
    let umbral = relay_engine_base::instalacion::proyectos_de(casa)
        .into_iter()
        .find_map(|entrada| entrada.get("repo").cloned())
        .and_then(|repo| relay_config::leer(Path::new(&repo)).ok())
        .map(|cfg| cfg.topes.relay_procesos_alarma as usize)
        .unwrap_or(daemon::RELAY_PROCESOS_ALARMA);
    (n, umbral)
}

/// Memoized sleep of the pass.
struct FuentePaso {
    pares: Vec<(f64, f64)>,
}

impl FuenteReposo for FuentePaso {
    fn intervalos(&self, _desde: f64, _hasta: f64) -> Vec<(f64, f64)> {
        self.pares.clone()
    }
}

/// The loop under launchd: self-update, one pass, sleep.
fn correr(casa: &Path, cada: u64) -> i32 {
    // One motor per casa: the open file below lives for the whole loop, so
    // the OS frees the lock when this process dies, even on crash. A second
    // `run` on the same casa exits here without one pass.
    let _candado = match CandadoMotor::abrir_candado(casa) {
        Ok(candado) => candado,
        Err(detalle) => {
            eprintln!("{detalle}");
            return 1;
        }
    };
    // A binary swapped in place reaches the loop here first: rename the
    // old markers before the first pass reads any worktree.
    migrar_marcas(casa);
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("relay motor: sin runtime ({e})");
            return 1;
        }
    };
    // Children of the image this one replaced: nobody waits for them now.
    relay_core::proceso::adopt_children();
    // Forge listings leave the motor thread: a slow `gh` no longer holds
    // the scoped passes behind it (MOTOR-PASADA-COMPARTIDA).
    relay_engine_servicio::forja_memo::activar_fondo();
    rt.block_on(async move {
        let exe = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
        let propio = relay_engine_servicio::autoexec::hash_de(&exe).unwrap_or_default();
        let mut memoria = relay_engine_motor::reconciliar::MemoriaFallos::nuevo();
        let mut cursores = relay_engine_servicio::novedades::Cursores::nuevo();
        // Object of an expiry no scoped pass can name (no `ticket:`
        // object): the next full pass runs as `vencimiento` for it.
        // Named expiries run their own scoped pass below
        // (VENCIMIENTO-ACOTADO) and never reach this.
        let mut vencimiento_sig: Option<String> = None;
        // REINTENTO-A-SU-HORA: retry ends already woken in a wait, by
        // inbox and raw `fin`; a launcher refusal writes a new end, which
        // is a new key and wakes again — the same end never twice.
        let mut reintento_disparados: std::collections::BTreeSet<(PathBuf, u64)> =
            std::collections::BTreeSet::new();
        loop {
            if relay_engine_servicio::autoexec::debe_autoexec(&exe, &propio) {
                let casa_s = casa.to_string_lossy();
                let args = ["motor", "run", "--casa", casa_s.as_ref()];
                let e = relay_core::proceso::reemplazar(&exe, &args);
                if e.kind() == std::io::ErrorKind::Unsupported {
                    eprintln!("relay motor: binario nuevo, saliendo para actualizar");
                    return 0;
                }
                eprintln!("relay motor: no re-ejecuta ({e})");
                return 1;
            }
            let ahora = relay_core::entorno::epoch_now();
            let fuente = fuente_paso(casa);
            let mut buzon = Buzon;
            let (relay_procesos, relay_umbral) = recursos_paso(casa);
            let mut runner_rec = relay_engine_servicio::child_runner::LiveRunner;
            let mut paso = relay_engine_motor::reconciliar::PasoReal {
                runner: &mut runner_rec,
                relay: exe.clone(),
                memoria: &mut memoria,
                omitidos: 0,
                listadas: None,
            };
            let mut runner_motor = relay_engine_servicio::child_runner::LiveRunner;
            let mut reglas = relay_engine_motor::motor_real::PasoMotor {
                runner: &mut runner_motor,
                relay: exe.clone(),
                listadas: None,
            };
            // The full pass covers every event so far: the scoped passes
            // below start from here (MOTOR-SIN-PASADA T1).
            cursores.al_dia(casa);
            let inicio = std::time::Instant::now();
            let mut hold = relay_core::wake::FileHold::for_casa(casa);
            let mut reporte = daemon::tick(Tick {
                casa,
                ahora,
                scheduled_wait_s: cada as f64,
                sin_latido_min: daemon::SIN_LATIDO_MIN,
                drenar: true,
                fuente: &fuente,
                avisos: &mut buzon,
                relay_procesos,
                relay_umbral,
                sleep_hold: Some(&mut hold),
                reconciliar: Some(&mut paso),
                motor: Some(&mut reglas),
                tmp_roots: &relay_core::fs::temp_roots(),
            });
            if let Some(objeto) = vencimiento_sig.take() {
                reporte.motivo = "vencimiento".to_string();
                reporte.vence_objeto = Some(objeto);
            }
            preparar_mapa(casa);
            let linea = serde_json::json!({
                "ts": relay_core::tiempo::instante_de(ahora),
                "motivo": reporte.motivo,
                "objeto": reporte.vence_objeto,
                "dur_ms": inicio.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                "ms": reporte.ms,
                "cpu_ms": reporte.cpu_ms,
                "ms_regla": reporte.ms_regla,
                "ms_proyecto": reporte.ms_proyecto,
                "ms_hijo": reporte.ms_hijo,
                "ms_candado": reporte.ms_candado,
                "efectos_ok": reporte.efectos_ok,
                "efectos_fallidos": reporte.efectos_fallidos,
                "efectos_omitidos": reporte.efectos_omitidos,
                "esperas": reporte.esperas,
                "fallos": reporte.fallos,
                "solo_completa": solo_completa(&reporte.objetos, reporte.vence_objeto.as_deref()),
                "proyectos": reporte.proyectos,
                "alarmas": reporte.alarmas,
            });
            if let Ok(mut log) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(casa.join("motor.log"))
            {
                use std::io::Write as _;
                let _ = writeln!(log, "{linea}");
            }
            instalacion::recortar_log(&casa.join("motor.log"), instalacion::TOPE_LOG);
            // MOTOR-SIN-PASADA T1: until the next full pass, wake on order
            // events. A look is one rowid range scan per project; only a
            // project with new order events runs a pass, scoped to the
            // tickets they name.
            let fin = std::time::Instant::now() + std::time::Duration::from_secs(cada);
            // Each due object is looked at at most once in this wait: a
            // scoped pass that did not take it out of due (skipped, or its
            // ladder errored) would otherwise be handed the same earliest
            // object forever and spin here, never reaching the events or
            // the periodic full pass that owns it as fallback.
            let mut vistos: std::collections::BTreeSet<(PathBuf, String)> =
                std::collections::BTreeSet::new();
            while std::time::Instant::now() < fin {
                tokio::time::sleep(SONDEO).await;
                // MOTOR-TIEMPO-DATOS: the next wake-up is `min(vence_ts)`.
                // `drenar` leaves no open row with `vence_ts` in the past, so
                // a due row wakes the pass once and then moves on.
                let ahora_s = relay_core::entorno::epoch_now() as i64;
                // VENCIMIENTO-ACOTADO: an expired term wakes a scoped pass
                // over its own project and ticket, by the same path as an
                // order event — never a full pass over every project. The
                // periodic full pass (`respaldo`, every `cada`) remains the
                // only full pass. An expiry whose object names no ticket
                // keeps the old full-pass wake as its only fallback.
                while let Some(v) = cursores.vencido(casa, ahora_s) {
                    if !vistos.insert((v.gestion.clone(), v.objeto.clone())) {
                        // Already looked at in this wait and still the
                        // earliest due: leave it to the periodic full
                        // pass and move on to the events below.
                        break;
                    }
                    let ticket = v.objeto.strip_prefix("ticket:").filter(|t| !t.is_empty());
                    let Some(ticket) = ticket else {
                        vencimiento_sig = Some(v.objeto);
                        break;
                    };
                    let novedad = relay_engine_servicio::novedades::Novedad {
                        gestion: v.gestion,
                        repo: v.repo,
                        alcance: relay_engine_servicio::novedades::Alcance(
                            [ticket.to_string()].into(),
                        ),
                    };
                    pasada_acotada(
                        casa,
                        &exe,
                        &mut memoria,
                        std::slice::from_ref(&novedad),
                        "vencimiento",
                        Some(&v.objeto),
                    );
                }
                if vencimiento_sig.is_some() {
                    break;
                }
                let novedades = cursores.novedades(casa);
                if !novedades.is_empty() {
                    pasada_acotada(casa, &exe, &mut memoria, &novedades, "evento", None);
                }
                // REINTENTO-A-SU-HORA: a refused launcher's retry deadline
                // (`reintento.plazo`) wakes its inbox here, between full
                // passes, instead of waiting for the next one. Nothing due
                // means no pass and no subprocess: only each selected
                // inbox's launcher is woken, by the existing `al_vencer`.
                despertar_reintentos(
                    casa,
                    relay_core::entorno::epoch_now(),
                    &mut reintento_disparados,
                );
            }
        }
    })
}

/// How often the motor looks for new order events between full passes.
const SONDEO: std::time::Duration = std::time::Duration::from_millis(500);

/// REINTENTO-A-SU-HORA (pure decision): the `(inbox, fin)` pairs to wake
/// now — each registered project's retry end already past at `ahora` and
/// not yet fired. A missing or unreadable plazo arrives as `None` and
/// wakes nothing; a future end wakes nothing. Fired memory is kept in
/// `disparados` and pruned to the ends still on disk, so the same end
/// never wakes twice (in this wait or the next) while a refusal's new
/// end, a different key, wakes again. No waiting, no processes: the
/// caller fires [`relay_engine_base::lanzador::reintento::al_vencer`].
fn inboxes_a_despertar(
    candidatos: &[(PathBuf, Option<f64>)],
    ahora: f64,
    disparados: &mut std::collections::BTreeSet<(PathBuf, u64)>,
) -> Vec<(PathBuf, f64)> {
    // The fired key carries the end's bits: `f64` is not `Ord`.
    let vigentes: std::collections::BTreeSet<(PathBuf, u64)> = candidatos
        .iter()
        .filter_map(|(inbox, fin)| fin.map(|f| (inbox.clone(), f.to_bits())))
        .collect();
    disparados.retain(|clave| vigentes.contains(clave));
    let mut salen = Vec::new();
    for (inbox, fin) in candidatos {
        let Some(fin) = fin else {
            continue;
        };
        if *fin > ahora {
            continue;
        }
        if disparados.insert((inbox.clone(), fin.to_bits())) {
            salen.push((inbox.clone(), *fin));
        }
    }
    salen
}

/// Raw `fin` of the retry deadline of every registered, non-paused
/// project (REINTENTO-A-SU-HORA): the same registration the full pass
/// sweeps (`validas` in `daemon::tick`). A plazo file that is missing or
/// cannot be read or parsed counts as `None` — nothing due, never an
/// error. Local reads only.
fn plazos_reintento(casa: &Path) -> Vec<(PathBuf, Option<f64>)> {
    let registro = relay_config::leer_registro(&casa.join("proyectos.toml")).unwrap_or_default();
    registro
        .lista()
        .into_iter()
        .filter(|entrada| Path::new(&entrada.repo).is_dir() && !registro.pausada(&entrada.gestion))
        .map(|entrada| {
            let inbox = relay_config::raiz_inbox(Path::new(&entrada.gestion));
            let camino = relay_engine_base::lanzador::tick::qdir(&inbox)
                .join(relay_engine_base::lanzador::reintento::REINTENTO_PLAZO);
            let fin = relay_engine_base::plazos::Arriendo::leer(&camino).map(|a| a.fin);
            (inbox, fin)
        })
        .collect()
}

/// Wakes the launcher of each inbox whose retry end passed since the last
/// look (REINTENTO-A-SU-HORA), through the existing `al_vencer` path, and
/// persists the fired ends in the deadlines state so the next full pass
/// does not wake the same end again. With nothing due this only reads
/// local files: no full pass, no subprocess.
fn despertar_reintentos(
    casa: &Path,
    ahora: f64,
    disparados: &mut std::collections::BTreeSet<(PathBuf, u64)>,
) {
    let seleccion = inboxes_a_despertar(&plazos_reintento(casa), ahora, disparados);
    if seleccion.is_empty() {
        return;
    }
    let ruta_plazos = casa
        .join(relay_engine_base::instalacion::DIR_ESTADO)
        .join("plazos.json");
    let mut plazos = relay_engine_base::plazos::Plazos::cargar(&ruta_plazos);
    for (inbox, fin) in &seleccion {
        let camino = relay_engine_base::lanzador::tick::qdir(inbox)
            .join(relay_engine_base::lanzador::reintento::REINTENTO_PLAZO);
        relay_engine_base::lanzador::reintento::al_vencer(&camino.to_string_lossy());
        plazos.marcar_vencido(&camino.to_string_lossy(), *fin);
        if let Ok(mut log) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(casa.join("motor.log"))
        {
            use std::io::Write as _;
            let _ = writeln!(
                log,
                "reintento: plazo vencido en {}, lanzador despertado",
                inbox.display()
            );
        }
    }
    let _ = plazos.guardar(&ruta_plazos);
}

/// Tickets a full pass acted on that neither an event nor the expiry
/// that woke it named (PASADA-CUENTA-REAL): what only the full pass
/// finds, the evidence for spacing it. Sorted and deduplicated; the
/// expiry object names a ticket as `ticket:<name>`.
fn solo_completa(objetos: &[String], vence_objeto: Option<&str>) -> Vec<String> {
    let nombrado = vence_objeto.map(|o| o.strip_prefix("ticket:").unwrap_or(o));
    let mut solo: Vec<String> = objetos
        .iter()
        .filter(|o| Some(o.as_str()) != nombrado)
        .cloned()
        .collect();
    solo.sort();
    solo.dedup();
    solo
}

/// One event-scoped pass over `novedades`, logged like a full pass with
/// `"acotada": true` and the tickets it covered.
fn pasada_acotada(
    casa: &Path,
    exe: &Path,
    memoria: &mut relay_engine_motor::reconciliar::MemoriaFallos,
    novedades: &[relay_engine_servicio::novedades::Novedad],
    motivo: &str,
    objeto: Option<&str>,
) {
    let ahora = relay_core::entorno::epoch_now();
    let mut buzon = Buzon;
    let mut runner_rec = relay_engine_servicio::child_runner::LiveRunner;
    let mut paso = relay_engine_motor::reconciliar::PasoReal {
        runner: &mut runner_rec,
        relay: exe.to_path_buf(),
        memoria,
        omitidos: 0,
        listadas: None,
    };
    let mut runner_motor = relay_engine_servicio::child_runner::LiveRunner;
    let mut reglas = relay_engine_motor::motor_real::PasoMotor {
        runner: &mut runner_motor,
        relay: exe.to_path_buf(),
        listadas: None,
    };
    let reporte = daemon::tick_acotado(daemon::TickAcotado {
        casa,
        ahora,
        novedades,
        motivo,
        vence_objeto: objeto,
        avisos: &mut buzon,
        reconciliar: Some(&mut paso),
        motor: Some(&mut reglas),
    });
    let tickets: Vec<&String> = novedades.iter().flat_map(|n| n.alcance.0.iter()).collect();
    let linea = serde_json::json!({
        "ts": relay_core::tiempo::instante_de(ahora),
        "motivo": reporte.motivo,
        "objeto": reporte.vence_objeto,
        "acotada": true,
        "tickets": tickets,
        "dur_ms": reporte.dur_ms,
        "ms": reporte.ms,
        "ms_regla": reporte.ms_regla,
        "ms_proyecto": reporte.ms_proyecto,
        "ms_hijo": reporte.ms_hijo,
        "ms_candado": reporte.ms_candado,
        "efectos_ok": reporte.efectos_ok,
        "efectos_fallidos": reporte.efectos_fallidos,
        "efectos_omitidos": reporte.efectos_omitidos,
        "esperas": reporte.esperas,
        "fallos": reporte.fallos,
        "proyectos": reporte.proyectos,
        "alarmas": reporte.alarmas,
    });
    if let Ok(mut log) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(casa.join("motor.log"))
    {
        use std::io::Write as _;
        let _ = writeln!(log, "{linea}");
    }
}

#[cfg(test)]
mod pruebas_marca {
    use super::*;

    #[test]
    fn an_engine_encargo_wakes_and_an_aviso_stays_silent() {
        let encargo = relay_avisos::ruteo::marcado(
            "[encargo] X: el motor no pudo aplicar registrar a X--PM-a--1: rojo",
        );
        assert!(encargo.ends_with("{clase:tecnico}"), "{encargo}");
        assert!(relay_avisos::ruteo::despierta(&encargo, REMITENTE));
        let aviso = relay_avisos::ruteo::marcado("[aviso] revisa el motor: el plazo L-1 vencio");
        assert!(
            !relay_avisos::ruteo::despierta(&aviso, REMITENTE),
            "{aviso}"
        );
        let ya = "[bloqueo] X {clase:bloqueo}";
        assert_eq!(
            relay_avisos::ruteo::marcado(ya),
            ya,
            "a marked text is kept"
        );
    }

    /// Only `run` — or no arguments — starts the motor. Every dash flag,
    /// including `--help` and `-h`, resolves away from the loop.
    #[test]
    fn only_run_or_no_args_starts_the_motor() {
        assert_eq!(destino(None), Destino::Correr);
        assert_eq!(destino(Some("run")), Destino::Correr);
        assert_eq!(destino(Some("tick")), Destino::Paso);
        assert_eq!(destino(Some("instalar")), Destino::Instalar);
        assert_eq!(destino(Some("install")), Destino::Instalar);
        assert_eq!(destino(Some("desinstalar")), Destino::Desinstalar);
        assert_eq!(destino(Some("uninstall")), Destino::Desinstalar);
        assert_eq!(destino(Some("--help")), Destino::Ayuda);
        assert_eq!(destino(Some("-h")), Destino::Ayuda);
    }

    /// The 2026-12-15 double motor: any flag used to start a motor. Now
    /// every flag is a usage error (exit 2), never a start.
    #[test]
    fn no_flag_starts_the_motor() {
        for flag in ["--casa", "--cada", "--seco", "--foo", "-x"] {
            let Destino::Uso { codigo, .. } = destino(Some(flag)) else {
                panic!("{flag} must not start the motor");
            };
            assert_eq!(codigo, 2, "{flag}");
        }
        let Destino::Uso { codigo, .. } = destino(Some("bogus")) else {
            panic!("an unknown subcommand must not start the motor");
        };
        assert_eq!(codigo, 2);
    }

    /// The default scheduled wait is unchanged, and `--cada` overrides
    /// it: the value that reaches the suspension rule is this one.
    #[test]
    fn cada_default_unchanged_and_flag_overrides() {
        assert_eq!(cada_s(&[]), 600);
        assert_eq!(cada_s(&["--cada".to_string(), "300".to_string()]), 300);
        assert_eq!(cada_s(&["--cada".to_string(), "0".to_string()]), 600);
    }

    /// The help text the `--help` path prints.
    #[test]
    fn usage_mentions_the_subcommands() {
        assert!(USO.contains("run"), "{USO}");
        assert!(USO.contains("tick"), "{USO}");
        assert!(USO.contains("--casa"), "{USO}");
    }

    /// `--help` takes no lock and starts nothing: exit 0, and no
    /// `motor.lock` appears in an existing casa.
    #[test]
    fn help_takes_no_lock_and_starts_nothing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).expect("casa dir");
        let codigo = run(&["--help".to_string()]);
        assert_eq!(codigo, 0);
        assert!(
            !casa.join("motor.lock").exists(),
            "help must not take the lock"
        );
    }

    /// One motor per casa: the second take fails naming the live pid, and
    /// retakes once the first guard drops (the process died).
    #[test]
    fn second_take_fails_naming_the_live_pid() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let casa = tmp.path().join("casa");
        let primero = CandadoMotor::abrir_candado(&casa).expect("first take holds");
        let pid = std::process::id().to_string();
        let err = CandadoMotor::abrir_candado(&casa).expect_err("second take fails");
        assert!(err.contains(&pid), "names the live pid: {err}");
        assert!(err.contains("otro motor vive"), "{err}");
        assert!(casa.join("motor.lock").is_file());
        drop(primero);
        assert!(
            CandadoMotor::abrir_candado(&casa).is_ok(),
            "retakes after the holder died"
        );
    }

    /// PASADA-CUENTA-REAL: a full pass names only what the expiry that
    /// woke it did not name; a periodic pass names everything it touched.
    #[test]
    fn only_full_pass_objects_are_named() {
        let objetos = vec![
            "T-DUE".to_string(),
            "T-OTRO".to_string(),
            "T-DUE".to_string(),
        ];
        assert_eq!(
            solo_completa(&objetos, Some("ticket:T-DUE")),
            vec!["T-OTRO".to_string()]
        );
        assert_eq!(
            solo_completa(&objetos, None),
            vec!["T-DUE".to_string(), "T-OTRO".to_string()]
        );
        assert!(solo_completa(&[], Some("ticket:T-DUE")).is_empty());
    }

    /// REINTENTO-A-SU-HORA: a future end wakes nothing, a past end wakes
    /// only its own inbox, and a missing/unreadable plazo (`None`) wakes
    /// nothing.
    #[test]
    fn plazo_futuro_no_despierta_y_vencido_solo_su_inbox() {
        let futuro = PathBuf::from("/g/futuro/inbox");
        let vencido = PathBuf::from("/g/vencido/inbox");
        let ausente = PathBuf::from("/g/ausente/inbox");
        let candidatos = vec![
            (futuro, Some(2_000.0)),
            (vencido.clone(), Some(900.0)),
            (ausente, None),
        ];
        let mut disparados = std::collections::BTreeSet::new();
        assert_eq!(
            inboxes_a_despertar(&candidatos, 1_000.0, &mut disparados),
            vec![(vencido, 900.0)]
        );
    }

    /// REINTENTO-A-SU-HORA: the same past end seen twice wakes once; a new
    /// past end (the launcher refused again and rewrote it) wakes again.
    #[test]
    fn mismo_fin_despierta_una_vez_y_fin_nuevo_otra() {
        let inbox = PathBuf::from("/g/inbox");
        let mut disparados = std::collections::BTreeSet::new();
        let primera = vec![(inbox.clone(), Some(900.0))];
        assert_eq!(
            inboxes_a_despertar(&primera, 1_000.0, &mut disparados),
            vec![(inbox.clone(), 900.0)]
        );
        assert!(
            inboxes_a_despertar(&primera, 1_000.0, &mut disparados).is_empty(),
            "el mismo fin no despierta de nuevo"
        );
        let nuevo = vec![(inbox.clone(), Some(950.0))];
        assert_eq!(
            inboxes_a_despertar(&nuevo, 1_000.0, &mut disparados),
            vec![(inbox, 950.0)]
        );
    }

    /// REINTENTO-A-SU-HORA: an end woken in the wait is marked in the
    /// persisted deadlines state, so the full pass's `tick` over the same
    /// end fires nothing; a rewritten end fires there as always.
    #[test]
    fn lo_disparado_en_la_espera_no_dispara_en_la_pasada_completa() {
        use relay_engine_base::plazos::{Accion, Plazo, Plazos};
        let id = "/g/inbox/.lanzar/reintento.plazo";
        let tmp = tempfile::tempdir().expect("tempdir");
        let ruta = tmp.path().join("plazos.json");
        let mut plazos = Plazos::nuevos();
        plazos.registrar(vec![Plazo {
            id: id.to_string(),
            fin_base: 900.0,
            dueno: Some(7),
        }]);
        plazos.marcar_vencido(id, 900.0);
        plazos.guardar(&ruta).expect("guardar");
        // A fresh load, as the full pass does: the same end stays silent.
        let mut pasada = Plazos::cargar(&ruta);
        pasada.registrar(vec![Plazo {
            id: id.to_string(),
            fin_base: 900.0,
            dueno: Some(7),
        }]);
        assert!(pasada.tick(1_000.0).is_empty(), "ya disparado en la espera");
        // The launcher refused again and wrote a new end: it fires.
        pasada.registrar(vec![Plazo {
            id: id.to_string(),
            fin_base: 950.0,
            dueno: Some(7),
        }]);
        assert_eq!(
            pasada.tick(1_000.0),
            vec![
                Accion::Vence(id.to_string()),
                Accion::Escala(id.to_string())
            ]
        );
    }

    /// REINTENTO-A-SU-HORA: the wait fires for a newer end (950) than the
    /// stored, already-fired one (900): marking 950 resets the stored
    /// entry to 950 as fired, so the full pass over 950 fires nothing.
    #[test]
    fn fin_nuevo_marcado_en_la_espera_no_dispara_en_la_pasada_completa() {
        use relay_engine_base::plazos::{Accion, Plazo, Plazos};
        let id = "/g/inbox/.lanzar/reintento.plazo";
        let tmp = tempfile::tempdir().expect("tempdir");
        let ruta = tmp.path().join("plazos.json");
        let plazo = |fin_base: f64| Plazo {
            id: id.to_string(),
            fin_base,
            dueno: Some(7),
        };
        // Stored state: 900 already fired by a previous full pass.
        let mut plazos = Plazos::nuevos();
        plazos.registrar(vec![plazo(900.0)]);
        assert_eq!(
            plazos.tick(1_000.0),
            vec![
                Accion::Vence(id.to_string()),
                Accion::Escala(id.to_string())
            ]
        );
        plazos.guardar(&ruta).expect("guardar");
        // The launcher rewrote the end to 950; the wait fires for 950 and
        // marks it over the stored 900.
        let mut espera = Plazos::cargar(&ruta);
        espera.marcar_vencido(id, 950.0);
        espera.guardar(&ruta).expect("guardar");
        // The full pass over 950 must fire nothing.
        let mut pasada = Plazos::cargar(&ruta);
        pasada.registrar(vec![plazo(950.0)]);
        assert!(
            pasada.tick(1_000.0).is_empty(),
            "950 ya disparó en la espera"
        );
    }

    /// Marking with a stale end (900) must not consume the newer deadline
    /// now on disk (stored 950): it still fires on its own.
    #[test]
    fn marcar_vencido_con_otro_fin_no_consume_el_plazo() {
        use relay_engine_base::plazos::{Accion, Plazo, Plazos};
        let id = "/g/inbox/.lanzar/reintento.plazo";
        let mut plazos = Plazos::nuevos();
        plazos.registrar(vec![Plazo {
            id: id.to_string(),
            fin_base: 950.0,
            dueno: Some(7),
        }]);
        plazos.marcar_vencido(id, 900.0);
        assert_eq!(
            plazos.tick(1_000.0),
            vec![
                Accion::Vence(id.to_string()),
                Accion::Escala(id.to_string())
            ]
        );
    }

    /// REINTENTO-A-SU-HORA at the loader: a paused project is not even a
    /// candidate, a missing plazo reads `None` and invalid text reads
    /// `None` — none of them wake or fail; only the valid past end does.
    #[test]
    fn pausado_ausente_e_invalido_no_despiertan() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let casa = tmp.path().join("casa");
        std::fs::create_dir_all(&casa).expect("casa");
        let proyecto = |nombre: &str| {
            let repo = tmp.path().join(format!("repo-{nombre}"));
            let gestion = tmp.path().join(format!("g-{nombre}"));
            std::fs::create_dir_all(&repo).expect("repo");
            let lanzar =
                relay_engine_base::lanzador::tick::qdir(&relay_config::raiz_inbox(&gestion));
            std::fs::create_dir_all(&lanzar).expect("lanzar");
            (repo, gestion, lanzar)
        };
        let (repo_a, gestion_a, lanzar_a) = proyecto("a");
        let (repo_b, gestion_b, lanzar_b) = proyecto("b");
        let (_repo_c, _gestion_c, lanzar_c) = proyecto("c");
        let (_repo_d, _gestion_d, _lanzar_d) = proyecto("d");
        let plazo = |dir: &Path, fin: f64| {
            std::fs::write(
                dir.join(relay_engine_base::lanzador::reintento::REINTENTO_PLAZO),
                serde_json::json!({"pid": 7, "fin": fin}).to_string(),
            )
            .expect("plazo");
        };
        plazo(&lanzar_a, 900.0);
        plazo(&lanzar_b, 900.0);
        std::fs::write(
            lanzar_c.join(relay_engine_base::lanzador::reintento::REINTENTO_PLAZO),
            "no es un plazo",
        )
        .expect("invalido");
        let entrada = |repo: &Path, gestion: &Path| {
            format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                repo.display(),
                gestion.display()
            )
        };
        let texto = format!(
            "{}{}{}{}[[pausado]]\ngestion = '{}'\n",
            entrada(&repo_a, &gestion_a),
            entrada(&repo_b, &gestion_b),
            entrada(&_repo_c, &_gestion_c),
            entrada(&_repo_d, &_gestion_d),
            gestion_b.display(),
        );
        std::fs::write(casa.join("proyectos.toml"), texto).expect("registro");
        let inbox_a = relay_config::raiz_inbox(&gestion_a);
        let inbox_c = relay_config::raiz_inbox(&_gestion_c);
        let inbox_d = relay_config::raiz_inbox(&_gestion_d);
        let candidatos = plazos_reintento(&casa);
        assert_eq!(
            candidatos,
            vec![
                (inbox_a.clone(), Some(900.0)),
                (inbox_c, None),
                (inbox_d, None),
            ],
            "pausado fuera; ausente e invalido leen None"
        );
        let mut disparados = std::collections::BTreeSet::new();
        assert_eq!(
            inboxes_a_despertar(&candidatos, 1_000.0, &mut disparados),
            vec![(inbox_a, 900.0)]
        );
    }
}
