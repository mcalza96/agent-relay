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
pub const CAUSAS: &[&str] = &["vigia", "proveedor", "atascado", "detencion", "reemplazo"];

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
}

/// The derived cause, strongest fact first, or `None` when nothing is
/// recorded (the caller keeps its legacy cause or refuses).
#[must_use]
pub fn derivar(h: &Hechos<'_>) -> Option<Causa> {
    if h.corte_vigia {
        return Some(Causa::Vigia);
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
    None
}

/// Whether the watcher log records a cut (or its forced end) for `sesion`.
/// A missing log, an unreadable line or an empty session is no cut.
#[must_use]
pub fn corte_del_vigia(root: &Path, sesion: &str) -> bool {
    if sesion.is_empty() {
        return false;
    }
    let Ok(texto) = std::fs::read_to_string(root.join(LOG_VIGIA)) else {
        return false;
    };
    texto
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
    Hechos {
        corte_vigia,
        error: (!error.is_empty()).then_some(error),
        atascado: motivo.starts_with("atascado:"),
        detencion,
        reemplazo,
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
}
