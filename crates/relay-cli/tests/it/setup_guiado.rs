//! SETUP-GUIADO: `relay setup` from an empty temp repo to a green
//! `verificar`, composed over the real commands with doubles for `gh`,
//! the harness executable and the service manager. PATH is exactly the
//! doubles dir (plus a git symlink): no real HOME, service or account
//! is ever touched, and the only installed harness is the double.

// The doubles are a git symlink and a systemd or launchd stub.
#![cfg(any(target_os = "linux", target_os = "macos"))]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;

struct Mundo {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    home: PathBuf,
    bin: PathBuf,
    repo: PathBuf,
}

fn git_real() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH");
    for dir in std::env::split_paths(&path) {
        let candidato = dir.join("git");
        if candidato.is_file() {
            return candidato;
        }
    }
    panic!("git not found on the test PATH");
}

#[cfg(target_os = "linux")]
fn servicio_double(bin: &Path, estado: &Path) {
    let estado_txt = estado.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        bin,
        "systemctl",
        &format!(
            "#!/bin/sh\necho \"$@\" >> \"{estado_txt}/calls.log\"\n\
             case \"$*\" in\n\
             *daemon-reload*) exit 0 ;;\n\
             *enable*) exit 0 ;;\n\
             *restart*) touch \"{estado_txt}/active\"; exit 0 ;;\n\
             *is-active*) [ -f \"{estado_txt}/active\" ] && exit 0 || exit 3 ;;\n\
             esac\nexit 0\n"
        ),
        "@echo off\r\nexit 0\r\n",
    );
}

#[cfg(target_os = "macos")]
fn servicio_double(bin: &Path, estado: &Path) {
    let estado_txt = estado.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        bin,
        "launchctl",
        &format!(
            "#!/bin/sh\necho \"$@\" >> \"{estado_txt}/calls.log\"\n\
             case \"$1\" in\n\
             list) [ -f \"{estado_txt}/loaded\" ] && exit 0 || exit 1 ;;\n\
             unload) rm -f \"{estado_txt}/loaded\"; exit 0 ;;\n\
             load) touch \"{estado_txt}/loaded\"; exit 0 ;;\n\
             esac\nexit 0\n"
        ),
        "@echo off\r\nexit 0\r\n",
    );
}

/// Temp world: repo `app/` git-initialised, doubles dir with `gh`
/// (authed unless `gh_authed` is false), one harness double and the
/// service double, and a git symlink so PATH can be exactly that dir.
fn mundo(gh_authed: bool) -> Mundo {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = relay_core::fs::canonical(tmp.path()).expect("canonical");
    let home = base.join("home");
    let bin = base.join("bin");
    let estado = base.join("estado");
    let repo = base.join("app");
    for dir in [&home, &bin, &estado, &repo] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    relay_core::testkit::repo::init(&repo).expect("git init");
    std::os::unix::fs::symlink(git_real(), bin.join("git")).expect("git symlink");
    let gh_script = if gh_authed {
        "#!/bin/sh\n\
         if [ \"$1\" = \"auth\" ]; then echo 'Logged in to github.com'; exit 0; fi\n\
         echo \"unexpected gh call: $*\" >&2; exit 1\n"
    } else {
        "#!/bin/sh\necho 'You are not logged into any GitHub hosts' >&2; exit 1\n"
    };
    relay_core::testkit::bin::write_double(
        bin_path(&bin),
        "gh",
        gh_script,
        "@echo off\r\nexit 1\r\n",
    );
    relay_core::testkit::bin::write_double(
        bin_path(&bin),
        "opencode",
        "#!/bin/sh\nexit 0\n",
        "@echo off\r\nexit 0\r\n",
    );
    servicio_double(&bin, &estado);
    Mundo {
        _tmp: tmp,
        base,
        home,
        bin,
        repo,
    }
}

fn bin_path(bin: &Path) -> &Path {
    bin
}

