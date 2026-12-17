//! Preview wait (PREVIEW-LISTA-AVISA): the PO learns when the PR preview
//! is ready. Covers the five §3 behaviors (notify-once with URL, failed
//! notifies, sin_estado stores nothing, changed head stays silent, 60 s
//! cadence on the injected clock) plus the 2 h cap.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_core::GitHub;
use relay_engine::daemon::Avisar;
use relay_engine::lanzamiento::ubicacion;
use relay_engine::preview_espera;
use relay_engine::registro_completar::{completar, Completar};
use relay_git::arbol::GitCli;
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Recorded PO notices: `(po, ticket, event, text)`.
#[derive(Default)]
struct Graba {
    avisos: Vec<(String, String, String, String)>,
}

impl Avisar for Graba {
    fn avisar(
        &mut self,
        _raiz: &Path,
        po: &str,
        ticket: &str,
        evento: Option<&str>,
        texto: &str,
        _cuando: &str,
    ) {
        self.avisos.push((
            po.to_string(),
            ticket.to_string(),
            evento.unwrap_or("").to_string(),
            texto.to_string(),
        ));
    }
}

/// Forge double counting the deploy-status polls, plus every API call.
struct Cuenta {
    inner: FalsoGitHub,
    consultas: Cell<usize>,
    todas: Cell<usize>,
}

impl Cuenta {
    fn nueva(inner: FalsoGitHub) -> Self {
        Self {
            inner,
            consultas: Cell::new(0),
            todas: Cell::new(0),
        }
    }
}

impl GitHub for Cuenta {
    fn repo_visto(&self, repo: &str) -> Result<String, String> {
        self.inner.repo_visto(repo)
    }
    fn nombre_forja(&self, repo: &str) -> Result<String, String> {
        self.inner.nombre_forja(repo)
    }
    fn api(&self, repo: &str, ruta: &str) -> Result<String, String> {
        self.todas.set(self.todas.get() + 1);
        if ruta.contains("statuses") {
            self.consultas.set(self.consultas.get() + 1);
        }
        self.inner.api(repo, ruta)
    }
    fn crear_pr(
        &mut self,
        repo: &str,
        base: &str,
        head: &str,
        titulo: &str,
        cuerpo: &str,
    ) -> Result<u64, String> {
        self.inner.crear_pr(repo, base, head, titulo, cuerpo)
    }
    fn cerrar_pr(&mut self, repo: &str, numero: u64, comentario: &str) -> Result<(), String> {
        self.inner.cerrar_pr(repo, numero, comentario)
    }
    fn pr_view(&self, repo: &str, number: u64) -> Result<String, String> {
        self.inner.pr_view(repo, number)
    }
    fn comentar(&self, repo: &str, numero: u64, texto: &str) -> Result<(), String> {
        self.inner.comentar(repo, numero, texto)
    }
}

const ID: &str = "T-1--PM-x--1";
const CUANDO: &str = "2026-12-09 12:00 +0000";

struct Espera {
    _d: tempfile::TempDir,
    root: PathBuf,
}

fn recibo(id: &str, pr: u64, head: &str, espera: Option<Value>) -> Value {
    let mut r = json!({"id": id, "project": "/fake/app", "pr": pr, "pr_head": head,
                       "status": "delivered", "commit": head});
    if let Some(e) = espera {
        r["preview_wait"] = e;
    }
    r
}

fn espera(sha: &str, since: i64, ultimo: i64) -> Value {
    json!({"sha": sha, "since": since, "ultimo": ultimo})
}

fn inbox_con(recibo: &Value) -> Espera {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("gestion").join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let id = recibo.get("id").and_then(Value::as_str).unwrap();
    std::fs::write(
        root.join(".lanzar").join(format!("{id}.delivery")),
        recibo.to_string(),
    )
    .unwrap();
    Espera { _d: d, root }
}

fn leido(e: &Espera) -> Value {
    // FUENTE-UNICA-R4: row first (batch gap-fill), staged file only when
    // nothing was projected yet.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&e.root));
    if let Ok(pid) = relay_core::ids::PedidoId::nuevo(ID) {
        if let Ok(docs) = relay_log::mostrar_recibos(base.as_ref(), &e.root, &[pid]) {
            if let Some(Some(v)) = docs.get(ID) {
                return v.clone();
            }
        }
    }
    serde_json::from_str(
        &std::fs::read_to_string(e.root.join(".lanzar").join(format!("{ID}.delivery"))).unwrap(),
    )
    .unwrap()
}

