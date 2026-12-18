//! `register-pr`: one PR per request, inherited by every retry (RUST-62, I1).
//!
//! The RETRY-* seeds of family A replayed against the real decision core
//! with a scripted forge (`FalsoGitHub`): no network, no clock, no
//! background. Each test asserts the decided RESULT (tuple, decision or
//! message), so a wrong implementation fails by assertion, never by error.

use relay_core::testkit::github::FalsoGitHub;
use relay_git::{es_repositorio, identidad};
use relay_request::identidad::identidad_contradice;
use relay_request::register_pr::validacion::{
    head_de_pr, pr_heredada, require_report_transitions, validar_registro, Observada,
};
use relay_request::register_pr::{
    es_reintentable, exigir_unica, otras_ajenas, rama_de_recibos, Ajena, DecisionAjenas,
    Lanzamiento, PullLista, Recibo,
};
use std::collections::BTreeMap;

const TICKET: &str = "AVISO-SE-REPITE";
const PM: &str = "PM-urgencias";
const HEAD1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PR_VIEJA: u64 = 10;
const PR_NUEVA: u64 = 11;

fn rama(pid: &str) -> String {
    format!("dev/{pid}")
}
fn recibo(pid: &str, ticket: Option<&str>, estado: &str) -> Recibo {
    Recibo {
        id: pid.to_string(),
        ticket: ticket.map(str::to_string),
        rama: rama(pid),
        estado: Some(estado.to_string()),
        ..Recibo::default()
    }
}
fn por_id(pids: &[&str]) -> BTreeMap<String, String> {
    pids.iter()
        .map(|pid| (pid.to_string(), TICKET.to_string()))
        .collect()
}
fn lanzamiento(pid: &str) -> Lanzamiento {
    Lanzamiento {
        id: pid.to_string(),
        ticket: Some(TICKET.to_string()),
        rama: Some(rama(pid)),
    }
}
fn pulls(numero: u64, rama: &str, cabeza: &str) -> PullLista {
    PullLista {
        numero,
        rama: rama.to_string(),
        cabeza: cabeza.to_string(),
    }
}
fn observada(numero: u64, cabeza: &str) -> Observada {
    Observada {
        numero,
        repo: "owner/app".to_string(),
        rama: "dev/r1".to_string(),
        head: cabeza.to_string(),
    }
}

// RETRY-PR-UNICA C5+C2: el retry reusa la PR aunque el recibo no traiga
// `ticket`; una PR abierta cuenta igual para `rama_de_pr`.
#[test]
fn retry_reusa_la_pr_con_recibo_pelado_o_pr_abierta() {
    let r1 = format!("{TICKET}--{PM}--1");
    let mut d1 = recibo(&r1, None, "delivered");
    d1.pr = Some(PR_VIEJA);
    d1.pr_rama = Some(rama(&r1));
    let hallada = rama_de_recibos(&[d1], &por_id(&[&r1]), TICKET);
    assert_eq!(hallada, Some((rama(&r1), PR_VIEJA)));
    let mut d1b = recibo(&r1, Some(TICKET), "delivered");
    d1b.pr_abierta = Some(PR_VIEJA);
    d1b.pr_abierta_rama = Some(rama(&r1));
    let hallada = rama_de_recibos(&[d1b], &por_id(&[&r1]), TICKET);
    assert_eq!(hallada, Some((rama(&r1), PR_VIEJA)));
}

