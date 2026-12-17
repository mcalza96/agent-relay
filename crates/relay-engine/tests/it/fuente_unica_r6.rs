//! FUENTE-UNICA-R6: registration, merge, signature and engine readers take
//! receipts only from the base (`relay_log::consultas` / `mostrar_*`), never
//! from a hand-built `.lanzar/<id>.delivery` path or a file walk.
//!
//! Each test stages a base row without its file (project, then drop the
//! file). Readers that on main only saw files (the `ruta_recibo` reads) fail
//! here until R6; readers already table-backed through `relay-request`
//! pass before and after, pinning the behavior the rewiring must keep.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use relay_avisos::envio::Entorno;
use serde_json::{json, Value};

use relay_core::ids::PedidoId;

/// Project `datos` for `id` at `suffix`, then drop its file: the row stays
/// without one (the R3 staging helper; R2: staged as history).
fn stage_row(root: &Path, id: &str, status: &str, suffix: &str, extra: Value) {
    let pid = PedidoId::nuevo(id).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let ruta = root.join(".lanzar").join(format!("{id}{suffix}"));
    if let Some(dir) = ruta.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut datos = extra;
    datos["id"] = json!(id);
    datos["status"] = json!(status);
    datos["_sufijo"] = json!(suffix);
    datos["_ruta"] = json!(ruta.to_string_lossy().to_string());
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    relay_log::importar_recibo(
        &mut base,
        root,
        &pid,
        &datos,
        "2026-12-10T00:00:00Z",
        "dev-test",
        &format!("fuente-unica-r6/{id}#{n}"),
    )
    .unwrap();
    drop(base);
    let _ = std::fs::remove_file(&ruta);
    assert!(!ruta.is_file(), "staged row keeps no file");
}

fn inbox() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    (tmp, root)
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

