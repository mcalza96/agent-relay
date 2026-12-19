#![allow(clippy::expect_used)]
//! COLA-HEAD-NUEVO: a PR queued for merge whose head changes on the forge
//! exits the queue. Registering the PR with the new head (`PrAbierta`)
//! from `EnColaMerge` drops the signature of the old SHA and lands in
//! `PrAbierta` with the new head, ready to sign again; a merge-gate
//! verdict for the old head arriving afterwards is refused by the table
//! (it is only valid inside the queue), so it never merges.

use relay_core::transicion::Rechazo;
use relay_core::{
    aplicar, Actor, ArbolId, Estado, Evento, Instante, IntentoId, NumeroPr, Pedido, PedidoId,
    SesionId, Sha, Ticket,
};

const PR: u64 = 1671;
const HEAD_VIEJO: &str = "b1f285d3b1f285d3b1f285d3b1f285d3b1f285d3";
const HEAD_NUEVO: &str = "7dfe5c967dfe5c967dfe5c967dfe5c967dfe5c96";

fn actor() -> Actor {
    Actor::nuevo("pm").expect("fixed")
}

fn at() -> Instante {
    Instante::nuevo("2026-12-13T03:40:00Z").expect("fixed")
}

fn sha(texto: &str) -> Sha {
    Sha::nuevo(texto).expect("fixed")
}

fn pedido() -> PedidoId {
    PedidoId::nuevo("SET-1671--PM-x--1").expect("fixed")
}

fn aplicar_ok(p: &Pedido, evento: &Evento) -> Pedido {
    aplicar(p, evento)
        .expect("canonical path")
        .nuevo_pedido()
        .clone()
}

