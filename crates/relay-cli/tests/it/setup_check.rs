//! SETUP-CHECK: `relay setup --check` (and `--json`) over real temp
//! worlds with doubles for `gh`, the harness executable and the
//! service manager: PATH is exactly the doubles dir (plus a git
//! symlink), HOME and the relay casa live inside the temp world, and
//! no file may change under `--check`.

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
             list) echo \"launchd job ficha: $2\"; [ -f \"{estado_txt}/loaded\" ] && exit 0 || exit 1 ;;\n\
             unload) rm -f \"{estado_txt}/loaded\"; exit 0 ;;\n\
             load) touch \"{estado_txt}/loaded\"; exit 0 ;;\n\
             esac\nexit 0\n"
        ),
        "@echo off\r\nexit 0\r\n",
    );
}

/// Temp world: git repo `app/` (with a `Cargo.toml`, so setup deduces
/// a real gate) and doubles for `gh` and the harness. `gh repo view`
/// answers `permiso` (the viewer permission) when given.
fn mundo(permiso: Option<&str>) -> Mundo {
    mundo_con(permiso, false)
}

/// Linux-only variant: the `systemctl` double answers every `--user`
/// call with the no-bus failure of a machine without a systemd user
/// session (some WSL and containers).
#[cfg(target_os = "linux")]
fn servicio_double_sin_sesion(bin: &Path, estado: &Path) {
    let estado_txt = estado.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        bin,
        "systemctl",
        &format!(
            "#!/bin/sh\necho \"$@\" >> \"{estado_txt}/calls.log\"\n\
             echo 'Failed to connect to bus: No such file or directory' >&2\nexit 1\n"
        ),
        "@echo off\r\nexit 1\r\n",
    );
}

#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
fn mundo_con(permiso: Option<&str>, sin_systemd: bool) -> Mundo {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = relay_core::fs::canonical(tmp.path()).expect("canonical");
    let home = base.join("home");
    let bin = base.join("bin");
    let estado = base.join("estado");
    let repo = base.join("app");
    let tmpdisco = base.join("tmpdisco");
    for dir in [&home, &bin, &estado, &repo, &tmpdisco] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    // The idle PO session every binary run happens inside (`relay()`
    // presents it): one idle row in a seeded opencode store, the shape
    // `verificar` accepts for a supervisor at rest.
    let conn = rusqlite::Connection::open(base.join("opencode.db")).expect("opencode db");
    conn.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, time_archived INTEGER, \
         time_busy INTEGER, time_idle INTEGER, title TEXT);",
    )
    .expect("opencode schema");
    conn.execute(
        "INSERT INTO session_v2 VALUES ('ses-po-check', NULL, 1, 2, 'dev')",
        [],
    )
    .expect("idle PO session");
    drop(conn);
    // Machine config with a disk floor the temp volume always clears,
    // one heavy slot and an explicit on-disk temp dir, so the machine
    // rows are deterministic on any host.
    let casa = home.join(".agent-relay");
    std::fs::create_dir_all(&casa).expect("mkdir casa");
    std::fs::write(
        casa.join("config.toml"),
        format!(
            "[topes]\ngate_disco_min_gb = 0.001\n[resources]\nheavy_slots = 1\ntmp_dir = \"{}\"\n",
            tmpdisco.display()
        ),
    )
    .expect("machine config");
    relay_core::testkit::repo::init(&repo).expect("git init");
    std::fs::write(repo.join("Cargo.toml"), "[package]\nname = \"app\"\n").expect("cargo");
    std::os::unix::fs::symlink(git_real(), bin.join("git")).expect("git symlink");
    let repo_view = match permiso {
        Some(p) => format!("echo {p}; exit 0"),
        None => "echo 'no permission answer' >&2; exit 1".to_string(),
    };
    let gh_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"auth\" ]; then echo 'Logged in to github.com'; exit 0; fi\n\
         if [ \"$1\" = \"repo\" ]; then {repo_view}; fi\n\
         echo \"unexpected gh call: $*\" >&2; exit 1\n"
    );
    relay_core::testkit::bin::write_double(&bin, "gh", &gh_script, "@echo off\r\nexit 1\r\n");
    // The model double answers: a silent exit 0 is NOT an answer (the
    // `--probar` model row requires output), so the default double
    // replies `ok` like a minimal call would.
    relay_core::testkit::bin::write_double(
        &bin,
        "opencode",
        "#!/bin/sh\necho ok\nexit 0\n",
        "@echo off\r\nexit 0\r\n",
    );
    #[cfg(target_os = "linux")]
    if sin_systemd {
        servicio_double_sin_sesion(&bin, &estado);
    } else {
        servicio_double(&bin, &estado);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = sin_systemd;
        servicio_double(&bin, &estado);
    }
    Mundo {
        _tmp: tmp,
        base,
        home,
        bin,
        repo,
    }
}

/// Hermetic binary run: blank environment, PATH is only the doubles
/// dir, HOME and the relay casa inside the temp world.
fn relay(mundo: &Mundo, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.env_clear();
    cmd.args(args).current_dir(&mundo.repo);
    cmd.env("HOME", &mundo.home);
    let path = format!("{}:/usr/bin:/bin", mundo.bin.display());
    cmd.env("PATH", path);
    cmd.env("AGENT_RELAY_DIR", mundo.home.join(".agent-relay"));
    cmd.env("AGENT_RELAY_SKILL", mundo.home.join("skill-inexistente"));
    // Inside the seeded PO session: setup registers it (`alta_po`) and
    // verificar recognizes it by its harness variable alone, with no
    // `AGENT_RELAY_SESION` export to lose between commands.
    cmd.env("CLAUDE_CODE_SESSION_ID", "ses-po-check");
    cmd.env("OPENCODE_DB", mundo.base.join("opencode.db"));
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("relay runs")
}