/// Items 1+2: the whole `registrar-pr` chain (phase 1 read, `unica`, phase 2
/// revalidation) works over a base row whose file was never written.
#[test]
fn registrar_pr_chain_reads_a_base_only_receipt() {
    use relay_core::testkit::github::FalsoGitHub;
    use relay_engine::lanzamiento::ubicacion;
    use relay_engine::registro_pr::{registrar, Registro};
    use relay_git::arbol::GitCli;

    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    let project = base.join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = '{}'\nui = false\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    git(&project, &["checkout", "-qb", "dev/T-1"]);
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["checkout", "-q", "main"]);
    let (dir, rama) = ubicacion(&project, "T-1");
    let main = git(&project, &["rev-parse", "main"]);
    git(
        &project,
        &[
            "remote",
            "add",
            "origin",
            &relay_core::fs::url_git_local(&project),
        ],
    );
    git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    let lanz = json!({"id": "T-1", "project": project, "branch": rama, "base": main,
                      "directory": dir, "gestion": gestion});
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let mut rec = lanz.clone();
    rec["commit"] = json!(head);
    stage_row(&root, "T-1", "delivered", ".delivery", rec);

    let pr = json!({"number": 7, "state": "open", "draft": false, "title": "T-1",
        "html_url": "https://github.com/o/app/pull/7",
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": "dev/T-1", "sha": head, "repo": {"full_name": "o/app"}}});
    let mut gh = FalsoGitHub::default()
        .con("repo visto", Ok("o/app"))
        .con("repo view", Ok("o/app"))
        .con("api repos/o/app/pulls/7", Ok(&pr.to_string()))
        .con(
            "api repos/o/app/pulls?state=open&base=main&per_page=100",
            Ok(&json!([[pr]]).to_string()),
        );
    let mut r = Registro {
        root: &root,
        request_id: "T-1",
        pr: 7,
        sha: &head,
        via_linea: false,
        sin_rojo: None,
        candados_ok: None,
        estado_ok: None,
        firma: None,
        tool: Path::new("/no/existe"),
        cupo: Value::Null,
        git: &GitCli,
        forja: &mut gh,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &Mundo,
    };
    let escrito = registrar(&mut r).unwrap();
    assert_eq!(escrito["pr"], json!(7), "{escrito}");
    assert_eq!(escrito["status"], json!("delivered"), "{escrito}");
}

/// Item 2: `ajenos` finds the foreign delivered request from its base row.
#[test]
fn ajenos_finds_the_foreign_base_row() {
    use relay_engine::registro_completar::ajenos;
    use relay_git::arbol::GitCli;
    let (_tmp, root) = inbox();
    stage_row(&root, "OTRO--1", "delivered", ".delivery", json!({"pr": 7}));
    let actual = json!({"id": "ME--1"});
    assert_eq!(
        ajenos(&root, "ME--1", 7, &actual, &GitCli).unwrap(),
        vec!["OTRO--1".to_string()]
    );
}

/// Item 3: `aprobar --sin-preview` sees the delivered base row and its real
/// preview, so it refuses to overwrite it (the file read alone missed it).
#[test]
fn aprobar_sin_preview_refuses_over_a_base_row_preview() {
    use relay_core::testkit::github::FalsoGitHub;
    use relay_engine::aprobar::{aprobar, Aprobacion};
    use relay_engine::firmante::{Firmante, Sistema};
    use relay_git::arbol::GitCli;
    use std::collections::HashMap;

    struct Nadie;
    impl Sistema for Nadie {
        fn var(&self, _: &str) -> Option<String> {
            None
        }
        fn yo(&self) -> i64 {
            1
        }
        fn tabla(&self) -> Option<HashMap<String, (i64, String)>> {
            None
        }
        fn inicio(&self, _: i64) -> Option<String> {
            None
        }
    }

    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir(project.join(".git")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = '{}'\nmerge_autoriza = [\"po\", \"tecnica\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!("{}\n", json!({"id": "T-1", "project": project})),
    )
    .unwrap();
    stage_row(
        &root,
        "T-1",
        "delivered",
        ".delivery",
        json!({"pr": 7, "pr_head": "b".repeat(40), "preview": "http://localhost:3000"}),
    );
    let nadir = Nadie;
    let firmante = Firmante {
        root: &root,
        adapters: &[],
        propio: "opencode",
        sistema: &nadir,
    };
    let forja = FalsoGitHub::default();
    let e = aprobar(&Aprobacion {
        root: &root,
        pr: 7,
        sha: &"a".repeat(40),
        nota: None,
        candados_ok: None,
        sin_preview: true,
        buzon: "claude",
        firmante: &firmante,
        git: &GitCli,
        forja: &forja,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap_err();
    assert_eq!(
        e,
        "el pedido T-1 ya tiene preview real; no se pisa con --sin-preview"
    );
}

/// Item 4: the presign details land on the receipt when its base row exists,
/// even with no live file (the `is_file` gate read the file alone).
#[test]
fn prefirma_records_on_a_base_only_receipt() {
    use relay_engine::prefirma_aplicar::aplicar;
    use relay_git::arbol::GitCli;

    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::write(p.join("a.txt"), "uno\n").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "base"]);
    git(p, &["checkout", "-qb", "pr"]);
    std::fs::write(p.join("a.txt"), "pr\n").unwrap();
    git(p, &["commit", "-qam", "pr"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    git(p, &["checkout", "-q", "main"]);
    std::fs::write(p.join("a.txt"), "main\n").unwrap();
    git(p, &["commit", "-qam", "main"]);
    let main_sha = git(p, &["rev-parse", "HEAD"]);

    let inbox_dir = tempfile::tempdir().unwrap();
    let root = inbox_dir.path();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let id = "T-1--PM-x--1";
    stage_row(root, id, "delivered", ".delivery", json!({}));
    let entry = json!({"id": id, "project": p.to_str().unwrap(), "base": main_sha, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_head": head});
    let r = aplicar(root, &entry, &data, &GitCli, &Mundo).unwrap();
    assert!(r.is_none(), "the conflict returns the PR to its PM");
    let pid = PedidoId::nuevo(id).unwrap();
    let base_con = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let doc = relay_log::mostrar_recibo(&base_con, root, &pid)
        .unwrap()
        .expect("receipt row");
    assert!(
        doc["prefirma"]["detalles"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "presign details recorded on the base receipt: {doc}"
    );
}

/// Item 5: `revisar ok` judges over the commit of a base-only receipt.
#[test]
fn revisar_ok_reads_the_commit_from_a_base_row() {
    use relay_core::testkit::github::FalsoGitHub;
    use relay_engine::revisar_aplicar::{revisar, Revision};
    use relay_git::arbol::GitCli;

    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "ticket": "T", "pm": "PM-x", "project": project})
        ),
    )
    .unwrap();
    let commit = "a".repeat(40);
    stage_row(
        &root,
        "T-1",
        "delivered",
        ".delivery",
        json!({"commit": commit}),
    );
    let hecho = revisar(&Revision {
        root: &root,
        id: "T-1",
        veredicto: "ok",
        motivo: "",
        causa: "",
        por: "PM-x",
        git: &GitCli,
        forja: &FalsoGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    assert_eq!(hecho.fila["commit"], json!(commit), "{}", hecho.fila);
    assert_eq!(hecho.fila["veredicto"], json!("ok"));
}

/// Item 6 (merge readers): the line, the missing preview and the live lock
/// authorization all answer from base rows.
#[test]
fn merge_readers_answer_from_base_rows() {
    use relay_engine::merge_auto::linea_del_pedido;
    use relay_engine::merge_encolar::candados_ok_vigente;
    use relay_engine::merge_previo::falta_preview;
    let (_tmp, root) = inbox();
    let head = "b".repeat(40);
    stage_row(
        &root,
        "T-1",
        "delivered",
        ".delivery",
        json!({"pr": 7, "pr_head": head, "linea": "lote-a",
               "candados_ok": "motivo M-1", "candados_ok_head": head}),
    );
    assert_eq!(linea_del_pedido(&root, "T-1").as_deref(), Some("lote-a"));
    assert!(falta_preview(&root, 7), "no preview registered on the row");
    assert_eq!(
        candados_ok_vigente(&root, 7, None, Some(&head))
            .unwrap()
            .as_deref(),
        Some("motivo M-1")
    );
}

/// Item 6: `merge_si_cumple` queues over the head of a base-only receipt
/// (pending without signatures, like the file fixture).
#[test]
fn merge_si_cumple_reads_the_head_from_a_base_row() {
    use relay_core::testkit::github::FalsoGitHub;
    use relay_engine::merge_auto::{merge_si_cumple, Auto, Resultado, Veredicto};
    use relay_git::arbol::GitCli;

    let d = tempfile::tempdir().unwrap();
    let gestion = d.path().join("gestion");
    let root = gestion.join("inbox");
    let project = d.path().join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(project.join(".agent-relay/proyecto.toml"), "ui = false\n").unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "project": project, "ticket": "T-1", "pm": "PM-x"})
        ),
    )
    .unwrap();
    stage_row(
        &root,
        "T-1",
        "delivered",
        ".delivery",
        json!({"pr": 7, "pr_head": head, "project": project, "commit": "c1", "preview": ""}),
    );
    let f = FalsoGitHub::default();
    let r = merge_si_cumple(&Auto {
        root: &root,
        pr: 7,
        sha: None,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    assert!(
        matches!(r, Veredicto::Procede(Resultado::Pendiente(_))),
        "{r:?}"
    );
}

/// Item 6: `mergear --pr` resolves and queues from base rows alone.
#[test]
fn mergear_by_pr_queues_from_a_base_row() {
    use relay_core::testkit::github::FalsoGitHub;
    use relay_engine::lanzamiento::ubicacion;
    use relay_engine::merge_cli::{mergear, Mergear};
    use relay_git::arbol::GitCli;

    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    let project = base.join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("ui = false\ngestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": head, "por": "tecnica"})),
    )
    .unwrap();
    let (dir, rama) = ubicacion(&project, "T-1");
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "ticket": "T", "pm": "PM-x", "project": project,
                   "directory": dir, "branch": rama, "base": "main"})
        ),
    )
    .unwrap();
    stage_row(
        &root,
        "T-1",
        "delivered",
        ".delivery",
        json!({"pr": 7, "pr_head": head, "project": project, "commit": "c1",
               "pm": "PM-x", "preview": ""}),
    );
    let f = FalsoGitHub::default();
    let out = mergear(&Mergear {
        root: &root,
        pedido: None,
        pr: Some(7),
        candados_ok: None,
        sin_rojo: None,
        head: None,
        merge_auto: false,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    assert_eq!(out["estado"], json!("merge-encolado"), "{out}");
}

/// Item 7 (`aviso_pr`): the line notice names every live base-row request.
#[test]
fn aviso_pr_names_base_row_requests_of_the_line() {
    use relay_engine::aviso_pr::{avisar, Aviso};
    use relay_git::arbol::GitCli;

    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::write(p.join("a.txt"), "uno\n").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "base"]);
    let base_sha = git(p, &["rev-parse", "HEAD"]);
    std::fs::write(p.join("b.txt"), "dos\n").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "dos"]);
    let head = git(p, &["rev-parse", "HEAD"]);

    let inbox_dir = tempfile::tempdir().unwrap();
    let root = inbox_dir.path();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    for id in ["L-1--PM-x--1", "L-2--PM-x--1"] {
        stage_row(
            root,
            id,
            "delivered",
            ".delivery",
            json!({"linea": "L", "project": p.to_str().unwrap()}),
        );
    }
    let entry = json!({"id": "L-1--PM-x--1", "linea": "L", "project": p.to_str().unwrap(),
                       "base": base_sha, "pm": "PM-x"});
    let data = json!({"pr": 5, "pr_head": head, "pr_repo": "o/r"});
    let mid = avisar(&Aviso {
        root,
        entry: &entry,
        data: &data,
        git: &GitCli,
        entorno: &Mundo,
    })
    .unwrap();
    assert!(mid.is_some());
    let mut texto = String::new();
    for e in std::fs::read_dir(root).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "md") {
            texto.push_str(&std::fs::read_to_string(e.path()).unwrap());
        }
    }
    assert!(
        texto.contains("(pedidos L-1--PM-x--1, L-2--PM-x--1)"),
        "{texto}"
    );
}

