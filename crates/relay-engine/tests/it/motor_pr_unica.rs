//! PR-UNICA-POR-CABEZA in the motor's `asegurar` (RUST-65): at most one open PR per
//! ticket or head. The forge is `relay_core::testkit::FakeGitHub`: no network, no git.
//!
//! FUENTE-UNICA-S6 (M-4733, option A, record-then-execute): opening never
//! closes. The superseded attempt is marked (`superseded_by` on its
//! receipt) and the single closer (`Registrar::cerrar_superseded`, by world
//! transition) closes its PR later. A dead forge on this path is
//! impossible: there is no forge call to fail.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use relay_core::testkit::github::FakeGitHub;
use relay_engine::avanzar::Falla;
use relay_engine_motor::motor_real::{abrir_o_reusar, Objetivo};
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

fn forja(pulls: &[Value]) -> FakeGitHub {
    let pagina = json!([pulls]).to_string();
    let mut gh = FakeGitHub {
        next: 631,
        ..FakeGitHub::default()
    }
    .with("repo visto", Ok("owner/app"))
    .with("repo view", Ok("owner/app"));
    gh.responses.insert(PULLS.into(), Ok(pagina));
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

/// A throwaway inbox with the given receipts staged as native rows, so the
/// mark has a document to land on.
struct Caja {
    _d: tempfile::TempDir,
    root: PathBuf,
}

fn caja(entradas: &[(&str, &str, &str)]) -> Caja {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let root = base.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    for &(id, ticket, estado) in entradas {
        let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
        let ruta = root.join(".lanzar").join(format!("{id}.delivery"));
        let datos = json!({
            "id": id, "status": estado, "ticket": ticket,
            "branch": rama(id),
            "_sufijo": ".delivery", "_ruta": ruta.to_string_lossy(),
        });
        let mut base_db = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
        relay_log::importar_recibo(
            &mut base_db,
            &root,
            &pid,
            &datos,
            "2026-12-10T00:00:00Z",
            "dev-test",
            &format!("pr-unica/{id}#1"),
        )
        .unwrap();
    }
    Caja { _d: d, root }
}

fn marca(root: &Path, id: &str) -> Value {
    relay_log::receipt_at(root, id).unwrap()
}

fn abrir(
    root: &Path,
    gh: &mut FakeGitHub,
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
    };
    abrir_o_reusar(gh, root, &o, recibos, entradas)
}

fn error(r: Result<(u64, String), Falla>) -> String {
    match r {
        Err(Falla::Error(t)) => t,
        // A live rival's PR waits on that PR instead of rejecting to the PM
        // (#2256): the wait's motivo is the refusal text the asserts read.
        Err(Falla::Espera { motivo, .. }) => motivo,
        otro => panic!("se esperaba un rechazo: {otro:?}"),
    }
}

#[test]
fn relanzamiento_marca_al_superseded_y_abre_sin_cerrar() {
    // M-4733 option A: the old PR stays open here; the attempt is marked and
    // the single closer retires 625 later, by world transition.
    let c = caja(&[(A, TICKET, "superseded"), (B, TICKET, "delivered")]);
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A)]);
    let ent = entradas(&[(A, TICKET), (B, TICKET)]);
    let recibos = [
        recibo(A, TICKET, "superseded"),
        recibo(B, TICKET, "delivered"),
    ];
    assert_eq!(
        abrir(&c.root, &mut gh, &recibos, &ent).unwrap(),
        (631, HEAD_B.into())
    );
    assert!(gh.closed.is_empty());
    assert_eq!(gh.created, vec![("main".into(), rama(B))]);
    let d = marca(&c.root, A);
    assert_eq!(d["superseded_by"], json!(B));
}

