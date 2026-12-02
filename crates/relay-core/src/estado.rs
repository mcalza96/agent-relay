//! El pedido y su estado segun `MAQUINA-ESTADOS.md` §3.
//!
//! `Pedido` vive de principio a fin; cada reintento es un `Intento` que hereda
//! rama y PR por construccion, pero fija su propia base al nacer (I1).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};

/// Estado estable del pedido. Solo el motor transiciona entre ellos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Estado {
    /// Pedido creado, aun no entra a la cola.
    Alta,
    /// En la cola, esperando cupo.
    Encolado,
    /// Con sesion corriendo.
    Trabajando,
    /// El intento entrego un `head`, esperando veredicto del gate.
    Entregado,
    /// Gate verde: esperando revision del PM.
    EnRevision,
    /// PR abierta con `head` exacto; la firma anterior ya cayo si cambio.
    PrAbierta {
        /// Sin datos cuando viene de un recibo legado (RUST-21 enriquece).
        pr: Option<NumeroPr>,
        /// Sin datos cuando viene de un recibo legado (RUST-21 enriquece).
        head: Option<Sha>,
    },
    /// Firmada para un `head` exacto (I3).
    Firmada {
        /// Sin datos cuando viene de un recibo legado (RUST-21 enriquece).
        head: Option<Sha>,
    },
    /// Esperando turno de merge con una corrida vigente o un motivo (I4).
    EnColaMerge,
    /// Fusionada a main.
    Mergeado,
    /// Cierre idempotente: sin worktree, rama ni candado (I2).
    Cerrado,
    /// Detenido a pedido, reanuda con un intento nuevo.
    Detenido,
    /// El intento murio o expiro sin entregar.
    Caido,
    /// Devuelto para reintentar o reubicar.
    Devuelto,
    /// Fuera del flujo, terminal.
    Descartado,
}

/// Un intento dentro del pedido: fija su base al nacer y no la suelta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Intento {
    id: IntentoId,
    /// `origin/main` al nacer el intento, nunca la punta heredada (I1).
    base: Sha,
    sesion: SesionId,
}

impl Intento {
    /// Nace con su base fijada; no hay forma de cambiarla despues.
    pub fn nuevo(id: IntentoId, base: Sha, sesion: SesionId) -> Self {
        Self { id, base, sesion }
    }

    /// Identificador del intento.
    #[must_use]
    pub fn id(&self) -> &IntentoId {
        &self.id
    }

    /// Base fijada al nacer.
    #[must_use]
    pub fn base(&self) -> &Sha {
        &self.base
    }

    /// Sesion duenya del intento.
    #[must_use]
    pub fn sesion(&self) -> &SesionId {
        &self.sesion
    }
}

/// El pedido: un ticket, una rama y a lo sumo una PR durante toda su vida.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pedido {
    id: PedidoId,
    ticket: Ticket,
    rama: String,
    pr: Option<NumeroPr>,
    intentos: Vec<Intento>,
}

impl Pedido {
    /// Nace sin PR y sin intentos; la rama la fija el lanzador.
    pub fn nuevo(id: PedidoId, ticket: Ticket, rama: String) -> Self {
        Self {
            id,
            ticket,
            rama,
            pr: None,
            intentos: Vec::new(),
        }
    }

    /// Suma un intento nuevo, que ya trae su base fijada al nacer.
    pub fn agregar_intento(&mut self, intento: Intento) {
        self.intentos.push(intento);
    }

    /// Identificador del pedido.
    #[must_use]
    pub fn id(&self) -> &PedidoId {
        &self.id
    }

    /// Ticket que origina el pedido.
    #[must_use]
    pub fn ticket(&self) -> &Ticket {
        &self.ticket
    }

    /// Rama del pedido, heredada por cada intento.
    #[must_use]
    pub fn rama(&self) -> &str {
        &self.rama
    }

    /// PR unica del pedido, si ya se registro.
    #[must_use]
    pub fn pr(&self) -> Option<NumeroPr> {
        self.pr
    }

    /// Registra la PR unica; el segundo registro es error de programacion.
    pub fn registrar_pr(&mut self, pr: NumeroPr) {
        debug_assert!(self.pr.is_none(), "una PR por pedido");
        self.pr = Some(pr);
    }

    /// Intentos del pedido, en orden de nacimiento.
    #[must_use]
    pub fn intentos(&self) -> &[Intento] {
        &self.intentos
    }
}
