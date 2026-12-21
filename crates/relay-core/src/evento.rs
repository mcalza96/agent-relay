//! Hechos del registro: un caso por transicion, con actor y momento.
//!
//! Los avisos salen de estos hechos (clave por id del evento), nunca de
//! sondear el estado.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::estado::{EscalationClass, Estado};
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
    /// Legacy signature bound to the exact `head` (I3), read only: nothing
    /// writes it any more, `Approved` replaced it (EVENTO-APROBADA). The log
    /// keeps the old rows, and [`Evento::aprobacion`] reads one as an
    /// approval: with a recorded signer (`harness` or `sesion`) it is the
    /// supervisor's, without one it is the PM's (the queue used to write it
    /// with no signer). The machine applies it like `Approved`.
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
    /// The one decision that lets `head` go to the merge queue
    /// (EVENTO-APROBADA): who decided is `source`. The optional signer
    /// identity (`harness`, `sesion`) feeds the same-actor double-signature
    /// guard, and `nota` binds the approval to the request that asked for it
    /// (the owner's `/merge` comment URL, FUENTE-UNICA-S6). The machine
    /// ignores every field but `head`.
    Approved {
        pedido: PedidoId,
        head: Sha,
        source: ApprovalSource,
        actor: Actor,
        en: Instante,
        /// Harness that signed, when verified.
        #[serde(default)]
        harness: Option<String>,
        /// Session that signed, when verified.
        #[serde(default)]
        sesion: Option<String>,
        /// Request note the approval answers, if any.
        #[serde(default)]
        nota: Option<String>,
        /// Motive recorded when the signature went ahead without waiting
        /// for the lenses (`--sin-revisores`, REVISION-ANTES-DE-FIRMA).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sin_revisores: Option<String>,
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
        /// Por qué no hubo sesión usable, cuando el adapter del harness lo
        /// reportó (LANZAMIENTO-SIN-DEV): dato tipado, nunca texto libre.
        /// `None` en las filas anteriores al campo y en las caídas que no
        /// vienen de un lanzamiento.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        causa: Option<CausaCaida>,
    },
    /// Devuelto para reintentar o reubicar, con motivo.
    Devuelto {
        pedido: PedidoId,
        motivo: String,
        actor: Actor,
        en: Instante,
        /// Who returned it, when the writer names it (VEREDICTO-COMBINADO):
        /// `review` is the reviewers' combined verdict. `None` on every
        /// other writer and on rows recorded before the field.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cause: Option<ReturnCause>,
    },
    /// Fuera del flujo, con motivo.
    Descartado {
        pedido: PedidoId,
        motivo: String,
        actor: Actor,
        en: Instante,
    },
    /// The order needs a human's judgment (ESTADO-ESCALADO): the class says
    /// why it stopped and `detail` carries the evidence for the supervisor.
    Escalated {
        pedido: PedidoId,
        class: EscalationClass,
        detail: String,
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
    /// A return undone before its rework started (DEVOLUCION-ANULADA): the
    /// unstarted attempt `intento` is dropped and the order goes back to
    /// its PR on `head`, the head the return wrongly refused.
    DevolucionAnulada {
        pedido: PedidoId,
        intento: IntentoId,
        head: Sha,
        motivo: String,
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
    /// A reviewer lens finished over `head` (REVISORES-AL-REGISTRAR). One
    /// lens's vote of the round: the round's combined verdict is its own
    /// event (`Approved` or `Devuelto`, VEREDICTO-COMBINADO).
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
    /// The lens runs once more; a second fall escalates the round.
    RevisionCaida {
        pedido: PedidoId,
        head: Sha,
        lente: String,
        motivo: String,
        actor: Actor,
        en: Instante,
    },
    /// The reviewers' combined verdict over `head` (VEREDICTO-COMBINADO):
    /// one per round. `decision` is [`crate::veredicto::Combined::label`];
    /// `decides` says whether it moved the order (with `decide = off`, a
    /// head in a `[firma]` zone or an order no longer open at that head it is
    /// a shadow decision), and `efecto` says what happened. A fact: it never
    /// moves the order; the binding decision is its own `Approved` or
    /// `Devuelto`.
    RoundDecided {
        pedido: PedidoId,
        head: Sha,
        decision: String,
        decides: bool,
        efecto: String,
        actor: Actor,
        en: Instante,
    },
    /// Legacy PM `ok` over `head`, read only: `revisar ok` now records
    /// `Approved { source: Pm }` (EVENTO-APROBADA). An old row is still read
    /// as the PM's approval ([`Evento::aprobacion`]); it never moves the order.
    RevisionPm {
        pedido: PedidoId,
        head: Sha,
        actor: Actor,
        en: Instante,
    },
}

/// The current name of a stored event type: a legacy `Firmada` row reads as
/// `Approved`, so readers that group by type see one stage.
#[must_use]
pub fn tipo_vigente(tipo: &str) -> &str {
    if tipo == "Firmada" {
        "Approved"
    } else {
        tipo
    }
}

/// Who decided an `Approved` (EVENTO-APROBADA).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalSource {
    /// The PM's `revisar ok`.
    Pm,
    /// The combined verdict of the reviewer lenses.
    Reviewers,
    /// The supervisor's signature (`aprobar`).
    Supervisor,
    /// The owner's `/merge`.
    Owner,
}

impl ApprovalSource {
    /// Who decided a signature that names no source (a legacy `Firmada`, a
    /// receipt that only says «signed»): with a recorded signer it is the
    /// supervisor's, without one the PM's (the queue used to sign that way).
    #[must_use]
    pub fn de_firmante(con_firmante: bool) -> Self {
        if con_firmante {
            Self::Supervisor
        } else {
            Self::Pm
        }
    }

