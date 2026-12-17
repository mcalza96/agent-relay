//! DETENER-SESION-SERVICIO: `descartar --detener` stops the dev through the
//! receipt's session (service double, no `opencode run` process), children
//! included; a session that stays busy refuses with «repite»; a relaunch
//! never reuses another request's session; `entregar` refuses a dirty
//! worktree naming the files.
//!
//! The fake `opencode` on `PATH` is the service double: it logs every call,
//! answers `session.interrupt` by recording the session as stopped, and
//! answers `session.active` with the busy list minus the stopped ones (or
//! the full list when `OPENCODE_FAKE_FLIP=0`).
#![allow(clippy::unwrap_used, clippy::expect_used)]
// The fake `opencode` service double is a `#!/bin/sh` script and one test
// spawns `sh -c "exec -a ..."`; Windows has no `sh` (WIN-CI-BLOQUEANTE).
#![cfg(unix)]

use relay_harness::sesion::pids_corrida;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const TICKET: &str = "TK-9";
const SES_DEV: &str = "ses-dev-aaaa";
const SES_HIJA: &str = "ses-hija-bbbb";
const SES_NIETA: &str = "ses-nieta-cccc";

fn correr(dir: &Path, prog: &str, args: &[&str]) -> String {
    let o = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{prog} {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// Fake `opencode` service double on `PATH`, logging to `log` dir.
///
/// With `OPENCODE_FAKE_REACTIVA=1` the double models the delayed resumption
/// without wall-clock races: interrupting `SES_HIJA` reactivates `SES_DEV`
/// only when the post-pause `session.active` read materializes it, and only
/// if the recorded interrupt order put the parent before the child (the
/// child's late result restarting an already-interrupted parent). The ids
/// below mirror the `SES_DEV`/`SES_HIJA` constants of this file.
fn doble_servicio(bin: &Path, log: &Path) {
    let guion = r#"#!/bin/sh
log="${OPENCODE_FAKE_LOG:?}/llamadas.log"
printf '%s\n' "$*" >> "$log"
if [ "$1/$2" = "api/session.interrupt" ]; then
  if [ "${OPENCODE_FAKE_FLIP:-1}" != "0" ]; then
    for a in "$@"; do
      case "$a" in
        sessionID=*) printf '%s\n' "${a#sessionID=}" >> "${OPENCODE_FAKE_LOG}/interrumpidas" ;;
      esac
    done
  fi
  exit 0
fi
if [ "$1/$2" = "api/session.active" ]; then
  if [ "${OPENCODE_FAKE_REACTIVA:-0}" = "1" ]; then
    f="${OPENCODE_FAKE_LOG}/interrumpidas"
    if [ -f "$f" ]; then
      dl=$(grep -n -xF 'ses-dev-aaaa' "$f" | head -n 1 | cut -d: -f1)
      hl=$(grep -n -xF 'ses-hija-bbbb' "$f" | head -n 1 | cut -d: -f1)
      if [ -n "$dl" ] && [ -n "$hl" ] && [ "$dl" -lt "$hl" ]; then
        grep -vxF 'ses-dev-aaaa' "$f" > "$f.tmp" && mv "$f.tmp" "$f"
      fi
    fi
  fi
  pares=""
  for s in ${OPENCODE_FAKE_BUSY:-}; do
    if ! grep -qxF "$s" "${OPENCODE_FAKE_LOG}/interrumpidas" 2>/dev/null; then
      if [ -z "$pares" ]; then pares="\"$s\": {}"; else pares="$pares, \"$s\": {}"; fi
    fi
  done
  printf '{"data": {%s}}\n' "$pares"
  exit 0
fi
exit 0
"#;
    std::fs::write(bin.join("opencode"), guion).unwrap();
    correr(bin, "chmod", &["755", "opencode"]);
    let _ = std::fs::remove_file(log.join("interrumpidas"));
}

struct Mundo {
    _tmp: tempfile::TempDir,
    app: PathBuf,
    root: PathBuf,
    dir: PathBuf,
    tip: String,
    db: PathBuf,
    log: PathBuf,
    bin: PathBuf,
    id: String,
}

impl Mundo {
    /// App checkout with `origin`, the request's worktree on `dev/<id>` with
    /// one commit, launch record and marker (no receipt), plus a service
    /// store with the dev, a child and a grandchild, all busy.
    fn nuevo(id: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = relay_core::fs::canonical(tmp.path()).unwrap();
        let app = base.join("app");
        let root = base.join("gestion").join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        correr(&base, "git", &["init", "-q", "--bare", "origin.git"]);
        let remoto = relay_core::fs::url_git_local(&base.join("origin.git"));
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.test"],
            &["config", "user.name", "T"],
            &["config", "core.hooksPath", "/dev/null"],
            &["remote", "add", "origin", &remoto],
            &["commit", "-q", "--allow-empty", "-m", "base"],
            &["push", "-q", "origin", "main"],
            &["fetch", "-q", "origin"],
        ] {
            correr(&app, "git", args);
        }
        let base_sha = correr(&app, "git", &["rev-parse", "HEAD"]);
        let dir = base.join(".scrum-worktrees").join("app").join(id);
        let rama = format!("dev/{id}");
        let dir_s = dir.to_string_lossy().to_string();
        correr(
            &app,
            "git",
            &["worktree", "add", "-q", "-b", &rama, &dir_s, "main"],
        );
        std::fs::write(dir.join("hecho.txt"), "x").unwrap();
        correr(&dir, "git", &["add", "hecho.txt"]);
        correr(&dir, "git", &["commit", "-q", "-m", "entrega"]);
        let tip = correr(&dir, "git", &["rev-parse", "HEAD"]);
        let entry = json!({"id": id, "project": app, "branch": rama, "base": base_sha,
            "gestion": base.join("gestion"), "directory": dir_s, "session": SES_DEV,
            "harness": "opencode", "ticket": TICKET, "pm": "PM-a"});
        let marcador = json!({"id": id, "project": app, "branch": rama, "base": base_sha,
            "gestion": base.join("gestion"), "directory": dir_s});
        let gitdir = app.join(".git").join("worktrees").join(id);
        std::fs::write(gitdir.join("scrum-dev.json"), marcador.to_string()).unwrap();
        std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
        std::fs::write(
            root.join(".lanzar").join(".aviso-dev"),
            format!("{SES_DEV}\n"),
        )
        .unwrap();
        let db = base.join("opencode.db");
        let con = Connection::open(&db).unwrap();
        con.execute_batch(
            "create table session_v2 (id text primary key, parent_id text, title text, \
              directory text, time_archived integer, time_busy integer, time_idle integer);",
        )
        .unwrap();
        for (sid, parent) in [
            (SES_DEV, None),
            (SES_HIJA, Some(SES_DEV)),
            (SES_NIETA, Some(SES_HIJA)),
        ] {
            con.execute(
                "insert into session_v2 (id, parent_id, title, time_busy, time_idle) \
                  values (?1, ?2, ?3, 30, 20)",
                rusqlite::params![sid, parent, format!("dev {TICKET} [{id}]")],
            )
            .unwrap();
        }
        let log = base.join("fake-log");
        let bin = base.join("fake-bin");
        std::fs::create_dir_all(&log).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        doble_servicio(&bin, &log);
        Mundo {
            _tmp: tmp,
            app,
            root,
            dir,
            tip,
            db,
            log,
            bin,
            id: id.to_string(),
        }
    }

    fn entorno(&self, busy: &str, flip: &str) -> HashMap<String, String> {
        let ruta = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        HashMap::from([
            ("PATH".to_string(), ruta),
            (
                "OPENCODE_DB".to_string(),
                self.db.to_string_lossy().to_string(),
            ),
            (
                "OPENCODE_FAKE_LOG".to_string(),
                self.log.to_string_lossy().to_string(),
            ),
            ("OPENCODE_FAKE_BUSY".to_string(), busy.to_string()),
            ("OPENCODE_FAKE_FLIP".to_string(), flip.to_string()),
            ("OPENCODE_FAKE_REACTIVA".to_string(), "0".to_string()),
            (
                "SCRUM_GESTION".to_string(),
                self.root.parent().unwrap().to_string_lossy().to_string(),
            ),
        ])
    }

    fn entorno_reactiva(&self, busy: &str) -> HashMap<String, String> {
        let mut env = self.entorno(busy, "1");
        env.insert("OPENCODE_FAKE_REACTIVA".to_string(), "1".to_string());
        env
    }

    fn relay(
        &self,
        args: &[&str],
        cwd: &Path,
        env: &HashMap<String, String>,
    ) -> (i32, String, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_relay"));
        cmd.current_dir(cwd).args(args);
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.env_remove("AGENT_RELAY_BUZON");
        // A HOME of its own: with the real `~/.local/state/opencode/
        // service.json`, relay talks to the live service over HTTP (#2008)
        // and the fake `opencode` on PATH is never called.
        cmd.env("HOME", self.log.join("home"));
        let o = cmd.output().unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    }

    fn llamadas(&self) -> String {
        std::fs::read_to_string(self.log.join("llamadas.log")).unwrap_or_default()
    }

    /// A green `completa` book row for `tree`, like a merged gate would leave.
    fn evidencia_verde(&self, tree: &str, sha: &str) {
        let fila = json!({"proyecto": "app", "tree": tree, "resultado": "ok",
            "modo": "completa", "sha": sha, "inicio": "2026-01-01T00:00:00+00:00",
            "duracion_s": 1.0, "salida_por_hilo": true});
        let gestion = self.root.parent().unwrap_or(&self.root);
        relay_log::gate::record_at(gestion, &fila).unwrap();
    }
}