/// Item 7 (`firma_nativa`): a live return on a base row brakes the merge.
#[test]
fn frenos_reads_a_return_from_a_base_row() {
    use relay_engine::firma_nativa::frenos;
    let (_tmp, root) = inbox();
    stage_row(
        &root,
        "T-1",
        "delivered",
        ".delivery",
        json!({"pr": 7, "pr_head": "a".repeat(40), "commit": "c1",
               "revision": {"veredicto": "devuelve", "commit": "c1", "motivo": "falta test"}}),
    );
    assert_eq!(
        frenos(&root, 7).unwrap(),
        vec!["el PM devolvió el pedido T-1: falta test"]
    );
}

/// Item 7 (`avisos_real`, `efectos_motor`): the PM destination and the
/// ticket situation answer from base rows.
#[test]
fn pm_destination_and_ticket_situation_read_base_rows() {
    use relay_avisos::compromiso::Situacion;
    use relay_engine::avisos_real::EntornoReal;
    use relay_engine::efectos_motor::situacion_ticket;
    let (_tmp, root) = inbox();
    // COMPROMISO-DEV-VIVO: a `lanzado` row holds only with a live session.
    let vivo = std::process::id() as i64;
    stage_row(
        &root,
        "T-1--PM-x--1",
        "lanzado",
        ".delivery",
        json!({"ticket": "T-1", "pm": "PM-x", "session": vivo}),
    );
    let env = EntornoReal {
        root: root.clone(),
        relay: None,
    };
    assert_eq!(
        env.destinos("tecnico", Some("T-1"), None),
        vec!["PM-x".to_string()]
    );
    assert_eq!(situacion_ticket(&root, "T-1"), Situacion::Fuera);
}