fn texto(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn git(mundo: &Mundo, args: &[&str]) -> Output {
    relay_core::entorno::entorno_git()
        .args(["-C", mundo.repo.to_str().unwrap()])
        .args(args)
        .output()
        .expect("git runs")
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

/// Pushes local `main` to the world's origin (a local bare repo, so
/// `origin/main` exists without any network): the state the
/// `config-committed` row demands of every versioned file.
fn subir(mundo: &Mundo) {
    // --force: the shared bare primitive already carries a seed `main`.
    let o = git(mundo, &["push", "--force", "origin", "main"]);
    assert!(o.status.success(), "git push: {}", texto(&o));
}

/// Drives a world to complete with the real `relay setup --yes`, then
/// (optionally) a github.com `origin` backed by a local bare repo,
/// and commits and pushes everything setup left: the state
/// `--check` must call ready across the board. The setup run itself
/// now ends non-zero (its closing rows are still pending: nothing
/// committed or pushed yet), so only its files-to-commit list is
/// asserted here.
fn completar(mundo: &Mundo, con_remoto: bool) {
    let o = relay(
        mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert!(
        t.contains("files to commit"),
        "setup steps ran (closing may pend): {t}"
    );
    // The motor service double installed and started the service, but
    // no pass ever ran: leave a recent-pass mark, as a tick writes.
    let motor_dir = mundo.home.join(".agent-relay/motor");
    std::fs::create_dir_all(&motor_dir).expect("mkdir motor");
    let ahora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("epoch")
        .as_secs_f64();
    std::fs::write(
        motor_dir.join("ultimo.json"),
        format!("{{\"ts\": {ahora}}}"),
    )
    .expect("ultimo.json");
    // Local bare origin: pushes land there, and `origin/main` reads
    // back from it. With `con_remoto`, `origin` keeps the github.com
    // URL (so the github-remote row can be ready) and an
    // `url.insteadOf` rewrite sends the push to the bare repo.
    let (bare, _clon) =
        relay_core::testkit::repo::git::with_remote(&mundo.base, "app").expect("bare origin");
    if con_remoto {
        let o = git(
            mundo,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/example/app.git",
            ],
        );
        assert!(o.status.success(), "remote add: {}", texto(&o));
        let o = git(
            mundo,
            &[
                "config",
                &format!("url.{}.insteadOf", bare.display()),
                "https://github.com/example/app.git",
            ],
        );
        assert!(o.status.success(), "insteadOf: {}", texto(&o));
    } else {
        let o = git(mundo, &["remote", "add", "origin", bare.to_str().unwrap()]);
        assert!(o.status.success(), "remote add: {}", texto(&o));
    }
    let o = git(mundo, &["add", "-A"]);
    assert!(o.status.success(), "git add -A: {}", texto(&o));
    let o = git(
        mundo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "relay setup: commit project config",
        ],
    );
    assert!(o.status.success(), "git commit: {}", texto(&o));
    subir(mundo);
}

fn pendientes(texto: &str) -> Vec<String> {
    texto
        .lines()
        .filter(|l| l.starts_with("[pending]"))
        .map(str::to_string)
        .collect()
}

/// Empty plain directory: rows pending in order, exit 1, and not one
/// file changed nor registered (the read-only promise).
#[test]
fn check_vacio_pending_en_orden_sin_tocar_ni_registrar() {
    let mundo = mundo(Some("WRITE"));
    let proj = mundo.base.join("vacio");
    std::fs::create_dir_all(&proj).expect("mkdir vacio");
    let antes = foto(&proj);
    let registro = mundo.home.join(".agent-relay/proyectos.toml");
    assert!(!registro.exists());

    // The temp base sits inside this checkout: ceiling git discovery
    // at `base` so `vacio` is honestly not a repository.
    let techo = mundo.base.to_string_lossy().into_owned();
    let o = relay(
        &mundo,
        &["setup", "--check", proj.to_str().unwrap()],
        &[("GIT_CEILING_DIRECTORIES", &techo)],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("[ready] git:"), "{t}");
    assert!(t.contains("[pending] git-repo:"), "{t}");
    assert!(t.contains("blocked by `config`"), "{t}");
    assert!(t.contains("[pending] po-session:"), "{t}");
    // The project rows plus the motor (never installed here).
    assert!(t.contains("[pending] motor:"), "{t}");
    assert!(t.contains("[ready] disk:"), "{t}");
    assert_eq!(pendientes(&t).len(), 11, "{t}");
    assert!(
        t.trim_end().ends_with(
            "run `git init <project>` first, or clone the project and run setup inside it"
        ),
        "only the first pending fix as next step: {t}"
    );
    assert_eq!(foto(&proj), antes, "--check changed project files");
    assert!(!registro.exists(), "--check registered the project");
}

/// Complete project: every row ready, exit 0, text and JSON agree.
#[test]
fn check_completo_todo_ready_y_json_iguala_al_texto() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert_eq!(pendientes(&t).len(), 0, "{t}");
    assert!(t.contains("[ready] github-remote:"), "{t}");
    assert!(t.contains("[ready] po-session:"), "{t}");
    assert!(!t.contains("next step:"), "{t}");

    let oj = relay(
        &mundo,
        &["setup", "--check", "--json", mundo.repo.to_str().unwrap()],
        &[],
    );
    let tj = String::from_utf8_lossy(&oj.stdout).into_owned();
    assert_eq!(oj.status.code(), Some(0), "{tj}");
    let json: serde_json::Value = serde_json::from_str(&tj).expect("json parses");
    assert_eq!(json["next_step"], serde_json::Value::Null);
    let del_json: Vec<(String, String)> = json["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .map(|c| {
            (
                c["id"].as_str().expect("id").to_string(),
                c["status"].as_str().expect("status").to_string(),
            )
        })
        .collect();
    let del_texto: Vec<(String, String)> = t
        .lines()
        .filter_map(|l| {
            let resto = l.strip_prefix('[')?;
            let (estado, resto) = resto.split_once(']')?;
            let (id, _) = resto.trim().split_once(':')?;
            Some((id.to_string(), estado.to_string()))
        })
        .collect();
    assert_eq!(del_json, del_texto, "{t}\n{tj}");
    assert_eq!(del_json.len(), 18, "{tj}");
    assert!(t.contains("[ready] disk:"), "{t}");
    assert!(t.contains("[ready] motor:"), "{t}");
}

/// SETUP-OFRECE-CANAL 3: la fila `owner-channel` — sin canal `ready`
/// opcional, con canal sano `ready`, con el último envío fallido
/// `warning` con su arreglo — y en los tres casos `--check` sale 0:
/// el canal es opcional, nunca `pending`. El chequeo tampoco envía:
/// el comando configurado crearía una marca si corriera, y no corre.
/// `completar` corre `setup --yes`, que tampoco crea `canal.toml`.
#[test]
fn check_owner_channel_sin_canal_sano_y_fallido_sale_siempre_0() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let casa = mundo.home.join(".agent-relay");
    assert!(
        !casa.join("canal.toml").exists(),
        "--yes no pregunta ni crea canal.toml"
    );
    let args = ["setup", "--check", mundo.repo.to_str().unwrap()];

    let o = relay(&mundo, &args, &[]);
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("[ready] owner-channel:"), "{t}");
    assert!(
        t.contains("optional"),
        "sin canal dice que es opcional: {t}"
    );

    let marca = mundo.base.join("canal-enviado");
    std::fs::write(
        casa.join("canal.toml"),
        format!(
            "canal = \"comando\"\ncomando = [\"sh\", \"-c\", {:?}]\n",
            format!("touch {}", marca.display())
        ),
    )
    .expect("canal.toml sano");
    std::fs::write(
        casa.join("canal-estado.toml"),
        "ultimo_envio = \"2026-12-25 10:00:00\"\n",
    )
    .expect("estado sano");
    let o = relay(&mundo, &args, &[]);
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("[ready] owner-channel:"), "{t}");
    assert!(t.contains("(comando)"), "{t}");
    assert!(!marca.exists(), "--check no envía mensajes: {t}");

    std::fs::write(
        casa.join("canal-estado.toml"),
        "ultimo_error = \"synthetic send failure\"\n",
    )
    .expect("estado fallido");
    let o = relay(&mundo, &args, &[]);
    let t = texto(&o);
    assert_eq!(
        o.status.code(),
        Some(0),
        "con el último envío fallido la fila avisa, no pende: {t}"
    );
    assert!(t.contains("[warning] owner-channel:"), "{t}");
    assert!(t.contains("synthetic send failure"), "{t}");
    assert!(t.contains("relay canal estado"), "{t}");
    assert!(!marca.exists(), "--check no envía mensajes: {t}");
}

/// Gate `true` (regenerated and committed, so nothing else is stale):
/// only the gate row is pending, proposing the deduced gate.
#[test]
fn check_gate_true_solo_marca_el_gate() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let config = std::fs::read_to_string(&ruta).expect("config");
    let config = config.replace("gate = \"cargo test\"", "gate = \"true\"");
    assert!(config.contains("gate = \"true\""), "{config}");
    std::fs::write(&ruta, &config).expect("escribe gate true");
    let o = relay(&mundo, &["generar", mundo.repo.to_str().unwrap()], &[]);
    assert!(o.status.success(), "generar: {}", texto(&o));
    let o = git(
        &mundo,
        &[
            "add",
            ".agent-relay/proyecto.toml",
            ".agent-relay/README.md",
            ".agent-relay/ORG.md",
            ".agent-relay/FLUJO.md",
        ],
    );
    assert!(o.status.success(), "git add: {}", texto(&o));
    let o = git(
        &mundo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "gate true",
        ],
    );
    assert!(o.status.success(), "git commit: {}", texto(&o));
    subir(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] gate:"), "{t}");
    assert!(t.contains("gate is `true`, which proves nothing"), "{t}");
    assert!(t.contains("set `gate = \"cargo test\"`"), "{t}");
}

/// Gate `["true"]` as a list (regenerated and committed, so nothing
/// else is stale): decided on the commands, only the gate row falls.
#[test]
fn check_gate_lista_true_solo_marca_el_gate() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let config = std::fs::read_to_string(&ruta).expect("config");
    let config = config.replace("gate = \"cargo test\"", "gate = [\"true\"]");
    assert!(config.contains("gate = [\"true\"]"), "{config}");
    std::fs::write(&ruta, &config).expect("escribe gate lista true");
    let o = relay(&mundo, &["generar", mundo.repo.to_str().unwrap()], &[]);
    assert!(o.status.success(), "generar: {}", texto(&o));
    let o = git(
        &mundo,
        &[
            "add",
            ".agent-relay/proyecto.toml",
            ".agent-relay/README.md",
            ".agent-relay/ORG.md",
            ".agent-relay/FLUJO.md",
        ],
    );
    assert!(o.status.success(), "git add: {}", texto(&o));
    let o = git(
        &mundo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "gate lista true",
        ],
    );
    assert!(o.status.success(), "git commit: {}", texto(&o));
    subir(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] gate:"), "{t}");
    assert!(t.contains("gate is `true`, which proves nothing"), "{t}");
}

/// Non-GitHub remote in an otherwise complete project (a local bare
/// `origin`, pushed to, so `config-committed` can be ready): only
/// the github-remote row falls.
#[test]
fn check_remoto_ausente_solo_marca_su_fila() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, false);
    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] github-remote:"), "{t}");
    assert!(t.contains("not a github.com remote"), "{t}");
}

