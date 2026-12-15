//! The launcher as a consumer (RUST-91A-LANZADOR L3): ports `launch.tick`,
//! `deadline_tick` and the launcher's use of `consumer.correr`. One tick
//! holds `lanzar.lock` and a renewable lease (`lanzar.plazo`); a hung owner
//! is cut by the next tick. After the work it re-reads the generation and
//! relaunches itself when an event arrived meanwhile.

use super::tick::{omitido, qdir};
use crate::consumidor::{linea, numero, ruta};
use crate::plazos::{decidir, renovar, Arriendo, Decision};
use std::fs::File;
use std::path::{Path, PathBuf};

/// `thresholds.tick_plazo_s`.
pub const TICK_PLAZO_S: f64 = 180.0;
/// Empty relaunches before the consumer stops (`consumer.TOPE`).
pub const TOPE: i64 = 3;
pub const TICK_LOCK: &str = "lanzar.lock";
pub const TICK_PLAZO: &str = "lanzar.plazo";
pub const TICK_LOG: &str = "tick.log";

/// Non-blocking tick lock through the single file-lock primitive
/// (`relay_core::fs`); `None` when another tick holds it.
fn try_tick_lock(ruta: &Path) -> Option<File> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ruta)
        .ok()?;
    relay_core::fs::try_acquire(&f).ok()?;
    Some(f)
}

fn escribir_plazo(ruta: &Path, yo: i32, inicio: f64, fin: f64) {
    let tmp = ruta.with_extension("plazo.tmp");
    let texto = serde_json::json!({"pid": yo, "inicio": inicio, "fin": fin}).to_string();
    if std::fs::write(&tmp, texto).is_ok() {
        let _ = std::fs::rename(&tmp, ruta);
    }
}

/// The lease of one tick; renewing it before each launch keeps a slow
/// queue from eating the next launch's deadline.
pub struct ArriendoTick {
    ruta: PathBuf,
    yo: i32,
    inicio: f64,
    pub fin: f64,
}

impl ArriendoTick {
    /// TICK-RENUEVA-PLAZO: `false` once the lease is someone else's.
    pub fn renovar(&mut self) -> bool {
        let nuevo = renovar(
            Arriendo::leer(&self.ruta).as_ref(),
            self.yo,
            self.fin,
            relay_core::entorno::epoch_now(),
            TICK_PLAZO_S,
        );
        if let Some(fin) = nuevo {
            self.fin = fin;
            escribir_plazo(&self.ruta, self.yo, self.inicio, fin);
        }
        nuevo.is_some()
    }

    fn soltar(&self) {
        if Arriendo::leer(&self.ruta).is_some_and(|a| a.pid == self.yo && a.fin == self.fin) {
            let _ = std::fs::remove_file(&self.ruta);
        }
    }
}

/// Runs one consumer pass: `trabajar` gets the lease and returns whether
/// it launched anything; `relanzar` re-arms the consumer event.
pub fn tick(
    root: &Path,
    trabajar: impl FnOnce(&mut ArriendoTick) -> bool,
    relanzar: impl FnOnce(),
) -> Option<bool> {
    let qd = qdir(root);
    let _ = std::fs::create_dir_all(&qd);
    let log = qd.join(TICK_LOG);
    let plazo = qd.join(TICK_PLAZO);
    let actual = Arriendo::leer(&plazo);
    let vivo = actual
        .as_ref()
        .is_some_and(|a| relay_core::proceso::viva_i64(i64::from(a.pid)));
    let yo = i32::try_from(std::process::id()).unwrap_or(0);
    match decidir(actual.as_ref(), relay_core::entorno::epoch_now(), vivo) {
        Decision::Vigente => {
            omitido(root, "otro tick en curso");
            return None;
        }
        Decision::Relevo(causa) => {
            if let Some(a) = &actual {
                if vivo && a.pid != yo {
                    let _ = nix::sys::signal::kill(
                        nix::unistd::Pid::from_raw(a.pid),
                        nix::sys::signal::Signal::SIGTERM,
                    );
                }
                omitido(
                    root,
                    &format!(
                        "anterior {} (fin {:.0}, pid {}): se corta y continúa",
                        causa.texto(),
                        a.fin,
                        a.pid
                    ),
                );
            }
        }
        Decision::SinArriendo => {}
    }
    let Some(guard) = try_tick_lock(&qd.join(TICK_LOCK)) else {
        omitido(root, "otro tick en curso");
        return None;
    };
    let gen = ruta(root, "lanzar", "gen");
    let g0 = numero(&gen, 0);
    linea(&log, &format!("tomó g={g0}"));
    let inicio = relay_core::entorno::epoch_now();
    let mut arriendo = ArriendoTick {
        ruta: plazo,
        yo,
        inicio,
        fin: inicio + TICK_PLAZO_S,
    };
    escribir_plazo(&arriendo.ruta, yo, inicio, arriendo.fin);
    let avance = match try_tick_lock(&qd.join(".lanzar.lock")) {
        None => {
            omitido(root, "candado de lanzamientos tomado");
            None
        }
        Some(sonda) => {
            drop(sonda);
            Some(trabajar(&mut arriendo))
        }
    };
    drop(guard);
    arriendo.soltar();
    let avance = avance?;
    let g1 = numero(&gen, 0);
    let sin = ruta(root, "lanzar", "sin");
    let vacias = if avance {
        let _ = std::fs::write(&sin, "0");
        0
    } else {
        numero(&sin, 1)
    };
    if avance || (g1 > g0 && vacias <= TOPE) {
        linea(&log, &format!("relanza {g0}→{g1}"));
        relanzar();
    } else if g1 > g0 {
        linea(&log, "tope");
    }
    Some(avance)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn tick_lease_with_negative_pid_reads_as_not_held() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let qd = qdir(root);
        std::fs::create_dir_all(&qd).unwrap();
        let fin = relay_core::entorno::epoch_now() + 10_000.0;
        std::fs::write(
            qd.join(TICK_PLAZO),
            serde_json::json!({"pid": -1, "inicio": 0.0, "fin": fin}).to_string(),
        )
        .unwrap();
        let avance = tick(root, |_| true, || {});
        assert_eq!(
            avance,
            Some(true),
            "a lease whose pid is negative is not held"
        );
    }
}
