//! Tabla de transiciones pura (`MAQUINA-ESTADOS.md` §3).
//!
//! `aplicar` es pura: del `(Pedido, Evento)` al pedido nuevo con efectos,
//! o un rechazo accionable. Cada evento lista sus estados validos y agrupa
//! los invalidos; si aparece un estado o evento nuevo no compila hasta
//! cubrirlo aqui. Sin reloj, sin entorno, sin IO.

use crate::avisos_tabla::avisos_de;
use crate::efecto::Efecto;
use crate::estado::{EscalationClass, Estado, Fin, Intento, Pedido};
use crate::evento::{ApprovalSource, Evento, ReturnCause};
use crate::ids::{ArbolId, IntentoId, NumeroPr, SesionId, Sha};

mod pr;

/// Fallos de la cadena de intentos que abren el cortacircuito del pedido
/// (DEV-VIDA-INTENTO punto 3): al tercero no se relanza solo.
pub const TOPE_FALLOS: usize = 3;

/// El pedido nuevo mas lo que el motor debe ejecutar fuera de el.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transicion {
    nuevo: Pedido,
    efectos: Vec<Efecto>,
}

impl Transicion {
    pub fn nueva(nuevo: Pedido, efectos: Vec<Efecto>) -> Self {
        Self { nuevo, efectos }
    }

    /// El pedido despues del evento.
    #[must_use]
    pub fn nuevo_pedido(&self) -> &Pedido {
        &self.nuevo
    }

    /// Lo que el motor debe hacer fuera del pedido.
    #[must_use]
    pub fn efectos(&self) -> &[Efecto] {
        &self.efectos
    }
}

/// Por que se rechaza un evento: lleva estado y evento para saber que si
/// se puede hacer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Rechazo {
    #[error("el evento es de otro pedido: {0}")]
    PedidoDistinto(String),
    /// `Lanzado` trae otra rama: la rama se hereda, no se cambia (I1).
    #[error("la rama del evento no es la del pedido (I1)")]
    RamaDistinta,
    /// El intento ya existe: un intento nuevo trae id nuevo (I1).
    #[error("el intento ya existe en el pedido (I1)")]
    IntentoDuplicado,
    #[error("el pedido no tiene ese intento")]
    IntentoDesconocido,
    /// La sesion que arranca no es la anunciada: la identidad no se hereda.
    #[error("la sesion no es la del intento")]
    SesionDistinta,
    /// El evento abre otra PR: una PR por pedido (I1).
    #[error("el pedido ya registra otra PR (I1)")]
    PrDistinta,
    /// Firma sobre un estado sin PR registrada: falta enriquecer (RUST-21).
    #[error("firma sin PR registrada en el pedido")]
    PrSinRegistrar,
    /// La firma no es para este `head`: cae, la PR sigue (I3).
    #[error("la firma no vale para este head (I3)")]
    HeadDistinto,
    /// Par (estado, evento) sin transicion en `MAQUINA-ESTADOS.md` §3.
    #[error("transicion invalida: {evento} en estado {estado}")]
    TransicionInvalida { estado: String, evento: String },
    /// La cadena de intentos llego al tope de fallos (DEV-VIDA-INTENTO
    /// punto 3): no se relanza solo; el PM decide con el aviso delante.
    #[error(
        "cortacircuito: el pedido acumula {fallos} intentos fallidos; no se relanza solo, el PM decide"
    )]
    Cortacircuito { fallos: usize },
}

fn invalida(p: &Pedido, e: &Evento) -> Rechazo {
    Rechazo::TransicionInvalida {
        estado: p.estado().nombre().to_string(),
        evento: e.nombre().to_string(),
    }
}

fn mismo_pedido(p: &Pedido, e: &Evento) -> Result<(), Rechazo> {
    if p.id() == e.pedido() {
        Ok(())
    } else {
        Err(Rechazo::PedidoDistinto(e.pedido().to_string()))
    }
}

