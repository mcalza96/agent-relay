//! Tick log of the launcher (RUST-91A-LANZADOR): ports `launch._tick_skip`
//! and `launch._tick_cupo_lleno`. The line and its trim are the consumer's
//! ([`crate::consumidor::linea`]): one log format for every consumer.

use std::path::{Path, PathBuf};

use crate::consumidor;
use crate::cupo::Tipo;

/// Log of every tick, inside the launch queue.
pub const TICK_LOG: &str = "tick.log";
/// The tick lock file inside [`qdir`] (one tick at a time).
pub const TICK_LOCK: &str = "lanzar.lock";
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

/// Signature of the low-disk episode: while this file stands the PO
/// already heard, so the launcher cleans and logs but does not renotify.
pub const DISCO_BAJO_ESTADO: &str = ".disco-bajo";

/// Notes the low-disk refusal once per episode (MAQUINA-DESPIERTA-DISCO):
/// the first refusal logs the line and returns it so the caller notifies
/// the PO; later refusals of the same episode return `None`. The caller
/// clears the episode with [`disco_ok`] once the disk recovers.
pub fn disco_bajo(root: &Path, motivo: &str) -> Option<String> {
    let ruta = qdir(root).join(DISCO_BAJO_ESTADO);
    if ruta.is_file() {
        return None;
    }
    let linea = omitido(root, &format!("disco bajo: {motivo} (PO avisado)"));
    let _ = std::fs::write(ruta, motivo);
    Some(linea)
}

/// The disk recovered: the next refusal notifies again.
pub fn disco_ok(root: &Path) {
    let _ = std::fs::remove_file(qdir(root).join(DISCO_BAJO_ESTADO));
}

/// Notes the full quota of one lane only when its count changed
/// (CUPO-MOTIVO-EN-LOG).
///
/// The signature includes the «unknown» handles because they inflate the
/// count. Returns the logged line, or `None` when nothing changed.
pub fn cupo_lleno(
    root: &Path,
    tipo: Tipo,
    conteo: usize,
    desconocidos: usize,
    tope: usize,
    razon: Option<&str>,
) -> Option<String> {
    let ruta = qdir(root).join(format!("{CUPO_LLENO_ESTADO}-{}", tipo.clave()));
    let firma = format!("{conteo}/{desconocidos}/{}", razon.unwrap_or(""));
    if std::fs::read_to_string(&ruta).is_ok_and(|a| a.trim() == firma) {
        return None;
    }
    let motivo = razon.map(|r| format!(": {r}")).unwrap_or_default();
    let linea = omitido(
        root,
        &format!(
            "cupo lleno {} {conteo}/{tope}; {desconocidos} en desconocido{motivo}",
            tipo.clave()
        ),
    );
    let _ = std::fs::write(&ruta, firma);
    Some(linea)
}

/// With room again, the next refusal of the lane is logged.
pub fn cupo_libre(root: &Path, tipo: Tipo) {
    let _ = std::fs::remove_file(qdir(root).join(format!("{CUPO_LLENO_ESTADO}-{}", tipo.clave())));
}

/// Signature of the last quiet-queue note. It lives on disk, like
/// [`CUPO_LLENO_ESTADO`], so the episode is deduplicated across processes.
pub const COLA_QUIETA_ESTADO: &str = ".cola-quieta";

/// Notes a tick that launched nothing though its lane had room: one line
/// in `tick.log` with every pending pedido and why it was skipped
/// (`(pedido, motivo)` pairs). The same signature (pedidos + motivos) is
/// not repeated until it changes ([`cola_activa`]): one line per episode.
/// Returns the logged line, or `None` when nothing changed or was skipped.
pub fn cola_quieta(root: &Path, omitidos: &[(String, String)]) -> Option<String> {
    if omitidos.is_empty() {
        return None;
    }
    let firma = omitidos
        .iter()
        .map(|(id, motivo)| format!("{id}: {motivo}"))
        .collect::<Vec<_>>()
        .join("; ");
    let ruta = qdir(root).join(COLA_QUIETA_ESTADO);
    if std::fs::read_to_string(&ruta).is_ok_and(|a| a.trim() == firma) {
        return None;
    }
    let linea = omitido(root, &format!("cola quieta: {firma}"));
    let _ = std::fs::write(&ruta, &firma);
    Some(linea)
}

/// Something launched: the next quiet queue is logged again, even with
/// the same signature.
pub fn cola_activa(root: &Path) {
    let _ = std::fs::remove_file(qdir(root).join(COLA_QUIETA_ESTADO));
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pruebas {
    use super::*;

    #[test]
    fn disco_bajo_avisa_una_vez_por_episodio() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let primera = disco_bajo(root, "free disk 10 GB < 15 GB");
        assert!(primera.is_some(), "the first refusal notifies");
        assert!(primera.unwrap().contains("disco bajo"));
        assert!(
            disco_bajo(root, "free disk 9 GB < 15 GB").is_none(),
            "the episode stays silent"
        );
        disco_ok(root);
        assert!(
            disco_bajo(root, "free disk 9 GB < 15 GB").is_some(),
            "recovered disk notifies again"
        );
    }
}
