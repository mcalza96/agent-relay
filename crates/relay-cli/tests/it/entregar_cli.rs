//! RUST-ENTREGAR-NATIVO: `relay dev_worktree entregar` is native; the Python
//! `worktree/delivery.py` (+ its `base_red` lane, + the `entregar` CLI branch)
//! is gone. Parity with `deliver` was captured on these tempdir fixtures
//! (full receipt, short summary under 2 KB, `ValueError` forms → exit 2 with
//! the «No retires manualmente» trailer); the snapshots below pin the Rust
//! side. No `unwrap`/`expect`: failures are asserted.

use relay_core::testkit::repo::{escaped_path, Builder, Repo};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const ID: &str = "RT-1--PM-x--001";
const TRAILER: &str = "No retires manualmente";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or(Path::new("."))
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf()
}

fn correr(dir: &Path, prog: &str, args: &[&str]) -> Result<String, String> {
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

struct Mundo {
    _repo: Repo,
    base: PathBuf,
    app: PathBuf,
    root: PathBuf,
    dir: PathBuf,
    tip: String,
}

impl Mundo {
    /// Application checkout with the request's worktree on `dev/<ID>`, its
    /// launch record and marker; the delivered commit is the worktree HEAD.
    /// The fixture project declares a red `gate_entrega`, so the async queue
    /// worker the delivery wakes goes red without touching the receipt: the
    /// enqueue assertions stay deterministic.
    fn nuevo() -> Result<Self, String> {
        Self::nuevo_inner(false)
    }

    /// An analysis-only order: the delivered commit is empty (its report
    /// lives in the gestion), so `entregar` records it marked `sin_diff`
    /// without PR or gate and leaves the close to the motor
    /// (CAUSAS-Y-DESCARTE, Agregado 2026-12-20): `entregar` runs inside
    /// the live dev's turn, and `cerrar` demands an idle session.
    fn nuevo_sin_diff() -> Result<Self, String> {
        Self::nuevo_inner(true)
    }

    fn nuevo_inner(sin_diff: bool) -> Result<Self, String> {
        let repo = Repo::with(Builder::new().config("gate_entrega = [\"exit 1\"]\n"))
            .map_err(|e| e.to_string())?;
        let base = repo.base().to_path_buf();
        let app = repo.app().to_path_buf();
        let root = base.join("gestion").join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
        let base_sha = correr(&app, "git", &["rev-parse", "HEAD"])?;
        let dir = relay_core::fs::worktrees_root(&app).join(ID);
        let rama = format!("dev/{ID}");
        correr(
            &app,
            "git",
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &rama,
                &dir.to_string_lossy(),
                "main",
            ],
        )?;
        if sin_diff {
            correr(
                &dir,
                "git",
                &["commit", "-q", "--allow-empty", "-m", "análisis"],
            )?;
        } else {
            std::fs::write(dir.join("hecho.txt"), "x\n").map_err(|e| e.to_string())?;
            correr(&dir, "git", &["add", "hecho.txt"])?;
            correr(&dir, "git", &["commit", "-q", "-m", "entrega"])?;
        }
        let tip = correr(&dir, "git", &["rev-parse", "HEAD"])?;
        let app_s = app.to_string_lossy().to_string();
        let entry = json!({"id": ID, "project": app_s, "branch": rama, "base": base_sha,
            "gestion": base.join("gestion"), "directory": dir.to_string_lossy(),
            "session": "ses-1", "harness": "sin-lector", "pm": "PM-x"});
        std::fs::write(
            app.join(".git")
                .join("worktrees")
                .join(ID)
                .join("relay-dev.json"),
            entry.to_string(),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n"))
            .map_err(|e| e.to_string())?;
        Ok(Mundo {
            _repo: repo,
            base,
            app,
            root,
            dir,
            tip,
        })
    }

    /// A `python3` that fails loudly, first on `PATH`: the native delivery
    /// must never reach it.
    fn sin_python(&self) -> Result<(String, tempfile::TempDir), String> {
        let shims = tempfile::tempdir().map_err(|e| e.to_string())?;
        std::fs::write(
            shims.path().join("python3"),
            "#!/bin/sh\necho PY-CALLED >&2\nexit 99\n",
        )
        .map_err(|e| e.to_string())?;
        correr(shims.path(), "chmod", &["755", "python3"])?;
        let mut rutas = vec![shims.path().to_path_buf()];
        rutas.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        let ruta = std::env::join_paths(rutas)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned();
        Ok((ruta, shims))
    }

    fn entregar(&self, pedido: &str, resto: &[&str]) -> (i32, String, String) {
        self.entregar_env(pedido, resto, &[])
    }

    /// [`Self::entregar`] with extra environment for the child (a harness
    /// store, an unreadable one, ...).
    fn entregar_env(
        &self,
        pedido: &str,
        resto: &[&str],
        env: &[(&str, &str)],
    ) -> (i32, String, String) {
        // A `python3` that fails loudly stays first on PATH while the child
        // runs: the native delivery must never reach it.
        let _shims;
        let ruta = match self.sin_python() {
            Ok((r, guarda)) => {
                _shims = Some(guarda);
                r
            }
            Err(_) => {
                _shims = None;
                std::env::var("PATH").unwrap_or_default()
            }
        };
        let mut args = vec![
            "dev_worktree".to_string(),
            "entregar".to_string(),
            self.root.to_string_lossy().to_string(),
            "--pedido".to_string(),
            pedido.to_string(),
        ];
        args.extend(resto.iter().map(|s| s.to_string()));
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.dir)
            .env("PATH", ruta)
            .env(
                "AGENT_RELAY_GESTION",
                self.root.parent().unwrap_or(&self.root),
            )
            .env_remove("AGENT_RELAY_BUZON")
            .envs(env.iter().copied())
            .args(&args)
            .output();
        drop(_shims);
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

    /// A green `completa` book row for `tree`, like a merged gate would leave.
    fn evidencia_verde(&self, tree: &str) -> Result<(), String> {
        let nombre = self
            .app
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let fila = json!({"proyecto": nombre, "tree": tree, "resultado": "ok",
            "modo": "completa", "sha": self.tip, "inicio": "2026-01-01T00:00:00+00:00",
            "duracion_s": 1.0, "salida_por_hilo": true});
        let gestion = self.root.parent().unwrap_or(&self.root);
        relay_log::gate::record_at(gestion, &fila)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn recibo(&self) -> Value {
        std::fs::read_to_string(self.root.join(".lanzar").join(format!("{ID}.delivery")))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null)
    }

    fn normaliza(&self, texto: &str) -> String {
        texto
            .replace(&self.tip, "<sha>")
            .replace(&self.base.to_string_lossy().to_string(), "<tmp>")
    }
}

/// Criterion 1: `delivery.py` is deleted, the Python `dev_worktree` CLI
/// itself is gone (PY-RESIDUO-WORKTREE: every action is native), and no
/// live Python importer of the delivery remains.
#[test]
fn python_delivery_is_gone_without_live_importers() -> Result<(), String> {
    let raiz = repo_root();
    for muerto in [
        "scripts/worktree/delivery.py",
        "scripts/worktree/base_red.py",
        "scripts/cli/dev_worktree.py",
    ] {
        if raiz.join(muerto).is_file() {
            return Err(format!("{muerto} sigue en el árbol"));
        }
    }
    let patrones = [
        "worktree.delivery",
        "delivery.deliver",
        "delivery.completar",
    ];
    let mut vivos = Vec::new();
    let mut pila = vec![raiz.join("scripts")];
    while let Some(dir) = pila.pop() {
        let entradas = std::fs::read_dir(&dir).map_err(|e| e.to_string())?;
        for entrada in entradas.flatten() {
            let ruta = entrada.path();
            if ruta.is_dir() {
                pila.push(ruta);
            } else if ruta.extension().is_some_and(|e| e == "py") {
                let texto = std::fs::read_to_string(&ruta).map_err(|e| e.to_string())?;
                for linea in texto.lines() {
                    let codigo = linea.split('#').next().unwrap_or("");
                    if patrones.iter().any(|p| codigo.contains(p)) {
                        vivos.push(format!("{}: {linea}", ruta.display()));
                    }
                }
            }
        }
    }
    if !vivos.is_empty() {
        return Err(format!("importadores vivos: {}", vivos.join(" | ")));
    }
    Ok(())
}

/// Criterion 2: the delivery runs natively (no Python on the way) and queues
/// the gate; the short summary stays under 2 KB.
#[test]
fn native_entregar_enqueues_the_gate() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &m.tip.clone()]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        !out.contains("PY-CALLED") && !err.contains("PY-CALLED"),
        "{out}{err}"
    );
    assert!(!err.contains("Traceback"), "{err}");
    let corto: Value = serde_json::from_str(out.trim()).map_err(|e| format!("resumen: {e}"))?;
    assert_eq!(corto["status"], json!("gate-encolado"), "{corto}");
    assert_eq!(corto["sha"], json!(m.tip), "{corto}");
    assert_eq!(corto["estado"], json!("gate-encolado"), "{corto}");
    assert!(corto.get("gate_pedido").is_some(), "{corto}");
    assert!(
        corto.get("recibo").is_none(),
        "encolado no nombra un recibo que aun no existe: {corto}"
    );
    assert!(out.trim().len() <= 2048, "{out}");
    let normalizado = m.normaliza(
        &serde_json::to_string(&json!({
            "status": corto["status"], "sha": "<sha>", "estado": corto["estado"],
            "gate_pedido": corto["gate_pedido"].is_string(),
        }))
        .map_err(|e| e.to_string())?,
    );
    insta::assert_snapshot!(normalizado, @r#"{"estado":"gate-encolado","gate_pedido":true,"sha":"<sha>","status":"gate-encolado"}"#);
    let recibo = m.recibo();
    assert!(
        recibo.is_null(),
        "encolado no escribe recibo (paridad Python): {recibo}"
    );
    Ok(())
}

