//! REWORK-HEREDA-PR: a rework inherits the PR registration of the request
//! it relaunched (same ticket, `--retry`), which is then superseded;
//! unrelated requests still collide with the classic message.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::testkit::EntornoFalso;
use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::git::run as git;
use relay_core::testkit::repo::{Builder, Repo};
use relay_engine_base::lanzamiento::ubicacion;
use relay_engine_motor::motor_real::empujar_rama;
use relay_engine_motor::registro_completar::{completar, Completar};
use relay_git::arbol::GitCli;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

struct Caso {
    _repo: Repo,
    root: PathBuf,
    project: PathBuf,
    base: String,
    /// Commits after the base, one per request head.
    cabezas: Vec<String>,
}

fn caso(cabezas: usize) -> Caso {
    let repo = Repo::with(
        Builder::new()
            .file(".gitignore", "inbox/\n")
            .file("a.txt", "uno\n"),
    )
    .unwrap();
    let base = repo.head().to_string();
    let project = repo.app().to_path_buf();
    let root = project.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let mut cabezas_v = Vec::new();
    for i in 0..cabezas {
        std::fs::write(project.join(format!("b{i}.txt")), "dos\n").unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "-qm", &format!("c{i}")]);
        cabezas_v.push(git(&project, &["rev-parse", "HEAD"]));
    }
    Caso {
        _repo: repo,
        root,
        project,
        base,
        cabezas: cabezas_v,
    }
}

/// Appends one launch record for `id` (log order = launch order).
fn lanzar(c: &Caso, id: &str, ticket: &str, retry: bool) {
    let (dir, rama) = ubicacion(&c.project, id);
    let entrada = json!({"id": id, "project": c.project, "branch": rama, "base": c.base,
                          "directory": dir, "pm": "PM-x", "ticket": ticket, "retry": retry});
    let ruta = c.root.join(".lanzar/log");
    let previo = std::fs::read_to_string(&ruta).unwrap_or_default();
    std::fs::write(&ruta, format!("{previo}{entrada}\n")).unwrap();
}

/// Writes the delivered receipt of `id` at `head` (PR `pr` when given).
fn recibo(c: &Caso, id: &str, head: &str, pr: Option<u64>) -> Value {
    let (dir, rama) = ubicacion(&c.project, id);
    let mut data = json!({"id": id, "project": c.project, "branch": rama, "base": c.base,
                          "directory": dir, "status": "delivered", "commit": head});
    if let Some(pr) = pr {
        data["pr"] = json!(pr);
        data["pr_head"] = json!(head);
    }
    std::fs::write(
        c.root.join(format!(".lanzar/{id}.delivery")),
        data.to_string(),
    )
    .unwrap();
    data
}

fn registrar(c: &Caso, id: &str, data: &Value, head: &str) -> Result<Value, String> {
    let obs: Map<String, Value> = json!({"pr": 7, "pr_head": head, "pr_repo": "o/r",
                                          "pr_branch": format!("dev/{id}")})
    .as_object()
    .cloned()
    .unwrap();
    let f = FakeGitHub::default();
    completar(&Completar {
        root: &c.root,
        request_id: id,
        pr: 7,
        observado: &obs,
        data,
        reciente_head: head,
        base: Some("b4se"),
        cupo: json!({"estado": "ok"}),
        excepcion: None,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &entorno(),
    })
}

fn leer(c: &Caso, id: &str) -> Value {
    relay_log::receipt_at(&c.root, id).unwrap()
}

const A: &str = "T-1--PM-x--20261201000000-1";
const B: &str = "T-1--PM-x--20261201000001-2";
const C: &str = "T-1--PM-x--20261201000002-3";

#[test]
fn el_rework_hereda_el_registro_y_supersede_al_predecesor() {
    let c = caso(2);
    lanzar(&c, A, "T-1", false);
    lanzar(&c, B, "T-1", true);
    recibo(&c, A, &c.cabezas[0], Some(7));
    let data_b = recibo(&c, B, &c.cabezas[1], None);
    let r = registrar(&c, B, &data_b, &c.cabezas[1]).unwrap();
    assert_eq!(r["pr"], json!(7));
    assert_eq!(r["pr_head"], json!(c.cabezas[1]));
    let a = leer(&c, A);
    assert_eq!(a["status"], json!("superseded"), "{a}");
    assert_eq!(a["superseded_by"], json!(B), "{a}");
}

