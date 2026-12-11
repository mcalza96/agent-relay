//! `relay motor` (RUST-50): the sleep-discounted deadline daemon.
//!
//! `motor` runs the loop under launchd; `motor tick` runs one pass;
//! `motor instalar --seco` prints the single per-machine plist without
//! writing. `--payload-json` serves the Python bridges (same decoder).

use relay_core::entorno::{Entorno, Sistema};
use relay_core::reloj::FuenteReposo;
use relay_engine::daemon::{self, Avisar, Tick};
use relay_engine::instalacion;
use relay_notify::mailbox::{Mailbox, SendRequest};
use serde_json::Value;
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
        let texto = texto_marcado(texto);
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

/// MOTOR-ENCARGO-DESPIERTA: a system sender wakes only through the class
/// mark (`ruteo::despierta` is fail-closed without it). The sink used to
/// write the bare text and never wake, so an engine `[encargo]` («el motor
/// no pudo aplicar registrar…») sat unread until the PM woke for something
/// else (2026-12-11, #1555). `[aviso]` stays `resultado`: silent.
fn texto_marcado(texto: &str) -> String {
    relay_avisos::ruteo::marcado(texto)
}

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

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--payload-json") {
        return puente(args);
    }
    match args.first().map(String::as_str) {
        Some("tick") => {
            let casa = casa_de(&args[1..]);
            let ahora = epoch_ahora();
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
            };
            let mut runner_motor = relay_engine::legacy_pass::LiveRunner;
            let mut reglas = relay_engine::motor_real::PasoMotor {
                runner: &mut runner_motor,
                relay: exe,
            };
            let reporte = daemon::tick(Tick {
                casa: &casa,
                ahora,
                sin_latido_min: daemon::SIN_LATIDO_MIN,
                drenar: true,
                fuente: &fuente,
                avisos: &mut buzon,
                relay_procesos,
                relay_umbral,
                legacy: None,
                reconciliar: Some(&mut paso),
                motor: Some(&mut reglas),
            });
            println!(
                "tick: {} proyectos, {} latidos, {} alarmas",
                reporte.proyectos.len(),
                reporte.latidos,
                reporte.alarmas
            );
            0
        }
        Some("instalar") => {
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
            crate::motor_install::execute(&plan)
        }
        Some("run") | None => correr(&casa_de(args), cada_s(args)),
        Some(flag) if flag.starts_with('-') => correr(&casa_de(args), cada_s(args)),
        Some(otro) => {
            eprintln!("uso: relay motor [run] [tick] [instalar --seco] [--casa DIR]");
            eprintln!("relay motor: subcomando desconocido ({otro})");
            2
        }
    }
}

