//! Authorization decision tables (RUST-31).
//!
//! Every assertion pins the expected result, never an exception: a refusal
//! must carry the recipe that fixes it, and a citation must resolve to its
//! exact state.
#![allow(clippy::expect_used)]

use relay_avisos::autorizacion::{cita, destino, parse_marca, validar, Tipo};

fn fila(buzon: &str, id: &str, remitente: &str, texto: &str) -> (String, String, String, String) {
    (
        buzon.to_string(),
        id.to_string(),
        remitente.to_string(),
        texto.to_string(),
    )
}

#[test]
fn three_types_are_authorized() {
    let tipos: Vec<Tipo> = ["sin-rojo", "candados-ok", "tope"]
        .iter()
        .map(|n| n.parse().expect("known type"))
        .collect();
    assert_eq!(tipos, Tipo::todos());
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

// Criterion 2 of FILES-SOLO-SOLAPE: `inbox send --pide files` is refused
// with the retired text (the `mailbox.pedir` gate delegates to `validar`).
#[test]
fn pide_files_is_retired() {
    for motivo in ["mueve esto", "mira\n/ruta/a.py"] {
        let err = validar("files", Some("AX-1"), Some(motivo)).expect_err("retired");
        assert!(
            err.receta().contains("--pide files no longer exists"),
            "{}",
            err.receta()
        );
        assert!(
            err.receta().contains("delivery is never blocked"),
            "{}",
            err.receta()
        );
    }
    let err = validar("files", Some(""), Some("/ruta/a.py")).expect_err("retired first");
    assert!(
        err.receta().contains("no longer exists"),
        "{}",
        err.receta()
    );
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
fn cita_responde_por_buzon_mas_id() {
    let solicitud = "pedido [encargo] autorizacion tipo=tope ticket=AX-1 head=h PM=PM-x motivo=x";
    let filas = vec![
        fila("PO", "M-1", "PM-x", solicitud),
        fila("tecnica", "M-9", "tecnica", "ok M-1"),
    ];
    let autorizados = vec!["tecnica".to_string()];
    assert_eq!(
        cita(
            &filas,
            Tipo::Tope,
            Some("AX-1"),
            "responde M-1",
            &autorizados
        ),
        ("ok".to_string(), "M-1".to_string())
    );
    // The request itself in another mailbox does not count as the answer.
    let solas = vec![fila("PO", "M-1", "PM-x", solicitud)];
    assert_eq!(
        cita(
            &solas,
            Tipo::Tope,
            Some("AX-1"),
            "responde M-1",
            &autorizados
        ),
        ("sin-respuesta".to_string(), "M-1".to_string())
    );
    assert_eq!(
        cita(
            &solas,
            Tipo::SinRojo,
            Some("AX-1"),
            "responde M-1",
            &autorizados
        )
        .0,
        "otro-tipo".to_string()
    );
    assert_eq!(
        cita(
            &solas,
            Tipo::Tope,
            Some("AX-2"),
            "responde M-1",
            &autorizados
        )
        .0,
        "otro-ticket".to_string()
    );
    assert_eq!(
        cita(&solas, Tipo::Tope, Some("AX-1"), "sin citas", &autorizados).0,
        "sin-cita".to_string()
    );
}

#[test]
fn fixed_mark_parses() {
    let marca =
        parse_marca("[encargo] autorizacion tipo=tope ticket=C-3 head=h PM=PM-ui motivo=mira")
            .expect("fixed mark");
    assert_eq!(
        (marca.tipo, marca.ticket.as_str(), marca.pm.as_str()),
        (Tipo::Tope, "C-3", "PM-ui")
    );
    assert_eq!(parse_marca("sin marca"), None);
    assert_eq!(
        parse_marca("autorizacion tipo=otro ticket=A head=h PM=P motivo=x"),
        None
    );
    assert_eq!(
        parse_marca("autorizacion tipo=files ticket=A head=h PM=P motivo=x"),
        None,
        "a retired files mark no longer parses"
    );
}