/// Item 7 (direct plan readers): open deliveries list base rows
/// (with their path) and an integrated line receipt closes its ticket.
#[test]
fn plan_readers_read_base_rows() {
    use relay_engine::proyeccion::{cerrados_oportunidades, entregas_abiertas};

    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("app");
    std::fs::create_dir_all(&p).unwrap();
    git(&p, &["init", "-q", "-b", "main"]);
    git(&p, &["config", "user.email", "t@t"]);
    git(&p, &["config", "user.name", "t"]);
    std::fs::write(p.join("a.txt"), "uno\n").unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-qm", "base"]);
    let main = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-qb", "lin-x"]);
    std::fs::write(p.join("a.txt"), "dos\n").unwrap();
    git(&p, &["commit", "-qam", "linea"]);

    let gestion = d.path().join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(root.join(".lineas")).unwrap();
    std::fs::write(
        root.join(".lineas/L.json"),
        json!({"linea": "L", "project": p, "branch": "lin-x", "base": main}).to_string(),
    )
    .unwrap();
    stage_row(
        &root,
        "L-1--PM-x--1",
        "delivered",
        ".delivery",
        json!({"linea": "L", "ticket": "T-1", "linea_integrada": true, "pm": "PM-x"}),
    );
    stage_row(
        &root,
        "T-9--PM-x--1",
        "lanzado",
        ".delivery",
        json!({"ticket": "T-9", "pm": "PM-x"}),
    );

    let abiertas = entregas_abiertas(&root);
    let pids: Vec<&str> = abiertas.iter().map(|e| e.pid.as_str()).collect();
    assert!(abiertas.iter().any(|e| e.pid == "T-9--PM-x--1"), "{pids:?}");
    assert!(
        abiertas
            .iter()
            .any(|e| e.pid == "L-1--PM-x--1" && e.ruta.to_string_lossy().ends_with(".delivery")),
        "{pids:?}"
    );

    let filas = vec![(
        "epic-x".to_string(),
        "T-1".to_string(),
        vec!["pm/x".to_string(), "—".to_string(), "reported".to_string()],
    )];
    let lineas = vec!["L".to_string()];
    let cerrados = cerrados_oportunidades(&filas, &lineas, Some(&root), Some(&gestion));
    assert!(
        cerrados.contains("T-1"),
        "integrated line receipt closes T-1: {cerrados:?}"
    );
}

