//! RETRY-DESDE-TRABAJANDO: `lanzar --retry` replaces a predecessor in any
//! state, when no live dev holds it. A predecessor that never delivered
//! (`Encolado`, `Trabajando`, `Detenido`, `Caido`) lands as `Descartado`;
//! one that delivered (`Entregado`, `EnRevision`, `PrAbierta`) lands as
//! `Devuelto` (`superseded`). `superseded_by` and `causa` stay in the payload
//! in both cases, the new request is enqueued, and `antecesores` still
//! follows the pointer to a `Descartado` predecessor.
//!
//! RETRY-CON-DEV-VIVO: liveness is the fail-closed `sesion_viva` the motor
//! uses for `sin-dev-vivo`, not the fixed port. A predecessor with a live
//! (or unanswerable) session refuses the retry instead of being discarded
//! (see `lanzador_encolar::retry_refuses_under_a_live_dev_without_discarding`).
//! These cases seed session-less predecessors — the dead-dev shape — plus
//! one idle-session log line a harness reports as stopped; their landings
//! are unchanged.

#![allow(clippy::unwrap_used)]

use relay_engine::lanzador::encolar::{encolar, Pedido, Puerto};
use relay_engine_motor::registro_completar::antecesores;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

struct PuertoFijo(Option<bool>);

