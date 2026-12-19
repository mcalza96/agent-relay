//! `Harness` trait: the seam the engine wakes through.
//!
//! Ports the driver contract from `wakeup/wake_core.py`: three operations
//! (`encontrar_sesion`, `ocupada`, `entregar`) plus the anchor-compaction
//! probe. The nucleus never names a harness and never reads its store:
//! everything harness-specific arrives injected here. Only the trait lives
//! in this ticket; adapters implement it in RUST-90/91.

#![forbid(unsafe_code)]

/// Session driver as seen by the wake nucleus.
pub trait Harness {
    /// Session id currently bound to `buzon`, if the harness tracks one.
    fn encontrar_sesion(&self, buzon: &str) -> Option<String>;

    /// Whether `sesion` is busy right now. Busy never waits: the round ends
    /// at once and the next sweep (or mailbox write) retries.
    fn ocupada(&self, sesion: &str) -> bool;

    /// Whether `sesion` accepts a wake (interactive sessions opt out).
    fn despertable(&self, _sesion: &str) -> bool {
        true
    }

    /// Deliver `aviso` to `sesion`; `true` means the notice went out.
    fn entregar(&mut self, sesion: &str, aviso: &str) -> bool;

    /// Whether `sesion` compacted since `ts` (epoch seconds). `None` means
    /// the harness cannot tell; the anchor-once rule then skips condition c.
    fn compacto_desde(&self, _sesion: &str, _ts: f64) -> Option<bool> {
        None
    }

    /// Context tokens of `sesion` when the harness can read them; `None` if not.
    fn contexto(&self, _sesion: &str) -> Option<i64> {
        None
    }

    /// Asks the harness to compact `sesion`; `false` when unsupported or refused.
    fn compactar(&mut self, _sesion: &str) -> bool {
        false
    }

    /// Puts `sesion` on `modelo` before a notice; `Ok(false)` when unsupported.
    ///
    /// # Errors
    /// When the harness refuses the switch.
    fn fijar_modelo(&mut self, _sesion: &str, _modelo: &str) -> Result<bool, String> {
        Ok(false)
    }

    /// The error of `sesion` when its last turn ended failed or was
    /// interrupted, else `None`.
    /// The launcher reaps such devs: they died without a report.
    fn sesion_fallida(&self, _sesion: &str) -> Option<String> {
        None
    }

    /// Stop `sesion` and whatever it runs. Idempotent: a session already
    /// stopped, or none, is a proof of absence. The default is a harness
    /// without an interrupt: it stops nothing (never a guessed PID) and says
    /// why as `SinPrueba`.
    fn detener(&self, _sesion: &str) -> relay_core::proceso::Detencion {
        relay_core::proceso::Detencion::SinPrueba("el harness no soporta interrumpir".to_string())
    }

    /// Wake `sesion` of `buzon` with `aviso`. The engine runs `Despertar`
    /// effects through this single entry point, never through the pieces.
    fn despertar(&mut self, buzon: &str, sesion: &str, aviso: &str) -> bool {
        let _ = buzon;
        if self.ocupada(sesion) {
            return false;
        }
        self.entregar(sesion, aviso)
    }
}
