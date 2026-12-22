//! RUST-53A2: the tick runs the legacy Python pass as an injected child.
//!
//! Criteria: ok / error / timeout through the fake runner (one alarm each,
//! latched), plus the `instalar --seco` snapshot of both plist actions.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine_base::instalacion::{
    describe, install_plan, plist, self_hosted_para_instalar, LEGACY_LABEL, MOTOR_LABEL,
};
use relay_engine_motor::daemon::{tick, Avisar, ReporteTick, Tick};
use relay_engine_servicio::legacy_pass::{
    ChildOutcome, ChildRunner, LegacyPass, LiveRunner, LEGACY_EVENT, LEGACY_LATCH,
};
use std::path::{Path, PathBuf};

/// Scripted child: the tick test fakes the Python pass with this.
struct FakeRunner {
    outcome: Result<ChildOutcome, String>,
    calls: usize,
}

impl FakeRunner {
    fn ok() -> Self {
        Self {
            outcome: Ok(ChildOutcome {
                code: 0,
                output: "repo1: no news".to_string(),
                timed_out: false,
            }),
            calls: 0,
        }
    }

    fn fails(code: i32) -> Self {
        Self {
            outcome: Ok(ChildOutcome {
                code,
                output: format!("boom (exit {code})"),
                timed_out: false,
            }),
            calls: 0,
        }
    }

    fn hangs() -> Self {
        Self {
            outcome: Ok(ChildOutcome {
                code: 124,
                output: "partial".to_string(),
                timed_out: true,
            }),
            calls: 0,
        }
    }

    fn broken() -> Self {
        Self {
            outcome: Err("no spawn".to_string()),
            calls: 0,
        }
    }
}

impl ChildRunner for FakeRunner {
    fn run_pass(&mut self, _argv: &[String], _timeout_secs: u64) -> Result<ChildOutcome, String> {
        self.calls += 1;
        match &self.outcome {
            Ok(done) => Ok(ChildOutcome {
                code: done.code,
                output: done.output.clone(),
                timed_out: done.timed_out,
            }),
            Err(text) => Err(text.clone()),
        }
    }
}

/// Recorded alarms: `(event, text)`.
#[derive(Default)]
struct Alarms {
    fired: Vec<(String, String)>,
}

impl Avisar for Alarms {
    fn avisar(
        &mut self,
        _root: &Path,
        _po: &str,
        _ticket: &str,
        event: Option<&str>,
        text: &str,
        _when: &str,
    ) {
        self.fired
            .push((event.unwrap_or("").to_string(), text.to_string()));
    }
}

struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn fresh() -> Self {
        Self {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    fn log(&self) -> PathBuf {
        self.dir.path().join("motor.log")
    }

    fn latch(&self) -> PathBuf {
        self.dir.path().join("motor").join(LEGACY_LATCH)
    }

    fn step(&self, runner: &mut FakeRunner) -> u32 {
        let mut alarms = Alarms::default();
        let fired = relay_engine_servicio::legacy_pass::run_step(
            runner,
            &[
                "relay".to_string(),
                "barrido".to_string(),
                "--pass".to_string(),
            ],
            600,
            &self.log(),
            &self.latch(),
            &mut |event, text| {
                alarms.fired.push((event.to_string(), text.to_string()));
            },
        );
        assert_eq!(fired as usize, alarms.fired.len());
        fired
    }
}

#[test]
fn ok_appends_output_and_stays_silent() {
    let scratch = Scratch::fresh();
    let mut runner = FakeRunner::ok();
    assert_eq!(scratch.step(&mut runner), 0);
    assert_eq!(runner.calls, 1);
    let log = std::fs::read_to_string(scratch.log()).expect("motor log");
    assert!(
        log.contains("repo1: no news"),
        "child output lands in the log"
    );
    let latch = std::fs::read_to_string(scratch.latch()).expect("latch");
    assert!(latch.contains("\"warned\":false"), "latch closed: {latch}");
}

#[test]
fn failure_warns_once_per_episode() {
    let scratch = Scratch::fresh();
    let mut runner = FakeRunner::fails(2);
    assert_eq!(scratch.step(&mut runner), 1);
    let latch = std::fs::read_to_string(scratch.latch()).expect("latch");
    assert!(latch.contains("\"warned\":true"), "latch opens: {latch}");
    let second = {
        let mut alarms = Alarms::default();
        relay_engine_servicio::legacy_pass::run_step(
            &mut runner,
            &["relay".to_string()],
            600,
            &scratch.log(),
            &scratch.latch(),
            &mut |event, text| {
                alarms.fired.push((event.to_string(), text.to_string()));
            },
        );
        alarms.fired.len()
    };
    assert_eq!(second, 0, "same episode warns once");
}

#[test]
fn timeout_warns_like_a_failure() {
    let scratch = Scratch::fresh();
    let mut runner = FakeRunner::hangs();
    let mut seen = Vec::new();
    let fired = relay_engine_servicio::legacy_pass::run_step(
        &mut runner,
        &["relay".to_string()],
        7,
        &scratch.log(),
        &scratch.latch(),
        &mut |event, text| seen.push((event.to_string(), text.to_string())),
    );
    assert_eq!(fired, 1);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, LEGACY_EVENT);
    assert!(
        seen[0].1.contains("timed out after 7s"),
        "timeout text: {}",
        seen[0].1
    );
}

