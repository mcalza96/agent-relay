//! Authorization decision tables (RUST-31).
//!
//! Every assertion pins the expected result, never an exception: a refusal
//! must carry the recipe that fixes it, and a citation must resolve to its
//! exact state.
#![allow(clippy::expect_used)]

use relay_avisos::autorizacion::{destino, validar, Tipo};

#[test]
fn three_types_are_authorized() {
    let tipos: Vec<Tipo> = ["sin-rojo", "candados-ok", "tope"]
        .iter()
        .map(|n| n.parse().expect("known type"))
        .collect();
    assert_eq!(tipos, [Tipo::SinRojo, Tipo::CandadosOk, Tipo::Tope]);
    assert!("otro".parse::<Tipo>().is_err());
    assert!("files".parse::<Tipo>().is_err());
}

#[test]
fn pide_validates_with_a_recipe() {
    let casos = [
        (
            "tope",
            "AX-1",
            "subir el tope de frontera.txt a 1700",
            "frontera.txt",
        ),
        ("tope", "AX-1", "", "el motivo"),
        ("nadie", "AX-1", "x", "desconocido"),
    ];
    for (tipo, ticket, motivo, receta) in casos {
        let err = validar(tipo, Some(ticket), Some(motivo)).expect_err("must refuse");
        assert!(
            err.receta().contains(receta),
            "tipo={tipo}: {}",
            err.receta()
        );
    }
    let (tipo, ticket, motivo) =
        validar("tope", Some("AX-1"), Some("muevo esto")).expect("valid request");
    assert_eq!((tipo, ticket.as_str()), (Tipo::Tope, "AX-1"));
    assert!(motivo.contains("muevo"));
}

// FILES-PURGA: `files` is no longer a type; `--pide files` falls into
// `tipo desconocido` like any other unknown value.
#[test]
fn pide_files_is_unknown() {
    for motivo in ["mueve esto", "mira\n/ruta/a.py"] {
        let err = validar("files", Some("AX-1"), Some(motivo)).expect_err("unknown");
        assert!(err.receta().contains("desconocido"), "{}", err.receta());
    }
}

#[test]
fn destino_fail_closed() {
    let con = vec!["tecnica".to_string()];
    assert_eq!(destino(Tipo::Tope, &[], &con), Some("tecnica"));
    assert_eq!(destino(Tipo::CandadosOk, &[], &con), None);
    assert_eq!(destino(Tipo::CandadosOk, &["a.rs"], &con), Some("tecnica"));
    assert_eq!(destino(Tipo::Tope, &[], &[]), None);
}

#[test]
fn destino_fail_closed_sin_autorizante_para_todos_los_tipos() {
    // Criterio 2 (FLUJO-BLOQUEO-SOLO-PM): si ningún buzón tiene
    // `autoriza:<tipo>`, nadie decide por defecto; el `None` lo rutea el
    // puente por `al-dueño`: el pedido no se pierde.
    for tipo in [Tipo::SinRojo, Tipo::CandadosOk, Tipo::Tope] {
        assert_eq!(destino(tipo, &[], &[]), None, "{}", tipo.nombre());
    }
}

#[test]
fn el_buzon_restante_decide() {
    // The caller decides the list; the first mailbox left in it decides.
    let sin_po = vec!["tecnica".to_string()];
    assert_eq!(destino(Tipo::Tope, &[], &sin_po), Some("tecnica"));
}