#[test]
fn la_cadena_de_relanzamientos_hereda_hasta_el_ultimo() {
    let c = caso(3);
    lanzar(&c, A, "T-1", false);
    lanzar(&c, B, "T-1", true);
    lanzar(&c, C, "T-1", true);
    recibo(&c, A, &c.cabezas[0], Some(7));
    recibo(&c, B, &c.cabezas[1], None);
    let data_c = recibo(&c, C, &c.cabezas[2], None);
    let r = registrar(&c, C, &data_c, &c.cabezas[2]).unwrap();
    assert_eq!(r["pr"], json!(7));
    assert_eq!(r["pr_head"], json!(c.cabezas[2]));
    let a = leer(&c, A);
    assert_eq!(a["status"], json!("superseded"), "{a}");
    assert_eq!(a["superseded_by"], json!(C), "{a}");
}

/// Divergent-heads world for point 3: `viejo` is the PR head A registered,
/// `nuevo` is B's rebased delivered head (neither is an ancestor of the
/// other), and `tercero` is a head the remote could have moved to instead.
/// The local branch A registered (`rama`) points at `nuevo`.
fn caso_remoto() -> (Caso, String, String, String, String) {
    let c = caso(0);
    let (_, rama) = ubicacion(&c.project, A);
    let divergente = |rama_tmp: &str, archivo: &str| {
        git(&c.project, &["checkout", "-qb", rama_tmp, &c.base]);
        std::fs::write(c.project.join(archivo), "x\n").unwrap();
        git(&c.project, &["add", "."]);
        git(&c.project, &["commit", "-qm", rama_tmp]);
        git(&c.project, &["rev-parse", "HEAD"])
    };
    let viejo = divergente("tmp-viejo", "viejo.txt");
    let nuevo = divergente("tmp-nuevo", "nuevo.txt");
    let tercero = divergente("tmp-tercero", "tercero.txt");
    git(&c.project, &["checkout", "-q", "main"]);
    git(
        &c.project,
        &["update-ref", &format!("refs/heads/{rama}"), &nuevo],
    );
    lanzar(&c, A, "T-1", false);
    lanzar(&c, B, "T-1", true);
    (c, rama, viejo, nuevo, tercero)
}

/// Receipts snapshot of the remote world: A registered PR 7 at `viejo`,
/// B delivered `nuevo` not yet registered.
fn recibos_remotos(c: &Caso, viejo: &str, nuevo: &str) -> Vec<(String, Value)> {
    vec![
        (A.to_string(), recibo(c, A, viejo, Some(7))),
        (B.to_string(), recibo(c, B, nuevo, None)),
    ]
}

fn sembrar_remoto(c: &Caso, rama: &str, sha: &str) {
    git(
        &c.project,
        &["push", "-qf", "origin", &format!("{sha}:refs/heads/{rama}")],
    );
}

fn head_remoto(c: &Caso, rama: &str) -> String {
    git(
        &c.project,
        &["ls-remote", "origin", &format!("refs/heads/{rama}")],
    )
    .split_whitespace()
    .next()
    .unwrap_or_default()
    .to_string()
}

#[test]
fn el_rework_hereda_empuja_con_lease_al_head_entregado() {
    let (c, rama, viejo, nuevo, _tercero) = caso_remoto();
    let recibos = recibos_remotos(&c, &viejo, &nuevo);
    sembrar_remoto(&c, &rama, &viejo);
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        B,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), nuevo);
}

#[test]
fn el_lease_rechaza_si_la_rama_remota_se_movio_del_head_registrado() {
    let (c, rama, viejo, nuevo, tercero) = caso_remoto();
    let recibos = recibos_remotos(&c, &viejo, &nuevo);
    sembrar_remoto(&c, &rama, &tercero);
    let e = empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        B,
        &recibos,
    )
    .unwrap_err();
    assert_eq!(head_remoto(&c, &rama), tercero, "{e:?}");
}

#[test]
fn sin_vinculo_de_relanzamiento_sigue_rechazado() {
    let c = caso(2);
    lanzar(&c, A, "T-1", false);
    lanzar(&c, B, "OTRO-1", false);
    recibo(&c, A, &c.cabezas[0], Some(7));
    let data_b = recibo(&c, B, &c.cabezas[1], None);
    let e = registrar(&c, B, &data_b, &c.cabezas[1]).unwrap_err();
    assert!(
        e.contains(&format!(
            "PR #7 ya lo registra el pedido {A}; descarta uno de los dos o junta los pedidos \
             en una línea"
        )),
        "{e}"
    );
    assert_eq!(leer(&c, A)["status"], json!("delivered"));
    assert!(leer(&c, B).get("pr").is_none());
}

