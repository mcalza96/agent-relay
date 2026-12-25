//! SKILL-TRAS-MERGE: a confirmed queue merge closes its row while the
//! installed-skill advance runs detached (`relay skill_al_dia --fondo`).
//! The production `gate_cola ejecutar` runs against a real project repo and
//! a bare origin, with a throwaway installed skill cloned from that origin:
//! after the merge lands, the row is already closed `ok` and only the
//! scheduled notice is on stdout; the fondo run then brings the skill to
//! the new main head and writes the `tarea=skill` cost row. A dirty skill
//! refuses the advance (one line, HEAD untouched) and the merge plus the
//! closed queue row stay intact. Under the suite the spawn itself is
//! skipped, so the tests drive the same `--fondo` command directly. The
//! fondo run takes the production build path with a fake `cargo` double
//! injected through `RELAY_CARGO`: it records every call and leaves a
//! fixture binary, so no test launches a real cargo build child.

#![allow(clippy::unwrap_used, clippy::expect_used)]
// The `gh` and gate doubles are `#!/bin/sh` scripts; Windows has no `sh`
// (WIN-CI-BLOQUEANTE).
#![cfg(unix)]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const REQUEST_ID: &str = "SK-1--PM-x--001";
const PR: u64 = 7;

const PUERTA: &str = r#"#!/bin/sh
mkdir -p r
printf '%s' '<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="ok"/></testsuite>' > r/a.xml
"#;

const GH: &str = r#"#!/bin/sh
if [ "$1" = "api" ]; then
  n=$(printf '%s' "$2" | sed 's#.*/pulls/##')
  head=$(cat "$GH_DIR/head_$n")
  printf '{"number":%s,"state":"open","draft":false,"merged":false,"title":"T-%s","html_url":"https://github.com/o/app/pull/%s","base":{"ref":"main","repo":{"full_name":"o/app"}},"head":{"ref":"rama-%s","sha":"%s","repo":{"full_name":"o/app"}}}' "$n" "$n" "$n" "$n" "$head"
  exit 0
fi
echo "unexpected gh call: $*" >&2
exit 1
"#;

/// Fake `cargo`: records its argv, one call per line, in `<script>.llamadas`,
/// then leaves `target/skill/relay` as a real build would — an executable
/// fixture whose `--build-head` prints the `RELAY_BUILD_HEAD` it was built
/// with. Lives outside the `gh` dir (off `PATH`): `RELAY_CARGO` is the seam.
const CARGO_FALSO: &str = r#"#!/bin/sh
echo "$@" >> "$0.llamadas"
mkdir -p target/skill
printf '#!/bin/sh\n' > target/skill/relay
printf 'echo %s\n' "$RELAY_BUILD_HEAD" >> target/skill/relay
chmod +x target/skill/relay
exit 0
"#;

