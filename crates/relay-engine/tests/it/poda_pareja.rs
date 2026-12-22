//! PODA-PAREJA: a receipt reaching a final state retires its worktree and
//! local branch (motor effect, `cerrar` guards), orphan worktrees are swept
//! once per tick, and build caches have a machine cap with LRU trim that
//! never touches a live dev's `target`.
//!
//! Fixture: a real repository (bare `origin`, app checkout pushed to
//! `main`, the managed dev worktree on `dev/<ID>` with one commit, its
//! launch record and `delivered` receipt), like the `cerrar` CLI tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

use relay_core::testkit::repo::Repo;
use relay_engine::lanzador::encolar::Puerto;

/// Harness port doubles for the retirement tests: the one liveness
/// question goes to `estado`, never to the shape of the datum.
struct PuertoFalso {
    estado: Option<&'static str>,
}

impl Puerto for PuertoFalso {
    fn corriendo(&self, _entry: &Value) -> Option<bool> {
        self.estado.map(|e| e == "ocupada")
    }
    fn estado(&self, _sid: &str) -> Option<&'static str> {
        self.estado
    }
    fn turno_ok(&self, _sid: &str) -> bool {
        false
    }
}

fn ocupada() -> PuertoFalso {
    PuertoFalso {
        estado: Some("ocupada"),
    }
}

fn idle() -> PuertoFalso {
    PuertoFalso {
        estado: Some("inactiva"),
    }
}

fn sin_harness() -> PuertoFalso {
    PuertoFalso { estado: None }
}

const ID: &str = "TK-1--PM-a--001";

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
    gestion: PathBuf,
    root: PathBuf,
    dir: PathBuf,
    rama: String,
}

impl Mundo {
    /// One delivered request. With `integrado`, its commit also reaches
    /// `origin/main` (the merge landed); without it, only the branch is
    /// pushed. `session` is the launch entry's session (`""` = the dev is
    /// gone; a named `ses_…` session counts as alive, fail closed).
    fn nuevo(session: &str, integrado: bool) -> Result<Self, String> {
        Self::nuevo_con(ID, session, integrado)
    }

    fn nuevo_con(id: &str, session: &str, integrado: bool) -> Result<Self, String> {
        let repo = Repo::new().map_err(|e| e.to_string())?;
        let base = repo.base().to_path_buf();
        let app = repo.app().to_path_buf();
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(app.join(".agent-relay")).map_err(|e| e.to_string())?;
        std::fs::write(
            app.join(".agent-relay").join("proyecto.toml"),
            format!(
                "gestion = '{}'\n[resources]\nbuild_dirs = [\"target\"]\n",
                gestion.display()
            ),
        )
        .map_err(|e| e.to_string())?;
        let m = Mundo {
            _repo: repo,
            base,
            app,
            gestion,
            root,
            dir: PathBuf::new(),
            rama: String::new(),
        };
        let (dir, rama) = m.agregar(id, session, integrado)?;
        Ok(Mundo { dir, rama, ..m })
    }

    /// One more delivered request in the same repo and gestion (its own
    /// worktree, launch record and receipt). Returns its directory and
    /// branch. Appends to the launch log, never rewrites it.
    fn agregar(
        &self,
        id: &str,
        session: &str,
        integrado: bool,
    ) -> Result<(PathBuf, String), String> {
        let dir = relay_core::fs::worktrees_root(&self.app).join(id);
        self.agregar_en_dir(id, session, integrado, &dir)
    }

    /// Like [`Self::agregar`] but the worktree is born at an explicit
    /// `dir` (a test that plants one in a specific root: the new
    /// registry root, the legacy root, a shared root).
    fn agregar_en_dir(
        &self,
        id: &str,
        session: &str,
        integrado: bool,
        dir: &Path,
    ) -> Result<(PathBuf, String), String> {
        correr(&self.app, "git", &["fetch", "-q", "origin"])?;
        let base_sha = correr(&self.app, "git", &["rev-parse", "origin/main"])?;
        let dir = dir.to_path_buf();
        let rama = format!("dev/{id}");
        let dir_s = dir.to_string_lossy().to_string();
        // From `origin/main`, not local `main`: an integrated push lands
        // straight on the remote ref, so local `main` is stale afterwards
        // and a second request branched from it would not fast-forward.
        correr(
            &self.app,
            "git",
            &["worktree", "add", "-q", "-b", &rama, &dir_s, "origin/main"],
        )?;
        // Per-request content: a later request branches from the integrated
        // tip, which already holds an earlier `hecho.txt`, so identical
        // content would leave nothing to commit.
        std::fs::write(dir.join("hecho.txt"), id).map_err(|e| e.to_string())?;
        correr(&dir, "git", &["add", "hecho.txt"])?;
        correr(&dir, "git", &["commit", "-q", "-m", "entrega"])?;
        correr(&dir, "git", &["push", "-q", "origin", &rama])?;
        let tip = correr(&dir, "git", &["rev-parse", "HEAD"])?;
        if integrado {
            correr(
                &self.app,
                "git",
                &["push", "-q", "origin", &format!("{tip}:refs/heads/main")],
            )?;
            correr(&self.app, "git", &["fetch", "-q", "origin"])?;
        }
        std::fs::create_dir_all(dir.join("target")).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("target").join("blob.o"), b"output").map_err(|e| e.to_string())?;
        let app_s = self.app.to_string_lossy().to_string();
        let ticket = id.split("--").next().unwrap_or(id).to_string();
        let entry = json!({"id": id, "project": app_s, "branch": rama, "base": base_sha,
            "gestion": self.gestion.to_string_lossy(), "directory": dir_s, "session": session,
            "ticket": ticket, "pm": "PM-a"});
        let gitdir = self.app.join(".git").join("worktrees").join(id);
        std::fs::write(gitdir.join("relay-dev.json"), entry.to_string())
            .map_err(|e| e.to_string())?;
        {
            use std::io::Write;
            let mut log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.root.join(".lanzar").join("log"))
                .map_err(|e| e.to_string())?;
            writeln!(log, "{entry}").map_err(|e| e.to_string())?;
        }
        let mut recibo = entry.clone();
        recibo["status"] = json!("delivered");
        recibo["commit"] = json!(tip);
        std::fs::write(
            self.root.join(".lanzar").join(format!("{id}.delivery")),
            recibo.to_string(),
        )
        .map_err(|e| e.to_string())?;
        Ok((dir, rama))
    }

    /// The receipt reaches `discarded` through the single writer
    /// (`recibo_escritor`), the way a repair or `descartar` writes it:
    /// carrying `motivo` and `causa`, which the live projection requires
    /// for the `Descartado` transition (fail-closed otherwise).
    fn descartar_por_escritor(&self) -> Result<Value, String> {
        self.descartar_para(ID)
    }

    /// The receipt `id` reaches `discarded` through the single writer,
    /// the way a repair or `descartar` writes it.
    fn descartar_para(&self, id: &str) -> Result<Value, String> {
        let mut datos = serde_json::Map::new();
        datos.insert("motivo".into(), json!("poda-test: stale launch retired"));
        datos.insert("causa".into(), json!("poda-test: stale launch retired"));
        let cambio = relay_request::recibo_escritor::Cambio {
            a: Some("discarded".to_string()),
            datos,
            ..Default::default()
        };
        relay_request::recibo_escritor::actualizar(&self.root, id, &cambio, "poda-test")
    }

    fn rama_existe(&self) -> bool {
        Self::rama_existe_en(&self.app, &self.rama)
    }

    fn rama_existe_para(&self, rama: &str) -> bool {
        Self::rama_existe_en(&self.app, rama)
    }

    fn rama_existe_en(app: &Path, rama: &str) -> bool {
        correr(
            app,
            "git",
            &["rev-parse", "--verify", &format!("refs/heads/{rama}")],
        )
        .is_ok()
    }
}