/// Canonical path `Alta -> … -> EnColaMerge`, PR signed at `HEAD_VIEJO`.
fn en_cola_merge() -> Pedido {
    let (p, a, t) = (pedido(), actor(), at());
    let intento = IntentoId::nuevo("I-1").expect("fixed");
    let semilla = Pedido::nuevo(
        p.clone(),
        Ticket::nuevo("SET-1671").expect("fixed"),
        "dev/set-1671".to_string(),
    );
    let lanzado = aplicar_ok(
        &semilla,
        &Evento::Lanzado {
            pedido: p.clone(),
            intento: intento.clone(),
            base: sha(HEAD_VIEJO),
            rama: "dev/set-1671".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
    );
    let trabajando = aplicar_ok(
        &lanzado,
        &Evento::Arrancado {
            pedido: p.clone(),
            intento: intento.clone(),
            sesion: SesionId::nuevo("ses_1").expect("fixed"),
            actor: a.clone(),
            en: t.clone(),
        },
    );
    let entregado = aplicar_ok(
        &trabajando,
        &Evento::Entregado {
            pedido: p.clone(),
            intento,
            head: sha(HEAD_VIEJO),
            actor: a.clone(),
            en: t.clone(),
        },
    );
    let en_revision = aplicar_ok(
        &entregado,
        &Evento::ARevision {
            pedido: p.clone(),
            arbol: ArbolId::nuevo(HEAD_VIEJO).expect("fixed"),
            actor: a.clone(),
            en: t.clone(),
        },
    );
    let pr_abierta = abrir_pr(&en_revision, HEAD_VIEJO);
    let firmada = firmar(&pr_abierta, HEAD_VIEJO);
    aplicar_ok(
        &firmada,
        &Evento::EncoladaMerge {
            pedido: p,
            actor: a,
            en: t,
        },
    )
}

fn abrir_pr(p: &Pedido, head: &str) -> Pedido {
    aplicar_ok(
        p,
        &Evento::PrAbierta {
            pedido: pedido(),
            pr: NumeroPr::nuevo(PR).expect("fixed"),
            head: sha(head),
            actor: actor(),
            en: at(),
        },
    )
}

fn firmar(p: &Pedido, head: &str) -> Pedido {
    aplicar_ok(
        p,
        &Evento::Firmada {
            pedido: pedido(),
            head: sha(head),
            actor: actor(),
            en: at(),
            harness: None,
            sesion: None,
            nota: None,
        },
    )
}

fn gate(verde: bool, head: &str) -> Evento {
    Evento::GateTerminado {
        pedido: pedido(),
        head: sha(head),
        verde,
        actor: actor(),
        en: at(),
    }
}

/// Criterion: `EnColaMerge` plus a newly registered head lands in
/// `PrAbierta` with that head (out of the queue, old signature dropped);
/// signing that head returns the order to `EnColaMerge`.
#[test]
fn head_nuevo_desde_la_cola_vuelve_a_pr_abierta_y_se_refirma() {
    let en_cola = en_cola_merge();
    assert_eq!(en_cola.estado(), &Estado::EnColaMerge);

    let reabierta = abrir_pr(&en_cola, HEAD_NUEVO);
    assert_eq!(
        reabierta.estado(),
        &Estado::PrAbierta {
            pr: Some(NumeroPr::nuevo(PR).expect("fixed")),
            head: Some(sha(HEAD_NUEVO)),
        }
    );

    let refirmada = firmar(&reabierta, HEAD_NUEVO);
    assert_eq!(
        refirmada.estado(),
        &Estado::Approved {
            head: Some(sha(HEAD_NUEVO)),
        }
    );
    let encolada = aplicar_ok(
        &refirmada,
        &Evento::EncoladaMerge {
            pedido: pedido(),
            actor: actor(),
            en: at(),
        },
    );
    assert_eq!(encolada.estado(), &Estado::EnColaMerge);
}

/// Criterion: a merge-gate verdict for the old head arriving after the
/// head change does not merge. The refusal already exists for any verdict
/// outside the merge queue (the order is back in `PrAbierta`); this pins
/// it for the head-change path instead of duplicating the case.
#[test]
fn veredicto_del_gate_con_el_head_viejo_tras_el_cambio_no_mergea() {
    let en_cola = en_cola_merge();
    // Sanity: inside the queue the old head's green verdict is accepted
    // and only publishes the status (the order stays queued).
    let juzgada = aplicar(&en_cola, &gate(true, HEAD_VIEJO)).expect("green in queue");
    assert_eq!(juzgada.nuevo_pedido().estado(), &Estado::EnColaMerge);

    let reabierta = abrir_pr(&en_cola, HEAD_NUEVO);
    for verde in [true, false] {
        let rechazo = aplicar(&reabierta, &gate(verde, HEAD_VIEJO))
            .expect_err("a verdict outside the queue is refused");
        assert!(
            matches!(rechazo, Rechazo::TransicionInvalida { .. }),
            "{rechazo:?}"
        );
    }
    // `aplicar` is pure: the order stands in `PrAbierta` at the new head.
    assert_eq!(
        reabierta.estado(),
        &Estado::PrAbierta {
            pr: Some(NumeroPr::nuevo(PR).expect("fixed")),
            head: Some(sha(HEAD_NUEVO)),
        }
    );
}

/// RONDA-POR-HEAD: a `PrAbierta` at a head other than the one the order
/// stood on asks for the reviewer round; the same head asks for nothing.
#[test]
fn only_a_new_head_asks_for_the_reviewer_round() {
    use relay_core::efecto::Efecto;
    let ronda = |p: &Pedido, head: &str| {
        aplicar(
            p,
            &Evento::PrAbierta {
                pedido: pedido(),
                pr: NumeroPr::nuevo(PR).expect("fixed"),
                head: sha(head),
                actor: actor(),
                en: at(),
            },
        )
        .expect("opens")
        .efectos()
        .iter()
        .filter(|e| matches!(e, Efecto::LaunchReviewers { .. }))
        .cloned()
        .collect::<Vec<_>>()
    };
    let viejo = abrir_pr(
        &firmar(&abrir_pr(&en_cola_merge(), HEAD_NUEVO), HEAD_NUEVO),
        HEAD_VIEJO,
    );
    assert_eq!(
        ronda(&viejo, HEAD_NUEVO),
        vec![Efecto::LaunchReviewers {
            head: sha(HEAD_NUEVO)
        }]
    );
    assert!(ronda(&viejo, HEAD_VIEJO).is_empty(), "same head, no round");
    let firmada = firmar(&viejo, HEAD_VIEJO);
    assert!(
        ronda(&firmada, HEAD_VIEJO).is_empty(),
        "signed head restated"
    );
    assert_eq!(ronda(&en_cola_merge(), HEAD_NUEVO).len(), 1, "queue exit");
}
