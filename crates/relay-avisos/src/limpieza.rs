//! Worktree cleanup for finished devs (RUST-95).
//!
//! Best-effort port of `terminar_procesos_worktree`: processes whose cwd or
//! script path sits in the dev worktree are ended (TERM, then KILL), minus
//! this process tree. Every step is logged to `.wakes.log`. Archiving and
//! deleting the session stay with the Python `reap_borrados`, which reads
//! `.aviso-dev` right after this pass marks it.

use std::collections::{HashMap, HashSet};

/// Appends one decision line to `.wakes.log`, locked.
fn registra_log(raiz: &std::path::Path, buzon: &str, cuando: &str, que: &str) {
    use std::io::Write;
    let Ok(arch) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(raiz.join(".wakes.log"))
    else {
        return;
    };
    if arch.lock().is_err() {
        return;
    }
    let mut arch = arch;
    let _ = writeln!(arch, "{cuando} {buzon} {que}");
    let _ = arch.unlock();
}

/// Whether `ruta` sits inside `top`.
fn dentro(ruta: &str, top: &str) -> bool {
    ruta == top || ruta.starts_with(&format!("{top}/"))
}

/// Pids whose cwd or script path sits in `top`, minus this process tree.
fn candidatos(top: &str) -> Vec<i64> {
    let mut vistos: HashMap<i64, String> = HashMap::new();
    if let Ok(salida) = std::process::Command::new("lsof")
        .args(["-a", "-d", "cwd"])
        .output()
    {
        for linea in String::from_utf8_lossy(&salida.stdout).lines() {
            let partes: Vec<&str> = linea.split_whitespace().collect();
            if partes.len() != 9 || partes[0] == "COMMAND" || partes[3] != "cwd" {
                continue;
            }
            if let Ok(pid) = partes[1].parse::<i64>() {
                let ruta = std::fs::canonicalize(partes[8])
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| partes[8].to_string());
                vistos.insert(pid, ruta);
            }
        }
    }
    let mut arbol: HashMap<i64, (i64, String)> = HashMap::new();
    if let Ok(salida) = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,command="])
        .output()
    {
        for linea in String::from_utf8_lossy(&salida.stdout).lines() {
            let mut trozos = linea.split_whitespace();
            if let (Some(pid), Some(ppid)) = (trozos.next(), trozos.next()) {
                if let (Ok(pid), Ok(ppid)) = (pid.parse::<i64>(), ppid.parse::<i64>()) {
                    arbol.insert(pid, (ppid, trozos.collect::<Vec<_>>().join(" ")));
                }
            }
        }
    }
    let mut fuera: HashSet<i64> = HashSet::new();
    for (pid, cwd) in &vistos {
        if dentro(cwd, top) {
            fuera.insert(*pid);
        }
    }
    for (pid, (_, comando)) in &arbol {
        let mut trozos = comando.split_whitespace();
        let mut rutas = Vec::new();
        if let Some(primero) = trozos.next() {
            rutas.push(primero);
        }
        for trozo in trozos {
            if !trozo.starts_with('-') {
                rutas.push(trozo);
                break;
            }
        }
        for ruta in rutas {
            if !ruta.starts_with('/') {
                continue;
            }
            let real = std::fs::canonicalize(ruta)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| ruta.to_string());
            if dentro(&real, top) {
                fuera.insert(*pid);
            }
        }
    }
    let mut yo = std::process::id() as i64;
    loop {
        fuera.remove(&yo);
        let Some((ppid, _)) = arbol.get(&yo) else {
            break;
        };
        if *ppid <= 1 || *ppid == yo {
            break;
        }
        yo = *ppid;
    }
    let mut lista: Vec<i64> = fuera.into_iter().collect();
    lista.sort_unstable();
    lista
}

/// Whether `pid` is still alive (`kill 0` answers, permission counts alive).
fn vive(pid: i64) -> bool {
    use nix::sys::signal::kill;
    !matches!(
        kill(nix::unistd::Pid::from_raw(pid as i32), None),
        Err(nix::errno::Errno::ESRCH)
    )
}

/// Polls `pid` up to `veces`, 100 ms apart; true once it is gone.
fn espero(pid: i64, veces: u32) -> bool {
    for _ in 0..veces {
        if !vive(pid) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    !vive(pid)
}

/// Ends the worktree processes of a finished dev; every step hits `.wakes.log`.
pub fn limpiar(
    raiz: &std::path::Path,
    buzon: &str,
    sid: &str,
    directorio: Option<&str>,
    cuando: &str,
) {
    use nix::sys::signal::{kill, Signal};
    let Some(dir) = directorio.filter(|d| !d.is_empty()) else {
        return;
    };
    if !std::path::Path::new(dir).is_absolute() {
        registra_log(
            raiz,
            buzon,
            cuando,
            &format!("limpieza falló {sid}: directorio inválido"),
        );
        return;
    }
    let tope = std::fs::canonicalize(dir)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| dir.to_string());
    for pid in candidatos(&tope) {
        let vivo = nix::unistd::Pid::from_raw(pid as i32);
        if kill(vivo, Signal::SIGTERM).is_err() {
            continue;
        }
        if espero(pid, 20) {
            registra_log(
                raiz,
                buzon,
                cuando,
                &format!("limpieza {sid}: terminado {pid} (cwd en worktree)"),
            );
            continue;
        }
        let _ = kill(vivo, Signal::SIGKILL);
        registra_log(
            raiz,
            buzon,
            cuando,
            &if espero(pid, 20) {
                format!("limpieza {sid}: terminado {pid} (cwd en worktree)")
            } else {
                format!("limpieza falló {sid}: {pid} sigue vivo")
            },
        );
    }
}
