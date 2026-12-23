//! Tick log of the launcher (RUST-91A-LANZADOR): ports `launch._tick_skip`
//! and `launch._tick_cupo_lleno`. The line and its trim are the consumer's
//! ([`crate::consumidor::linea`]): one log format for every consumer.

use std::path::{Path, PathBuf};

use crate::consumidor;
use crate::cupo::Tipo;

/// Log of every tick, inside the launch queue.
pub const TICK_LOG: &str = "tick.log";
/// Sessions already resumed once by the watcher after their process
/// ended (DEV-CAIDO-SE-REANUDA): one `clave_corte` per line, inside the
/// launch queue. The sweep reads it through [`sesion_reanudada`] so a
/// marked session that is dead again goes `Caido` at once.
pub const REANUDADOS: &str = ".reanudados";

/// The once-per-session mark of a cut turn: `corte:<sesion>`. The same
/// `.reanudados` file carries the watcher's per-command marks
/// (`pid:inicio`); this namespace never collides with them.
#[must_use]
pub fn clave_corte(sesion: &str) -> String {
    format!("corte:{sesion}")
}

/// Margin after an accepted cut resume during which the session may not
/// read busy yet: `session.prompt` queues the message and returns before
/// the session figures occupied, so a sweep in that gap must not read
/// the still-idle session as a second cut (DEV-CAIDO-SE-REANUDA review).
pub const MARGEN_CORTE_ACEPTADO_S: f64 = 60.0;

/// The accepted-resume companion mark of a cut turn:
/// `corte-aceptada:<sesion>:<epoch_s>`. Written only when the harness
/// took the resume; its absence next to a `corte:<sesion>` mark reads as
/// a refused resume.
#[must_use]
pub fn clave_corte_aceptada(sesion: &str, epoch_s: f64) -> String {
    format!("corte-aceptada:{sesion}:{}", epoch_s as i64)
}

/// How a session's cut mark reads at `ahora` (epoch s): no mark, a refused
/// resume (spent at once), an accepted resume still inside
/// [`MARGEN_CORTE_ACEPTADO_S`] (the queue-before-busy gap), or an accepted
/// resume past that margin (a second cut, spent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corte {
    Ninguno,
    Rechazada,
    AceptadaEnMargen,
    AceptadaExpirada,
}

/// Reads the cut mark of `sesion` in `.reanudados` at `ahora`: see [`Corte`].
/// An unreadable file reads as no mark. A malformed accepted line reads as
/// expired: the mark exists, only its instant could not be read.
#[must_use]
pub fn corte_de(root: &Path, sesion: &str, ahora: f64) -> Corte {
    if sesion.is_empty() {
        return Corte::Ninguno;
    }
    let Ok(texto) = std::fs::read_to_string(qdir(root).join(REANUDADOS)) else {
        return Corte::Ninguno;
    };
    let prefijo = format!("corte-aceptada:{sesion}:");
    let mut aceptada: Option<f64> = None;
    let mut rechazada = false;
    for linea in texto.lines() {
        let linea = linea.trim();
        if let Some(resto) = linea.strip_prefix(&prefijo) {
            aceptada = Some(resto.trim().parse::<f64>().unwrap_or(f64::NEG_INFINITY));
        } else if linea == clave_corte(sesion) {
            rechazada = true;
        }
    }
    match aceptada {
        Some(ts) if ahora - ts <= MARGEN_CORTE_ACEPTADO_S => Corte::AceptadaEnMargen,
        Some(_) => Corte::AceptadaExpirada,
        None if rechazada => Corte::Rechazada,
        None => Corte::Ninguno,
    }
}

/// Whether the watcher already spent the one cut resume of `sesion`
/// (resumed, or refused): the mark is written either way, so a second
/// end of that session never resumes again. An empty session, a missing
/// file or an unreadable line reads as never resumed.
#[must_use]
pub fn sesion_reanudada(root: &Path, sesion: &str) -> bool {
    if sesion.is_empty() {
        return false;
    }
    let clave = clave_corte(sesion);
    std::fs::read_to_string(qdir(root).join(REANUDADOS))
        .is_ok_and(|texto| texto.lines().any(|linea| linea.trim() == clave))
}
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