/// ENTREGAR-RECHAZA-ESCALADO: an order projected `Escalated` refuses
/// before the rules and before any gate enqueue, naming the supervisor's
/// exits and the retry launch that keeps the commit.
#[test]
fn entregar_rechaza_un_pedido_escalado_sin_encolar() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.sembrar_escalado()?;
    let antes = m.filas_gate()?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &m.tip.clone()]);
    assert_eq!(rc, 2, "an escalated order refuses the delivery: {out}{err}");
    assert!(err.contains("[regla:pedido-escalado]"), "{err}");
    for esperado in [
        "relay resolve ".to_string(),
        format!("{ID} return \"<motivo>\""),
        format!("{ID} discard \"<motivo>\""),
        "relay inbox lanzar ".to_string(),
        "--ticket RT-1".to_string(),
        format!("--retry {} --causa <causa>", m.tip),
    ] {
        assert!(err.contains(&esperado), "missing {esperado} in {err}");
    }
    assert_eq!(
        m.filas_gate()?,
        antes,
        "no gate row was queued for an escalated order: {err}"
    );
    Ok(())
}

/// An analysis-only delivery (empty commit) is recorded marked
/// `sin_diff` with no PR and no gate run, and is NOT closed in this turn:
/// `entregar` runs inside the live dev's session and `cerrar` demands an
/// idle one, so the motor closes it after the session ends
/// (CAUSAS-Y-DESCARTE). The worktree stays put until then.
#[test]
fn entregar_sin_diff_marca_y_no_cierra_en_el_turno() -> Result<(), String> {
    let m = Mundo::nuevo_sin_diff()?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &m.tip.clone()]);
    assert_eq!(rc, 0, "{out}{err}");
    let recibo = relay_log::receipt_at(&m.root, ID).ok_or("falta el recibo")?;
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    assert_eq!(recibo["sin_diff"], json!(true), "{recibo}");
    assert_eq!(recibo["commit"], json!(m.tip), "{recibo}");
    assert!(recibo.get("pr").is_none(), "sin PR registrada: {recibo}");
    assert!(m.dir.exists(), "el cierre del motor retira el worktree");
    Ok(())
}

impl Mundo {
    fn recibo_lanzado(&self) -> Result<(), String> {
        std::fs::write(
            self.root.join(".lanzar").join(format!("{ID}.delivery")),
            json!({"id": ID, "status": "lanzado"}).to_string(),
        )
        .map_err(|e| e.to_string())
    }

