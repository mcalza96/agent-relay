//! Wake nucleus: one wake-up per unread batch, decided in pure functions.
//! Ports `wakeup/wake_core.py`; only `.wakes.log` is touched here.
//! `_accion_previa` is not ported (dead in production).

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::path::Path;

use relay_harness::Harness;

use crate::despertar_log::{cola_log, leer_log, no_despertable_anunciado, ultimo_despertar};

/// Labels that may wait for the next wake when the mailbox woke recently.
pub const AGRUPABLES: [&str; 2] = ["aviso", "oportunidades"];

/// Anti-hang cap: a healthy turn takes 1-3 rounds; the cap only trips when
/// `anunciados` never advances.
pub const TOPE_RONDAS: u32 = 100;

/// `[tag]` label of a message, lowercased; `""` when tagless.
#[must_use]
pub fn etiqueta_de(texto: &str) -> String {
    texto
        .strip_prefix('[')
        .and_then(|resto| resto.find(']').map(|fin| resto[..fin].to_lowercase()))
        .unwrap_or_default()
}

/// Whether a message text may wait for the next wake.
#[must_use]
pub fn es_agrupable(texto: &str) -> bool {
    AGRUPABLES.contains(&etiqueta_de(texto).as_str())
}

/// One unread message for the round decision.
#[derive(Debug, Clone)]
pub struct NoLeido {
    /// Message id.
    pub id: String,
    /// Full text (only its tag decides grouping).
    pub texto: String,
}

/// Everything the round needs, already resolved by the caller.
#[derive(Debug, Clone)]
pub struct Ronda {
    /// Unread messages right now.
    pub mensajes: Vec<NoLeido>,
    /// Ids already announced to `sid`.
    pub anunciados: HashSet<String>,
    /// Session bound to the mailbox (`None` = the harness tracks none).
    pub sid: Option<String>,
    /// The harness lets this session wake.
    pub despertable: bool,
    /// The `skipped: no despertable` mark is already logged.
    pub no_despertable_ya: bool,
    /// Last wake of this mailbox (tail scan).
    pub ultimo: Option<f64>,
    /// Now (epoch seconds, caller clock).
    pub ahora: f64,
    /// Grouping window in seconds (0 disables grouping).
    pub ventana_s: f64,
    /// The session is busy right now.
    pub ocupada: bool,
}

/// What the round decides; effects stay with the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Directiva {
    /// Nothing unread, or everything already announced.
    NadaNuevo,
    /// No session bound: report `mensaje_sin_sesion`.
    SinSesion,
    /// Interactive session that opts out.
    NoDespertable,
    /// The opt-out is already logged: report it, never record it twice.
    NoDespertableYa,
    /// Everything new is groupable and the last wake is recent: wait.
    Agrupado { nuevos: Vec<String> },
    /// Session busy: log and end at once, the retry is someone else's turn.
    Ocupada,
    /// Deliver a notice for the unread ids.
    Entregar,
}

/// Pure round decision: the nucleus decides, the caller executes.
#[must_use]
pub fn decidir_ronda(ronda: &Ronda) -> Directiva {
    if ronda.mensajes.is_empty() {
        return Directiva::NadaNuevo;
    }
    if ronda.sid.is_none() {
        return Directiva::SinSesion;
    }
    if !ronda.despertable {
        if ronda.no_despertable_ya {
            return Directiva::NoDespertableYa;
        }
        return Directiva::NoDespertable;
    }
    let nuevos: Vec<String> = ronda
        .mensajes
        .iter()
        .filter(|m| !ronda.anunciados.contains(&m.id))
        .map(|m| m.id.clone())
        .collect();
    if nuevos.is_empty() {
        return Directiva::NadaNuevo;
    }
    if ronda.mensajes.iter().all(|m| es_agrupable(&m.texto))
        && ronda.ventana_s > 0.0
        && ronda
            .ultimo
            .is_some_and(|u| ronda.ahora - u < ronda.ventana_s)
    {
        return Directiva::Agrupado { nuevos };
    }
    if ronda.ocupada {
        return Directiva::Ocupada;
    }
    Directiva::Entregar
}

/// Outcome builders the loop needs from the caller.
#[allow(clippy::type_complexity)]
pub struct Puerta<'a> {
    /// Builds the notice for `ids`; returns the notice and the ids it covers.
    pub construir_aviso: &'a mut dyn FnMut(&[String]) -> (String, Vec<String>),
    /// Records the decision line (appends to `.wakes.log`).
    pub registrar_decision: &'a mut dyn FnMut(&str),
    /// Line when no session is bound.
    pub mensaje_sin_sesion: &'a dyn Fn() -> String,
    /// Auxiliary per-round observation; failures never block the wake.
    pub observar_ronda: Option<&'a mut dyn FnMut(&[NoLeido])>,
    /// Auxiliary no-session alarm; failures never block the wake.
    pub avisar_sin_sesion: Option<&'a mut dyn FnMut(&[NoLeido])>,
    /// What the driver saw after the turn (`None` = nothing new).
    pub tras_entregar: Option<&'a mut dyn FnMut(&str) -> Option<String>>,
}