/// Item 7 (`reconciliar`): the reconcile pass closes from a base row
/// (the `leftover_lines` half died with the bridge module in PUENTE).
#[test]
fn reconciliar_reads_base_rows() {
    use relay_engine::reconciliar::{pasar, Efecto, Ejecutor, Vista};
    #[derive(Default)]
    struct Doble {
        en_main: BTreeSet<String>,
    }
    impl Vista for Doble {
        fn sha_on_main(&self, _p: &str, v: &str) -> Option<String> {
            self.en_main.contains(v).then(|| v.to_string())
        }
        fn pr_cerrada(&self, _d: &Value) -> Option<(u64, String)> {
            None
        }
        fn relevo(&self, _d: &Value, _pr: u64, _h: &str) -> Option<u64> {
            None
        }
        fn pr_mergeada(&self, _d: &Value) -> Option<String> {
            None
        }
        fn entrega_verde(&self, _d: &Value) -> bool {
            false
        }
        fn merge_en_cola(&self, _d: &Value) -> bool {
            false
        }
    }
    #[derive(Default)]
    struct Registro {
        aplicados: Vec<Efecto>,
    }
    impl Ejecutor for Registro {
        fn aplicar(&mut self, efecto: &Efecto, _datos: &Value) -> Result<(), String> {
            self.aplicados.push(efecto.clone());
            Ok(())
        }
        fn proyectar(&mut self, _id: &str, _datos: &Value, _campos: Value) -> Result<(), String> {
            Ok(())
        }
    }
    let (_tmp, root) = inbox();
    let sha = "a".repeat(40);
    stage_row(
        &root,
        "P-1",
        "delivered",
        ".delivery",
        json!({"pr_head": sha, "project": "/p", "commit": "c".repeat(40)}),
    );
    stage_row(
        &root,
        "L-1--PM-x--1",
        "lanzado",
        ".delivery",
        json!({"linea": "L1"}),
    );
    let doble = Doble {
        en_main: [sha.clone()].into_iter().collect(),
    };
    let mut ejecutor = Registro::default();
    let (_salidas, _avisos) = pasar(&root, &doble, &mut ejecutor, 1_765_000_000.0, 1800.0);
    assert_eq!(
        ejecutor.aplicados,
        [Efecto::Cerrar {
            id: "P-1".into(),
            sha: sha.clone()
        }]
    );
}

