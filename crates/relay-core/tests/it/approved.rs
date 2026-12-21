#![allow(clippy::expect_used)]
//! EVENTO-APROBADA: one decision, one event. Only an approved head enters
//! the merge queue; a legacy `Firmada` row reads as the `Approved` that
//! replaced it without editing the log, and a stored `Firmada` projection
//! still reads as the renamed state.

use relay_core::transicion::Rechazo;
use relay_core::{
    aplicar, Actor, ApprovalSource, ArbolId, Estado, Evento, Instante, IntentoId, NumeroPr, Pedido,
    PedidoId, SesionId, Sha, Ticket,
};

const HEAD: &str = "b1f285d3b1f285d3b1f285d3b1f285d3b1f285d3";
const OTRO: &str = "7dfe5c967dfe5c967dfe5c967dfe5c967dfe5c96";

fn pid() -> PedidoId {
    PedidoId::nuevo("T-1--PM-x--1").expect("fixed")
}

fn actor() -> Actor {
    Actor::nuevo("PM-x").expect("fixed")
}

fn at() -> Instante {
    Instante::nuevo("2026-12-19T10:00:00Z").expect("fixed")
}

fn sha(texto: &str) -> Sha {
    Sha::nuevo(texto).expect("fixed")
}

fn paso(p: &Pedido, e: &Evento) -> Pedido {
    aplicar(p, e).expect("valid step").nuevo_pedido().clone()
}

fn approved(head: &str) -> Evento {
    Evento::Approved {
        pedido: pid(),
        head: sha(head),
        source: ApprovalSource::Pm,
        actor: actor(),
        en: at(),
        harness: None,
        sesion: None,
        nota: None,
        sin_revisores: None,
    }
}

fn encolada() -> Evento {
    Evento::EncoladaMerge {
        pedido: pid(),
        actor: actor(),
        en: at(),
    }
}

fn abrir_pr(head: &str) -> Evento {
    Evento::PrAbierta {
        pedido: pid(),
        pr: NumeroPr::nuevo(7).expect("fixed"),
        head: sha(head),
        actor: actor(),
        en: at(),
    }
}

/// `Alta -> … -> Entregado` on `HEAD`.
fn entregado() -> Pedido {
    let intento = IntentoId::nuevo("I-1").expect("fixed");
    let semilla = Pedido::nuevo(
        pid(),
        Ticket::nuevo("T-1").expect("fixed"),
        "dev/t-1".into(),
    );
    let lanzado = paso(
        &semilla,
        &Evento::Lanzado {
            pedido: pid(),
            intento: intento.clone(),
            base: sha(HEAD),
            rama: "dev/t-1".into(),
            actor: actor(),
            en: at(),
        },
    );
    let trabajando = paso(
        &lanzado,
        &Evento::Arrancado {
            pedido: pid(),
            intento: intento.clone(),
            sesion: SesionId::nuevo("ses_1").expect("fixed"),
            actor: actor(),
            en: at(),
        },
    );
    paso(
        &trabajando,
        &Evento::Entregado {
            pedido: pid(),
            intento,
            head: sha(HEAD),
            actor: actor(),
            en: at(),
        },
    )
}

fn en_revision(p: &Pedido) -> Pedido {
    paso(
        p,
        &Evento::ARevision {
            pedido: pid(),
            arbol: ArbolId::nuevo(HEAD).expect("fixed"),
            actor: actor(),
            en: at(),
        },
    )
}

/// (a) A PR enqueued without `Approved`: the table refuses the transition.
#[test]
fn an_open_pr_without_approval_cannot_enter_the_merge_queue() {
    let abierta = paso(&en_revision(&entregado()), &abrir_pr(HEAD));
    assert_eq!(abierta.estado().nombre(), "PrAbierta");
    assert_eq!(
        aplicar(&abierta, &encolada()).err(),
        Some(Rechazo::TransicionInvalida {
            estado: "PrAbierta".into(),
            evento: "EncoladaMerge".into(),
        })
    );
    let aprobada = paso(&abierta, &approved(HEAD));
    assert_eq!(paso(&aprobada, &encolada()).estado(), &Estado::EnColaMerge);
}