    /// Seeds the projected state `Escalated` for this order: the row
    /// `relay_log::proyeccion::leer` reads, the one `relay resolve`
    /// leaves (ESTADO-ESCALADO).
    fn sembrar_escalado(&self) -> Result<(), String> {
        let mut base =
            relay_log::conectar(&relay_log::ruta_db(&self.root)).map_err(|e| e.to_string())?;
        let pedido: relay_core::estado::Pedido = serde_json::from_value(json!({
            "id": ID,
            "ticket": "RT-1",
            "rama": format!("dev/{ID}"),
            "pr": null,
            "intentos": [],
            "estado": {"Escalated": {"class": "rework_not_converging"}},
        }))
        .map_err(|e| e.to_string())?;
        let tx = base.transaction().map_err(|e| e.to_string())?;
        relay_log::proyeccion::guardar(&tx, &pedido, "2026-12-22T00:00:00Z")
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// Gate queue rows of this gestión, as `entregar` would enqueue one.
    fn filas_gate(&self) -> Result<usize, String> {
        let gestion = self.root.parent().unwrap_or(&self.root);
        relay_gate::cola_io::leer(gestion)
            .map(|filas| filas.len())
            .map_err(|e| e.to_string())
    }

    fn contador(&self) -> usize {
        std::fs::read_to_string(self.base.join("contador-fase"))
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count()
    }
}

/// `--revisar` verde sella el veredicto en el recibo con clave = tree SHA
/// (ENTREGAR-UNA-VEZ): el `entregar` real del mismo árbol no reevalúa.
#[test]
fn native_entregar_revisar_stamps_the_tree_verdict() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.recibo_lanzado()?;
    let sha = m.tip.clone();
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--revisar"]);
    assert_eq!(rc, 0, "{out}{err}");
    let corto: Value = serde_json::from_str(out.trim()).map_err(|e| format!("revisar: {e}"))?;
    assert_eq!(corto["status"], json!("listo-para-entregar"), "{corto}");
    assert_eq!(corto["sha"], json!(m.tip), "{corto}");
    let normalizado = m.normaliza(
        &serde_json::to_string(&json!({
            "estado": corto["estado"], "id": corto["id"],
            "sha": "<sha>", "status": corto["status"],
            "recibo": corto.get("recibo").is_some(),
        }))
        .map_err(|e| e.to_string())?,
    );
    insta::assert_snapshot!(normalizado, @r#"{"estado":"listo-para-entregar","id":"RT-1--PM-x--001","recibo":true,"sha":"<sha>","status":"listo-para-entregar"}"#);
    let arbol = m.arbol(&sha);
    let recibo = relay_log::receipt_at(&m.root, ID).unwrap_or(Value::Null);
    assert_eq!(recibo["revisado_tree"], json!(arbol), "{recibo}");
    assert_eq!(recibo["revisado_sha"], json!(sha), "{recibo}");
    Ok(())
}

/// Un `entregar` real del mismo árbol reusa el veredicto sin correr la fase
/// rápida de nuevo; un árbol distinto la corre (ENTREGAR-UNA-VEZ). The phase
/// counts only inside the dev's worktree: the queue worker runs it too, in
/// its own tree.
#[test]
fn revisar_green_real_entregar_reuses_the_verdict() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.recibo_lanzado()?;
    std::fs::write(
        m.dir.join(".agent-relay").join("proyecto.toml"),
        format!(
            "gate_entrega = [{{cmd = \"if [ . -ef '{}' ]; then echo fase >> '{}'; fi\", quick = true}}, \"exit 1\"]\n",
            escaped_path(&m.dir),
            escaped_path(&m.base.join("contador-fase"))
        ),
    )
    .map_err(|e| e.to_string())?;
    correr(&m.dir, "git", &["commit", "-qam", "fase"])?;
    let sha = correr(&m.dir, "git", &["rev-parse", "HEAD"])?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--revisar"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(m.contador(), 1, "revisar corre la fase una vez");
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha]);
    assert_eq!(rc, 0, "{out}{err}");
    let entregado: Value =
        serde_json::from_str(out.trim()).map_err(|e| format!("entregar: {e}"))?;
    assert_eq!(entregado["status"], json!("gate-encolado"), "{entregado}");
    assert_eq!(m.contador(), 1, "el mismo árbol no repite la fase");
    std::fs::write(m.dir.join("otra.txt"), "o\n").map_err(|e| e.to_string())?;
    correr(&m.dir, "git", &["add", "otra.txt"])?;
    correr(&m.dir, "git", &["commit", "-q", "-m", "otra"])?;
    let nuevo = correr(&m.dir, "git", &["rev-parse", "HEAD"])?;
    assert_ne!(m.arbol(&nuevo), m.arbol(&sha), "otro árbol");
    let (rc, out, err) = m.entregar(ID, &["--commit", &nuevo]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(m.contador(), 2, "un árbol distinto corre la fase de nuevo");
    Ok(())
}

/// Main moves on the delivered file after a green `--revisar`: the real
/// `entregar` refuses while the dev is alive, names the file and how to bring
/// main in, and accepts the tree that merged it.
#[test]
fn a_clash_with_main_is_refused_at_delivery_and_the_merged_tree_passes() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.recibo_lanzado()?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &m.tip, "--revisar"]);
    assert_eq!(rc, 0, "{out}{err}");
    std::fs::write(m.app.join("hecho.txt"), "main\n").map_err(|e| e.to_string())?;
    correr(&m.app, "git", &["add", "hecho.txt"])?;
    correr(&m.app, "git", &["commit", "-q", "-m", "main moves"])?;
    correr(
        &m.app,
        "git",
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    )?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &m.tip]);
    assert_eq!(rc, 2, "{out}{err}");
    for part in [
        "[regla:prefirma]",
        "conflicto en hecho.txt",
        "git merge --no-edit origin/main",
    ] {
        assert!(err.contains(part), "{part}: {err}");
    }
    // `-X ours` stands for the dev resolving the file.
    correr(
        &m.dir,
        "git",
        &["merge", "-q", "--no-edit", "-X", "ours", "origin/main"],
    )?;
    let merged = correr(&m.dir, "git", &["rev-parse", "HEAD"])?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &merged]);
    assert_eq!(rc, 0, "{out}{err}");
    Ok(())
}

/// Cada rechazo de `entregar` nombra su regla, y el trailer la repite para
/// que `| tail` no tape la causa (ENTREGAR-UNA-VEZ).
#[test]
fn every_entregar_refusal_names_its_rule() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let (rc, _, err) = m.entregar("NO-EXISTE", &["--commit", &m.tip.clone()]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("[regla:pedido-vivo]"), "{err}");
    let otro = correr(&m.app, "git", &["rev-parse", "HEAD"])?;
    let (rc, _, err) = m.entregar(ID, &["--commit", &otro]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("[regla:head-nuevo]"), "{err}");
    assert!(err.contains("`--commit"), "{err}");
    let ultima = err.lines().last().unwrap_or("");
    assert!(
        ultima.contains("[regla:head-nuevo]"),
        "el trailer repite la regla: {err}"
    );
    Ok(())
}

impl Mundo {
    /// REPORTE-SECCIONES-GENERADAS: adds a commit touching the declared
    /// state-machine file (`docs/MAQUINA.md`), so the delivered diff
    /// demands `## Transiciones` again.
    fn toca_la_maquina(&mut self) -> Result<(), String> {
        let path = self.dir.join("docs").join("MAQUINA.md");
        std::fs::create_dir_all(path.parent().unwrap_or(&self.dir)).map_err(|e| e.to_string())?;
        std::fs::write(
            &path,
            "# MAQUINA - order state-machine contract\n\n| state | Lanzado | ARevision |\n| --- | --- | --- |\n| Alta | x | - |\n| Entregado | - | x |\n| EnRevision | - | x |\n",
        )
        .map_err(|e| e.to_string())?;
        correr(&self.dir, "git", &["add", "docs/MAQUINA.md"])?;
        correr(&self.dir, "git", &["commit", "-q", "-m", "maquina"])?;
        self.tip = correr(&self.dir, "git", &["rev-parse", "HEAD"])?;
        Ok(())
    }