// Criterion: a receipt moving to `discarded` through the single writer
// retires its worktree and local branch on the motor effect.
#[test]
fn discarded_por_el_escritor_unico_retira_worktree_y_rama() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    let hecho = m.descartar_por_escritor()?;
    assert_eq!(hecho["status"], json!("discarded"), "{hecho}");
    let lineas = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, None);
    assert!(!m.dir.exists(), "the worktree goes: {lineas:?}");
    assert!(!m.rama_existe(), "the local branch goes: {lineas:?}");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("worktree")),
        "the removal is reported: {lineas:?}"
    );
    Ok(())
}

// Criterion: with a live session the final receipt's worktree is kept and
// the reason is reported. Liveness is the harness answer (`ocupada`),
// never the shape of the datum.
#[test]
fn discarded_con_sesion_viva_conserva_y_informa() -> Result<(), String> {
    let m = Mundo::nuevo("ses_viva123", true)?;
    m.descartar_por_escritor()?;
    let lineas = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, Some(&ocupada()));
    assert!(m.dir.is_dir(), "a live session keeps the worktree");
    assert!(m.rama_existe(), "and its branch");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("live session")),
        "the keep is reported with its reason: {lineas:?}"
    );
    Ok(())
}

// WORKTREE-SESION-VIVA-REAL: a terminal request whose opencode session is
// idle retires its worktree.
#[test]
fn terminal_con_sesion_idle_retira_su_worktree() -> Result<(), String> {
    let m = Mundo::nuevo("ses_idle_1", true)?;
    m.descartar_por_escritor()?;
    let lineas = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, Some(&idle()));
    assert!(!m.dir.exists(), "an idle session retires the worktree");
    assert!(!m.rama_existe(), "and its branch: {lineas:?}");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("worktree")),
        "the removal is reported: {lineas:?}"
    );
    Ok(())
}

// WORKTREE-SESION-VIVA-REAL: a terminal request whose session runs keeps
// its worktree with the `live session` reason.
#[test]
fn terminal_con_sesion_en_curso_conserva_live_session() -> Result<(), String> {
    let m = Mundo::nuevo("ses_run_1", true)?;
    m.descartar_por_escritor()?;
    let lineas = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, Some(&ocupada()));
    assert!(m.dir.is_dir(), "a running session keeps the worktree");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("live session in the worktree")),
        "the keep names the live session: {lineas:?}"
    );
    Ok(())
}

// WORKTREE-SESION-VIVA-REAL: when the harness cannot be asked, the
// terminal worktree is kept fail-closed with that reason.
#[test]
fn terminal_con_harness_no_consultable_conserva_con_esa_razon() -> Result<(), String> {
    let m = Mundo::nuevo("ses_x_1", true)?;
    m.descartar_por_escritor()?;
    let lineas =
        crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, Some(&sin_harness()));
    assert!(m.dir.is_dir(), "an unanswerable harness keeps the worktree");
    assert!(m.rama_existe(), "and its branch");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("harness no consultable")),
        "the keep names the reason: {lineas:?}"
    );
    Ok(())
}

// WORKTREE-SESION-VIVA-REAL (rework): a terminal request of another
// harness (claude, uuid sid) never reads dead through the opencode port:
// it is kept fail-closed with `harness no consultable`, even when the
// port would answer `ocupada` for any sid it is asked about.
#[test]
fn terminal_con_harness_claude_conserva_con_no_consultable() -> Result<(), String> {
    let m = Mundo::nuevo("ses_run_1", true)?;
    m.descartar_por_escritor()?;
    fijar_harness(&m, "claude", "3f9a8b7c-1d2e-4f5a-9b8c-7d6e5f4a3b2c")?;
    let lineas = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, Some(&ocupada()));
    assert!(m.dir.is_dir(), "another harness keeps the worktree");
    assert!(m.rama_existe(), "and its branch");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("harness no consultable")),
        "the keep names the reason: {lineas:?}"
    );
    Ok(())
}

