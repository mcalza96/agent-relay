//! Worktree cleanup for finished devs (RUST-95).
//!
//! Best-effort port of `terminar_procesos_worktree`: processes whose cwd or
//! script path sits in the dev worktree are ended (TERM, then KILL), minus
//! this process tree. Every step is logged to `.wakes.log`. Which sessions
//! the reap may then archive and delete is decided natively in
//! `relay_engine::watch_sweep` (PY-RESIDUO-SWEEP), which reads the
//! `aviso_dev` table right after this pass marks it.

use std::collections::HashSet;

/// Appends one decision line to `.wakes.log`, locked.
fn registra_log(raiz: &std::path::Path, buzon: &str, cuando: &str, que: &str) {
    use std::io::Write;
    use std::io::{Seek, SeekFrom};
    let Ok(mut arch) = relay_core::fs::lock_path(&raiz.join(".wakes.log")) else {
        return;
    };
    let _ = arch.seek(SeekFrom::End(0));
    let _ = writeln!(arch, "{cuando} {buzon} {que}");
}

/// Whether `ruta` sits inside `top`.
fn dentro(ruta: &str, top: &str) -> bool {
    ruta == top || ruta.starts_with(&format!("{top}/"))
}

/// The macOS firmlink aliases (`/tmp`, `/var`, `/etc`) spelled as their
/// real `/private` path, without touching the filesystem: resolving other
/// processes' paths is exactly what reaches other apps' data. The table
/// lives in `relay_core::fs::resolve_alias` (WIN-ARCHIVOS).
fn sin_alias(ruta: &str) -> String {
    relay_core::fs::resolve_alias(ruta)
}

/// Pids whose cwd or script path sits in `top`, minus this process tree.
/// One `sysinfo` snapshot through the process owner: an unreadable table
/// reads as no candidates (the pass then ends nothing), like the old
/// probes failing open.
fn candidatos(top: &str) -> Vec<i64> {
    let Some(tabla) = relay_core::proceso::listar() else {
        return Vec::new();
    };
    let mut fuera: HashSet<i64> = HashSet::new();
    for fila in &tabla {
        let pid = i64::from(fila.pid);
        let cwd = fila.cwd.to_string_lossy();
        if !cwd.is_empty() && dentro(&sin_alias(&cwd), top) {
            fuera.insert(pid);
        }
        let linea = fila.command_line();
        let mut trozos = linea.split_whitespace();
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
            if dentro(&sin_alias(ruta), top) {
                fuera.insert(pid);
            }
        }
    }
    for pid in relay_core::proceso::ancestros(&tabla, std::process::id()) {
        fuera.remove(&i64::from(pid));
    }
    let mut lista: Vec<i64> = fuera.into_iter().collect();
    lista.sort_unstable();
    lista
}

/// Polls `pid` up to `veces`, 100 ms apart; true once it is gone.
fn espero(pid: i64, veces: u32) -> bool {
    for _ in 0..veces {
        if !relay_core::proceso::viva_i64(pid) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    !relay_core::proceso::viva_i64(pid)
}

/// Ends the worktree processes of a finished dev; every step hits `.wakes.log`.
pub fn limpiar(
    raiz: &std::path::Path,
    buzon: &str,
    sid: &str,
    directorio: Option<&str>,
    cuando: &str,
) {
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
    let tope = relay_core::fs::canonical(std::path::Path::new(dir))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| dir.to_string());
    for pid in candidatos(&tope) {
        let Ok(pid32) = i32::try_from(pid) else {
            continue;
        };
        if !relay_core::proceso::viva(pid32) {
            continue;
        }
        relay_core::proceso::senal_suave(pid32);
        if espero(pid, 20) {
            registra_log(
                raiz,
                buzon,
                cuando,
                &format!("limpieza {sid}: terminado {pid} (cwd en worktree)"),
            );
            continue;
        }
        let detencion = relay_core::proceso::terminar_arbol(pid32);
        let razon = detencion
            .razon()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        registra_log(
            raiz,
            buzon,
            cuando,
            &if espero(pid, 20) {
                format!("limpieza {sid}: terminado {pid} (cwd en worktree)")
            } else {
                format!("limpieza falló {sid}: {pid} sigue vivo{razon}")
            },
        );
    }
}
