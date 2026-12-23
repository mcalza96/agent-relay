//! Derived cause of a lost request (CAUSA-DERIVADA).
//!
//! The PM no longer types why a request was lost: the cause is read from the
//! fact already recorded (watcher cut, provider error text, stuck sweep,
//! requested stop, replacement). One list of names and one pure decision, so
//! `descartar`, `lanzar --retry` and `relay metricas` agree on the label.
#![forbid(unsafe_code)]

use serde_json::Value;
use std::path::Path;

/// The watcher's turn log, where a cut lands.
pub const LOG_VIGIA: &str = ".vigilante-turnos.log";

/// Derived cause names, in the order they win.
pub const CAUSAS: &[&str] = &[
    "vigia",
    "proveedor",
    "atascado",
    "detencion",
    "reemplazo",
    "sin-sesion",
    "sin-avance",
];

/// Why a request was lost, as derived from recorded facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Causa {
    /// The watcher cut the dev turn.
    Vigia,
    /// The harness or the model provider failed (error text).
    Proveedor,
    /// The stuck sweep found a dead end.
    Atascado,
    /// The stop was asked for (`--detener`).
    Detencion,
    /// The PM replaced it with no prior death.
    Reemplazo,
    /// The launch never got a session: there is nothing to resume.
    SinSesion,
    /// A session existed but never advanced: it died before its first
    /// message, or its turn closed waiting for something that does not run.
    SinAvance,
}

impl Causa {
    /// Stable name written into the receipt.
    #[must_use]
    pub fn nombre(self) -> &'static str {
        match self {
            Causa::Vigia => "vigia",
            Causa::Proveedor => "proveedor",
            Causa::Atascado => "atascado",
            Causa::Detencion => "detencion",
            Causa::Reemplazo => "reemplazo",
            Causa::SinSesion => "sin-sesion",
            Causa::SinAvance => "sin-avance",
        }
    }
}

/// Whether `nombre` is a derived cause (as opposed to a PM-typed one).
#[must_use]
pub fn es_derivada(nombre: &str) -> bool {
    CAUSAS.contains(&nombre)
}

/// Error text markers that name the harness or the model provider, never the
/// ticket's code: a timeout waiting for the model, quota, an overloaded or
/// unreachable API.
const MARCAS_PROVEEDOR: &[&str] = &[
    "timed out waiting for response",
    "timed out",
    "timeout",
    "rate limit",
    "overloaded",
    "api error",
    "provider",
    "connection reset",
    "connection refused",
    "econnreset",
    "econnrefused",
    "502",
    "503",
    "529",
];

/// Whether an error text names the harness or the provider.
#[must_use]
pub fn es_error_de_proveedor(texto: &str) -> bool {
    let t = texto.to_lowercase();
    MARCAS_PROVEEDOR.iter().any(|m| t.contains(m))
}

/// Recorded facts of one request. Everything is a fact already on disk; no
/// field is a guess and an empty set derives nothing.
#[derive(Debug, Default, Clone, Copy)]
pub struct Hechos<'a> {
    /// The watcher log records a cut for the request's session.
    pub corte_vigia: bool,
    /// The request's error/motive text, if any.
    pub error: Option<&'a str>,
    /// The motive names a stuck sweep (`atascado: …`).
    pub atascado: bool,
    /// A stop was asked for.
    pub detencion: bool,
    /// The request was replaced with no prior death.
    pub reemplazo: bool,
    /// The receipt landed `Caido` (status `sin_entrega`).
    pub caido: bool,
    /// The typed cause of that `Caido`, when the adapter reported one.
    pub caido_causa: Option<&'a str>,
    /// A session was recorded for the request.
    pub sesion: bool,
    /// The receipt waits on `resume` with no dependency: a closed turn
    /// waiting for something that does not run.
    pub espera_sin_causa: bool,
}

