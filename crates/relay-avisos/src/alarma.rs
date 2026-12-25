//! ALARMA-SALE-POR-CANAL: alarms that leave through the user channel
//! (`relay canal`) when the mailbox notice cannot reach anyone.
//!
//! Two alarms exist. The supervisor alarm fires when the pass escalates
//! an obligation held by the `po` or `tecnica` mailbox to the owner and
//! that mailbox gave no signal (an ack of its own, or a message it
//! sent) since the obligation's quiet clock started; the
//! "supervisor sin proceso" notice always fires it. One alarm per
//! silence episode and project, however many obligations expire in it.
//! The disk alarm fires when low disk stops launches, once per 24 h
//! per machine however many projects see it.
//!
//! A pending alarm is stored (before the mailbox notice is written)
//! in `estado_residual` under an `alarma:` key with an idempotent
//! episode key, and marked sent only after the channel accepts it.
//! The pass never waits: it releases a detached `relay canal
//! enviar-pendientes <root>` process, which takes the machine lock,
//! sends what is pending under it and ends. Failures stay pending
//! and are retried by later passes for 24 h (at-least-once). Without
//! a configured channel nothing is stored and nothing is launched.

use std::path::Path;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use relay_log::compromiso::Encargo;

use crate::Error;

/// Seconds a failed alarm stays retryable.
pub const REINTENTO_SECS: i64 = 24 * 60 * 60;

/// One pending alarm as stored in `estado_residual`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pendiente {
    /// Template text the channel receives verbatim.
    pub texto: String,
    /// `pendiente`, `enviada` or `expirada`.
    pub estado: String,
    /// `supervisor` or `disco`.
    pub tipo: String,
    /// Epoch the alarm was first stored (retry window anchor).
    pub creada_epoch: i64,
    /// Epoch a successful send was recorded, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enviada_epoch: Option<i64>,
    /// Failed drain attempts so far.
    #[serde(default)]
    pub intentos: i64,
    /// Last send failure, when it is not the first attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultimo_error: Option<String>,
    /// Held the `po`/`tecnica` mailbox of a supervisor alarm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buzon: Option<String>,
    /// Last signal epoch of that mailbox (episode key), if it ever
    /// signalled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultima_senal_epoch: Option<i64>,
    /// Free GB of a disk alarm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub libre_gb: Option<f64>,
    /// Suppressed by the machine's earlier disk alarm within 24 h.
    #[serde(default)]
    pub suprimida: bool,
}

/// What one drain did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResumenEnvio {
    /// Keys sent this drain.
    pub enviadas: Vec<String>,
    /// Keys whose send failed (still pending, retried later).
    pub fallidas: Vec<String>,
    /// Keys no longer attempted (expired, or suppressed disco).
    pub omitidas: Vec<String>,
}

/// Whether the user channel is configured for `raiz`: active and not
/// excluded for the root or its parent (an `excluir` entry names the
/// gestion/repo, the pass root may be its inbox).
#[must_use]
pub fn canal_activa_para(raiz: &Path) -> bool {
    let Some(dir) = relay_core::entorno::agent_relay_dir() else {
        return false;
    };
    let Ok(cfg) = relay_config::alarma::leer_en(&dir) else {
        return false;
    };
    cfg.activa() && !cfg.excluido_para(raiz) && raiz.parent().is_none_or(|p| !cfg.excluido_para(p))
}

/// Project name for a template: the final component of `raiz` (its
/// parent's when the root is the `inbox` itself), never a route.
/// Fallback: `proyecto`.
#[must_use]
pub fn nombre_proyecto(raiz: &Path) -> String {
    fn componente(ruta: &Path) -> Option<String> {
        ruta.file_name().map(|n| n.to_string_lossy().into_owned())
    }
    let propio = componente(raiz);
    let elegido = match propio.as_deref() {
        Some("inbox") => raiz.parent().and_then(componente).or(propio),
        otro => otro.map(str::to_string).or_else(|| componente(raiz)),
    };
    let limpio: String = elegido
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
        .take(40)
        .collect();
    if limpio.is_empty() {
        "proyecto".to_string()
    } else {
        limpio
    }
}