fn pr_json(head: &str, estado: &str) -> String {
    format!(
        "{{\"number\":7,\"state\":\"{estado}\",\"title\":\"T-1\",\
         \"html_url\":\"https://github.com/o/r/pull/7\",\
         \"base\":{{\"ref\":\"main\",\"repo\":{{\"full_name\":\"o/r\"}}}},\
         \"head\":{{\"ref\":\"dev/T-1\",\"sha\":\"{head}\",\"repo\":{{\"full_name\":\"o/r\"}}}}}}"
    )
}

fn forja(head: &str, estado_pr: &str, statuses: &str) -> FalsoGitHub {
    FalsoGitHub::default()
        .con("repo visto", Ok("o/r"))
        .con("api repos/o/r/pulls/7", Ok(&pr_json(head, estado_pr)))
        .con(
            &format!("api repos/o/r/commits/{head}/statuses"),
            Ok(statuses),
        )
}

#[test]
fn deployed_notifies_once_with_url() {
    let sha = "a".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &sha, Some(espera(&sha, 1000, 0))));
    let f = forja(
        &sha,
        "open",
        r#"[{"context":"Vercel","state":"success","target_url":"https://prev.example/7"}]"#,
    );
    let mut g = Graba::default();
    let lineas = preview_espera::pasar(&e.root, 2000, CUANDO, &f, &mut g);
    assert_eq!(g.avisos.len(), 1, "{lineas:?}");
    let (po, _, evento, texto) = &g.avisos[0];
    assert_eq!((po.as_str(), evento.as_str()), ("PO", "preview-lista"));
    assert!(texto.contains("[encargo]"), "{texto}");
    assert!(texto.contains("https://prev.example/7"), "{texto}");
    assert!(texto.contains("--objeto pr:7"), "{texto}");
    assert!(leido(&e).get("preview_wait").is_none(), "wait cleared");
    let silencio = preview_espera::pasar(&e.root, 2100, CUANDO, &f, &mut g);
    assert!(silencio.is_empty(), "{silencio:?}");
    assert_eq!(g.avisos.len(), 1, "exactly once");
}

#[test]
fn failed_notifies() {
    let sha = "a".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &sha, Some(espera(&sha, 1000, 0))));
    let f = forja(
        &sha,
        "open",
        r#"[{"context":"Vercel","state":"failure","description":"Build failed","target_url":"https://prev.example/7"}]"#,
    );
    let mut g = Graba::default();
    let lineas = preview_espera::pasar(&e.root, 2000, CUANDO, &f, &mut g);
    assert_eq!(g.avisos.len(), 1, "{lineas:?}");
    assert!(g.avisos[0].3.contains("[encargo]"), "{:?}", g.avisos[0].3);
    assert!(
        g.avisos[0].3.contains("--objeto pr:7"),
        "{:?}",
        g.avisos[0].3
    );
    assert!(leido(&e).get("preview_wait").is_none(), "wait cleared");
}

#[test]
fn changed_head_replaces_silently() {
    let viejo = "a".repeat(40);
    let nuevo = "b".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &viejo, Some(espera(&viejo, 1000, 1000))));
    let f = Cuenta::nueva(forja(&nuevo, "open", "[]"));
    let mut g = Graba::default();
    let lineas = preview_espera::pasar(&e.root, 2000, CUANDO, &f, &mut g);
    assert!(
        g.avisos.is_empty(),
        "no notice for the old head: {lineas:?}"
    );
    assert_eq!(f.consultas.get(), 0, "the old head is never polled");
    assert_eq!(leido(&e)["preview_wait"]["sha"], json!(nuevo));
}

#[test]
fn closed_pr_clears_silently() {
    let sha = "a".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &sha, Some(espera(&sha, 1000, 1000))));
    let f = forja(&sha, "closed", "[]");
    let mut g = Graba::default();
    let lineas = preview_espera::pasar(&e.root, 2000, CUANDO, &f, &mut g);
    assert!(g.avisos.is_empty(), "no notice on close: {lineas:?}");
    assert!(leido(&e).get("preview_wait").is_none(), "wait cleared");
}

#[test]
fn cadence_honors_sixty_seconds() {
    let sha = "a".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &sha, Some(espera(&sha, 1000, 1000))));
    let statuses = r#"[{"context":"Vercel","state":"pending"}]"#;
    let f = Cuenta::nueva(forja(&sha, "open", statuses));
    let mut g = Graba::default();
    preview_espera::pasar(&e.root, 1030, CUANDO, &f, &mut g);
    assert_eq!(f.consultas.get(), 0, "no poll within 60 s");
    assert!(g.avisos.is_empty());
    assert_eq!(leido(&e)["preview_wait"]["ultimo"], json!(1000));
    preview_espera::pasar(&e.root, 1061, CUANDO, &f, &mut g);
    assert_eq!(f.consultas.get(), 1, "one poll after 60 s");
    assert!(g.avisos.is_empty(), "still pending: no notice");
    assert_eq!(leido(&e)["preview_wait"]["ultimo"], json!(1061));
}