    /// Ticket file plus the opt-in proyecto, so `--revisar` checks the
    /// report. The request id prefix (`RT-1`) is the ticket: no launch
    /// record change is needed. Returns the expected report path.
    fn con_ticket(&self, ticket: &str, reporte: Option<&str>) -> Result<PathBuf, String> {
        let epica = self.base.join("gestion").join("epic-x");
        std::fs::create_dir_all(epica.join("tickets")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(epica.join("reports")).map_err(|e| e.to_string())?;
        std::fs::write(
            epica.join("tickets").join(format!("{ticket}.md")),
            format!("# {ticket}\n"),
        )
        .map_err(|e| e.to_string())?;
        if let Some(texto) = reporte {
            std::fs::write(epica.join("reports").join(format!("{ticket}.md")), texto)
                .map_err(|e| e.to_string())?;
        }
        std::fs::write(
            self.app.join(".agent-relay").join("proyecto.toml"),
            "gate_entrega = [\"exit 1\"]\nmaquina_transiciones = true\n",
        )
        .map_err(|e| e.to_string())?;
        Ok(epica.join("reports").join(format!("{ticket}.md")))
    }
}

/// ENTREGA-REPORTE-DE-UNA: `--revisar` runs the `## Transiciones`
/// requirement. A report without it fails naming the section (today it
/// answers `listo-para-entregar`).
#[test]
fn revisar_names_a_missing_transitions_section() -> Result<(), String> {
    let mut m = Mundo::nuevo()?;
    m.toca_la_maquina()?;
    let sha = m.tip.clone();
    let corto = sha[..8].to_string();
    m.con_ticket(
        "RT-1",
        Some(&format!(
            "{corto}\n## Decisiones fuera del ticket\nNinguna.\n"
        )),
    )?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--revisar"]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(!out.contains("listo-para-entregar"), "{out}{err}");
    assert!(err.contains("## Transiciones"), "{err}");
    Ok(())
}

/// ENTREGA-REPORTE-DE-UNA: one `--revisar` lists every report problem at
/// once. A report without `## Transiciones` is refused for it; the missing
/// SHA is no longer the dev's problem: the delivery appends it.
#[test]
fn revisar_lists_every_report_problem_at_once() -> Result<(), String> {
    let mut m = Mundo::nuevo()?;
    m.toca_la_maquina()?;
    let sha = m.tip.clone();
    let ruta = m.con_ticket(
        "RT-1",
        Some("# RT-1\n\n## Decisiones fuera del ticket\nNinguna.\n"),
    )?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--revisar"]);
    assert_eq!(rc, 2, "{out}{err}");
    // BUROCRACIA-DEV: the delivery cites the SHA itself; only what the dev
    // must write is refused.
    assert!(!err.contains("no cita el SHA entregado"), "{err}");
    assert!(err.contains("## Transiciones"), "{err}");
    let reporte = std::fs::read_to_string(&ruta).map_err(|e| e.to_string())?;
    assert!(reporte.contains(&sha[..8]), "{reporte}");
    Ok(())
}

/// ENTREGA-REPORTE-DE-UNA: no report starts from a template. `--revisar`
/// writes it at the expected path with the short SHA and refuses listing
/// the report's own problems. ENTREGAR-UNA-PASADA: the creation itself
/// carries no refusal («reporte creado desde plantilla» is gone); a
/// second run with the completed report passes.
#[test]
fn missing_report_starts_from_a_template() -> Result<(), String> {
    let mut m = Mundo::nuevo()?;
    m.toca_la_maquina()?;
    let ruta = m.con_ticket("RT-1", None)?;
    let sha = m.tip.clone();
    let corto = sha[..8].to_string();
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--revisar"]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(!err.contains("reporte creado desde plantilla"), "{err}");
    assert!(err.contains("relleno sin tocar en `## Cambios`"), "{err}");
    assert!(
        err.contains("relleno sin tocar en `## Transiciones`") || err.contains("`## Transiciones`"),
        "{err}"
    );
    let creado = std::fs::read_to_string(&ruta).map_err(|e| e.to_string())?;
    assert!(creado.contains(&corto), "{creado}");
    assert!(creado.contains("## Transiciones"), "{creado}");
    assert!(
        creado.contains("## Decisiones fuera del ticket"),
        "{creado}"
    );
    std::fs::write(
        &ruta,
        format!(
            "{corto}\n## Decisiones fuera del ticket\nNinguna.\n\n## Transiciones\n\n- entrega -> Entregado -> ARevision\n"
        ),
    )
    .map_err(|e| e.to_string())?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--revisar"]);
    assert_eq!(rc, 0, "{out}{err}");
    let corto_json: Value =
        serde_json::from_str(out.trim()).map_err(|e| format!("revisar: {e}"))?;
    assert_eq!(
        corto_json["status"],
        json!("listo-para-entregar"),
        "{corto_json}"
    );
    Ok(())
}

/// ENTREGA-REPORTE-DE-UNA: an existing report is never overwritten by the
/// template, even when it still fails the checks.
#[test]
fn existing_report_is_never_overwritten() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let ruta = m.con_ticket("RT-1", Some("contenido previo sin sha\n"))?;
    let sha = m.tip.clone();
    let (rc, _, err) = m.entregar(ID, &["--commit", &sha, "--revisar"]);
    assert_eq!(rc, 2, "{err}");
    assert!(!err.contains("reporte creado desde plantilla"), "{err}");
    // BUROCRACIA-DEV: the delivery only appends the SHA it delivers.
    assert_eq!(
        std::fs::read_to_string(&ruta).map_err(|e| e.to_string())?,
        format!(
            "contenido previo sin sha\n\n**SHA entregado:** `{}`\n",
            &sha[..8]
        )
    );
    Ok(())
}

/// Error forms (`ValueError` in Python) exit 2 with the trailer, no traceback.
#[test]
fn native_entregar_rejects_with_the_trailer() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.tip.clone();
    let (rc, _, err) = m.entregar("NO-EXISTE", &["--commit", &sha]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains(TRAILER), "{err}");
    assert!(err.contains("pedido sin lanzamiento"), "{err}");
    assert!(!err.contains("Traceback"), "{err}");
    // A commit that is not this delivery's new HEAD.
    let otro = correr(&m.app, "git", &["rev-parse", "HEAD"])?;
    let (rc, _, err) = m.entregar(ID, &["--commit", &otro]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains(TRAILER), "{err}");
    assert!(
        err.contains("el commit entregado debe ser el HEAD nuevo"),
        "{err}"
    );
    let normalizado = m.normaliza(&err).replace(&otro, "<base>");
    insta::assert_snapshot!(normalizado, @"error: [regla:head-nuevo] el commit entregado debe ser el HEAD nuevo del worktree (dado <base>, HEAD <sha>); haz commit y entrega con `--commit <sha>`
No retires manualmente la entrega [regla:head-nuevo]. Usa el inbox registrado y conserva el error completo (sin ocultarlo con tail).
");
    Ok(())
}

