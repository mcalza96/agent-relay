//! `relay gate_cola paso [<gestion>…]` (GATE-PASO): one step of the gate
//! queue. Claims every queued row the slots allow, launches each child
//! detached on a snapshot of the skill, writes its pid on the row and
//! exits. Without gestiones it steps every registered, unpaused one.
#![forbid(unsafe_code)]

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use relay_gate::cola::Entrada;
use relay_gate::paso::{self, Cupo, Lanzador};

fn casa() -> PathBuf {
    if let Some(dir) = std::env::var_os("AGENT_RELAY_DIR") {
        return PathBuf::from(dir);
    }
    relay_core::entorno::casa()
        .unwrap_or_default()
        .join(".agent-relay")
}

fn gestiones(casa: &Path) -> Vec<PathBuf> {
    let Ok(registro) = relay_config::leer_registro(&casa.join("proyectos.toml")) else {
        return Vec::new();
    };
    let mut vistas: Vec<PathBuf> = registro
        .lista()
        .into_iter()
        .filter(|e| !registro.pausada(&e.gestion))
        .map(|e| PathBuf::from(&e.gestion))
        .filter(|g| g.is_dir())
        .map(|g| std::fs::canonicalize(&g).unwrap_or(g))
        .collect();
    vistas.sort();
    vistas.dedup();
    vistas
}

/// Spawns `gate_cola ejecutar <gestion> <id>` from this same binary, in its
/// own process group, stderr to the row's log.
struct Hijo {
    relay: PathBuf,
}

impl Lanzador for Hijo {
    fn lanzar(&mut self, gestion: &Path, fila: &Entrada) -> Result<u32, String> {
        let logs = gestion.join(".sesiones").join("gate-logs");
        std::fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(logs.join(paso::nombre_log(fila)))
            .map_err(|e| e.to_string())?;
        let hijo = std::process::Command::new(&self.relay)
            .arg("gate_cola")
            .arg("ejecutar")
            .arg(gestion)
            .arg(&fila.id)
            .env_clear()
            .envs(relay_engine::merge_encolar::entorno_sin_identidad(
                &self.relay,
            ))
            .env("RELAY_DESDE_RUST", "1")
            .current_dir(gestion)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .process_group(0)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(hijo.id())
    }
}

/// Runs the step; returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let casa = casa();
    let objetivo: Vec<PathBuf> = if args.is_empty() {
        gestiones(&casa)
    } else {
        args.iter().map(PathBuf::from).collect()
    };
    let (concurrencia, carril) = paso::topes(&casa);
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let cupo = Cupo::con_carga(concurrencia, carril, relay_gate::delivery::load_1m(), cpus);
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
    let mut hijo = Hijo { relay };
    let yo = i64::from(std::process::id());
    let mut codigo = 0;
    for gestion in objetivo {
        let ahora_ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        match paso::rescatar(&gestion, ahora_ts, &relay_engine::consumidor::ahora_iso()) {
            Ok(hechos) => {
                for (id, estado) in hechos {
                    println!("{id} rescatado ({estado})");
                }
            }
            Err(e) => {
                eprintln!("gate paso {}: rescate fallido ({e})", gestion.display());
            }
        }
        match paso::paso(&gestion, cupo, &mut hijo, yo) {
            Ok(hecho) => {
                for (id, pid) in hecho.lanzados {
                    println!("{id} lanzado (pid {pid})");
                }
                for (id, motivo) in hecho.fallidos {
                    eprintln!("{id}: no se pudo lanzar el hijo: {motivo}");
                    codigo = 1;
                }
            }
            Err(e) => {
                eprintln!("gate paso {}: {e}", gestion.display());
                codigo = 1;
            }
        }
    }
    codigo
}
