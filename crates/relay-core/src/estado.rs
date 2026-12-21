//! El pedido y su estado segun `MAQUINA-ESTADOS.md` §3.
//!
//! `Pedido` vive de principio a fin; cada reintento es un `Intento` que hereda
//! rama y PR por construccion, pero fija su propia base al nacer (I1).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};

/// Por que un pedido necesita juicio humano (ESTADO-ESCALADO): la clase viaja
/// en el estado y en el hecho, y el supervisor la resuelve con `relay resolve`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EscalationClass {
    /// The reviewer lenses did not agree on the same head.
    ReviewersDisagree,
    /// A lens left its verdict unverified or unsure.
    LowConfidence,
    /// The rework did not converge after its rounds.
    ReworkNotConverging,
    /// The locks cover code that is still live.
    LocksCoverLiveCode,
    /// Anything else that needs judgment.
    UnclassifiedFailure,
}

impl EscalationClass {
    /// The stored spelling (`reviewers_disagree`, ...).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReviewersDisagree => "reviewers_disagree",
            Self::LowConfidence => "low_confidence",
            Self::ReworkNotConverging => "rework_not_converging",
            Self::LocksCoverLiveCode => "locks_cover_live_code",
            Self::UnclassifiedFailure => "unclassified_failure",
        }
    }

    /// Parses the stored spelling; `None` for anything else.
    #[must_use]
    pub fn parse(texto: &str) -> Option<Self> {
        match texto {
            "reviewers_disagree" => Some(Self::ReviewersDisagree),
            "low_confidence" => Some(Self::LowConfidence),
            "rework_not_converging" => Some(Self::ReworkNotConverging),
            "locks_cover_live_code" => Some(Self::LocksCoverLiveCode),
            "unclassified_failure" => Some(Self::UnclassifiedFailure),
            _ => None,
        }
    }
}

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
    /// Approved for an exact `head` (I3, EVENTO-APROBADA). A stored
    /// projection written before the rename still reads (`Firmada`).
    #[serde(alias = "Firmada")]
    Approved {
        /// Sin datos cuando viene de un recibo legado (RUST-21 enriquece).
        head: Option<Sha>,
    },
    /// Esperando turno de merge con una corrida vigente o un motivo (I4).
    /// Registrar la PR con un head nuevo sale de aqui a `PrAbierta` (la
    /// firma del SHA anterior ya no vale).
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
    /// Needs a human's judgment (ESTADO-ESCALADO): only `relay resolve`
    /// leaves it, and the class says why it stopped.
    Escalated {
        /// Why it stopped.
        class: EscalationClass,
    },
    /// Fuera del flujo, terminal.
    Descartado,
}

/// Como termino un intento: solo un `Fallo` cuenta para el corte por pedido
/// (DEV-VIDA-INTENTO punto 3); una detencion pedida nunca suma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fin {
    Exito,
    Fallo,
    Detenido,
}

/// Un intento dentro del pedido: fija su base al nacer y no la suelta.
/// La sesion se ata al arrancar (`Arrancado`): un intento anunciado aun no
/// tiene sesion viva (`None`), y `aplicar` la fija una sola vez.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Intento {
    id: IntentoId,
    /// `origin/main` al nacer el intento, nunca la punta heredada (I1).
    base: Sha,
    /// Sesion que ejecuta; `None` hasta que arranca de verdad.
    sesion: Option<SesionId>,
    /// Como termino; `None` mientras vive. Falta en pedidos viejos.
    #[serde(default)]
    fin: Option<Fin>,
}

impl Intento {
    /// Nace con su base fijada; no hay forma de cambiarla despues.
    /// La sesion llega al arrancar (`None` = anunciado, sin sesion viva).
    pub fn nuevo(id: IntentoId, base: Sha, sesion: Option<SesionId>) -> Self {
        Self {
            id,
            base,
            sesion,
            fin: None,
        }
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

    /// Sesion duenya del intento, si ya arranco.
    #[must_use]
    pub fn sesion(&self) -> Option<&SesionId> {
        self.sesion.as_ref()
    }

    /// Ata la sesion al arrancar; solo la llama `aplicar` (RUST-11).
    pub(crate) fn fijar_sesion(&mut self, sesion: SesionId) {
        self.sesion = Some(sesion);
    }

    /// Como termino el intento, si ya termino.
    #[must_use]
    pub fn fin(&self) -> Option<Fin> {
        self.fin
    }

    /// Liquida el intento una sola vez: el primer final manda y un reporte
    /// o latido posterior no lo reescribe (DEV-VIDA-INTENTO punto 5).
    pub(crate) fn liquidar(&mut self, fin: Fin) {
        if self.fin.is_none() {
            self.fin = Some(fin);
        }
    }
}

/// El pedido: un ticket, una rama y a lo sumo una PR durante toda su vida.
/// El `estado` lo mueve solo `aplicar` (RUST-11); nace en `Alta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pedido {
    id: PedidoId,
    ticket: Ticket,
    rama: String,
    pr: Option<NumeroPr>,
    intentos: Vec<Intento>,
    /// Estado estable actual; falta en recibos viejos y vale `Alta`.
    #[serde(default = "estado_inicial")]
    estado: Estado,
    /// EVENTO-APROBADA: head approved before the PR was registered (a
    /// `revisar ok` on the delivered commit). Registering the PR on that
    /// same head lands in `Approved`; any other head opens it unapproved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aprobado: Option<Sha>,
}