/// Config file dirty (a comment nobody committed; the parsed config
/// and the generated tree are unchanged): only config-committed.
#[test]
fn check_config_sin_commit_solo_marca_su_fila() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let config = std::fs::read_to_string(&ruta).expect("config");
    std::fs::write(&ruta, format!("{config}\n# una nota sin commitear\n")).expect("escribe");
    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] config-committed:"), "{t}");
    assert!(
        t.contains(".agent-relay/proyecto.toml (has uncommitted changes)"),
        "{t}"
    );
}

/// `proyecto.toml` committed but a generated file out of git
/// (`ORG.md` removed from the index, content untouched): only
/// `config-committed` is pending, naming `ORG.md`, and its fix adds
/// every versioned file.
#[test]
fn check_org_sin_commit_solo_marca_su_fila() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let o = git(&mundo, &["rm", "--cached", "-q", ".agent-relay/ORG.md"]);
    assert!(o.status.success(), "git rm --cached: {}", texto(&o));

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] config-committed:"), "{t}");
    assert!(
        t.contains(".agent-relay/ORG.md (not tracked by git)"),
        "{t}"
    );
    assert!(
        t.contains("git add .agent-relay/proyecto.toml .agent-relay/FLUJO.md .agent-relay/ORG.md .agent-relay/README.md"),
        "{t}"
    );
}

/// SETUP-LISTA-COMPLETA 2 (origin/main): a config file committed
/// locally but not pushed keeps `config-committed` pending, naming
/// the file as not in `origin/main` — the launcher validates the
/// remote main, not local HEAD. Nothing else changes (a comment), so
/// it is the only pending row.
#[test]
fn check_config_committed_sin_subir_a_origin_main_queda_pendiente_y_lo_nombra() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let config = std::fs::read_to_string(&ruta).expect("config");
    std::fs::write(
        &ruta,
        format!("{config}\n# una nota commiteada sin subir\n"),
    )
    .expect("escribe");
    let o = git(&mundo, &["add", ".agent-relay/proyecto.toml"]);
    assert!(o.status.success(), "git add: {}", texto(&o));
    let o = git(
        &mundo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "nota sin subir",
        ],
    );
    assert!(o.status.success(), "git commit: {}", texto(&o));

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] config-committed:"), "{t}");
    assert!(
        pend[0].contains(".agent-relay/proyecto.toml (not in origin/main)"),
        "{t}"
    );
    assert!(t.contains("git push origin main"), "{t}");
}

/// SETUP-LISTA-COMPLETA 2 (launcher files): a canonical entry out of
/// git (`AGENTS.md` removed from the index, content untouched and
/// current on disk) keeps `config-committed` pending naming it, and
/// its fix adds it and pushes — the same files the launcher demands.
#[test]
fn check_config_committed_cubre_las_entradas_que_exige_el_lanzador() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let o = git(&mundo, &["rm", "--cached", "-q", "AGENTS.md"]);
    assert!(o.status.success(), "git rm --cached: {}", texto(&o));

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] config-committed:"), "{t}");
    assert!(pend[0].contains("AGENTS.md (not tracked by git)"), "{t}");
    assert!(t.contains("git add"), "{t}");
    assert!(t.contains("AGENTS.md"), "{t}");
    assert!(t.contains("git push origin main"), "{t}");
}

/// The fix command named for `id` in a `--check` run: the text
/// between the first pair of backticks on its pending line.
fn arreglo_de(t: &str, id: &str) -> String {
    let linea = t
        .lines()
        .find(|l| l.contains(&format!("[pending] {id}:")))
        .unwrap_or_else(|| panic!("pending row {id}:\n{t}"));
    linea
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("backticked fix on {id} row:\n{linea}"))
        .to_string()
}

/// Runs a fix command literally, as the human it names would: the
/// shell in the project repo (its local identity and the world's
/// `insteadOf` origin rewrite are the repo's own config).
fn ejecutar_arreglo(mundo: &Mundo, arreglo: &str) {
    let o = std::process::Command::new("sh")
        .arg("-c")
        .arg(arreglo)
        .current_dir(&mundo.repo)
        .output()
        .expect("sh runs");
    assert!(o.status.success(), "arreglo `{arreglo}`: {}", texto(&o));
}

fn check_config_committed(mundo: &Mundo) -> Output {
    relay(
        mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    )
}

/// Ronda 1 (origin/main): when everything pending is committed and
/// only the push is missing, the `config-committed` fix is the push
/// alone — and running it literally against the local remote leaves
/// the row ready (the old add/commit/push chain died at commit,
/// with nothing to commit, before ever pushing).
#[test]
fn check_config_committed_solo_push_ejecutar_el_arreglo_lo_deja_ready() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let config = std::fs::read_to_string(&ruta).expect("config");
    std::fs::write(&ruta, format!("{config}\n# commiteada sin subir\n")).expect("escribe");
    let o = git(&mundo, &["add", ".agent-relay/proyecto.toml"]);
    assert!(o.status.success(), "git add: {}", texto(&o));
    let o = git(
        &mundo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "nota sin subir",
        ],
    );
    assert!(o.status.success(), "git commit: {}", texto(&o));

    let o = check_config_committed(&mundo);
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert_eq!(pendientes(&t).len(), 1, "{t}");
    let arreglo = arreglo_de(&t, "config-committed");
    assert_eq!(arreglo, "git push origin main", "{t}");

    ejecutar_arreglo(&mundo, &arreglo);

    let o = check_config_committed(&mundo);
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("[ready] config-committed:"), "{t}");
}

/// Ronda 1 (uncommitted): with changes still uncommitted the fix
/// keeps the full add/commit/push chain — and running it literally
/// against the local remote leaves the row ready.
#[test]
fn check_config_committed_sin_commitear_ejecutar_el_arreglo_lo_deja_ready() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let config = std::fs::read_to_string(&ruta).expect("config");
    std::fs::write(&ruta, format!("{config}\n# sin commitear\n")).expect("escribe");

    let o = check_config_committed(&mundo);
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert_eq!(pendientes(&t).len(), 1, "{t}");
    assert!(
        t.contains(".agent-relay/proyecto.toml (has uncommitted changes)"),
        "{t}"
    );
    let arreglo = arreglo_de(&t, "config-committed");
    assert!(arreglo.contains("git add "), "{arreglo}");
    assert!(arreglo.contains("git commit -m "), "{arreglo}");
    assert!(arreglo.ends_with("git push origin main"), "{arreglo}");

    ejecutar_arreglo(&mundo, &arreglo);

    let o = check_config_committed(&mundo);
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("[ready] config-committed:"), "{t}");
}

/// Ronda 1 (sin systemd): without a user systemd session the motor
/// row is still ready when the motor actually ran recently (the
/// foreground loop) and the project has `motor = true` — the state
/// its own fix tells the human to produce, so following the fix can
/// reach ready on such a machine.
#[cfg(target_os = "linux")]
#[test]
fn check_motor_sin_systemd_con_pasada_reciente_y_motor_true_queda_ready() {
    let mundo = mundo_con(Some("WRITE"), true);
    completar(&mundo, true);

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    let fila_motor = t
        .lines()
        .find(|l| l.contains(" motor:"))
        .expect("motor row");
    assert!(fila_motor.contains("[ready] motor:"), "{t}");
    assert!(fila_motor.contains("foreground"), "{t}");
    assert!(fila_motor.contains("last pass"), "{t}");
}

/// SETUP-LISTA-COMPLETA 3: with a `systemctl` double and no user
/// session, the `motor` row says there is no user systemd (in those
/// words) and its fix names the foreground loop instead of repeating
/// the service-install command that just failed.
#[cfg(target_os = "linux")]
#[test]
fn check_motor_sin_systemd_usuario_lo_dice_y_no_repite_instalar() {
    let mundo = mundo_con(Some("WRITE"), true);
    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let fila_motor = t
        .lines()
        .find(|l| l.contains(" motor:"))
        .expect("motor row");
    assert!(fila_motor.contains("[pending] motor:"), "{t}");
    assert!(fila_motor.contains("no user systemd"), "{t}");
    assert!(fila_motor.contains("sin systemd de usuario"), "{t}");
    let arreglo = fila_motor.split("fix: ").nth(1).expect("motor fix");
    assert!(!arreglo.contains("instalar"), "{t}");
    assert!(arreglo.contains("`relay motor`"), "{t}");
}

