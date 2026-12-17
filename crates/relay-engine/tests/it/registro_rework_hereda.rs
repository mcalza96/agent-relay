//! REWORK-HEREDA-PR: a rework inherits the PR registration of the request
//! it relaunched (same ticket, `--retry`), which is then superseded;
//! unrelated requests still collide with the classic message.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_core::testkit::github::FalsoGitHub;
use relay_engine::lanzamiento::ubicacion;
use relay_engine::motor_real::empujar_rama;
use relay_engine::registro_completar::{completar, Completar};
use relay_git::arbol::GitCli;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Mundo;

impl Entorno for Mundo {
    fn destinos(&self, _: &str, _: Option<&str>, _: Option<u64>) -> Vec<String> {
        vec!["PO".to_string()]
    }
    fn asistente(&self) -> String {
        "asistente".to_string()
    }
    fn ventana_s(&self) -> f64 {
        60.0
    }
    fn epoch(&self) -> f64 {
        1000.0
    }
    fn cuando(&self) -> String {
        "2026-12-07T12:00:00-03:00".to_string()
    }
    fn despertar(&self, _: &str) {}
}

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    project: PathBuf,
    base: String,
    /// Commits after the base, one per request head.
    cabezas: Vec<String>,
}

fn caso(cabezas: usize) -> Caso {
    let d = tempfile::tempdir().unwrap();
    let project = relay_core::fs::canonical(d.path()).unwrap().join("app");
    let root = project.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(project.join(".gitignore"), "inbox/\n").unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let base = git(&project, &["rev-parse", "HEAD"]);
    let mut cabezas_v = Vec::new();
    for i in 0..cabezas {
        std::fs::write(project.join(format!("b{i}.txt")), "dos\n").unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "-qm", &format!("c{i}")]);
        cabezas_v.push(git(&project, &["rev-parse", "HEAD"]));
    }
    Caso {
        _d: d,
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
    let f = FalsoGitHub::default();
    completar(&Completar {
        root: &c.root,
        request_id: id,
        pr: 7,
        observado: &obs,
        data,
        reciente_head: head,
        base: Some("b4se"),
        cupo: json!({"estado": "ok"}),
        cambia_matriz: false,
        excepcion: None,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &Mundo,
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
    let padre = c.project.parent().unwrap().to_path_buf();
    git(&padre, &["init", "-q", "--bare", "remoto.git"]);
    git(
        &c.project,
        &[
            "remote",
            "add",
            "origin",
            padre.join("remoto.git").to_str().unwrap(),
        ],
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
        false,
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
        false,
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
        false,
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
    let padre = c.project.parent().unwrap().to_path_buf();
    git(&padre, &["init", "-q", "--bare", "remoto.git"]);
    git(
        &c.project,
        &[
            "remote",
            "add",
            "origin",
            padre.join("remoto.git").to_str().unwrap(),
        ],
    );
    sembrar_remoto(&c, &rama, &viejo);
    let recibos = vec![(A.to_string(), recibo(&c, A, &viejo, Some(7)))];
    empujar_rama(
        c.project.to_str().unwrap(),
        &rama,
        &nuevo,
        &c.root,
        A,
        &recibos,
        false,
    )
    .unwrap();
    assert_eq!(head_remoto(&c, &rama), nuevo);
    let r = leer(&c, A);
    assert_eq!(r["pr_head"], json!(nuevo));
    assert_eq!(r["commit"], json!(viejo), "the delivery stays as delivered");
}