/// The launch record and the receipt carry the entry's harness and
/// session: rewriting both stands in for a request launched by that
/// harness.
fn fijar_harness(m: &Mundo, harness: &str, session: &str) -> Result<(), String> {
    for nombre in ["log".to_string(), format!("{ID}.delivery")] {
        let ruta = m.root.join(".lanzar").join(&nombre);
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&ruta).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        doc["harness"] = json!(harness);
        doc["session"] = json!(session);
        std::fs::write(&ruta, format!("{doc}\n")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// Criterion (sweep plan): `discarded` is a final state for the sweep, in
// either spelling.
#[test]
fn plan_sweep_treats_discarded_as_final() {
    use relay_engine::recursos::{plan_sweep, Candidate};
    for estado in ["discarded", "descartado"] {
        let rows = plan_sweep(
            vec![Candidate {
                directory: PathBuf::from("/wt-x"),
                request: Some(ID.into()),
                status: Some(estado.into()),
            }],
            &|_| false,
            &|_| false,
        );
        assert_eq!(rows[0].action, "free-all", "{estado}: {}", rows[0].action);
    }
}

// Guard (`cerrar`'s): uncommitted changes keep the worktree, reported.
#[test]
fn discarded_con_cambios_sin_commit_conserva_y_informa() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    std::fs::write(m.dir.join("suelto.txt"), "wip").map_err(|e| e.to_string())?;
    m.descartar_por_escritor()?;
    let lineas = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, None);
    assert!(m.dir.is_dir(), "dirty worktree stays: {lineas:?}");
    assert!(
        m.dir.join("suelto.txt").is_file(),
        "the uncommitted file stays"
    );
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("uncommitted")),
        "the keep is reported: {lineas:?}"
    );
    Ok(())
}

// Guard: an unpushed, unintegrated commit keeps the branch (it holds the
// commits); the worktree still goes.
#[test]
fn discarded_con_commit_fuera_de_main_conserva_solo_la_rama() -> Result<(), String> {
    let m = Mundo::nuevo("", false)?;
    m.descartar_por_escritor()?;
    let lineas = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, None);
    assert!(!m.dir.exists(), "the worktree goes: {lineas:?}");
    assert!(m.rama_existe(), "the branch holds the commit: {lineas:?}");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("branch kept")),
        "{lineas:?}"
    );
    Ok(())
}

fn sin_recibo(m: &Mundo) -> Result<(), String> {
    std::fs::remove_file(m.root.join(".lanzar").join(format!("{ID}.delivery")))
        .map_err(|e| e.to_string())
}

// Criterion: an orphan worktree whose branch is already in main is swept.
#[test]
fn huerfano_sin_recibo_con_rama_en_main_es_barrido() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    sin_recibo(&m)?;
    assert!(m.dir.is_dir());
    let lineas = relay_engine::recursos::sweep_orphans_con_tope(
        &m.root,
        &m.app,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
    .lines;
    assert!(!m.dir.exists(), "swept: {lineas:?}");
    assert!(!m.rama_existe(), "branch swept too: {lineas:?}");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("worktree")),
        "{lineas:?}"
    );
    Ok(())
}

// Guard: an orphan whose branch never reached main is kept and reported.
#[test]
fn huerfano_sin_recibo_con_rama_fuera_de_main_se_conserva() -> Result<(), String> {
    let m = Mundo::nuevo("", false)?;
    sin_recibo(&m)?;
    let lineas = relay_engine::recursos::sweep_orphans_con_tope(
        &m.root,
        &m.app,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
    .lines;
    assert!(m.dir.is_dir(), "kept: {lineas:?}");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("not in origin/main")),
        "{lineas:?}"
    );
    Ok(())
}

// Criterion: an orphan with a final receipt but no launch entry (a repair
// discarded it) is swept through its marker.
#[test]
fn huerfano_con_recibo_final_sin_entrada_es_barrido() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    m.descartar_por_escritor()?;
    std::fs::remove_file(m.root.join(".lanzar").join("log")).map_err(|e| e.to_string())?;
    let lineas = relay_engine::recursos::sweep_orphans_con_tope(
        &m.root,
        &m.app,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
    .lines;
    assert!(!m.dir.exists(), "swept through the marker: {lineas:?}");
    assert!(!m.rama_existe(), "{lineas:?}");
    Ok(())
}

// Criterion: caches over the cap trim LRU down to the cap, never touching
// a protected (live dev) target.
#[test]
fn cache_trim_recorta_lru_y_respeta_protegidos() {
    use relay_engine::recursos::{trim_build_caches, CacheCandidate};
    let raiz = tempfile::tempdir().unwrap();
    let crea = |nombre: &str, bytes: usize| {
        let d = raiz.path().join(nombre);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("blob.o"), vec![7u8; bytes]).unwrap();
        d
    };
    // Oldest is the protected live target; then two cache dirs, oldest first.
    let protegido = crea("target-vivo", 6000);
    std::thread::sleep(std::time::Duration::from_millis(30));
    let viejo = crea("cache-vieja", 2000);
    std::thread::sleep(std::time::Duration::from_millis(30));
    let nuevo = crea("cache-nueva", 2000);
    let lineas = trim_build_caches(
        4500,
        vec![
            CacheCandidate {
                dir: protegido.clone(),
                protected: true,
            },
            CacheCandidate {
                dir: viejo.clone(),
                protected: false,
            },
            CacheCandidate {
                dir: nuevo.clone(),
                protected: false,
            },
        ],
    );
    assert!(protegido.join("blob.o").is_file(), "the live target stays");
    assert!(!viejo.exists(), "LRU goes first: {lineas:?}");
    assert!(!nuevo.exists(), "then the next until under cap: {lineas:?}");
    assert!(
        lineas.iter().any(|l| l.contains("over cap")),
        "still over (only the protected dir is left) and reported: {lineas:?}"
    );
    // Under the cap nothing moves.
    let chico = crea("cache-chica", 100);
    let lineas = trim_build_caches(
        4500,
        vec![CacheCandidate {
            dir: chico.clone(),
            protected: false,
        }],
    );
    assert!(lineas.is_empty(), "{lineas:?}");
    assert!(chico.is_dir());
}

// The one machine key: `[topes] cache_build_max_gb` of the relay config dir.
#[test]
fn cache_build_max_gb_se_lee_de_la_config_de_maquina() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        relay_engine_base::cupo::cache_build_max_gb(Some(dir.path())),
        None
    );
    std::fs::write(
        dir.path().join("config.toml"),
        "[topes]\ncache_build_max_gb = 2.5\n",
    )
    .unwrap();
    assert_eq!(
        relay_engine_base::cupo::cache_build_max_gb(Some(dir.path())),
        Some(2.5)
    );
    assert_eq!(
        relay_engine_base::cupo::cache_build_max_bytes(Some(dir.path())),
        Some(2_500_000_000)
    );
    std::fs::write(
        dir.path().join("config.toml"),
        "[topes]\ncache_build_max_gb = 3\n",
    )
    .unwrap();
    assert_eq!(
        relay_engine_base::cupo::cache_build_max_bytes(Some(dir.path())),
        Some(3_000_000_000)
    );
    std::fs::write(
        dir.path().join("config.toml"),
        "[topes]\ncache_build_max_gb = 0\n",
    )
    .unwrap();
    assert_eq!(
        relay_engine_base::cupo::cache_build_max_gb(Some(dir.path())),
        None,
        "zero declares no cap"
    );
}