/// A review of the delivered commit before the PR exists approves the PR
/// that opens on that head, and only that head.
#[test]
fn an_approval_before_the_pr_carries_to_the_pr_on_the_same_head() {
    let revisado = paso(&entregado(), &approved(HEAD));
    assert_eq!(
        revisado.estado().nombre(),
        "Entregado",
        "the gate still follows"
    );
    let abierta = paso(&en_revision(&revisado), &abrir_pr(HEAD));
    assert_eq!(
        abierta.estado(),
        &Estado::Approved {
            head: Some(sha(HEAD))
        }
    );
    assert!(abierta.aprobado().is_none(), "consumed by the PR");
    assert!(aplicar(&abierta, &encolada()).is_ok());

    let otra = paso(&en_revision(&revisado), &abrir_pr(OTRO));
    assert_eq!(
        otra.estado().nombre(),
        "PrAbierta",
        "another head is unapproved"
    );
    assert!(aplicar(&otra, &encolada()).is_err());
}

/// A legacy `Firmada` never stood before a PR: it is still refused there.
#[test]
fn a_legacy_firmada_before_the_pr_is_refused() {
    assert!(aplicar(&entregado(), &firmada(None, None)).is_err());
}

fn firmada(harness: Option<&str>, sesion: Option<&str>) -> Evento {
    Evento::Firmada {
        pedido: pid(),
        head: sha(HEAD),
        actor: actor(),
        en: at(),
        harness: harness.map(str::to_string),
        sesion: sesion.map(str::to_string),
        nota: None,
    }
}

#[test]
fn a_legacy_firmada_without_signer_reads_as_the_pm_approval() {
    let evento = firmada(None, None);
    let (head, source) = evento.aprobacion().expect("an approval");
    assert_eq!(head.as_str(), HEAD);
    assert_eq!(source, ApprovalSource::Pm);
}

#[test]
fn a_legacy_firmada_with_signer_reads_as_the_supervisor_approval() {
    let evento = firmada(Some("opencode"), Some("ses_1"));
    assert_eq!(
        evento.aprobacion().map(|(_, s)| s),
        Some(ApprovalSource::Supervisor)
    );
}

#[test]
fn a_stored_firmada_row_deserializes_and_keeps_its_reading() {
    let fila = serde_json::json!({"Firmada": {
        "pedido": "T-1--PM-x--1", "head": HEAD, "actor": "PM-x",
        "en": "2026-12-19T10:00:00Z"
    }});
    let evento: Evento = serde_json::from_value(fila).expect("legacy row reads");
    assert_eq!(
        evento.aprobacion().map(|(_, s)| s),
        Some(ApprovalSource::Pm)
    );
}

#[test]
fn a_stored_firmada_projection_reads_as_approved() {
    let estado: Estado =
        serde_json::from_value(serde_json::json!({"Firmada": {"head": HEAD}})).expect("alias");
    assert_eq!(
        estado,
        Estado::Approved {
            head: Some(Sha::nuevo(HEAD).expect("fixed"))
        }
    );
    assert_eq!(estado.nombre(), "Approved");
}

#[test]
fn approved_serializes_its_source_in_lowercase() {
    let evento = Evento::Approved {
        pedido: PedidoId::nuevo("T-1--PM-x--1").expect("fixed"),
        head: Sha::nuevo(HEAD).expect("fixed"),
        source: ApprovalSource::Owner,
        actor: Actor::nuevo("po").expect("fixed"),
        en: Instante::nuevo("2026-12-19T10:00:00Z").expect("fixed"),
        harness: None,
        sesion: None,
        nota: None,
        sin_revisores: None,
    };
    let valor = serde_json::to_value(&evento).expect("serializes");
    assert_eq!(valor["Approved"]["source"], "owner");
    assert_eq!(ApprovalSource::Owner.as_str(), "owner");
}