/// Hermetic `git` for the fixture: every call runs with the test's own
/// temporary HOME (never the user's `~/.gitconfig`), no system config,
/// and an explicit default branch, so the fixture does not depend on the
/// machine's git setup. On the macOS CI runner the bare `init` used to
/// follow the runner's default branch (`master`, never pushed), so the
/// `clone` below checked out nothing and `rev-parse HEAD` failed there
/// while passing on machines defaulting to `main`.
fn git(home: &Path, dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Mundo {
    _tmp: tempfile::TempDir,
    app: PathBuf,
    bare: PathBuf,
    gestion: PathBuf,
    skill: PathBuf,
    casa: PathBuf,
    home: PathBuf,
    gh: PathBuf,
    cargo: PathBuf,
    main: String,
    skill_head: String,
}

impl Mundo {
    fn nuevo(skill_dirty: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base: PathBuf = relay_core::fs::canonical(tmp.path()).unwrap();
        let app = base.join("app");
        let bare = base.join("origin.git");
        let gestion = base.join("gestion");
        let inbox = gestion.join("inbox");
        let skill = base.join("skill");
        let casa = base.join("casa");
        std::env::set_var("AGENT_RELAY_DIR", &casa);
        let home = base.join("home");
        let gh = base.join("ghbin");
        let cargobin = base.join("cargobin");
        for dir in [
            &inbox.join(".lanzar"),
            &gestion.join(".sesiones"),
            &casa,
            &home,
            &gh,
            &cargobin,
            &app,
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        // The machine registry of the test: slots and disk floor isolated.
        // The floor must be positive: `disco_min_gb` ignores 0 and falls
        // back to the 20 GB default, which deferred every merge row
        // (`esperando-disco`, back to `encolado`) whenever the host had
        // less than 20 GB free.
        std::fs::write(
            casa.join("config.toml"),
            "[topes]\ngate_disco_min_gb = 0.001\n[resources]\nheavy_slots = 1\n",
        )
        .unwrap();
        std::fs::create_dir_all(gestion.join(".agent-relay")).unwrap();
        // The production binary reads the host disk floor (20 GB by
        // default) from this machine config: with less free on the host
        // the merge row defers unclaimed (`encolado`, no merge) and
        // these tests fail on the machine, not on the code. A positive
        // floor the temp volume always clears keeps them hermetic
        // (0 would fall back to the 20 GB default).
        std::fs::write(
            casa.join("config.toml"),
            "[topes]\ngate_disco_min_gb = 0.001\n",
        )
        .unwrap();
        std::fs::write(
            gestion.join(".agent-relay/proyecto.toml"),
            format!("gestion = '{}'\n", gestion.display()),
        )
        .unwrap();
        std::fs::write(gh.join("gh"), GH).unwrap();
        relay_core::fs::make_executable(&gh.join("gh")).unwrap();
        let cargo = cargobin.join("cargo");
        std::fs::write(&cargo, CARGO_FALSO).unwrap();
        relay_core::fs::make_executable(&cargo).unwrap();

        git(
            &home,
            &base,
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        git(
            &home,
            &bare,
            &["config", "receive.denyNonFastForwards", "true"],
        );
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "t@t"],
            vec!["config", "user.name", "t"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["remote", "add", "origin", "https://github.com/o/app.git"],
        ] {
            git(&home, &app, &args);
        }
        git(
            &home,
            &app,
            &[
                "config",
                &format!(
                    "url.{}.insteadOf",
                    relay_core::testkit::repo::url_git_local(&bare)
                ),
                "https://github.com/o/app.git",
            ],
        );
        std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            format!(
                "gate = [\"bash fx/puerta.sh\"]\njunit = [\"r/a.xml\"]\ngestion = '{}'\n[topes]\ngate_tope_s = 60\n",
                gestion.display()
            ),
        )
        .unwrap();
        std::fs::create_dir_all(app.join("fx")).unwrap();
        std::fs::write(app.join("fx/puerta.sh"), PUERTA).unwrap();
        relay_gate::arbol_generado::escribir_vigente(&app).unwrap();
        std::fs::write(app.join("a.txt"), "uno\n").unwrap();
        git(&home, &app, &["add", "-A"]);
        git(&home, &app, &["commit", "-q", "-m", "base"]);
        git(&home, &app, &["push", "-q", "origin", "main"]);
        git(&home, &app, &["fetch", "-q", "origin"]);
        let main = git(&home, &app, &["rev-parse", "HEAD"]);
        std::fs::write(app.join("a.txt"), "dos\n").unwrap();
        git(&home, &app, &["add", "-A"]);
        git(&home, &app, &["commit", "-q", "-m", "pr"]);
        let head = git(&home, &app, &["rev-parse", "HEAD"]);

        // The installed skill: a clone of the same origin, still at the
        // pre-merge main. The branch is explicit: the bare HEAD follows
        // the machine default otherwise, and the clone would check out
        // nothing on machines defaulting away from `main`.
        git(
            &home,
            &base,
            &[
                "clone",
                "-q",
                "-b",
                "main",
                &bare.to_string_lossy(),
                &skill.to_string_lossy(),
            ],
        );
        let skill_head = git(&home, &skill, &["rev-parse", "HEAD"]);
        assert_eq!(skill_head, main, "the skill starts at the old main");
        if skill_dirty {
            std::fs::write(skill.join("a.txt"), "sucio\n").unwrap();
        }
        std::fs::write(gh.join(format!("head_{PR}")), &head).unwrap();

        // One launch record plus its receipt (already closed: the
        // post-merge close is then a clean no-op and the merge verdict
        // stands on the push).
        let (directory, branch) = relay_engine_base::lanzamiento::ubicacion(&app, REQUEST_ID);
        let identidad = json!({
            "id": REQUEST_ID, "project": app.to_string_lossy(),
            "branch": branch, "base": main, "gestion": gestion.to_string_lossy(),
            "directory": directory.to_string_lossy(), "session": "ses-1",
        });
        let mut entry = identidad.clone();
        entry["ticket"] = json!("SK-1");
        entry["pm"] = json!("PM-x");
        std::fs::write(inbox.join(".lanzar/log"), entry.to_string() + "\n").unwrap();
        let mut recibo = identidad;
        recibo["ticket"] = json!("SK-1");
        recibo["pm"] = json!("PM-x");
        recibo["status"] = json!("closed");
        recibo["verified"] = json!(head);
        recibo["pr"] = json!(PR);
        recibo["pr_head"] = json!(head);
        recibo["commit"] = json!(head);
        std::fs::write(
            inbox.join(".lanzar").join(format!("{REQUEST_ID}.delivery")),
            recibo.to_string(),
        )
        .unwrap();

        // One queued merge row, as `mergear` enqueues it.
        let fila = json!({
            "id": "G-1", "seq": 1, "proyecto": "app", "nombre": "app",
            "sha": head, "tipo": "merge", "head": head, "pr": PR,
            "ticket": "SK-1", "clase": "mejora", "quien": "PM-x",
            "etapa": "merge", "estado": "encolado",
            "encolado_ts": 1_700_000_000.0,
            "encolado": "2024-01-01T00:00:00+00:00",
            "root": inbox.to_string_lossy(), "project": app.to_string_lossy(),
            "base": main,
            "origen": {"request_id": REQUEST_ID, "pr": PR},
        });
        std::fs::write(
            gestion.join(".sesiones/gate-cola.jsonl"),
            format!("{fila}\n"),
        )
        .unwrap();

        Mundo {
            _tmp: tmp,
            app,
            bare,
            gestion,
            skill,
            casa,
            home,
            gh,
            cargo,
            main,
            skill_head,
        }
    }

    fn ejecutar(&self) -> (i32, String, String) {
        let path = format!("{}:{}", self.gh.display(), std::env::var("PATH").unwrap());
        let out = relay_core::testkit::bin::relay!()
            .current_dir(&self.app)
            .args([
                "gate_cola",
                "ejecutar",
                &self.gestion.to_string_lossy(),
                "G-1",
            ])
            .env("PATH", path)
            .env("HOME", &self.home)
            .env("AGENT_RELAY_SKILL", &self.skill)
            .env("AGENT_RELAY_TEST_REPO", "1")
            .env(relay_core::entorno::CARGO, &self.cargo)
            .env("AGENT_RELAY_DIR", &self.casa)
            .env("GH_DIR", &self.gh)
            .env_remove("AGENT_RELAY_BUZON")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("AGENT_RELAY_GESTION")
            .env_remove("GESTION")
            .env_remove("AGENT_RELAY_SELF_HOSTED")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn ejecutar_fondo(&self) -> (i32, String, String) {
        // The detached `relay skill_al_dia --fondo <root>` the gate
        // schedules: under the suite the spawn itself is skipped, so the
        // test drives the same command directly. No suite marker here: the
        // publish path is the production one, and the build goes to the
        // fake `cargo` double injected through `RELAY_CARGO` — a real
        // skill-profile cargo build never runs.
        let path = format!("{}:{}", self.gh.display(), std::env::var("PATH").unwrap());
        let inbox = self.gestion.join("inbox");
        let out = relay_core::testkit::bin::relay!()
            .current_dir(&self.app)
            .args(["skill_al_dia", "--fondo"])
            .arg(&inbox)
            .env("PATH", path)
            .env("HOME", &self.home)
            .env("AGENT_RELAY_SKILL", &self.skill)
            .env(relay_core::entorno::CARGO, &self.cargo)
            .env_remove("AGENT_RELAY_TEST_REPO")
            .env("AGENT_RELAY_DIR", &self.casa)
            .env("GH_DIR", &self.gh)
            .env_remove("AGENT_RELAY_BUZON")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("AGENT_RELAY_GESTION")
            .env_remove("GESTION")
            .env_remove("AGENT_RELAY_SELF_HOSTED")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// Every fake-`cargo` call of this fixture, one argv line per call
    /// (empty when the build never ran).
    fn cargo_llamadas(&self) -> String {
        std::fs::read_to_string(self.cargo.with_extension("llamadas")).unwrap_or_default()
    }

    fn bare_main(&self) -> String {
        git(&self.home, &self.bare, &["rev-parse", "refs/heads/main"])
    }

    fn skill_head_now(&self) -> String {
        git(&self.home, &self.skill, &["rev-parse", "HEAD"])
    }

    fn fila_estado(&self) -> String {
        let texto =
            std::fs::read_to_string(self.gestion.join(".sesiones/gate-cola.jsonl")).unwrap();
        let fila: Value = texto
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v["id"] == "G-1")
            .unwrap();
        fila["estado"].as_str().unwrap().to_string()
    }
}

#[test]
fn a_confirmed_merge_advances_the_installed_skill_without_writing_a_cost_row() {
    let m = Mundo::nuevo(false);
    let (code, out, err) = m.ejecutar();
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");

    // The detached contract: the merge lands and the row closes while the
    // skill advance is only scheduled, not finished.
    let fusion = m.bare_main();
    assert_ne!(fusion, m.main, "the merge pushed a new main");
    assert_eq!(m.fila_estado(), "ok", "the queue row closed green");
    assert_eq!(
        out.lines()
            .filter(|l| *l == "avance de la skill en fondo")
            .count(),
        1,
        "one scheduled notice on stdout: {out}"
    );
    assert_eq!(
        m.skill_head_now(),
        m.skill_head,
        "the row closes before the background advance lands"
    );

    // The scheduled background advance, driven the way the detached spawn
    // runs it.
    let (code, fondo, err) = m.ejecutar_fondo();
    assert_eq!(code, 0, "stdout: {fondo}\nstderr: {err}");

    // Timing-aware: the skill lands on the new head once the background
    // advance finishes.
    let tope = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        if m.skill_head_now() == fusion {
            break;
        }
        assert!(
            std::time::Instant::now() < tope,
            "the installed skill sits at the new main head"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        fondo
            .lines()
            .any(|l| l.contains(&format!("avanzó {}", &fusion[..12]))),
        "one advance line on stdout: {fondo}\nstderr: {err}"
    );
    assert!(
        !m.gestion.join(".sesiones/costo-fondo.jsonl").exists(),
        "installing the skill writes no background cost row"
    );
    let llamadas = m.cargo_llamadas();
    assert_eq!(
        llamadas.lines().count(),
        1,
        "one build through the fake cargo (no real cargo child): {llamadas}"
    );
    assert!(
        llamadas.contains("--bin relay") && llamadas.contains("--profile"),
        "{llamadas}"
    );
    let declarado = Command::new(m.skill.join("bin/relay"))
        .arg("--build-head")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&declarado.stdout).trim(),
        fusion,
        "the fixture binary the fake build installed declares the new head"
    );
}