struct Graba;

impl relay_engine_motor::daemon::Avisar for Graba {
    fn avisar(&mut self, _r: &Path, _p: &str, _t: &str, _e: Option<&str>, _x: &str, _c: &str) {}
}

// Scope 4: a paused project's final prune still runs on the tick; the
// launch side does not (no heartbeat, no rules for it).
#[test]
fn proyecto_pausado_poda_finales_en_el_tick() -> Result<(), String> {
    use relay_engine_motor::daemon::{tick, Tick, RELAY_PROCESOS_ALARMA, SIN_LATIDO_MIN};
    let m = Mundo::nuevo("", true)?;
    m.descartar_por_escritor()?;
    let casa = m.base.join("casa");
    std::fs::create_dir_all(&casa).map_err(|e| e.to_string())?;
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n\
             [[pausado]]\ngestion = '{}'\n",
            m.app.display(),
            m.gestion.display(),
            m.gestion.display()
        ),
    )
    .map_err(|e| e.to_string())?;
    let fuente: Vec<(f64, f64)> = Vec::new();
    let mut graba = Graba;
    let reporte = tick(Tick {
        casa: &casa,
        ahora: 1_700_000_000.0,
        scheduled_wait_s: 60.0,
        sin_latido_min: SIN_LATIDO_MIN,
        drenar: false,
        fuente: &fuente,
        avisos: &mut graba,
        relay_procesos: 0,
        relay_umbral: RELAY_PROCESOS_ALARMA,
        sleep_hold: None,
        legacy: None,
        reconciliar: None,
        motor: None,
        tmp_roots: &[],
    });
    assert!(
        !m.dir.exists(),
        "the paused project's final worktree is pruned on the tick"
    );
    assert!(!m.rama_existe(), "and its branch");
    assert!(
        reporte.proyectos.is_empty(),
        "paused projects are not attended: {:?}",
        reporte.proyectos
    );
    assert!(
        !m.gestion
            .join(".sesiones")
            .join("motor")
            .join("latido.json")
            .exists(),
        "no heartbeat: the tick does not run the paused project"
    );
    Ok(())
}

// Rework M-4100, point 1: an unreadable event base must not sweep
// anything. Before the fix the receipt map came back empty on error,
// every worktree looked receipt-less, and this orphan (tip already in
// main, no live session) was retired.
#[test]
fn recibos_ilegibles_no_barren_nada() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    sin_recibo(&m)?;
    // The event base exists but cannot be read: its receipts table is
    // gone, so the enumeration query fails (the occupied/unreadable
    // base of M-4100), while the file receipt was removed above.
    let ruta = relay_log::ruta_db(&m.root);
    {
        let base = relay_log::conectar(&ruta).map_err(|e| e.to_string())?;
        base.execute_batch("DROP TABLE recibos")
            .map_err(|e| e.to_string())?;
    }
    let lineas = relay_engine::recursos::sweep_orphans_con_tope(
        &m.root,
        &m.app,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
    .lines;
    assert!(
        m.dir.is_dir(),
        "unreadable receipts sweep nothing: {lineas:?}"
    );
    assert!(m.rama_existe(), "nor its branch: {lineas:?}");
    assert!(lineas.is_empty(), "not even a line: {lineas:?}");
    Ok(())
}