/// Criterion 1+2: a dev running inside the service, with no `opencode run`
/// process, is interrupted through its session with its child and grandchild
/// when discarded with `--detener`.
#[test]
fn descartar_detener_interrupts_the_service_session_tree_without_run_processes() {
    let m = Mundo::nuevo("TK-9a--PM-a--001");
    assert!(
        pids_corrida(&m.id).is_empty(),
        "no run process carries the request"
    );
    let env = m.entorno(&format!("{SES_DEV} {SES_HIJA} {SES_NIETA}"), "1");
    let (code, out, err) = m.relay(
        &[
            "dev_worktree",
            "descartar",
            &m.root.to_string_lossy(),
            "--pedido",
            &m.id.clone(),
            "--causa",
            "rojo-dev",
            "--detener",
            "--completo",
        ],
        &m.app,
        &env,
    );
    assert_eq!(code, 0, "{out}{err}\nllamadas:\n{}", m.llamadas());
    let llamadas = m.llamadas();
    for ses in [SES_DEV, SES_HIJA, SES_NIETA] {
        assert!(
            llamadas.contains(&format!("session.interrupt --param sessionID={ses}")),
            "the service was told to interrupt {ses}:\n{llamadas}"
        );
    }
    let recibo: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(recibo["status"], json!("descartado"), "{recibo}");
}