#[test]
fn a_dirty_skill_keeps_the_merge_intact_and_is_not_retried() {
    let m = Mundo::nuevo(true);
    let (code, out, err) = m.ejecutar();
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");

    assert_ne!(m.bare_main(), m.main, "the merge landed on main");
    assert_eq!(
        m.skill_head_now(),
        m.skill_head,
        "the dirty skill stays where it was"
    );
    assert_eq!(m.fila_estado(), "ok", "the row closed once, no retry loop");
    // The detached contract: the gate only schedules the background
    // advance; the refusal below comes from the fondo run.
    assert_eq!(
        out.lines()
            .filter(|l| *l == "avance de la skill en fondo")
            .count(),
        1,
        "the scheduled line is printed once: {out}"
    );

    let (code, fondo, err) = m.ejecutar_fondo();
    assert_eq!(code, 0, "stdout: {fondo}\nstderr: {err}");
    assert_eq!(
        m.skill_head_now(),
        m.skill_head,
        "the dirty skill stays where it was"
    );
    assert!(
        fondo.contains("[bloqueo] skill atrasada"),
        "the held line is printed once: {fondo}\nstderr: {err}"
    );
    assert!(
        !m.gestion.join(".sesiones/costo-fondo.jsonl").exists(),
        "a refused advance writes no background cost row, no loop"
    );
    assert_eq!(
        m.cargo_llamadas(),
        "",
        "a dirty skill is refused before any build: no cargo child at all"
    );
}