// Rework M-4100, point 1 (second guard): a freshly launched dev — no
// `session` in its marker yet, tip still equal to its base and therefore
// also in main — is kept, never swept.
#[test]
fn recien_lanzado_sin_session_y_sin_commit_propio_se_conserva() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    // Back to the base: no own commit, tip == base (still in origin/main).
    correr(&m.dir, "git", &["reset", "--hard", "-q", "HEAD~1"])?;
    sin_recibo(&m)?;
    // The marker loses the `session` key entirely (unknown, not empty).
    let gitdir = m.app.join(".git").join("worktrees").join(ID);
    let ruta = gitdir.join("relay-dev.json");
    let mut marcador: Value =
        serde_json::from_str(&std::fs::read_to_string(&ruta).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    marcador
        .as_object_mut()
        .expect("the marker is an object")
        .remove("session");
    std::fs::write(&ruta, marcador.to_string()).map_err(|e| e.to_string())?;
    let lineas = relay_engine::recursos::sweep_orphans_con_tope(
        &m.root,
        &m.app,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
    .lines;
    assert!(m.dir.is_dir(), "kept: {lineas:?}");
    assert!(m.rama_existe(), "and its branch: {lineas:?}");
    assert!(
        lineas
            .iter()
            .any(|l| l.contains(ID) && l.contains("session unknown")),
        "the keep is reported with its reason: {lineas:?}"
    );
    Ok(())
}

// Rework R3 (M-4112): the final-launch-entry proof reads no mailbox
// queue file. A discard already lands as a terminal receipt, and a
// terminal launch-log record is the same proof through `leer_registro`:
// an orphan still at its base (no own commit), dev gone and no receipt
// is swept on that record alone — the counterpart that keeps
// `recien_lanzado_..._se_conserva` honest (open record, kept).
#[test]
fn huerfano_sin_commit_propio_con_entrada_final_en_el_registro_es_barrido() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    // Back to the base: no own commit, tip == base (still in origin/main).
    correr(&m.dir, "git", &["reset", "--hard", "-q", "HEAD~1"])?;
    sin_recibo(&m)?;
    // No discarded queue file stands in the mailbox: the only final
    // proof is the launch-log record's terminal status.
    let cola_descartada = m.root.join(".lanzar").join(format!("{ID}.json.discarded"));
    assert!(
        !cola_descartada.exists(),
        "no queue file stages the discard"
    );
    let ruta_log = m.root.join(".lanzar").join("log");
    let mut entrada: Value =
        serde_json::from_str(&std::fs::read_to_string(&ruta_log).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    entrada["status"] = json!("discarded");
    std::fs::write(&ruta_log, format!("{entrada}\n")).map_err(|e| e.to_string())?;
    let lineas = relay_engine::recursos::sweep_orphans_con_tope(
        &m.root,
        &m.app,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
    .lines;
    assert!(!m.dir.exists(), "swept on the final log record: {lineas:?}");
    assert!(!m.rama_existe(), "branch swept too: {lineas:?}");
    Ok(())
}

// Rework M-4100, point 2: the shared `[resources.cache]` store is
// protected while a resource-slot holder lives; over the cap with a live
// holder it is not trimmed and the keep is reported.
#[test]
fn cache_compartida_con_titular_de_slot_vivo_no_se_toca() -> Result<(), String> {
    use relay_engine::lanzador::cupo_maquina::cache_candidates;
    use relay_gate::ranuras::{dir_ranuras, take_slot};
    let casa_slot = tempfile::tempdir().map_err(|e| e.to_string())?;
    let previo = std::env::var_os("AGENT_RELAY_DIR");
    std::env::set_var("AGENT_RELAY_DIR", casa_slot.path());
    let titular = take_slot(
        &dir_ranuras(casa_slot.path()),
        1,
        std::time::Duration::from_millis(10),
        &mut |_| {},
    )
    .map_err(|e| e.to_string())?;
    let raiz = tempfile::tempdir().map_err(|e| e.to_string())?;
    let app = raiz.path().join("app");
    let compartida = raiz.path().join("compartida");
    std::fs::create_dir_all(app.join(".agent-relay")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&compartida).map_err(|e| e.to_string())?;
    std::fs::write(compartida.join("blob.o"), vec![7u8; 6000]).map_err(|e| e.to_string())?;
    std::fs::write(
        app.join(".agent-relay").join("proyecto.toml"),
        format!(
            "[resources]\nbuild_dirs = [\"target\"]\n\
             [resources.cache]\ndir = '{}'\n",
            compartida.display()
        ),
    )
    .map_err(|e| e.to_string())?;
    let gestion = raiz.path().join("gestion");
    let candidatos = cache_candidates(&[(app.clone(), gestion)]);
    let lineas = relay_engine::recursos::trim_build_caches(1000, candidatos);
    drop(titular);
    match previo {
        Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
        None => std::env::remove_var("AGENT_RELAY_DIR"),
    }
    assert!(
        compartida.join("blob.o").is_file(),
        "the shared cache in use is untouched: {lineas:?}"
    );
    assert!(
        lineas
            .iter()
            .any(|l| l.contains("kept") && l.contains("over cap")),
        "the keep over the cap is reported: {lineas:?}"
    );
    Ok(())
}

// Rework M-4100, point 3: a kept worktree is reported once per reason,
// not on every tick; when the reason changes it is reported again.
#[test]
fn kept_no_se_repite_con_el_mismo_motivo() -> Result<(), String> {
    let m = Mundo::nuevo("ses_viva123", true)?;
    m.descartar_por_escritor()?;
    let primera = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, Some(&ocupada()));
    assert!(
        primera
            .iter()
            .any(|l| l.contains(ID) && l.contains("live session")),
        "first tick reports: {primera:?}"
    );
    let segunda = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, Some(&ocupada()));
    assert!(
        !segunda.iter().any(|l| l.contains(ID)),
        "same reason, next tick: silent: {segunda:?}"
    );
    assert!(m.dir.is_dir(), "still kept");
    // The reason changes (session gone, worktree dirty): reported again.
    // FUENTE-UNICA-S6: the launch record is the receipt row (table wins
    // when non-empty). The single writer refuses terminal receipts, so the
    // test clears the session in the row and the frozen files directly.
    {
        let ruta_log = m.root.join(".lanzar").join("log");
        let mut entrada: Value =
            serde_json::from_str(&std::fs::read_to_string(&ruta_log).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        entrada["session"] = json!("");
        std::fs::write(&ruta_log, format!("{entrada}\n")).map_err(|e| e.to_string())?;
        let ruta_recibo = m.root.join(".lanzar").join(format!("{ID}.delivery"));
        if let Ok(texto) = std::fs::read_to_string(&ruta_recibo) {
            if let Ok(mut recibo) = serde_json::from_str::<Value>(&texto) {
                recibo["session"] = json!("");
                let _ = std::fs::write(&ruta_recibo, format!("{recibo}\n"));
            }
        }
        let ruta_db = relay_log::ruta_db(&m.root);
        if let Some(base) = relay_log::connect_if_present(&ruta_db) {
            let _ = base.execute(
                "UPDATE recibos SET datos = json_set(datos, '$.session', '') WHERE id = ?1",
                [ID],
            );
        }
    }
    std::fs::write(m.dir.join("suelto.txt"), "wip").map_err(|e| e.to_string())?;
    let tercera = crate::reconcile_terminal(&m.root, &relay_git::arbol::GitCli, Some(&ocupada()));
    assert!(
        tercera
            .iter()
            .any(|l| l.contains(ID) && l.contains("uncommitted")),
        "a new reason reports again: {tercera:?}"
    );
    Ok(())
}

// WORKTREES-CERRADOS: the pass collects at most N per pass, oldest first;
// the rest waits for the next pass. An integrated pedido loses its
// worktree in the pass.
#[test]
fn poda_con_tope_retira_n_por_pasada() -> Result<(), String> {
    use relay_engine::recursos::reconcile_terminal_con_tope;
    const ID2: &str = "TK-7--PM-a--002";
    const ID3: &str = "TK-8--PM-a--003";
    let m = Mundo::nuevo("", true)?;
    let (dir2, rama2) = m.agregar(ID2, "", true)?;
    let (dir3, rama3) = m.agregar(ID3, "", true)?;
    for id in [ID, ID2, ID3] {
        m.descartar_para(id)?;
    }
    let git = &relay_git::arbol::GitCli;
    let ahora = 1_700_000_000.0;
    let primera = reconcile_terminal_con_tope(&m.root, git, None, ahora, 2);
    assert_eq!(primera.reviewed, 2, "the cap stops the pass: {primera:?}");
    assert_eq!(primera.lines.len(), 2);
    assert!(!m.dir.exists(), "oldest first: {primera:?}");
    assert!(!dir2.exists(), "second: {primera:?}");
    assert!(!m.rama_existe_para(&rama2), "its branch: {primera:?}");
    assert!(dir3.is_dir(), "over the cap it waits");
    assert!(m.rama_existe_para(&rama3), "and its branch");
    let segunda = reconcile_terminal_con_tope(&m.root, git, None, ahora, 2);
    assert_eq!(
        segunda.reviewed, 1,
        "the next pass retires the rest: {segunda:?}"
    );
    assert!(!dir3.exists(), "an integrated pedido loses its worktree");
    assert!(!m.rama_existe_para(&rama3), "and its branch: {segunda:?}");
    Ok(())
}

// WORKTREES-CERRADOS rework, point 1 (starvation): kept worktrees never
// consume the pass cap, so a removable worktree sorted behind any number
// of kept ones is still retired in the first pass — the cap counts
// removals only.
#[test]
fn poda_con_tope_alcanza_al_ultimo_tras_conservados() -> Result<(), String> {
    use relay_engine::recursos::reconcile_terminal_con_tope;
    let m = Mundo::nuevo("", true)?;
    // The fixture's own request stays dirty (kept) ...
    std::fs::write(m.dir.join("suelto.txt"), "wip").map_err(|e| e.to_string())?;
    m.descartar_por_escritor()?;
    // ... plus one more kept ahead of the removable one: two kept in
    // all, which already fills the cap of 2 below, so a pass that
    // counted kept worktrees against the cap would never reach the
    // removable one. More kept fixtures would only add git work, not
    // proof ...
    const ID2: &str = "TK-2--PM-a--002";
    let (dir2, _) = m.agregar(ID2, "", true)?;
    std::fs::write(dir2.join("suelto.txt"), "wip").map_err(|e| e.to_string())?;
    m.descartar_para(ID2)?;
    // ... and the removable one sorts last.
    const FIN: &str = "TK-9--PM-a--009";
    let (dir_fin, rama_fin) = m.agregar(FIN, "", true)?;
    m.descartar_para(FIN)?;
    let git = &relay_git::arbol::GitCli;
    let primera = reconcile_terminal_con_tope(&m.root, git, None, 1_700_000_000.0, 2);
    assert!(
        !dir_fin.exists(),
        "the last removable goes in the first pass: {primera:?}"
    );
    assert!(
        !m.rama_existe_para(&rama_fin),
        "and its branch: {primera:?}"
    );
    assert_eq!(
        primera.reviewed, 1,
        "the cap counts removals only: {primera:?}"
    );
    assert!(m.dir.is_dir(), "the kept stay: {primera:?}");
    assert_eq!(
        primera.lines.iter().filter(|l| l.contains("kept")).count(),
        2,
        "each kept is still reported once, as a log line: {primera:?}"
    );
    Ok(())
}

// WORKTREES-CERRADOS + AVISOS-SOLO-ACCION: a worktree with uncommitted
// changes is kept and reported once as a log line (a fact, never a
// mailbox row for its owner); the next pass stays silent.
#[test]
fn poda_conserva_una_vez_como_hecho() -> Result<(), String> {
    use relay_engine::recursos::reconcile_terminal_con_tope;
    let m = Mundo::nuevo("", true)?;
    std::fs::write(m.dir.join("suelto.txt"), "wip").map_err(|e| e.to_string())?;
    m.descartar_por_escritor()?;
    let git = &relay_git::arbol::GitCli;
    let ahora = 1_700_000_000.0;
    let primera = reconcile_terminal_con_tope(&m.root, git, None, ahora, 10);
    assert!(m.dir.is_dir(), "dirty worktree stays");
    assert!(
        primera
            .lines
            .iter()
            .any(|l| l.contains(ID) && l.contains("uncommitted")),
        "names the request and the reason, as a fact line: {primera:?}"
    );
    let segunda = reconcile_terminal_con_tope(&m.root, git, None, ahora + 700.0, 10);
    assert!(
        segunda.lines.is_empty(),
        "same reason, next pass: no new line: {segunda:?}"
    );
    assert!(m.dir.is_dir(), "still kept");
    Ok(())
}

// AVISO-CONSERVA-SOLO-DEV: a lens (`REV-*`) or the PO's own request
// (`--PO-*`), which have no launch entry by design, still keep their
// worktree when final — but produce no PM notice. One whose worktree is
// already gone from disk produces nothing at all.
#[test]
fn poda_no_avisa_por_un_worktree_sin_dev_sin_lanzamiento() -> Result<(), String> {
    use relay_engine::recursos::reconcile_terminal_con_tope;
    use relay_engine::recursos::PruneOutcome;
    // File-only inbox (no launch log, no base): a final receipt whose
    // worktree exists is kept as `no launch entry`, like the real
    // lens/own-request shape.
    let caso = |id: &str, existe: bool| -> Result<PruneOutcome, String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let wt = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = if existe {
            wt.path().to_path_buf()
        } else {
            root.path().join("ausente")
        };
        let lanzar = root.path().join(".lanzar");
        std::fs::create_dir_all(&lanzar).map_err(|e| e.to_string())?;
        let recibo = json!({"id": id, "status": "discarded", "directory": dir.to_string_lossy(), "ticket": "TK-1", "pm": "PM-a"});
        std::fs::write(lanzar.join(format!("{id}.delivery")), recibo.to_string())
            .map_err(|e| e.to_string())?;
        let salida = reconcile_terminal_con_tope(
            root.path(),
            &relay_git::arbol::GitCli,
            None,
            1_700_000_000.0,
            10,
        );
        if existe {
            assert!(
                dir.is_dir(),
                "sin lanzamiento se conserva igual: {salida:?}"
            );
            assert!(
                salida
                    .lines
                    .iter()
                    .any(|l| l.contains(id) && l.contains("no launch entry")),
                "el recibo final sí se ve y se conserva sin lanzamiento: {salida:?}"
            );
        } else {
            assert!(
                salida.lines.is_empty(),
                "sin worktree en disco tampoco hay línea: {salida:?}"
            );
        }
        drop(root);
        Ok(salida)
    };
    for (id, existe) in [
        ("REV-TK-1--0123456789ab--sintetica", true),
        ("TK-2--PO-9", true),
        ("REV-TK-3--0123456789ab--sintetica", false),
    ] {
        let _salida = caso(id, existe)?;
    }
    Ok(())
}