/// A duration in words: `45 min`, `2 h 5 min`, `1 d 2 h`.
#[must_use]
pub fn duracion_texto(secs: i64) -> String {
    let secs = secs.max(0);
    let dias = secs / 86_400;
    let horas = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    if dias > 0 {
        format!("{dias} d {horas} h")
    } else if horas > 0 {
        format!("{horas} h {mins} min")
    } else if mins > 0 {
        format!("{mins} min")
    } else {
        "<1 min".to_string()
    }
}

/// What a supervisor alarm names about its oldest obligation: ticket
/// (or `pedido:` object), or neither. Never a route or a body.
fn que_de(e: &Encargo) -> String {
    if let Some(ticket) = crate::compromiso::ticket_de(e) {
        format!("ticket {ticket}")
    } else if let Some(pid) = e.objeto.as_deref().and_then(|o| o.strip_prefix("pedido:")) {
        format!("pedido {pid}")
    } else {
        "sin ticket".to_string()
    }
}

/// Supervisor template (point 5): project, who, how long, message id
/// and ticket of the oldest obligation, and how many are overdue.
#[must_use]
pub fn texto_supervisor(
    proyecto: &str,
    buzon: &str,
    sin_proceso: bool,
    silencio_secs: i64,
    n_obligaciones: usize,
    antigua: &Encargo,
) -> String {
    let (titulo, quien) = if sin_proceso {
        (
            format!("[alarma supervisor-sin-proceso] proyecto {proyecto}"),
            buzon,
        )
    } else {
        (
            format!("[alarma supervisor-sin-senal] proyecto {proyecto}"),
            buzon,
        )
    };
    format!(
        "{titulo}: {quien} sin proceso hace {}; {} obligación(es) vencida(s) \
         escalada(s) al dueño; la más antigua es {} ({}).",
        duracion_texto(silencio_secs),
        n_obligaciones,
        antigua.id,
        que_de(antigua),
    )
}

/// Disk template (point 5): project and free GB. Never routes.
#[must_use]
pub fn texto_disco(proyecto: &str, libre_gb: f64, minimo_gb: f64) -> String {
    format!(
        "[alarma disco-bajo] proyecto {proyecto}: {libre_gb:.1} GB libres \
         (mínimo {minimo_gb:.0} GB); los lanzamientos están detenidos."
    )
}

fn leer_pendiente(base: &Connection, clave: &str) -> Option<Pendiente> {
    let datos = relay_log::estado::leer_base(base, clave)?;
    serde_json::from_str(&datos).ok()
}

fn guardar(base: &Connection, clave: &str, p: &Pendiente, cuando: &str) -> Result<(), Error> {
    let datos = serde_json::to_string(p).map_err(|e| Error::Json {
        path: "alarma".to_string(),
        reason: format!("alarm payload does not serialize: {e}"),
    })?;
    relay_log::estado::registrar(base, clave, &datos, cuando)?;
    Ok(())
}

