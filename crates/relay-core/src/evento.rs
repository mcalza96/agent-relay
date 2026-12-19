//! Hechos del registro: un caso por transicion, con actor y momento.
//!
//! Los avisos salen de estos hechos (clave por id del evento), nunca de
//! sondear el estado.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::estado::Estado;
use crate::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha};

/// Quien emite el hecho: un rol o la sesion que ejecuta.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Actor(String);

impl Actor {
    /// Construye validando que no venga vacio.
    pub fn nuevo(valor: impl Into<String>) -> Result<Self, String> {
        let texto = valor.into();
        if texto.is_empty() || texto.trim().is_empty() {
            return Err("actor vacio".to_string());
        }
        Ok(Self(texto))
    }

    /// Vista prestada.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Momento del hecho en RFC 3339, sin reloj propio: lo pone el motor.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Instante(String);

impl Instante {
    /// Construye validando forma minima (fecha con hora); el reloj lo da
    /// `relay_core::entorno`, nunca `std::time` directo.
    pub fn nuevo(valor: impl Into<String>) -> Result<Self, String> {
        let texto = valor.into();
        let bien = texto.len() <= 64
            && texto.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
            && texto.contains('T');
        if !bien {
            return Err("instante invalido, se espera RFC 3339".to_string());
        }
        // One owner of the stored stamp: whatever offset the caller brings
        // (the launcher's local `ahora_iso`, a legacy receipt date), the
        // event carries UTC. Read paths normalize old rows the same way.
        Ok(Self(crate::tiempo::utc(&texto).unwrap_or(texto)))
    }

    /// Vista prestada.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Época Unix como instante, sin validar: la reserva total para los
    /// relojes de `entorno`, que no pueden fallar (el formato que generan
    /// es válido por construcción y el doble falso trae hora fija).
    #[must_use]
    pub(crate) fn epoca() -> Self {
        Self("1970-01-01T00:00:00Z".to_string())
    }
}

/// Un hecho del pedido. Cada variante lleva su actor y su momento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Evento {
    /// El pedido entra a la cola con su primer intento y su base.
    Lanzado {
        pedido: PedidoId,
        intento: IntentoId,
        base: Sha,
        rama: String,
        actor: Actor,
        en: Instante,
    },
    /// La sesion del intento arranca a trabajar.
    Arrancado {
        pedido: PedidoId,
        intento: IntentoId,
        sesion: SesionId,
        actor: Actor,
        en: Instante,
    },
    /// El intento entrego un `head` para el gate de entrega.
    Entregado {
        pedido: PedidoId,
        intento: IntentoId,
        head: Sha,
        actor: Actor,
        en: Instante,
    },
    /// Gate verde sobre lo entregado: pasa a revision del PM.
    ARevision {
        pedido: PedidoId,
        arbol: ArbolId,
        actor: Actor,
        en: Instante,
    },
    /// Revision que abre (o actualiza) la PR con su `head`.
    PrAbierta {
        pedido: PedidoId,
        pr: NumeroPr,
        head: Sha,
        actor: Actor,
        en: Instante,
    },
    /// The signature bound to the exact `head` (I3): the signer's own act,
    /// recorded by `aprobar`. The queue never writes one (it records
    /// `EncoladaMerge`), so a row here always names who signed. The
    /// optional signer identity (`harness`, `sesion`) feeds the same-actor
    /// double-signature guard, and `nota` binds the signature to the
    /// request that asked for it (FUENTE-UNICA-S6: the file row carried
    /// all three). `None` reads as "unrecorded", like a legacy file row
    /// without the key; the machine ignores every field but `head`.
    Firmada {
        pedido: PedidoId,
        head: Sha,
        actor: Actor,
        en: Instante,
        /// Harness that signed, when verified.
        #[serde(default)]
        harness: Option<String>,
        /// Session that signed, when verified.
        #[serde(default)]
        sesion: Option<String>,
        /// Request note the signature answers, if any.
        #[serde(default)]
        nota: Option<String>,
    },
    /// Entra a la cola de merge.
    EncoladaMerge {
        pedido: PedidoId,
        actor: Actor,
        en: Instante,
    },
    /// Fusionada a main. La reparación de un `Devuelto` cuyo head igual
    /// llegó a main la registra con `nota` (`integrado tras devolución`):
    /// la devolución queda en la historia y no se vuelve un camino normal.
    /// `None` en el camino normal (cola o forja).
    Mergeada {
        pedido: PedidoId,
        actor: Actor,
        en: Instante,
        /// Nota de reparación, si la hay.
        #[serde(default)]
        nota: Option<String>,
    },
    /// Cierre idempotente (I2).
    Cerrado {
        pedido: PedidoId,
        actor: Actor,
        en: Instante,
    },
    /// Detenido a pedido, con motivo.
    Detenido {
        pedido: PedidoId,
        motivo: String,
        actor: Actor,
        en: Instante,
    },
    /// El intento cayo sin entregar, con motivo.
    Caido {
        pedido: PedidoId,
        intento: IntentoId,
        motivo: String,
        actor: Actor,
        en: Instante,
    },
    /// Devuelto para reintentar o reubicar, con motivo.
    Devuelto {
        pedido: PedidoId,
        motivo: String,
        actor: Actor,
        en: Instante,
    },
    /// Fuera del flujo, con motivo.
    Descartado {
        pedido: PedidoId,
        motivo: String,
        actor: Actor,
        en: Instante,
    },
    /// Reintento: intento nuevo con su propia base al nacer.
    Reintentado {
        pedido: PedidoId,
        intento: IntentoId,
        base: Sha,
        actor: Actor,
        en: Instante,
    },
    /// Cierre histórico del reconcile: la proyección viva converge al
    /// final que el recibo ya dice. Solo `reconcile` lo emite (con el
    /// recibo final como testigo y su motivo); los caminos vivos
    /// (`one_event`, `request transition`) nunca lo construyen, así que
    /// el supersede en cola sigue rechazado.
    CierreHistorico {
        pedido: PedidoId,
        estado: Estado,
        motivo: String,
        actor: Actor,
        en: Instante,
    },
    /// The merge gate finished over `head`: green keeps the queue, red
    /// returns the order to its PM (MD-7: a red verdict is a transition).
    GateTerminado {
        pedido: PedidoId,
        head: Sha,
        verde: bool,
        actor: Actor,
        en: Instante,
    },
    /// A reviewer lens finished over `head` (REVISORES-AL-REGISTRAR). It is
    /// consultive: it never moves the order's state, it only records the
    /// verdict the PM reads before its own `revisar`.
    Revisado {
        pedido: PedidoId,
        head: Sha,
        lente: String,
        veredicto: String,
        n_hallazgos: u32,
        actor: Actor,
        en: Instante,
        /// How sure the lens is of its verdict. `None` (an event recorded
        /// before the field existed) counts as `low`: see `Confidence::or_low`.
        #[serde(default)]
        confidence: Option<Confidence>,
        /// Findings of severity `blocking` (a subset of `n_hallazgos`).
        #[serde(default)]
        n_blocking: u32,
    },
    /// A reviewer lens produced no verdict (died, timed out, invalid JSON).
    /// Open failure: recorded and noticed, never blocking.
    RevisionCaida {
        pedido: PedidoId,
        head: Sha,
        lente: String,
        motivo: String,
        actor: Actor,
        en: Instante,
    },
    /// The PM's `ok` over `head`: the review the merge decision demands.
    /// Consultive like the lens facts (it never moves the order), but unlike
    /// them it is the PM's own verdict, recorded by `revisar`.
    RevisionPm {
        pedido: PedidoId,
        head: Sha,
        actor: Actor,
        en: Instante,
    },
}

