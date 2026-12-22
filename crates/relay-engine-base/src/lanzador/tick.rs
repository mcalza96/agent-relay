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

/// How long a quiet-queue episode may hold the arrival line before its
/// pedidos stop counting for the others (TURNO-NO-RETENIDO): 5 minutes
/// from the episode's start, judged in the pass that asks.
pub const COLA_QUIETA_TOPE_S: f64 = 300.0;

/// One open quiet-queue episode: when its first note was written, the
/// last signature (pedidos + motivos) and whether the crossing notice
/// already went out. Stored as `<desde>\t<avisado>\t<firma>` in
/// [`COLA_QUIETA_ESTADO`]; a legacy file holding only the signature
/// reads its start from its mtime.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodioQuieto {
    pub desde: f64,
    pub avisado: bool,
    pub firma: String,
}

fn escribir_episodio(root: &Path, ep: &EpisodioQuieto) {
    let _ = std::fs::create_dir_all(qdir(root));
    let _ = std::fs::write(
        qdir(root).join(COLA_QUIETA_ESTADO),
        format!("{}\t{}\t{}", ep.desde, u8::from(ep.avisado), ep.firma),
    );
}

/// The open quiet-queue episode of `root`, if any. A launch closes it
/// ([`cola_activa`]); nothing else does.
#[must_use]
pub fn episodio_quieto(root: &Path) -> Option<EpisodioQuieto> {
    let ruta = qdir(root).join(COLA_QUIETA_ESTADO);
    let texto = std::fs::read_to_string(&ruta).ok()?;
    let mut partes = texto.trim_end_matches(['\n', '\r']).splitn(3, '\t');
    if let (Some(desde), Some(avisado), Some(firma)) = (partes.next(), partes.next(), partes.next())
    {
        if let Ok(desde) = desde.parse::<f64>() {
            return Some(EpisodioQuieto {
                desde,
                avisado: avisado == "1",
                firma: firma.to_string(),
            });
        }
    }
    let desde = std::fs::metadata(&ruta)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64());
    Some(EpisodioQuieto {
        desde,
        avisado: false,
        firma: texto.trim().to_string(),
    })
}

/// Whether the episode has been open at least [`COLA_QUIETA_TOPE_S`]
/// at `ahora` (epoch seconds). No clock of its own: the caller judges
/// it in its pass against the current instant.
#[must_use]
pub fn cola_quieta_vencida(ep: &EpisodioQuieto, ahora: f64) -> bool {
    ahora - ep.desde >= COLA_QUIETA_TOPE_S
}

/// Marks the open episode as already noticed; `true` only when this
/// call flipped the mark, so one episode sends one notice.
pub fn marcar_cola_quieta_avisada(root: &Path) -> bool {
    let Some(mut ep) = episodio_quieto(root) else {
        return false;
    };
    if ep.avisado {
        return false;
    }
    ep.avisado = true;
    escribir_episodio(root, &ep);
    true
}

/// Notes a tick that launched nothing though its lane had room: one line
/// in `tick.log` with every pending pedido and why it was skipped
/// (`(pedido, motivo)` pairs). The same signature (pedidos + motivos) is
/// not repeated until it changes ([`cola_activa`]): one line per episode.
/// Returns the logged line, or `None` when nothing changed or was skipped.
pub fn cola_quieta(root: &Path, omitidos: &[(String, String)]) -> Option<String> {
    cola_quieta_en(root, omitidos, relay_core::entorno::epoch_now())
}

/// [`cola_quieta`] at a given instant: the episode starts at the first
/// note after the last launch; a changed signature rewrites the note
/// but keeps the original start (and its notice mark), so flipping
/// motivos cannot stretch the episode past the tope.
pub fn cola_quieta_en(root: &Path, omitidos: &[(String, String)], ahora: f64) -> Option<String> {
    if omitidos.is_empty() {
        return None;
    }
    let firma = omitidos
        .iter()
        .map(|(id, motivo)| format!("{id}: {motivo}"))
        .collect::<Vec<_>>()
        .join("; ");
    match episodio_quieto(root) {
        Some(ep) if ep.firma == firma => None,
        Some(mut ep) => {
            let linea = omitido(root, &format!("cola quieta: {firma}"));
            ep.firma = firma;
            escribir_episodio(root, &ep);
            Some(linea)
        }
        None => {
            let linea = omitido(root, &format!("cola quieta: {firma}"));
            escribir_episodio(
                root,
                &EpisodioQuieto {
                    desde: ahora,
                    avisado: false,
                    firma,
                },
            );
            Some(linea)
        }
    }
}

/// Something launched: the quiet episode closes (its pedidos count in
/// arrival order again, by their original time) and the next quiet
/// queue is logged again, even with the same signature.
pub fn cola_activa(root: &Path) {
    let _ = std::fs::remove_file(qdir(root).join(COLA_QUIETA_ESTADO));
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pruebas {
    use super::*;

    #[test]
    fn el_episodio_quieto_conserva_su_inicio_entre_firmas() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let omitidos = vec![("P0".to_string(), "predecesor abierto".to_string())];
        assert!(cola_quieta_en(root, &omitidos, 1_000.0).is_some());
        let ep = episodio_quieto(root).expect("episode open");
        assert_eq!(ep.desde, 1_000.0);
        assert!(!cola_quieta_vencida(&ep, 1_299.0), "before the 5 minutes");
        assert!(cola_quieta_vencida(&ep, 1_300.0), "at the 5 minutes");
        // A changed motivo rewrites the note but not the start, and the
        // same signature after it stays silent.
        let otro = vec![("P0".to_string(), "pausa: nadie lanza".to_string())];
        assert!(cola_quieta_en(root, &otro, 1_100.0).is_some());
        assert_eq!(cola_quieta_en(root, &otro, 1_200.0), None);
        let ep = episodio_quieto(root).expect("episode still open");
        assert_eq!(ep.desde, 1_000.0, "the start is the first note's");
        assert_eq!(ep.firma, "P0: pausa: nadie lanza");
        // One notice mark per episode; a launch closes and reopens it.
        assert!(marcar_cola_quieta_avisada(root));
        assert!(!marcar_cola_quieta_avisada(root), "already noticed");
        cola_activa(root);
        assert!(episodio_quieto(root).is_none(), "a launch closes it");
        assert!(cola_quieta_en(root, &otro, 2_000.0).is_some());
        let ep = episodio_quieto(root).expect("new episode");
        assert_eq!(ep.desde, 2_000.0);
        assert!(!ep.avisado, "the new episode may notice again");
    }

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