/// A green book row completes the delivery with the `[listo]` notice; the
/// same SHA delivered again is idempotent.
#[test]
fn native_entregar_completes_on_green_evidence() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.evidencia_verde(&m.arbol(&m.tip))?;
    let sha = m.tip.clone();
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--completo"]);
    assert_eq!(rc, 0, "{out}{err}");
    let mut recibo: Value = serde_json::from_str(out.trim()).map_err(|e| format!("recibo: {e}"))?;
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    assert_eq!(recibo["commit"], json!(m.tip), "{recibo}");
    for clave in ["_sufijo", "_ruta"] {
        recibo.as_object_mut().map(|o| o.remove(clave));
    }
    let normalizado = m.normaliza(
        &serde_json::to_string(&json!({
            "status": recibo["status"], "commit": "<sha>",
            "project": recibo["project"] == json!(m.app.to_string_lossy()),
            "branch": recibo["branch"], "base": recibo["base"].is_string(),
            "session": recibo["session"],
        }))
        .map_err(|e| e.to_string())?,
    );
    insta::assert_snapshot!(normalizado, @r#"{"base":true,"branch":"dev/RT-1--PM-x--001","commit":"<sha>","project":true,"session":"ses-1","status":"delivered"}"#);
    let buzon = std::fs::read_to_string(m.root.join("PM-x.md")).unwrap_or_default();
    assert!(
        buzon.contains(&format!("[listo] {ID} {}", m.tip)),
        "{buzon}"
    );
    let (rc, out2, err) = m.entregar(ID, &["--commit", &sha, "--completo"]);
    assert_eq!(rc, 0, "{out2}{err}");
    let reentrega: Value =
        serde_json::from_str(out2.trim()).map_err(|e| format!("reentrega: {e}"))?;
    assert_eq!(reentrega["status"], json!("delivered"), "{reentrega}");
    assert_eq!(reentrega["commit"], json!(m.tip), "{reentrega}");
    Ok(())
}

/// AVISOS-SOLO-ACCION: with the owning mailbox being the PO box (PMs
/// retired), a delivery lands as the `delivered` fact only — the PO
/// mailbox gets no `[listo]` row.
#[test]
fn entregar_never_writes_the_po_box() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    // Point the order's owning mailbox at the PO box (`PO` by default).
    let como_po = |mut v: Value| {
        v.as_object_mut()
            .map(|o| o.insert("pm".into(), json!("PO")));
        v
    };
    let dev = m
        .app
        .join(".git")
        .join("worktrees")
        .join(ID)
        .join("relay-dev.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&dev).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::write(&dev, como_po(v).to_string()).map_err(|e| e.to_string())?;
    let log = m.root.join(".lanzar").join("log");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&log).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::write(&log, format!("{}\n", como_po(v))).map_err(|e| e.to_string())?;
    m.evidencia_verde(&m.arbol(&m.tip))?;
    let sha = m.tip.clone();
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--completo"]);
    assert_eq!(rc, 0, "{out}{err}");
    let recibo: Value = serde_json::from_str(out.trim()).map_err(|e| e.to_string())?;
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    let buzon_po = std::fs::read_to_string(m.root.join("PO.md")).unwrap_or_default();
    assert!(
        !buzon_po.contains("[listo]"),
        "the PO box takes no [listo] delivery row: {buzon_po}"
    );
    Ok(())
}

/// [regla:sesion-ajena] (SESION-AJENA-VIVA): a foreign row in the store is
/// not a live session. With a running turn the delivery refuses and names
/// it; once its turn closes the same row lets the delivery pass. The dirty
/// tree keeps its own guard in `validate`.
#[test]
fn sesion_ajena_solo_frena_con_turno_ocupado() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let dir = m.dir.to_string_lossy().to_string();
    // The store's own session shape (`ses_…`): another harness's id is
    // never judged by this store and stays fail-closed.
    let db = tienda_de_sesiones(&m.base, &[("ses_ajena", dir.as_str(), "PM-x", 30, 20)])?;
    let db_s = db.to_string_lossy().to_string();
    let env = [("OPENCODE_DB", db_s.as_str())];
    m.evidencia_verde(&m.arbol(&m.tip))?;
    let sha = m.tip.clone();

    let (rc, out, err) = m.entregar_env(ID, &["--commit", &sha, "--completo"], &env);
    assert_eq!(rc, 2, "una sesión ocupada ajena rechaza: {out}{err}");
    assert!(err.contains("[regla:sesion-ajena]"), "{err}");
    assert!(err.contains("ses_ajena"), "{err}");

    // The turn closes: the row stays in the store, the delivery passes.
    let c = rusqlite::Connection::open(&db).map_err(|e| e.to_string())?;
    c.execute(
        "update session_v2 set time_idle = 40 where id = 'ses_ajena'",
        [],
    )
    .map_err(|e| e.to_string())?;
    drop(c);

    let (rc, out, err) = m.entregar_env(ID, &["--commit", &sha, "--completo"], &env);
    assert_eq!(rc, 0, "una sesión inactiva ajena no frena: {out}{err}");
    let recibo: Value = serde_json::from_str(out.trim()).map_err(|e| format!("recibo: {e}"))?;
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    Ok(())
}

/// [regla:sesion-ajena] (SESION-AJENA-VIVA, criterion 2): freeing the idle
/// foreign row does not weaken `validate`'s dirty-tree guard: an
/// uncommitted write still refuses the delivery.
#[test]
fn arbol_sucio_sigue_frenando_con_sesion_ajena_inactiva() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let dir = m.dir.to_string_lossy().to_string();
    let db = tienda_de_sesiones(&m.base, &[("ses_ajena", dir.as_str(), "PM-x", 20, 40)])?;
    let db_s = db.to_string_lossy().to_string();
    std::fs::write(m.dir.join("sin-commit.txt"), "x\n").map_err(|e| e.to_string())?;
    let sha = m.tip.clone();
    let (rc, out, err) = m.entregar_env(
        ID,
        &["--commit", &sha, "--completo"],
        &[("OPENCODE_DB", db_s.as_str())],
    );
    assert_eq!(rc, 2, "el árbol sucio sigue frenando: {out}{err}");
    assert!(err.contains("[regla:limpio]"), "{err}");
    Ok(())
}