/// A launch failure worth counting (TURNO-NO-RETENIDO): the only motivos
/// that open a pedido's 5-minute account. `uno.rs` builds its skip motivos
/// through [`MotivoFallo::con_detalle`]; nothing downstream re-reads loose
/// motivo strings to tell a failure from a normal wait (`predecesor
/// abierto`, pausa, cuota agotada never open an account).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoFallo {
    EsperaDeServicioORed,
    ErrorAlReservar,
}

impl MotivoFallo {
    /// The recorded motivo text for this failure kind, with its detail.
    pub fn con_detalle(self, detalle: &str) -> String {
        let marca = match self {
            Self::EsperaDeServicioORed => "espera de servicio o red",
            Self::ErrorAlReservar => "error al reservar",
        };
        format!("{marca}: {detalle}")
    }

    fn codigo(self) -> &'static str {
        match self {
            Self::EsperaDeServicioORed => "espera",
            Self::ErrorAlReservar => "reserva",
        }
    }

    fn desde_codigo(codigo: &str) -> Option<Self> {
        match codigo {
            "espera" => Some(Self::EsperaDeServicioORed),
            "reserva" => Some(Self::ErrorAlReservar),
            _ => None,
        }
    }
}

/// One skipped pedido of a quiet tick: its recorded motivo and, when the
/// launcher tried and failed to launch it, the failure kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omitido {
    pub id: String,
    pub motivo: String,
    pub fallo: Option<MotivoFallo>,
}

impl Omitido {
    /// A normal skip (predecessor, pause, spent quota): no failure account.
    pub fn new(id: impl Into<String>, motivo: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            motivo: motivo.into(),
            fallo: None,
        }
    }

    /// A failed launch attempt: opens (or keeps) the pedido's account.
    pub fn con_fallo(id: impl Into<String>, fallo: MotivoFallo, detalle: &str) -> Self {
        Self {
            motivo: fallo.con_detalle(detalle),
            id: id.into(),
            fallo: Some(fallo),
        }
    }
}

/// One pedido's open failure account: when it first failed, with which
/// kind, and the last recorded motivo text.
#[derive(Debug, Clone, PartialEq)]
pub struct FalloPedido {
    pub desde: f64,
    pub motivo: MotivoFallo,
    pub texto: String,
}

/// One open quiet-queue episode: when its first note was written, the
/// last signature (pedidos + motivos), whether the crossing notice
/// already went out, and each failed pedido's own account. Stored in
/// [`COLA_QUIETA_ESTADO`] as a `v2` header (`desde`, avisado, firma)
/// plus one `fallo` line per failed pedido; legacy files (only the
/// signature, or a header without fallo lines) read with no failure
/// accounts, so their pedidos never stop counting for the others.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodioQuieto {
    pub desde: f64,
    pub avisado: bool,
    pub firma: String,
    pub fallos: std::collections::BTreeMap<String, FalloPedido>,
}

impl EpisodioQuieto {
    /// Whether `id`'s own account has been open at least
    /// [`COLA_QUIETA_TOPE_S`] at `ahora` (epoch seconds). No clock of
    /// its own: the caller judges it in its pass against the current
    /// instant. Only that pedido expires; the episode's age and the
    /// other pedidos' accounts are untouched.
    #[must_use]
    pub fn fallo_vencido(&self, id: &str, ahora: f64) -> bool {
        self.fallos
            .get(id)
            .is_some_and(|f| ahora - f.desde >= COLA_QUIETA_TOPE_S)
    }
}