/// Hermetic binary run: blank environment, PATH is only the doubles
/// dir, HOME and the relay casa inside the temp world.
fn relay(mundo: &Mundo, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.env_clear();
    cmd.args(args).current_dir(&mundo.repo);
    cmd.env("HOME", &mundo.home);
    // Doubles first, then only the system dirs the doubles' own shell
    // tools (touch/rm on macos) need: no user PATH, so no real harness
    // in ~/.local/bin or /usr/local/bin can leak into the probe.
    let path = format!("{}:/usr/bin:/bin", mundo.bin.display());
    cmd.env("PATH", path);
    cmd.env("AGENT_RELAY_DIR", mundo.home.join(".agent-relay"));
    cmd.env("AGENT_RELAY_SKILL", mundo.home.join("skill-inexistente"));
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("relay runs")
}

/// Like [`relay`] but feeding `entrada` on stdin through a pipe
/// (never a terminal): unique pinned stdin text.
fn relay_stdin(mundo: &Mundo, args: &[&str], envs: &[(&str, &str)], entrada: &str) -> Output {
    use std::io::Write;
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.env_clear();
    cmd.args(args).current_dir(&mundo.repo);
    cmd.env("HOME", &mundo.home);
    let path = format!("{}:/usr/bin:/bin", mundo.bin.display());
    cmd.env("PATH", path);
    cmd.env("AGENT_RELAY_DIR", mundo.home.join(".agent-relay"));
    cmd.env("AGENT_RELAY_SKILL", mundo.home.join("skill-inexistente"));
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.stdin(std::process::Stdio::piped());
    let mut hijo = cmd
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("relay runs");
    hijo.stdin
        .as_mut()
        .expect("stdin")
        .write_all(entrada.as_bytes())
        .expect("write stdin");
    hijo.wait_with_output().expect("relay runs")
}