/// A relaunch that pushes a branch of its own (not the inherited PR's) has
/// nothing to lease: the fresh branch never held the PR head, so the push
/// is plain and succeeds (mcview T-RUST-19J, 2026-12-15: the lease named the
/// new branch with the old PR head and every push was rejected).
#[test]
fn el_relanzamiento_en_rama_propia_empuja_sin_lease() {
    let (c, rama, viejo, nuevo, _tercero) = caso_remoto();
    let recibos = recibos_remotos(&c, &viejo, &nuevo);
    sembrar_remoto(&c, &rama, &viejo);
    let (_, propia) = ubicacion(&c.project, B);
    git(
        &c.project,
        &["update-ref", &format!("refs/heads/{propia}"), &nuevo],
    );
    empujar_rama(
        c.project.to_str().unwrap(),
        &propia,
        &nuevo,
        &c.root,
        B,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &propia), nuevo);
    assert_eq!(head_remoto(&c, &rama), viejo, "the PR branch is untouched");
}

/// CIERRE-PR-MERGEADA: pushing a rework to the registered PR branch moves
/// the receipt head to the pushed sha, so the later merge finds the head
/// it merged instead of the stale one the delivery left behind. The
/// delivery commit itself stays as delivered.
#[test]
fn rework_push_moves_the_receipt_head() {
    let c = caso(0);
    let (_, rama) = ubicacion(&c.project, A);
    lanzar(&c, A, "T-1", false);
    git(&c.project, &["checkout", "-qb", &rama]);
    std::fs::write(c.project.join("viejo.txt"), "v\n").unwrap();
    git(&c.project, &["add", "."]);
    git(&c.project, &["commit", "-qm", "rework-base"]);
    let viejo = git(&c.project, &["rev-parse", "HEAD"]);
    std::fs::write(c.project.join("nuevo.txt"), "n\n").unwrap();
    git(&c.project, &["add", "."]);
    git(&c.project, &["commit", "-qm", "rework"]);
    let nuevo = git(&c.project, &["rev-parse", "HEAD"]);
    sembrar_remoto(&c, &rama, &viejo);
    let recibos = vec![(A.to_string(), recibo(&c, A, &viejo, Some(7)))];
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), nuevo);
    let r = leer(&c, A);
    assert_eq!(r["pr_head"], json!(nuevo));
    assert_eq!(r["commit"], json!(viejo), "the delivery stays as delivered");
}

/// HEAD-UN-DUENO (D4): the pedido's own registered head is a lease target
/// too. A correction rebased away from the PR head replaces it under the
/// lease of the head the PR has today, and the lease rejects a remote that
/// moved since.
#[test]
fn el_mismo_pedido_arrienda_el_head_de_su_propio_pr() {
    let (c, rama, viejo, nuevo, _tercero) = caso_remoto();
    let recibos = recibos_remotos(&c, &viejo, &nuevo);
    sembrar_remoto(&c, &rama, &viejo);
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), nuevo);

    let (c, rama, viejo, nuevo, tercero) = caso_remoto();
    let recibos = recibos_remotos(&c, &viejo, &nuevo);
    sembrar_remoto(&c, &rama, &tercero);
    let e = empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap_err();
    assert_eq!(head_remoto(&c, &rama), tercero, "{e:?}");
}

/// Seeds the `PrAbierta` event the order opened its PR with: the fact a
/// relaunched order's rebuilt receipt no longer carries.
fn sembrar_pr_abierta(c: &Caso, id: &str, pr: u64, head: &str) {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    base.execute(
        "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
         VALUES (?1, 'PrAbierta', ?2, 'registrar-pr', '2026-12-21T00:00:00Z', 'test-pr-abierta')",
        rusqlite::params![
            id,
            json!({"PrAbierta": {"pr": pr, "head": head}}).to_string()
        ],
    )
    .unwrap();
}

/// PUSH-LEASE-DESDE-EVENTOS: a relaunched order's rebuilt receipt carries
/// neither `pr` nor `pr_head`, but its `PrAbierta` event still names the PR
/// head, so a rebased correction is pushed under the lease of that exact
/// head instead of failing non-fast-forward.
#[test]
fn sin_pr_en_el_recibo_empuja_con_lease_desde_el_evento() {
    let (c, rama, viejo, nuevo, _tercero) = caso_remoto();
    sembrar_pr_abierta(&c, A, 7, &viejo);
    assert_eq!(
        relay_log::head_vigente_at(&c.root, A).as_deref(),
        Some(viejo.as_str())
    );
    let recibos = vec![(A.to_string(), recibo(&c, A, &nuevo, None))];
    sembrar_remoto(&c, &rama, &viejo);
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), nuevo);
}

/// The lease from the event names the exact registered head: a remote moved
/// elsewhere since rejects the push and does not change.
#[test]
fn el_lease_desde_el_evento_rechaza_si_la_remota_se_movio() {
    let (c, rama, viejo, nuevo, tercero) = caso_remoto();
    sembrar_pr_abierta(&c, A, 7, &viejo);
    let recibos = vec![(A.to_string(), recibo(&c, A, &nuevo, None))];
    sembrar_remoto(&c, &rama, &tercero);
    let e = empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap_err();
    assert_eq!(head_remoto(&c, &rama), tercero, "{e:?}");
}