/// PR-DEL-TICKET: a round returned by the PO (`superseded`, as
/// `revisar … devuelve` leaves it) keeps the ticket's branch and PR: the
/// retry inherits both and the motor opens nothing. The forge has no
/// `pr create` answer, so a wrong creation would surface as a new number.
#[test]
fn a_returned_round_keeps_the_ticket_branch_and_pr() {
    use relay_engine_base::lanzador::rama_pr::reusar;

    let d = tempfile::tempdir().unwrap();
    let root = relay_core::fs::canonical(d.path()).unwrap().join("inbox");
    let q = root.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let viejo = A;
    let devuelto = json!({"id": viejo, "ticket": TICKET, "status": "superseded",
                          "branch": rama(viejo), "pr_abierta": 2073,
                          "pr_abierta_rama": rama(viejo)});
    std::fs::write(q.join(format!("{viejo}.delivery")), devuelto.to_string()).unwrap();
    std::fs::write(
        q.join("log"),
        json!({"id": viejo, "ticket": TICKET, "branch": rama(viejo)}).to_string() + "\n",
    )
    .unwrap();

    let retry = json!({"id": B, "ticket": TICKET, "retry": true});
    let heredado = reusar(&root, &retry).unwrap();
    assert_eq!(heredado["branch"], json!(rama(viejo)));
    assert_eq!(heredado["pr_retry"], json!(2073));

    let mut gh = forja(&[pull(2073, &rama(viejo), HEAD_A)]);
    let ent = entradas(&[(viejo, TICKET)]);
    let recibos = [(viejo.to_string(), devuelto)];
    let rama_vieja = rama(viejo);
    let pedidos = vec![(viejo.to_string(), TICKET.to_string(), String::new())];
    let o = Objetivo {
        proyecto: "/app",
        rama: &rama_vieja,
        nombre: viejo,
        sha: HEAD_A,
        pedidos: &pedidos,
    };
    let (pr, sha) = abrir_o_reusar(&mut gh, &root, &o, &recibos, &ent).unwrap();
    assert_eq!((pr, sha.as_str()), (2073, HEAD_A));
    assert!(gh.created.is_empty(), "{:?}", gh.created);
}

#[test]
fn misma_rama_se_reutiliza_sin_crear_ni_cerrar() {
    let c = caja(&[(B, TICKET, "delivered")]);
    let mut gh = forja(&[pull(631, &rama(B), HEAD_B)]);
    let ent = entradas(&[(B, TICKET)]);
    assert_eq!(
        abrir(&c.root, &mut gh, &[recibo(B, TICKET, "delivered")], &ent).unwrap(),
        (631, HEAD_B.into())
    );
    assert!(gh.created.is_empty() && gh.closed.is_empty());
}

/// REGISTRAR-SHA-EMPUJADO: the listing is read before the forge refreshes
/// it, so right after the push it can still serve the old head. Reusing the
/// PR registers the pushed sha (`o.sha`), never the listing's.
#[test]
fn reusing_a_pr_registers_the_pushed_sha_not_the_stale_listing_head() {
    let c = caja(&[(B, TICKET, "delivered")]);
    let mut gh = forja(&[pull(631, &rama(B), HEAD_A)]);
    let ent = entradas(&[(B, TICKET)]);
    assert_eq!(
        abrir(&c.root, &mut gh, &[recibo(B, TICKET, "delivered")], &ent).unwrap(),
        (631, HEAD_B.into())
    );
    assert!(gh.created.is_empty(), "{:?}", gh.created);
}

#[test]
fn otro_pedido_vivo_o_lanzado_sin_recibo_rechaza_y_no_crea() {
    for (ids, recibos) in [
        (
            vec![(A, TICKET, "delivered")],
            vec![recibo(A, TICKET, "delivered")],
        ),
        (vec![], vec![]),
    ] {
        let c = caja(&ids);
        let mut gh = forja(&[pull(625, &rama(A), HEAD_A)]);
        let ent = entradas(&[(A, TICKET), (B, TICKET)]);
        let texto = error(abrir(&c.root, &mut gh, &recibos, &ent));
        assert!(texto.contains("#625") && texto.contains(A), "{texto}");
        assert!(gh.created.is_empty() && gh.closed.is_empty());
    }
}