/// Stores the supervisor alarm for this silence episode when the
/// trigger qualifies, before the pass writes the owner notice.
/// Returns true when a new pending row was stored. `sin_proceso`
/// (the «supervisor sin proceso» notice) never waits for a signal.
#[allow(clippy::too_many_arguments)]
pub fn asegurar_supervisor(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    cuando: &str,
    titular: &str,
    disparadora: &Encargo,
    plazo_secs: i64,
    sin_proceso: bool,
) -> Result<bool, Error> {
    let ultima = relay_log::buzon::ultima_senal(base, titular)?;
    let quieto_trigger = relay_core::epoch_of(disparadora.quieto_desde()).unwrap_or(ahora);
    if !sin_proceso && ultima.is_some_and(|s| s >= quieto_trigger) {
        // The holder signalled since this obligation's term started:
        // the mailbox notice is enough, no alarm.
        return Ok(false);
    }
    let episodio = ultima.unwrap_or(0);
    let clave = format!("alarma:supervisor:{titular}:{episodio}");
    if leer_pendiente(base, &clave).is_some() {
        // One alarm per episode: pending, sent or expired, it stands.
        return Ok(false);
    }
    // How many of the holder's obligations are overdue in this same
    // silence, and which is oldest. The trigger always counts.
    let plazo = if plazo_secs > 0 { plazo_secs } else { 1 };
    let mut candidatas: Vec<(i64, Encargo)> = Vec::new();
    for e in relay_log::compromiso::abiertas_de(base, titular)? {
        let Some(quieto) = relay_core::epoch_of(e.quieto_desde()) else {
            continue;
        };
        let es_trigger = e.id == disparadora.id && e.para == disparadora.para;
        if !es_trigger && ahora.saturating_sub(quieto) < plazo {
            continue;
        }
        if ultima.is_some_and(|s| s >= quieto) && !es_trigger {
            continue;
        }
        candidatas.push((quieto, e));
    }
    if candidatas.is_empty() {
        candidatas.push((quieto_trigger, disparadora.clone()));
    }
    candidatas.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
    let (quieto_antigua, antigua) = candidatas
        .first()
        .ok_or_else(|| Error::Drenaje("alarm without an obligation".to_string()))?;
    let silencio = if sin_proceso {
        ahora.saturating_sub(*quieto_antigua)
    } else {
        ahora.saturating_sub(ultima.unwrap_or(*quieto_antigua))
    };
    let texto = texto_supervisor(
        &nombre_proyecto(raiz),
        titular,
        sin_proceso,
        silencio,
        candidatas.len(),
        antigua,
    );
    let pendiente = Pendiente {
        texto,
        estado: "pendiente".to_string(),
        tipo: "supervisor".to_string(),
        creada_epoch: ahora,
        enviada_epoch: None,
        intentos: 0,
        ultimo_error: None,
        buzon: Some(titular.to_string()),
        ultima_senal_epoch: ultima,
        libre_gb: None,
        suprimida: false,
    };
    let datos = serde_json::to_string(&pendiente).map_err(|e| Error::Json {
        path: "alarma".to_string(),
        reason: format!("alarm payload does not serialize: {e}"),
    })?;
    relay_log::estado::registrar_si_ausente(base, &clave, &datos, cuando)?;
    Ok(true)
}

/// The machine-level last low-disk alarm instant, when the channel
/// state in `dir` names one within the last 24 h of `ahora`.
fn disco_reciente(dir_maquina: &Path, ahora: i64) -> bool {
    let estado = relay_config::alarma::leer_estado_en(dir_maquina);
    estado
        .ultima_alarma_disco
        .as_deref()
        .and_then(relay_core::epoch_of)
        .is_some_and(|ts| ahora.saturating_sub(ts) < REINTENTO_SECS)
}

/// Stores the low-disk alarm (`alarma:disco:<dia>`) unless this
/// machine already sent one within 24 h. Returns true when stored.
#[allow(clippy::too_many_arguments)]
pub fn asegurar_disco(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    cuando: &str,
    dia: &str,
    libre_gb: f64,
    minimo_gb: f64,
) -> Result<bool, Error> {
    if let Some(dir) = relay_core::entorno::agent_relay_dir() {
        if disco_reciente(&dir, ahora) {
            return Ok(false);
        }
    }
    let clave = format!("alarma:disco:{dia}");
    if leer_pendiente(base, &clave).is_some() {
        return Ok(false);
    }
    let pendiente = Pendiente {
        texto: texto_disco(&nombre_proyecto(raiz), libre_gb, minimo_gb),
        estado: "pendiente".to_string(),
        tipo: "disco".to_string(),
        creada_epoch: ahora,
        enviada_epoch: None,
        intentos: 0,
        ultimo_error: None,
        buzon: None,
        ultima_senal_epoch: None,
        libre_gb: Some(libre_gb),
        suprimida: false,
    };
    let datos = serde_json::to_string(&pendiente).map_err(|e| Error::Json {
        path: "alarma".to_string(),
        reason: format!("alarm payload does not serialize: {e}"),
    })?;
    relay_log::estado::registrar_si_ausente(base, &clave, &datos, cuando)?;
    Ok(true)
}

