#![allow(clippy::expect_used)]
//! Generador de propiedades (`proptest-state-machine`): el modelo minimo
//! (`Fase`) pliega secuencias validas e invalidas sobre `aplicar` y
//! comprueba invariantes, rechazos sin movimiento y avisos de `TABLA`.

use proptest::prelude::*;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use relay_core::{
    aplicar, avisos_de, invariantes, Actor, ArbolId, Efecto, Estado, Evento, Fase, Instante,
    IntentoId, NumeroPr, Pedido, PedidoId, SesionId, Sha, Ticket,
};

/// Un paso del generador: un evento coherente o un sabotaje invalido.
#[derive(Clone, Debug)]
enum Paso {
    Lanzar,
    Arrancar,
    Entregar,
    Revisar,
    AbrirPr,
    Firmar,
    Encolar,
    Mergar,
    Cerrar,
    Detener,
    Caer,
    Devolver,
    Descartar,
    Reintentar,
    Basura(Sabotaje),
}

/// Sabotajes que siempre deben rechazarse, en cualquier fase.
#[derive(Clone, Debug)]
enum Sabotaje {
    PedidoAjeno,
    IntentoFantasma,
    HeadAjeno,
}

/// Oraculo fase a fase: a donde lleva cada paso valido, `None` si es invalido.
fn esperada(fase: Fase, paso: &Paso) -> Option<Fase> {
    if matches!(paso, Paso::Basura(_)) {
        return None;
    }
    let va = |hasta| Some(hasta);
    match (fase, paso) {
        (Fase::Alta, Paso::Lanzar) => va(Fase::Encolado),
        (Fase::Encolado, Paso::Arrancar) => va(Fase::Trabajando),
        (Fase::Entregado, Paso::Arrancar) => va(Fase::Trabajando),
        (Fase::Trabajando, Paso::Entregar) => va(Fase::Entregado),
        (Fase::Entregado, Paso::Entregar) => va(Fase::Entregado),
        (Fase::Caido, Paso::Entregar) => va(Fase::Entregado),
        (Fase::Entregado, Paso::Revisar) => va(Fase::EnRevision),
        (Fase::EnRevision, Paso::AbrirPr) => va(Fase::PrAbierta),
        (Fase::PrAbierta, Paso::AbrirPr) => va(Fase::PrAbierta),
        (Fase::Firmada, Paso::AbrirPr) => va(Fase::PrAbierta),
        // COLA-HEAD-NUEVO: registrar la PR con un head nuevo es la
        // salida de la cola (MAQUINA.md §3: `EnColaMerge` + `PrAbierta`
        // es `x`); tambien cubre el primer registro desde la cola
        // (Devuelto --reencolar--> EnColaMerge, sin firma previa).
        (Fase::EnColaMerge, Paso::AbrirPr) => va(Fase::PrAbierta),
        (Fase::PrAbierta, Paso::Firmar) => va(Fase::Firmada),
        (Fase::Firmada, Paso::Firmar) => va(Fase::Firmada),
        (Fase::Firmada, Paso::Encolar) => va(Fase::EnColaMerge),
        (Fase::EnColaMerge, Paso::Encolar) => va(Fase::EnColaMerge),
        (Fase::EnColaMerge, Paso::Mergar) => va(Fase::Mergeado),
        (Fase::Mergeado, Paso::Mergar) => va(Fase::Mergeado),
        // DEVUELVE-CANCELA-MERGE: reparación de un `Devuelto` cuyo head
        // igual llegó a main.
        (Fase::Devuelto, Paso::Mergar) => va(Fase::Mergeado),
        // MERGE-REENCOLAR-MISMO-HEAD: el PM o el PO reencolan el mismo head
        // tras un rojo ajeno a la PR (las condiciones las exige el motor).
        (Fase::Devuelto, Paso::Encolar) => va(Fase::EnColaMerge),
        // REUBICAR-TRAS-ROJO-MERGE: tras un rojo de merge el PM reubica y
        // registra un head nuevo en la misma PR (lo exige `reubicar`).
        (Fase::Devuelto, Paso::AbrirPr) => va(Fase::PrAbierta),
        (
            Fase::Entregado
            | Fase::EnRevision
            | Fase::PrAbierta
            | Fase::Firmada
            | Fase::EnColaMerge
            | Fase::Mergeado,
            Paso::Cerrar,
        ) => va(Fase::Cerrado),
        (Fase::Cerrado, Paso::Cerrar) => va(Fase::Cerrado),
        (Fase::Encolado | Fase::Trabajando | Fase::Entregado | Fase::EnRevision, Paso::Detener) => {
            va(Fase::Detenido)
        }
        (Fase::Encolado | Fase::Trabajando | Fase::Entregado, Paso::Caer) => va(Fase::Caido),
        (
            Fase::Entregado
            | Fase::EnRevision
            | Fase::PrAbierta
            | Fase::Firmada
            | Fase::EnColaMerge,
            Paso::Devolver,
        ) => va(Fase::Devuelto),
        (Fase::Detenido | Fase::Caido | Fase::Devuelto, Paso::Reintentar) => va(Fase::Encolado),
        (_, Paso::Descartar) => match fase {
            Fase::Cerrado | Fase::Descartado => None,
            _ => va(Fase::Descartado),
        },
        _ => None,
    }
}