/// Signs and queues the request over `head` (typed events), as aprobar
/// and mergear leave it before the queue runs; the receipt already
/// projects it to `PrAbierta`.
fn en_cola_de_merge(root: &Path, head: &str) {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{PedidoId, Sha};
    let id = PedidoId::nuevo(REQUEST_ID.to_string()).unwrap();
    let actor = || Actor::nuevo("prueba").unwrap();
    let en = || Instante::nuevo("2026-12-16T00:00:00Z").unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let eventos = vec![
        Evento::Firmada {
            pedido: id.clone(),
            head: Sha::nuevo(head.to_string()).unwrap(),
            actor: actor(),
            en: en(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge {
            pedido: id,
            actor: actor(),
            en: en(),
        },
    ];
    for (n, evento) in eventos.into_iter().enumerate() {
        relay_log::registrar(&mut base, &evento, &format!("t/{REQUEST_ID}#{n}"), None).unwrap();
    }
}

/// CONFLICTO-DEVUELVE: a merge that conflicts with main returns the request
/// (`Devuelto`, a red verdict), so the PM can rebase and register the new
/// head. Before, the queue row ended `error` with no verdict and the
/// request stayed `EnColaMerge`, where no signature or requeue moves it.
#[test]
fn a_text_conflict_with_main_returns_the_request() {
    let m = Mundo::nuevo(false);
    let head = std::fs::read_to_string(m.gh.join(format!("head_{PR}"))).unwrap();
    // main moves the same line the PR changed.
    let otro = m._tmp.path().join("otro");
    git(
        &m.home,
        m._tmp.path(),
        &[
            "clone",
            "-q",
            "-b",
            "main",
            &m.bare.to_string_lossy(),
            &otro.to_string_lossy(),
        ],
    );
    for args in [
        vec!["config", "user.email", "t@t"],
        vec!["config", "user.name", "t"],
        vec!["config", "commit.gpgsign", "false"],
    ] {
        git(&m.home, &otro, &args);
    }
    std::fs::write(otro.join("a.txt"), "tres\n").unwrap();
    git(&m.home, &otro, &["commit", "-q", "-am", "main"]);
    git(&m.home, &otro, &["push", "-q", "origin", "main"]);
    let main_movido = m.bare_main();
    let root = m.gestion.join("inbox");
    // The request is still open: its receipt reports the PR, not a close.
    let recibo = root.join(".lanzar").join(format!("{REQUEST_ID}.delivery"));
    let mut abierto: Value =
        serde_json::from_str(&std::fs::read_to_string(&recibo).unwrap()).unwrap();
    abierto["status"] = json!("delivered");
    std::fs::write(&recibo, abierto.to_string()).unwrap();
    en_cola_de_merge(&root, head.trim());

    let (code, out, err) = m.ejecutar();
    assert_eq!(m.fila_estado(), "error", "code {code}\n{out}\n{err}");
    assert_eq!(m.bare_main(), main_movido, "main untouched");
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let id = relay_core::ids::PedidoId::nuevo(REQUEST_ID.to_string()).unwrap();
    let estado = relay_log::proyeccion::leer(&base, &id)
        .unwrap()
        .unwrap()
        .estado()
        .clone();
    // ROJO-MERGE-A-DEV: the conflict returns the request and the motor's
    // rework relaunches it at once, so the projection already moved on.
    // The red merge verdict (`GateTerminado` red) is the return: one round.
    let ronda = relay_engine::rework::ronda(&root, REQUEST_ID).unwrap();
    assert_eq!(ronda, 1, "the conflict returns the request\n{out}\n{err}");
    assert_eq!(
        estado,
        relay_core::estado::Estado::Encolado,
        "the rework relaunches the returned request\n{out}\n{err}"
    );
}