// PR-DEL-TICKET: una ronda devuelta por el PO (`superseded`) hereda la rama
// y el PR del ticket; lo retirado de verdad (discarded/dropped/closed) no.
#[test]
fn la_ronda_devuelta_hereda_la_rama_y_la_pr_del_ticket() {
    let viejo = format!("{TICKET}--{PM}--1");
    let mut d1 = recibo(&viejo, Some(TICKET), "superseded");
    d1.pr_abierta = Some(2073);
    d1.pr_abierta_rama = Some("dev/T--1".to_string());
    assert_eq!(
        rama_de_recibos(&[d1.clone()], &por_id(&[&viejo]), TICKET),
        Some(("dev/T--1".to_string(), 2073))
    );
    // Dos devueltos del ticket: gana el más nuevo (id mayor).
    let nuevo = format!("{TICKET}--{PM}--2");
    let mut d2 = recibo(&nuevo, Some(TICKET), "superseded");
    d2.pr_abierta = Some(2079);
    d2.pr_abierta_rama = Some("dev/T--2".to_string());
    assert_eq!(
        rama_de_recibos(&[d1.clone(), d2], &por_id(&[&viejo, &nuevo]), TICKET),
        Some(("dev/T--2".to_string(), 2079))
    );
    // Los retirados de verdad siguen sin contar.
    for estado in ["discarded", "dropped", "closed"] {
        let mut r = recibo(&viejo, Some(TICKET), estado);
        r.pr_abierta = Some(2073);
        r.pr_abierta_rama = Some("dev/T--1".to_string());
        assert_eq!(
            rama_de_recibos(&[r], &por_id(&[&viejo]), TICKET),
            None,
            "{estado}"
        );
    }
}

// RETRY-PR-UNICA C4/C5: la PR reencontrada no crea otra; el pedido la hereda.
#[test]
fn pr_reencontrada_no_crea_otra_y_el_pedido_la_hereda() {
    let r1 = format!("{TICKET}--{PM}--1");
    let ajenas = otras_ajenas(
        &[lanzamiento(&r1)],
        &[],
        &por_id(&[&r1]),
        &r1,
        TICKET,
        Some(&rama(&r1)),
        HEAD1,
        &[pulls(PR_VIEJA, &rama(&r1), HEAD1)],
        &[],
    );
    assert!(ajenas.is_empty(), "la propia PR nunca es ajena");
    assert!(pr_heredada(Some(PR_VIEJA), PR_VIEJA));
    assert!(!pr_heredada(None, PR_VIEJA));
    assert!(!pr_heredada(Some(PR_VIEJA), PR_NUEVA));
}

// RETRY-PR-UNICA C6: marks once the PR of the superseded attempt; the same one never.
#[test]
fn marca_una_vez_la_pr_superseded_y_la_misma_no() {
    let r1 = format!("{TICKET}--{PM}--1");
    let r2 = format!("{TICKET}--{PM}--2");
    let mut d1 = recibo(&r1, Some(TICKET), "superseded");
    d1.pr = Some(PR_VIEJA);
    d1.pr_rama = Some(rama(&r1));
    let ajenas = otras_ajenas(
        &[lanzamiento(&r1), lanzamiento(&r2)],
        &[d1],
        &por_id(&[&r1, &r2]),
        &r2,
        TICKET,
        None,
        HEAD2,
        &[pulls(PR_VIEJA, &rama(&r1), HEAD1)],
        &[],
    );
    assert_eq!(
        ajenas,
        vec![Ajena {
            numero: PR_VIEJA,
            rama: rama(&r1),
            pedido: Some(r1.clone()),
            estado: Some("superseded".to_string()),
        }]
    );
    assert_eq!(
        exigir_unica(&ajenas, TICKET, HEAD2, Some(PR_NUEVA)),
        Ok(vec![DecisionAjenas::Supersede {
            pr: PR_VIEJA,
            pedido: r1,
        }])
    );
    let misma = Ajena {
        numero: PR_VIEJA,
        rama: rama("r1"),
        pedido: Some("r1".to_string()),
        estado: Some("superseded".to_string()),
    };
    assert_eq!(
        exigir_unica(&[misma], TICKET, HEAD1, Some(PR_VIEJA)),
        Ok(vec![])
    );
}