    /// The stored spelling (`pm`, `reviewers`, `supervisor`, `owner`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pm => "pm",
            Self::Reviewers => "reviewers",
            Self::Supervisor => "supervisor",
            Self::Owner => "owner",
        }
    }

    /// Parses the stored spelling; `None` for anything else.
    #[must_use]
    pub fn parse(texto: &str) -> Option<Self> {
        match texto {
            "pm" => Some(Self::Pm),
            "reviewers" => Some(Self::Reviewers),
            "supervisor" => Some(Self::Supervisor),
            "owner" => Some(Self::Owner),
            _ => None,
        }
    }
}

/// Why an order was returned (`Devuelto`), when its writer says it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ReturnCause {
    /// The reviewers' combined verdict (VEREDICTO-COMBINADO).
    Review,
    /// The supervisor's `relay resolve ... return` (ESTADO-ESCALADO).
    Supervisor,
    /// The merge gate finished red over the order's head (ROJO-MERGE-A-DEV).
    /// A red `GateTerminado` returns the order without a `Devuelto` of its
    /// own, so the engine derives this cause from that verdict too.
    #[serde(rename = "merge_red")]
    MergeRed,
    /// The PR could not merge with `origin/main`: text conflict
    /// (ROJO-MERGE-A-DEV).
    Conflict,
}

/// Why one launch ended without a usable session (`Caido.causa`).
///
/// The harness adapter reports it at launch time (LANZAMIENTO-SIN-DEV): the
/// nucleus never infers it from a timeout, and never names a harness. Each
/// adapter translates its own signs into this enum.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CausaCaida {
    /// The harness service did not answer (down or unresponsive): waiting and
    /// retrying is the decision, not a dev failure.
    ServicioCaido,
    /// The harness process ended before the session worked; its code and
    /// output are the detail.
    ProcesoTerminado,
    /// The session opened but never sent its first message.
    SesionSinMensaje,
}

impl CausaCaida {
    /// Stable name written into receipts and events.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ServicioCaido => "servicio_caido",
            Self::ProcesoTerminado => "proceso_terminado",
            Self::SesionSinMensaje => "sesion_sin_mensaje",
        }
    }

    /// Parses the stable name; an unknown one is `None` (a legacy row never
    /// invents a cause).
    #[must_use]
    pub fn parse(texto: &str) -> Option<Self> {
        match texto {
            "servicio_caido" => Some(Self::ServicioCaido),
            "proceso_terminado" => Some(Self::ProcesoTerminado),
            "sesion_sin_mensaje" => Some(Self::SesionSinMensaje),
            _ => None,
        }
    }

    /// Whether the cause is the service, not the dev: the launcher waits and
    /// retries instead of burning the attempt.
    #[must_use]
    pub fn es_servicio(self) -> bool {
        self == Self::ServicioCaido
    }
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
            | Self::Approved { pedido, .. }
            | Self::EncoladaMerge { pedido, .. }
            | Self::Mergeada { pedido, .. }
            | Self::Cerrado { pedido, .. }
            | Self::Detenido { pedido, .. }
            | Self::Caido { pedido, .. }
            | Self::Devuelto { pedido, .. }
            | Self::Descartado { pedido, .. }
            | Self::Escalated { pedido, .. }
            | Self::Reintentado { pedido, .. }
            | Self::DevolucionAnulada { pedido, .. }
            | Self::CierreHistorico { pedido, .. }
            | Self::GateTerminado { pedido, .. }
            | Self::Revisado { pedido, .. }
            | Self::RevisionCaida { pedido, .. }
            | Self::RoundDecided { pedido, .. }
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
            Self::Approved { .. } => "Approved",
            Self::EncoladaMerge { .. } => "EncoladaMerge",
            Self::Mergeada { .. } => "Mergeada",
            Self::Cerrado { .. } => "Cerrado",
            Self::Detenido { .. } => "Detenido",
            Self::Caido { .. } => "Caido",
            Self::Devuelto { .. } => "Devuelto",
            Self::Descartado { .. } => "Descartado",
            Self::Escalated { .. } => "Escalated",
            Self::Reintentado { .. } => "Reintentado",
            Self::DevolucionAnulada { .. } => "DevolucionAnulada",
            Self::CierreHistorico { .. } => "CierreHistorico",
            Self::GateTerminado { .. } => "GateTerminado",
            Self::Revisado { .. } => "Revisado",
            Self::RevisionCaida { .. } => "RevisionCaida",
            Self::RoundDecided { .. } => "RoundDecided",
            Self::RevisionPm { .. } => "RevisionPm",
        }
    }

    /// The approval this fact carries: the head and who decided. `Approved`
    /// says it; the legacy rows are read without editing the log: a
    /// `Firmada` with a recorded signer is the supervisor's and one without
    /// is the PM's, a `RevisionPm` is the PM's.
    #[must_use]
    pub fn aprobacion(&self) -> Option<(&Sha, ApprovalSource)> {
        match self {
            Self::Approved { head, source, .. } => Some((head, *source)),
            Self::Firmada {
                head,
                harness,
                sesion,
                ..
            } => Some((
                head,
                ApprovalSource::de_firmante(harness.is_some() || sesion.is_some()),
            )),
            Self::RevisionPm { head, .. } => Some((head, ApprovalSource::Pm)),
            _ => None,
        }
    }
}
