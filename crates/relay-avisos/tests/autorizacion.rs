//! Authorization decision tables (RUST-31).
//!
//! Every assertion pins the expected result, never an exception: a refusal
//! must carry the recipe that fixes it, and a citation must resolve to its
//! exact state.
#![allow(clippy::expect_used)]

use relay_avisos::autorizacion::{
    cita, destino, destino_funcion_borrada, destino_verificado, parse_marca, validar, Tipo,
};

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

// APPROVALS-TO-PM change 1: every named replacement must exist at the PR
// head; all present routes to the authorized mailbox, a missing one routes
// to the owner (like a removed assert with no replacement).
#[test]
fn verified_replacements_exist_or_route_to_owner() {
    let con = vec!["tecnica".to_string()];
    let all_exist = |_: &str| true;
    let none_exist = |_: &str| false;
    assert_eq!(
        destino_verificado(&["t.rs::renamed"], &all_exist, &con),
        Some("tecnica")
    );
    assert_eq!(
        destino_verificado(&["t.rs::renamed"], &none_exist, &con),
        None
    );
    assert_eq!(
        destino_verificado(
            &["t.rs::kept", "t.rs::gone"],
            &|r| r.ends_with("kept"),
            &con
        ),
        None
    );
    // No replacement at all keeps the old rule: it goes to the owner.
    assert_eq!(destino_verificado(&[], &all_exist, &con), None);
}

// APPROVALS-TO-PM change 2 (D-340): a removed assert testing a deleted
// function routes to the owner every time; with the owner's away window
// open it routes to tecnica only when no deleted function has callers left
// in the head, and each grant is listed for the away report.
#[test]
fn deleted_functions_route_to_owner_except_granted_away() {
    let con = vec!["tecnica".to_string()];
    let no_callers = |_: &str| false;
    // Without the away window it always goes to the owner.
    let ruta = destino_funcion_borrada(&["m.rs::old"], false, &no_callers, &con);
    assert_eq!(ruta.destino, None);
    assert!(ruta.otorgadas.is_empty());
    // With the window open but a caller left in the head it is refused.
    let ruta = destino_funcion_borrada(&["m.rs::old"], true, &|f| f == "m.rs::old", &con);
    assert_eq!(ruta.destino, None);
    assert!(ruta.otorgadas.is_empty());
    // With the window open and no callers it grants to tecnica, listed.
    let ruta = destino_funcion_borrada(&["m.rs::old", "n.rs::gone"], true, &no_callers, &con);
    assert_eq!(ruta.destino, Some("tecnica"));
    assert_eq!(ruta.otorgadas, vec!["m.rs::old", "n.rs::gone"]);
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