/// The derived cause, strongest fact first, or `None` when nothing is
/// recorded (the caller keeps its legacy cause or refuses).
#[must_use]
pub fn derivar(h: &Hechos<'_>) -> Option<Causa> {
    if h.corte_vigia {
        return Some(Causa::Vigia);
    }
    // A launch that ended `Caido`: the event already says whether a session
    // existed. One that opened and died before its first message had a
    // session without advancing; one that never opened is `sin-sesion`. The
    // typed fact wins over text heuristics (`Timed out…`) and over the
    // sweep's `atascado:` mechanism: the outcome is a dead launch.
    if h.caido {
        let sin_mensaje = h.caido_causa == Some("sesion_sin_mensaje");
        return Some(if sin_mensaje || h.sesion {
            Causa::SinAvance
        } else {
            Causa::SinSesion
        });
    }
    if h.error.is_some_and(es_error_de_proveedor) {
        return Some(Causa::Proveedor);
    }
    if h.atascado {
        return Some(Causa::Atascado);
    }
    if h.detencion {
        return Some(Causa::Detencion);
    }
    if h.reemplazo {
        return Some(Causa::Reemplazo);
    }
    // A closed turn waiting for something that does not run: the dev had a
    // session and stopped advancing (PARTIR-RELAY-ENGINE, intento 1).
    if h.espera_sin_causa {
        return Some(Causa::SinAvance);
    }
    None
}

/// Whether the watcher log records a cut (or its forced end) for `sesion`.
/// A missing log, an unreadable line or an empty session is no cut.
#[must_use]
pub fn corte_del_vigia(root: &Path, sesion: &str) -> bool {
    if sesion.is_empty() {
        return false;
    }
    relay_core::rotation::read_all(&root.join(LOG_VIGIA))
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .any(|v| {
            v.get("sid").and_then(Value::as_str) == Some(sesion)
                && matches!(
                    v.get("accion").and_then(Value::as_str),
                    Some("corte" | "terminado")
                )
        })
}