// Pedido vivo, cabeza ajena o recibo ilegible: se rechaza sin crear otra.
fn ajena(pedido: Option<&str>, estado: Option<&str>) -> Ajena {
    Ajena {
        numero: 12,
        rama: "dev/otro".to_string(),
        pedido: pedido.map(str::to_string),
        estado: estado.map(str::to_string),
    }
}
#[test]
fn pedido_vivo_rechaza_sin_crear_otra() {
    let prs = [ajena(Some("otro"), Some("delivered"))];
    let Err(err) = exigir_unica(&prs, TICKET, HEAD1, None) else {
        panic!("pedido vivo se rechaza");
    };
    assert!(
        err.contains("que sigue vivo; descarta uno de los dos pedidos; no se abre otra PR"),
        "{err}"
    );
}

// Cabeza ajena sin pedido: se rechaza con el head.
#[test]
fn cabeza_ajena_sin_pedido_rechaza() {
    let prs = [ajena(None, None)];
    let Err(err) = exigir_unica(&prs, TICKET, HEAD1, None) else {
        panic!("cabeza ajena se rechaza");
    };
    assert!(
        err.contains(&format!("ya tiene la cabeza {HEAD1}")),
        "{err}"
    );
}

// Recibo ilegible: falla cerrado, no se cierra ni se abre otra.
#[test]
fn recibo_ilegible_falla_cerrado() {
    let prs = [ajena(Some("otro"), Some("_ILEGIBLE"))];
    let Err(err) = exigir_unica(&prs, TICKET, HEAD1, None) else {
        panic!("ilegible se rechaza");
    };
    assert!(
        err.contains("no se pudo leer el estado del pedido"),
        "{err}"
    );
}

// UNA-PR-POR-PEDIDO-RETRY y RELEVO: el registro solo acepta la PR conocida.
const S7: Option<u64> = Some(7);
const FF: Option<bool> = Some(false);
const TT: Option<bool> = Some(true);

#[allow(clippy::too_many_arguments)]
fn v(
    repo: Option<&str>,
    rama: Option<&str>,
    dado: Option<&str>,
    resuelto: Option<&str>,
    pr_dato: Option<u64>,
    vieja: Option<bool>,
    mismo: Option<bool>,
    contiene: Option<bool>,
) -> Result<Option<u64>, String> {
    vm(
        repo, rama, dado, resuelto, pr_dato, vieja, mismo, contiene, false,
    )
}

#[allow(clippy::too_many_arguments)]
fn vm(
    repo: Option<&str>,
    rama: Option<&str>,
    dado: Option<&str>,
    resuelto: Option<&str>,
    pr_dato: Option<u64>,
    vieja: Option<bool>,
    mismo: Option<bool>,
    contiene: Option<bool>,
    mergeada: bool,
) -> Result<Option<u64>, String> {
    validar_registro(
        "delivered",
        pr_dato,
        9,
        rama,
        dado,
        resuelto,
        false,
        repo,
        &observada(9, HEAD1),
        None,
        vieja,
        mismo,
        contiene,
        mergeada,
    )
}

// UNA-PR-POR-PEDIDO-RETRY: segunda PR con otro número se rechaza.
#[test]
fn segunda_pr_con_otro_numero_se_rechaza() {
    let Err(err) = v(None, None, None, None, S7, FF, FF, TT) else {
        panic!("segunda PR se rechaza");
    };
    assert_eq!(
        err,
        "cierra el PR #7 primero; ya existe un PR distinto registrado y no se sobrescribe"
    );
}

// RELEVO-PR-SIN-DESCARTE: el mismo head identifica al relevo y exime de cerrar.
#[test]
fn relevo_con_mismo_head_conserva_la_pr() {
    assert_eq!(v(None, None, None, None, S7, FF, TT, TT), Ok(Some(7)));
}

// PR vieja cerrada sin mergear: se reemplaza.
#[test]
fn vieja_cerrada_sin_mergear_se_reemplaza() {
    assert_eq!(v(None, None, None, None, S7, TT, FF, TT), Ok(Some(7)));
}

