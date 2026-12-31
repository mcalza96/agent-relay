//! A request's state and life (RUST-91A-LANZADOR, tramo L2c): ports the
//! decision of `messaging/store.estado_recibo` and `records.estado_pedido`.
//!
//! The decision is pure: the caller hands what it observed (the receipt, the
//! queue suffix, the gate queue, the reap marks, the signatures and the
//! harness answer) and gets one of [`Estado`]. Reading those sources lives
//! with the caller.

use relay_core::json::texto_lleno;
use serde_json::Value;

/// One state of the request machine (`store.ESTADOS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    Encolado,
    Bloqueado,
    Lanzado,
    EnGate,
    Entregado,
    Registrado,
    Firmado,
    Mergeado,
    Cerrado,
    SinEntrega,
    Descartado,
    Superseded,
    Excepcion,
}

impl Estado {
    /// The `store.ESTADOS` name.
    #[must_use]
    pub fn nombre(self) -> &'static str {
        match self {
            Self::Encolado => "encolado",
            Self::Bloqueado => "bloqueado",
            Self::Lanzado => "lanzado",
            Self::EnGate => "en_gate",
            Self::Entregado => "entregado",
            Self::Registrado => "registrado",
            Self::Firmado => "firmado",
            Self::Mergeado => "mergeado",
            Self::Cerrado => "cerrado",
            Self::SinEntrega => "sin_entrega",
            Self::Descartado => "descartado",
            Self::Superseded => "superseded",
            Self::Excepcion => "excepcion",
        }
    }
}

/// `vivo`, `terminal` or `desconocido` (`records.estado_pedido`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vida {
    Vivo,
    Terminal,
    Desconocido,
}

impl Vida {
    /// Fail-closed policy (`records.vivo_para`): unknown counts only for the quota.
    #[must_use]
    pub fn cuenta(self, cupo: bool) -> bool {
        self == Self::Vivo || (cupo && self == Self::Desconocido)
    }
}

/// What the caller saw, read lazily: each source is asked only when the
/// decision reaches it, as in the Python.
pub struct Observado<'a> {
    /// The receipt (`.delivery` projection), if any.
    pub recibo: Option<&'a Value>,
    /// Queue suffix state (`encolado`/`bloqueado`/`descartado`) when no receipt.
    pub en_cola: &'a dyn Fn() -> Option<Estado>,
    /// The id appears in the launch log.
    pub lanzado: &'a dyn Fn() -> bool,
    /// A live `entrega` of this request waits in the gate queue.
    pub en_gate: &'a dyn Fn() -> bool,
    /// The reap already processed this session.
    pub procesado: &'a dyn Fn(&str) -> bool,
    /// The PR carries the role signature (`po`/`tecnica`).
    pub firmado: &'a dyn Fn(&Value) -> bool,
    /// The harness: `Some(running)`, or `None` when it cannot observe.
    pub corriendo: &'a dyn Fn() -> Option<bool>,
    /// The harness sees a session that was born dead.
    pub nacio_muerta: &'a dyn Fn() -> bool,
}

fn sin_entrega(status: &str) -> Option<Estado> {
    match relay_log::consultas::normalizar(status) {
        "superseded" => Some(Estado::Superseded),
        "discarded" => Some(Estado::Descartado),
        "closed" => Some(Estado::Cerrado),
        _ => None,
    }
}