impl Puerto for PuertoFijo {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        self.0
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        None
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

struct Mundo {
    _d: tempfile::TempDir,
    project: PathBuf,
    root: PathBuf,
    prompt: PathBuf,
    base: String,
}

fn git(project: &Path, args: &[&str]) {
    let o = Command::new("git")
        .arg("-C")
        .arg(project)
        .args(args)
        .status()
        .unwrap();
    assert!(o.success());
}

fn cabeza(project: &Path) -> String {
    let o = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(project)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn mundo() -> Mundo {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let (project, gestion) = (base.join("app"), base.join("gestion"));
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&project)
        .status()
        .unwrap();
    git(&project, &["config", "user.email", "t@t.t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(project.join("f.txt"), "hola\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    std::fs::write(
        project.join(".agent-relay/local.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(
        root.join(".pm-sessions.json"),
        json!({"PM-x": {"session": "ses_pm"}}).to_string(),
    )
    .unwrap();
    let prompt = gestion.join("T-1.md");
    std::fs::write(&prompt, "TO: dev T-1\n").unwrap();
    Mundo {
        base: cabeza(&project),
        _d: d,
        project,
        root,
        prompt,
    }
}

fn pedido(m: &Mundo) -> Pedido<'_> {
    Pedido {
        root: &m.root,
        ticket: "T-1",
        prompt: m.prompt.to_str().unwrap(),
        sender: None,
        retry: true,
        cause: Some("rojo-dev"),
        retry_sha: None,
        project: m.project.to_str(),
        harness: None,
        modelo: None,
        rework: None,
    }
}

fn anotar_log(m: &Mundo, entrada: Value) {
    let ruta = m.root.join(".lanzar/log");
    let previo = std::fs::read_to_string(&ruta).unwrap_or_default();
    std::fs::write(&ruta, format!("{previo}{entrada}\n")).unwrap();
}

/// Seeds the typed projection (and receipt row) of a launched predecessor
/// from its legacy document, as the importer would. Without a session: the
/// dead-dev shape (RETRY-CON-DEV-VIVO refuses the retry while a session is
/// live, so a replaced predecessor carries none).
fn semilla(m: &Mundo, pid: &str, status: &str, extra: Value) -> Value {
    let mut doc = json!({
        "id": pid, "ticket": "T-1", "pm": "PM-x", "project": m.project,
        "branch": format!("dev/{pid}"), "base": m.base,
        "status": status,
    });
    doc.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let pid_t = relay_core::ids::PedidoId::nuevo(pid).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    relay_log::importar_recibo(
        &mut base,
        &m.root,
        &pid_t,
        &doc,
        "2026-12-01T12:00:00-03:00",
        "lanzar",
        &format!("test.semilla/{pid}"),
    )
    .unwrap();
    doc
}

/// Removes rescue fields from the stored receipt row (the typed projection
/// seeded from them stays): the relaunch supersedes only predecessors with
/// nothing to rescue, and the receipt is what the rescue probe reads.
fn quitar_campos(m: &Mundo, pid: &str, campos: &[&str]) {
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let texto: String = base
        .query_row("SELECT datos FROM recibos WHERE id = ?1", [pid], |f| {
            f.get(0)
        })
        .unwrap();
    let mut doc: Value = serde_json::from_str(&texto).unwrap();
    for campo in campos {
        doc.as_object_mut().unwrap().remove(*campo);
    }
    base.execute(
        "UPDATE recibos SET datos = ?1 WHERE id = ?2",
        [doc.to_string(), pid.to_string()],
    )
    .unwrap();
}

/// Current receipt document of `id` (table row, like the engine readers).
fn fila(root: &Path, id: &str) -> Value {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let docs = relay_log::mostrar_recibos(base.as_ref(), root, &[pid]).unwrap();
    docs.get(id).cloned().flatten().unwrap()
}

/// `lanzar --retry` over `pid`: accepted, the predecessor lands in the
/// expected state keeping `superseded_by`/`causa`, the new request is
/// enqueued, and `antecesores` still finds the predecessor (the new id has
/// no launch-log record yet, so only the `superseded_by` pointer can find
/// it).
fn correr(m: &Mundo, pid: &str, puerto: &PuertoFijo, esperado: &str) -> String {
    let nuevo = encolar(&pedido(m), puerto).unwrap();
    assert_ne!(nuevo, pid);
    let recibo = fila(&m.root, pid);
    assert_eq!(recibo["status"], esperado, "{recibo}");
    assert_eq!(recibo["superseded_by"], json!(nuevo), "{recibo}");
    assert_eq!(recibo["causa"], "rojo-dev", "{recibo}");
    assert_eq!(fila(&m.root, &nuevo)["status"], "encolado");
    assert!(
        antecesores(&m.root, &nuevo).contains(&pid.to_string()),
        "antecedentes de {nuevo}: {:?}",
        antecesores(&m.root, &nuevo)
    );
    nuevo
}

const PID: &str = "T-1--PM-x--20261201000000-1";

/// `Encolado` that never launched: a launch record without session or
/// receipt (M-2933). A queued entry with a receipt is the open request
/// `abierto` protects, so this is the reachable shape of the state.
#[test]
fn retry_sobre_encolado_nunca_lanzado() {
    let m = mundo();
    anotar_log(&m, json!({"id": PID, "ticket": "T-1", "pm": "PM-x"}));
    correr(&m, PID, &PuertoFijo(None), "descartado");
}

/// The reported case: the dev launched (receipt `lanzado`) then stopped
/// at a STOP; the harness reports the session stopped, so no live dev
/// holds the ticket and the relaunch discards it. Legacy gap shape (live
/// `.delivery` file, no table row yet): a projected `lanzado` row would
/// answer the queue as open before the harness is asked. A live (or
/// unanswerable) session refuses instead (RETRY-CON-DEV-VIVO, covered in
/// `lanzador_encolar`).
#[test]
fn retry_sobre_trabajando_detendido_en_un_stop() {
    let m = mundo();
    std::fs::write(
        m.root.join(".lanzar/log"),
        json!({"id": PID, "ticket": "T-1", "session": "ses-importada"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        m.root.join(format!(".lanzar/{PID}.delivery")),
        json!({"id": PID, "status": "lanzado"}).to_string(),
    )
    .unwrap();
    correr(&m, PID, &PuertoFijo(Some(false)), "descartado");
}

#[test]
fn retry_sobre_detenido_bloqueado() {
    let m = mundo();
    std::fs::write(
        m.root.join(format!(".lanzar/{PID}.json.blocked")),
        json!({"id": PID, "ticket": "T-1", "pm": "PM-x", "status": "blocked"}).to_string(),
    )
    .unwrap();
    correr(&m, PID, &PuertoFijo(None), "descartado");
}

#[test]
fn retry_sobre_caido() {
    let m = mundo();
    semilla(&m, PID, "sin_entrega", json!({}));
    anotar_log(&m, json!({"id": PID, "ticket": "T-1"}));
    correr(&m, PID, &PuertoFijo(None), "descartado");
}

#[test]
fn retry_sobre_entregado() {
    let m = mundo();
    // No `commit` in the receipt: a delivered head is work to rescue, and
    // the relaunch keeps those predecessors instead of replacing them.
    semilla(&m, PID, "entregado", json!({}));
    anotar_log(&m, json!({"id": PID, "ticket": "T-1"}));
    correr(&m, PID, &PuertoFijo(None), "superseded");
}

#[test]
fn retry_sobre_en_revision() {
    let m = mundo();
    semilla(&m, PID, "verified", json!({}));
    anotar_log(&m, json!({"id": PID, "ticket": "T-1"}));
    correr(&m, PID, &PuertoFijo(None), "superseded");
}

#[test]
fn retry_sobre_pr_abierta() {
    let m = mundo();
    semilla(&m, PID, "entregado", json!({"pr": 7, "pr_head": m.base}));
    quitar_campos(&m, PID, &["pr", "pr_head", "commit"]);
    anotar_log(&m, json!({"id": PID, "ticket": "T-1"}));
    correr(&m, PID, &PuertoFijo(None), "superseded");
}

/// ENTREGA-LIBERA-TARGET: a `--retry` relaunch over a delivered predecessor
/// frees its declared `target/` in the same effect (`on_superseded` is the
/// terminal effect, so the worktree retirement itself stays covered by the
/// `on_terminal` guards).
#[test]
fn retry_sobre_entregado_libera_target() {
    let m = mundo();
    let gestion = m.root.parent().unwrap().to_path_buf();
    std::fs::write(
        m.project.join(".agent-relay").join("proyecto.toml"),
        format!(
            "gestion = '{}'\n[resources]\nbuild_dirs = [\"target\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    // A real registered worktree at the managed location, clean except for
    // untracked build output; its branch sits at the launch base.
    let dir = m
        .project
        .parent()
        .unwrap()
        .join(".scrum-worktrees")
        .join("app")
        .join(PID);
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    git(
        &m.project,
        &[
            "worktree",
            "add",
            dir.to_str().unwrap(),
            "-b",
            &format!("dev/{PID}"),
        ],
    );
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::write(dir.join("target").join("blob.o"), b"output").unwrap();
    // A delivered receipt with no session anywhere (neither the row nor the
    // log line carries one): the dev is dead, so the effect must act.
    let doc = json!({
        "id": PID, "ticket": "T-1", "pm": "PM-x", "project": m.project,
        "branch": format!("dev/{PID}"), "base": m.base, "status": "entregado",
    });
    let pid_t = relay_core::ids::PedidoId::nuevo(PID).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    relay_log::importar_recibo(
        &mut base,
        &m.root,
        &pid_t,
        &doc,
        "2026-12-01T12:00:00-03:00",
        "lanzar",
        "test.libera-target/sin-sesion",
    )
    .unwrap();
    // A dead dev: the launch record carries no session.
    anotar_log(
        &m,
        json!({"id": PID, "ticket": "T-1", "pm": "PM-x", "project": m.project,
               "branch": format!("dev/{PID}"), "base": m.base,
               "directory": dir}),
    );
    let nuevo = encolar(&pedido(&m), &PuertoFijo(None)).unwrap();
    let recibo = fila(&m.root, PID);
    assert_eq!(recibo["status"], "superseded", "{recibo}");
    assert_eq!(recibo["superseded_by"], json!(nuevo), "{recibo}");
    assert!(!dir.join("target").exists(), "declared build output goes");
}

/// CAUSA-DESCARTE-SEPARADA: un retry sin SHA hereda la punta del intento
/// anterior (`dev/<id>`), también cuando una detención conservó la rama, en
/// vez de partir de origin/main.
#[test]
fn retry_hereda_la_punta_del_intento_anterior() {
    let m = mundo();
    let wt = m.project.parent().unwrap().join("wt-intento");
    git(
        &m.project,
        &[
            "worktree",
            "add",
            "-q",
            wt.to_str().unwrap(),
            "-b",
            &format!("dev/{PID}"),
        ],
    );
    std::fs::write(wt.join("paso.txt"), "avance\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-qm", "avance"]);
    let punta = cabeza(&wt);
    assert_ne!(punta, m.base);
    semilla(&m, PID, "descartado", json!({}));
    anotar_log(&m, json!({"id": PID, "ticket": "T-1"}));
    let nuevo = encolar(&pedido(&m), &PuertoFijo(None)).unwrap();
    assert_eq!(fila(&m.root, &nuevo)["retry_sha"], json!(punta));
}

/// Worktree of a delivered predecessor at `dev/<PID>`, with one commit over
/// the base; answers its tip.
fn intento_con_commit(m: &Mundo, nombre: &str) -> (PathBuf, String) {
    let wt = m.project.parent().unwrap().join(nombre);
    git(
        &m.project,
        &[
            "worktree",
            "add",
            "-q",
            wt.to_str().unwrap(),
            "-b",
            &format!("dev/{PID}-{nombre}"),
        ],
    );
    std::fs::write(wt.join("paso.txt"), "avance\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-qm", "avance"]);
    let punta = cabeza(&wt);
    (wt, punta)
}

/// AVISO-HEAD-VIGENTE (b): a retry that resumes at the predecessor's tip
/// already carries that work: no «work to rescue» notice, and the
/// predecessor is replaced like any other.
#[test]
fn retry_desde_la_punta_no_avisa_rescate() {
    let m = mundo();
    let (wt, punta) = intento_con_commit(&m, "wt-punta");
    semilla(&m, PID, "entregado", json!({"commit": punta}));
    anotar_log(
        &m,
        json!({"id": PID, "ticket": "T-1", "pm": "PM-x", "project": m.project,
               "branch": format!("dev/{PID}"), "base": m.base, "directory": wt}),
    );
    let nuevo = encolar(&pedido(&m), &PuertoFijo(None)).unwrap();
    assert_eq!(fila(&m.root, &nuevo)["retry_sha"], json!(punta));
    assert_eq!(fila(&m.root, PID)["status"], "superseded");
    assert!(
        !m.root.join("PM-x.md").exists(),
        "la punta ya es la base del reintento: no hay nada que rescatar"
    );
}

/// AVISO-HEAD-VIGENTE (b): the old worktree may already be retired; its
/// commit lives in the project, so the tip is still recognised as the
/// retry base and nothing is rescued.
#[test]
fn retry_desde_la_punta_con_worktree_retirado_no_avisa_rescate() {
    let m = mundo();
    let (wt, punta) = intento_con_commit(&m, "wt-ida");
    semilla(&m, PID, "entregado", json!({"commit": punta}));
    anotar_log(
        &m,
        json!({"id": PID, "ticket": "T-1", "pm": "PM-x", "project": m.project,
               "branch": format!("dev/{PID}"), "base": m.base, "directory": wt}),
    );
    git(
        &m.project,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    let nuevo = encolar(&pedido(&m), &PuertoFijo(None)).unwrap();
    assert_eq!(fila(&m.root, &nuevo)["retry_sha"], json!(punta));
    assert_eq!(fila(&m.root, PID)["status"], "superseded");
    assert!(!m.root.join("PM-x.md").exists());
}

/// AVISO-HEAD-VIGENTE (b): the exemption is only for the tip: a dirty
/// worktree is still rescued and noticed.
#[test]
fn retry_desde_la_punta_con_arbol_sucio_conserva_y_avisa() {
    let m = mundo();
    let (wt, punta) = intento_con_commit(&m, "wt-sucia");
    std::fs::write(wt.join("sin-commit.txt"), "trabajo\n").unwrap();
    semilla(&m, PID, "entregado", json!({"commit": punta}));
    anotar_log(
        &m,
        json!({"id": PID, "ticket": "T-1", "pm": "PM-x", "project": m.project,
               "branch": format!("dev/{PID}"), "base": m.base, "directory": wt}),
    );
    encolar(&pedido(&m), &PuertoFijo(None)).unwrap();
    assert_eq!(fila(&m.root, PID)["status"], "entregado");
    // Candado RETIRO-PMS-CODIGO: el aviso de rescate va al buzón del
    // supervisor (`PO` resuelto), nunca a un buzón PM.
    assert!(
        m.root.join("PO.md").exists(),
        "el árbol sucio sigue siendo trabajo por rescatar"
    );
}