#[test]
fn cadence_skips_the_head_lookup_too() {
    let sha = "a".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &sha, Some(espera(&sha, 1000, 1000))));
    // The PR is already closed, but the pass is inside the cadence window:
    // no GitHub call happens and the wait is kept for the next pass.
    let f = Cuenta::nueva(forja(&sha, "closed", "[]"));
    let mut g = Graba::default();
    let silencio = preview_espera::pasar(&e.root, 1030, CUANDO, &f, &mut g);
    assert!(silencio.is_empty(), "{silencio:?}");
    assert_eq!(f.todas.get(), 0, "no head lookup within 60 s");
    assert!(g.avisos.is_empty());
    assert!(
        leido(&e).get("preview_wait").is_some(),
        "the wait survives to the next pass"
    );
    // Past the cadence the close is still noticed and cleared silently.
    let lineas = preview_espera::pasar(&e.root, 1061, CUANDO, &f, &mut g);
    assert!(g.avisos.is_empty(), "no notice on close: {lineas:?}");
    assert!(leido(&e).get("preview_wait").is_none(), "wait cleared");
}

#[test]
fn a_new_head_is_noticed_after_the_cadence_window() {
    let viejo = "a".repeat(40);
    let nuevo = "b".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &viejo, Some(espera(&viejo, 1000, 1000))));
    let f = Cuenta::nueva(forja(&nuevo, "open", "[]"));
    let mut g = Graba::default();
    // Inside the window nothing is asked and the wait keeps the old head.
    assert!(preview_espera::pasar(&e.root, 1030, CUANDO, &f, &mut g).is_empty());
    assert_eq!(f.todas.get(), 0, "no lookup within 60 s");
    assert_eq!(leido(&e)["preview_wait"]["sha"], json!(viejo));
    // Past it the lookup runs, the wait restarts on the new head with no
    // poll due (`ultimo = 0`), so the next pass polls that head, silently.
    let lineas = preview_espera::pasar(&e.root, 1061, CUANDO, &f, &mut g);
    assert_eq!(f.todas.get(), 1, "one head lookup after 60 s");
    assert!(
        lineas.iter().any(|l| l.contains("nuevo head")),
        "{lineas:?}"
    );
    assert_eq!(leido(&e)["preview_wait"]["sha"], json!(nuevo));
    assert_eq!(leido(&e)["preview_wait"]["ultimo"], json!(0));
    assert!(g.avisos.is_empty(), "no notice for a head change");
}

#[test]
fn wait_cap_sends_bloqueo_once() {
    let sha = "a".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &sha, Some(espera(&sha, 0, 0))));
    let f = forja(&sha, "open", r#"[{"context":"Vercel","state":"pending"}]"#);
    let mut g = Graba::default();
    let lineas = preview_espera::pasar(&e.root, 7200, CUANDO, &f, &mut g);
    assert_eq!(g.avisos.len(), 1, "{lineas:?}");
    assert!(g.avisos[0].3.contains("[bloqueo]"), "{:?}", g.avisos[0].3);
    assert!(
        g.avisos[0].3.contains("--objeto pr:7"),
        "{:?}",
        g.avisos[0].3
    );
    assert!(leido(&e).get("preview_wait").is_none(), "wait cleared");
    let silencio = preview_espera::pasar(&e.root, 7300, CUANDO, &f, &mut g);
    assert!(silencio.is_empty(), "{silencio:?}");
    assert_eq!(g.avisos.len(), 1, "exactly once");
}

struct Mundo;

impl relay_avisos::envio::Entorno for Mundo {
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
        "2026-12-09T12:00:00-03:00".to_string()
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
    head: String,
    data: Value,
}

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let project = relay_core::fs::canonical(d.path()).unwrap().join("app");
    let root = project.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(project.join(".gitignore"), "inbox/\n").unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let base = git(&project, &["rev-parse", "HEAD"]);
    std::fs::write(project.join("b.txt"), "dos\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    let (dir, rama) = ubicacion(&project, ID);
    let lanz = json!({"id": ID, "project": project, "branch": rama, "base": base,
                      "directory": dir, "pm": "PM-x"});
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let data = json!({"id": ID, "project": project, "branch": rama, "base": base,
                      "directory": dir, "status": "delivered", "commit": head});
    std::fs::write(
        root.join(format!(".lanzar/{ID}.delivery")),
        data.to_string(),
    )
    .unwrap();
    Caso {
        _d: d,
        root,
        head,
        data,
    }
}

fn observado(head: &str) -> Map<String, Value> {
    json!({"pr": 7, "pr_head": head, "pr_repo": "o/r", "pr_branch": format!("dev/{ID}")})
        .as_object()
        .cloned()
        .unwrap()
}