/// Registered through a symlink spelling of the same folder: one
/// project, ready (Unix only: `std::os::unix::fs::symlink`).
#[test]
fn check_registro_por_enlace_simb_cuenta_una_sola_vez() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    let registro_ruta = mundo.home.join(".agent-relay/proyectos.toml");
    let reg = relay_config::leer_registro(&registro_ruta).expect("registry");
    assert_eq!(reg.proyecto.len(), 1);
    let enlace = mundo.base.join("enlace-app");
    std::os::unix::fs::symlink(&mundo.repo, &enlace).expect("symlink");
    let texto_reg = format!(
        "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
        enlace.display(),
        reg.proyecto[0].gestion
    );
    std::fs::write(&registro_ruta, texto_reg).expect("rewrite registry");

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("[ready] project-registered:"), "{t}");
}

/// Inbox of the world built by `completar` (`<repo>-gestion` sibling).
fn inbox_de(mundo: &Mundo) -> PathBuf {
    mundo.base.join("app-gestion").join("inbox")
}

/// The world's gate becomes `sh gate.sh` (the script committed with the
/// config): the probe runs it in its clean temp tree, green or red as
/// `cuerpo` says.
fn fijar_gate(mundo: &Mundo, cuerpo: &str) {
    std::fs::write(mundo.repo.join("gate.sh"), cuerpo).expect("gate.sh");
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let config = std::fs::read_to_string(&ruta).expect("config");
    let config = config.replace("gate = \"cargo test\"", "gate = \"sh gate.sh\"");
    assert!(config.contains("gate = \"sh gate.sh\""), "{config}");
    std::fs::write(&ruta, &config).expect("escribe gate");
    let o = relay(mundo, &["generar", mundo.repo.to_str().unwrap()], &[]);
    assert!(o.status.success(), "generar: {}", texto(&o));
    let o = git(
        mundo,
        &[
            "add",
            "gate.sh",
            ".agent-relay/proyecto.toml",
            ".agent-relay/README.md",
            ".agent-relay/ORG.md",
            ".agent-relay/FLUJO.md",
        ],
    );
    assert!(o.status.success(), "git add: {}", texto(&o));
    let o = git(
        mundo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "gate de prueba",
        ],
    );
    assert!(o.status.success(), "git commit: {}", texto(&o));
    subir(mundo);
}

/// Registers `sesion` as a `po` row in the gestion registry, the row
/// `relay registrar --rol po` writes beside the mailbox assignment:
/// the po-session check row only reads ready when the session
/// identidad assigns the PO mailbox is that registered supervisor.
fn registrar_po_en_registro(mundo: &Mundo, sesion: &str, harness: &str) {
    let gestion = mundo.base.join("app-gestion");
    let dir = gestion.join(".sesiones");
    std::fs::create_dir_all(&dir).expect(".sesiones");
    use std::io::Write as _;
    let mut registro = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("registro.jsonl"))
        .expect("registro.jsonl");
    writeln!(
        registro,
        r#"{{"sesion":"{sesion}","rol":"po","hash":"","harness":"{harness}"}}"#
    )
    .expect("registro row");
}

/// A PO session the wake can deliver to: a grok registry row and a fake
/// `grok` binary that stays alive briefly (its pid is the busy proof).
fn registrar_po_grok(mundo: &Mundo) {
    let inbox = inbox_de(mundo);
    std::fs::create_dir_all(&inbox).expect("inbox");
    std::fs::write(
        inbox.join(".pm-sessions.json"),
        r#"{"PO":{"harness":"grok","id":"0191aaaa-bbbb-4ccc-dddd-eeeeeeeeeeee"}}"#,
    )
    .expect("pm-sessions");
    registrar_po_en_registro(mundo, "0191aaaa-bbbb-4ccc-dddd-eeeeeeeeeeee", "grok");
    let log = mundo.base.join("grok-llamadas.log");
    let log_txt = log.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        &mundo.bin,
        "grok",
        &format!("#!/bin/sh\necho \"$@\" >> \"{log_txt}\"\nexec sleep 8\n"),
        "@echo off\r\nexit 0\r\n",
    );
}

/// A PO session that wakes through its own plugin's hook: the normal
/// wake answers `skipped: ... despierta por el hook de su harness` and
/// records no `aviso.despertado`. A silent `claude` double sits on PATH
/// for the rows that look for the binary.
fn registrar_po_claude(mundo: &Mundo) {
    let inbox = inbox_de(mundo);
    std::fs::create_dir_all(&inbox).expect("inbox");
    std::fs::write(
        inbox.join(".pm-sessions.json"),
        r#"{"PO":{"harness":"claude","id":"ses-claude-po"}}"#,
    )
    .expect("pm-sessions");
    registrar_po_en_registro(mundo, "ses-claude-po", "claude");
    relay_core::testkit::bin::write_double(
        &mundo.bin,
        "claude",
        "#!/bin/sh\necho ok\nexit 0\n",
        "@echo off\r\nexit 0\r\n",
    );
}

/// Simulates the PO session's plugin seeing the probe message: a
/// thread watches the PO mailbox and records the `aviso.visto` fact of
/// the setup-probe message as soon as it lands.
fn registrar_visto_cuando_llegue(mundo: &Mundo) {
    let inbox = inbox_de(mundo);
    std::thread::spawn(move || {
        let inicio = std::time::Instant::now();
        while inicio.elapsed() < std::time::Duration::from_secs(20) {
            let localizado = relay_notify::mailbox::Mailbox::new(&inbox, "PO")
                .and_then(|b| b.messages())
                .ok()
                .and_then(|mensajes| {
                    mensajes
                        .iter()
                        .find(|m| m.text.contains("Setup probe"))
                        .map(|m| m.id.clone())
                });
            if let Some(id) = localizado {
                if let Ok(base) = relay_log::conectar(&relay_log::ruta_db(&inbox)) {
                    let cuando = relay_core::entorno::epoch_now().to_string();
                    if relay_log::aviso::registrar(
                        &base,
                        "PO",
                        &id,
                        relay_log::aviso::TIPO_VISTO,
                        &serde_json::json!({}),
                        "doble-po-plugin",
                        &cuando,
                    )
                    .is_ok()
                    {
                        return;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });
}

/// The world's declared dev harness becomes `claude` (regenerated and
/// committed, so `--check` stays green): the probe then speaks through
/// the adapter whose launch runs in the background.
fn fijar_harness_dev_claude(mundo: &Mundo) {
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let config = std::fs::read_to_string(&ruta).expect("config");
    let indice = config.find("[roles.dev]").expect("[roles.dev]");
    let (antes, desde) = config.split_at(indice);
    let desde = desde.replacen("harness = \"opencode\"", "harness = \"claude\"", 1);
    assert!(desde.contains("harness = \"claude\""), "{config}");
    std::fs::write(&ruta, format!("{antes}{desde}")).expect("escribe harness");
    let o = relay(mundo, &["generar", mundo.repo.to_str().unwrap()], &[]);
    assert!(o.status.success(), "generar: {}", texto(&o));
    let o = git(
        mundo,
        &[
            "add",
            ".agent-relay/proyecto.toml",
            ".agent-relay/README.md",
            ".agent-relay/ORG.md",
            ".agent-relay/FLUJO.md",
        ],
    );
    assert!(o.status.success(), "git add: {}", texto(&o));
    let o = git(
        mundo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "harness claude de prueba",
        ],
    );
    assert!(o.status.success(), "git commit: {}", texto(&o));
    subir(mundo);
}

/// Ends the fake grok wake still sleeping from a previous probe run,
/// so a second `--probar` in the same world wakes a fresh one instead
/// of finding the PO session busy.
fn matar_grok_falso(mundo: &Mundo) {
    let pid_ruta = inbox_de(mundo)
        .join(".despertar")
        .join("0191aaaa-bbbb-4ccc-dddd-eeeeeeeeeeee.pid");
    if let Ok(pid) = std::fs::read_to_string(&pid_ruta) {
        let _ = std::process::Command::new("kill").arg(pid.trim()).output();
    }
}

/// The harness double hangs (and leaves a marker proving it ran).
fn opencode_colgado(mundo: &Mundo) -> PathBuf {
    let marca = mundo.base.join("opencode-llamado");
    let marca_txt = marca.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        &mundo.bin,
        "opencode",
        &format!("#!/bin/sh\ntouch \"{marca_txt}\"\nexec sleep 10\n"),
        "@echo off\r\nexit 0\r\n",
    );
    marca
}

/// TMPDIR pinned inside the world, so the gate probe's temp tree is
/// observable (and must be gone afterwards).
fn env_tmp(mundo: &Mundo) -> (String, String) {
    (
        "TMPDIR".to_string(),
        mundo.base.join("tmpdisco").to_string_lossy().into_owned(),
    )
}

fn temporal_vacio(mundo: &Mundo) {
    let tmp = mundo.base.join("tmpdisco");
    let n = std::fs::read_dir(&tmp).expect("tmpdisco").count();
    assert_eq!(n, 0, "la carpeta temporal del gate quedó en disco");
}

/// Something pending in `--check`: `--probar` stops there — no probe
/// runs (the hanging harness double is never called), no token note,
/// no test message.
#[test]
fn probar_con_check_pendiente_no_ejecuta_ninguna_prueba() {
    let mundo = mundo(Some("WRITE"));
    let marca = opencode_colgado(&mundo);
    let tmp = env_tmp(&mundo);
    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[("TMPDIR", &tmp.1)],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(!t.contains("] model:"), "sin fila de modelo: {t}");
    assert!(!t.contains("] notice:"), "sin fila de aviso: {t}");
    assert!(!t.contains("consumes tokens"), "sin nota de coste: {t}");
    assert!(!marca.exists(), "el modelo no debió llamarse");
    assert!(
        !inbox_de(&mundo).join("PO.md").exists(),
        "sin mensaje de prueba en el buzón"
    );
}

/// Everything in order: the three probes pass in order after the check
/// list, the cost note is said first, `--json` carries the same rows
/// and codes, and the gate's temp tree is gone.
#[test]
fn probar_todo_en_orden_tres_ready_y_json_iguala() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(&mundo, "#!/bin/sh\necho puerta verde\nexit 0\n");
    registrar_po_grok(&mundo);
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[("TMPDIR", &tmp.1)],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("consumes tokens"), "nota de coste: {t}");
    assert!(t.contains("compilation time"), "nota de coste: {t}");
    assert_eq!(pendientes(&t).len(), 0, "{t}");
    // The probe gate row is the one that passed on the clean tree (the
    // check list carries its own earlier `gate` row).
    let (pm, pg, pn) = (
        t.find("[ready] model:").expect("fila model"),
        t.find("passed on a clean tree").expect("fila gate"),
        t.find("[ready] notice:").expect("fila notice"),
    );
    assert!(pm < pg && pg < pn, "orden modelo<gate<aviso: {t}");
    temporal_vacio(&mundo);
    matar_grok_falso(&mundo);

    let oj = relay(
        &mundo,
        &["setup", "--probar", "--json", mundo.repo.to_str().unwrap()],
        &[("TMPDIR", &tmp.1)],
    );
    let tj = String::from_utf8_lossy(&oj.stdout).into_owned();
    assert_eq!(oj.status.code(), Some(0), "{tj}");
    let json: serde_json::Value = serde_json::from_str(&tj).expect("json parses");
    assert_eq!(json["next_step"], serde_json::Value::Null);
    let filas_json = json["checks"].as_array().expect("checks");
    assert_eq!(filas_json.len(), 21, "{tj}");
    let ultimas: Vec<(&str, &str)> = filas_json[18..]
        .iter()
        .map(|c| {
            (
                c["id"].as_str().expect("id"),
                c["status"].as_str().expect("status"),
            )
        })
        .collect();
    assert_eq!(
        ultimas,
        [("model", "ready"), ("gate", "ready"), ("notice", "ready")],
        "{tj}"
    );
}

