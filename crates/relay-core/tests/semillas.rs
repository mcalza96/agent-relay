#![allow(clippy::expect_used)]
//! 19 semillas de la familia A (vida del pedido) de
//! `MAQUINA-ESTADOS.md` §1: cada una lleva el ticket que reproduce.

use relay_core::{Efecto, Estado, Rechazo};

#[macro_use]
#[path = "helpers/pasos.rs"]
mod pasos;

use pasos::*;
// RETRY-PR-UNICA: el reintento conserva la PR del pedido.
#[test]
fn retry_pr_unica() {
    let p = corre(
        &ped(),
        &[
            S::Lanzar("I-1"),
            S::Arrancar("I-1"),
            S::Caer("I-1"),
            S::Reintentar("I-2"),
            S::Arrancar("I-2"),
            S::Entregar("I-2"),
            S::Revisar,
            S::Abrir(7),
        ],
    );
    assert_eq!(p.pr(), Some(pr7()));
}

// RETRY-PERSISTE-RAMA: el reintento hereda la rama, no trae otra.
#[test]
fn retry_persiste_rama() {
    let p = corre(
        &ped(),
        &[hasta_entregado(), vec![S::Devolver, S::Reintentar("I-2")]].concat(),
    );
    assert_eq!(p.rama(), "dev/sem");
}

// RETRY-MISMA-PR: tras devolver, la misma PR se puede abrir de nuevo.
#[test]
fn retry_misma_pr() {
    let abrir = vec![S::Abrir(7)];
    let p = corre(
        &ped(),
        &[
            flujo_base()[..5].to_vec(),
            vec![S::Devolver, S::Reintentar("I-2")],
            // El intento nuevo I-2 es el vivo: el viejo ya no reporta.
            vec![S::Arrancar("I-2"), S::Entregar("I-2"), S::Revisar],
            abrir,
        ]
        .concat(),
    );
    assert_eq!(p.pr(), Some(pr7()));
}

// UNA-PR-POR-PEDIDO-RETRY: segunda PR con otro numero se rechaza.
#[test]
fn una_pr_por_pedido_retry() {
    let p = corre(&ped(), &flujo_base()[..5]);
    assert_eq!(falla(&p, &S::Abrir(9)), Rechazo::PrDistinta);
}

// RETRY-PR-ABIERTA-REGISTRA: abrir registra la PR en el pedido.
#[test]
fn retry_pr_abierta_registra() {
    let p = corre(&ped(), &flujo_base()[..5]);
    assert_eq!(p.pr(), Some(pr7()));
    assert!(matches!(p.estado(), Estado::PrAbierta { .. }));
}

// WORKTREE-RAMA-AJENA: lanzar con otra rama se rechaza (I1).
#[test]
fn worktree_rama_ajena() {
    assert_eq!(falla(&ped(), &S::RamaAjena), Rechazo::RamaDistinta);
}

// DESCARTAR-STUB-LANZADO: un pedido recien creado se puede descartar.
#[test]
fn descartar_stub_lanzado() {
    let p = corre(&ped(), &[S::Descartar]);
    assert!(matches!(p.estado(), Estado::Descartado));
}

// DESCARTAR-RAMA-CON-PR: descartar con PR no exige nada mas.
#[test]
fn descartar_rama_con_pr() {
    let p = corre(&ped(), &[flujo_base(), vec![S::Descartar]].concat());
    assert!(matches!(p.estado(), Estado::Descartado));
}

// RESTOS-POR-PEDIDO: lo cerrado no revive con otro lanzamiento.
#[test]
fn restos_por_pedido() {
    let p = corre(&ped(), &flujo_cierre());
    assert!(matches!(
        falla(&p, &S::Lanzar("I-9")),
        Rechazo::TransicionInvalida { .. }
    ));
}

// RELEVO-PR-SIN-DESCARTE: head nuevo cae la firma pero sigue la PR.
#[test]
fn relevo_pr_sin_descarte() {
    let p = corre(&ped(), &[flujo_base(), vec![S::AbrirB(7)]].concat());
    assert_eq!(p.pr(), Some(pr7()));
    assert!(matches!(p.estado(), Estado::PrAbierta { .. }));
}

// LANZAR-RETRY-BLOQUEADO: lanzar sobre pedido encolado se rechaza.
#[test]
fn lanzar_retry_bloqueado() {
    let p = corre(&ped(), &[S::Lanzar("I-1")]);
    assert!(matches!(
        falla(&p, &S::Lanzar("I-2")),
        Rechazo::TransicionInvalida { .. }
    ));
}

// SESION-NACE-MUERTA: el intento nace sin sesion y la ata al arrancar.
#[test]
fn sesion_nace_muerta() {
    let t = corre_t(&ped(), &[S::Lanzar("I-1")]);
    assert!(t[0].nuevo_pedido().intentos()[0].sesion().is_none());
    let p = corre(&ped(), &hasta_trabajando());
    assert_eq!(p.intentos()[0].sesion(), Some(&ses()));
}

// DEV-DETENIDO-DESPIERTA: detenido reintenta con intento nuevo y efecto.
#[test]
fn dev_detenido_despierta() {
    let t = corre_t(
        &ped(),
        &[hasta_trabajando(), vec![S::Detener, S::Reintentar("I-2")]].concat(),
    );
    assert!(matches!(t[3].nuevo_pedido().estado(), Estado::Encolado));
    assert!(t[3].efectos().contains(&Efecto::Lanzar {
        intento: iid("I-2")
    }));
}

