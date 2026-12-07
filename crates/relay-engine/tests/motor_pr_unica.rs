//! PR-UNICA-POR-CABEZA in the motor's `asegurar` (RUST-65): at most one open PR per
//! ticket or head. The forge is `relay_core::testkit::FalsoGitHub`: no network, no git.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::avanzar::Falla;
use relay_engine::motor_real::{abrir_o_reusar, Objetivo};
use serde_json::{json, Value};

const TICKET: &str = "PR-UNICA";
const A: &str = "PR-UNICA--PM-test--001";
const B: &str = "PR-UNICA--PM-test--002";
const C: &str = "PR-UNICA--PM-test--003";
const D: &str = "OTRO--PM-test--004";
const HEAD_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const HEAD_D: &str = "dddddddddddddddddddddddddddddddddddddddd";
const PULLS: &str = "api repos/owner/app/pulls?state=open&base=main&per_page=100";

fn rama(pid: &str) -> String {
    format!("dev/{pid}")
}

fn pull(numero: u64, rama: &str, sha: &str) -> Value {
    json!({"number": numero, "state": "open", "draft": false, "title": TICKET,
           "html_url": format!("https://github.com/owner/app/pull/{numero}"),
           "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
           "head": {"ref": rama, "sha": sha, "repo": {"full_name": "owner/app"}}})
}

fn forja(pulls: &[Value]) -> FalsoGitHub {
    let pagina = json!([pulls]).to_string();
    let mut gh = FalsoGitHub {
        proxima: 631,
        ..FalsoGitHub::default()
    }
    .con("repo visto", Ok("owner/app"))
    .con("repo view", Ok("owner/app"));
    gh.respuestas.insert(PULLS.into(), Ok(pagina));
    gh
}

fn entradas(ids: &[(&str, &str)]) -> BTreeMap<String, Value> {
    ids.iter()
        .map(|(id, ticket)| {
            (
                id.to_string(),
                json!({"ticket": ticket, "branch": rama(id)}),
            )
        })
        .collect()
}

fn recibo(pid: &str, ticket: &str, estado: &str) -> (String, Value) {
    (
        pid.into(),
        json!({"id": pid, "ticket": ticket, "branch": rama(pid), "status": estado}),
    )
}

fn abrir(
    gh: &mut FalsoGitHub,
    recibos: &[(String, Value)],
    entradas: &BTreeMap<String, Value>,
) -> Result<(u64, String), Falla> {
    let pedidos = vec![(B.to_string(), TICKET.to_string(), HEAD_B.to_string())];
    let rama_b = rama(B);
    let o = Objetivo {
        proyecto: "/app",
        rama: &rama_b,
        nombre: B,
        sha: HEAD_B,
        pedidos: &pedidos,
        es_linea: false,
    };
    abrir_o_reusar(gh, &o, None, recibos, entradas)
}

fn error(r: Result<(u64, String), Falla>) -> String {
    match r {
        Err(Falla::Error(t)) => t,
        otro => panic!("se esperaba un rechazo: {otro:?}"),
    }
}

#[test]
fn relanzamiento_cierra_la_pr_del_superseded_y_abre_una() {
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A)]);
    let ent = entradas(&[(A, TICKET), (B, TICKET)]);
    let recibos = [
        recibo(A, TICKET, "superseded"),
        recibo(B, TICKET, "delivered"),
    ];
    assert_eq!(
        abrir(&mut gh, &recibos, &ent).unwrap(),
        (631, HEAD_B.into())
    );
    assert_eq!(gh.cerradas, vec![625]);
    assert_eq!(gh.creadas, vec![("main".into(), rama(B))]);
}

#[test]
fn misma_rama_se_reutiliza_sin_crear_ni_cerrar() {
    let mut gh = forja(&[pull(631, &rama(B), HEAD_B)]);
    let ent = entradas(&[(B, TICKET)]);
    assert_eq!(
        abrir(&mut gh, &[recibo(B, TICKET, "delivered")], &ent).unwrap(),
        (631, HEAD_B.into())
    );
    assert!(gh.creadas.is_empty() && gh.cerradas.is_empty());
}