/// Model double that never answers in time: only the model row falls;
/// gate and notice still run and stay ready.
#[test]
fn probar_modelo_sin_respuesta_solo_marca_su_fila() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(&mundo, "#!/bin/sh\nexit 0\n");
    registrar_po_grok(&mundo);
    let marca = opencode_colgado(&mundo);
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[("TMPDIR", &tmp.1), ("AGENT_RELAY_PROBAR_TIMEOUT_S", "0.5")],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(marca.exists(), "el modelo debió intentarse: {t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] model:"), "{t}");
    assert!(t.contains("did not answer within"), "{t}");
    assert!(t.contains("[ready] gate:"), "{t}");
    assert!(t.contains("[ready] notice:"), "{t}");
}

/// Red gate: only its row falls, naming the log path (the log holds the
/// phase output), and the temp tree is removed even on red.
#[test]
fn probar_gate_rojo_muestra_log_y_no_deja_temporal() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(&mundo, "#!/bin/sh\necho salida-gate-roja\nexit 3\n");
    registrar_po_grok(&mundo);
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[("TMPDIR", &tmp.1)],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] gate:"), "{t}");
    assert!(t.contains("gate is red"), "{t}");
    assert!(t.contains("[ready] model:"), "{t}");
    assert!(t.contains("[ready] notice:"), "{t}");
    let resto = t.split("log: ").nth(1).expect("ruta de log");
    let ruta_log = resto.split("; fix:").next().expect("fin de ruta").trim();
    let log = std::fs::read_to_string(ruta_log)
        .unwrap_or_else(|e| panic!("log legible en {ruta_log}: {e}\n{t}"));
    assert!(log.contains("salida-gate-roja"), "log: {log}");
    temporal_vacio(&mundo);
}

/// Notice with nowhere to land: the PO mailbox is assigned to the
/// registered supervisor, but that session is busy (its grok wake pid
/// is alive), so the wake records no delivery. Only the notice row
/// falls; model and gate stay ready. The test message did reach the
/// mailbox — what is missing is the recorded delivery. (Deleting the
/// assignment instead would now leave po-session itself pending —
/// registered supervisor, no assigned session — and `--probar` would
/// stop at the check list before any probe ran.)
#[test]
fn probar_aviso_sin_entregar_solo_marca_su_fila() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(&mundo, "#!/bin/sh\nexit 0\n");
    // `completar`'s setup registered `ses-po-check` as the supervisor
    // and assigned it the PO mailbox; repoint that same registered
    // session at a grok harness whose wake pid stays alive, so the
    // session reads busy while po-session still reads ready.
    std::fs::write(
        inbox_de(&mundo).join(".pm-sessions.json"),
        r#"{"PO":{"harness":"grok","id":"ses-po-check"}}"#,
    )
    .expect("pm-sessions");
    let mut dormido = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("sleep");
    let pid = dormido.id();
    let dir_pid = inbox_de(&mundo).join(".despertar");
    std::fs::create_dir_all(&dir_pid).expect(".despertar");
    std::fs::write(dir_pid.join("ses-po-check.pid"), format!("{pid}\n")).expect("pid file");
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[("TMPDIR", &tmp.1)],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] notice:"), "{t}");
    assert!(t.contains("was not delivered to the PO session"), "{t}");
    assert!(t.contains("[ready] model:"), "{t}");
    assert!(t.contains("[ready] gate:"), "{t}");
    let buzon =
        std::fs::read_to_string(inbox_de(&mundo).join("PO.md")).expect("mensaje en el buzón PO");
    assert!(buzon.contains("Setup probe"), "{buzon}");
    assert!(!buzon.contains("[encargo]"), "sin encargo abierto: {buzon}");
    let _ = dormido.kill();
    let _ = dormido.wait();
}

/// Background-style model double: exits 0 at once without answering
/// (the old `--bg` handoff shape). Even through the foreground minimal
/// call, no output means no answer: only the model row falls, and the
/// double's argv log proves no `--bg` was ever constructed.
#[test]
fn probar_modelo_fondo_sin_respuesta_queda_pending() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(&mundo, "#!/bin/sh\nexit 0\n");
    registrar_po_grok(&mundo);
    fijar_harness_dev_claude(&mundo);
    let args_log = mundo.base.join("claude-args.log");
    let args_txt = args_log.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        &mundo.bin,
        "claude",
        &format!("#!/bin/sh\necho \"$@\" >> \"{args_txt}\"\nexit 0\n"),
        "@echo off\r\nexit 0\r\n",
    );
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[("TMPDIR", &tmp.1)],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] model:"), "{t}");
    assert!(t.contains("without a model reply"), "{t}");
    assert!(t.contains("[ready] gate:"), "{t}");
    assert!(t.contains("[ready] notice:"), "{t}");
    let args = std::fs::read_to_string(&args_log).expect("el doble debió llamarse");
    assert!(!args.contains("--bg"), "sin lanzamiento de fondo: {args}");
    assert!(
        args.contains("-p"),
        "llamada mínima en primer plano: {args}"
    );
}

/// The adapter's declared model key reaches the probe child (the same
/// construction as a real dev launch), and its value is never printed.
#[test]
fn probar_modelo_llave_adapter_llega_al_hijo() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(&mundo, "#!/bin/sh\nexit 0\n");
    registrar_po_grok(&mundo);
    // The installed skill declares the opencode model's key.
    let adapter = mundo.home.join("skill-inexistente/adapters/opencode");
    std::fs::create_dir_all(&adapter).expect("adapter dir");
    std::fs::write(
        adapter.join("adapter.toml"),
        "llave_modelo = \"OPENCODE_API_KEY\"\n",
    )
    .expect("adapter.toml");
    let marca = mundo.base.join("llave-recibida");
    let marca_txt = marca.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        &mundo.bin,
        "opencode",
        &format!("#!/bin/sh\nprintf %s \"$OPENCODE_API_KEY\" > \"{marca_txt}\"\necho ok\nexit 0\n"),
        "@echo off\r\nexit 0\r\n",
    );
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[
            ("TMPDIR", &tmp.1),
            ("OPENCODE_API_KEY", "sk-doble-de-prueba"),
        ],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("[ready] model:"), "{t}");
    let recibida = std::fs::read_to_string(&marca).expect("marca de la llave");
    assert_eq!(recibida, "sk-doble-de-prueba");
    assert!(
        !t.contains("sk-doble-de-prueba"),
        "el valor de la llave nunca se imprime: {t}"
    );
}

