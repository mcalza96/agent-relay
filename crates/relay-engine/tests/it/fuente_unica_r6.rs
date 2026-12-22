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

use relay_avisos::envio::Entorno;
use relay_avisos::testkit::EntornoFalso;
use serde_json::{json, Value};

use relay_core::ids::PedidoId;
use relay_core::testkit::repo::git::run as git;
use relay_core::testkit::repo::Repo;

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
    crate::recibo_tipado::aprobar_revision(root, &datos);
    let _ = std::fs::remove_file(&ruta);
    assert!(!ruta.is_file(), "staged row keeps no file");
}

fn inbox() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    (tmp, root)
}

/// Items 1+2: the whole `registrar-pr` chain (phase 1 read, `unica`, phase 2
/// revalidation) works over a base row whose file was never written.
#[test]
fn registrar_pr_chain_reads_a_base_only_receipt() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_base::lanzamiento::ubicacion;
    use relay_engine_motor::registro_pr::{registrar, Registro};
    use relay_git::arbol::GitCli;

    let mut repo = Repo::new().unwrap();
    let base = repo.base().to_path_buf();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!("gestion = '{}'\nui = false\n", gestion.display()),
    )
    .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.commit("base").unwrap();
    repo.git(&["checkout", "-qb", "dev/T-1"]).unwrap();
    repo.write("a.txt", "dos\n").unwrap();
    repo.commit("pr").unwrap();
    let head = repo.head().to_string();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    let (dir, rama) = ubicacion(&project, "T-1");
    let main = repo.git(&["rev-parse", "main"]).unwrap();
    repo.git(&[
        "remote",
        "set-url",
        "origin",
        &relay_core::testkit::repo::url_git_local(&project),
    ])
    .unwrap();
    repo.git(&["update-ref", "refs/remotes/origin/main", main.as_str()])
        .unwrap();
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
    let mut gh = FakeGitHub::default()
        .with("repo visto", Ok("o/app"))
        .with("repo view", Ok("o/app"))
        .with("api repos/o/app/pulls/7", Ok(&pr.to_string()))
        .with(
            "api repos/o/app/pulls?state=open&base=main&per_page=100",
            Ok(&json!([[pr]]).to_string()),
        );
    let mut r = Registro {
        root: &root,
        request_id: "T-1",
        pr: 7,
        sha: &head,
        sin_rojo: None,
        candados_ok: None,
        estado_ok: None,
        firma: None,
        tool: Path::new("/no/existe"),
        cupo: Value::Null,
        git: &GitCli,
        forja: &mut gh,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &entorno(),
    };
    let escrito = registrar(&mut r).unwrap();
    assert_eq!(escrito["pr"], json!(7), "{escrito}");
    assert_eq!(escrito["status"], json!("delivered"), "{escrito}");
}

