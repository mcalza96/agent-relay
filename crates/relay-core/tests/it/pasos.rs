//! Infra compartida de las semillas: pasos declarativos (`S`), el
//! constructor de eventos y los corredores con invariantes.
//! Vive para `semillas.rs` (familia A) y `semillas_avisos.rs`
//! (familia B): el tope de 400 lineas por `.rs` obliga el corte.
//!
//! Cada target usa un subconjunto: lo demas queda sin uso en ese target
//! y el `allow` evita el ruido (el codigo si se usa, en el otro).
#![allow(dead_code)]
#![allow(clippy::expect_used)]

use relay_core::{
    aplicar, Actor, Efecto, Evento, Instante, IntentoId, NumeroPr, Pedido, PedidoId, Rechazo,
    SesionId, Sha, Ticket, Transicion,
};

pub fn ped() -> Pedido {
    Pedido::nuevo(
        PedidoId::nuevo("P-SEM").expect("fijo"),
        Ticket::nuevo("SEM").expect("fijo"),
        "dev/sem".to_string(),
    )
}

pub fn pr7() -> NumeroPr {
    NumeroPr::nuevo(7).expect("fijo")
}
pub fn iid(s: &str) -> IntentoId {
    IntentoId::nuevo(s).expect("fijo")
}
pub fn ses() -> SesionId {
    SesionId::nuevo("ses_sem_1").expect("fijo")
}
pub fn base_a() -> Sha {
    Sha::nuevo("ab12cd34").expect("fijo")
}
pub fn base_b() -> Sha {
    Sha::nuevo("cd34ef56").expect("fijo")
}
pub fn head_a() -> Sha {
    Sha::nuevo("aa11bb22").expect("fijo")
}
pub fn head_b() -> Sha {
    Sha::nuevo("cc33dd44").expect("fijo")
}
pub fn arbol() -> relay_core::ArbolId {
    relay_core::ArbolId::nuevo("beef0102").expect("fijo")
}
pub fn actor() -> Actor {
    Actor::nuevo("pm").expect("fijo")
}
pub fn en() -> Instante {
    Instante::nuevo("2026-12-02T12:00:00Z").expect("fijo")
}
pub fn ajena() -> String {
    "dev/ajena".into()
}

/// Un paso declarativo: evento coherente, salvo los dos sabotajes.
#[derive(Clone, Copy, Debug)]
pub enum S {
    Lanzar(&'static str),
    Arrancar(&'static str),
    Entregar(&'static str),
    Revisar,
    Abrir(u64),
    AbrirB(u64),
    Firmar,
    Encolar,
    Mergar,
    Cerrar,
    Detener,
    Caer(&'static str),
    Devolver,
    Descartar,
    Reintentar(&'static str),
    RamaAjena,
    PedidoAjeno,
}

/// Arma el evento con `(pedido, actor, en)` comunes y los campos dados.
macro_rules! paso {
    ($p:expr, $v:ident) => {
        Evento::$v { pedido: $p.id().clone(), actor: actor(), en: en() }
    };
    ($p:expr, $v:ident, $($f:ident : $x:expr),*) => {
        Evento::$v { pedido: $p.id().clone(), $($f : $x,)* actor: actor(), en: en() }
    };
}
// One `it` binary: the modules reach the macro by path (`use pasos::*`),
// not by `#[macro_use]` textual order.
pub(crate) use paso;

pub fn ev(p: &Pedido, s: &S) -> Evento {
    match s {
        S::Lanzar(i) => paso!(p, Lanzado, intento: iid(i), base: base_a(), rama: p.rama().into()),
        S::Arrancar(i) => paso!(p, Arrancado, intento: iid(i), sesion: ses()),
        S::Entregar(i) => paso!(p, Entregado, intento: iid(i), head: head_a()),
        S::Revisar => paso!(p, ARevision, arbol: arbol()),
        S::Abrir(n) => paso!(p, PrAbierta, pr: NumeroPr::nuevo(*n).expect("fijo"), head: head_a()),
        S::AbrirB(n) => paso!(p, PrAbierta, pr: NumeroPr::nuevo(*n).expect("fijo"), head: head_b()),
        S::Firmar => paso!(p, Firmada, head: head_a(), harness: None, sesion: None, nota: None),
        S::Encolar => paso!(p, EncoladaMerge),
        S::Mergar => paso!(p, Mergeada, nota: None),
        S::Cerrar => paso!(p, Cerrado),
        S::Detener => paso!(p, Detenido, motivo: "pausa".into()),
        S::Caer(i) => paso!(p, Caido, intento: iid(i), motivo: "murio".into(), causa: None),
        S::Devolver => paso!(p, Devuelto, motivo: "reubicar".into(), cause: None),
        S::Descartar => paso!(p, Descartado, motivo: "fuera".into()),
        S::Reintentar(i) => paso!(p, Reintentado, intento: iid(i), base: base_b()),
        S::RamaAjena => paso!(p, Lanzado, intento: iid("I-9"), base: base_a(), rama: ajena()),
        S::PedidoAjeno => Evento::Arrancado {
            pedido: PedidoId::nuevo("P-OTRO").expect("fijo"),
            intento: iid("I-1"),
            sesion: ses(),
            actor: actor(),
            en: en(),
        },
    }
}

/// Corre esperando exito en cada paso y verifica invariantes.
pub fn corre_t(p: &Pedido, pasos: &[S]) -> Vec<Transicion> {
    let mut actual = p.clone();
    let mut hechas = vec![];
    for s in pasos {
        let t: Transicion = aplicar(&actual, &ev(&actual, s)).expect("valida");
        actual = t.nuevo_pedido().clone();
        hechas.push(t);
    }
    hechas
}

pub fn corre(p: &Pedido, pasos: &[S]) -> Pedido {
    corre_t(p, pasos)
        .pop()
        .expect("pasos")
        .nuevo_pedido()
        .clone()
}

/// Corre esperando rechazo en el unico paso.
pub fn falla(p: &Pedido, s: &S) -> Rechazo {
    aplicar(p, &ev(p, s)).expect_err("debe rechazar")
}

pub fn avisos(t: &Transicion) -> Vec<&Efecto> {
    t.efectos()
        .iter()
        .filter(|e| matches!(e, Efecto::Avisar { .. }))
        .collect()
}

pub fn hasta_trabajando() -> Vec<S> {
    vec![S::Lanzar("I-1"), S::Arrancar("I-1")]
}
pub fn hasta_entregado() -> Vec<S> {
    [hasta_trabajando(), vec![S::Entregar("I-1")]].concat()
}
pub fn hasta_revision() -> Vec<S> {
    [hasta_entregado(), vec![S::Revisar]].concat()
}
pub fn flujo_base() -> Vec<S> {
    [hasta_revision(), vec![S::Abrir(7), S::Firmar]].concat()
}
pub fn flujo_cierre() -> Vec<S> {
    [flujo_base(), vec![S::Encolar, S::Mergar, S::Cerrar]].concat()
}