/// IDs fijos validos para armar eventos coherentes.
struct Fijos {
    pedido: PedidoId,
    actor: Actor,
    en: Instante,
    base: Sha,
    base_b: Sha,
    head: Sha,
    head_b: Sha,
    arbol: ArbolId,
    ses: SesionId,
}

impl Fijos {
    fn nuevos() -> Self {
        Self {
            pedido: PedidoId::nuevo("P-PROP").expect("fijo valido"),
            actor: Actor::nuevo("pm").expect("fijo valido"),
            en: Instante::nuevo("2026-12-02T12:00:00Z").expect("fijo valido"),
            base: Sha::nuevo("ab12cd34").expect("fijo valido"),
            base_b: Sha::nuevo("cd34ef56").expect("fijo valido"),
            head: Sha::nuevo("aa11bb22").expect("fijo valido"),
            head_b: Sha::nuevo("cc33dd44").expect("fijo valido"),
            arbol: ArbolId::nuevo("beef0102").expect("fijo valido"),
            ses: SesionId::nuevo("ses_prop_1").expect("fijo valido"),
        }
    }

    fn intento(&self, n: usize) -> IntentoId {
        IntentoId::nuevo(format!("I-{n}")).expect("fijo valido")
    }
}

/// Arma el evento con los datos del propio pedido (coherente).
fn construir(sut: &Pedido, paso: &Paso, f: &Fijos) -> Evento {
    let primero_o = |sut: &Pedido| {
        sut.intentos()
            .first()
            .map_or(f.intento(9), |i| i.id().clone())
    };
    let fresco = || f.intento(sut.intentos().len() + 1);
    let pr_actual = sut.pr().unwrap_or(NumeroPr::nuevo(7).expect("fijo"));
    let head_actual = match sut.estado() {
        Estado::PrAbierta { head: Some(h), .. } | Estado::Firmada { head: Some(h) } => h.clone(),
        _ => f.head.clone(),
    };
    let pedido = f.pedido.clone();
    let actor = f.actor.clone();
    let en = f.en.clone();
    match paso {
        Paso::Lanzar => Evento::Lanzado {
            pedido,
            intento: fresco(),
            base: f.base.clone(),
            rama: sut.rama().to_string(),
            actor,
            en,
        },
        Paso::Arrancar => Evento::Arrancado {
            pedido,
            intento: primero_o(sut),
            sesion: sut
                .intentos()
                .first()
                .and_then(|i| i.sesion())
                .cloned()
                .unwrap_or_else(|| f.ses.clone()),
            actor,
            en,
        },
        Paso::Entregar => Evento::Entregado {
            pedido,
            intento: primero_o(sut),
            head: f.head.clone(),
            actor,
            en,
        },
        Paso::Revisar => Evento::ARevision {
            pedido,
            arbol: f.arbol.clone(),
            actor,
            en,
        },
        Paso::AbrirPr => Evento::PrAbierta {
            pedido,
            pr: pr_actual,
            head: f.head.clone(),
            actor,
            en,
        },
        Paso::Firmar => Evento::Firmada {
            pedido,
            head: head_actual,
            actor,
            en,
            harness: None,
            sesion: None,
            nota: None,
        },
        Paso::Encolar => Evento::EncoladaMerge { pedido, actor, en },
        Paso::Mergar => Evento::Mergeada {
            pedido,
            actor,
            en,
            nota: None,
        },
        Paso::Cerrar => Evento::Cerrado { pedido, actor, en },
        Paso::Detener => Evento::Detenido {
            pedido,
            motivo: "a pedido".to_string(),
            actor,
            en,
        },
        Paso::Caer => Evento::Caido {
            pedido,
            intento: primero_o(sut),
            motivo: "murio".to_string(),
            actor,
            en,
        },
        Paso::Devolver => Evento::Devuelto {
            pedido,
            motivo: "reubicar".to_string(),
            actor,
            en,
        },
        Paso::Descartar => Evento::Descartado {
            pedido,
            motivo: "fuera".to_string(),
            actor,
            en,
        },
        Paso::Reintentar => Evento::Reintentado {
            pedido,
            intento: fresco(),
            base: f.base_b.clone(),
            actor,
            en,
        },
        Paso::Basura(Sabotaje::PedidoAjeno) => Evento::Lanzado {
            pedido: PedidoId::nuevo("P-OTRO").expect("fijo valido"),
            intento: f.intento(1),
            base: f.base.clone(),
            rama: "dev/otro".to_string(),
            actor,
            en,
        },
        Paso::Basura(Sabotaje::IntentoFantasma) => Evento::Arrancado {
            pedido,
            intento: f.intento(999),
            sesion: f.ses.clone(),
            actor,
            en,
        },
        Paso::Basura(Sabotaje::HeadAjeno) => Evento::Firmada {
            pedido,
            head: f.head_b.clone(),
            actor,
            en,
            harness: None,
            sesion: None,
            nota: None,
        },
    }
}