/// Serves one Python bridge call; prints the JSON answer.
fn puente(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        eprintln!("uso: relay motor --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let Some(crudo) = args.get(indice + 1) else {
        eprintln!("uso: relay motor --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay motor: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    if payload
        .get("op")
        .and_then(Value::as_str)
        .is_some_and(|op| op.starts_with("skill."))
    {
        return match relay_dist::skill::atender(&payload) {
            Ok(respuesta) => match serde_json::to_string(&respuesta) {
                Ok(texto) => {
                    println!("{texto}");
                    0
                }
                Err(e) => {
                    eprintln!("relay motor: no serializa ({e})");
                    1
                }
            },
            Err(e) => {
                eprintln!("relay motor: {e}");
                1
            }
        };
    }
    match relay_engine::puente::atender(&payload) {
        Ok(respuesta) => match serde_json::to_string(&respuesta) {
            Ok(texto) => {
                println!("{texto}");
                0
            }
            Err(e) => {
                eprintln!("relay motor: no serializa ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay motor: {e}");
            1
        }
    }
}

/// Current time, epoch seconds.
fn epoch_ahora() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Sleep source of the pass: `sysctl` fast path, else fresh `pmset`.
fn fuente_paso(casa: &Path) -> FuentePaso {
    let cache = ruta_cache(casa);
    let actual = waketime();
    let guardado = relay_engine::reposo_macos::leer_cache(&cache);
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
    let (recientes, refrescar) =
        relay_engine::reposo_macos::seleccionar(actual.as_deref(), guardado, pares, epoch_ahora());
    if refrescar {
        if let Some(wake) = actual {
            relay_engine::reposo_macos::guardar_cache(&cache, &wake, &recientes);
        }
    }
    FuentePaso { pares: recientes }
}

fn ruta_cache(casa: &Path) -> PathBuf {
    // The cache is per machine: the first registered gestion owns the file.
    let gestion = relay_config::leer_registro(&casa.join("proyectos.toml"))
        .map(|r| r.lista().into_iter().next().map(|e| e.gestion.clone()))
        .unwrap_or_default();
    match gestion {
        Some(g) => Path::new(&g)
            .join(".sesiones")
            .join(relay_engine::reposo_macos::NOMBRE_CACHE),
        None => casa.join(relay_engine::reposo_macos::NOMBRE_CACHE),
    }
}

fn waketime() -> Option<String> {
    let salida = std::process::Command::new("sysctl")
        .args(["-n", "kern.waketime"])
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    relay_engine::reposo_macos::waketime_de(&String::from_utf8_lossy(&salida.stdout))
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
/// One bounded `ps`; the floor comes from the first registered project's
/// config, defaulting to [`daemon::RELAY_PROCESOS_ALARMA`].
fn recursos_paso(casa: &Path) -> (usize, usize) {
    let comandos: Vec<String> = std::process::Command::new("ps")
        .args(["-ax", "-o", "command="])
        .output()
        .ok()
        .map(|salida| {
            String::from_utf8_lossy(&salida.stdout)
                .lines()
                .map(str::to_string)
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
        let huella = casa.join(instalacion::DIR_ESTADO).join("huella.json");
        let mut memoria = relay_engine::reconciliar::MemoriaFallos::nuevo();
        loop {
            if relay_engine::autoexec::debe_autoexec(&exe, &huella) {
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    let e = std::process::Command::new(&exe)
                        .arg("run")
                        .arg("--casa")
                        .arg(casa)
                        .exec();
                    eprintln!("relay motor: no re-ejecuta ({e})");
                    return 1;
                }
                #[cfg(not(unix))]
                {
                    eprintln!("relay motor: binario nuevo, saliendo para actualizar");
                    return 0;
                }
            }
            let ahora = epoch_ahora();
            let fuente = fuente_paso(casa);
            let mut buzon = Buzon;
            let (relay_procesos, relay_umbral) = recursos_paso(casa);
            let mut runner_rec = relay_engine::legacy_pass::LiveRunner;
            let mut paso = relay_engine::reconciliar::PasoReal {
                runner: &mut runner_rec,
                relay: exe.clone(),
                memoria: &mut memoria,
                omitidos: 0,
            };
            let mut runner_motor = relay_engine::legacy_pass::LiveRunner;
            let mut reglas = relay_engine::motor_real::PasoMotor {
                runner: &mut runner_motor,
                relay: exe.clone(),
            };
            let inicio = std::time::Instant::now();
            let reporte = daemon::tick(Tick {
                casa,
                ahora,
                sin_latido_min: daemon::SIN_LATIDO_MIN,
                drenar: true,
                fuente: &fuente,
                avisos: &mut buzon,
                relay_procesos,
                relay_umbral,
                legacy: None,
                reconciliar: Some(&mut paso),
                motor: Some(&mut reglas),
            });
            let linea = serde_json::json!({
                "ts": relay_engine::instalacion::instante_de(ahora),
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
            tokio::time::sleep(std::time::Duration::from_secs(cada)).await;
        }
    })
}

#[cfg(test)]
mod pruebas_marca {
    use super::*;

    #[test]
    fn an_engine_encargo_wakes_and_an_aviso_stays_silent() {
        let encargo =
            texto_marcado("[encargo] X: el motor no pudo aplicar registrar a X--PM-a--1: rojo");
        assert!(encargo.ends_with("{clase:tecnico}"), "{encargo}");
        assert!(relay_avisos::ruteo::despierta(&encargo, REMITENTE));
        let aviso = texto_marcado("[aviso] revisa el motor: el plazo L-1 vencio");
        assert!(
            !relay_avisos::ruteo::despierta(&aviso, REMITENTE),
            "{aviso}"
        );
        let ya = "[bloqueo] X {clase:bloqueo}";
        assert_eq!(texto_marcado(ya), ya, "a marked text is kept");
    }
}