#[test]
fn spawn_error_warns_once() {
    let scratch = Scratch::fresh();
    let mut runner = FakeRunner::broken();
    assert_eq!(scratch.step(&mut runner), 1);
}

#[test]
fn success_clears_the_open_latch_silently() {
    let scratch = Scratch::fresh();
    let mut runner = FakeRunner::fails(1);
    assert_eq!(scratch.step(&mut runner), 1);
    let mut runner = FakeRunner::ok();
    let mut seen = Vec::new();
    let fired = relay_engine_servicio::legacy_pass::run_step(
        &mut runner,
        &["relay".to_string()],
        600,
        &scratch.log(),
        &scratch.latch(),
        &mut |event, text| seen.push((event.to_string(), text.to_string())),
    );
    assert_eq!((fired, seen.len()), (0, 0), "recovery clears silently");
    let latch = std::fs::read_to_string(scratch.latch()).expect("latch");
    assert!(latch.contains("\"warned\":false"), "latch closes: {latch}");
}

#[test]
fn live_runner_reports_exit_code() {
    let mut runner = LiveRunner;
    // The shell comes from `proceso::shell()`: `/bin/sh` does not exist
    // on Windows (os error 3).
    let shell = relay_core::proceso::shell().expect("a shell");
    let done = runner
        .run_pass(
            &[
                shell.to_string_lossy().into_owned(),
                "-c".to_string(),
                "echo out; exit 3".to_string(),
            ],
            30,
        )
        .expect("sh runs");
    assert!((done.code, done.timed_out) == (3, false));
    assert!(done.output.contains("out"), "output: {}", done.output);
}

#[test]
fn live_runner_reports_spawn_failure() {
    let mut runner = LiveRunner;
    let err = runner
        .run_pass(&["/no/such/relay-fake".to_string()], 30)
        .expect_err("missing binary fails");
    assert!(err.contains("did not spawn"), "error: {err}");
}

#[test]
fn live_runner_rejects_empty_argv() {
    let mut runner = LiveRunner;
    let err = runner.run_pass(&[], 30).expect_err("empty argv fails");
    assert!(err.contains("needs argv"), "error: {err}");
}

/// Registry with one project, all on disk.
struct Home {
    _dir: tempfile::TempDir,
    casa: PathBuf,
}

impl Home {
    fn single() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("repo0");
        let gestion = dir.path().join("gestion0");
        std::fs::create_dir_all(&repo).expect("repo");
        std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
        let casa = dir.path().join("casa");
        std::fs::create_dir_all(&casa).expect("casa");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                repo.display(),
                gestion.display(),
            ),
        )
        .expect("registry");
        Self { _dir: dir, casa }
    }

    fn tick_with(&self, runner: &mut FakeRunner, alarms: &mut Alarms) -> ReporteTick {
        let empty: Vec<(f64, f64)> = Vec::new();
        tick(Tick {
            casa: &self.casa,
            ahora: 1000.0,
            scheduled_wait_s: 60.0,
            sin_latido_min: relay_engine_motor::daemon::SIN_LATIDO_MIN,
            drenar: false,
            fuente: &empty,
            avisos: alarms,
            relay_procesos: 0,
            relay_umbral: relay_engine_motor::daemon::RELAY_PROCESOS_ALARMA,
            sleep_hold: None,
            legacy: Some(LegacyPass {
                runner,
                argv: vec![
                    "relay".to_string(),
                    "barrido".to_string(),
                    "--pass".to_string(),
                ],
                timeout_secs: 600,
            }),
            reconciliar: None,
            motor: None,
            tmp_roots: &[],
        })
    }

    fn motor_log(&self) -> String {
        std::fs::read_to_string(self.casa.join("motor.log")).unwrap_or_default()
    }
}