#[test]
fn otro_pedido_vivo_o_lanzado_sin_recibo_rechaza_y_no_crea() {
    for recibos in [vec![recibo(A, TICKET, "delivered")], vec![]] {
        let mut gh = forja(&[pull(625, &rama(A), HEAD_A)]);
        let ent = entradas(&[(A, TICKET), (B, TICKET)]);
        let texto = error(abrir(&mut gh, &recibos, &ent));
        assert!(texto.contains("#625") && texto.contains(A), "{texto}");
        assert!(gh.creadas.is_empty() && gh.cerradas.is_empty());
    }
}

#[test]
fn fallo_al_cerrar_no_abre_la_nueva() {
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A)]).con("pr close 625", Err("gh: red caída"));
    let ent = entradas(&[(A, TICKET), (B, TICKET)]);
    let texto = error(abrir(&mut gh, &[recibo(A, TICKET, "superseded")], &ent));
    assert!(texto.contains("no se abre otra PR"), "{texto}");
    assert!(gh.creadas.is_empty());
}

#[test]
fn rechazo_con_dos_ajenas_no_cierra_ninguna() {
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A), pull(627, &rama(C), HEAD_A)]);
    let ent = entradas(&[(A, TICKET), (B, TICKET), (C, TICKET)]);
    let recibos = [
        recibo(A, TICKET, "superseded"),
        recibo(C, TICKET, "delivered"),
    ];
    let texto = error(abrir(&mut gh, &recibos, &ent));
    assert!(texto.contains("#627"), "{texto}");
    assert!(gh.cerradas.is_empty() && gh.creadas.is_empty());
}

#[test]
fn misma_cabeza_de_rama_desconocida_rechaza() {
    let mut gh = forja(&[pull(700, "feature/ajena", HEAD_B)]);
    let texto = error(abrir(&mut gh, &[], &entradas(&[(B, TICKET)])));
    assert!(texto.contains("ya tiene la cabeza"), "{texto}");
    assert!(gh.creadas.is_empty());
}

#[test]
fn otro_ticket_no_se_toca() {
    let mut gh = forja(&[pull(625, &rama(D), HEAD_D)]);
    let ent = entradas(&[(B, TICKET), (D, "OTRO")]);
    assert_eq!(
        abrir(&mut gh, &[recibo(D, "OTRO", "delivered")], &ent)
            .unwrap()
            .0,
        631
    );
    assert!(gh.cerradas.is_empty());
}

#[test]
fn linea_con_pr_registrada_no_consulta_la_forja() {
    // No pulls answer scripted: any listing would fail closed.
    let mut gh = FalsoGitHub::default();
    let pedidos = vec![(B.to_string(), TICKET.to_string(), HEAD_B.to_string())];
    let o = Objetivo {
        proyecto: "/app",
        rama: "pm/n",
        nombre: "n",
        sha: HEAD_B,
        pedidos: &pedidos,
        es_linea: true,
    };
    let r = abrir_o_reusar(
        &mut gh,
        &o,
        Some((17, HEAD_B.into())),
        &[],
        &BTreeMap::new(),
    );
    assert_eq!(r.unwrap(), (17, HEAD_B.into()));
    assert!(gh.creadas.is_empty() && gh.cerradas.is_empty());
}

#[test]
fn descartado_tambien_se_retira() {
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A)]);
    let ent = entradas(&[(A, TICKET), (B, TICKET)]);
    let recibos = [recibo(A, TICKET, "descartado")];
    assert_eq!(abrir(&mut gh, &recibos, &ent).unwrap().0, 631);
    assert_eq!(gh.cerradas, vec![625]);
}

#[test]
fn pr_propia_existente_tambien_retira_la_anterior() {
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A), pull(631, &rama(B), HEAD_B)]);
    let ent = entradas(&[(A, TICKET), (B, TICKET)]);
    let recibos = [recibo(A, TICKET, "superseded")];
    assert_eq!(
        abrir(&mut gh, &recibos, &ent).unwrap(),
        (631, HEAD_B.into())
    );
    assert_eq!(gh.cerradas, vec![625]);
    assert!(gh.creadas.is_empty());
}