/// Estado con el que nace todo pedido (y el que asume un recibo sin estado).
fn estado_inicial() -> Estado {
    Estado::Alta
}

/// La fase del pedido sin sus datos: discrimina a donde mira la tabla de
/// avisos sin arrastrar `pr` ni `head`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fase {
    Alta,
    Encolado,
    Trabajando,
    Entregado,
    EnRevision,
    PrAbierta,
    Approved,
    EnColaMerge,
    Mergeado,
    Cerrado,
    Detenido,
    Caido,
    Devuelto,
    Escalated,
    Descartado,
}

impl Estado {
    /// Nombre corto y estable: errores, claves de aviso y semillas.
    #[must_use]
    pub fn nombre(&self) -> &'static str {
        match self {
            Self::Alta => "Alta",
            Self::Encolado => "Encolado",
            Self::Trabajando => "Trabajando",
            Self::Entregado => "Entregado",
            Self::EnRevision => "EnRevision",
            Self::PrAbierta { .. } => "PrAbierta",
            Self::Approved { .. } => "Approved",
            Self::EnColaMerge => "EnColaMerge",
            Self::Mergeado => "Mergeado",
            Self::Cerrado => "Cerrado",
            Self::Detenido => "Detenido",
            Self::Caido => "Caido",
            Self::Devuelto => "Devuelto",
            Self::Escalated { .. } => "Escalated",
            Self::Descartado => "Descartado",
        }
    }

    /// Si el pedido terminó para siempre: el único conjunto terminal del
    /// sistema (`closed`/`superseded`/`discarded` en el recibo). Es el
    /// destino que acepta el cierre histórico y el que los lectores de
    /// recibos excluyen de los vivos vía `relay_log::consultas::es_final`.
    /// `Mergeado` no: un recibo fusionado aún converge a `Cerrado`.
    #[must_use]
    pub fn es_terminal(&self) -> bool {
        matches!(self, Self::Cerrado | Self::Devuelto | Self::Descartado)
    }

    /// La fase sin datos.
    #[must_use]
    pub fn fase(&self) -> Fase {
        match self {
            Self::Alta => Fase::Alta,
            Self::Encolado => Fase::Encolado,
            Self::Trabajando => Fase::Trabajando,
            Self::Entregado => Fase::Entregado,
            Self::EnRevision => Fase::EnRevision,
            Self::PrAbierta { .. } => Fase::PrAbierta,
            Self::Approved { .. } => Fase::Approved,
            Self::EnColaMerge => Fase::EnColaMerge,
            Self::Mergeado => Fase::Mergeado,
            Self::Cerrado => Fase::Cerrado,
            Self::Detenido => Fase::Detenido,
            Self::Caido => Fase::Caido,
            Self::Devuelto => Fase::Devuelto,
            Self::Escalated { .. } => Fase::Escalated,
            Self::Descartado => Fase::Descartado,
        }
    }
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
            estado: estado_inicial(),
            aprobado: None,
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

    /// Intentos que terminaron en fallo (DEV-VIDA-INTENTO punto 3): el corte
    /// por pedido cuenta solo estos; una detencion pedida o un exito no suman.
    #[must_use]
    pub fn fallos(&self) -> usize {
        self.intentos
            .iter()
            .filter(|i| i.fin() == Some(Fin::Fallo))
            .count()
    }

    /// Estado estable actual; solo `aplicar` (RUST-11) lo mueve.
    #[must_use]
    pub fn estado(&self) -> &Estado {
        &self.estado
    }

    /// Head approved before the PR existed, if any (EVENTO-APROBADA).
    #[must_use]
    pub fn aprobado(&self) -> Option<&Sha> {
        self.aprobado.as_ref()
    }

    /// Records or clears the pre-PR approval; only `aplicar` calls it.
    pub(crate) fn fijar_aprobado(&mut self, head: Option<Sha>) {
        self.aprobado = head;
    }

    /// Mueve el estado; solo la llama `aplicar` (mismo crate).
    pub(crate) fn fijar_estado(&mut self, estado: Estado) {
        self.estado = estado;
    }

    /// Intento mutable por id; solo lo usa `aplicar` para atar la sesion.
    pub(crate) fn intento_mut(&mut self, id: &crate::ids::IntentoId) -> Option<&mut Intento> {
        self.intentos.iter_mut().find(|i| i.id() == id)
    }
}