fn intento_nuevo(p: &Pedido, id: &IntentoId) -> Result<(), Rechazo> {
    if p.intentos().iter().any(|i| i.id() == id) {
        Err(Rechazo::IntentoDuplicado)
    } else {
        Ok(())
    }
}

/// The latest attempt is the only one whose reports still count
/// (DEV-VIDA-INTENTO point 5): a heartbeat or delivery of an older,
/// already liquidated attempt never moves the new one.
fn es_ultimo(p: &Pedido, intento: &IntentoId) -> bool {
    p.intentos().last().is_some_and(|i| i.id() == intento)
}

/// Liquidates `intento` with `fin`; the first final stands, so a late report
/// never rewrites how an attempt ended.
fn liquidar(p: &mut Pedido, intento: &IntentoId, fin: Fin) {
    if let Some(i) = p.intento_mut(intento) {
        i.liquidar(fin);
    }
}

/// Liquidates the latest attempt, if it has one and is still open.
fn liquidar_ultimo(p: &mut Pedido, fin: Fin) {
    if let Some(id) = p.intentos().last().map(Intento::id).cloned() {
        liquidar(p, &id, fin);
    }
}

fn con_pr(p: &mut Pedido, pr: NumeroPr) -> Result<(), Rechazo> {
    match p.pr() {
        None => {
            p.registrar_pr(pr);
            Ok(())
        }
        Some(n) if n == pr => Ok(()),
        Some(_) => Err(Rechazo::PrDistinta),
    }
}

