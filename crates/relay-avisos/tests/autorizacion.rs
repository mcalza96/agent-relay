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
fn destino_fail_closed_sin_autorizante_para_todos_los_tipos() {
    // Criterio 2 (FLUJO-BLOQUEO-SOLO-PM): si ningún buzón tiene
    // `autoriza:<tipo>`, nadie decide por defecto; el `None` lo rutea el
    // puente por `al-dueño`: el pedido no se pierde.
    for tipo in Tipo::todos() {
        assert_eq!(destino(tipo, &[], &[]), None, "{}", tipo.nombre());
    }
}

#[test]
fn el_buzon_del_po_nunca_decide() {
    // Candado FLUJO-BLOQUEO-SOLO-PM: la exclusión del buzón del PO vive en
    // la copia del [bloqueo] de dev, no en `roles_con_autoriza`; aquí la
    // lista la decide el llamador y el primer buzón restante sí decide, y una
    // respuesta desde un buzón fuera de la lista no autoriza nada.
    let sin_po = vec!["tecnica".to_string()];
    assert_eq!(destino(Tipo::Tope, &[], &sin_po), Some("tecnica"));
    let solicitud = "pedido [encargo] autorizacion tipo=tope ticket=AX-1 head=h PM=PM-x motivo=x";
    let solo_po_responde = vec![
        fila("PO", "M-1", "PM-x", solicitud),
        fila("PO", "M-2", "PO", "responde M-1"),
    ];
    assert_eq!(
        cita(
            &solo_po_responde,
            Tipo::Tope,
            Some("AX-1"),
            "responde M-1",
            &sin_po
        ),
        ("sin-respuesta".to_string(), "M-1".to_string())
    );
    let tecnica_responde = vec![
        fila("PO", "M-1", "PM-x", solicitud),
        fila("tecnica", "M-9", "tecnica", "ok M-1"),
    ];
    assert_eq!(
        cita(
            &tecnica_responde,
            Tipo::Tope,
            Some("AX-1"),
            "responde M-1",
            &sin_po
        ),
        ("ok".to_string(), "M-1".to_string())
    );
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
fn respuesta_que_cita_la_copia_cierra_el_original_m2924() {
    // M-2924: el [bloqueo] del dev a su PM y su copia BLOQUEO-AL-DECISOR al
    // decisor; el dueño responde citando la copia. Sin el fix el check dice
    // sin-respuesta (escala de más); con él, citar cualquiera cierra ambos.
    use relay_avisos::autorizacion::grupo_copia;
    let solicitud = "pedido [encargo] autorizacion tipo=tope ticket=AX-1 head=h PM=PM-x motivo=x";
    let copia = "[bloqueo] tope: ¿autorizas? (copia BLOQUEO-AL-DECISOR): \
                 tecnica · autoriza:tope (orig claude M-1)";
    let filas = vec![
        fila("claude", "M-1", "PM-x", solicitud),
        fila("tecnica", "M-2", "dev-X", copia),
    ];
    let autorizados = vec!["tecnica".to_string()];
    let pares: Vec<(&str, &str, &str)> = filas
        .iter()
        .map(|(b, i, _, t)| (b.as_str(), i.as_str(), t.as_str()))
        .collect();
    assert_eq!(
        grupo_copia(&pares, "claude", "M-1"),
        vec![
            ("claude".to_string(), "M-1".to_string()),
            ("tecnica".to_string(), "M-2".to_string()),
        ]
    );
    // La copia sola no responde: sin respuesta de un autorizado sigue pendiente.
    assert_eq!(
        cita(
            &filas,
            Tipo::Tope,
            Some("AX-1"),
            "responde M-1",
            &autorizados
        ),
        ("sin-respuesta".to_string(), "M-1".to_string())
    );
    // Citar la copia cierra el original.
    let con_respuesta = [
        filas.clone(),
        vec![fila("PM-x", "M-9", "tecnica", "ok M-2")],
    ]
    .concat();
    assert_eq!(
        cita(
            &con_respuesta,
            Tipo::Tope,
            Some("AX-1"),
            "responde M-1",
            &autorizados
        ),
        ("ok".to_string(), "M-1".to_string())
    );
    // Y viceversa a nivel de respuesta: citar el original también vale con
    // la copia presente (sin regresión del camino exacto).
    let responde_orig = [
        filas.clone(),
        vec![fila("PM-x", "M-9", "tecnica", "ok M-1")],
    ]
    .concat();
    assert_eq!(
        cita(
            &responde_orig,
            Tipo::Tope,
            Some("AX-1"),
            "responde M-1",
            &autorizados
        ),
        ("ok".to_string(), "M-1".to_string())
    );
    // Responder desde un buzón sin autoriza no cierra, ni citando el grupo.
    let intruso = [filas.clone(), vec![fila("PM-x", "M-9", "PM-y", "ok M-2")]].concat();
    assert_eq!(
        cita(
            &intruso,
            Tipo::Tope,
            Some("AX-1"),
            "responde M-1",
            &autorizados
        ),
        ("sin-respuesta".to_string(), "M-1".to_string())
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