#[test]
fn tick_runs_the_legacy_pass_and_appends_its_output() {
    let home = Home::single();
    let mut alarms = Alarms::default();
    let mut runner = FakeRunner::ok();
    let report = home.tick_with(&mut runner, &mut alarms);
    assert_eq!(runner.calls, 1, "one child per tick");
    assert!(alarms.fired.is_empty());
    assert!(
        home.motor_log().contains("repo1: no news"),
        "log: {}",
        home.motor_log()
    );
    assert_eq!(report.proyectos.len(), 1);
}

#[test]
fn tick_turns_a_failed_pass_into_one_po_alarm() {
    let home = Home::single();
    let mut alarms = Alarms::default();
    let mut runner = FakeRunner::fails(2);
    let report = home.tick_with(&mut runner, &mut alarms);
    assert_eq!(alarms.fired.len(), 1, "one alarm: {:?}", alarms.fired);
    assert_eq!(alarms.fired[0].0, LEGACY_EVENT);
    assert!(
        alarms.fired[0].1.contains("exit 2"),
        "text: {}",
        alarms.fired[0].1
    );
    assert_eq!(report.alarmas, 1);
    // Same episode: the pass still runs, the PO hears nothing new.
    let report = home.tick_with(&mut runner, &mut alarms);
    assert_eq!(runner.calls, 2);
    assert_eq!(alarms.fired.len(), 1, "latched: {:?}", alarms.fired);
    assert_eq!(report.alarmas, 0);
}

#[test]
fn install_plan_covers_both_plist_actions() {
    let home = Path::new("/Users/po");
    let plan = install_plan(
        home,
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        "",
        true,
    );
    assert_eq!(plan.len(), 4, "motor in, legacy out");
    let shown: Vec<String> = plan.iter().map(describe).collect();
    let motor = home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{MOTOR_LABEL}.plist"));
    let legacy = home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{LEGACY_LABEL}.plist"));
    assert_eq!(
        shown,
        vec![
            format!("write {}", motor.display()),
            format!("load -w {}", motor.display()),
            format!("unload -w {}", legacy.display()),
            format!("remove {}", legacy.display()),
        ]
    );
    // The written text is the rendered motor plist, same shape as before.
    let write_text = plan.iter().find_map(|action| match action {
        relay_engine_base::instalacion::InstallAction::WriteMotor { text, .. } => {
            Some(text.clone())
        }
        _ => None,
    });
    assert_eq!(
        write_text.as_ref().expect("write step"),
        &plist(
            "/opt/relay/bin/relay",
            "/Users/po/.agent-relay",
            "/usr/bin:/bin",
            ""
        )
    );
    assert!(write_text.unwrap().contains(MOTOR_LABEL));
}

/// WIN-SERVICIO: the plist `motor install` writes on macOS is byte for
/// byte the one it wrote before the service spec existed.
#[test]
fn plist_is_byte_for_byte_the_old_one() {
    let esperado = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
        "<plist version=\"1.0\">\n",
        "<dict>\n",
        "\t<key>Label</key>\n",
        "\t<string>cl.jitdata.relay.motor</string>\n",
        "\t<key>ProgramArguments</key>\n",
        "\t<array>\n",
        "\t\t<string>/opt/relay/bin/relay</string>\n",
        "\t\t<string>motor</string>\n",
        "\t</array>\n",
        "\t<key>EnvironmentVariables</key>\n",
        "\t<dict>\n",
        "\t\t<key>AGENT_RELAY_DIR</key>\n",
        "\t\t<string>/Users/po/.agent-relay</string>\n",
        "\t\t<key>PATH</key>\n",
        "\t\t<string>/usr/bin:/bin</string>\n",
        "\t\t<key>AGENT_RELAY_SELF_HOSTED</key>\n",
        "\t\t<string>/src/app</string>\n",
        "\t</dict>\n",
        "\t<key>KeepAlive</key>\n",
        "\t<true/>\n",
        "\t<key>RunAtLoad</key>\n",
        "\t<true/>\n",
        "</dict>\n",
        "</plist>\n",
    );
    assert_eq!(
        plist(
            "/opt/relay/bin/relay",
            "/Users/po/.agent-relay",
            "/usr/bin:/bin",
            "/src/app"
        ),
        esperado
    );
    let spec = relay_engine_base::instalacion::motor_spec(
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        "/src/app",
    );
    assert_eq!(
        relay_engine_base::instalacion::plist_from_spec(&spec),
        esperado
    );
    assert_eq!(spec.label, MOTOR_LABEL);
    assert_eq!(
        spec.command,
        vec!["/opt/relay/bin/relay".to_string(), "motor".to_string()]
    );
}