/// Item 7 (`launch_check`): a predecessor closed by a base receipt derives
/// closed, and the mechanical check sees the attempt's head in the base.
#[test]
fn launch_check_reads_base_rows() {
    use relay_engine::launch_check::{check_mecanico, refusal};

    let d = tempfile::tempdir().unwrap();
    let gestion = d.path().join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(&epic).unwrap();
    let head = "# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
                    |---|---|---|---|---|---|---|\n";
    std::fs::write(
        epic.join("STATUS.md"),
        format!(
            "{head}| DEP-PRED | pm/x | — | in progress 2026-11-23 | dev | rep | 2026-11-23 |\n\
             | DEP-HIJO | pm/x | depende: DEP-PRED | pending 2026-11-23 | dev | rep | 2026-11-23 |\n"
        ),
    )
    .unwrap();
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    assert!(refusal(&gestion, "DEP-HIJO", None, false).is_some());
    stage_row(
        &root,
        "DEP-PRED--PM-x--1",
        "closed",
        ".delivery",
        json!({"ticket": "DEP-PRED"}),
    );
    assert_eq!(
        refusal(&gestion, "DEP-HIJO", None, false),
        None,
        "the predecessor derives closed from the base receipt"
    );

    // Mechanical check: green head at C but not delivered refuses the
    // relaunch; delivered (base row) does not.
    let project = d.path().join("app");
    let ses = gestion.join(".sesiones");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(&ses).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    let cabeza = "c".repeat(40);
    relay_log::gate::record_at(
        &gestion,
        &json!({"proyecto": "app", "sha": cabeza, "resultado": "ok",
                "tests": {"total": 1}, "inicio": "2026-01-01T00:00:00Z"}),
    )
    .unwrap();
    let intento = "T-9--PM-x--1";
    stage_row(
        &root,
        intento,
        "lanzado",
        ".delivery",
        json!({"commit": cabeza}),
    );
    let root_s = root.to_string_lossy().into_owned();
    let proyecto_s = project.to_string_lossy().into_owned();
    let r = check_mecanico(&root_s, "T-9", intento, &proyecto_s);
    assert!(
        r.as_deref()
            .is_some_and(|t| t.contains("en verde sin entregar")),
        "{r:?}"
    );
    stage_row(
        &root,
        intento,
        "delivered",
        ".delivery",
        json!({"commit": cabeza}),
    );
    let r = check_mecanico(&root_s, "T-9", intento, &proyecto_s);
    assert_eq!(r, None, "delivered from the base: {r:?}");
}