#[test]
fn forja_caida_no_bloquea_la_apertura() {
    // M-4733 option A rationale: opening marks, it never closes, so a dead
    // forge cannot stop the new PR. The scripted close failure below is
    // never even attempted.
    let c = caja(&[(A, TICKET, "superseded")]);
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A)]).with("pr close 625", Err("gh: red caída"));
    let ent = entradas(&[(A, TICKET), (B, TICKET)]);
    assert_eq!(
        abrir(&c.root, &mut gh, &[recibo(A, TICKET, "superseded")], &ent).unwrap(),
        (631, HEAD_B.into())
    );
    assert!(gh.closed.is_empty());
    assert_eq!(marca(&c.root, A)["superseded_by"], json!(B));
}

#[test]
fn rechazo_con_dos_ajenas_no_marca_ninguna() {
    let c = caja(&[(A, TICKET, "superseded"), (C, TICKET, "delivered")]);
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A), pull(627, &rama(C), HEAD_A)]);
    let ent = entradas(&[(A, TICKET), (B, TICKET), (C, TICKET)]);
    let recibos = [
        recibo(A, TICKET, "superseded"),
        recibo(C, TICKET, "delivered"),
    ];
    let texto = error(abrir(&c.root, &mut gh, &recibos, &ent));
    assert!(texto.contains("#627"), "{texto}");
    assert!(gh.closed.is_empty() && gh.created.is_empty());
    assert!(marca(&c.root, A).get("superseded_by").is_none());
}

#[test]
fn misma_cabeza_de_rama_desconocida_rechaza() {
    let c = caja(&[]);
    let mut gh = forja(&[pull(700, "feature/ajena", HEAD_B)]);
    let texto = error(abrir(&c.root, &mut gh, &[], &entradas(&[(B, TICKET)])));
    assert!(texto.contains("ya tiene la cabeza"), "{texto}");
    assert!(gh.created.is_empty());
}

#[test]
fn otro_ticket_no_se_toca() {
    let c = caja(&[(D, "OTRO", "delivered")]);
    let mut gh = forja(&[pull(625, &rama(D), HEAD_D)]);
    let ent = entradas(&[(B, TICKET), (D, "OTRO")]);
    assert_eq!(
        abrir(&c.root, &mut gh, &[recibo(D, "OTRO", "delivered")], &ent)
            .unwrap()
            .0,
        631
    );
    assert!(gh.closed.is_empty());
}

#[test]
fn descartado_solo_gana_el_puntero_y_abre() {
    // M-4733 option A: an already-discarded attempt cannot move again, but
    // its open PR must still retire — so it gains the pointer alone, and
    // the single closer finds it by `superseded_by`.
    let c = caja(&[(A, TICKET, "descartado")]);
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A)]);
    let ent = entradas(&[(A, TICKET), (B, TICKET)]);
    let recibos = [recibo(A, TICKET, "descartado")];
    assert_eq!(abrir(&c.root, &mut gh, &recibos, &ent).unwrap().0, 631);
    assert!(gh.closed.is_empty());
    let d = marca(&c.root, A);
    assert_eq!(d["status"], json!("descartado"));
    assert_eq!(d["superseded_by"], json!(B));
}

#[test]
fn pr_propia_existente_reutiliza_y_marca_la_anterior() {
    let c = caja(&[(A, TICKET, "superseded")]);
    let mut gh = forja(&[pull(625, &rama(A), HEAD_A), pull(631, &rama(B), HEAD_B)]);
    let ent = entradas(&[(A, TICKET), (B, TICKET)]);
    let recibos = [recibo(A, TICKET, "superseded")];
    assert_eq!(
        abrir(&c.root, &mut gh, &recibos, &ent).unwrap(),
        (631, HEAD_B.into())
    );
    assert!(gh.closed.is_empty());
    assert!(gh.created.is_empty());
    assert_eq!(marca(&c.root, A)["superseded_by"], json!(B));
}
