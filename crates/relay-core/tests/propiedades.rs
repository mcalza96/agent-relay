#![allow(clippy::expect_used)]
//! Generador de propiedades (`proptest-state-machine`): el modelo minimo
//! (`Fase`) pliega secuencias validas e invalidas sobre `aplicar` y
//! comprueba invariantes, rechazos sin movimiento y avisos de `TABLA`.

use proptest::prelude::*;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use relay_core::{
    aplicar, avisos_de, Actor, ArbolId, Efecto, Estado, Evento, Fase, Instante, IntentoId,
    NumeroPr, Pedido, PedidoId, SesionId, Sha, Ticket,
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
/// `fallos` y `liquidado` acompañan a la fase: el intento vivo se liquida una
/// sola vez y el tercer fallo corta el relanzamiento (DEV-VIDA-INTENTO
/// puntos 3 y 5).
fn esperada(
    fase: Fase,
    fallos: usize,
    liquidado: bool,
    paso: &Paso,
) -> Option<(Fase, usize, bool)> {
    if matches!(paso, Paso::Basura(_)) {
        return None;
    }
    let va = |hasta| Some((hasta, fallos, liquidado));
    // El primer final del intento vivo manda; un reporte posterior no lo cambia.
    let liquida = |hasta| Some((hasta, fallos, true));
    match (fase, paso) {
        (Fase::Alta, Paso::Lanzar) => Some((Fase::Encolado, fallos, false)),
        (Fase::Encolado, Paso::Arrancar) => va(Fase::Trabajando),
        (Fase::Entregado, Paso::Arrancar) => va(Fase::Trabajando),
        (Fase::Trabajando, Paso::Entregar) => liquida(Fase::Entregado),
        (Fase::Entregado, Paso::Entregar) => liquida(Fase::Entregado),
        (Fase::Caido, Paso::Entregar) => liquida(Fase::Entregado),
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
        // FLUJO-UN-ACTO-UN-EVENTO: outside every signature zone the queue is
        // entered without a signature; it is its own act.
        (Fase::PrAbierta, Paso::Encolar) => va(Fase::EnColaMerge),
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
            liquida(Fase::Detenido)
        }
        (Fase::Encolado | Fase::Trabajando | Fase::Entregado, Paso::Caer) => {
            let fallos = if liquidado { fallos } else { fallos + 1 };
            Some((Fase::Caido, fallos, true))
        }
        (
            Fase::Entregado
            | Fase::EnRevision
            | Fase::PrAbierta
            | Fase::Firmada
            | Fase::EnColaMerge,
            Paso::Devolver,
        ) => {
            // Un devuelto tambien liquida el intento vivo como fallo cuando
            // aun estaba abierto.
            let fallos = if liquidado { fallos } else { fallos + 1 };
            Some((Fase::Devuelto, fallos, true))
        }
        (Fase::Detenido | Fase::Caido | Fase::Devuelto, Paso::Reintentar) if fallos >= 3 => None,
        (Fase::Detenido | Fase::Caido | Fase::Devuelto, Paso::Reintentar) => {
            Some((Fase::Encolado, fallos, false))
        }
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
    // The latest attempt is the live one: a report of an older, already
    // liquidated attempt is ignored by the machine (DEV-VIDA-INTENTO point 5),
    // so the generator reports on the latest.
    let ultimo_o = |sut: &Pedido| {
        sut.intentos()
            .last()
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
            intento: ultimo_o(sut),
            sesion: sut
                .intentos()
                .last()
                .and_then(|i| i.sesion())
                .cloned()
                .unwrap_or_else(|| f.ses.clone()),
            actor,
            en,
        },
        Paso::Entregar => Evento::Entregado {
            pedido,
            intento: ultimo_o(sut),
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
            intento: ultimo_o(sut),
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

/// Pasos validos desde una fase con `fallos` y el intento vivo liquidado o
/// no, segun el oraculo.
fn pasos_validos(fase: Fase, fallos: usize, liquidado: bool) -> Vec<Paso> {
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
        .filter(|p: &Paso| esperada(fase, fallos, liquidado, p).is_some())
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

/// Modelo de referencia: la fase y los fallos acumulados (el cortacircuito
/// del tercer fallo, DEV-VIDA-INTENTO punto 3); el oraculo es la tabla §3.
struct Modelo;

impl ReferenceStateMachine for Modelo {
    type State = (Fase, usize, bool);
    type Transition = Paso;

    fn init_state() -> BoxedStrategy<Self::State> {
        Just((Fase::Alta, 0, false)).boxed()
    }

    fn transitions(estado: &Self::State) -> BoxedStrategy<Self::Transition> {
        let validos = pasos_validos(estado.0, estado.1, estado.2);
        if validos.is_empty() {
            return any_paso().boxed(); // final: todo evento se rechaza
        }
        prop_oneof![
            4 => proptest::sample::select(validos),
            1 => any_paso(),
        ]
        .boxed()
    }

    fn apply(estado: Self::State, paso: &Self::Transition) -> Self::State {
        esperada(estado.0, estado.1, estado.2, paso).unwrap_or(estado)
    }
}

/// El sistema bajo prueba: el `Pedido` real movido por `aplicar`.
struct Tabla;

impl StateMachineTest for Tabla {
    type SystemUnderTest = Pedido;
    type Reference = Modelo;

    fn init_test(_estado: &(Fase, usize, bool)) -> Pedido {
        let id = PedidoId::nuevo("P-PROP").expect("fijo valido");
        let ticket = Ticket::nuevo("PROP").expect("fijo valido");
        Pedido::nuevo(id, ticket, "dev/prop".into())
    }

    fn apply(sut: Pedido, esperado: &(Fase, usize, bool), paso: Paso) -> Pedido {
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
                    esperado.0,
                    "aplicar discrepa del oraculo en {paso:?}"
                );
                let avisos: Vec<&Efecto> = t
                    .efectos()
                    .iter()
                    .filter(|e| matches!(e, Efecto::Avisar { .. }))
                    .collect();
                let esperados = avisos_de(fase_antes, esperado.0, sut.id().as_str());
                assert_eq!(
                    avisos.len(),
                    esperados.len(),
                    "avisos de mas o de menos en {fase_antes:?}->{:?}",
                    esperado.0
                );
                for (dado, pedido) in avisos.iter().zip(esperados.iter()) {
                    assert_eq!(*dado, pedido, "aviso distinto al de TABLA");
                }
                t.nuevo_pedido().clone()
            }
            Err(rechazo) => {
                let _ = rechazo;
                let liquidado = sut.intentos().last().and_then(|i| i.fin()).is_some();
                assert!(
                    esperada(fase_antes, sut.fallos(), liquidado, &paso).is_none(),
                    "rechazo inesperado en {paso:?} desde {fase_antes:?}"
                );
                sut
            }
        }
    }

    fn check_invariants(sut: &Pedido, esperado: &(Fase, usize, bool)) {
        assert_eq!(sut.estado().fase(), esperado.0, "fase a la deriva");
    }
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { cases: 10_000, ..ProptestConfig::default() })]
    #[test]
    fn tabla_10k_secuenciales(sequential 1..12 => Tabla);
}
