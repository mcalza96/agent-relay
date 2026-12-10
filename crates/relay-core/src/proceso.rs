//! Kill a whole process tree, not just one pid (DEV-MUERE-ENTERO).
//!
//! The dev harness opens new process groups for its shells, so killing the
//! process group (or the single pid) leaves orphaned grandchildren alive.
//! [`terminar_arbol`] walks the process table from the pid down through the
//! parent links, sends SIGTERM to the whole tree, and escalates to SIGKILL
//! after a short grace period.

use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::time::{Duration, Instant};

/// How long SIGTERM gets before the escalation to SIGKILL.
const PLAZO_TERM: Duration = Duration::from_secs(2);
/// How long SIGKILL gets before giving up on the leftovers.
const PLAZO_KILL: Duration = Duration::from_secs(2);
/// Poll step while waiting for the tree to die.
const PASO: Duration = Duration::from_millis(100);

/// `(pid, ppid, zombie)` rows of the process table, best-effort: an
/// unreadable table looks like an empty one.
fn tabla() -> Vec<(u32, u32, bool)> {
    let Ok(salida) = Command::new("ps")
        .args(["-e", "-o", "pid=,ppid=,stat="])
        .output()
    else {
        return Vec::new();
    };
    let texto = String::from_utf8_lossy(&salida.stdout);
    let mut filas = Vec::new();
    for linea in texto.lines() {
        let mut partes = linea.split_whitespace();
        let (Some(pid), Some(ppid), Some(estado)) = (partes.next(), partes.next(), partes.next())
        else {
            continue;
        };
        let (Ok(pid), Ok(ppid)) = (pid.parse::<u32>(), ppid.parse::<u32>()) else {
            continue;
        };
        filas.push((pid, ppid, estado.starts_with('Z')));
    }
    filas
}

/// Sends `senal` (`TERM` or `KILL`) to `pid`, ignoring it when already gone.
fn senal(pid: u32, cual: &str) {
    let _ = Command::new("kill")
        .arg(format!("-{cual}"))
        .arg(pid.to_string())
        .output();
}

/// The tree under `raiz` (included) that is still alive: parent links come
/// from every scan so far, liveness from the latest one. Merging the links
/// keeps orphans targeted after their parent dies and they reparent to init.
fn arbol_vivo(raiz: u32, hijos: &HashMap<u32, Vec<u32>>, vivos: &HashSet<u32>) -> Vec<u32> {
    let mut arbol = Vec::new();
    let mut pila = vec![raiz];
    let mut vistos = HashSet::new();
    while let Some(pid) = pila.pop() {
        if !vistos.insert(pid) {
            continue;
        }
        if vivos.contains(&pid) {
            arbol.push(pid);
        }
        if let Some(hijos) = hijos.get(&pid) {
            pila.extend(hijos.iter().copied());
        }
    }
    arbol
}

/// Signals one round (`cual`) over `plazo`, rescanning so processes spawned
/// (or reparented) mid-round are signalled too. Every signalled pid lands in
/// `tocados`, even when already gone by the next scan.
fn ronda(
    raiz: u32,
    cual: &str,
    plazo: Duration,
    hijos: &mut HashMap<u32, Vec<u32>>,
    tocados: &mut HashSet<u32>,
) {
    let mut avisados: HashSet<u32> = HashSet::new();
    let inicio = Instant::now();
    loop {
        let mut vivos = HashSet::new();
        for (pid, ppid, zombi) in tabla() {
            hijos.entry(ppid).or_default().push(pid);
            if !zombi {
                vivos.insert(pid);
            }
        }
        let pendientes = arbol_vivo(raiz, hijos, &vivos);
        if pendientes.is_empty() {
            return;
        }
        for pid in &pendientes {
            if avisados.insert(*pid) {
                senal(*pid, cual);
                tocados.insert(*pid);
            }
        }
        if inicio.elapsed() >= plazo {
            return;
        }
        std::thread::sleep(PASO);
    }
}

/// Kills `pid` and every descendant found through the parent links: SIGTERM
/// to the whole tree, a short grace, then SIGKILL to the survivors.
///
/// Returns the signalled pids (sorted), including ones already gone by the
/// next scan. Never touches pid 0, 1 (init) or the calling process itself;
/// an unknown pid returns an empty list.
#[must_use]
pub fn terminar_arbol(pid: u32) -> Vec<u32> {
    if pid <= 1 || pid == std::process::id() {
        return Vec::new();
    }
    let mut hijos: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut tocados: HashSet<u32> = HashSet::new();
    ronda(pid, "TERM", PLAZO_TERM, &mut hijos, &mut tocados);
    ronda(pid, "KILL", PLAZO_KILL, &mut hijos, &mut tocados);
    let mut lista: Vec<u32> = tocados.into_iter().collect();
    lista.sort_unstable();
    lista
}
