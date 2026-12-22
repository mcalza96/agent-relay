//! RETRY-CON-DEV-VIVO: `entregar --pedido <encolado> --commit <sha>`
//! delivers a stranded commit onto the queued request (no worktree, no
//! launch record). Same-ticket commit: delivered, queue file gone, no
//! launch. Another ticket's commit: refused naming its own pedido.

use relay_request::recibo_escritor::{actualizar, Cambio};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::process::Command;

const TICKET: &str = "RT-1";
const NUEVO: &str = "RT-1--PM-x--002";
const VIEJO: &str = "RT-1--PM-x--001";
const OTRO: &str = "RT-2--PM-x--001";

fn correr(dir: &std::path::Path, prog: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!(
            "{prog} {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Stranded-delivery inbox: the relaunch sits queued (queue file +
/// `encolado` receipt, no launch record), the commit already exists on the
/// ticket branch of the launched predecessor (log line only). A second
/// ticket owns its own branch for the foreign-commit refusal.
struct Mundo {
    _tmp: tempfile::TempDir,
    gestion: PathBuf,
    root: PathBuf,
    app: PathBuf,
    tip: String,
    tip_ajeno: String,
}

impl Mundo {
    fn nuevo() -> Result<Self, String> {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let base = relay_core::fs::canonical(tmp.path()).map_err(|e| e.to_string())?;
        let app = base.join("app");
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(app.join(".agent-relay")).map_err(|e| e.to_string())?;
        std::fs::write(
            app.join(".agent-relay").join("proyecto.toml"),
            "gate_entrega = [\"exit 1\"]\n",
        )
        .map_err(|e| format!("proyecto.toml: {e}"))?;
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.test"],
            &["config", "user.name", "T"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.hooksPath", "/dev/null"],
            &["commit", "-q", "--allow-empty", "-m", "base"],
        ] {
            correr(&app, "git", args)?;
        }
        let base_sha = correr(&app, "git", &["rev-parse", "HEAD"])?;
        let rama = format!("dev/{VIEJO}");
        correr(&app, "git", &["branch", &rama, "main"])?;
        std::fs::write(app.join("hecho.txt"), "x\n").map_err(|e| e.to_string())?;
        correr(&app, "git", &["add", "hecho.txt"])?;
        correr(&app, "git", &["commit", "-q", "-m", "entrega"])?;
        correr(
            &app,
            "git",
            &["update-ref", &format!("refs/heads/{rama}"), "HEAD"],
        )?;
        let tip = correr(&app, "git", &["rev-parse", &rama])?;
        correr(&app, "git", &["checkout", "-q", "main"])?;
        let rama_ajena = format!("dev/{OTRO}");
        correr(&app, "git", &["branch", &rama_ajena, "main"])?;
        std::fs::write(app.join("otro.txt"), "y\n").map_err(|e| e.to_string())?;
        correr(&app, "git", &["add", "otro.txt"])?;
        correr(&app, "git", &["commit", "-q", "-m", "ajeno"])?;
        correr(
            &app,
            "git",
            &["update-ref", &format!("refs/heads/{rama_ajena}"), "HEAD"],
        )?;
        let tip_ajeno = correr(&app, "git", &["rev-parse", &rama_ajena])?;
        correr(&app, "git", &["checkout", "-q", "main"])?;
        // The launched predecessor: log line only (its branch maps the
        // ticket; its receipt is gone with its discarded attempt).
        std::fs::write(
            root.join(".lanzar").join("log"),
            format!(
                "{}\n{}\n",
                json!({"id": VIEJO, "ticket": TICKET, "branch": rama}),
                json!({"id": OTRO, "ticket": "RT-2", "branch": rama_ajena}),
            ),
        )
        .map_err(|e| e.to_string())?;
        // The stranded relaunch: queue file, no launch record.
        std::fs::write(
            root.join(".lanzar").join(format!("{NUEVO}.json")),
            json!({"id": NUEVO, "pm": "PM-x", "ticket": TICKET,
                   "project": app.to_string_lossy(),
                   "base": base_sha, "retry": true})
            .to_string(),
        )
        .map_err(|e| e.to_string())?;
        let mut datos = Map::new();
        for (k, v) in [
            ("pm", "PM-x"),
            ("ticket", TICKET),
            ("base", &base_sha),
            ("project", &app.to_string_lossy()),
        ] {
            datos.insert(k.to_string(), Value::String(v.to_string()));
        }
        actualizar(
            &root,
            NUEVO,
            &Cambio {
                a: Some("encolado".into()),
                datos,
                ..Cambio::default()
            },
            "test",
        )
        .map_err(|e| format!("semilla encolado: {e}"))?;
        let epic = gestion.join("epic-x");
        std::fs::create_dir_all(epic.join("tickets")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(epic.join("reports")).map_err(|e| e.to_string())?;
        std::fs::write(
            epic.join("tickets").join(format!("{TICKET}.md")),
            "# RT-1\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            epic.join("reports").join(format!("{TICKET}.md")),
            format!("# RT-1\n\nSHA: `{tip}`\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
        )
        .map_err(|e| e.to_string())?;
        Ok(Mundo {
            _tmp: tmp,
            gestion,
            root,
            app,
            tip,
            tip_ajeno,
        })
    }

    fn entregar(&self, pedido: &str, commit: &str) -> (i32, String, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.app)
            .env("AGENT_RELAY_GESTION", &self.gestion)
            .env_remove("AGENT_RELAY_BUZON")
            .args([
                "dev_worktree",
                "entregar",
                &self.root.to_string_lossy(),
                "--pedido",
                pedido,
                "--commit",
                commit,
            ])
            .output();
        match o {
            Ok(o) => (
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stdout).to_string(),
                String::from_utf8_lossy(&o.stderr).to_string(),
            ),
            Err(e) => (-1, String::new(), e.to_string()),
        }
    }

    fn arbol(&self, sha: &str) -> String {
        correr(&self.app, "git", &["rev-parse", &format!("{sha}^{{tree}}")])
            .unwrap_or_default()
            .trim()
            .to_string()
    }

    /// Cached green `completa` row for the tree, like a merged gate would
    /// leave: the queued lane completes through `registrar` instead of
    /// queueing its own gate.
    fn evidencia_verde(&self) -> Result<(), String> {
        let fila = json!({"proyecto": "app", "tree": self.arbol(&self.tip),
            "resultado": "ok", "modo": "completa", "sha": self.tip,
            "inicio": "2026-01-01T00:00:00+00:00",
            "duracion_s": 1.0, "salida_por_hilo": true});
        relay_log::gate::record_at(&self.gestion, &fila)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn recibo(&self) -> Value {
        relay_log::receipt_at(&self.root, NUEVO).unwrap_or(Value::Null)
    }

    fn buzon_pm(&self) -> String {
        std::fs::read_to_string(self.root.join("PM-x.md")).unwrap_or_default()
    }
}

/// Same-ticket commit: the queued request is delivered, its queue file is
/// gone, and no dev is launched for it.
#[test]
fn encolado_del_mismo_ticket_entrega_y_sale_de_cola() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.evidencia_verde()?;
    let (rc, out, err) = m.entregar(NUEVO, &m.tip.clone());
    assert_eq!(rc, 0, "{out}{err}");
    let corto: Value = serde_json::from_str(out.trim()).map_err(|e| format!("resumen: {e}"))?;
    assert_eq!(corto["status"], json!("delivered"), "{corto}");
    assert_eq!(corto["commit"], json!(m.tip), "{corto}");
    assert!(
        !m.root
            .join(".lanzar")
            .join(format!("{NUEVO}.json"))
            .exists(),
        "la orden sale de la cola: nadie lanza un dev por ella"
    );
    let recibo = m.recibo();
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    assert_eq!(recibo["commit"], json!(m.tip), "{recibo}");
    let log = std::fs::read_to_string(m.root.join(".lanzar").join("log")).unwrap_or_default();
    assert!(!log.contains(NUEVO), "sin lanzamiento: {log}");
    assert!(log.contains(VIEJO), "el registro previo sigue: {log}");
    let buzon = m.buzon_pm();
    assert!(
        buzon.contains(&format!("[listo] {TICKET} {}", m.tip)),
        "{buzon}"
    );
    Ok(())
}

/// Another ticket's commit: refused, naming the pedido that owns it; the
/// queue file stays and nothing is recorded.
#[test]
fn commit_de_otro_ticket_se_rechaza_nombrando_su_pedido() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let ajeno = m.tip_ajeno.clone();
    let (rc, _out, err) = m.entregar(NUEVO, &ajeno);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("es del ticket RT-2"), "{err}");
    assert!(
        err.contains(&format!("entregar --pedido {OTRO} --commit {ajeno}")),
        "{err}"
    );
    assert!(
        m.root
            .join(".lanzar")
            .join(format!("{NUEVO}.json"))
            .exists(),
        "el rechazo no toca la cola"
    );
    let recibo = m.recibo();
    assert_eq!(recibo["status"], json!("encolado"), "{recibo}");
    assert!(recibo.get("commit").is_none(), "{recibo}");
    Ok(())
}