/// Item 2: `ajenos` finds the foreign delivered request from its base row.
#[test]
fn ajenos_finds_the_foreign_base_row() {
    use relay_engine_motor::registro_completar::ajenos;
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
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_base::firmante::{Firmante, Sistema};
    use relay_engine_entrega::aprobar::{aprobar, Aprobacion};
    use relay_git::arbol::FalsoGit;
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
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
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
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n[roles.pm]\nbuzon = \"PM-x\"\n",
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
    let forja = FakeGitHub::default();
    // APROBAR-VE-CANDADOS: scripted git answers an empty diff for the
    // lock judge, so the refusal this test pins is the preview one.
    let sha = "a".repeat(40);
    let main = "b".repeat(40);
    let base = "c".repeat(40);
    let git = FalsoGit::default()
        .con("rev-parse refs/remotes/origin/main", Ok(main.as_str()))
        .con(&format!("rev-parse {sha}^{{commit}}"), Ok(sha.as_str()))
        .con(&format!("merge-base {main} {sha}"), Ok(base.as_str()))
        .con(&format!("diff --unified=3 {base} {sha} --"), Ok(""));
    let e = aprobar(&Aprobacion {
        root: &root,
        pr: 7,
        sha: &sha,
        nota: None,
        candados_ok: None,
        sin_preview: true,
        buzon: "claude",
        firmante: &firmante,
        git: &git,
        forja: &forja,
        relay: Path::new("/no/existe/bin/relay"),
        sin_revisores: None,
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
    use relay_engine_entrega::prefirma_aplicar::aplicar;
    use relay_git::arbol::GitCli;

    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    relay_core::testkit::repo::git::init(p, "a.txt", "uno\n").unwrap();
    git(p, &["checkout", "-qb", "pr"]);
    // A clean PR (a new file) so the presign records its details: a returned
    // PR keeps no mark (PREFIRMA-MARCA-TRAS-DEVOLUCION).
    std::fs::write(p.join("b.txt"), "pr\n").unwrap();
    git(p, &["add", "b.txt"]);
    git(p, &["commit", "-qm", "pr"]);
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
    let r = aplicar(root, &entry, &data, &GitCli, &entorno()).unwrap();
    assert!(
        r.is_some(),
        "a clean presign returns the salida for the notice"
    );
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
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_entrega::revisar_aplicar::{revisar, Revision};
    use relay_git::arbol::GitCli;

    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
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
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n[roles.pm]\nbuzon = \"PM-x\"\n",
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
        forja: &FakeGitHub::default(),
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    assert_eq!(hecho.fila["commit"], json!(commit), "{}", hecho.fila);
    assert_eq!(hecho.fila["veredicto"], json!("ok"));
}

/// Item 6 (merge readers): the missing preview and the live lock
/// authorization all answer from base rows.
#[test]
fn merge_readers_answer_from_base_rows() {
    use relay_engine::merge_previo::falta_preview;
    use relay_engine_base::firma_ops::candados_ok_vigente;
    let (_tmp, root) = inbox();
    let head = "b".repeat(40);
    stage_row(
        &root,
        "T-1",
        "delivered",
        ".delivery",
        json!({"pr": 7, "pr_head": head,
               "candados_ok": "motivo M-1", "candados_ok_head": head}),
    );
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
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_entrega::merge_auto::{merge_si_cumple, Auto, Resultado, Veredicto};
    use relay_git::arbol::GitCli;

    let mut repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    repo.write(".agent-relay/proyecto.toml", "ui = false\n")
        .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.commit("base").unwrap();
    let main = repo.head().to_string();
    repo.git(&["update-ref", "refs/remotes/origin/main", main.as_str()])
        .unwrap();
    repo.write("a.txt", "dos\n").unwrap();
    repo.commit("pr").unwrap();
    let head = repo.head().to_string();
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
    let f = FakeGitHub::default();
    let r = merge_si_cumple(&Auto {
        root: &root,
        pr: 7,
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
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_base::lanzamiento::ubicacion;
    use relay_engine_entrega::merge_cli::{mergear, Mergear};
    use relay_git::arbol::GitCli;

    let mut repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    repo.write(
        ".agent-relay/proyecto.toml",
        &format!("ui = false\ngestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.commit("base").unwrap();
    let main = repo.head().to_string();
    repo.git(&["update-ref", "refs/remotes/origin/main", main.as_str()])
        .unwrap();
    repo.write("a.txt", "dos\n").unwrap();
    repo.commit("pr").unwrap();
    let head = repo.head().to_string();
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
               "pm": "PM-x", "preview": "",
               "revision": {"veredicto": "ok", "commit": head, "por": "PM-x"}}),
    );
    crate::recibo_tipado::aprobar(
        &root,
        7,
        &head,
        relay_core::evento::ApprovalSource::Supervisor,
        "tecnica",
        None,
    );
    let f = FakeGitHub::default();
    let out = mergear(&Mergear {
        root: &root,
        pedido: None,
        pr: Some(7),
        candados_ok: None,
        sin_rojo: None,
        head: None,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    assert_eq!(out["estado"], json!("merge-encolado"), "{out}");
}

/// Item 7 (`avisos_real`, `efectos_motor`): the ticket situation answers
/// from base rows. Candado RETIRO-PMS-CODIGO: técnico, resultado and
/// bloqueo destinations are the supervisor mailbox, never the `pm` field
/// of the order record.
#[test]
fn supervisor_destination_and_ticket_situation_read_base_rows() {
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
    for clase in ["tecnico", "resultado", "bloqueo"] {
        assert_eq!(
            env.destinos(clase, Some("T-1"), None),
            vec!["PO".to_string()],
            "{clase}"
        );
    }
    assert_eq!(situacion_ticket(&root, "T-1"), Situacion::Fuera);
}

/// AVISO-UNO-POR-HECHO (b): a `tecnico` notice with no PM mailbox reaches the
/// supervisor (`[roles] mergear`, else the PO), never the owner, and carries
/// no «sin destinatario» label.
#[test]
fn a_technical_notice_without_a_pm_reaches_the_supervisor() {
    use relay_avisos::envio::{enviar, Envio};
    use relay_engine::avisos_real::EntornoReal;
    use relay_notify::mailbox::Mailbox;
    let (_tmp, root) = inbox();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"PO\"\n\
         [roles.tecnica]\nbuzon = \"TEC\"\nacciones = [\"mergear\"]\n",
    )
    .unwrap();
    let env = EntornoReal {
        root: root.clone(),
        relay: None,
    };
    let envio = Envio {
        clase: "tecnico",
        remitente: "mergear",
        texto: "[bloqueo] #7 merge rechazado · candados",
        objeto: Some("PR 7"),
        head: Some("abc"),
        ..Envio::default()
    };
    enviar(&root, &envio, &env).unwrap();
    let tec = Mailbox::new(&root, "TEC").unwrap().messages().unwrap();
    assert_eq!(tec.len(), 1, "{tec:?}");
    assert!(!tec[0].text.contains("sin destinatario"), "{}", tec[0].text);
    assert!(!tec[0].text.starts_with("[al-dueño]"), "{}", tec[0].text);
    assert!(Mailbox::new(&root, "PO")
        .unwrap()
        .messages()
        .unwrap()
        .is_empty());
}

/// Item 7 (direct plan readers): open deliveries list base rows
/// (with their path) and a reported row is not closed.
#[test]
fn plan_readers_read_base_rows() {
    use relay_engine::proyeccion::{entregas_abiertas, leer, CliDiffs, Entrada};

    let d = tempfile::tempdir().unwrap();
    let gestion = d.path().join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
    std::fs::write(
        gestion.join("epic-x/STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T-1 primero | pm/x | — | reported 2026-12-10 | dev | rep | 2026-12-10 |\n",
    )
    .unwrap();
    stage_row(
        &root,
        "L-1--PM-x--1",
        "delivered",
        ".delivery",
        json!({"ticket": "T-1", "pm": "PM-x"}),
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

    let entrada = Entrada {
        gestion: &gestion,
        casa: None,
        ahora_min: None,
        estados: None,
    };
    let p = leer(&entrada, &CliDiffs);
    assert!(
        !p.cerrados.contains("T-1"),
        "a reported row is not closed: {:?}",
        p.cerrados
    );
}

/// Item 7 (`reconciliar`): the reconcile pass closes from a base row
/// (the `leftover_lines` half died with the bridge module in PUENTE).
#[test]
fn reconciliar_reads_base_rows() {
    use relay_engine_motor::reconciliar::{
        pasar_con_memoria, Efecto, Ejecutor, MemoriaFallos, Vista,
    };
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
    let _ = pasar_con_memoria(
        &root,
        &doble,
        &mut ejecutor,
        1_765_000_000.0,
        &mut MemoriaFallos::nuevo(),
    );
    assert_eq!(
        ejecutor.aplicados,
        [Efecto::Cerrar {
            id: "P-1".into(),
            sha: sha.clone()
        }]
    );
}

/// Item 7 (`launch_check`): a predecessor closed by a base receipt derives
/// closed.
#[test]
fn launch_check_reads_base_rows() {
    use relay_engine::launch_check::rechazo_de_pedido;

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
    assert!(rechazo_de_pedido(&gestion, "DEP-HIJO", Some("DEP-HIJO"), false).is_some());
    stage_row(
        &root,
        "DEP-PRED--PM-x--1",
        "closed",
        ".delivery",
        json!({"ticket": "DEP-PRED"}),
    );
    assert_eq!(
        rechazo_de_pedido(&gestion, "DEP-HIJO", Some("DEP-HIJO"), false),
        None,
        "the predecessor derives closed from the base receipt"
    );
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
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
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
    let dir = relay_core::fs::worktrees_root(&project).join(id);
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

fn entorno() -> EntornoFalso {
    EntornoFalso {
        destinos: vec!["PO".to_string()],
        ..EntornoFalso::default()
    }
}