// AVISO-CONSERVA-SOLO-DEV + AVISOS-SOLO-ACCION: a real dev whose branch
// commit never reached a remote still keeps its branch, reported as a
// fact line (never a mailbox row).
#[test]
fn poda_conserva_la_rama_de_un_dev_sin_push() -> Result<(), String> {
    use relay_engine::recursos::reconcile_terminal_con_tope;
    let m = Mundo::nuevo("", false)?;
    m.descartar_por_escritor()?;
    let salida = reconcile_terminal_con_tope(
        &m.root,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        10,
    );
    assert!(
        m.rama_existe(),
        "la rama sin integrar se conserva: {salida:?}"
    );
    assert!(
        salida.lines.iter().any(|l| l.contains("branch kept")),
        "con el motivo, como hecho: {salida:?}"
    );
    Ok(())
}

// WORKTREES-CERRADOS + AVISOS-SOLO-ACCION: a worktree with a live
// process is kept and reported as a fact line, never a mailbox row.
#[test]
fn poda_conserva_sesion_viva_como_hecho() -> Result<(), String> {
    use relay_engine::recursos::reconcile_terminal_con_tope;
    let m = Mundo::nuevo("ses_viva123", true)?;
    m.descartar_por_escritor()?;
    let salida = reconcile_terminal_con_tope(
        &m.root,
        &relay_git::arbol::GitCli,
        Some(&ocupada()),
        1_700_000_000.0,
        10,
    );
    assert!(m.dir.is_dir(), "a live process keeps the worktree");
    assert!(
        salida.lines.iter().any(|l| l.contains("live session")),
        "with the reason, as a fact line: {salida:?}"
    );
    Ok(())
}