/// Pasos validos desde una fase, segun el oraculo.
fn pasos_validos(fase: &Fase) -> Vec<Paso> {
    let todos = [
        Paso::Lanzar,
        Paso::Arrancar,
        Paso::Entregar,
        Paso::Revisar,
        Paso::AbrirPr,
        Paso::Firmar,
        Paso::Encolar,
        Paso::Mergar,
        Paso::Cerrar,
        Paso::Detener,
        Paso::Caer,
        Paso::Devolver,
        Paso::Descartar,
        Paso::Reintentar,
    ];
    todos
        .into_iter()
        .filter(|p: &Paso| esperada(*fase, p).is_some())
        .collect()
}

/// Cualquier paso, valido o no: ejercita tambien los rechazos.
fn any_paso() -> impl Strategy<Value = Paso> {
    prop_oneof![
        Just(Paso::Lanzar),
        Just(Paso::Arrancar),
        Just(Paso::Entregar),
        Just(Paso::Revisar),
        Just(Paso::AbrirPr),
        Just(Paso::Firmar),
        Just(Paso::Encolar),
        Just(Paso::Mergar),
        Just(Paso::Cerrar),
        Just(Paso::Detener),
        Just(Paso::Caer),
        Just(Paso::Devolver),
        Just(Paso::Descartar),
        Just(Paso::Reintentar),
        Just(Paso::Basura(Sabotaje::PedidoAjeno)),
        Just(Paso::Basura(Sabotaje::IntentoFantasma)),
        Just(Paso::Basura(Sabotaje::HeadAjeno)),
    ]
}

/// Modelo de referencia: solo la fase; el oraculo es la tabla §3.
struct Modelo;

impl ReferenceStateMachine for Modelo {
    type State = Fase;
    type Transition = Paso;