/// A child interrupt that reactivates its parent with a delay is stopped by
/// a single `descartar --detener`: leaves-first, the parent's interrupt is
/// the last word, so the post-pause service read sees the whole tree down.
#[test]
fn descartar_detener_stops_the_tree_when_a_child_interrupt_reactivates_its_parent() {
    let m = Mundo::nuevo("TK-9f--PM-a--001");
    let env = m.entorno_reactiva(&format!("{SES_DEV} {SES_HIJA} {SES_NIETA}"));
    let (code, out, err) = m.relay(
        &[
            "dev_worktree",
            "descartar",
            &m.root.to_string_lossy(),
            "--pedido",
            &m.id.clone(),
            "--causa",
            "rojo-dev",
            "--detener",
            "--completo",
        ],
        &m.app,
        &env,
    );
    assert_eq!(code, 0, "{out}{err}\nllamadas:\n{}", m.llamadas());
    let llamadas = m.llamadas();
    let pos = |ses: &str| {
        llamadas
            .find(&format!("session.interrupt --param sessionID={ses}"))
            .unwrap_or(usize::MAX)
    };
    assert!(
        pos(SES_NIETA) < pos(SES_HIJA) && pos(SES_HIJA) < pos(SES_DEV),
        "interrupts go leaves-first:\n{llamadas}"
    );
    let recibo: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(recibo["status"], json!("descartado"), "{recibo}");
}