/// The transition's retire effect, end to end: a `Descartado` event queues
/// the retire in the outbox and one drain pass runs it over the fixture.
fn descartar_transicion(m: &Mundo) -> rusqlite::Connection {
    let mut base = relay_log::esquema::conectar(&relay_log::ruta_db(&m.root)).expect("eventos.db");
    let pid = relay_core::ids::PedidoId::nuevo(ID).expect("id");
    let semilla = relay_core::estado::Pedido::nuevo(
        pid.clone(),
        relay_core::ids::Ticket::nuevo("TK-1").expect("ticket"),
        m.rama.clone(),
    );
    let en = relay_core::evento::Instante::nuevo("2026-12-16T12:00:00Z").expect("instante");
    let tx = base.transaction().expect("tx");
    relay_log::sembrar(&tx, &semilla, en.as_str()).expect("sembrar");
    tx.commit().expect("commit");
    let evento = relay_core::evento::Evento::Descartado {
        pedido: pid,
        motivo: "poda-test".to_string(),
        actor: relay_core::evento::Actor::nuevo("test").expect("actor"),
        en,
    };
    relay_log::registrar(&mut base, &evento, "poda-test", None).expect("registrar");
    base
}

fn drenar_efectos(m: &Mundo, base: &rusqlite::Connection) -> Vec<String> {
    let efectos = relay_engine::efectos_motor::EfectosMotor::new(&m.root);
    relay_avisos::drenar::entregar_avisos(base, &m.root, 1_800_000_000, &efectos)
        .expect("entregar avisos")
        .lineas
}

fn po_texto(m: &Mundo) -> Result<String, String> {
    let buzon = relay_notify::Mailbox::new(&m.root, "PO").map_err(|e| e.to_string())?;
    Ok(buzon
        .messages()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|msg| msg.text)
        .collect::<Vec<_>>()
        .join("\n"))
}

// WORKTREE-AL-CERRAR: the discard transition itself retires a clean,
// fully pushed worktree and its branch (no periodic sweep involved).
#[test]
fn la_transicion_descartado_retira_worktree_y_rama_limpios() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    let base = descartar_transicion(&m);
    drenar_efectos(&m, &base);
    assert!(!m.dir.exists(), "el worktree de un pedido limpio se retira");
    assert!(!m.rama_existe(), "y su rama local");
    Ok(())
}

// WORKTREE-AL-CERRAR + AVISOS-SOLO-ACCION: a commit outside every remote
// keeps the worktree and leaves the keep as a drain-report fact naming
// the path and the commit — never a mailbox row.
#[test]
fn la_transicion_descartado_conserva_y_avisa_con_commits_sin_remoto() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    std::fs::write(m.dir.join("pendiente.txt"), "sin push").map_err(|e| e.to_string())?;
    correr(&m.dir, "git", &["add", "pendiente.txt"])?;
    correr(&m.dir, "git", &["commit", "-q", "-m", "commit sin push"])?;
    let sha = correr(
        &m.dir,
        "git",
        &["rev-list", "--abbrev-commit", "HEAD", "--not", "--remotes"],
    )?;
    assert!(!sha.is_empty(), "el commit no está en remoto");
    let base = descartar_transicion(&m);
    let lineas = drenar_efectos(&m, &base);
    assert!(
        m.dir.is_dir(),
        "el worktree con commits sin remoto se conserva"
    );
    assert!(m.rama_existe(), "y también la rama");
    let texto = lineas.join("\n");
    assert!(
        texto.contains(&m.dir.to_string_lossy().to_string()),
        "el hecho nombra la ruta: {texto}"
    );
    assert!(texto.contains(&sha), "y el SHA {sha}: {texto}");
    assert!(po_texto(&m)?.is_empty(), "ninguna fila en el buzón PO");
    Ok(())
}

// WORKTREE-AL-CERRAR: the retire is idempotent: once the worktree and its
// branch are gone, repeating it completes without a notice and recreates
// nothing.
#[test]
fn la_transicion_descartado_retirar_es_idempotente() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    let base = descartar_transicion(&m);
    drenar_efectos(&m, &base);
    assert!(
        !m.dir.exists() && !m.rama_existe(),
        "el primer retiro completo"
    );
    let otra =
        relay_engine::recursos::retirar_de_transicion(&m.root, ID, &relay_git::arbol::GitCli, None);
    assert_eq!(otra.aviso, None, "repetir el retiro no avisa: {otra:?}");
    assert!(
        otra.linea.contains("ya retirado"),
        "la segunda corrida lo reconoce: {}",
        otra.linea
    );
    assert!(!m.dir.exists() && !m.rama_existe(), "y nada vuelve");
    Ok(())
}

