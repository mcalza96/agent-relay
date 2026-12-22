//! REWORK-PARTE-DE-LA-PR: a returned order requeued by the real path
//! (its fresh queue document drops `pr`/`pr_branch` from the receipt)
//! starts its retry worktree on the open PR's branch — read from its
//! projection in `eventos.db` — even when the worktree and the local
//! branch are gone. Without a registered PR it starts from main, and
//! with a PR branch absent everywhere the launch fails loudly instead
//! of falling back to main in silence.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::estado::Pedido as ProjectedPedido;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};
use relay_engine::lanzador::encolar::{encolar, Pedido, Puerto};
use relay_engine::lanzador::preparar::{preparar, Comprobaciones};
use relay_engine_base::lanzador::rama_pr::reusar;
use relay_git::arbol::{Git, GitCli};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const TICKET: &str = "T-PROJ-1";
const ID: &str = "T-PROJ-1--PM-x--20261222090000-1";
const PR: u64 = 277;
const AHORA: &str = "2026-12-22T12:00:00Z";

fn rama() -> String {
    format!("dev/{ID}")
}

struct Down;
impl Puerto for Down {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        None
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

struct Checks;
impl Comprobaciones for Checks {
    fn main_fresco(&self, project: &Path) -> Result<String, String> {
        GitCli
            .correr(project, &["fetch", "-q", "origin"])
            .map_err(|e| e.to_string())?;
        GitCli
            .correr(project, &["rev-parse", "refs/remotes/origin/main^{commit}"])
            .map(|s| s.trim().to_string())
            .map_err(|e| e.to_string())
    }
    fn validar_base(&self, _: &Path, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn sembrar(&self, _: &Path, _: &Path) {}
}

struct Mundo {
    _repo: relay_core::testkit::repo::Repo,
    repo: PathBuf,
    root: PathBuf,
    prompt: PathBuf,
    main_sha: String,
    pr_sha: String,
}

fn git(repo: &Path, args: &[&str]) -> String {
    GitCli.correr(repo, args).unwrap().trim().to_string()
}

/// A repo with a bare origin (the `testkit::repo` primitive: `main`
/// pushed), and the PR commit on `dev/<id>` (pushed to origin when
/// `push_pr`, local-only otherwise, then the local branch deleted —
/// no worktree anywhere).
fn mundo(push_pr: bool) -> Mundo {
    use relay_core::testkit::repo::{Builder, Repo};
    let mut fixture = Repo::with(Builder::new().file("a.txt", "base\n")).unwrap();
    let base = fixture.base().to_path_buf();
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
    let repo = relay_core::fs::canonical(fixture.app()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let gestion = relay_core::fs::canonical(&gestion).unwrap();
    let root = gestion.join("inbox");
    let main_sha = fixture.head().to_string();
    fixture.git(&["checkout", "-q", "-b", &rama()]).unwrap();
    fixture.write("b.txt", "pr work\n").unwrap();
    let pr_sha = fixture.commit("pr commit").unwrap();
    if push_pr {
        fixture.git(&["push", "-q", "origin", &rama()]).unwrap();
    }
    fixture.git(&["checkout", "-q", "main"]).unwrap();
    fixture.git(&["branch", "-D", &rama()]).unwrap();
    // The project points at this mailbox, as `lanzador_encolar`'s world
    // does (written after the branch dance so no checkout removes it).
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    std::fs::write(
        repo.join(".agent-relay/local.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    let prompt = gestion.join(format!("{TICKET}.md"));
    std::fs::write(&prompt, format!("TO: dev {TICKET}\n")).unwrap();
    Mundo {
        _repo: fixture,
        repo,
        root,
        prompt,
        main_sha,
        pr_sha,
    }
}

/// The order's life in `eventos.db`: seeded, launched, delivered, PR
/// registered, then returned — the projection keeps `pr` and the branch.
fn registrar_historia(m: &Mundo) {
    let pid = PedidoId::nuevo(ID.to_string()).unwrap();
    let semilla = ProjectedPedido::nuevo(
        pid.clone(),
        Ticket::nuevo(TICKET.to_string()).unwrap(),
        rama(),
    );
    let mut base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let tx = base
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    relay_log::sembrar(&tx, &semilla, AHORA).unwrap();
    tx.commit().unwrap();
    let intento = IntentoId::nuevo("I-1".to_string()).unwrap();
    let sesion = SesionId::nuevo("ses_1".to_string()).unwrap();
    let actor = Actor::nuevo("PM-x").unwrap();
    let en = Instante::nuevo(AHORA).unwrap();
    let eventos = [
        Evento::Lanzado {
            pedido: pid.clone(),
            intento: intento.clone(),
            base: Sha::nuevo(m.main_sha.clone()).unwrap(),
            rama: rama(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Arrancado {
            pedido: pid.clone(),
            intento: intento.clone(),
            sesion,
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Entregado {
            pedido: pid.clone(),
            intento: intento.clone(),
            head: Sha::nuevo(m.pr_sha.clone()).unwrap(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::ARevision {
            pedido: pid.clone(),
            arbol: ArbolId::nuevo(m.pr_sha.clone()).unwrap(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::PrAbierta {
            pedido: pid.clone(),
            pr: NumeroPr::nuevo(PR).unwrap(),
            head: Sha::nuevo(m.pr_sha.clone()).unwrap(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Devuelto {
            pedido: pid.clone(),
            motivo: "falta evidencia".to_string(),
            actor,
            en,
            cause: None,
        },
    ];
    for (n, evento) in eventos.iter().enumerate() {
        relay_log::registrar(&mut base, evento, &format!("test-rework/{n}"), None).unwrap();
    }
    // The delivered receipt row as the return left it: PR registered,
    // status superseded (the requeue below drops the PR fields).
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.delivery', ?3)",
        rusqlite::params![
            ID,
            json!({"id": ID, "ticket": TICKET, "status": "superseded",
                   "project": m.repo.to_str().unwrap(), "branch": rama(),
                   "commit": m.pr_sha, "pr": PR, "pr_branch": rama(),
                   "pr_head": m.pr_sha, "causa": "revision-calidad"})
            .to_string(),
            AHORA,
        ],
    )
    .unwrap();
    // The launch log line of the first attempt.
    let log = m.root.join(".lanzar/log");
    std::fs::write(
        &log,
        json!({"id": ID, "ticket": TICKET, "branch": rama(),
               "project": m.repo.to_str().unwrap()})
        .to_string()
            + "\n",
    )
    .unwrap();
}

/// Requeues the order through the real launcher path (same id, fresh
/// queue document without the PR fields) and returns the queue entry.
fn reencolar(m: &Mundo) -> Value {
    let q = Pedido {
        root: &m.root,
        ticket: TICKET,
        prompt: m.prompt.to_str().unwrap(),
        sender: None,
        retry: true,
        cause: Some("revision-calidad"),
        retry_sha: None,
        project: Some(m.repo.to_str().unwrap()),
        harness: None,
        modelo: None,
        rework: Some(ID),
    };
    let id = encolar(&q, &Down).expect("the real requeue accepts the order");
    assert_eq!(id, ID, "a rework keeps its order's id");
    let entry = relay_log::receipt_at(&m.root, ID).expect("the requeued receipt");
    assert!(
        entry.get("pr").is_none(),
        "the fresh queue document names no PR: {entry}"
    );
    assert_eq!(entry["retry"], json!(true));
    entry
}

/// `reusar` merged into the entry exactly as the real launcher does.
fn entrada_con_rama_pr(m: &Mundo, entry: &Value) -> Value {
    let mut pedido = entry.clone();
    let extra = reusar(&m.root, entry);
    if let (Some(p), Some(e)) = (
        pedido.as_object_mut(),
        extra.as_ref().and_then(Value::as_object),
    ) {
        p.extend(e.clone());
    }
    pedido
}

fn worktree_dir(m: &Mundo) -> PathBuf {
    relay_core::fs::worktrees_root(&m.repo).join(ID)
}

#[test]
fn a_requeued_order_with_a_registered_pr_starts_from_the_pr_head_without_a_local_worktree() {
    let m = mundo(true);
    registrar_historia(&m);
    assert!(
        GitCli
            .correr(
                &m.repo,
                &["rev-parse", "--verify", &format!("refs/heads/{}", rama())]
            )
            .is_err(),
        "no local branch: only origin keeps the PR head"
    );
    let entry = reencolar(&m);
    // The PR and branch come from the projection.
    let extra = reusar(&m.root, &entry).expect("the retry inherits the registered PR");
    assert_eq!(extra["rama_pr"], json!(rama()));
    assert_eq!(extra["pr_retry"], json!(PR));
    let entrada = entrada_con_rama_pr(&m, &entry);
    let marca = preparar(&GitCli, &Checks, &m.root, &m.repo, &entrada)
        .expect("prepares on the remote PR head");
    assert_eq!(marca["branch"], json!(rama()));
    assert_eq!(marca["base"], json!(m.pr_sha));
    let dir = worktree_dir(&m);
    assert_eq!(
        git(&dir, &["rev-parse", "HEAD"]),
        m.pr_sha,
        "HEAD is the PR commit"
    );
    assert_ne!(m.pr_sha, m.main_sha);
    // With the worktree present it is reused as-is.
    let otra = preparar(&GitCli, &Checks, &m.root, &m.repo, &entrada).unwrap();
    assert_eq!(otra["directory"], marca["directory"]);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), m.pr_sha);
}

#[test]
fn an_order_without_a_pr_starts_from_main() {
    let m = mundo(true);
    let entry = reencolar(&m);
    assert!(
        reusar(&m.root, &entry).is_none(),
        "no registered PR anywhere: nothing to inherit"
    );
    let marca = preparar(&GitCli, &Checks, &m.root, &m.repo, &entry).unwrap();
    assert_eq!(marca["branch"], json!(rama()));
    assert_eq!(marca["base"], json!(m.main_sha));
    assert_eq!(git(&worktree_dir(&m), &["rev-parse", "HEAD"]), m.main_sha);
}

#[test]
fn a_registered_pr_with_branch_absent_everywhere_fails_loudly_without_a_worktree() {
    let m = mundo(false);
    registrar_historia(&m);
    assert!(
        GitCli
            .correr(
                &m.repo,
                &["rev-parse", "--verify", &format!("refs/heads/{}", rama())]
            )
            .is_err(),
        "the local branch is gone"
    );
    assert!(
        GitCli
            .correr(
                &m.repo,
                &[
                    "rev-parse",
                    "--verify",
                    &format!("refs/remotes/origin/{}", rama())
                ]
            )
            .is_err(),
        "and origin never had it"
    );
    let entry = reencolar(&m);
    let entrada = entrada_con_rama_pr(&m, &entry);
    assert_eq!(
        entrada["rama_pr"],
        json!(rama()),
        "the projection lends the branch"
    );
    let err = preparar(&GitCli, &Checks, &m.root, &m.repo, &entrada)
        .expect_err("a PR branch absent everywhere must fail, never fall back to main");
    assert!(err.contains(&rama()), "names the branch: {err}");
    assert!(
        err.contains("does not exist locally or on origin"),
        "says where it was looked for: {err}"
    );
    assert!(!worktree_dir(&m).exists(), "no worktree was created");
}