fn registrar(c: &Caso, statuses: &str) -> Value {
    let obs = observado(&c.head);
    let f = FalsoGitHub::default().con("repo visto", Ok("o/r")).con(
        &format!("api repos/o/r/commits/{}/statuses", c.head),
        Ok(statuses),
    );
    completar(&Completar {
        root: &c.root,
        request_id: ID,
        pr: 7,
        observado: &obs,
        data: &c.data,
        reciente_head: &c.head,
        base: Some("b4se"),
        cupo: json!({"estado": "ok"}),
        cambia_matriz: false,
        excepcion: None,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &Mundo,
    })
    .unwrap()
}

#[test]
fn registration_stores_wait_when_pending() {
    let c = caso();
    let r = registrar(&c, r#"[{"context":"Vercel","state":"pending"}]"#);
    assert_eq!(r["preview_wait"]["sha"], json!(c.head));
    assert_eq!(r["preview_wait"]["since"], json!(1000));
}

#[test]
fn registration_without_deploy_stores_nothing() {
    let c = caso();
    let r = registrar(&c, "[]");
    assert!(
        r.get("preview_wait").is_none(),
        "sin_estado stores nothing: {r}"
    );
}

/// FUENTE-UNICA-R3 item 7: a receipt that lives only as a base row (no
/// projected file) still resolves its preview wait through the single
/// relay-log enumeration; clearing the wait writes file and row together.
#[test]
fn db_only_receipt_resolves_its_preview_wait() {
    let sha = "a".repeat(40);
    let e = inbox_con(&recibo(ID, 7, &sha, Some(espera(&sha, 1000, 0))));
    let mut base = relay_log::conectar(&relay_log::ruta_db(&e.root)).unwrap();
    let mut datos = recibo(ID, 7, &sha, Some(espera(&sha, 1000, 0)));
    datos["_ruta"] = json!(e
        .root
        .join(".lanzar")
        .join(format!("{ID}.delivery"))
        .display()
        .to_string());
    relay_log::importar_recibo(
        &mut base,
        &e.root,
        &relay_core::ids::PedidoId::nuevo(ID).unwrap(),
        &datos,
        "2026-12-09T00:00:00Z",
        "dev-test",
        "fuente-unica-r3-preview",
    )
    .unwrap();
    drop(base);
    let _ = std::fs::remove_file(e.root.join(".lanzar").join(format!("{ID}.delivery"))); // R4: no file written

    let f = forja(
        &sha,
        "open",
        r#"[{"context":"Vercel","state":"success","target_url":"https://prev.example/7"}]"#,
    );
    let mut g = Graba::default();
    let lineas = preview_espera::pasar(&e.root, 2000, CUANDO, &f, &mut g);
    assert_eq!(g.avisos.len(), 1, "{lineas:?}");
    assert!(
        g.avisos[0].3.contains("preview desplegado"),
        "{:?}",
        g.avisos
    );
    assert!(
        leido(&e).get("preview_wait").is_none(),
        "the wait cleared in file and row together"
    );
}

/// FUENTE-UNICA-R3 item 7: a base-final receipt (`discarded`, canonical
/// spelling) never polls its preview: the wait is moot.
#[test]
fn db_only_final_receipt_never_polls() {
    let sha = "a".repeat(40);
    let mut r = recibo(ID, 7, &sha, Some(espera(&sha, 1000, 0)));
    r["status"] = json!("discarded");
    let e = inbox_con(&r);
    let mut base = relay_log::conectar(&relay_log::ruta_db(&e.root)).unwrap();
    let mut datos = r.clone();
    datos["_ruta"] = json!(e
        .root
        .join(".lanzar")
        .join(format!("{ID}.delivery"))
        .display()
        .to_string());
    relay_log::importar_recibo(
        &mut base,
        &e.root,
        &relay_core::ids::PedidoId::nuevo(ID).unwrap(),
        &datos,
        "2026-12-09T00:00:00Z",
        "dev-test",
        "fuente-unica-r3-preview-final",
    )
    .unwrap();
    drop(base);
    let _ = std::fs::remove_file(e.root.join(".lanzar").join(format!("{ID}.delivery"))); // R4: no file written

    let f = Cuenta::nueva(forja(
        &sha,
        "open",
        r#"[{"context":"Vercel","state":"success","target_url":"https://prev.example/7"}]"#,
    ));
    let mut g = Graba::default();
    let lineas = preview_espera::pasar(&e.root, 2000, CUANDO, &f, &mut g);
    assert!(lineas.is_empty(), "{lineas:?}");
    assert!(g.avisos.is_empty(), "{:?}", g.avisos);
    assert_eq!(f.consultas.get(), 0, "a final receipt never polls");
}