fn escribir_episodio(root: &Path, ep: &EpisodioQuieto) {
    let _ = std::fs::create_dir_all(qdir(root));
    let mut texto = format!("v2\t{}\t{}\t{}", ep.desde, u8::from(ep.avisado), ep.firma);
    for (id, f) in &ep.fallos {
        texto.push_str(&format!(
            "\nfallo\t{}\t{}\t{}\t{}",
            f.desde,
            f.motivo.codigo(),
            id,
            f.texto
        ));
    }
    let _ = std::fs::write(qdir(root).join(COLA_QUIETA_ESTADO), texto);
}

/// The open quiet-queue episode of `root`, if any. A launch closes it
/// ([`cola_activa`]); nothing else does. A file in any other format reads as
/// no episode, so the next note starts the count again.
#[must_use]
pub fn episodio_quieto(root: &Path) -> Option<EpisodioQuieto> {
    let texto = std::fs::read_to_string(qdir(root).join(COLA_QUIETA_ESTADO)).ok()?;
    let mut lineas = texto.lines();
    let mut partes = lineas.next()?.strip_prefix("v2\t")?.splitn(3, '\t');
    let desde = partes.next()?.parse::<f64>().ok()?;
    let avisado = partes.next()? == "1";
    let firma = partes.next()?.to_string();
    let mut fallos = std::collections::BTreeMap::new();
    for linea in lineas {
        let mut p = linea.splitn(5, '\t');
        if p.next() != Some("fallo") {
            continue;
        }
        let (desde_f, codigo, id, detalle) = (p.next(), p.next(), p.next(), p.next());
        if let (Some(desde_f), Some(codigo), Some(id), Some(detalle)) =
            (desde_f, codigo, id, detalle)
        {
            if let (Ok(desde_f), Some(motivo)) =
                (desde_f.parse::<f64>(), MotivoFallo::desde_codigo(codigo))
            {
                fallos.insert(
                    id.to_string(),
                    FalloPedido {
                        desde: desde_f,
                        motivo,
                        texto: detalle.to_string(),
                    },
                );
            }
        }
    }
    Some(EpisodioQuieto {
        desde,
        avisado,
        firma,
        fallos,
    })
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
/// ([`Omitido`] pairs). The same signature (pedidos + motivos) is
/// not repeated until it changes ([`cola_activa`]): one line per episode.
/// Returns the logged line, or `None` when nothing changed or was skipped.
pub fn cola_quieta(root: &Path, omitidos: &[Omitido]) -> Option<String> {
    cola_quieta_en(root, omitidos, relay_core::entorno::epoch_now())
}

/// Opens or refreshes each failed pedido's account: the first failure
/// starts its clock and later failures keep that start (only the kind
/// and recorded texto follow the last failure). Normal skips open
/// nothing.
fn registrar_fallos(ep: &mut EpisodioQuieto, omitidos: &[Omitido], ahora: f64) {
    for o in omitidos {
        let Some(fallo) = o.fallo else {
            continue;
        };
        match ep.fallos.entry(o.id.clone()) {
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(FalloPedido {
                    desde: ahora,
                    motivo: fallo,
                    texto: o.motivo.clone(),
                });
            }
            std::collections::btree_map::Entry::Occupied(mut e) => {
                e.get_mut().motivo = fallo;
                e.get_mut().texto = o.motivo.clone();
            }
        }
    }
}