/// Aplica el evento al pedido: pedido nuevo con efectos, o rechazo.
pub fn aplicar(p: &Pedido, e: &Evento) -> Result<Transicion, Rechazo> {
    mismo_pedido(p, e)?;
    match e {
        Evento::Lanzado {
            intento,
            base,
            rama,
            ..
        } => match p.estado() {
            Estado::Alta => lanzar(p, intento, base, rama),
            Estado::Encolado | Estado::Trabajando | Estado::Entregado => Err(invalida(p, e)),
            Estado::EnRevision | Estado::PrAbierta { .. } => Err(invalida(p, e)),
            Estado::Approved { .. } | Estado::EnColaMerge | Estado::Mergeado => Err(invalida(p, e)),
            Estado::Cerrado | Estado::Detenido | Estado::Caido => Err(invalida(p, e)),
            Estado::Devuelto | Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::Arrancado {
            intento, sesion, ..
        } => match p.estado() {
            // `Entregado` too: a red delivery gate sends the same attempt
            // back to work (the session resumes; `arrancar` still pins the
            // announced session, so a foreign session is rejected).
            Estado::Encolado | Estado::Entregado => arrancar(p, intento, sesion),
            Estado::Alta | Estado::Trabajando => Err(invalida(p, e)),
            Estado::EnRevision | Estado::PrAbierta { .. } => Err(invalida(p, e)),
            Estado::Approved { .. } | Estado::EnColaMerge | Estado::Mergeado => Err(invalida(p, e)),
            Estado::Cerrado | Estado::Detenido | Estado::Caido => Err(invalida(p, e)),
            Estado::Devuelto | Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::Entregado { intento, .. } => match p.estado() {
            Estado::Trabajando | Estado::Entregado => entregar(p, intento),
            // A dev that queued its delivery and then ended is swept to
            // `Caido`; the gate's green verdict on that same attempt proves
            // the delivery, so it lands `Entregado` instead of a relaunch.
            Estado::Caido => entregar(p, intento),
            Estado::Alta | Estado::Encolado | Estado::EnRevision => Err(invalida(p, e)),
            Estado::PrAbierta { .. } | Estado::Approved { .. } => Err(invalida(p, e)),
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => Err(invalida(p, e)),
            Estado::Detenido | Estado::Devuelto => Err(invalida(p, e)),
            Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::ARevision { arbol, .. } => match p.estado() {
            Estado::Entregado => revisar(p, arbol),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::EnRevision | Estado::PrAbierta { .. } => Err(invalida(p, e)),
            Estado::Approved { .. } | Estado::EnColaMerge | Estado::Mergeado => Err(invalida(p, e)),
            Estado::Cerrado | Estado::Detenido | Estado::Caido => Err(invalida(p, e)),
            Estado::Devuelto | Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::PrAbierta { pr, head, .. } => match p.estado() {
            // `EnColaMerge` too (COLA-HEAD-NUEVO): registering the PR with a
            // new head is the head-change exit — out of the merge queue, the
            // signature of the old SHA falls, back to `PrAbierta`.
            Estado::EnRevision
            | Estado::PrAbierta { .. }
            | Estado::Approved { .. }
            | Estado::EnColaMerge => pr::abrir_pr(p, *pr, head),
            // REUBICAR-TRAS-ROJO-MERGE: a PR returned by the merge gate whose
            // head now conflicts with main is moved onto main by the PM
            // (`reubicar`) and re-registered on the same PR with a new head;
            // the old signature falls. The table opens the door (same PR
            // only, `con_pr`); `reubicar` demands that the return came from
            // a merge-gate red on the current head, never from a review.
            Estado::Devuelto => pr::abrir_pr(p, *pr, head),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::Entregado | Estado::Mergeado => Err(invalida(p, e)),
            Estado::Cerrado | Estado::Detenido | Estado::Caido => Err(invalida(p, e)),
            Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        // A legacy `Firmada` replays like the `Approved` that replaced it.
        Evento::Approved { head, .. } | Evento::Firmada { head, .. } => match p.estado() {
            Estado::PrAbierta { .. } | Estado::Approved { .. } => pr::aprobar(p, head),
            // A review of the delivered commit before the PR exists: kept on
            // the order, it approves the PR that opens on that same head. A
            // legacy `Firmada` was only ever written over a registered PR.
            Estado::Entregado | Estado::EnRevision if matches!(e, Evento::Approved { .. }) => {
                pr::aprobar_antes_de_pr(p, head)
            }
            Estado::Entregado | Estado::EnRevision => Err(invalida(p, e)),
            // ESTADO-ESCALADO: only the supervisor's `relay resolve ... approve`
            // leaves the escalation with a signature.
            Estado::Escalated { .. }
                if matches!(
                    e,
                    Evento::Approved {
                        source: ApprovalSource::Supervisor,
                        ..
                    }
                ) =>
            {
                pr::aprobar_escalado(p, head)
            }
            Estado::Escalated { .. } => Err(invalida(p, e)),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => Err(invalida(p, e)),
            Estado::Detenido | Estado::Caido | Estado::Devuelto => Err(invalida(p, e)),
            Estado::Descartado => Err(invalida(p, e)),
        },
        // EVENTO-APROBADA: only an approved head enters the queue; the
        // queue never records the approval itself.
        Evento::EncoladaMerge { .. } => match p.estado() {
            Estado::Approved { .. } | Estado::EnColaMerge => pr::encolar(p),
            // MERGE-REENCOLAR-MISMO-HEAD: el rojo del gate de merge devuelve
            // el pedido, pero el head sigue firmado y verde en entrega; el PM
            // o el PO lo reencolan sobre el mismo head por el camino
            // existente (`mergear --pr N`, o `revisar ok` de nuevo). La tabla
            // abre la puerta; las condiciones (mismo head firmado, entrega
            // verde, origen merge, actor y tope) las exige `encolar_merge`.
            Estado::Devuelto => pr::reencolar(p),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::Entregado | Estado::EnRevision => Err(invalida(p, e)),
            Estado::PrAbierta { .. } | Estado::Mergeado | Estado::Cerrado => Err(invalida(p, e)),
            Estado::Detenido | Estado::Caido => Err(invalida(p, e)),
            Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::Mergeada { .. } => match p.estado() {
            Estado::EnColaMerge | Estado::Mergeado => pr::mergear(p),
            // DEVUELVE-CANCELA-MERGE: el head de un pedido `Devuelto` que
            // igual llegó a main (carrera previa al veto, o merge manual del
            // dueño) se registra `Mergeado` con la nota `integrado tras
            // devolución`. Sirve para repararlo de una vez; la devolución
            // queda en la historia y las medidas la siguen contando.
            Estado::Devuelto => pr::mergear(p),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::Entregado | Estado::EnRevision => Err(invalida(p, e)),
            Estado::PrAbierta { .. } | Estado::Approved { .. } => Err(invalida(p, e)),
            Estado::Cerrado | Estado::Detenido | Estado::Caido => Err(invalida(p, e)),
            Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::Cerrado { .. } => match p.estado() {
            // Delivered onward too: the integrated-elsewhere and manual
            // closes retire an order whose content already reached main
            // without a forge merge event (the receipt close in `relay_engine_motor::cierre`).
            Estado::Entregado | Estado::EnRevision => cerrar(p),
            Estado::PrAbierta { .. } | Estado::Approved { .. } => cerrar(p),
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => cerrar(p),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::Detenido | Estado::Caido => Err(invalida(p, e)),
            Estado::Devuelto | Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::Detenido { .. } => match p.estado() {
            Estado::Encolado | Estado::Trabajando => detener(p),
            Estado::Entregado | Estado::EnRevision => detener(p),
            Estado::Alta | Estado::PrAbierta { .. } => Err(invalida(p, e)),
            Estado::Approved { .. } | Estado::EnColaMerge | Estado::Mergeado => Err(invalida(p, e)),
            Estado::Cerrado | Estado::Detenido | Estado::Caido => Err(invalida(p, e)),
            Estado::Devuelto | Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::Caido { intento, .. } => match p.estado() {
            Estado::Encolado | Estado::Trabajando => caer(p, intento),
            Estado::Entregado => caer(p, intento),
            Estado::Alta | Estado::EnRevision => Err(invalida(p, e)),
            Estado::PrAbierta { .. } | Estado::Approved { .. } => Err(invalida(p, e)),
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => Err(invalida(p, e)),
            Estado::Detenido | Estado::Caido | Estado::Devuelto => Err(invalida(p, e)),
            Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        Evento::Devuelto { .. } => match p.estado() {
            Estado::Entregado | Estado::EnRevision => devolver(p),
            Estado::PrAbierta { .. } | Estado::Approved { .. } => devolver(p),
            Estado::EnColaMerge => devolver(p),
            // ESTADO-ESCALADO: `relay resolve ... return` is the supervisor's
            // way out of the parked order.
            Estado::Escalated { .. } => devolver(p),
            // A first delivery is `Trabajando` until its gate is green, so the
            // delivery gate's red returns it from there. Only that gate writes
            // `MergeRed`; a review never returns an attempt still working.
            Estado::Trabajando
                if matches!(
                    e,
                    Evento::Devuelto {
                        cause: Some(ReturnCause::MergeRed),
                        ..
                    }
                ) =>
            {
                devolver(p)
            }
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::Mergeado | Estado::Cerrado | Estado::Detenido => Err(invalida(p, e)),
            Estado::Caido | Estado::Devuelto | Estado::Descartado => Err(invalida(p, e)),
        },
        Evento::Descartado { .. } => match p.estado() {
            Estado::Cerrado | Estado::Descartado => Err(invalida(p, e)),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => descartar(p),
            Estado::Entregado | Estado::EnRevision => descartar(p),
            Estado::PrAbierta { .. } | Estado::Approved { .. } => descartar(p),
            Estado::EnColaMerge | Estado::Mergeado => descartar(p),
            Estado::Detenido | Estado::Caido | Estado::Devuelto => descartar(p),
            // ESTADO-ESCALADO: `relay resolve ... discard` ends the parked order.
            Estado::Escalated { .. } => descartar(p),
        },
        // ESTADO-ESCALADO: the park is entered from a PR in review, a return
        // or a fall; the effect opens the supervisor's commitment and no
        // notice duplicates it.
        Evento::Escalated { class, .. } => match p.estado() {
            Estado::PrAbierta { .. } | Estado::Devuelto | Estado::Caido => escalar(p, *class),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::Entregado | Estado::EnRevision => Err(invalida(p, e)),
            Estado::Approved { .. } | Estado::EnColaMerge | Estado::Mergeado => Err(invalida(p, e)),
            Estado::Cerrado | Estado::Detenido => Err(invalida(p, e)),
            Estado::Escalated { .. } | Estado::Descartado => Err(invalida(p, e)),
        },
        Evento::Reintentado { intento, base, .. } => match p.estado() {
            Estado::Detenido | Estado::Caido => reintentar(p, intento, base),
            Estado::Devuelto => reintentar(p, intento, base),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::Entregado | Estado::EnRevision => Err(invalida(p, e)),
            Estado::PrAbierta { .. } | Estado::Approved { .. } => Err(invalida(p, e)),
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => Err(invalida(p, e)),
            Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        // DEVOLUCION-ANULADA: only a rework still queued (its attempt never
        // started) can be undone; once a session runs, the new attempt owns
        // the order and a wrong return is answered by its delivery.
        Evento::DevolucionAnulada { intento, head, .. } => match p.estado() {
            Estado::Encolado => anular_devolucion(p, e, intento, head),
            _ => Err(invalida(p, e)),
        },
        Evento::CierreHistorico { estado, .. } => match (p.estado(), estado) {
            // Cierre histórico del reconcile: una proyección que avanzó y
            // nunca se cerró converge al final que el recibo ya dice. Nunca
            // desde `Alta` (sin proyección no hay qué cerrar) ni desde un
            // final (un final no se reescribe), y solo hacia un final.
            (
                Estado::Encolado
                | Estado::Trabajando
                | Estado::Entregado
                | Estado::EnRevision
                | Estado::PrAbierta { .. }
                | Estado::Approved { .. }
                | Estado::EnColaMerge
                | Estado::Mergeado
                | Estado::Detenido
                | Estado::Caido
                | Estado::Escalated { .. },
                destino,
            ) if destino.es_terminal() => Ok(mover(p, destino.clone(), vec![])),
            _ => Err(invalida(p, e)),
        },
        Evento::GateTerminado { head, verde, .. } => match p.estado() {
            Estado::EnColaMerge => pr::terminar_gate(p, head, *verde),
            Estado::Mergeado if *verde => pr::terminar_gate(p, head, true),
            Estado::Alta | Estado::Encolado | Estado::Trabajando => Err(invalida(p, e)),
            Estado::Entregado | Estado::EnRevision => Err(invalida(p, e)),
            Estado::PrAbierta { .. } | Estado::Approved { .. } => Err(invalida(p, e)),
            Estado::Mergeado | Estado::Cerrado | Estado::Detenido => Err(invalida(p, e)),
            Estado::Caido | Estado::Devuelto | Estado::Descartado => Err(invalida(p, e)),
            Estado::Escalated { .. } => Err(invalida(p, e)),
        },
        // One lens's vote, the round's record and the legacy PM `ok` are
        // facts, not transitions: the round decides through its own
        // `Approved` or `Devuelto` (VEREDICTO-COMBINADO), the PM's `ok`
        // through `Approved`. A merged, closed or discarded request has no
        // review left (REVISOR-MUERE-CON-PEDIDO): its reviewers were stopped
        // by the terminal transition, so a late fact is rejected.
        Evento::Revisado { .. }
        | Evento::RevisionCaida { .. }
        | Evento::RoundDecided { .. }
        | Evento::RevisionPm { .. } => match p.estado() {
            Estado::Mergeado | Estado::Cerrado | Estado::Descartado => Err(invalida(p, e)),
            Estado::Alta
            | Estado::Encolado
            | Estado::Trabajando
            | Estado::Entregado
            | Estado::EnRevision
            | Estado::PrAbierta { .. }
            | Estado::Approved { .. }
            | Estado::EnColaMerge
            | Estado::Detenido
            | Estado::Caido
            | Estado::Devuelto
            | Estado::Escalated { .. } => Ok(Transicion::nueva(p.clone(), vec![])),
        },
    }
}

fn mover(p: &Pedido, hasta: Estado, efectos: Vec<Efecto>) -> Transicion {
    let desde = p.estado().fase();
    let mut nuevo = p.clone();
    nuevo.fijar_estado(hasta);
    let hasta_fase = nuevo.estado().fase();
    let mut todos = avisos_de(desde, hasta_fase, nuevo.id().as_str());
    todos.extend(efectos);
    Transicion::nueva(nuevo, todos)
}

fn lanzar(p: &Pedido, intento: &IntentoId, base: &Sha, rama: &str) -> Result<Transicion, Rechazo> {
    if rama != p.rama() {
        return Err(Rechazo::RamaDistinta);
    }
    intento_nuevo(p, intento)?;
    let mut nuevo = p.clone();
    nuevo.agregar_intento(Intento::nuevo(intento.clone(), base.clone(), None));
    nuevo.fijar_estado(Estado::Encolado);
    Ok(Transicion::nueva(nuevo, vec![]))
}

fn arrancar(p: &Pedido, intento: &IntentoId, sesion: &SesionId) -> Result<Transicion, Rechazo> {
    if !p.intentos().iter().any(|i| i.id() == intento) {
        return Err(Rechazo::IntentoDesconocido);
    }
    // A heartbeat of an attempt a retry already replaced is ignored: the new
    // attempt owns the pedido (DEV-VIDA-INTENTO point 5).
    if !es_ultimo(p, intento) {
        return Ok(Transicion::nueva(p.clone(), vec![]));
    }
    let mut nuevo = p.clone();
    let vivo = nuevo
        .intento_mut(intento)
        .ok_or(Rechazo::IntentoDesconocido)?;
    match vivo.sesion() {
        None => vivo.fijar_sesion(sesion.clone()),
        Some(actual) if actual == sesion => {}
        Some(_) => return Err(Rechazo::SesionDistinta),
    }
    nuevo.fijar_estado(Estado::Trabajando);
    Ok(Transicion::nueva(nuevo, vec![]))
}

fn entregar(p: &Pedido, intento: &IntentoId) -> Result<Transicion, Rechazo> {
    if !p.intentos().iter().any(|i| i.id() == intento) {
        return Err(Rechazo::IntentoDesconocido);
    }
    // A delivery of an attempt a retry already replaced is ignored: it does
    // not move the new attempt to `Entregado` (DEV-VIDA-INTENTO point 5).
    if !es_ultimo(p, intento) {
        return Ok(Transicion::nueva(p.clone(), vec![]));
    }
    let mut nuevo = p.clone();
    liquidar(&mut nuevo, intento, Fin::Exito);
    Ok(mover(&nuevo, Estado::Entregado, vec![]))
}

fn revisar(p: &Pedido, arbol: &ArbolId) -> Result<Transicion, Rechazo> {
    Ok(mover(
        p,
        Estado::EnRevision,
        vec![Efecto::PedirGate {
            arbol: arbol.clone(),
        }],
    ))
}

fn efecto_detener(i: &Intento) -> Vec<Efecto> {
    i.sesion()
        .cloned()
        .map(|sesion| Efecto::Detener { sesion })
        .into_iter()
        .collect()
}

/// Stop effect for the session of the latest attempt, if it has one.
fn detener_ultimo(p: &Pedido) -> Vec<Efecto> {
    p.intentos().last().map(efecto_detener).unwrap_or_default()
}

/// Effects of a terminal transition: stop the latest attempt's session and
/// the request's reviewers, retire the request's worktree and close its PR.
/// All are deduplicated by their outbox key (WORKTREE-AL-CERRAR: one effect,
/// shared by close and discard; REVISOR-MUERE-CON-PEDIDO: the reviewers stop
/// before their worktree goes; CAUSAS-Y-DESCARTE: one discard policy, the PR
/// closes as a terminal effect in both entry points).
fn terminales(p: &Pedido) -> Vec<Efecto> {
    let mut efectos = detener_ultimo(p);
    efectos.push(Efecto::StopReviewers);
    efectos.push(Efecto::RetirarWorktree {
        pedido: p.id().clone(),
    });
    efectos.push(Efecto::CerrarPr);
    efectos
}

fn cerrar(p: &Pedido) -> Result<Transicion, Rechazo> {
    // Idempotente (I2): cerrar lo cerrado no cambia nada; the session stop and
    // the worktree retire are deduplicated by their outbox keys.
    Ok(mover(p, Estado::Cerrado, terminales(p)))
}

fn detener(p: &Pedido) -> Result<Transicion, Rechazo> {
    let mut nuevo = p.clone();
    // A requested stop is not a failure (DEV-VIDA-INTENTO point 3): it is
    // liquidated as `Detenido`, which the circuit never counts.
    liquidar_ultimo(&mut nuevo, Fin::Detenido);
    Ok(mover(&nuevo, Estado::Detenido, detener_ultimo(p)))
}

fn caer(p: &Pedido, intento: &IntentoId) -> Result<Transicion, Rechazo> {
    let Some(caido) = p.intentos().iter().find(|i| i.id() == intento) else {
        return Err(Rechazo::IntentoDesconocido);
    };
    // The death of an attempt a retry already replaced is ignored: it never
    // takes the new attempt down (DEV-VIDA-INTENTO point 5).
    if !es_ultimo(p, intento) {
        return Ok(Transicion::nueva(p.clone(), vec![]));
    }
    let mut efectos = efecto_detener(caido);
    efectos.push(Efecto::RetirarWorktree {
        pedido: p.id().clone(),
    });
    let mut nuevo = p.clone();
    liquidar(&mut nuevo, intento, Fin::Fallo);
    Ok(mover(&nuevo, Estado::Caido, efectos))
}

fn devolver(p: &Pedido) -> Result<Transicion, Rechazo> {
    let mut nuevo = p.clone();
    liquidar_ultimo(&mut nuevo, Fin::Fallo);
    Ok(mover(&nuevo, Estado::Devuelto, vec![]))
}

fn descartar(p: &Pedido) -> Result<Transicion, Rechazo> {
    // Same terminal effects as close and drop: no twin path.
    Ok(mover(p, Estado::Descartado, terminales(p)))
}

/// ESTADO-ESCALADO: parks the order and asks the engine to open the single
/// commitment that owes its judgment to the `po` mailbox.
fn escalar(p: &Pedido, class: EscalationClass) -> Result<Transicion, Rechazo> {
    Ok(mover(
        p,
        Estado::Escalated { class },
        vec![Efecto::Escalar { class }],
    ))
}

/// Drops the unstarted rework attempt (liquidated as stopped, so it never
/// counts as a failure) and reopens the order's PR on `head`.
fn anular_devolucion(
    p: &Pedido,
    e: &Evento,
    intento: &IntentoId,
    head: &Sha,
) -> Result<Transicion, Rechazo> {
    if !es_ultimo(p, intento) {
        return Err(Rechazo::IntentoDesconocido);
    }
    if p.intentos().last().and_then(Intento::sesion).is_some() {
        return Err(invalida(p, e));
    }
    let Some(pr) = p.pr() else {
        return Err(Rechazo::PrSinRegistrar);
    };
    let mut nuevo = p.clone();
    liquidar(&mut nuevo, intento, Fin::Detenido);
    Ok(mover(
        &nuevo,
        Estado::PrAbierta {
            pr: Some(pr),
            head: Some(head.clone()),
        },
        vec![],
    ))
}

fn reintentar(p: &Pedido, intento: &IntentoId, base: &Sha) -> Result<Transicion, Rechazo> {
    // DEV-VIDA-INTENTO point 3: the third failed attempt opens the circuit;
    // the PM decides from the notice instead of the system relaunching.
    if p.fallos() >= TOPE_FALLOS {
        return Err(Rechazo::Cortacircuito { fallos: p.fallos() });
    }
    intento_nuevo(p, intento)?;
    let mut nuevo = p.clone();
    nuevo.agregar_intento(Intento::nuevo(intento.clone(), base.clone(), None));
    nuevo.fijar_estado(Estado::Encolado);
    Ok(Transicion::nueva(
        nuevo,
        vec![Efecto::Lanzar {
            intento: intento.clone(),
        }],
    ))
}