// CERRAR-MERGEADA-REBASADA: una PR ya mergeada integró su head juzgado
// como padre del merge; el head rebasado no debe contener la entrega.
#[test]
fn mergeada_con_head_rebasado_no_exige_linaje() {
    assert_eq!(
        vm(None, None, None, None, None, None, None, FF, true),
        Ok(None)
    );
}

// CERRAR-MERGEADA-REBASADA: una PR abierta sigue exigiendo linaje.
#[test]
fn abierta_sin_contener_la_entrega_se_rechaza() {
    let Err(err) = vm(None, None, None, None, None, None, None, FF, false) else {
        panic!("abierta sin contener se rechaza");
    };
    assert!(
        err.contains("el head del PR no contiene la entrega"),
        "{err}"
    );
}

// Otro repositorio registrado: no se sobrescribe.
#[test]
fn repositorio_distinto_no_se_sobrescribe() {
    let Err(err) = v(Some("otra/app"), None, None, None, None, None, None, TT) else {
        panic!("repo distinto se rechaza");
    };
    assert_eq!(
        err,
        "ya existe otro repositorio registrado; no se sobrescribe"
    );
}

// La rama indicada no corresponde al PR real.
#[test]
fn rama_distinta_se_rechaza() {
    let Err(err) = v(None, Some("dev/otra"), None, None, None, None, None, TT) else {
        panic!("rama distinta se rechaza");
    };
    assert_eq!(err, "la rama indicada no corresponde al PR real");
}

// El SHA revisado no corresponde al head real: motivo reintentable.
#[test]
fn sha_revisado_distinto_es_reintentable() {
    let motivo = "el SHA revisado no corresponde al head real del PR";
    let Err(err) = v(None, None, Some(HEAD2), Some(HEAD2), None, None, None, TT) else {
        panic!("sha distinto se rechaza");
    };
    assert_eq!(err, motivo);
    assert!(es_reintentable("registrar", motivo));
    assert!(es_reintentable("registrar", &format!("{motivo} (extra)")));
    assert!(!es_reintentable("otra", motivo));
    assert!(!es_reintentable("registrar", "otro motivo"));
}

// `head_de_pr`: un solo head se devuelve; dos fallan cerrado.
#[test]
fn head_de_pr_unico_doble_o_ausente() {
    assert_eq!(
        head_de_pr(10, &[Some(HEAD1.to_string())]),
        Ok(Some(HEAD1.to_string()))
    );
    assert_eq!(head_de_pr(10, &[None, None]), Ok(None));
    assert_eq!(head_de_pr(10, &[]), Ok(None));
    let Err(err) = head_de_pr(10, &[Some(HEAD1.to_string()), Some(HEAD2.to_string())]) else {
        panic!("dos heads se rechaza");
    };
    assert!(err.contains("registran heads distintos"), "{err}");
    let Err(err) = head_de_pr(10, &[None, Some(HEAD1.to_string())]) else {
        panic!("uno sin head se rechaza");
    };
    assert!(err.contains("registran heads distintos"), "{err}");
}

// La entrega corresponde al lanzamiento o se rechaza; un campo ausente del
// recibo (lanzamientos sin `session`, 2026-12-12) no es contradicción.
#[test]
fn entrega_distinta_se_rechaza() {
    let entrada = serde_json::json!({
        "id": "r1", "project": "/app", "branch": "dev/r1", "base": "0",
        "gestion": "/g", "directory": "/w", "session": "s",
    });
    let mut datos = entrada.clone();
    assert!(!identidad_contradice(&entrada, &datos));
    if let Some(campos) = datos.as_object_mut() {
        campos.remove("session");
    }
    assert!(datos.get("session").is_none());
    assert!(!identidad_contradice(&entrada, &datos));
    datos["branch"] = "dev/otra".into();
    assert!(identidad_contradice(&entrada, &datos));
    let mut otra_sesion = entrada.clone();
    otra_sesion["session"] = "t".into();
    assert!(identidad_contradice(&entrada, &otra_sesion));
    // `reubicar` on a pre-fix launch writes `session: null` (mcview
    // T-RUST-05A, 2026-12-12): null is damage, not a contradiction.
    let mut nula = entrada.clone();
    nula["session"] = serde_json::Value::Null;
    assert!(!identidad_contradice(&entrada, &nula));
    assert!(!identidad_contradice(&nula, &entrada));
}