/// Item 7 (`recursos`): the sweep map and the superseded effect read base
/// rows (the effect's receipt read used the live file alone).
#[test]
fn recursos_reads_base_rows() {
    use relay_engine::lanzador::encolar::Puerto;
    use relay_engine::recursos::on_superseded;
    use relay_git::arbol::FalsoGit;
    struct Ocupada;
    impl Puerto for Ocupada {
        fn corriendo(&self, _e: &Value) -> Option<bool> {
            Some(true)
        }
        fn estado(&self, _sid: &str) -> Option<&'static str> {
            Some("ocupada")
        }
        fn turno_ok(&self, _sid: &str) -> bool {
            false
        }
    }

    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = '{}'\n[resources]\nbuild_dirs = [\"target\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    let id = "T-1--PM-a--001";
    let dir = base.join(".scrum-worktrees/app").join(id);
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::write(dir.join("target/blob.o"), b"output").unwrap();
    std::fs::write(dir.join("kept.rs"), b"tracked").unwrap();
    let entry = json!({"id": id, "project": project.to_string_lossy(),
        "branch": format!("dev/{id}"), "base": "abc123",
        "gestion": gestion.to_string_lossy(), "directory": dir.to_string_lossy(),
        "session": "ses_alive", "ticket": "T-1", "pm": "PM-a"});
    std::fs::write(root.join(".lanzar/log"), format!("{entry}\n")).unwrap();
    stage_row(
        &root,
        id,
        "superseded",
        ".delivery",
        json!({"base": "abc123", "branch": format!("dev/{id}")}),
    );
    assert!(relay_log::receipts_at(&root).contains_key(id));
    let top = project.to_string_lossy().to_string();
    let porcelain = format!("worktree {top}\n");
    let git = FalsoGit::default()
        .con("rev-parse --show-toplevel", Ok(top.as_str()))
        .con("worktree list --porcelain", Ok(porcelain.as_str()));
    let out = on_superseded(&root, id, &git, Some(&Ocupada));
    assert_eq!(out["kept"], json!("live session in the worktree"), "{out}");
    assert!(!dir.join("target").exists(), "build output goes: {out}");
    assert!(dir.join("kept.rs").is_file());
}

/// Item 8: recording a launched session reads the previous receipt from the
/// base (its live file may lag the projection).
#[test]
fn lanzador_registrar_reads_the_base_receipt() {
    use relay_engine::lanzador::registrar::registrar;
    let (_tmp, root) = inbox();
    let id = "T-1--PM-x--1";
    stage_row(&root, id, "encolado", ".delivery", json!({"ticket": "T-1"}));
    let entry = json!({"id": id, "ticket": "T-1", "pm": "PM-x", "project": "/p",
                       "directory": "/d", "branch": "dev/T-1", "base": "b".repeat(40)});
    registrar(
        &root,
        &entry,
        "ses-1",
        "claude",
        None,
        "2026-12-10T01:00:00Z",
    )
    .unwrap();
    // FUENTE-UNICA-R4: registrar projects the row only.
    let doc: Value = {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
        let docs = relay_log::mostrar_recibos(Some(&base), &root, &[pid]).unwrap();
        docs.get(id).cloned().flatten().expect("receipt row")
    };
    assert_eq!(doc["status"], json!("lanzado"), "{doc}");
    assert_eq!(doc["session"], json!("ses-1"), "{doc}");
}

/// The launch in course: the table row is the claim (`launching`), and the
/// receipt still takes the session (2026-12-12: every launch lost it).
#[test]
fn lanzador_registrar_takes_the_session_over_the_launching_claim_row() {
    use relay_engine::lanzador::registrar::registrar;
    let (_tmp, root) = inbox();
    let id = "T-1--PM-x--2";
    stage_row(
        &root,
        id,
        "launching",
        ".json.claim",
        json!({"ticket": "T-1"}),
    );
    let entry = json!({"id": id, "ticket": "T-1", "pm": "PM-x", "project": "/p",
                       "directory": "/d", "branch": "dev/T-1", "base": "b".repeat(40)});
    registrar(
        &root,
        &entry,
        "ses-2",
        "opencode",
        None,
        "2026-12-12T15:00:00Z",
    )
    .unwrap();
    // FUENTE-UNICA-R4: registrar projects the row only.
    let doc: Value = {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
        let docs = relay_log::mostrar_recibos(Some(&base), &root, &[pid]).unwrap();
        docs.get(id).cloned().flatten().expect("receipt row")
    };
    assert_eq!(doc["status"], json!("lanzado"), "{doc}");
    assert_eq!(doc["session"], json!("ses-2"), "{doc}");
}