fn texto(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// File contents under `raiz` (`.git` excluded), by relative path.
fn foto(raiz: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visita(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entrada in std::fs::read_dir(dir).expect("read_dir") {
            let ruta = entrada.expect("entry").path();
            if ruta.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            let rel = ruta
                .strip_prefix(base)
                .expect("under base")
                .to_string_lossy()
                .into_owned();
            if ruta.is_dir() {
                visita(base, &ruta, out);
            } else {
                out.insert(rel, std::fs::read(&ruta).expect("read"));
            }
        }
    }
    let mut out = BTreeMap::new();
    if raiz.is_dir() {
        visita(raiz, raiz, &mut out);
    }
    out
}

fn servicio_instalado(mundo: &Mundo) -> bool {
    #[cfg(target_os = "linux")]
    {
        mundo
            .home
            .join(".config/systemd/user/relay-motor.service")
            .is_file()
    }
    #[cfg(target_os = "macos")]
    {
        mundo
            .home
            .join("Library/LaunchAgents/cl.jitdata.relay.motor.plist")
            .is_file()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = mundo;
        false
    }
}

/// Point 1+2+3+4+5+6 happy path: empty repo, `--yes`, outside any agent
/// session — gestion created, minimal config, generated tree, entries,
/// motor installed, PO command printed (not faked), verificar green,
/// files listed without committing; a second run changes nothing.
#[test]
fn setup_de_vacio_a_verificar_y_segunda_corrida_sin_cambios() {
    let mundo = mundo(true);
    let o = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    // SETUP-LISTA-COMPLETA 1: the closing verdict is the `--check`
    // board — with no remote, nothing committed/pushed, no
    // supervisor and no motor pass yet, the run ends pending (never
    // `ready`) even though every step above ran.
    assert!(!o.status.success(), "{t}");
    assert!(!t.contains("relay setup: ready"), "{t}");
    assert!(t.contains("[pending] github-remote:"), "{t}");
    assert!(t.contains("[pending] po-session:"), "{t}");
    assert!(t.contains("[pending] config-committed:"), "{t}");
    assert!(t.contains("not inside an agent session"), "{t}");
    assert!(t.contains("relay registrar --rol po"), "{t}");
    assert!(
        !t.contains("PO session ses"),
        "no fake PO registration: {t}"
    );

    let gestion = mundo.base.join("app-gestion");
    assert!(
        gestion.join("inbox/.relay/eventos.db").is_file(),
        "management created"
    );
    let config =
        std::fs::read_to_string(mundo.repo.join(".agent-relay/proyecto.toml")).expect("config");
    assert!(config.contains("gestion = \"../app-gestion\""), "{config}");
    assert!(config.contains("gate ="), "{config}");
    assert!(config.contains("harness = \"opencode\""), "{config}");
    assert!(
        mundo.repo.join(".agent-relay/README.md").is_file(),
        "generated tree"
    );
    assert!(
        mundo.repo.join(".opencode/plugin/guard.js").is_file(),
        "entries"
    );
    assert!(mundo.repo.join("AGENTS.md").is_file(), "pointer entry");
    assert!(
        servicio_instalado(&mundo),
        "motor installed with the double"
    );
    // The machine registry of the casa the motor uses already names this
    // project (setup writes it before installing the motor), so the
    // motor's first pass is not blind.
    assert!(t.contains("project registered in"), "{t}");
    let registro_ruta = mundo.home.join(".agent-relay/proyectos.toml");
    let registro_txt = std::fs::read_to_string(&registro_ruta).expect("registry");
    let reg = relay_config::leer_registro(&registro_ruta).expect("registry parses");
    assert_eq!(reg.proyecto.len(), 1, "{registro_txt}");
    assert_eq!(
        reg.proyecto[0].repo,
        mundo.repo.to_string_lossy(),
        "{registro_txt}"
    );
    assert_eq!(
        reg.proyecto[0].gestion,
        mundo.base.join("app-gestion").to_string_lossy(),
        "{registro_txt}"
    );
    assert!(
        t.contains(".agent-relay/proyecto.toml"),
        "to-commit list: {t}"
    );
    let head = relay_core::entorno::entorno_git()
        .args(["-C", mundo.repo.to_str().unwrap(), "rev-parse", "HEAD"])
        .output()
        .expect("git rev-parse");
    assert!(!head.status.success(), "setup must not commit");

    let antes = foto(&mundo.repo);
    let registro_antes = std::fs::read(&registro_ruta).expect("registry");
    let o2 = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t2 = texto(&o2);
    assert!(!o2.status.success(), "{t2}");
    assert!(!t2.contains("relay setup: ready"), "{t2}");
    assert!(t2.contains("files to commit: none"), "{t2}");
    assert_eq!(foto(&mundo.repo), antes, "second run changed files");
    assert!(
        t2.contains("project already registered in"),
        "second run reports the existing entry: {t2}"
    );
    assert_eq!(
        std::fs::read(&registro_ruta).expect("registry"),
        registro_antes,
        "second run leaves the registry byte-identical"
    );
    let reg2 = relay_config::leer_registro(&registro_ruta).expect("registry parses");
    assert_eq!(reg2.proyecto.len(), 1, "still a single entry");

    // The motor, over the same casa, sweeps this one project: without the
    // registry entry the pass would answer zero.
    let tick = relay(&mundo, &["motor", "tick"], &[]);
    let tt = texto(&tick);
    assert!(tick.status.success(), "{tt}");
    assert!(
        tt.contains("tick: 1 proyectos"),
        "the motor sees the registered project: {tt}"
    );
}

/// Point 5: an existing config is preserved byte for byte when it
/// already declares gestion, gate, `motor = true` and the dev role.
#[test]
fn setup_conserva_una_config_existente() {
    let mundo = mundo(true);
    let gestion = mundo.base.join("gestion-custom");
    std::fs::create_dir_all(mundo.repo.join(".agent-relay")).expect("mkdir");
    let config = format!(
        "skill_min = \"0.10.0\"\ngestion = \"{}\"\ngate = \"make check\"\nmotor = true\n\n\
         [roles.dev]\nharness = \"opencode\"\nmodelo = \"m-fixed\"\n",
        gestion.to_string_lossy()
    );
    std::fs::write(mundo.repo.join(".agent-relay/proyecto.toml"), &config).expect("config");
    let o = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    assert!(!t.contains("relay setup: ready"), "{t}");
    assert_eq!(
        std::fs::read_to_string(mundo.repo.join(".agent-relay/proyecto.toml")).expect("relee"),
        config
    );
    assert!(
        gestion.join("inbox/.relay/eventos.db").is_file(),
        "declared gestion created"
    );
}

/// Points 1+6: a missing requirement (`gh` without a session) names
/// its fix, exits non-zero and touches nothing.
#[test]
fn setup_sin_sesion_gh_nombrala_falta_y_no_toca_nada() {
    let mundo = mundo(false);
    let o = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    assert!(t.contains("gh auth login"), "{t}");
    assert!(t.contains("first fix"), "{t}");
    assert!(
        !mundo.repo.join(".agent-relay/proyecto.toml").exists(),
        "config untouched"
    );
    assert!(
        !mundo.base.join("app-gestion").exists(),
        "gestion untouched"
    );
}

/// Points 3+4: without a terminal and without `--yes` setup refuses
/// naming the missing answers; inside an agent session the PO alta is
/// really registered (seeded idle opencode store row) and the run
/// still ends in a green verificar.
#[test]
fn setup_sin_terminal_falla_y_en_sesion_registra_al_po() {
    let mundo = mundo(true);
    let o = relay(&mundo, &["setup", mundo.repo.to_str().unwrap()], &[]);
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    assert!(t.contains("missing answer"), "{t}");
    assert!(t.contains("--yes"), "{t}");
    assert!(!mundo.base.join("app-gestion").exists(), "nothing touched");

    let db = mundo.base.join("opencode.db");
    let conn = rusqlite::Connection::open(&db).expect("db");
    conn.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, time_archived INTEGER, \
         time_busy INTEGER, time_idle INTEGER, title TEXT);",
    )
    .expect("schema");
    conn.execute(
        "INSERT INTO session_v2 VALUES ('ses-po-1', NULL, 1, 2, 'po')",
        [],
    )
    .expect("seed");
    drop(conn);
    let o = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[
            ("AGENT_RELAY_SESION", "ses-po-1"),
            ("AGENT_RELAY_HARNESS", "opencode"),
            ("OPENCODE_SESSION_ID", "ses-po-1"),
            ("OPENCODE_DB", db.to_str().unwrap()),
        ],
    );
    let t = texto(&o);
    // PO registered and verificar green, but the closing board still
    // pends (no remote/commit/push/motor pass): not `ready`, exit 1.
    assert!(!o.status.success(), "{t}");
    assert!(!t.contains("relay setup: ready"), "{t}");
    assert!(t.contains("ses-po-1"), "{t}");
    assert!(t.contains("registered"), "{t}");
    assert!(!t.contains("not inside an agent session"), "{t}");
}