/// Criterion 4 (run half): a dev whose turn is still running keeps the
/// discard out with a «repite» error naming the session.
#[test]
fn descartar_detener_refuses_while_the_turn_still_runs() {
    let m = Mundo::nuevo("TK-9b--PM-a--001");
    let titulo = format!("opencode run --title dev TK-9 [{}]", m.id);
    let mut hijo = Command::new("sh");
    hijo.args(["-c", &format!("exec -a '{titulo}' sleep 60")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    relay_core::proceso::detach(&mut hijo);
    let mut hijo = hijo.spawn().unwrap();
    let limite = Instant::now() + Duration::from_secs(5);
    while pids_corrida(&m.id).is_empty() {
        assert!(Instant::now() < limite, "the fake run never appeared");
        std::thread::sleep(Duration::from_millis(50));
    }
    let env = m.entorno("", "1");
    let (code, _, err) = m.relay(
        &[
            "dev_worktree",
            "descartar",
            &m.root.to_string_lossy(),
            "--pedido",
            &m.id.clone(),
            "--causa",
            "rojo-dev",
            "--detener",
            "--completo",
        ],
        &m.app,
        &env,
    );
    assert!(m.llamadas().contains(SES_DEV), "interrupt attempted first");
    let _ = hijo.kill();
    let _ = hijo.wait();
    assert_eq!(code, 2, "a running turn refuses: {err}");
    assert!(err.contains("repite"), "{err}");
    assert!(err.contains(SES_DEV), "{err}");
}

/// Criterion 4 (service half): a session the service still reports active
/// after the interrupt refuses with «repite».
#[test]
fn descartar_detener_refuses_while_the_service_reports_busy() {
    let m = Mundo::nuevo("TK-9c--PM-a--001");
    let env = m.entorno(&format!("{SES_DEV} {SES_HIJA}"), "0");
    let (code, _, err) = m.relay(
        &[
            "dev_worktree",
            "descartar",
            &m.root.to_string_lossy(),
            "--pedido",
            &m.id.clone(),
            "--causa",
            "rojo-dev",
            "--detener",
            "--completo",
        ],
        &m.app,
        &env,
    );
    assert_eq!(code, 2, "a service-busy session refuses: {err}");
    assert!(err.contains("repite"), "{err}");
    assert!(err.contains(SES_DEV), "{err}");
}

/// Criterion 3 (relaunch): the new request opens its own session; the old
/// session can never be recorded under another live request.
#[test]
fn relaunch_never_reuses_another_request_session() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(&root).unwrap();
    let cuando = "2026-01-01T00:00:00+00:00";
    let ficha = |id: &str| {
        json!({"id": id, "ticket": TICKET, "branch": format!("dev/{id}"),
            "base": "abc1234", "project": tmp.path(), "directory": tmp.path().join(id),
            "_path": root.join(".lanzar").join(format!("{id}.json.claim")).to_string_lossy()})
    };
    let encolar = |id: &str| {
        relay_request::recibo_escritor::actualizar(
            &root,
            id,
            &relay_request::recibo_escritor::Cambio {
                a: Some("encolado".into()),
                ..Default::default()
            },
            "test",
        )
        .unwrap();
    };
    encolar("RA--PM-x--001");
    encolar("RB--PM-x--001");
    let entrada_a = ficha("RA--PM-x--001");
    relay_engine::lanzador::registrar::registrar(
        &root,
        &entrada_a,
        "ses-vieja",
        "opencode",
        None,
        cuando,
    )
    .unwrap();
    let entrada_b = ficha("RB--PM-x--001");
    let err = relay_engine::lanzador::registrar::registrar(
        &root,
        &entrada_b,
        "ses-vieja",
        "opencode",
        None,
        cuando,
    )
    .unwrap_err();
    assert!(err.contains("ses-vieja"), "{err}");
    assert!(err.contains("RB--PM-x--001"), "{err}");
    assert!(err.contains("propia"), "{err}");
    relay_engine::lanzador::registrar::registrar(
        &root,
        &entrada_b,
        "ses-nueva",
        "opencode",
        None,
        cuando,
    )
    .unwrap();
    let recibo = |id: &str| relay_log::receipt_at(&root, id).unwrap();
    assert_eq!(recibo("RA--PM-x--001")["session"], json!("ses-vieja"));
    assert_eq!(recibo("RB--PM-x--001")["session"], json!("ses-nueva"));
}

/// Criterion 3 (delivery): `entregar` refuses a worktree with uncommitted
/// changes, naming the files.
#[test]
fn entregar_refuses_a_dirty_worktree_naming_the_files() {
    let m = Mundo::nuevo("TK-9d--PM-a--001");
    std::fs::write(m.dir.join("ajeno.txt"), "de otro\n").unwrap();
    let env = m.entorno("", "1");
    let (code, _, err) = m.relay(
        &[
            "dev_worktree",
            "entregar",
            &m.root.to_string_lossy(),
            "--pedido",
            &m.id.clone(),
            "--commit",
            &m.tip.clone(),
        ],
        &m.dir,
        &env,
    );
    assert_eq!(code, 2, "a dirty worktree refuses: {err}");
    assert!(err.contains("ajeno.txt"), "{err}");
    assert!(err.contains("cambios sin commit"), "{err}");
}

/// Criterion 3 (delivery): `entregar` refuses when a foreign live session
/// works in the same worktree, naming its files.
#[test]
fn entregar_refuses_a_worktree_held_by_a_foreign_session() {
    let m = Mundo::nuevo("TK-9e--PM-a--001");
    // A second live session parked in this worktree (the incident: the old
    // session pointing at the new worktree).
    let con = Connection::open(&m.db).unwrap();
    con.execute(
        "insert into session_v2 (id, parent_id, title, directory, time_busy, time_idle) \
          values ('ses-ajena', null, 'PM-x', ?1, 30, 20)",
        rusqlite::params![m.dir.to_string_lossy()],
    )
    .unwrap();
    drop(con);
    std::fs::write(m.dir.join("ajeno.txt"), "de otro\n").unwrap();
    correr(&m.dir, "git", &["add", "ajeno.txt"]);
    correr(&m.dir, "git", &["commit", "-q", "-m", "trabajo ajeno"]);
    let ajeno = correr(&m.dir, "git", &["rev-parse", "HEAD"]);
    let tree = correr(&m.app, "git", &["rev-parse", &format!("{ajeno}^{{tree}}")]);
    m.evidencia_verde(&tree, &ajeno);
    let env = m.entorno("", "1");
    let (code, _, err) = m.relay(
        &[
            "dev_worktree",
            "entregar",
            &m.root.to_string_lossy(),
            "--pedido",
            &m.id.clone(),
            "--commit",
            &ajeno,
        ],
        &m.dir,
        &env,
    );
    assert_eq!(code, 2, "a foreign-held worktree refuses: {err}");
    assert!(err.contains("ses-ajena"), "{err}");
    assert!(err.contains("ajeno.txt"), "{err}");
}