/// HEAD-UN-DUENO (D6, criterion 2): after a red gate the same attempt may
/// re-deliver a new commit; the previous one is replaced and the new head's
/// `Entregado` event records it on the live attempt.
#[test]
fn a_new_commit_redelivers_the_same_attempt_after_a_red_gate() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.evidencia_verde(&m.arbol(&m.tip))?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &m.tip, "--completo"]);
    assert_eq!(rc, 0, "{out}{err}");
    let primero: Value = serde_json::from_str(out.trim()).map_err(|e| format!("recibo: {e}"))?;
    assert_eq!(primero["commit"], json!(m.tip), "{primero}");
    // The gate runs and goes red: it writes the receipt back to `lanzado`
    // (gate_ejecutar::best_effort_lanzado, through the receipt projector)
    // and keeps the delivered commit.
    {
        let pid = relay_core::ids::PedidoId::nuevo(ID).map_err(|e| e.to_string())?;
        let mut base =
            relay_log::conectar(&relay_log::ruta_db(&m.root)).map_err(|e| e.to_string())?;
        relay_log::registrar_recibo(
            &mut base,
            &m.root,
            &pid,
            &json!({"status": "lanzado"}),
            &relay_core::tiempo::ahora_iso(),
            "gate-cola",
            "gate-cola",
        )
        .map_err(|e| e.to_string())?;
    }
    // The dev fixes it in the same worktree: a new commit of the same attempt.
    std::fs::write(m.dir.join("hecho.txt"), "y\n").map_err(|e| e.to_string())?;
    correr(&m.dir, "git", &["commit", "-qam", "corrección"])?;
    let nuevo = correr(&m.dir, "git", &["rev-parse", "HEAD"])?;
    m.evidencia_verde(&m.arbol(&nuevo))?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &nuevo, "--completo"]);
    assert_eq!(rc, 0, "{out}{err}");
    let segundo: Value = serde_json::from_str(out.trim()).map_err(|e| format!("reentrega: {e}"))?;
    assert_eq!(
        segundo["commit"],
        json!(nuevo),
        "the previous delivery is replaced: {segundo}"
    );
    // The event that records it: an `Entregado` of the live attempt at the
    // new head (the red left the pedido in `Trabajando`).
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).map_err(|e| e.to_string())?;
    let (veces, intento): (i64, String) = base
        .query_row(
            "SELECT COUNT(*), COALESCE(MAX(intento), '') FROM eventos
              WHERE tipo = 'Entregado' AND pedido = ?1
                AND json_extract(datos, '$.Entregado.head') = ?2",
            rusqlite::params![ID, nuevo],
            |fila| Ok((fila.get(0)?, fila.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    assert_eq!(veces, 1, "one Entregado of the new head");
    assert_eq!(intento, "I-1", "the same live attempt");
    Ok(())
}

/// RETRY-TRAE-DEVOLUCION criterio 4: entregar el SHA devuelto del pedido
/// previo del ticket se rechaza nombrando esa devolución (en `main` la
/// entrega sigue a la cola, así el `assert` sobre el rechazo falla, no la
/// compilación).
#[test]
fn entregar_el_sha_devuelto_del_pedido_previo_se_rechaza() -> Result<(), String> {
    use relay_request::recibo_escritor::{actualizar, Cambio};
    let m = Mundo::nuevo()?;
    let viejo = "RT-1--PM-x--000";
    let mut datos = serde_json::Map::new();
    datos.insert("ticket".into(), json!("RT-1"));
    datos.insert("commit".into(), json!(m.tip));
    datos.insert("motivo".into(), json!("falta evidencia"));
    datos.insert("causa".into(), json!("revision-calidad"));
    datos.insert(
        "revision".into(),
        json!({"veredicto": "devuelve", "motivo": "falta evidencia",
               "causa": "revision-calidad", "por": "PM-x",
               "fecha": "2026-12-14T10:00:00+00:00", "commit": m.tip}),
    );
    actualizar(
        &m.root,
        viejo,
        &Cambio {
            a: Some("superseded".into()),
            datos,
            ..Cambio::default()
        },
        "revisar-test",
    )
    .map_err(|e| e.to_string())?;
    let sha = m.tip.clone();
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha]);
    assert_eq!(rc, 2, "el SHA devuelto no se entrega: {out}{err}");
    assert!(err.contains("SHA devuelto"), "{err}");
    assert!(
        err.contains(viejo),
        "el rechazo nombra la devolución: {err}"
    );
    assert!(err.contains(TRAILER), "{err}");
    Ok(())
}

/// REWORK-BASE-MAIN: a refused `entregar` notifies the PM (rule, pedido,
/// commit, expected base) instead of ending silent-Caido; a repeated
/// identical refusal does not spam the PM.
#[test]
fn a_rejected_delivery_notifies_the_pm() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    correr(&m.dir, "git", &["checkout", "-q", "--orphan", "huerfana"])?;
    std::fs::write(m.dir.join("suelta.txt"), "x\n").map_err(|e| e.to_string())?;
    correr(&m.dir, "git", &["add", "suelta.txt"])?;
    correr(&m.dir, "git", &["commit", "-q", "-m", "huerfana"])?;
    let huerfano = correr(&m.dir, "git", &["rev-parse", "HEAD"])?;
    let (rc, _out, err) = m.entregar(ID, &["--commit", &huerfano]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("[regla:base]"), "{err}");
    let buzon = std::fs::read_to_string(m.root.join("PM-x.md")).unwrap_or_default();
    for espera in [
        "[aviso] entrega rechazada",
        ID,
        "[regla:base]",
        &huerfano[..12],
    ] {
        if !buzon.contains(espera) {
            return Err(format!("PM mailbox without {espera:?}: {buzon}"));
        }
    }
    let (rc, _out2, err2) = m.entregar(ID, &["--commit", &huerfano]);
    assert_eq!(rc, 2, "{err2}");
    let buzon2 = std::fs::read_to_string(m.root.join("PM-x.md")).unwrap_or_default();
    assert_eq!(
        buzon2.matches("entrega rechazada").count(),
        1,
        "a repeated identical refusal does not spam the PM: {buzon2}"
    );
    Ok(())
}

/// Criterion 4: the ticket deletes Python code (single net criterion).
/// PY-RESIDUO-WORKTREE extends it to the whole residual worktree group.
#[test]
fn neto_python_is_negative() -> Result<(), String> {
    let raiz = repo_root();
    for muerto in [
        "scripts/worktree/delivery.py",
        "scripts/worktree/base_red.py",
        "scripts/worktree/approvals.py",
        "scripts/worktree/state.py",
        "scripts/worktree/evidence.py",
        "scripts/worktree/origin.py",
        "scripts/worktree/close.py",
        "scripts/worktree/register.py",
        "scripts/cli/dev_worktree.py",
    ] {
        if raiz.join(muerto).exists() {
            return Err(format!("{muerto} sigue en el árbol"));
        }
    }
    Ok(())
}