/// Facts carried by a stored receipt, plus the ones the caller reads live.
/// `motivo` first, then `error`: the receipt keeps the provider text in
/// either key depending on the path that wrote it.
#[must_use]
pub fn hechos<'a>(
    recibo: Option<&'a Value>,
    corte_vigia: bool,
    detencion: bool,
    reemplazo: bool,
) -> Hechos<'a> {
    let campo = |k: &str| {
        recibo
            .and_then(|r| r.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let motivo = campo("motivo");
    let error = if motivo.is_empty() {
        campo("error")
    } else {
        motivo
    };
    let estado = campo("status");
    let caido = matches!(
        crate::consultas::normalizar(estado),
        "sin_entrega" | "excepcion" | "caido"
    );
    let caido_causa: Option<&'a str> = campo("causa")
        .split(',')
        .map(str::trim)
        .find(|c| relay_core::evento::CausaCaida::parse(c).is_some());
    let espera_sin_causa = recibo.and_then(|r| r.get("espera")).is_some_and(|e| {
        e.get("regla").and_then(Value::as_str) == Some("resume")
            && e.get("de")
                .is_none_or(|d| d.is_null() || d.as_str().is_some_and(str::is_empty))
    });
    Hechos {
        corte_vigia,
        error: (!error.is_empty()).then_some(error),
        atascado: motivo.starts_with("atascado:"),
        detencion,
        reemplazo,
        caido,
        caido_causa,
        sesion: !campo("session").is_empty(),
        espera_sin_causa,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn solo_error(error: Option<&str>) -> Hechos<'_> {
        Hechos {
            error,
            ..Hechos::default()
        }
    }

    #[test]
    fn sin_hechos_no_se_deriva_causa() {
        assert_eq!(derivar(&Hechos::default()), None);
        assert_eq!(derivar(&solo_error(Some("bug-flujo"))), None);
    }

    #[test]
    fn a_cut_in_the_rotated_log_still_counts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join(LOG_VIGIA);
        std::fs::write(
            relay_core::rotation::rotated(&log),
            "{\"sid\":\"ses-1\",\"accion\":\"corte\"}\n",
        )
        .expect("rotated");
        std::fs::write(&log, "{\"sid\":\"ses-2\",\"accion\":\"silencio\"}\n").expect("live");
        assert!(corte_del_vigia(dir.path(), "ses-1"));
        assert!(!corte_del_vigia(dir.path(), "ses-2"));
    }

    #[test]
    fn el_corte_del_vigia_manda_sobre_los_demas() {
        let h = Hechos {
            corte_vigia: true,
            error: Some("Timed out waiting for response"),
            atascado: true,
            ..Hechos::default()
        };
        assert_eq!(derivar(&h), Some(Causa::Vigia));
    }

    #[test]
    fn el_texto_de_error_del_proveedor_gana_a_atascado() {
        assert_eq!(
            derivar(&solo_error(Some("Timed out waiting for response"))),
            Some(Causa::Proveedor)
        );
        let h = Hechos {
            error: Some("503 Service Unavailable"),
            atascado: true,
            ..Hechos::default()
        };
        assert_eq!(derivar(&h), Some(Causa::Proveedor));
    }

    #[test]
    fn atascado_y_detencion_se_nombran_solos() {
        let h = Hechos {
            atascado: true,
            detencion: true,
            ..Hechos::default()
        };
        assert_eq!(derivar(&h), Some(Causa::Atascado));
        let h = Hechos {
            detencion: true,
            reemplazo: true,
            ..Hechos::default()
        };
        assert_eq!(derivar(&h), Some(Causa::Detencion));
    }

    #[test]
    fn reemplazo_es_el_ultimo_recurso() {
        let h = Hechos {
            reemplazo: true,
            ..Hechos::default()
        };
        assert_eq!(derivar(&h), Some(Causa::Reemplazo));
    }

    #[test]
    fn un_error_de_codigo_no_es_del_proveedor() {
        assert!(!es_error_de_proveedor("test rojo en cierre::pasos"));
        assert!(!es_error_de_proveedor(""));
    }

    #[test]
    fn el_hecho_del_recibo_sale_de_motivo_o_error() {
        let r = serde_json::json!({"motivo": "atascado: lanzado 600s"});
        assert!(hechos(Some(&r), false, false, false).atascado);
        let r = serde_json::json!({"error": "Timed out waiting for response"});
        assert_eq!(
            derivar(&hechos(Some(&r), false, false, false)),
            Some(Causa::Proveedor)
        );
    }

    /// CAUSA-DESCARTE-SEPARADA: un `Caido` sin sesión se separa de uno que
    /// abrió sesión y no avanzó, en vez de caer todos en `bug-flujo`.
    #[test]
    fn un_caido_separa_sin_sesion_de_sin_avance() {
        let r = serde_json::json!({"status": "sin_entrega", "causa": "proceso_terminado"});
        assert_eq!(
            derivar(&hechos(Some(&r), false, false, false)),
            Some(Causa::SinSesion)
        );
        let r = serde_json::json!({
            "status": "sin_entrega", "causa": "sesion_sin_mensaje", "session": "ses-1"
        });
        assert_eq!(
            derivar(&hechos(Some(&r), false, false, false)),
            Some(Causa::SinAvance)
        );
        // Sin causa tipada, la sesión registrada decide.
        let r = serde_json::json!({"status": "sin_entrega", "session": "ses-1"});
        assert_eq!(
            derivar(&hechos(Some(&r), false, false, false)),
            Some(Causa::SinAvance)
        );
    }

    /// PARTIR-RELAY-ENGINE intento 1: el turno cerrado esperando algo que no
    /// corre es `sin-avance`, no un fallo de flujo.
    #[test]
    fn esperar_sin_dependencia_es_sin_avance() {
        let r = serde_json::json!({
            "espera": {"regla": "resume", "tipo": "sin-causa", "de": null}
        });
        assert_eq!(
            derivar(&hechos(Some(&r), false, false, false)),
            Some(Causa::SinAvance)
        );
        let r = serde_json::json!({
            "espera": {"regla": "resume", "tipo": "ticket", "de": "T-0"}
        });
        assert_eq!(derivar(&hechos(Some(&r), false, false, false)), None);
    }

    /// La causa guardada en el recibo sigue nombrando el hecho aunque el
    /// descarte se repita: nunca se inventa una nueva.
    #[test]
    fn la_causa_guardada_del_caido_se_lee_tipificada() {
        let r = serde_json::json!({"status": "sin_entrega", "causa": "servicio_caido"});
        assert_eq!(
            hechos(Some(&r), false, false, false).caido_causa,
            Some("servicio_caido")
        );
        let r = serde_json::json!({"status": "sin_entrega", "causa": "rojo-dev"});
        assert_eq!(hechos(Some(&r), false, false, false).caido_causa, None);
    }
}