/// PO that wakes through its plugin: the session sees the probe
/// message (`aviso.visto`) inside the wait, so the notice row is ready
/// even though no `aviso.despertado` is ever recorded.
#[test]
fn probar_aviso_plugin_con_visto_queda_ready() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(&mundo, "#!/bin/sh\nexit 0\n");
    registrar_po_claude(&mundo);
    registrar_visto_cuando_llegue(&mundo);
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[
            ("TMPDIR", &tmp.1),
            ("AGENT_RELAY_PROBAR_AVISO_ESPERA_S", "5"),
        ],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert_eq!(pendientes(&t).len(), 0, "{t}");
    assert!(t.contains("[ready] notice:"), "{t}");
    assert!(t.contains("seen by the PO session"), "{t}");
}

/// Same plugin-wake PO, but nothing records `aviso.visto` within the
/// (test-shortened) wait: only the notice row falls, and its fix names
/// the open session, the installed plugin and no turn in course.
#[test]
fn probar_aviso_plugin_sin_visto_queda_pending() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(&mundo, "#!/bin/sh\nexit 0\n");
    registrar_po_claude(&mundo);
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[
            ("TMPDIR", &tmp.1),
            ("AGENT_RELAY_PROBAR_AVISO_ESPERA_S", "0.5"),
        ],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let pend = pendientes(&t);
    assert_eq!(pend.len(), 1, "{t}");
    assert!(pend[0].contains("[pending] notice:"), "{t}");
    assert!(t.contains("was not seen by the PO session"), "{t}");
    assert!(t.contains("session is open"), "{t}");
    assert!(t.contains("plugin installed"), "{t}");
    assert!(t.contains("no turn"), "{t}");
    assert!(t.contains("[ready] model:"), "{t}");
    assert!(t.contains("[ready] gate:"), "{t}");
}

/// Gate probe under the real gate's preparation: the phase reads
/// `$GATE_HEAD` (from `gate_env`) and a variable the project declares
/// in `[entorno_dev]`. With an empty `extra` this gate went red.
#[test]
fn probar_gate_lee_gate_head_y_entorno_declarado() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    fijar_gate(
        &mundo,
        "#!/bin/sh\n\
         [ -n \"$GATE_HEAD\" ] || { echo \"sin GATE_HEAD\"; exit 5; }\n\
         [ \"$MI_VAR_DE_GATE\" = \"valor-declarado\" ] || { echo \"falta la var declarada: [$MI_VAR_DE_GATE]\"; exit 6; }\n\
         echo puerta verde\nexit 0\n",
    );
    // Declare the variable and commit it with the gate config.
    let ruta = mundo.repo.join(".agent-relay/proyecto.toml");
    let mut config = std::fs::read_to_string(&ruta).expect("config");
    assert!(!config.contains("MI_VAR_DE_GATE"), "{config}");
    config.push_str("\n[entorno_dev]\nMI_VAR_DE_GATE = \"valor-declarado\"\n");
    std::fs::write(&ruta, &config).expect("escribe entorno_dev");
    let o = relay(&mundo, &["generar", mundo.repo.to_str().unwrap()], &[]);
    assert!(o.status.success(), "generar: {}", texto(&o));
    let o = git(
        &mundo,
        &[
            "add",
            ".agent-relay/proyecto.toml",
            ".agent-relay/README.md",
            ".agent-relay/ORG.md",
            ".agent-relay/FLUJO.md",
        ],
    );
    assert!(o.status.success(), "git add: {}", texto(&o));
    let o = git(
        &mundo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "entorno declarado de prueba",
        ],
    );
    assert!(o.status.success(), "git commit: {}", texto(&o));
    subir(&mundo);
    registrar_po_grok(&mundo);
    let tmp = env_tmp(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--probar", mundo.repo.to_str().unwrap()],
        &[("TMPDIR", &tmp.1)],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert_eq!(pendientes(&t).len(), 0, "{t}");
    assert!(t.contains("[ready] gate:"), "{t}");
    assert!(t.contains("passed on a clean tree"), "{t}");
    temporal_vacio(&mundo);
    matar_grok_falso(&mundo);
}

/// After completing a world, a second `relay setup --yes` closes with
/// exit 0, the `relay setup: ready` line and no `[pending]` row.
#[test]
fn setup_yes_tras_completar_exit_0_ready_sin_pending() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);

    let o = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("relay setup: ready"), "{t}");
    assert!(pendientes(&t).is_empty(), "{t}");
}

// SETUP-DEMO: `relay setup --demo` over a completed world (harness and
// `gh` doubles, local bare origin): a thread plays the motor side — it
// watches the demo queue entry appear and stamps the live receipt with
// the PR (or the rejection) through the receipt writer itself.

/// Demo poll pinned short so the threaded advance lands in milliseconds.
const DEMO_ENVS: &[(&str, &str)] = &[
    ("AGENT_RELAY_DEMO_ESPERA_S", "0.1"),
    ("AGENT_RELAY_DEMO_TIMEOUT_S", "25"),
];

/// Synthetic blocking reason an invented launcher refusal carries in the
/// receipt's `error` field (never a real case's words).
const MOTIVO_BLOQUEO_DEMO: &str =
    "guardia sintética de ejemplo: una condición previa rechazó el pedido";

/// Synthetic recorded return motive, distinct from the blocking reason.
const MOTIVO_DEVUELTO_DEMO: &str = "devolución sintética de ejemplo: el revisor pidió otro intento";

/// The `registrado` doc with PR 7 the simulated motor stamps.
fn doc_demo_pr(id: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "ticket": "EXAMPLE-1",
        "status": "delivered",
        "pr": 7,
        "pr_repo": "example/app",
        "pr_head": "0123456789abcdef0123456789abcdef01234567",
        "commit": "0123456789abcdef0123456789abcdef01234567",
        "branch": format!("dev/{id}"),
        "session": "ses-demo-test",
        "base": "main",
    })
}

/// The `sin_entrega` doc with a motive the simulated motor stamps.
fn doc_demo_rechazo(id: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "ticket": "EXAMPLE-1",
        "status": "sin_entrega",
        "motivo": "gate rojo de la demostracion: hello.txt no traia hello",
        "branch": format!("dev/{id}"),
        "session": "ses-demo-test",
        "base": "main",
    })
}

/// The `superseded` (returned) doc: a recorded return motive plus a
/// blocking `error`, both synthetic, so priority between them is visible.
fn doc_demo_devuelto(id: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "ticket": "EXAMPLE-1",
        "status": "superseded",
        "motivo": MOTIVO_DEVUELTO_DEMO,
        "error": MOTIVO_BLOQUEO_DEMO,
        "branch": format!("dev/{id}"),
        "session": "ses-demo-test",
        "base": "main",
    })
}

/// Plays the motor: waits for the EXAMPLE-1 queue entry, then stamps its
/// receipt `registrado` with PR 7 (or `sin_entrega` with a motive).
fn simular_motor_demo(mundo: &Mundo, con_pr: bool) {
    impulsar_demo(
        mundo,
        if con_pr {
            doc_demo_pr
        } else {
            doc_demo_rechazo
        },
    );
}

/// Plays the motor returning the order: stamps the `superseded` doc.
fn simular_motor_demo_devuelto(mundo: &Mundo) {
    impulsar_demo(mundo, doc_demo_devuelto);
}