// MOTOR-REGISTRA-PR-QUIETA: re-enqueueing for merge notifies nobody
// (AVISOS-RESULTADO-A-EVENTO: no `pm-urgencias` notice).
#[test]
fn motor_registra_pr_quieta() {
    let p = corre(&ped(), &[flujo_base(), vec![S::Encolar]].concat());
    let t = corre_t(&p, &[S::Encolar]);
    assert!(!t[0]
        .efectos()
        .iter()
        .any(|e| matches!(e, Efecto::Avisar { .. })));
}

// CERRAR-UNLOCK-IDEMPOTENTE: cerrar lo cerrado no cambia nada.
#[test]
fn cerrar_unlock_idempotente() {
    let p = corre(&ped(), &flujo_cierre());
    assert_eq!(p, corre(&p, &[S::Cerrar]));
}

// CIERRE-LINEA-POSTMERGE: mergeado cierra en un paso.
#[test]
fn cierre_linea_postmerge() {
    let p = corre(&ped(), &flujo_cierre()[..8]);
    let p1 = corre(&p, &[S::Cerrar]);
    assert!(matches!(p1.estado(), Estado::Cerrado));
}

// DEPENDENCIA-DROPPED: lo devuelto puede salir del flujo.
#[test]
fn dependencia_dropped() {
    let p = corre(
        &ped(),
        &[hasta_entregado(), vec![S::Devolver, S::Descartar]].concat(),
    );
    assert!(matches!(p.estado(), Estado::Descartado));
}

// RELAY-RECONOCE-DEV: re-arrancar no duplica trabajo.
#[test]
fn relay_reconoce_dev() {
    let p = corre(&ped(), &hasta_trabajando());
    assert!(matches!(
        falla(&p, &S::Arrancar("I-1")),
        Rechazo::TransicionInvalida { .. }
    ));
}

// ENTREGA-CLASE-POR-TICKET: el evento de otro pedido no entra.
#[test]
fn entrega_clase_por_ticket() {
    let p = corre(&ped(), &[S::Lanzar("I-1")]);
    assert!(matches!(
        falla(&p, &S::PedidoAjeno),
        Rechazo::PedidoDistinto(_)
    ));
}

// DEV-VIDA-INTENTO 5: latidos y reportes de un intento ya liquidado se ignoran.
#[test]
fn reporte_de_intento_viejo_no_cambia_el_nuevo() {
    let p = corre(
        &ped(),
        &[
            S::Lanzar("I-1"),
            S::Arrancar("I-1"),
            S::Caer("I-1"),
            S::Reintentar("I-2"),
            S::Arrancar("I-2"),
        ],
    );
    let t = relay_core::aplicar(&p, &ev(&p, &S::Entregar("I-1"))).expect("se ignora");
    assert!(
        matches!(t.nuevo_pedido().estado(), Estado::Trabajando),
        "la entrega vieja no mueve el pedido: {:?}",
        t.nuevo_pedido().estado()
    );
    assert_eq!(
        t.nuevo_pedido().intentos().last().map(|i| i.id().as_str()),
        Some("I-2")
    );
    assert!(t.efectos().is_empty());
    // La muerte vieja tampoco tumba al intento nuevo.
    let t = relay_core::aplicar(&p, &ev(&p, &S::Caer("I-1"))).expect("se ignora");
    assert!(
        matches!(t.nuevo_pedido().estado(), Estado::Trabajando),
        "la muerte vieja no corta el intento nuevo: {:?}",
        t.nuevo_pedido().estado()
    );
    // Un latido (arranque reportado) del intento viejo se ignora sin romper:
    // en `Encolado` el evento sí llega a la máquina.
    let q = corre(
        &ped(),
        &[
            S::Lanzar("I-1"),
            S::Arrancar("I-1"),
            S::Caer("I-1"),
            S::Reintentar("I-2"),
        ],
    );
    let t = relay_core::aplicar(&q, &ev(&q, &S::Arrancar("I-1")));
    assert!(t.is_ok(), "el latido viejo se ignora, no rompe: {t:?}");
    assert!(matches!(
        t.expect("ignorado").nuevo_pedido().estado(),
        Estado::Encolado
    ));
}

// DEV-VIDA-INTENTO 3: al tercer fallo no se relanza; una detencion no suma.
#[test]
fn tercer_fallo_corta_la_cadena_y_una_detencion_no_suma() {
    let p = corre(
        &ped(),
        &[
            S::Lanzar("I-1"),
            S::Arrancar("I-1"),
            S::Caer("I-1"),
            S::Reintentar("I-2"),
            S::Arrancar("I-2"),
            S::Caer("I-2"),
            S::Reintentar("I-3"),
            S::Arrancar("I-3"),
            S::Detener,
        ],
    );
    // Dos fallos y una detencion: la cadena sigue.
    let t = relay_core::aplicar(&p, &ev(&p, &S::Reintentar("I-4")))
        .expect("una detencion pedida no suma al cortacircuito");
    let p = corre(t.nuevo_pedido(), &[S::Arrancar("I-4"), S::Caer("I-4")]);
    // Tercer fallo: no hay relanzamiento.
    let r = relay_core::aplicar(&p, &ev(&p, &S::Reintentar("I-5")));
    assert!(r.is_err(), "el tercer fallo ya no se relanza: {r:?}");
}