/// NOMBRE-2-ENV migration: a motor plist written by an older install
/// (carrying the old `SCRUM_SELF_HOSTED` key) is rewritten by the install
/// plan's write step with the new name, starting from that plist and no
/// `AGENT_RELAY_SELF_HOSTED` in the environment (`None`, as `motor
/// instalar` resolves it), and a second run is byte-identical.
#[test]
fn install_rewrites_old_env_name_in_motor_plist_idempotently() {
    let home = tempfile::tempdir().expect("tempdir");
    let dest = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{MOTOR_LABEL}.plist"));
    std::fs::create_dir_all(dest.parent().expect("parent")).expect("mkdir");
    let viejo = plist(
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        "/src/app",
    )
    .replace("AGENT_RELAY_SELF_HOSTED", "SCRUM_SELF_HOSTED");
    assert!(
        viejo.contains("<key>SCRUM_SELF_HOSTED</key>"),
        "fixture carries the old name"
    );
    std::fs::write(&dest, &viejo).expect("fixture");
    // No env var: the value has to come from the installed plist itself.
    let resuelto = self_hosted_para_instalar(home.path(), None);
    assert_eq!(resuelto, "/src/app", "the old plist's value is preserved");
    let plan = install_plan(
        home.path(),
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        &resuelto,
        false,
    );
    let (plan_dest, text) = plan
        .iter()
        .find_map(|action| match action {
            relay_engine_base::instalacion::InstallAction::WriteMotor { dest, text } => {
                Some((dest.clone(), text.clone()))
            }
            _ => None,
        })
        .expect("write step");
    assert_eq!(plan_dest, dest);
    // The write step `relay motor instalar` performs on the plist.
    std::fs::write(&dest, &text).expect("install writes");
    let migrated = std::fs::read_to_string(&dest).expect("read migrated");
    assert!(
        migrated.contains("<key>AGENT_RELAY_SELF_HOSTED</key>\n\t\t<string>/src/app</string>"),
        "{migrated}"
    );
    assert!(!migrated.contains("SCRUM_SELF_HOSTED"), "{migrated}");
    // Second run: still no env var; the resolver now reads the value back
    // from the migrated plist (new name), and the plan is byte-identical.
    let resuelto2 = self_hosted_para_instalar(home.path(), None);
    assert_eq!(resuelto2, "/src/app");
    let plan2 = install_plan(
        home.path(),
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        &resuelto2,
        false,
    );
    let text2 = plan2
        .iter()
        .find_map(|action| match action {
            relay_engine_base::instalacion::InstallAction::WriteMotor { text, .. } => {
                Some(text.clone())
            }
            _ => None,
        })
        .expect("second write step");
    std::fs::write(&dest, &text2).expect("second install writes");
    assert_eq!(
        std::fs::read_to_string(&dest).expect("read second"),
        migrated,
        "idempotent: a second run changes nothing"
    );
}

#[test]
fn install_plan_without_retire_keeps_the_legacy_job() {
    let plan = install_plan(Path::new("/Users/po"), "relay", "casa", "PATH", "", false);
    assert_eq!(plan.len(), 2, "motor only");
    let shown: Vec<String> = plan.iter().map(describe).collect();
    assert!(
        shown.iter().all(|line| !line.contains(LEGACY_LABEL)),
        "{shown:?}"
    );
}