/// The event head leases only the PR's own branch: pushing the same order to
/// another branch fits no lease and stays plain.
#[test]
fn la_cabeza_del_evento_no_arrienda_otra_rama() {
    let (c, rama, viejo, nuevo, _tercero) = caso_remoto();
    sembrar_pr_abierta(&c, A, 7, &viejo);
    let recibos = vec![(A.to_string(), recibo(&c, A, &nuevo, None))];
    sembrar_remoto(&c, &rama, &viejo);
    let (_, propia) = ubicacion(&c.project, B);
    git(
        &c.project,
        &["update-ref", &format!("refs/heads/{propia}"), &nuevo],
    );
    empujar_rama(
        c.project.to_str().unwrap(),
        &propia,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &propia), nuevo);
    assert_eq!(head_remoto(&c, &rama), viejo, "the PR branch is untouched");
}

/// A commit descending from the registered event head pushes normally, with
/// no lease needed.
#[test]
fn descendiente_de_la_cabeza_del_evento_empuja_normal() {
    let (c, rama, viejo, _nuevo, _tercero) = caso_remoto();
    git(&c.project, &["checkout", "-qb", "tmp-hijo", &viejo]);
    std::fs::write(c.project.join("hijo.txt"), "h\n").unwrap();
    git(&c.project, &["add", "."]);
    git(&c.project, &["commit", "-qm", "hijo"]);
    let hijo = git(&c.project, &["rev-parse", "HEAD"]);
    git(&c.project, &["checkout", "-q", "main"]);
    sembrar_pr_abierta(&c, A, 7, &viejo);
    let recibos = vec![(A.to_string(), recibo(&c, A, &hijo, None))];
    sembrar_remoto(&c, &rama, &viejo);
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &hijo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), hijo);
}

/// Seeds the `Entregado` event of one delivered head of `id`.
fn sembrar_entrega(c: &Caso, id: &str, head: &str) {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    base.execute(
        "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
         VALUES (?1, 'Entregado', ?2, 'relay-cli', '2026-12-21T00:00:00Z', ?3)",
        rusqlite::params![
            id,
            json!({"Entregado": {"pedido": id, "head": head}}).to_string(),
            format!("test-entrega-{head}")
        ],
    )
    .unwrap();
}

/// The first delivery was pushed and its registration refused (conflict with
/// main), so no PR head was ever recorded. The retry, rebuilt on the new
/// main, does not descend from it: the push leases the head this order left
/// on origin instead of failing non-fast-forward forever.
#[test]
fn a_retry_replaces_the_head_its_refused_registration_left_on_origin() {
    let (c, rama, viejo, nuevo, _tercero) = caso_remoto();
    sembrar_entrega(&c, A, &viejo);
    sembrar_entrega(&c, A, &nuevo);
    let recibos = vec![(A.to_string(), recibo(&c, A, &nuevo, None))];
    sembrar_remoto(&c, &rama, &viejo);
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), nuevo);
}

/// The same with a PR registered two deliveries ago: the head on origin, not
/// the registered one, is the lease.
#[test]
fn the_head_left_on_origin_wins_over_an_older_registered_one() {
    let (c, rama, viejo, nuevo, tercero) = caso_remoto();
    sembrar_pr_abierta(&c, A, 7, &viejo);
    sembrar_entrega(&c, A, &tercero);
    let recibos = vec![(A.to_string(), recibo(&c, A, &nuevo, None))];
    sembrar_remoto(&c, &rama, &tercero);
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), nuevo);
}

/// A head nobody of this order delivered is someone else's work: the push is
/// refused and origin keeps it.
#[test]
fn a_head_this_order_never_delivered_is_not_replaced() {
    let (c, rama, viejo, nuevo, tercero) = caso_remoto();
    sembrar_entrega(&c, A, &viejo);
    let recibos = vec![(A.to_string(), recibo(&c, A, &nuevo, None))];
    sembrar_remoto(&c, &rama, &tercero);
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap_err();
    assert_eq!(head_remoto(&c, &rama), tercero);
}

/// An order with no PR at all (no event, no receipt fields) pushes plainly.
#[test]
fn sin_pr_abierta_empuja_sin_lease() {
    let (c, rama, _viejo, nuevo, _tercero) = caso_remoto();
    assert_eq!(relay_log::head_vigente_at(&c.root, A), None);
    let recibos = vec![(A.to_string(), recibo(&c, A, &nuevo, None))];
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), nuevo);
}

fn entorno() -> EntornoFalso {
    EntornoFalso {
        destinos: vec!["PO".to_string()],
        ..EntornoFalso::default()
    }
}