// La identidad observada sale del doble de la forja, sin red.
#[test]
fn identidad_sale_del_doble_sin_red() {
    let crudo = format!(
        "{{\"number\":7,\"state\":\"open\",\"draft\":false,\"title\":\"T-1\",\
         \"html_url\":\"https://github.com/owner/app/pull/7\",\
         \"base\":{{\"ref\":\"main\",\"repo\":{{\"full_name\":\"owner/app\"}}}},\
         \"head\":{{\"ref\":\"dev/x\",\"sha\":\"{HEAD1}\",\"repo\":{{\"full_name\":\"owner/app\"}}}}}}"
    );
    let gh = FalsoGitHub::default()
        .con("repo visto", Ok("owner/app"))
        .con("repo view", Ok("owner/app"))
        .con("api repos/owner/app/pulls/7", Ok(&crudo));
    let Ok(id) = identidad(&gh, "/repo", 7, true) else {
        panic!("el doble entrega identidad");
    };
    assert_eq!((id.numero, id.rama.as_str()), (7, "dev/x"));
    assert_eq!(id.head.as_str(), HEAD1);
    assert!(es_repositorio("owner/app"));
    assert!(!es_repositorio("sin-barra"));
}

// MAQUINA-CONTRATO-C: `validacion` renders the machine check in Spanish.
#[test]
fn report_transitions_are_required_in_spanish() {
    let sin = "# T-1\n\n## Decisiones fuera del ticket\n\nNinguna.\n";
    let Err(err) = require_report_transitions(sin, None) else {
        panic!("sin sección se rechaza");
    };
    assert!(
        err.contains("no trae la sección `## Transiciones`"),
        "{err}"
    );

    let vacia = "# T-1\n\n## Transiciones\n\n- sin mapeos\n";
    let Err(err) = require_report_transitions(vacia, None) else {
        panic!("sección vacía se rechaza");
    };
    assert!(err.contains("no trae ningún mapeo"), "{err}");

    let desconocida = "# T-1\n\n## Transiciones\n\n- cambio -> Nope -> PrAbierta\n";
    let Err(err) = require_report_transitions(desconocida, None) else {
        panic!("transición desconocida se rechaza");
    };
    assert!(err.contains("no está en el catálogo"), "{err}");
    assert!(err.contains("Nope"), "{err}");

    let valida = "# T-1\n\n## Transiciones\n\n- registrar-pr -> EnRevision -> PrAbierta\n";
    assert_eq!(
        require_report_transitions(valida, None),
        Ok(vec![relay_core::maquina::NamedTransition {
            state: "EnRevision".to_string(),
            event: "PrAbierta".to_string(),
        }])
    );
}

#[test]
fn a_receipt_in_flight_with_null_branch_does_not_hide_the_pr() {
    let lista: Vec<Recibo> = serde_json::from_value(serde_json::json!([
        {"id": "T-1--PM-a--1", "ticket": "T-1", "rama": "dev/T-1", "estado": "delivered", "pr": 7},
        {"id": "T-1--PM-a--2", "ticket": "T-1", "rama": null, "estado": null, "pr": null}
    ]))
    .unwrap_or_default();
    assert_eq!(
        rama_de_recibos(&lista, &BTreeMap::new(), "T-1"),
        Some(("dev/T-1".to_string(), 7))
    );
}