/// Ronda 2: `--gestion DIR` queda declarado en `proyecto.toml`; una
/// segunda corrida sin la opcion usa esa misma carpeta y no crea el
/// `<proyecto>-gestion` por defecto.
#[test]
fn setup_gestion_flag_queda_declarada_y_se_reusa() {
    let mundo = mundo(true);
    let mia = mundo.base.join("mi-gestion");
    let o = relay(
        &mundo,
        &[
            "setup",
            "--yes",
            "--gestion",
            mia.to_str().unwrap(),
            mundo.repo.to_str().unwrap(),
        ],
        &[],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    assert!(
        mia.join("inbox/.relay/eventos.db").is_file(),
        "flag gestion created"
    );
    assert!(
        !mundo.base.join("app-gestion").exists(),
        "default sibling not created"
    );
    let config =
        std::fs::read_to_string(mundo.repo.join(".agent-relay/proyecto.toml")).expect("config");
    assert!(config.contains("gestion = \"../mi-gestion\""), "{config}");

    let antes = foto(&mundo.repo);
    let o2 = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t2 = texto(&o2);
    assert!(!o2.status.success(), "{t2}");
    assert!(
        !mundo.base.join("app-gestion").exists(),
        "second run without the flag still does not create the default sibling"
    );
    assert_eq!(foto(&mundo.repo), antes, "second run changed files");
}

/// Ronda 2: `--gestion` contradiciendo la declarada rechaza antes de
/// tocar nada, nombrando ambas.
#[test]
fn setup_gestion_flag_en_conflicto_no_toca_nada() {
    let mundo = mundo(true);
    let declarada = mundo.base.join("gestion-declarada");
    let otra = mundo.base.join("otra-gestion");
    std::fs::create_dir_all(mundo.repo.join(".agent-relay")).expect("mkdir");
    let config = format!(
        "skill_min = \"0.10.0\"\ngestion = \"{}\"\ngate = \"make check\"\n\n\
         [roles.dev]\nharness = \"opencode\"\nmodelo = \"m-fixed\"\n",
        declarada.to_string_lossy()
    );
    std::fs::write(mundo.repo.join(".agent-relay/proyecto.toml"), &config).expect("config");
    let o = relay(
        &mundo,
        &[
            "setup",
            "--yes",
            "--gestion",
            otra.to_str().unwrap(),
            mundo.repo.to_str().unwrap(),
        ],
        &[],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    assert!(t.contains(&declarada.to_string_lossy().to_string()), "{t}");
    assert!(t.contains(&otra.to_string_lossy().to_string()), "{t}");
    assert_eq!(
        std::fs::read_to_string(mundo.repo.join(".agent-relay/proyecto.toml")).expect("relee"),
        config,
        "config untouched"
    );
    assert!(!otra.exists(), "conflicting gestion untouched");
    assert!(!declarada.exists(), "declared gestion untouched");
}

/// Ronda 2: sin layout reconocible el defecto `true` queda escrito pero
/// avisado en stderr y en el paso siguiente; con layout deducible no hay
/// aviso.
#[test]
fn setup_gate_true_sin_deducir_avisa_y_con_layout_no() {
    let mundo1 = mundo(true);
    let o = relay(
        &mundo1,
        &["setup", "--yes", mundo1.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    let config =
        std::fs::read_to_string(mundo1.repo.join(".agent-relay/proyecto.toml")).expect("config");
    assert!(config.contains("gate = \"true\""), "{config}");
    assert!(t.matches("proves nothing").count() >= 2, "{t}");
    assert!(t.contains("--gate"), "{t}");

    let mundo2 = mundo(true);
    std::fs::write(mundo2.repo.join("Cargo.toml"), "[package]\nname = \"x\"\n").expect("cargo");
    let o = relay(
        &mundo2,
        &["setup", "--yes", mundo2.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    let config =
        std::fs::read_to_string(mundo2.repo.join(".agent-relay/proyecto.toml")).expect("config");
    assert!(config.contains("gate = \"cargo test\""), "{config}");
    assert!(!t.contains("proves nothing"), "{t}");
}

/// Ronda 2: si `verificar` falla por una causa que no es el registro
/// (skill vieja), el primer arreglo remite al que verificar ya imprimio
/// en vez de mandar siempre a registrar.
#[test]
fn setup_verificar_falla_por_skill_remite_al_arreglo_impreso() {
    let mundo = mundo(true);
    let o = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[
            ("RELAY_SKILL_VERSION", "0.0.0"),
            ("RELAY_SKILL_MIN", "99.0.0"),
        ],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    assert!(t.contains("step `verificar` failed"), "{t}");
    assert!(t.contains("is older than skill_min"), "{t}");
    assert!(t.contains("named above"), "{t}");
    assert!(
        !t.contains("first fix: run `relay registrar --rol po`"),
        "{t}"
    );
}

/// With `--casa`, setup registers the project in that machine dir (the
/// one the installed motor will use), not in the env-resolved casa.
#[test]
fn setup_con_casa_flag_registra_en_esa_carpeta_de_maquina() {
    let mundo = mundo(true);
    let casa_flag = mundo.base.join("casa-explicita");
    let o = relay(
        &mundo,
        &[
            "setup",
            "--yes",
            "--casa",
            casa_flag.to_str().unwrap(),
            mundo.repo.to_str().unwrap(),
        ],
        &[],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    assert!(
        t.contains(&format!(
            "project registered in {}",
            casa_flag.join("proyectos.toml").display()
        )),
        "{t}"
    );
    let reg = relay_config::leer_registro(&casa_flag.join("proyectos.toml"))
        .expect("registry in the --casa dir");
    assert_eq!(reg.proyecto.len(), 1);
    assert_eq!(reg.proyecto[0].repo, mundo.repo.to_string_lossy());
    assert!(
        !mundo.home.join(".agent-relay/proyectos.toml").exists(),
        "the env-resolved casa got no registry"
    );
    let tick = relay(
        &mundo,
        &["motor", "tick", "--casa", casa_flag.to_str().unwrap()],
        &[],
    );
    let tt = texto(&tick);
    assert!(tick.status.success(), "{tt}");
    assert!(tt.contains("tick: 1 proyectos"), "{tt}");
}

/// SETUP-LISTA-COMPLETA 1: without a GitHub remote or a registered
/// supervisor, `relay setup` does not say `ready`: it names the
/// pending `--check` rows with their fixes and exits non-zero (the
/// steps themselves still ran and installed everything).
#[test]
fn setup_sin_remoto_ni_supervisor_no_dice_listo_y_nombra_la_pendiente() {
    let mundo = mundo(true);
    let o = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert!(!o.status.success(), "{t}");
    assert!(!t.contains("relay setup: ready"), "{t}");
    let fila_remoto = t
        .lines()
        .find(|l| l.contains(" github-remote:"))
        .expect("github-remote pending row named");
    assert!(fila_remoto.contains("[pending]"), "{t}");
    assert!(fila_remoto.contains("git remote add origin"), "{t}");
    let fila_po = t
        .lines()
        .find(|l| l.contains(" po-session:"))
        .expect("po-session pending row named");
    assert!(fila_po.contains("relay registrar --rol po"), "{t}");
    assert!(
        mundo.repo.join(".agent-relay/proyecto.toml").is_file(),
        "steps ran: {t}"
    );
}

/// SETUP-OFRECE-SUBIR point 4: without a terminal (stdin is a pipe,
/// even if it says «sí») setup asks nothing and uploads nothing — it
/// lists the files as before and creates no commit.
#[test]
fn setup_sin_terminal_con_si_por_tuberia_no_crea_commit() {
    let mundo = mundo(true);
    let (bare, _clon) =
        relay_core::testkit::repo::git::with_remote(&mundo.base, "app").expect("bare origin");
    let remoto = relay_core::entorno::entorno_git()
        .args([
            "-C",
            mundo.repo.to_str().unwrap(),
            "remote",
            "add",
            "origin",
        ])
        .arg(&bare)
        .output()
        .expect("git remote add");
    assert!(remoto.status.success(), "git remote add");

    let o = relay_stdin(
        &mundo,
        &[
            "setup",
            "--gate",
            "true",
            "--harness",
            "opencode",
            "--modelo",
            "",
            mundo.repo.to_str().unwrap(),
        ],
        &[],
        "sí\n",
    );
    let t = texto(&o);
    assert!(
        mundo.repo.join(".agent-relay/proyecto.toml").is_file(),
        "setup wrote its files: {t}"
    );
    assert!(t.contains("files to commit"), "files listed as today: {t}");
    assert!(!t.contains("Type «sí»"), "sin terminal no pregunta: {t}");
    let head = relay_core::entorno::entorno_git()
        .args(["-C", mundo.repo.to_str().unwrap(), "rev-parse", "HEAD"])
        .output()
        .expect("git rev-parse");
    assert!(!head.status.success(), "no commit without a terminal: {t}");
    let remoto_main = relay_core::entorno::entorno_git()
        .args(["-C", bare.to_str().unwrap(), "rev-parse", "refs/heads/main"])
        .output()
        .expect("git rev-parse bare");
    // The shared bare carries its own seed `main`; setup's files must
    // not be in it (nothing was uploaded).
    let arbol = relay_core::entorno::entorno_git()
        .args([
            "-C",
            bare.to_str().unwrap(),
            "ls-tree",
            "--name-only",
            "main",
        ])
        .output()
        .expect("git ls-tree bare");
    let arbol_txt = String::from_utf8_lossy(&arbol.stdout);
    assert!(
        remoto_main.status.success() || !arbol_txt.contains(".agent-relay"),
        "nothing uploaded: {arbol_txt}"
    );
    assert!(
        !arbol_txt.contains(".agent-relay"),
        "setup files did not reach the remote: {arbol_txt}"
    );
}

/// SETUP-OFRECE-SUBIR point 5: README and SKILL no longer say setup
/// never commits; both describe the interactive «sí» offer.
#[test]
fn setup_docs_describen_el_si_interactivo_y_no_que_nunca_commitea() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root");
    let readme = std::fs::read_to_string(raiz.join("README.md")).expect("README");
    let skill = std::fs::read_to_string(raiz.join("SKILL.md")).expect("SKILL");
    for (nombre, texto) in [("README.md", &readme), ("SKILL.md", &skill)] {
        assert!(
            !texto.contains("never commits"),
            "{nombre} ya no dice que nunca hace commit"
        );
        assert!(
            texto.contains("«sí»"),
            "{nombre} describe la oferta del sí: falta «sí»"
        );
    }
    assert!(readme.contains("gh pr create"), "README: {readme}");
}

/// SETUP-REVISORES point 6: the README says a setup-created config
/// declares `[revisores]` with the two advisory lenses, spending quota
/// per review and turned off by deleting the table.
#[test]
fn readme_menciona_los_revisores_que_setup_declara() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root");
    let readme = std::fs::read_to_string(raiz.join("README.md")).expect("README");
    assert!(
        readme.contains("[revisores]"),
        "README nombra [revisores]: {readme}"
    );
    assert!(
        readme.contains("only advise"),
        "README dice que solo opinan: {readme}"
    );
    assert!(
        readme.contains("spends model quota"),
        "README dice el gasto de cupo: {readme}"
    );
    assert!(
        readme.contains("deleting that table turns the reviewers off"),
        "README dice dónde se apagan: {readme}"
    );
}

/// SETUP-OFRECE-CANAL 4: the README explains the owner alarm channel
/// in a few lines, in English, naming how to activate it and warning
/// that the alarm text leaves this machine through the channel.
#[test]
fn readme_explica_el_canal_de_alarmas_con_la_advertencia() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root");
    let readme = std::fs::read_to_string(raiz.join("README.md")).expect("README");
    for esperado in [
        "Owner alarm channel (optional)",
        "owner-channel",
        "relay canal telegram",
        "relay canal comando -- <program> [args…]",
        "relay canal quitar",
    ] {
        assert!(
            readme.contains(esperado),
            "README nombra {esperado}: {readme}"
        );
    }
    assert!(
        readme.contains("the alarm text leaves this machine"),
        "README advierte que el texto sale de la máquina: {readme}"
    );
}