/// Minimal opencode store for the delivered dev session `ses-1`: one
/// assistant message, tool parts added as the scenario advances.
fn tienda_de_sesion(dir: &Path) -> Result<PathBuf, String> {
    let db = dir.join("opencode.db");
    let c = rusqlite::Connection::open(&db).map_err(|e| e.to_string())?;
    c.execute_batch(
        "create table session (id text primary key); \
         create table message (id text primary key, session_id text, \
         time_created integer, time_updated integer, data text); \
         create table part (message_id text, session_id text, data text);",
    )
    .map_err(|e| e.to_string())?;
    c.execute("insert into session (id) values ('ses-1')", [])
        .map_err(|e| e.to_string())?;
    c.execute(
        "insert into message (id, session_id, time_created, time_updated, data) \
         values ('m1', 'ses-1', 1, 1, '{\"role\":\"assistant\"}')",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(db)
}

/// Minimal opencode `session_v2` store: `(id, directorio, titulo, busy,
/// idle)` per unarchived row.
fn tienda_de_sesiones(
    dir: &Path,
    filas: &[(&str, &str, &str, i64, i64)],
) -> Result<PathBuf, String> {
    let db = dir.join("opencode.db");
    let c = rusqlite::Connection::open(&db).map_err(|e| e.to_string())?;
    c.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
         directory text, time_archived integer, time_busy integer, time_idle integer);",
    )
    .map_err(|e| e.to_string())?;
    for (id, directorio, titulo, busy, idle) in filas {
        c.execute(
            "insert into session_v2 (id, parent_id, title, directory, time_archived, \
             time_busy, time_idle) values (?1, null, ?2, ?3, null, ?4, ?5)",
            rusqlite::params![id, titulo, directorio, busy, idle],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(db)
}

/// One tool part of `ses-1`, as the harness store records it.
fn parte(db: &Path, data: &str) -> Result<(), String> {
    let c = rusqlite::Connection::open(db).map_err(|e| e.to_string())?;
    c.execute(
        "insert into part (message_id, session_id, data) values ('m1', 'ses-1', ?1)",
        [data],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// ENTREGA-USO-MAPAS: `[entrega.mapas]` counts the dev session's own calls
/// from the harness detail reader. No orientation over a changed file warns
/// naming it; a new file without its existence query warns; both present
/// prints nothing; an unreadable record delivers with the receipt note.
/// None refuses (BUROCRACIA-DEV, dueño 2026-12-21).
#[test]
fn mapas_de_la_sesion_gobiernan_la_entrega() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    std::fs::write(
        m.app.join(".agent-relay").join("proyecto.toml"),
        "gate_entrega = [\"exit 1\"]\n\n[entrega.mapas]\n\
         orientar = [\"mcview --orient\"]\nexiste = [\"mcview --exists\"]\n",
    )
    .map_err(|e| e.to_string())?;
    let db = tienda_de_sesion(&m.base)?;
    let db_s = db.to_string_lossy().to_string();
    let env = [("OPENCODE_DB", db_s.as_str())];
    let sha = m.tip.clone();

    // BUROCRACIA-DEV: a missing query warns and the delivery goes on.
    let (rc, out, err) = m.entregar_env(ID, &["--commit", &sha, "--revisar"], &env);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("[regla:mapas] aviso"), "{out}");
    assert!(out.contains("mcview --orient hecho.txt"), "{out}");

    // The MCP tool credits like the CLI: `mcview --orient` covers
    // `mcview_orient` (MAPA-COMO-HERRAMIENTA).
    parte(
        &db,
        r#"{"type":"tool","tool":"mcview_orient","state":{"input":{"target":"hecho.txt"}}}"#,
    )?;
    let (rc, out, err) = m.entregar_env(ID, &["--commit", &sha, "--revisar"], &env);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("mcview --exists hecho.txt"), "{out}");
    assert!(!out.contains("no orientó"), "{out}");

    parte(
        &db,
        r#"{"type":"tool","tool":"bash","state":{"input":{"command":"mcview --exists hecho.txt"}}}"#,
    )?;
    let (rc, out, err) = m.entregar_env(ID, &["--commit", &sha, "--revisar"], &env);
    assert_eq!(rc, 0, "{out}{err}");
    let corto: Value = serde_json::from_str(out.trim()).map_err(|e| format!("revisar: {e}"))?;
    assert_eq!(corto["status"], json!("listo-para-entregar"), "{corto}");

    // Unreadable record: no refusal, the note reaches the receipt.
    m.evidencia_verde(&m.arbol(&sha))?;
    let (rc, out, err) = m.entregar_env(
        ID,
        &["--commit", &sha, "--completo"],
        &[("OPENCODE_DB", "/no/existe/opencode.db")],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("mapas: sin registro"), "{out}");
    let recibo = relay_log::receipt_at(&m.root, ID).unwrap_or(Value::Null);
    assert_eq!(recibo["mapas"], json!("sin registro"), "{recibo}");
    Ok(())
}

/// BASE-DE-TRABAJO-UNICA: a dev that synced with main after launch is not
/// asked the existence query for a file main brought. The rule reads the
/// dev's work from its merge base with the current main, not from the
/// launch base (#2119 was refused over a main file).
#[test]
fn mapas_no_piden_existencia_de_archivos_de_main() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    std::fs::write(
        m.app.join(".agent-relay").join("proyecto.toml"),
        "gate_entrega = [\"exit 1\"]\n\n[entrega.mapas]\n\
         orientar = [\"mcview --orient\"]\nexiste = [\"mcview --exists\"]\n",
    )
    .map_err(|e| e.to_string())?;
    // Main advances with a new file; the dev syncs with it.
    std::fs::write(m.app.join("de_main.txt"), "m\n").map_err(|e| e.to_string())?;
    correr(&m.app, "git", &["add", "de_main.txt"])?;
    correr(&m.app, "git", &["commit", "-q", "-m", "main avanza"])?;
    correr(&m.app, "git", &["push", "-q", "origin", "main"])?;
    correr(&m.dir, "git", &["merge", "-q", "--no-edit", "origin/main"])?;
    let sha = correr(&m.dir, "git", &["rev-parse", "HEAD"])?;

    let db = tienda_de_sesion(&m.base)?;
    let db_s = db.to_string_lossy().to_string();
    let env = [("OPENCODE_DB", db_s.as_str())];
    for comando in ["mcview --orient hecho.txt", "mcview --exists hecho.txt"] {
        parte(
            &db,
            &format!(
                r#"{{"type":"tool","tool":"bash","state":{{"input":{{"command":"{comando}"}}}}}}"#
            ),
        )?;
    }
    let (rc, out, err) = m.entregar_env(ID, &["--commit", &sha, "--revisar"], &env);
    assert!(!err.contains("de_main.txt"), "{err}");
    assert_eq!(rc, 0, "{out}{err}");
    Ok(())
}

impl Mundo {
    /// Commits `texto` as the worktree's `.agent-relay/proyecto.toml` (the
    /// gate judges the delivered tree's config, never the checkout's) and
    /// returns the new HEAD.
    fn config_en_worktree(&self, texto: &str) -> Result<String, String> {
        let cfg = self.dir.join(".agent-relay").join("proyecto.toml");
        if let Some(padre) = cfg.parent() {
            std::fs::create_dir_all(padre).map_err(|e| e.to_string())?;
        }
        std::fs::write(&cfg, texto).map_err(|e| e.to_string())?;
        correr(&self.dir, "git", &["add", ".agent-relay/proyecto.toml"])?;
        correr(
            &self.dir,
            "git",
            &["commit", "-q", "-m", "config de seleccion"],
        )?;
        correr(&self.dir, "git", &["rev-parse", "HEAD"])
    }

    /// The book rows of this gestión, as the delivery book wrote them.
    fn libro(&self) -> Vec<Value> {
        let gestion = self.root.parent().unwrap_or(&self.root);
        relay_log::gate::rows_for(gestion)
    }
}