/// Waits for the EXAMPLE-1 queue entry, then stamps its receipt with the
/// doc `doc_de` builds for its id, through the receipt writer itself.
fn impulsar_demo(mundo: &Mundo, doc_de: fn(&str) -> serde_json::Value) {
    let inbox = inbox_de(mundo);
    std::thread::spawn(move || {
        // The queue is the event store now, not a file: the demo order's
        // id is its queue receipt row, read straight from the store the
        // enqueuing itself wrote.
        let inicio = std::time::Instant::now();
        let mut id: Option<String> = None;
        while inicio.elapsed() < std::time::Duration::from_secs(90) {
            let estado_hilo = match relay_log::conectar(&relay_log::ruta_db(&inbox)) {
                Ok(base) => base
                    // Only the published .json row: encolar writes .delivery first, so matching it would stamp the PR before publication.
                    .prepare(
                        "SELECT id FROM recibos \
                         WHERE json_extract(datos, '$.ticket') = 'EXAMPLE-1' \
                           AND sufijo = '.json' \
                         ORDER BY id DESC LIMIT 1",
                    )
                    .and_then(|mut consulta| {
                        consulta.query_row([], |fila| fila.get::<_, String>(0))
                    })
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            if let Ok(hallado) = &estado_hilo {
                id = Some(hallado.clone());
            }
            if id.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let Some(id) = id else { return };
        // The motor side, seeded as history over the queued order: the
        // importer walks the typed path (launch, delivery, PR) that a
        // single live stamp cannot jump in one step.
        let doc = doc_de(&id);
        for _intento in 0..100 {
            let res = match relay_log::conectar(&relay_log::ruta_db(&inbox)) {
                Ok(mut base) => relay_core::ids::PedidoId::nuevo(id.clone())
                    .map_err(|e| e.to_string())
                    .and_then(|pid| {
                        relay_log::importar_recibo(
                            &mut base,
                            &inbox,
                            &pid,
                            &doc,
                            "2026-12-23T00:00:00Z",
                            "test/motor-demo",
                            "test/recibo/EXAMPLE-1",
                        )
                        .map_err(|e| e.to_string())
                    }),
                Err(e) => Err(e.to_string()),
            };
            if res.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    });
}

/// Point 1 (success) and 3: the demo creates its ticket, prompt and row,
/// enqueues EXAMPLE-1 and follows it to the PR link; `--json` carries
/// the final state, a null motive and the link, exit 0.
#[test]
fn demo_llega_al_enlace_de_la_pr_y_json_lleva_estado_motivo_y_enlace() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    simular_motor_demo(&mundo, true);

    let o = relay(
        &mundo,
        &[
            "setup",
            "--demo",
            "--yes",
            "--json",
            mundo.repo.to_str().unwrap(),
        ],
        DEMO_ENVS,
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("gasta cupo del modelo"), "coste avisado: {t}");
    let json: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&o.stdout).trim()).expect("json parses");
    assert_eq!(json["ticket"], "EXAMPLE-1", "{json}");
    assert!(
        json["pedido"]
            .as_str()
            .is_some_and(|p| p.starts_with("EXAMPLE-1--")),
        "pedido encolado: {json}"
    );
    assert!(
        json["estado"].as_str().is_some_and(|e| !e.is_empty()),
        "estado final: {json}"
    );
    assert_eq!(json["motivo"], serde_json::Value::Null, "{json}");
    assert_eq!(json["pr"], 7, "{json}");
    assert_eq!(
        json["pr_url"], "https://github.com/example/app/pull/7",
        "{json}"
    );

    let gestion = mundo.base.join("app-gestion");
    assert!(
        gestion.join("epic-ejemplo/tickets/EXAMPLE-1.md").is_file(),
        "ticket de ejemplo creado"
    );
    assert!(
        gestion.join("prompts/EXAMPLE-1.md").is_file(),
        "prompt de ejemplo creado"
    );
    let status = std::fs::read_to_string(gestion.join("epic-ejemplo/STATUS.md"))
        .expect("STATUS de la demostracion");
    assert!(status.contains("| EXAMPLE-1 "), "fila creada: {status}");
}

/// Point 1 (rejection): a stopped demo names its motive and exits
/// non-zero, with no PR link.
#[test]
fn demo_rechazo_muestra_el_motivo_y_sale_con_error() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    simular_motor_demo(&mundo, false);

    let o = relay(
        &mundo,
        &["setup", "--demo", "--yes", mundo.repo.to_str().unwrap()],
        DEMO_ENVS,
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(
        t.contains("gate rojo de la demostracion: hello.txt no traia hello"),
        "motivo del rechazo: {t}"
    );
    assert!(!t.contains("pull request:"), "sin enlace de PR: {t}");
}

