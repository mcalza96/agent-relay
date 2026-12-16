//! `relay motor`: the sleep-discounted deadline daemon.
//!
//! `motor` runs the loop under launchd; `motor tick` runs one pass;
//! `motor instalar --seco` prints the single per-machine plist without
//! writing.

use relay_core::entorno::{Entorno, Sistema};
use relay_core::reloj::FuenteReposo;
use relay_engine::daemon::{self, Avisar, Tick};
use relay_engine::instalacion;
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
            Ok(_) => {
                if relay_avisos::ruteo::despierta(&texto, REMITENTE) {
                    if let Ok(exe) = std::env::current_exe() {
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
    if let Some(dir) = Sistema.var("AGENT_RELAY_DIR") {
        return PathBuf::from(dir);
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
    60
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
        let _ = relay_engine::mapa::preparar_si_toca(Some(mapa), proyecto, &dir, ahora);
    }
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("tick") => {
            let casa = casa_de(&args[1..]);
            let ahora = relay_core::entorno::epoch_now();
            let fuente = fuente_paso(&casa);
            let mut buzon = Buzon;
            let (relay_procesos, relay_umbral) = recursos_paso(&casa);
            let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
            let mut runner_rec = relay_engine::legacy_pass::LiveRunner;
            let mut memoria = relay_engine::reconciliar::MemoriaFallos::nuevo();
            let mut paso = relay_engine::reconciliar::PasoReal {
                runner: &mut runner_rec,
                relay: exe.clone(),
                memoria: &mut memoria,
                omitidos: 0,
                listadas: None,
            };
            let mut runner_motor = relay_engine::legacy_pass::LiveRunner;
            let mut reglas = relay_engine::motor_real::PasoMotor {
                runner: &mut runner_motor,
                relay: exe,
                listadas: None,
            };
            let mut hold = relay_core::wake::FileHold::for_casa(&casa);
            let reporte = daemon::tick(Tick {
                casa: &casa,
                ahora,
                sin_latido_min: daemon::SIN_LATIDO_MIN,
                drenar: true,
                fuente: &fuente,
                avisos: &mut buzon,
                relay_procesos,
                relay_umbral,
                sleep_hold: Some(&mut hold),
                legacy: None,
                reconciliar: Some(&mut paso),
                motor: Some(&mut reglas),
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
        Some("instalar") | Some("install") => {
            let resto = &args[1..];
            let casa = casa_de(resto);
            let binario = std::env::current_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "relay".to_string());
            let path_gate = Sistema.var("PATH").unwrap_or_default();
            let home = PathBuf::from(Sistema.var("HOME").unwrap_or_default());
            let plan = instalacion::install_plan(
                &home,
                &binario,
                &casa.to_string_lossy(),
                &path_gate,
                &Sistema.var("SCRUM_SELF_HOSTED").unwrap_or_default(),
                resto.iter().any(|a| a == "--retirar-fondo"),
            );
            if resto.iter().any(|a| a == "--seco") {
                crate::motor_install::print_plan(&plan);
                let _ = instalacion::proyectos_de(&casa);
                return 0;
            }
            let spec = instalacion::motor_spec(
                &binario,
                &casa.to_string_lossy(),
                &path_gate,
                &Sistema.var("SCRUM_SELF_HOSTED").unwrap_or_default(),
            );
            crate::motor_install::execute(&spec, resto.iter().any(|a| a == "--retirar-fondo"))
        }
        Some("desinstalar") | Some("uninstall") => {
            let resto = &args[1..];
            let casa = casa_de(resto);
            let binario = std::env::current_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "relay".to_string());
            let spec = instalacion::motor_spec(
                &binario,
                &casa.to_string_lossy(),
                &Sistema.var("PATH").unwrap_or_default(),
                &Sistema.var("SCRUM_SELF_HOSTED").unwrap_or_default(),
            );
            if resto.iter().any(|a| a == "--seco") {
                println!("remove {}", spec.label);
                return 0;
            }
            crate::motor_install::execute_uninstall(&spec)
        }
        Some("run") | None => correr(&casa_de(args), cada_s(args)),
        Some(flag) if flag.starts_with('-') => correr(&casa_de(args), cada_s(args)),
        Some(otro) => {
            eprintln!("uso: relay motor [run] [tick] [instalar --seco] [desinstalar] [--casa DIR]");
            eprintln!("relay motor: subcomando desconocido ({otro})");
            2
        }
    }
}

/// Sleep source of the pass: `sysctl` fast path, else fresh `pmset`.
fn fuente_paso(casa: &Path) -> FuentePaso {
    let cache = raiz_cache(casa);
    let actual = waketime();
    let guardado = relay_log::estado::leer(&cache, relay_engine::reposo_macos::CLAVE_CACHE)
        .and_then(|texto| relay_engine::reposo_macos::cache_de(&texto));
    if let (Some(actual), Some((wake, pares))) = (actual.clone(), &guardado) {
        if *wake == actual {
            return FuentePaso {
                pares: pares.clone(),
            };
        }
    }
    let pares = pmset()
        .map(|texto| relay_engine::reposo_macos::parse_log(&texto))
        .unwrap_or_default();
    let (recientes, refrescar) = relay_engine::reposo_macos::seleccionar(
        actual.as_deref(),
        guardado,
        pares,
        relay_core::entorno::epoch_now(),
    );
    if refrescar {
        if let Some(wake) = actual {
            let _ = relay_log::estado::guardar(
                &cache,
                relay_engine::reposo_macos::CLAVE_CACHE,
                &relay_engine::reposo_macos::valor_cache(&wake, &recientes),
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
    let n = relay_engine::ops::contar_relay(&lineas);
    let umbral = relay_engine::instalacion::proyectos_de(casa)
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
    rt.block_on(async move {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
        let propio = relay_engine::autoexec::hash_de(&exe).unwrap_or_default();
        let mut memoria = relay_engine::reconciliar::MemoriaFallos::nuevo();
        let mut cursores = relay_engine::novedades::Cursores::nuevo();
        loop {
            if relay_engine::autoexec::debe_autoexec(&exe, &propio) {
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
            let mut runner_rec = relay_engine::legacy_pass::LiveRunner;
            let mut paso = relay_engine::reconciliar::PasoReal {
                runner: &mut runner_rec,
                relay: exe.clone(),
                memoria: &mut memoria,
                omitidos: 0,
                listadas: None,
            };
            let mut runner_motor = relay_engine::legacy_pass::LiveRunner;
            let mut reglas = relay_engine::motor_real::PasoMotor {
                runner: &mut runner_motor,
                relay: exe.clone(),
                listadas: None,
            };
            // The full pass covers every event so far: the scoped passes
            // below start from here (MOTOR-SIN-PASADA T1).
            cursores.al_dia(casa);
            let inicio = std::time::Instant::now();
            let mut hold = relay_core::wake::FileHold::for_casa(casa);
            let reporte = daemon::tick(Tick {
                casa,
                ahora,
                sin_latido_min: daemon::SIN_LATIDO_MIN,
                drenar: true,
                fuente: &fuente,
                avisos: &mut buzon,
                relay_procesos,
                relay_umbral,
                sleep_hold: Some(&mut hold),
                legacy: None,
                reconciliar: Some(&mut paso),
                motor: Some(&mut reglas),
            });
            preparar_mapa(casa);
            let linea = serde_json::json!({
                "ts": relay_core::tiempo::instante_de(ahora),
                "dur_ms": inicio.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                "ms": reporte.ms,
                "efectos_ok": reporte.efectos_ok,
                "efectos_fallidos": reporte.efectos_fallidos,
                "efectos_omitidos": reporte.efectos_omitidos,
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
            while std::time::Instant::now() < fin {
                tokio::time::sleep(SONDEO).await;
                let novedades = cursores.novedades(casa);
                if !novedades.is_empty() {
                    pasada_acotada(casa, &exe, &mut memoria, &novedades);
                }
            }
        }
    })
}

/// How often the motor looks for new order events between full passes.
const SONDEO: std::time::Duration = std::time::Duration::from_millis(500);

/// One event-scoped pass over `novedades`, logged like a full pass with
/// `"acotada": true` and the tickets it covered.
fn pasada_acotada(
    casa: &Path,
    exe: &Path,
    memoria: &mut relay_engine::reconciliar::MemoriaFallos,
    novedades: &[relay_engine::novedades::Novedad],
) {
    let ahora = relay_core::entorno::epoch_now();
    let mut buzon = Buzon;
    let mut runner_rec = relay_engine::legacy_pass::LiveRunner;
    let mut paso = relay_engine::reconciliar::PasoReal {
        runner: &mut runner_rec,
        relay: exe.to_path_buf(),
        memoria,
        omitidos: 0,
        listadas: None,
    };
    let mut runner_motor = relay_engine::legacy_pass::LiveRunner;
    let mut reglas = relay_engine::motor_real::PasoMotor {
        runner: &mut runner_motor,
        relay: exe.to_path_buf(),
        listadas: None,
    };
    let reporte = daemon::tick_acotado(daemon::TickAcotado {
        casa,
        ahora,
        novedades,
        avisos: &mut buzon,
        reconciliar: Some(&mut paso),
        motor: Some(&mut reglas),
    });
    let tickets: Vec<&String> = novedades.iter().flat_map(|n| n.alcance.0.iter()).collect();
    let linea = serde_json::json!({
        "ts": relay_core::tiempo::instante_de(ahora),
        "acotada": true,
        "tickets": tickets,
        "dur_ms": reporte.dur_ms,
        "ms": reporte.ms,
        "efectos_ok": reporte.efectos_ok,
        "efectos_fallidos": reporte.efectos_fallidos,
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
}