    fn init_state() -> BoxedStrategy<Self::State> {
        Just(Fase::Alta).boxed()
    }

    fn transitions(fase: &Self::State) -> BoxedStrategy<Self::Transition> {
        let validos = pasos_validos(fase);
        if validos.is_empty() {
            return any_paso().boxed(); // final: todo evento se rechaza
        }
        prop_oneof![
            4 => proptest::sample::select(validos),
            1 => any_paso(),
        ]
        .boxed()
    }

    fn apply(fase: Self::State, paso: &Self::Transition) -> Self::State {
        esperada(fase, paso).unwrap_or(fase)
    }
}

/// El sistema bajo prueba: el `Pedido` real movido por `aplicar`.
struct Tabla;

impl StateMachineTest for Tabla {
    type SystemUnderTest = Pedido;
    type Reference = Modelo;

    fn init_test(_fase: &Fase) -> Pedido {
        let id = PedidoId::nuevo("P-PROP").expect("fijo valido");
        let ticket = Ticket::nuevo("PROP").expect("fijo valido");
        Pedido::nuevo(id, ticket, "dev/prop".into())
    }

    fn apply(sut: Pedido, esperado: &Fase, paso: Paso) -> Pedido {
        let fijos = Fijos::nuevos();
        let evento = construir(&sut, &paso, &fijos);
        let fase_antes = sut.estado().fase();
        match aplicar(&sut, &evento) {
            Ok(t) => {
                assert!(
                    !matches!(paso, Paso::Basura(_)),
                    "el sabotaje nunca pasa: {paso:?}"
                );
                assert_eq!(
                    t.nuevo_pedido().estado().fase(),
                    *esperado,
                    "aplicar discrepa del oraculo en {paso:?}"
                );
                invariantes(t.nuevo_pedido()).expect("I1-I5 tras aplicar");
                let avisos: Vec<&Efecto> = t
                    .efectos()
                    .iter()
                    .filter(|e| matches!(e, Efecto::Avisar { .. }))
                    .collect();
                let esperados = avisos_de(fase_antes, *esperado, sut.id().as_str());
                assert_eq!(
                    avisos.len(),
                    esperados.len(),
                    "avisos de mas o de menos en {fase_antes:?}->{esperado:?}"
                );
                for (dado, pedido) in avisos.iter().zip(esperados.iter()) {
                    assert_eq!(*dado, pedido, "aviso distinto al de TABLA");
                }
                t.nuevo_pedido().clone()
            }
            Err(rechazo) => {
                let _ = rechazo;
                assert!(
                    esperada(fase_antes, &paso).is_none(),
                    "rechazo inesperado en {paso:?} desde {fase_antes:?}"
                );
                sut
            }
        }
    }

    fn check_invariants(sut: &Pedido, esperado: &Fase) {
        invariantes(sut).expect("I1-I5 en cada paso");
        assert_eq!(sut.estado().fase(), *esperado, "fase a la deriva");
    }
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { cases: 10_000, ..ProptestConfig::default() })]
    #[test]
    fn tabla_10k_secuenciales(sequential 1..12 => Tabla);
}

/// Romper I1 a mano lo caza `invariantes` (el generador fallaria el caso).
#[test]
#[should_panic(expected = "I1")]
fn romper_i1_a_mano_lo_detecta_invariantes() {
    let mut pedido = Pedido::nuevo(
        PedidoId::nuevo("P-ROTO").expect("fijo valido"),
        Ticket::nuevo("ROTO").expect("fijo valido"),
        "dev/roto".to_string(),
    );
    let id = IntentoId::nuevo("I-1").expect("fijo valido");
    let base = Sha::nuevo("ab12cd34").expect("fijo valido");
    pedido.agregar_intento(relay_core::Intento::nuevo(id.clone(), base, None));
    let base_b = Sha::nuevo("cd34ef56").expect("fijo valido");
    pedido.agregar_intento(relay_core::Intento::nuevo(id, base_b, None));
    invariantes(&pedido).expect("I1: ids de intento unicos");
}