/// Wakes the mailbox session while new unread ids arrive; returns the line.
///
/// Mirrors `bucle_despertar`: each round the caller lists the unread, the
/// nucleus decides, the harness delivers. One notice per sleeping batch;
/// busy ends the loop at once.
#[allow(clippy::too_many_arguments)]
pub fn bucle<H: Harness>(
    root: &Path,
    buzon: &str,
    harness: &mut H,
    no_leidos: &mut dyn FnMut() -> Vec<NoLeido>,
    anunciados: &dyn Fn(&str) -> HashSet<String>,
    puerta: &mut Puerta<'_>,
    ventana_s: f64,
    ahora: &dyn Fn() -> f64,
) -> String {
    let mut rondas: u32 = 0;
    loop {
        let mensajes = no_leidos();
        if mensajes.is_empty() {
            return "nothing new unread".to_string();
        }
        if let Some(observar) = puerta.observar_ronda.as_deref_mut() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                observar(&mensajes);
            }));
        }
        let sid = harness.encontrar_sesion(buzon);
        let contenido = leer_log(root);
        // Already announced as not wakeable: the session is not read again.
        let ya = sid
            .as_ref()
            .is_some_and(|s| no_despertable_anunciado(&contenido, buzon, s));
        let ronda = Ronda {
            anunciados: sid.as_ref().map_or_else(HashSet::new, |s| anunciados(s)),
            mensajes: mensajes.clone(),
            despertable: !ya && sid.as_ref().is_none_or(|s| harness.despertable(s)),
            no_despertable_ya: ya,
            ultimo: ultimo_despertar(cola_log(contenido.as_bytes()), buzon),
            ahora: ahora(),
            ventana_s,
            ocupada: sid.as_ref().is_some_and(|s| harness.ocupada(s)),
            sid,
        };
        match decidir_ronda(&ronda) {
            Directiva::NadaNuevo => return "nothing new unread".to_string(),
            Directiva::SinSesion => {
                if let Some(avisar) = puerta.avisar_sin_sesion.as_deref_mut() {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        avisar(&mensajes);
                    }));
                }
                let que = (puerta.mensaje_sin_sesion)();
                (puerta.registrar_decision)(&que);
                return que;
            }
            Directiva::NoDespertable => {
                let Some(sid) = ronda.sid.clone() else {
                    return (puerta.mensaje_sin_sesion)();
                };
                let que = format!("skipped: {sid} no despertable por CLI (sesión interactiva)");
                (puerta.registrar_decision)(&que);
                return que;
            }
            Directiva::NoDespertableYa => {
                // Already on the log: report it, never record it twice.
                let Some(sid) = ronda.sid.clone() else {
                    return (puerta.mensaje_sin_sesion)();
                };
                return format!("skipped: {sid} no despertable por CLI (sesión interactiva)");
            }
            Directiva::Agrupado { nuevos } => {
                let Some(sid) = ronda.sid.clone() else {
                    return (puerta.mensaje_sin_sesion)();
                };
                let que = format!("agrupado: {sid} espera {}", nuevos.join(" "));
                (puerta.registrar_decision)(&que);
                return que;
            }
            Directiva::Ocupada => {
                let Some(sid) = ronda.sid.clone() else {
                    return (puerta.mensaje_sin_sesion)();
                };
                let que = format!("busy: {sid}");
                (puerta.registrar_decision)(&que);
                return que;
            }
            Directiva::Entregar => {
                let Some(sid) = ronda.sid.clone() else {
                    return (puerta.mensaje_sin_sesion)();
                };
                let ids: Vec<String> = no_leidos().iter().map(|m| m.id.clone()).collect();
                let (aviso, cargados) = (puerta.construir_aviso)(&ids);
                let cargados = if cargados.is_empty() { ids } else { cargados };
                let que = format!("woke {sid} for {}", cargados.join(" "));
                if cargados.is_empty() {
                    return que;
                }
                if !harness.entregar(&sid, &aviso) {
                    return "wake not sent; mail remains unread".to_string();
                }
                (puerta.registrar_decision)(&que);
                if let Some(tras) = puerta.tras_entregar.as_deref_mut() {
                    if let Some(sufijo) = tras(&sid) {
                        return format!("{que}; {sufijo}");
                    }
                }
                rondas += 1;
                if rondas >= TOPE_RONDAS {
                    let que = format!(
                        "error: tope de rondas ({TOPE_RONDAS}): {sid} recibe pero anunciados no avanza"
                    );
                    (puerta.registrar_decision)(&que);
                    return que;
                }
            }
        }
    }
}