// WORKTREE-AL-CERRAR + AVISOS-SOLO-ACCION: only a clean tree is retired:
// uncommitted changes keep the worktree and its branch, with the reason
// in the drain-report fact, never in a mailbox row.
#[test]
fn la_transicion_descartado_conserva_y_avisa_arbol_sucio() -> Result<(), String> {
    let m = Mundo::nuevo("", true)?;
    std::fs::write(m.dir.join("sin-commit.txt"), "wip").map_err(|e| e.to_string())?;
    let base = descartar_transicion(&m);
    let lineas = drenar_efectos(&m, &base);
    assert!(m.dir.is_dir(), "un árbol sucio conserva el worktree");
    assert!(m.rama_existe(), "y también la rama");
    let texto = lineas.join("\n");
    assert!(
        texto.contains("uncommitted changes"),
        "el hecho dice por qué se conserva: {texto}"
    );
    assert!(po_texto(&m)?.is_empty(), "ninguna fila en el buzón PO");
    Ok(())
}

// The orphan sweep reads both worktrees roots while the legacy one
// drains: an integrated orphan planted in the new registry root and
// one in the legacy root beside the repo are both retired.
#[test]
fn sweep_covers_worktrees_in_both_roots() -> Result<(), String> {
    let casa_dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let casa = casa_dir.path().to_path_buf();
    let previo = std::env::var_os("AGENT_RELAY_DIR");
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let m = Mundo::nuevo("", true)?;
    let id_nuevo = "TK-NUEVO--PM-a--002";
    let dir_nuevo = casa.join("worktrees/app").join(id_nuevo);
    m.agregar_en_dir(id_nuevo, "", true, &dir_nuevo)?;
    let id_legado = "TK-LEGADO--PM-a--003";
    let dir_legado = m.base.join(".scrum-worktrees/app").join(id_legado);
    m.agregar_en_dir(id_legado, "", true, &dir_legado)?;
    for id in [id_nuevo, id_legado] {
        std::fs::remove_file(m.root.join(".lanzar").join(format!("{id}.delivery")))
            .map_err(|e| e.to_string())?;
    }
    // Building the fixture re-pinned the registry at its own base;
    // point it back at the shared casa the new root was planted in.
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let lineas = relay_engine::recursos::sweep_orphans_con_tope(
        &m.root,
        &m.app,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
    .lines;
    match previo {
        Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
        None => std::env::remove_var("AGENT_RELAY_DIR"),
    }
    assert!(!dir_nuevo.exists(), "new root swept: {lineas:?}");
    assert!(!dir_legado.exists(), "legacy root swept: {lineas:?}");
    Ok(())
}

// Two repositories named `app` share the new root: sweeping one must
// leave the other's worktree (and branch) alone, even though the
// other's orphan worktree would retire cleanly as its own.
#[test]
fn sweep_leaves_the_other_same_named_repos_worktree_alone() -> Result<(), String> {
    let casa_dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let casa = casa_dir.path().to_path_buf();
    let previo = std::env::var_os("AGENT_RELAY_DIR");
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let a = Mundo::nuevo_con("TK-SEED-A--PM-a--004", "", true)?;
    let b = Mundo::nuevo_con("TK-SEED-B--PM-a--005", "", true)?;
    // Plant one integrated orphan per repo in the same shared root
    // (`app` is both repos' name), then sweep as the first repo.
    let id_a = "TK-A--PM-a--006";
    let dir_a = casa.join("worktrees/app").join(id_a);
    a.agregar_en_dir(id_a, "", true, &dir_a)?;
    std::fs::remove_file(a.root.join(".lanzar").join(format!("{id_a}.delivery")))
        .map_err(|e| e.to_string())?;
    let id_b = "TK-B--PM-a--007";
    let dir_b = casa.join("worktrees/app").join(id_b);
    b.agregar_en_dir(id_b, "", true, &dir_b)?;
    std::fs::remove_file(b.root.join(".lanzar").join(format!("{id_b}.delivery")))
        .map_err(|e| e.to_string())?;
    let rama_b = format!("dev/{id_b}");
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let lineas = relay_engine::recursos::sweep_orphans_con_tope(
        &a.root,
        &a.app,
        &relay_git::arbol::GitCli,
        None,
        1_700_000_000.0,
        relay_engine::recursos::PRUNE_PASS_CAP,
    )
    .lines;
    match previo {
        Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
        None => std::env::remove_var("AGENT_RELAY_DIR"),
    }
    assert!(!dir_a.exists(), "own worktree swept: {lineas:?}");
    assert!(
        dir_b.exists(),
        "the other same-named repo's worktree stays: {lineas:?}"
    );
    assert!(
        b.rama_existe_para(&rama_b),
        "and its branch too: {lineas:?}"
    );
    Ok(())
}

// Cache candidates count worktrees in both roots (new registry root
// and legacy root beside the repo) while the legacy one drains.
#[test]
fn cache_candidates_cover_both_worktree_roots() -> Result<(), String> {
    use relay_engine::lanzador::cupo_maquina::cache_candidates;
    let raiz = tempfile::tempdir().map_err(|e| e.to_string())?;
    let casa = raiz.path().join("casa");
    let previo = std::env::var_os("AGENT_RELAY_DIR");
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let app = raiz.path().join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).map_err(|e| e.to_string())?;
    std::fs::write(
        app.join(".agent-relay").join("proyecto.toml"),
        "[resources]\nbuild_dirs = [\"target\"]\n",
    )
    .map_err(|e| e.to_string())?;
    let gestion = raiz.path().join("gestion");
    let wt_nuevo = casa.join("worktrees/app/wt-nuevo");
    let wt_viejo = raiz.path().join(".scrum-worktrees/app/wt-viejo");
    for wt in [&wt_nuevo, &wt_viejo] {
        std::fs::create_dir_all(wt.join("target")).map_err(|e| e.to_string())?;
        std::fs::write(wt.join("target/blob.o"), b"output").map_err(|e| e.to_string())?;
    }
    let candidatos = cache_candidates(&[(app, gestion)]);
    match previo {
        Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
        None => std::env::remove_var("AGENT_RELAY_DIR"),
    }
    let dirs: Vec<PathBuf> = candidatos.iter().map(|c| c.dir.clone()).collect();
    assert!(
        dirs.contains(&wt_nuevo.join("target")),
        "new root counted: {dirs:?}"
    );
    assert!(
        dirs.contains(&wt_viejo.join("target")),
        "legacy root counted: {dirs:?}"
    );
    Ok(())
}
