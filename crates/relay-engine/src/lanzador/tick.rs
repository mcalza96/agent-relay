//! Tick log of the launcher (RUST-91A-LANZADOR): ports `launch._tick_skip`
//! and `launch._tick_cupo_lleno`. The line and its trim are the consumer's
//! ([`crate::consumidor::linea`]): one log format for every consumer.

use std::path::{Path, PathBuf};

use crate::consumidor;

/// Log of every tick, inside the launch queue.
pub const TICK_LOG: &str = "tick.log";
/// Signature of the last «quota full» note. It lives on disk, not in memory.
///
/// FUENTE-UNICA-R5 decision (with evidence): the flag stays a file in
/// `qdir`. It is not receipt or queue state — it only deduplicates a tick
/// log line across processes, nothing else reads it (verified: the only
/// references are this module, `TickReal`'s two calls and one test), and
/// the plan's «stays» list sanctions flags outside the base. Moving a log
/// signature into `eventos.db` would buy a table for a line trim.
pub const CUPO_LLENO_ESTADO: &str = ".cupo-lleno";

/// The launch queue directory of an inbox.
pub fn qdir(root: &Path) -> PathBuf {
    root.join(".lanzar")
}

/// The tick is not queued: the reason goes to the log; returns the line for stdout.
pub fn omitido(root: &Path, motivo: &str) -> String {
    let texto = format!("tick omitido: {motivo}");
    let _ = std::fs::create_dir_all(qdir(root));
    consumidor::linea(&qdir(root).join(TICK_LOG), &texto);
    format!("{} {texto}", consumidor::ahora_iso())
}

/// Notes the full quota only when the count changed (CUPO-MOTIVO-EN-LOG).
///
/// The signature includes the «unknown» handles because they inflate the
/// count. Returns the logged line, or `None` when nothing changed.
pub fn cupo_lleno(
    root: &Path,
    conteo: usize,
    desconocidos: usize,
    tope: usize,
    razon: Option<&str>,
) -> Option<String> {
    let ruta = qdir(root).join(CUPO_LLENO_ESTADO);
    let firma = format!("{conteo}/{desconocidos}/{}", razon.unwrap_or(""));
    if std::fs::read_to_string(&ruta).is_ok_and(|a| a.trim() == firma) {
        return None;
    }
    let motivo = razon.map(|r| format!(": {r}")).unwrap_or_default();
    let linea = omitido(
        root,
        &format!("cupo lleno {conteo}/{tope}; {desconocidos} en desconocido{motivo}"),
    );
    let _ = std::fs::write(&ruta, firma);
    Some(linea)
}

/// With room again, the next refusal is logged.
pub fn cupo_libre(root: &Path) {
    let _ = std::fs::remove_file(qdir(root).join(CUPO_LLENO_ESTADO));
}