/// Whether any stored alarm still needs sending (pending and inside
/// its 24 h retry window) at `ahora`.
#[must_use]
pub fn hay_pendientes_vigentes(raiz: &Path, ahora: i64) -> bool {
    relay_log::estado::con_prefijo(raiz, "alarma:")
        .values()
        .filter_map(|datos| serde_json::from_str::<Pendiente>(datos).ok())
        .any(|p| p.estado == "pendiente" && ahora.saturating_sub(p.creada_epoch) <= REINTENTO_SECS)
}

/// Releases the detached drain (`relay canal enviar-pendientes
/// <raiz>`): the pass never waits for the send. Under the test suite
/// nothing is launched, like every other detached wake.
pub fn lanzar_envio_canal(raiz: &Path) {
    if relay_core::entorno::en_suite() {
        return;
    }
    let Some(exe) = relay_core::entorno::exe_real() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["canal", "enviar-pendientes"])
        .arg(raiz)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _ = relay_core::proceso::soltar(&mut cmd);
}

/// Drains the pending alarms of `raiz` through the channel configured
/// in `dir_maquina`, under the machine lock (so two drains send each
/// row once). Rows older than 24 h expire unsent; a disco row is
/// suppressed when another project's alarm already went out on this
/// machine within 24 h. A row is marked sent only after the channel
/// accepts its text; a failure keeps it pending for the next pass.
pub fn enviar_pendientes(
    raiz: &Path,
    dir_maquina: &Path,
    ahora: i64,
) -> Result<ResumenEnvio, String> {
    let mut resumen = ResumenEnvio::default();
    let cfg = relay_config::alarma::leer_en(dir_maquina)?;
    if !cfg.activa() {
        return Ok(resumen);
    }
    let _candado = relay_config::alarma::tomar_candado(dir_maquina)?;
    let inbox = relay_core::inbox::resolve_inbox(raiz);
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) else {
        return Ok(resumen);
    };
    let cuando = relay_core::fmt_cuando(ahora);
    // Snapshot keys first: marking rows below rewrites their payloads.
    let claves: Vec<String> = relay_log::estado::con_prefijo(raiz, "alarma:")
        .into_keys()
        .collect();
    for clave in claves {
        let Some(mut p) = leer_pendiente(&base, &clave) else {
            resumen.omitidas.push(clave);
            continue;
        };
        if p.estado != "pendiente" {
            continue;
        }
        if ahora.saturating_sub(p.creada_epoch) > REINTENTO_SECS {
            p.estado = "expirada".to_string();
            guardar(&base, &clave, &p, &cuando).map_err(|e| e.to_string())?;
            resumen.omitidas.push(clave);
            continue;
        }
        if p.tipo == "disco" && disco_reciente(dir_maquina, ahora) {
            p.estado = "enviada".to_string();
            p.enviada_epoch = Some(ahora);
            p.suprimida = true;
            guardar(&base, &clave, &p, &cuando).map_err(|e| e.to_string())?;
            resumen.omitidas.push(clave);
            continue;
        }
        match relay_config::alarma::enviar_bajo_candado_en(
            dir_maquina,
            &p.texto,
            relay_config::alarma::PLAZO,
        ) {
            Ok(()) => {
                if p.tipo == "disco" {
                    relay_config::alarma::marcar_alarma_disco_bajo_candado(dir_maquina, &cuando)?;
                }
                p.estado = "enviada".to_string();
                p.enviada_epoch = Some(ahora);
                p.ultimo_error = None;
                guardar(&base, &clave, &p, &cuando).map_err(|e| e.to_string())?;
                resumen.enviadas.push(clave);
            }
            Err(motivo) => {
                p.intentos += 1;
                p.ultimo_error = Some(motivo);
                guardar(&base, &clave, &p, &cuando).map_err(|e| e.to_string())?;
                resumen.fallidas.push(clave);
            }
        }
    }
    Ok(resumen)
}