/// [`cola_quieta`] at a given instant: the episode starts at the first
/// note after the last launch; a changed signature rewrites the note
/// but keeps the original start (and its notice mark), so flipping
/// motivos cannot stretch the episode past the tope. Each failed
/// pedido's account starts at its own first failure, whenever that is.
pub fn cola_quieta_en(root: &Path, omitidos: &[Omitido], ahora: f64) -> Option<String> {
    if omitidos.is_empty() {
        return None;
    }
    let firma = omitidos
        .iter()
        .map(|o| format!("{}: {}", o.id, o.motivo))
        .collect::<Vec<_>>()
        .join("; ");
    match episodio_quieto(root) {
        Some(mut ep) if ep.firma == firma => {
            // Same signature: no new log line, though the note may carry
            // failure accounts the episode still lacks.
            let antes = ep.fallos.clone();
            registrar_fallos(&mut ep, omitidos, ahora);
            if ep.fallos != antes {
                escribir_episodio(root, &ep);
            }
            None
        }
        Some(mut ep) => {
            let linea = omitido(root, &format!("cola quieta: {firma}"));
            ep.firma = firma;
            registrar_fallos(&mut ep, omitidos, ahora);
            escribir_episodio(root, &ep);
            Some(linea)
        }
        None => {
            let linea = omitido(root, &format!("cola quieta: {firma}"));
            let mut ep = EpisodioQuieto {
                desde: ahora,
                avisado: false,
                firma,
                fallos: std::collections::BTreeMap::new(),
            };
            registrar_fallos(&mut ep, omitidos, ahora);
            escribir_episodio(root, &ep);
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
        // A normal skip opens the episode but no failure account: the
        // pedido never expires on a predecessor wait, however long.
        let omitidos = vec![Omitido::new("P0", "predecesor abierto")];
        assert!(cola_quieta_en(root, &omitidos, 1_000.0).is_some());
        let ep = episodio_quieto(root).expect("episode open");
        assert_eq!(ep.desde, 1_000.0);
        assert!(ep.fallos.is_empty(), "a predecessor opens no account");
        assert!(!ep.fallo_vencido("P0", 9_999.0), "never expires");
        // The account starts at the pedido's first failure, not at the
        // episode's first note.
        let fallo = vec![Omitido::con_fallo(
            "P0",
            MotivoFallo::EsperaDeServicioORed,
            "red caida",
        )];
        assert!(cola_quieta_en(root, &fallo, 1_100.0).is_some());
        let ep = episodio_quieto(root).expect("episode open");
        assert_eq!(ep.desde, 1_000.0, "the episode start is the first note's");
        let cuenta = ep.fallos.get("P0").expect("failure account");
        assert_eq!(cuenta.desde, 1_100.0, "the account is the first failure's");
        assert_eq!(cuenta.texto, "espera de servicio o red: red caida");
        assert!(!ep.fallo_vencido("P0", 1_399.0), "before its 5 minutes");
        assert!(ep.fallo_vencido("P0", 1_400.0), "at its 5 minutes");
        // A later failure keeps the original start; the same signature
        // after it stays silent.
        let otro_fallo = vec![Omitido::con_fallo(
            "P0",
            MotivoFallo::ErrorAlReservar,
            "reserva ocupada",
        )];
        assert!(cola_quieta_en(root, &otro_fallo, 1_200.0).is_some());
        assert_eq!(cola_quieta_en(root, &otro_fallo, 1_300.0), None);
        let ep = episodio_quieto(root).expect("episode still open");
        assert_eq!(ep.fallos["P0"].desde, 1_100.0, "first failure stands");
        assert_eq!(ep.fallos["P0"].texto, "error al reservar: reserva ocupada");
        // A changed motivo rewrites the note but not the episode start.
        let otro = vec![Omitido::new("P0", "pausa: nadie lanza")];
        assert!(cola_quieta_en(root, &otro, 1_350.0).is_some());
        let ep = episodio_quieto(root).expect("episode still open");
        assert_eq!(ep.desde, 1_000.0);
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
        assert!(ep.fallos.is_empty(), "a launch closes every account");
    }

    #[test]
    fn a_quiet_queue_file_of_another_format_restarts_the_count() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(qdir(root)).unwrap();
        let omitidos = vec![Omitido::new("P0", "predecesor abierto")];
        for viejo in [
            "1000\t1\tP0: predecesor abierto",
            "P0: predecesor abierto",
            "",
        ] {
            std::fs::write(qdir(root).join(COLA_QUIETA_ESTADO), viejo).unwrap();
            assert!(cola_quieta_en(root, &omitidos, 2_000.0).is_some());
            let ep = episodio_quieto(root).expect("a new episode");
            assert_eq!(ep.desde, 2_000.0, "{viejo:?}");
            assert!(!ep.avisado, "{viejo:?}");
        }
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