/// How sure a reviewer lens is of its verdict (`Revisado`). A lens that left
/// something unverified cannot be `High`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

impl Confidence {
    /// Parses the reviewer's spelling (`high`, `medium`, `low`).
    #[must_use]
    pub fn parse(texto: &str) -> Option<Self> {
        match texto {
            "high" => Some(Self::High),
            "medium" => Some(Self::Medium),
            "low" => Some(Self::Low),
            _ => None,
        }
    }

    /// The reviewer's spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    /// A missing confidence (a legacy fact) counts as `Low`.
    #[must_use]
    pub fn or_low(valor: Option<Self>) -> Self {
        valor.unwrap_or(Self::Low)
    }
}

impl Evento {
    /// El pedido al que pertenece el hecho: todo evento lo lleva.
    #[must_use]
    pub fn pedido(&self) -> &PedidoId {
        match self {
            Self::Lanzado { pedido, .. }
            | Self::Arrancado { pedido, .. }
            | Self::Entregado { pedido, .. }
            | Self::ARevision { pedido, .. }
            | Self::PrAbierta { pedido, .. }
            | Self::Firmada { pedido, .. }
            | Self::EncoladaMerge { pedido, .. }
            | Self::Mergeada { pedido, .. }
            | Self::Cerrado { pedido, .. }
            | Self::Detenido { pedido, .. }
            | Self::Caido { pedido, .. }
            | Self::Devuelto { pedido, .. }
            | Self::Descartado { pedido, .. }
            | Self::Reintentado { pedido, .. }
            | Self::CierreHistorico { pedido, .. }
            | Self::GateTerminado { pedido, .. }
            | Self::Revisado { pedido, .. }
            | Self::RevisionCaida { pedido, .. }
            | Self::RevisionPm { pedido, .. } => pedido,
        }
    }

    /// Nombre corto y estable: errores, oraculo del generador y semillas.
    #[must_use]
    pub fn nombre(&self) -> &'static str {
        match self {
            Self::Lanzado { .. } => "Lanzado",
            Self::Arrancado { .. } => "Arrancado",
            Self::Entregado { .. } => "Entregado",
            Self::ARevision { .. } => "ARevision",
            Self::PrAbierta { .. } => "PrAbierta",
            Self::Firmada { .. } => "Firmada",
            Self::EncoladaMerge { .. } => "EncoladaMerge",
            Self::Mergeada { .. } => "Mergeada",
            Self::Cerrado { .. } => "Cerrado",
            Self::Detenido { .. } => "Detenido",
            Self::Caido { .. } => "Caido",
            Self::Devuelto { .. } => "Devuelto",
            Self::Descartado { .. } => "Descartado",
            Self::Reintentado { .. } => "Reintentado",
            Self::CierreHistorico { .. } => "CierreHistorico",
            Self::GateTerminado { .. } => "GateTerminado",
            Self::Revisado { .. } => "Revisado",
            Self::RevisionCaida { .. } => "RevisionCaida",
            Self::RevisionPm { .. } => "RevisionPm",
        }
    }
}