/// Plays the launcher refusal: waits for the EXAMPLE-1 queue entry, then
/// blocks it through the real `reserva::bloquear`, which stores the
/// reason in the receipt's `error` field.
fn simular_motor_demo_bloqueado(mundo: &Mundo) {
    let inbox = inbox_de(mundo);
    std::thread::spawn(move || {
        for _intento in 0..900 {
            let mut cola = relay_engine::lanzador::elegir::cola_pendiente(&inbox);
            if let Some(pos) = cola
                .iter()
                .position(|c| c.campo("ticket") == Some("EXAMPLE-1"))
            {
                let mut c = cola.swap_remove(pos);
                if relay_engine::lanzador::reserva::bloquear(
                    &inbox,
                    &mut c,
                    MOTIVO_BLOQUEO_DEMO,
                    "2026-12-23T00:00:00Z",
                )
                .is_ok()
                {
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
}

/// Blocked demo order: the launcher's own `bloquear` stores its reason in
/// `error`, and the stopped demo names that reason — in the text form
/// and in `--json` — with a non-zero exit and no PR link.
#[test]
fn demo_bloqueada_por_el_lanzador_muestra_su_error_en_texto_y_en_json() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    simular_motor_demo_bloqueado(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--demo", "--yes", mundo.repo.to_str().unwrap()],
        DEMO_ENVS,
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(
        t.contains(MOTIVO_BLOQUEO_DEMO),
        "razón guardada al bloquear: {t}"
    );
    assert!(!t.contains("pull request:"), "sin enlace de PR: {t}");

    let o = relay(
        &mundo,
        &[
            "setup",
            "--demo",
            "--yes",
            "--json",
            mundo.repo.to_str().unwrap(),
        ],
        DEMO_ENVS,
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let json: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&o.stdout).trim()).expect("json parses");
    assert_eq!(
        json["motivo"].as_str(),
        Some(MOTIVO_BLOQUEO_DEMO),
        "motivo en json: {json}"
    );
    assert_eq!(json["pr"], serde_json::Value::Null, "{json}");
    assert_eq!(json["pr_url"], serde_json::Value::Null, "{json}");
}

/// Returned demo order: its recorded return motive keeps priority over
/// the receipt's `error` text, which the stored receipt also carries.
#[test]
fn demo_devuelta_muestra_su_motivo_registrado_y_no_el_error_del_recibo() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    simular_motor_demo_devuelto(&mundo);

    let o = relay(
        &mundo,
        &[
            "setup",
            "--demo",
            "--yes",
            "--json",
            mundo.repo.to_str().unwrap(),
        ],
        DEMO_ENVS,
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let json: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&o.stdout).trim()).expect("json parses");
    assert_eq!(
        json["motivo"].as_str(),
        Some(MOTIVO_DEVUELTO_DEMO),
        "motivo registrado de la devolución: {json}"
    );
    assert!(
        !t.contains(MOTIVO_BLOQUEO_DEMO),
        "el error del recibo no desplaza al motivo: {t}"
    );

    let pedido = json["pedido"].as_str().expect("pedido en json");
    let inbox = inbox_de(&mundo);
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("base");
    let pid = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let recibo = relay_log::mostrar_recibo(&base, &inbox, &pid)
        .expect("recibo legible")
        .expect("fila del recibo");
    assert_eq!(
        recibo["error"].as_str(),
        Some(MOTIVO_BLOQUEO_DEMO),
        "el recibo también guarda el error: {recibo}"
    );
    assert_eq!(
        recibo["motivo"].as_str(),
        Some(MOTIVO_DEVUELTO_DEMO),
        "el recibo guarda el motivo: {recibo}"
    );
}

/// Point 4: repeating the demo while EXAMPLE-1 is open follows the same
/// order to the same link; the launch log still holds a single entry.
#[test]
fn demo_repetida_sigue_el_mismo_pedido_sin_duplicar() {
    let mundo = mundo(Some("WRITE"));
    completar(&mundo, true);
    simular_motor_demo(&mundo, true);

    let o = relay(
        &mundo,
        &["setup", "--demo", "--yes", mundo.repo.to_str().unwrap()],
        DEMO_ENVS,
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(
        t.contains("https://github.com/example/app/pull/7"),
        "enlace de la PR: {t}"
    );

    let o = relay(
        &mundo,
        &["setup", "--demo", "--yes", mundo.repo.to_str().unwrap()],
        DEMO_ENVS,
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(
        t.contains("https://github.com/example/app/pull/7"),
        "la repetida sigue el mismo enlace: {t}"
    );
    assert!(
        t.contains("ya está abierto"),
        "sigue el pedido abierto: {t}"
    );

    let entradas = relay_log::launches_at(&inbox_de(&mundo));
    let del_demo: Vec<&serde_json::Value> = entradas
        .iter()
        .filter(|e| e.get("ticket").and_then(|v| v.as_str()) == Some("EXAMPLE-1"))
        .collect();
    assert_eq!(del_demo.len(), 1, "un solo pedido en el log: {del_demo:?}");
}

/// Points 2 and 3 (early refusal): without `--yes` and without a
/// terminal the demo starts nothing — no ticket, no queue — and the
/// JSON form carries the motive with a null link.
#[test]
fn demo_sin_confirmacion_no_crea_nada_y_json_lleva_el_motivo() {
    let mundo = mundo(Some("WRITE"));

    let o = relay(
        &mundo,
        &["setup", "--demo", "--json", mundo.repo.to_str().unwrap()],
        DEMO_ENVS,
    );
    let tj = String::from_utf8_lossy(&o.stdout).into_owned();
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    let json: serde_json::Value = serde_json::from_str(tj.trim()).expect("json parses");
    assert_eq!(json["estado"], "error", "{json}");
    assert_eq!(json["pedido"], serde_json::Value::Null, "{json}");
    assert_eq!(json["pr_url"], serde_json::Value::Null, "{json}");
    let motivo = json["motivo"].as_str().expect("motivo");
    assert!(motivo.contains("cupo del modelo"), "motivo: {motivo}");
    assert!(
        !mundo.base.join("app-gestion").exists(),
        "sin confirmación no se crea la gestión"
    );
}

/// Point 2 (second half): a plain `setup --yes` run sets the project up
/// but launches no demonstration — no demo ticket, prompt or queue.
#[test]
fn yes_solo_no_lanza_la_demostracion() {
    let mundo = mundo(Some("WRITE"));

    let o = relay(
        &mundo,
        &["setup", "--yes", mundo.repo.to_str().unwrap()],
        &[],
    );
    let t = texto(&o);
    assert!(t.contains("files to commit"), "setup corrió: {t}");
    let gestion = mundo.base.join("app-gestion");
    assert!(
        !gestion.join("epic-ejemplo").exists(),
        "sin ticket de demostración"
    );
    assert!(
        !gestion.join("prompts/EXAMPLE-1.md").exists(),
        "sin prompt de demostración"
    );
    let cola = gestion.join("inbox/.lanzar");
    let hay_demo = std::fs::read_dir(&cola).is_ok_and(|rd| {
        rd.flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("EXAMPLE-1--"))
    });
    assert!(!hay_demo, "sin pedido de demostración en la cola");
}

/// SETUP-IDENTIDAD-GIT: isolation from any global/system identity the
/// host machine may carry, so only the local config and the
/// `GIT_AUTHOR_*`/`GIT_COMMITTER_*` environment can decide the row.
const SIN_CONFIG_IDENTIDAD: [(&str, &str); 2] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
];

/// Removes the fixture local identity `mundo` starts with and pins
/// `user.useConfigOnly=true`, so git cannot guess an email from the
/// user/host when no name or email is configured anywhere.
fn quitar_identidad(mundo: &Mundo) {
    for clave in ["user.name", "user.email"] {
        let o = git(mundo, &["config", "--unset", clave]);
        assert!(o.status.success(), "unset {clave}: {}", texto(&o));
    }
    let o = git(mundo, &["config", "user.useConfigOnly", "true"]);
    assert!(o.status.success(), "useConfigOnly: {}", texto(&o));
}

fn fila_identidad(tj: &str) -> serde_json::Value {
    let json: serde_json::Value = serde_json::from_str(tj).expect("json parses");
    json["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "git-identity")
        .cloned()
        .expect("git-identity row")
}

/// SETUP-IDENTIDAD-GIT 1 y 2: sin identidad la fila queda pendiente
/// (actor `human`, ambos comandos `git config --global` con valores
/// de ejemplo), bloqueada por `git-repo` fuera de un árbol, y lista
/// con identidad local o por variables de entorno.
#[test]
fn check_identidad_git_ausente_bloqueada_y_ready_con_local_o_entorno() {
    let mundo = mundo(Some("WRITE"));
    quitar_identidad(&mundo);

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &SIN_CONFIG_IDENTIDAD,
    );
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("[pending] git-identity:"), "{t}");
    assert!(t.contains("actor: human"), "{t}");
    assert!(t.contains("git config --global user.name"), "{t}");
    assert!(t.contains("git config --global user.email"), "{t}");
    assert!(t.contains("Your Name"), "{t}");
    assert!(t.contains("you@example.com"), "{t}");

    let oj = relay(
        &mundo,
        &["setup", "--check", "--json", mundo.repo.to_str().unwrap()],
        &SIN_CONFIG_IDENTIDAD,
    );
    let fila = fila_identidad(&String::from_utf8_lossy(&oj.stdout));
    assert_eq!(fila["status"], "pending", "{fila}");
    assert_eq!(fila["actor"], "human", "{fila}");
    assert_eq!(
        fila["blocked_by"],
        serde_json::json!([]),
        "git-repo is ready here, so nothing blocks the row: {fila}"
    );

    // Local identity counts.
    for (clave, valor) in [
        ("user.name", "Local Uno"),
        ("user.email", "local-uno@example.invalid"),
    ] {
        let o = git(&mundo, &["config", clave, valor]);
        assert!(o.status.success(), "config {clave}: {}", texto(&o));
    }
    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &SIN_CONFIG_IDENTIDAD,
    );
    let t = texto(&o);
    assert!(t.contains("[ready] git-identity:"), "{t}");

    // Environment identity counts too.
    quitar_identidad(&mundo);
    let mut envs: Vec<(&str, &str)> = SIN_CONFIG_IDENTIDAD.to_vec();
    envs.extend([
        ("GIT_AUTHOR_NAME", "Entorno Uno"),
        ("GIT_AUTHOR_EMAIL", "entorno-uno@example.invalid"),
        ("GIT_COMMITTER_NAME", "Entorno Uno"),
        ("GIT_COMMITTER_EMAIL", "entorno-uno@example.invalid"),
    ]);
    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &envs,
    );
    let t = texto(&o);
    assert!(t.contains("[ready] git-identity:"), "{t}");
    assert!(!t.contains("entorno-uno@example.invalid"), "{t}");

    // Outside a work tree the row is blocked by `git-repo`.
    let proj = mundo.base.join("vacio");
    std::fs::create_dir_all(&proj).expect("mkdir vacio");
    let techo = mundo.base.to_string_lossy().into_owned();
    let mut envs_bloqueo: Vec<(&str, &str)> = SIN_CONFIG_IDENTIDAD.to_vec();
    envs_bloqueo.push(("GIT_CEILING_DIRECTORIES", &techo));
    let oj = relay(
        &mundo,
        &["setup", "--check", "--json", proj.to_str().unwrap()],
        &envs_bloqueo,
    );
    let fila = fila_identidad(&String::from_utf8_lossy(&oj.stdout));
    assert_eq!(fila["status"], "pending", "{fila}");
    assert_eq!(
        fila["blocked_by"],
        serde_json::json!(["git-repo"]),
        "{fila}"
    );
}

/// SETUP-IDENTIDAD-GIT 3: with a configured identity the row is
/// ready, and neither the name nor the email appears in the text
/// form or in `--json`.
#[test]
fn check_identidad_git_no_muestra_nombre_ni_correo_en_texto_o_json() {
    let mundo = mundo(Some("WRITE"));
    let nombre = "Nombre Secreto Identidad";
    let correo = "correo-secreto-identidad@example.invalid";
    for (clave, valor) in [("user.name", nombre), ("user.email", correo)] {
        let o = git(&mundo, &["config", clave, valor]);
        assert!(o.status.success(), "config {clave}: {}", texto(&o));
    }

    let o = relay(
        &mundo,
        &["setup", "--check", mundo.repo.to_str().unwrap()],
        &SIN_CONFIG_IDENTIDAD,
    );
    let t = texto(&o);
    assert!(t.contains("[ready] git-identity:"), "{t}");
    assert!(!t.contains(nombre), "el nombre no se muestra: {t}");
    assert!(!t.contains(correo), "el correo no se muestra: {t}");

    let oj = relay(
        &mundo,
        &["setup", "--check", "--json", mundo.repo.to_str().unwrap()],
        &SIN_CONFIG_IDENTIDAD,
    );
    let tj = String::from_utf8_lossy(&oj.stdout).into_owned();
    let fila = fila_identidad(&tj);
    assert_eq!(fila["status"], "ready", "{fila}");
    assert!(!tj.contains(nombre), "el nombre no va en --json: {tj}");
    assert!(!tj.contains(correo), "el correo no va en --json: {tj}");
}