/// ENTREGA-SIN-REPETIR-SUITE: `--probar` corre la selección del gate con el
/// comando que declara `proyecto.toml` (no cargo), registra su fila en el
/// libro y no la repite; el `entregar` siguiente la reutiliza sin encolar.
#[test]
fn probar_runs_and_registers_the_selection_so_entregar_reuses_it() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.recibo_lanzado()?;
    let corridas = m.base.join("corridas.txt");
    let config = format!(
        "gate_entrega = [\"printf '%s\\n' {{seleccion}} >> '{corridas}' && mkdir -p target && \
         printf '<testsuite tests=\\\"1\\\" failures=\\\"0\\\"><testcase classname=\\\"t\\\" name=\\\"ok\\\"/></testsuite>' \
         > target/junit.xml\"]\n\
         junit = [\"target/junit.xml\"]\n\
         [seleccion]\n\
         unidades = \"crates\"\n\
         grafo = \"ninguno\"\n\
         por_unidad = \"{{unidad}}\"\n\
         todas = \"todas\"\n",
        corridas = escaped_path(&corridas),
    );
    let sha = m.config_en_worktree(&config)?;
    // 1. Corre la selección declarada (una fase no-cargo) y la registra.
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--probar"]);
    assert_eq!(rc, 0, "{out}{err}");
    let probado: Value = serde_json::from_str(out.trim()).map_err(|e| format!("probar: {e}"))?;
    assert_eq!(probado["status"], json!("seleccion-verde"), "{probado}");
    let corrida = std::fs::read_to_string(&corridas).unwrap_or_default();
    assert!(
        corrida.contains("todas"),
        "el comando sale de proyecto.toml, no de cargo: {corrida:?}"
    );
    let arbol = m.arbol(&sha);
    let fila = m
        .libro()
        .into_iter()
        .find(|f| f.get("tree").and_then(Value::as_str) == Some(arbol.as_str()))
        .unwrap_or(Value::Null);
    assert_eq!(fila["modo"], json!("seleccion"), "{fila}");
    assert_eq!(fila["resultado"], json!("ok-incremental"), "{fila}");
    // 2. La misma selección sobre el mismo árbol no se corre dos veces.
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--probar"]);
    assert_eq!(rc, 0, "{out}{err}");
    let reusado: Value = serde_json::from_str(out.trim()).map_err(|e| format!("probar 2: {e}"))?;
    assert_eq!(reusado["status"], json!("seleccion-reusada"), "{reusado}");
    assert_eq!(
        std::fs::read_to_string(&corridas)
            .unwrap_or_default()
            .lines()
            .count(),
        1,
        "un verde registrado no se repite"
    );
    // 3. El entregar real la reutiliza: recibo delivered, sin gate encolado.
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--completo"]);
    assert_eq!(rc, 0, "{out}{err}");
    let recibo: Value = serde_json::from_str(out.trim()).map_err(|e| format!("entregar: {e}"))?;
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    assert!(recibo.get("gate_pedido").is_none(), "{recibo}");
    Ok(())
}

/// ENTREGA-SIN-REPETIR-SUITE: una selección roja no deja un verde en el libro
/// y el rechazo nombra el test fallido.
#[test]
fn probar_red_selection_rejects_naming_the_test() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.recibo_lanzado()?;
    let config = "gate_entrega = [\"echo {seleccion} && mkdir -p target && \
                  printf '<testsuite tests=\\\"1\\\" failures=\\\"1\\\"><testcase classname=\\\"t\\\" name=\\\"falla\\\"><failure message=\\\"x\\\"/></testcase></testsuite>' \
                  > target/junit.xml; exit 1\"]\n\
                  junit = [\"target/junit.xml\"]\n\
                  [seleccion]\n\
                  unidades = \"crates\"\n\
                  grafo = \"ninguno\"\n\
                  por_unidad = \"{unidad}\"\n\
                  todas = \"todas\"\n";
    let sha = m.config_en_worktree(config)?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--probar"]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(err.contains("[regla:seleccion]"), "{err}");
    assert!(err.contains("t > falla"), "{err}");
    let arbol = m.arbol(&sha);
    let verde = m.libro().into_iter().any(|f| {
        f.get("tree").and_then(Value::as_str) == Some(arbol.as_str())
            && f.get("resultado").and_then(Value::as_str) == Some("ok-incremental")
    });
    assert!(!verde, "un rojo no deja verde en el libro");
    Ok(())
}

/// SELECCION-CON-ENTORNO-DEL-GATE: un árbol con veredicto verde del gate
/// (`already_green`) no vuelve a correr la selección en `--probar`.
#[test]
fn probar_reuses_the_gate_green_of_the_tree_without_running() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.recibo_lanzado()?;
    let corridas = m.base.join("corridas.txt");
    let config = format!(
        "gate_entrega = [\"printf '%s\\n' {{seleccion}} >> '{corridas}' && exit 1\"]\n\
         junit = [\"target/junit.xml\"]\n\
         [seleccion]\n\
         unidades = \"crates\"\n\
         grafo = \"ninguno\"\n\
         por_unidad = \"{{unidad}}\"\n\
         todas = \"todas\"\n",
        corridas = escaped_path(&corridas),
    );
    let sha = m.config_en_worktree(&config)?;
    let arbol = m.arbol(&sha);
    std::fs::write(
        m.app.join(".git").join("relay-gate-verde"),
        format!("{arbol}\n"),
    )
    .map_err(|e| e.to_string())?;
    let (rc, out, err) = m.entregar(ID, &["--commit", &sha, "--probar"]);
    assert_eq!(rc, 0, "{out}{err}");
    let probado: Value = serde_json::from_str(out.trim()).map_err(|e| format!("probar: {e}"))?;
    assert_eq!(probado["status"], json!("seleccion-reusada"), "{probado}");
    assert!(
        !corridas.exists(),
        "un árbol verde del gate no corre la selección"
    );
    Ok(())
}

/// SELECCION-CON-ENTORNO-DEL-GATE: el `TMPDIR` del dev no llega a la
/// selección; corre con el temporal aislado y corto del gate.
#[test]
fn probar_ignores_the_dev_temp_dir() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.recibo_lanzado()?;
    let largo = m.base.join("tmp-del-dev").join("x".repeat(60));
    std::fs::create_dir_all(&largo).map_err(|e| e.to_string())?;
    let config = "gate_entrega = [\"echo {seleccion} && [ ${#TMPDIR} -lt 80 ] && mkdir -p target && \
                  printf '<testsuite tests=\\\"1\\\" failures=\\\"0\\\"><testcase classname=\\\"t\\\" name=\\\"ok\\\"/></testsuite>' \
                  > target/junit.xml\"]\n\
                  junit = [\"target/junit.xml\"]\n\
                  [seleccion]\n\
                  unidades = \"crates\"\n\
                  grafo = \"ninguno\"\n\
                  por_unidad = \"{unidad}\"\n\
                  todas = \"todas\"\n";
    let sha = m.config_en_worktree(config)?;
    let tmpdir = largo.to_string_lossy().to_string();
    let (rc, out, err) =
        m.entregar_env(ID, &["--commit", &sha, "--probar"], &[("TMPDIR", &tmpdir)]);
    assert_eq!(rc, 0, "{out}{err}");
    let probado: Value = serde_json::from_str(out.trim()).map_err(|e| format!("probar: {e}"))?;
    assert_eq!(probado["status"], json!("seleccion-verde"), "{probado}");
    Ok(())
}