/// `(state, observed)`: the request state of `entry` (its launch-log entry,
/// or `{id}`). `observed` is false when the harness could not answer, which
/// makes the life [`Vida::Desconocido`].
pub fn estado(entry: &Value, o: &Observado) -> (Estado, bool) {
    let pid = texto_lleno(entry, "id");
    let sid = texto_lleno(entry, "session");
    let mut sit = texto_lleno(entry, "status").unwrap_or("").to_string();
    if let Some(d) = o.recibo {
        let st = texto_lleno(d, "status").unwrap_or("");
        // `lanzado` with a session does not say whether the dev lives: the harness does.
        if !(sid.is_some() && st == "lanzado") {
            return (de_recibo(d, st, o), true);
        }
        st.clone_into(&mut sit);
    } else if let Some(cola) = (o.en_cola)() {
        if cola == Estado::Encolado && (o.lanzado)() {
            return (Estado::Lanzado, true);
        }
        return (cola, true);
    }
    let final_ = relay_log::consultas::es_final(sit.as_str());
    if !final_ && (o.en_gate)() {
        return (Estado::EnGate, true);
    }
    if let Some(e) = sin_entrega(&sit) {
        return (e, true);
    }
    if pid.is_none() {
        return (Estado::Lanzado, false);
    }
    // M-2933 (pedido nonato): un registro del log sin sesión nunca arrancó:
    // no guarda cupo ni bloquea su ticket. Los `.json` en cola sin sesión
    // siguen `encolado` (volvieron arriba por `en_cola`) y un recibo sin
    // sesión ya volvió por `de_recibo`.
    if sid.is_none() && (o.lanzado)() {
        return (Estado::SinEntrega, true);
    }
    if sid.is_some_and(|s| (o.procesado)(s)) {
        return (Estado::SinEntrega, true);
    }
    match (o.corriendo)() {
        None => (Estado::Lanzado, false),
        Some(true) if (o.nacio_muerta)() => (Estado::SinEntrega, true),
        Some(true) => (Estado::Lanzado, true),
        Some(false) => (Estado::SinEntrega, true),
    }
}

fn de_recibo(d: &Value, st: &str, o: &Observado) -> Estado {
    match relay_log::consultas::normalizar(st) {
        "encolado" => return Estado::Encolado,
        "blocked" => return Estado::Bloqueado,
        "lanzado" => return Estado::Lanzado,
        "en_gate" => return Estado::EnGate,
        "sin_entrega" => return Estado::SinEntrega,
        _ => {}
    }
    if let Some(e) = sin_entrega(st) {
        return e;
    }
    let si = |k: &str| {
        d.get(k)
            .is_some_and(|v| !v.is_null() && v != &Value::Bool(false) && v != "")
    };
    if si("excepcion") {
        return Estado::Excepcion;
    }
    if si("merged_at") {
        return Estado::Mergeado;
    }
    let pr = d.get("pr").filter(|v| !v.is_null());
    if pr.is_some_and(|p| (o.firmado)(p)) {
        return Estado::Firmado;
    }
    if pr.is_some() {
        Estado::Registrado
    } else {
        Estado::Entregado
    }
}

/// Life of a state (`store.vivo` + the unknown mark of `estado_pedido`).
#[must_use]
pub fn vida(e: Estado, observado: bool) -> Vida {
    if !observado {
        return Vida::Desconocido;
    }
    if matches!(e, Estado::Lanzado | Estado::EnGate) {
        Vida::Vivo
    } else {
        Vida::Terminal
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use serde_json::json;

    /// AV-3: `estado` pregunta el final a `consultas::es_final` (dueño
    /// único); una grafía final nunca cae al gate aunque `en_gate` diga sí.
    #[test]
    fn final_sin_gate_en_ninguna_grafia() {
        let o = Observado {
            recibo: None,
            en_cola: &|| None,
            lanzado: &|| false,
            en_gate: &|| true,
            procesado: &|_| false,
            firmado: &|_| false,
            corriendo: &|| None,
            nacio_muerta: &|| false,
        };
        for (grafia, esperado) in [
            ("closed", Estado::Cerrado),
            ("cerrado", Estado::Cerrado),
            ("discarded", Estado::Descartado),
            ("descartado", Estado::Descartado),
            ("dropped", Estado::Descartado),
            ("superseded", Estado::Superseded),
        ] {
            let (e, _) = estado(&json!({"status": grafia}), &o);
            assert_eq!(e, esperado, "{grafia}");
        }
        for grafia in ["delivered", "lanzado", "encolado", "blocked", "desconocido"] {
            let (e, _) = estado(&json!({"status": grafia}), &o);
            assert_eq!(e, Estado::EnGate, "{grafia}");
        }
    }
}
