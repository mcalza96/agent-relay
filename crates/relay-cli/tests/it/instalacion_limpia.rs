//! INSTALACION-LIMPIA: from an empty machine to a merge, using only commands
//! that exist. The generated README and FLUJO name commands; every one must
//! exist in the binary. The end-to-end walk runs in an empty temp directory
//! and never touches the real home.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::git::run as git;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[cfg(unix)]
const GH: &str = r#"#!/bin/sh
if [ "$1" = "api" ]; then
  n=$(printf '%s' "$2" | sed 's#.*/pulls/##')
  head=$(cat "$GH_DIR/head_$n")
  printf '{"number":%s,"state":"open","draft":false,"merged":false,"title":"T-%s","html_url":"https://github.com/o/app/pull/%s","base":{"ref":"main","repo":{"full_name":"o/app"}},"head":{"ref":"rama-%s","sha":"%s","repo":{"full_name":"o/app"}}}' "$n" "$n" "$n" "$n" "$head"
  exit 0
fi
if [ "$1" = "pr" ] && [ "$2" = "view" ]; then
  printf '{"state":"OPEN","mergeCommit":null}'
  exit 0
fi
echo "unexpected gh call: $*" >&2
exit 1
"#;

fn relay(args: &[&str], cwd: &Path, envs: &[(&str, &str)]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_relay"));
    c.args(args).current_dir(cwd);
    for k in [
        "AGENT_RELAY_SESION",
        "AGENT_RELAY_HARNESS",
        "AGENT_RELAY_BUZON",
    ] {
        c.env_remove(k);
    }
    for (k, v) in envs {
        c.env(k, v);
    }
    c.output().unwrap()
}

fn texto(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn mundo() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    // The platform spelling: Windows canonicalize returns `\\?\…`, which
    // git and the relay binary cannot use.
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
    (tmp, base)
}

/// An app repo with a generated `.agent-relay/` pointing at `gestion`.
fn app_con_arbol(base: &Path, gestion: &Path) -> PathBuf {
    let app = base.join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    git(&app, &["init", "-q", "-b", "main"]);
    std::fs::write(
        app.join(".agent-relay/proyecto.toml"),
        // Slash spelling: a raw `C:\…` is an invalid TOML escape.
        format!(
            "ui = false\ngestion = \"{}\"\n",
            relay_core::fs::ruta_externa(gestion)
        ),
    )
    .unwrap();
    let g = relay(&["generar", app.to_str().unwrap()], base, &[]);
    assert!(g.status.success(), "{}", texto(&g));
    std::fs::write(app.join("a.txt"), "uno\n").unwrap();
    git(&app, &["add", "-A"]);
    git(&app, &["commit", "-qm", "base"]);
    app
}

/// Every `relay …` snippet between backticks in the generated README and
/// FLUJO: the leading run of plain words is the command path.
fn comandos_nombrados(app: &Path) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for f in ["README.md", "FLUJO.md"] {
        let t = std::fs::read_to_string(app.join(".agent-relay").join(f)).unwrap();
        for (i, trozo) in t.split('`').enumerate() {
            if i % 2 == 0 {
                continue;
            }
            let mut it = trozo.split_whitespace();
            if it.next() != Some("relay") {
                continue;
            }
            let mut ruta = Vec::new();
            for w in it {
                let plano = !w.is_empty()
                    && w.chars().next().unwrap().is_ascii_lowercase()
                    && w.chars()
                        .all(|c| c.is_ascii_lowercase() || c == '_' || c == '-');
                if !plano {
                    break;
                }
                ruta.push(w.to_string());
                if ruta.len() == 2 {
                    break;
                }
            }
            if !ruta.is_empty() && !out.contains(&ruta) {
                out.push(ruta);
            }
        }
    }
    out
}

#[test]
fn every_command_named_in_the_generated_readme_and_flujo_exists() {
    let (_t, base) = mundo();
    let app = app_con_arbol(&base, &base.join("gestion"));
    let cmds = comandos_nombrados(&app);
    assert!(cmds.len() >= 5, "too few commands found: {cmds:?}");
    let mut faltan = Vec::new();
    for ruta in &cmds {
        let mut args: Vec<&str> = ruta.iter().map(String::as_str).collect();
        args.push("--help");
        let o = relay(&args, &base, &[]);
        if texto(&o).contains("unrecognized subcommand") {
            faltan.push(ruta.join(" "));
        }
        // A second word of a two-word command must be a live action too.
        if ruta.len() == 2 {
            let o = relay(&args, &base, &[]);
            let t = texto(&o);
            if t.contains("live actions") {
                faltan.push(ruta.join(" "));
            }
        }
    }
    assert!(
        faltan.is_empty(),
        "named but absent: {faltan:?} (of {cmds:?})"
    );
    for esperado in [
        vec!["init"],
        vec!["registrar"],
        vec!["trinquete"],
        vec!["dev_worktree", "mergear"],
    ] {
        assert!(
            cmds.contains(&esperado.iter().map(|s| s.to_string()).collect()),
            "{cmds:?}"
        );
    }
}

#[test]
fn generated_docs_use_the_path_and_never_an_absolute_binary() {
    let (_t, base) = mundo();
    let app = app_con_arbol(&base, &base.join("gestion"));
    for f in ["README.md", "FLUJO.md"] {
        let t = std::fs::read_to_string(app.join(".agent-relay").join(f)).unwrap();
        assert!(!t.contains("/bin/relay"), "{f} names an absolute binary");
        assert!(!t.contains("wake --pm"), "{f} still names the old path");
    }
    let readme = std::fs::read_to_string(app.join(".agent-relay/README.md")).unwrap();
    assert!(readme.contains("`relay trinquete`"), "{readme}");
}

#[test]
fn inbox_usage_no_longer_says_routed_to_python() {
    let (_t, base) = mundo();
    let o = relay(&["inbox", "--help"], &base, &[]);
    assert!(!texto(&o).contains("routed to Python"), "{}", texto(&o));
}

#[test]
fn init_is_idempotent_and_builds_the_event_store_and_mailboxes() {
    let (_t, base) = mundo();
    let gestion = base.join("gestion");
    let o = relay(&["init", gestion.to_str().unwrap()], &base, &[]);
    assert!(o.status.success(), "{}", texto(&o));
    assert!(gestion.join("inbox/.relay/eventos.db").is_file());
    assert!(gestion.join("inbox/PO/.relay").is_dir());
    let antes = std::fs::metadata(gestion.join("inbox/.relay/eventos.db"))
        .unwrap()
        .modified()
        .unwrap();
    let o2 = relay(&["init", gestion.to_str().unwrap()], &base, &[]);
    assert!(o2.status.success(), "{}", texto(&o2));
    assert!(texto(&o2).contains("already initialised"), "{}", texto(&o2));
    let despues = std::fs::metadata(gestion.join("inbox/.relay/eventos.db"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(antes, despues);
}

#[test]
fn init_avisa_gate_sin_gate_entrega_y_el_codigo_no_cambia() {
    let (_t, base) = mundo();
    let gestion_con = |nombre: &str, toml: &str| -> PathBuf {
        let gestion = base.join(nombre);
        std::fs::create_dir_all(gestion.join(".agent-relay")).unwrap();
        std::fs::write(gestion.join(".agent-relay/proyecto.toml"), toml).unwrap();
        gestion
    };
    let sin_entrega = gestion_con("gestion-sin-entrega", "gate = \"true\"\n");
    let o = relay(&["init", sin_entrega.to_str().unwrap()], &base, &[]);
    assert!(o.status.success(), "{}", texto(&o));
    let t = texto(&o);
    assert!(t.contains("falta gate_entrega"), "{t}");
    assert!(t.contains("la entrega no prueba nada"), "{t}");
    assert!(t.contains("templates/gate/"), "{t}");
    // La rama ya inicializada también avisa, sin tocar nada.
    let o2 = relay(&["init", sin_entrega.to_str().unwrap()], &base, &[]);
    assert!(o2.status.success(), "{}", texto(&o2));
    assert!(texto(&o2).contains("falta gate_entrega"), "{}", texto(&o2));
    let con_ambos = gestion_con(
        "gestion-con-ambos",
        "gate = \"true\"\ngate_entrega = \"true\"\n",
    );
    let o = relay(&["init", con_ambos.to_str().unwrap()], &base, &[]);
    assert!(o.status.success(), "{}", texto(&o));
    assert!(!texto(&o).contains("falta gate_entrega"), "{}", texto(&o));
    let sin_gate = gestion_con("gestion-sin-gate", "gate_entrega = \"true\"\n");
    let o = relay(&["init", sin_gate.to_str().unwrap()], &base, &[]);
    assert!(o.status.success(), "{}", texto(&o));
    assert!(!texto(&o).contains("falta gate_entrega"), "{}", texto(&o));
}

/// A folder with a space and an apostrophe: every command `init` suggests
/// can be pasted as it is.
#[test]
fn init_quotes_the_paths_of_the_commands_it_suggests() {
    let (_t, base) = mundo();
    let repo = base.join("Ana's projects").join("app");
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    let gestion = base.join("Ana's projects").join("app-gestion");
    let quoted = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "'\\''"));
    let init = |gestion: &Path, extra: &[&str]| {
        let mut args = vec!["init", gestion.to_str().unwrap()];
        args.extend_from_slice(extra);
        texto(&relay(&args, &base, &[]))
    };

    let lonely = base.join("Ana's projects").join("lonely");
    let t = init(&lonely, &[]);
    let expected = format!("`relay init {} --repo <repo>`", quoted(&lonely));
    assert!(t.contains(&expected), "no repo: {t}");

    let repo_arg = ["--repo", repo.to_str().unwrap()];
    let t = init(&gestion, &repo_arg);
    let expected = format!(
        "cd {} && AGENT_RELAY_GESTION={} relay registrar --rol po",
        quoted(&repo),
        quoted(&gestion)
    );
    assert!(t.contains(&expected), "registered: {t}");

    let t = init(&base.join("another-gestion"), &repo_arg);
    let expected = format!("`relay init {} --repo {}`", quoted(&gestion), quoted(&repo));
    assert!(t.contains(&expected), "repo already taken: {t}");
}

#[test]
fn init_con_repo_registra_el_par_en_casa_temporal_y_nombra_el_paso_siguiente() {
    let (_t, base) = mundo();
    let repo = base.join("aplicacion");
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    let gestion = base.join("aplicacion-gestion");
    let args = [
        "init",
        gestion.to_str().unwrap(),
        "--repo",
        repo.to_str().unwrap(),
    ];
    let o = relay(&args, &base, &[]);
    assert!(o.status.success(), "{}", texto(&o));
    let t = texto(&o);
    let registro_ruta = base.join(".agent-relay").join("proyectos.toml");
    assert!(
        t.contains(&registro_ruta.display().to_string()),
        "nombra la ruta del registro tocada: {t}"
    );
    assert!(
        t.contains("el motor lo toma en el próximo tick (~10 min), sin reinicio"),
        "nombra el tick sin reinicio: {t}"
    );
    assert!(
        t.contains(&format!(
            "cd {} && AGENT_RELAY_GESTION={} relay registrar --rol po",
            relay_core::citar(&repo.display().to_string()),
            relay_core::citar(&gestion.display().to_string())
        )),
        "nombra el comando exacto de registro del PO: {t}"
    );
    let reg = relay_config::leer_registro(&registro_ruta).expect("registry parses");
    assert_eq!(reg.proyecto.len(), 1, "{reg:?}");
    assert_eq!(reg.proyecto[0].repo, repo.to_string_lossy());
    assert_eq!(reg.proyecto[0].gestion, gestion.to_string_lossy());
    // El filtro `is_dir` del motor ve el par sin reinicio del bucle.
    assert!(repo.is_dir() && gestion.is_dir(), "el par existe en disco");
    // Repetir `init` no duplica la entrada.
    let o2 = relay(&args, &base, &[]);
    assert!(o2.status.success(), "{}", texto(&o2));
    let reg2 = relay_config::leer_registro(&registro_ruta).expect("registry parses");
    assert_eq!(reg2.proyecto.len(), 1, "repetir init no duplica: {reg2:?}");
}

#[test]
fn init_sin_repo_infiere_el_checkout_hermano_con_agent_relay() {
    let (_t, base) = mundo();
    let repo = base.join("inferida");
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    let gestion = base.join("inferida-gestion");
    let o = relay(&["init", gestion.to_str().unwrap()], &base, &[]);
    assert!(o.status.success(), "{}", texto(&o));
    let registro_ruta = base.join(".agent-relay").join("proyectos.toml");
    let reg = relay_config::leer_registro(&registro_ruta).expect("registry parses");
    assert_eq!(reg.proyecto.len(), 1, "{reg:?}");
    assert_eq!(reg.proyecto[0].repo, repo.to_string_lossy());
    assert_eq!(reg.proyecto[0].gestion, gestion.to_string_lossy());
}

#[test]
fn init_avisa_basename_duplicado_con_otro_path_y_registra_ademas_el_par_local() {
    let (_t, base) = mundo();
    let repo = base.join("aplicacion");
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    let gestion = base.join("aplicacion-gestion");
    let registro_ruta = base.join(".agent-relay").join("proyectos.toml");
    std::fs::create_dir_all(registro_ruta.parent().unwrap()).unwrap();
    let viejo_repo = Path::new("/ruta-que-no-es/aplicacion");
    let viejo_gestion = Path::new("/ruta-que-no-es/aplicacion-gestion");
    std::fs::write(
        &registro_ruta,
        format!(
            "[[proyecto]]\nrepo = {}\ngestion = {}\n",
            relay_core::testkit::repo::quoted_path(viejo_repo),
            relay_core::testkit::repo::quoted_path(viejo_gestion)
        ),
    )
    .unwrap();
    let o = relay(
        &[
            "init",
            gestion.to_str().unwrap(),
            "--repo",
            repo.to_str().unwrap(),
        ],
        &base,
        &[],
    );
    assert!(o.status.success(), "{}", texto(&o));
    let t = texto(&o);
    assert!(
        t.contains("/ruta-que-no-es/aplicacion"),
        "el aviso nombra la entrada ajena: {t}"
    );
    assert!(
        t.contains("/ruta-que-no-es/aplicacion-gestion"),
        "el aviso nombra la entrada ajena: {t}"
    );
    let reg = relay_config::leer_registro(&registro_ruta).expect("registry parses");
    // Append-only: la entrada ajena queda intacta y el par local se
    // registra además, con aviso (nunca una segunda entrada muda).
    assert_eq!(reg.proyecto.len(), 2, "{reg:?}");
    assert_eq!(reg.proyecto[0].repo, viejo_repo.to_string_lossy());
    assert_eq!(reg.proyecto[0].gestion, viejo_gestion.to_string_lossy());
    assert_eq!(reg.proyecto[1].repo, repo.to_string_lossy());
    assert_eq!(reg.proyecto[1].gestion, gestion.to_string_lossy());
}

#[test]
fn init_con_repo_ya_registrado_con_otra_gestion_no_promete_el_par_local() {
    let (_t, base) = mundo();
    let repo = base.join("aplicacion");
    std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    let gestion = base.join("aplicacion-gestion");
    let registro_ruta = base.join(".agent-relay").join("proyectos.toml");
    std::fs::create_dir_all(registro_ruta.parent().unwrap()).unwrap();
    // Same repo (identical path), a different gestion already registered:
    // `registrar_proyecto` refuses the new pair, so the aviso must not
    // promise it nor suggest re-running this same command.
    let vieja_gestion = Path::new("/ruta-que-no-es/aplicacion-gestion");
    std::fs::write(
        &registro_ruta,
        format!(
            "[[proyecto]]\nrepo = {}\ngestion = {}\n",
            relay_core::testkit::repo::quoted_path(&repo),
            relay_core::testkit::repo::quoted_path(vieja_gestion)
        ),
    )
    .unwrap();
    let args = [
        "init",
        gestion.to_str().unwrap(),
        "--repo",
        repo.to_str().unwrap(),
    ];
    let o = relay(&args, &base, &[]);
    assert_eq!(o.status.code(), Some(1), "{}", texto(&o));
    let t = texto(&o);
    assert!(
        t.contains("/ruta-que-no-es/aplicacion-gestion"),
        "nombra la gestion ya registrada para ese repo: {t}"
    );
    assert!(
        t.contains("un repo tiene una sola gestión"),
        "dice que un repo tiene una sola gestion: {t}"
    );
    assert!(
        t.contains("quita esa entrada a mano"),
        "ofrece quitar esa entrada a mano: {t}"
    );
    assert!(
        !t.contains("se registra además"),
        "no promete registrar el par local: {t}"
    );
    assert!(
        !t.contains(&format!(
            "relay init {} --repo {}",
            relay_core::citar(&gestion.display().to_string()),
            relay_core::citar(&repo.display().to_string())
        )),
        "no sugiere repetir este mismo comando: {t}"
    );
    // Nothing was appended: the pre-existing entry is the only one.
    let reg = relay_config::leer_registro(&registro_ruta).expect("registry parses");
    assert_eq!(reg.proyecto.len(), 1, "{reg:?}");
    // Paths, not text: Windows writes the same path with either slash.
    assert_eq!(Path::new(&reg.proyecto[0].repo), repo);
    assert_eq!(Path::new(&reg.proyecto[0].gestion), vieja_gestion);
}

#[test]
fn init_repo_con_forma_de_flag_es_uso_y_no_crea_la_gestion() {
    let (_t, base) = mundo();
    // `--repo` followed by another flag, and the `=` spelling with a
    // flag-shaped value: both are uso (exit 2), and neither may swallow
    // the flag as the repo path nor create the gestion.
    for (nombre, extra) in [
        ("gestion-flag-espacio", vec!["--repo", "--otra-cosa"]),
        ("gestion-flag-igual", vec!["--repo=--otra-cosa"]),
        ("gestion-flag-vacia", vec!["--repo="]),
    ] {
        let gestion = base.join(nombre);
        let mut args: Vec<&str> = vec!["init", gestion.to_str().unwrap()];
        args.extend(extra.iter().copied());
        let o = relay(&args, &base, &[]);
        assert_eq!(o.status.code(), Some(2), "{extra:?}: {}", texto(&o));
        let t = texto(&o);
        assert!(
            t.contains("uso: relay init <gestion> [--repo DIR]"),
            "{extra:?} muestra el uso: {t}"
        );
        assert!(!gestion.exists(), "{extra:?} no crea la gestion: {t}");
    }
}

#[test]
fn init_sin_repo_resoluble_avisa_no_registra_ni_inventa_rutas() {
    let (_t, base) = mundo();
    let gestion = base.join("suelta");
    let o = relay(&["init", gestion.to_str().unwrap()], &base, &[]);
    // Decisión: exit 0, la gestión quedó creada; lo que falta es el
    // registro, y el aviso nombra el arreglo (`--repo`).
    assert!(o.status.success(), "{}", texto(&o));
    let t = texto(&o);
    assert!(t.contains("sin repo resoluble"), "{t}");
    assert!(t.contains("--repo <repo>"), "{t}");
    assert!(gestion.join("inbox/.relay/eventos.db").is_file());
    let registro_ruta = base.join(".agent-relay").join("proyectos.toml");
    assert!(
        !registro_ruta.is_file(),
        "sin repo no se crea registro ni ruta inventada"
    );
}

#[test]
fn registrar_enrolls_the_calling_session_with_its_harness() {
    let (_t, base) = mundo();
    let gestion = base.join("gestion");
    let app = app_con_arbol(&base, &gestion);
    let sin_init = relay(&["registrar", "--rol", "po"], &app, &[]);
    assert!(!sin_init.status.success(), "{}", texto(&sin_init));
    assert!(
        texto(&sin_init).contains("relay init"),
        "{}",
        texto(&sin_init)
    );
    assert!(relay(&["init", gestion.to_str().unwrap()], &base, &[])
        .status
        .success());
    let o = relay(
        &[
            "registrar",
            "--rol",
            "po",
            "--harness",
            "miharness",
            "--sesion",
            "s-1",
        ],
        &app,
        &[],
    );
    assert!(o.status.success(), "{}", texto(&o));
    assert!(
        texto(&o).contains("registered s-1 as po (miharness)"),
        "{}",
        texto(&o)
    );
}

#[test]
fn verificar_fails_with_the_update_hint_when_the_skill_is_older_than_skill_min() {
    let (_t, base) = mundo();
    let app = app_con_arbol(&base, &base.join("gestion"));
    let o = relay(
        &["verificar", app.to_str().unwrap()],
        &app,
        &[
            ("RELAY_SKILL_VERSION", "0.0.1"),
            ("RELAY_SKILL_MIN", "9.0.0"),
        ],
    );
    assert!(!o.status.success(), "{}", texto(&o));
    let t = texto(&o);
    assert!(
        t.contains("older than skill_min") && t.contains("relay update"),
        "{t}"
    );
    // ONBOARDING-AGENTE point 4: an old skill is not a session cause, so
    // the rejection remits to `relay setup --check`.
    assert!(t.contains("relay setup --check"), "{t}");
}

// The fake `gh` is a `#!/bin/sh` script run through chmod; the merge path it
// drives is the same one the unix suite covers.
#[cfg(unix)]
#[test]
fn from_an_empty_directory_to_a_merge_reaching_the_gate() {
    let (_t, base) = mundo();
    let gestion = base.join("gestion");
    let app = app_con_arbol(&base, &gestion);
    assert!(relay(&["init", gestion.to_str().unwrap()], &base, &[])
        .status
        .success());
    let r = relay(
        &[
            "registrar",
            "--rol",
            "po",
            "--harness",
            "h",
            "--sesion",
            "s-po",
        ],
        &app,
        &[],
    );
    assert!(r.status.success(), "{}", texto(&r));

    // A simulated PR: base on origin/main, one commit ahead.
    let main = git(&app, &["rev-parse", "HEAD"]);
    git(&app, &["update-ref", "refs/remotes/origin/main", &main]);
    git(
        &app,
        &["remote", "add", "origin", "https://github.com/o/app.git"],
    );
    std::fs::write(app.join("a.txt"), "dos\n").unwrap();
    git(&app, &["commit", "-qam", "pr"]);
    let head = git(&app, &["rev-parse", "HEAD"]);

    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    let id = "T-1";
    let dir = relay_core::fs::worktrees_root(&app).join(id);
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": id, "ticket": "T", "pm": "PM-x", "project": app,
                   "directory": dir, "branch": format!("dev/{id}"), "base": "main"})
        ),
    )
    .unwrap();
    let datos = json!({"id": id, "pr": 7, "status": "delivered", "pr_head": head,
               "project": app, "commit": "c1", "pm": "PM-x", "preview": ""})
    .to_string();
    std::fs::write(root.join(format!(".lanzar/{id}.delivery")), &datos).unwrap();
    // The event store `init` built is the source of truth once it exists:
    // the receipt and its events (the PR head is read from them only,
    // RONDA-POR-HEAD).
    let mut base_db = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    relay_log::importar_recibo(
        &mut base_db,
        &root,
        &relay_core::ids::PedidoId::nuevo(id).unwrap(),
        &serde_json::from_str(&datos).unwrap(),
        "2026-12-16T00:00:00Z",
        "test",
        "test/recibo/T-1",
    )
    .unwrap();

    let ghbin = base.join("ghbin");
    std::fs::create_dir_all(&ghbin).unwrap();
    std::fs::write(ghbin.join("gh"), GH).unwrap();
    std::fs::write(ghbin.join("head_7"), &head).unwrap();
    Command::new("chmod")
        .arg("+x")
        .arg(ghbin.join("gh"))
        .output()
        .unwrap();
    let path = format!("{}:{}", ghbin.display(), std::env::var("PATH").unwrap());
    let mergear = || {
        relay(
            &[
                "dev_worktree",
                "mergear",
                root.to_str().unwrap(),
                "--pr",
                "7",
                "--completo",
            ],
            &app,
            &[("PATH", &path), ("GH_DIR", ghbin.to_str().unwrap())],
        )
    };
    let fila = |o: &Output| -> Value {
        serde_json::from_slice(&o.stdout).unwrap_or_else(|_| json!({"salida": texto(o)}))
    };
    // The gate queue is the real effect of a queued merge, not the summary.
    let cola = gestion.join(".sesiones").join("gate-cola.jsonl");
    let en_cola = || -> usize {
        std::fs::read_to_string(&cola)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count()
    };

    // REVISION-UNICA-PO: without the PO's signature the merge stops and names
    // it: it is an error, it asks for no gate and it queues nothing.
    let o = mergear();
    assert_eq!(o.status.code(), Some(2), "{}", texto(&o));
    let v = fila(&o);
    assert!(v["gate_pedido"].is_null(), "{v}");
    assert_ne!(v["estado"], "merge-encolado", "{v}");
    let salida = v["salida"].as_str().unwrap_or_default();
    assert!(salida.contains("faltan aprobaciones"), "{v}");
    assert!(salida.contains("PR #7"), "{v}");
    assert!(salida.contains("dev_worktree aprobar"), "{v}");
    assert_eq!(en_cola(), 0, "sin firma no se encola nada");

    // The PO signs through the same command the product uses; no PM `ok`.
    let r = relay(
        &[
            "dev_worktree",
            "aprobar",
            root.to_str().unwrap(),
            "--pr",
            "7",
            "--sha",
            &head,
        ],
        &app,
        &[("AGENT_RELAY_BUZON", "PO")],
    );
    assert!(r.status.success(), "{}", texto(&r));

    let o = mergear();
    assert!(o.status.success(), "{}", texto(&o));
    let v = fila(&o);
    assert_eq!(v["estado"], "merge-encolado", "{v}");
    assert!(
        v["gate_pedido"].as_str().is_some_and(|g| !g.is_empty()),
        "{v}"
    );
    assert_eq!(en_cola(), 1, "la firma del PO encola el merge");
}

/// Slice of `texto` from `desde` (included) to `hasta` (excluded).
fn seccion_entre<'a>(texto: &'a str, desde: &str, hasta: &str) -> &'a str {
    let inicio = texto.find(desde).expect(desde);
    let resto = &texto[inicio..];
    let fin = resto.find(hasta).expect(hasta);
    &resto[..fin]
}

fn readme_de_la_raiz() -> String {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(raiz.join("README.md")).expect("root README.md")
}

/// The leading `relay …` command path of a snippet, if it starts one: the
/// leading run of plain words, at most two (same shape as the generated-docs
/// scan above).
fn ruta_relay(trozo: &str) -> Option<Vec<String>> {
    let mut it = trozo.split_whitespace();
    if it.next() != Some("relay") {
        return None;
    }
    let mut ruta = Vec::new();
    for w in it {
        let plano = !w.is_empty()
            && w.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && w.chars()
                .all(|c| c.is_ascii_lowercase() || c == '_' || c == '-');
        if !plano {
            break;
        }
        ruta.push(w.to_string());
        if ruta.len() == 2 {
            break;
        }
    }
    (!ruta.is_empty()).then_some(ruta)
}

/// Every `relay …` command named in `texto` (fenced lines and inline backtick
/// spans), in order, duplicates kept.
fn comandos_relay_en_orden(texto: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for linea in texto.lines() {
        let limpia = linea.trim();
        if limpia.starts_with("```") {
            continue;
        }
        if let Some(ruta) = ruta_relay(limpia) {
            out.push(ruta);
            continue;
        }
        for (i, trozo) in linea.split('`').enumerate() {
            if i % 2 == 1 {
                if let Some(ruta) = ruta_relay(trozo) {
                    out.push(ruta);
                }
            }
        }
    }
    out
}

fn posicion(cmds: &[Vec<String>], buscado: &[&str]) -> usize {
    cmds.iter()
        .position(|r| r.iter().map(String::as_str).collect::<Vec<_>>() == buscado)
        .unwrap_or_else(|| panic!("{buscado:?} not named, in {cmds:?}"))
}

/// Every distinct command in `cmds` must exist in the binary: `--help` on an
/// absent subcommand answers `unrecognized subcommand`, and a two-word path
/// whose second word is not a live action of the first answers `live actions`.
fn assert_named_commands_exist(cmds: &[Vec<String>], base: &Path) {
    let mut unicos: Vec<&Vec<String>> = Vec::new();
    for ruta in cmds {
        if !unicos.contains(&ruta) {
            unicos.push(ruta);
        }
    }
    let mut faltan = Vec::new();
    for ruta in &unicos {
        let mut args: Vec<&str> = ruta.iter().map(String::as_str).collect();
        args.push("--help");
        let o = relay(&args, base, &[]);
        let t = texto(&o);
        if t.contains("unrecognized subcommand") {
            faltan.push(ruta.join(" "));
        }
        if ruta.len() == 2 && t.contains("live actions") {
            faltan.push(ruta.join(" "));
        }
    }
    assert!(faltan.is_empty(), "named but absent: {faltan:?}");
}

/// ONBOARDING-README point 1: the root README Quick start walks, in order,
/// from install to an integrated first ticket, and every `relay` command it
/// names exists. The walk to a merge itself is the INSTALACION-LIMPIA
/// end-to-end above, reused here rather than rewritten.
///
/// ONBOARDING-AGENTE points 1, 2 and 5: the pasteable agent route at the
/// top of the Quick start runs `relay setup --yes` → `--check` (fix the
/// first pending row, repeat) → `--probar` and ends when the example
/// ticket is on `main`, with its limits stated; and the requirements
/// list is one sentence deferring to the command, not a repeated list.
#[test]
fn quick_start_in_the_readme_names_real_commands_in_order() {
    let readme = readme_de_la_raiz();
    let qs = seccion_entre(&readme, "## Quick start", "## Updating");
    assert!(
        !qs.contains("git clone https://github.com/mcalza96/agent-relay"),
        "quick start must not start from a clone that brings no bin/relay"
    );
    // Round 2: the pasteable block stands alone — both full install
    // commands, the guide's own address, and no pointer to places outside
    // the block (`step 2`, `below`) that a copied text cannot resolve.
    let bloque = seccion_entre(qs, "```text\n", "\n```");
    for esperado in [
        "curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh",
        "irm https://github.com/mcalza96/agent-relay/releases/latest/download/install.ps1 | iex",
        "https://github.com/mcalza96/agent-relay#quick-start",
        "EXAMPLE-1",
        // SETUP-DEMO point 5: the agent block launches the demonstration
        // with the guided command (after asking the person), not by hand.
        "relay setup --demo",
        "relay setup --demo --yes",
    ] {
        assert!(bloque.contains(esperado), "agent block missing: {esperado}");
    }
    assert!(
        !bloque.contains("step 2") && !bloque.contains("below"),
        "agent block points outside itself:\n{bloque}"
    );
    for esperado in [
        "curl -fsSL https://github.com/mcalza96/agent-relay/releases/latest/download/install.sh | sh",
        "relay setup",
        "relay registrar --rol po",
        "relay inbox lanzar",
        "relay panel",
        "relay estado",
        "`closed`",
        // Point 1: the agent route, in order, ending on `main`.
        "relay setup --yes",
        "relay setup --check",
        "relay setup --probar",
        // SETUP-DEMO point 5: the Quick start launches the example with
        // the guided demo instead of the hand-made prompt and launch.
        "relay setup --demo",
        "pull request link",
        "with its commit on `main`",
        // Point 2: the limits.
        "Do not start sessions for the person",
        "install programs without their",
        "actor is `human`, stop and ask for exactly",
        "never set a gate to `true`",
    ] {
        assert!(qs.contains(esperado), "quick start step missing: {esperado}");
    }
    let posicion_de = |buscado: &str| {
        qs.find(buscado)
            .unwrap_or_else(|| panic!("{buscado} not named in the quick start"))
    };
    let (p_yes, p_check, p_probar, p_demo) = (
        posicion_de("relay setup --yes"),
        posicion_de("relay setup --check"),
        posicion_de("relay setup --probar"),
        posicion_de("relay setup --demo"),
    );
    assert!(
        p_yes < p_check && p_check < p_probar && p_probar < p_demo,
        "agent route out of order: --yes at {p_yes}, --check at {p_check}, --probar at {p_probar}, --demo at {p_demo}"
    );
    // SETUP-DEMO point 5: the hand-made launch line is gone from the
    // Quick start steps (the guided demo replaced those steps).
    let paso3 = seccion_entre(qs, "### 3. Set up", "### 4. Watch");
    assert!(
        !paso3.contains("relay inbox lanzar <project>-gestion/inbox"),
        "manual inbox lanzar back in the Quick start steps:\n{paso3}"
    );
    // Point 5: requirements are one sentence deferring to the command —
    // no bullet list repeating what `relay setup --check` already names.
    let requisitos = seccion_entre(qs, "### 1. Requirements", "### 2. Install");
    assert!(
        !requisitos.lines().any(|l| l.trim_start().starts_with("- ")),
        "requirements still a bullet list:\n{requisitos}"
    );
    assert!(
        requisitos.contains("names every requirement"),
        "requirements do not defer to the command:\n{requisitos}"
    );
    // Round 2: `--check` runs after installing, so the installer's own
    // prerequisites are named here, before installation.
    for esperado in [
        "`curl`",
        "`tar`",
        "`sha256sum` or `shasum`",
        "Git for Windows",
    ] {
        assert!(
            requisitos.contains(esperado),
            "installer prerequisite missing: {esperado}"
        );
    }
    let cmds = comandos_relay_en_orden(qs);
    let p_setup = posicion(&cmds, &["setup"]);
    let p_registrar = posicion(&cmds, &["registrar"]);
    let p_lanzar = posicion(&cmds, &["inbox", "lanzar"]);
    let p_panel = posicion(&cmds, &["panel"]);
    let p_estado = posicion(&cmds, &["estado"]);
    assert!(
        p_setup < p_registrar && p_registrar < p_lanzar && p_lanzar < p_panel && p_panel < p_estado,
        "quick start commands out of order: {cmds:?}"
    );
    let (_t, base) = mundo();
    assert_named_commands_exist(&cmds, &base);
    #[cfg(unix)]
    from_an_empty_directory_to_a_merge_reaching_the_gate();
}

/// ONBOARDING-README point 2: `Updating` names `relay update` with `--check`
/// and `--rollback`, and every command those sections name exists in the
/// binary.
///
/// ONBOARDING-AGENTE point 4: `If something fails` starts at
/// `relay setup --check` (which owns the session gate as one of its rows).
#[test]
fn readme_updating_and_troubleshooting_start_with_real_commands() {
    let readme = readme_de_la_raiz();
    let updating = seccion_entre(&readme, "## Updating", "## If something fails");
    for esperado in [
        "relay update",
        "relay update --check",
        "relay update --rollback",
    ] {
        assert!(updating.contains(esperado), "updating missing: {esperado}");
    }
    let fallas = seccion_entre(&readme, "## If something fails", "## Current results");
    assert!(
        fallas.contains("relay setup --check"),
        "if-something-fails does not start at relay setup --check"
    );
    let cmds = comandos_relay_en_orden(fallas);
    assert!(
        matches!(cmds.first(), Some(r) if r.len() == 1 && r[0] == "setup"),
        "if-something-fails must start at relay setup --check: {cmds:?}"
    );
    let (_t, base) = mundo();
    assert_named_commands_exist(&cmds, &base);
    assert_named_commands_exist(&comandos_relay_en_orden(updating), &base);
}

/// README-AJUSTES-RELAY: the moved detail lives in
/// `references/readme-detail.md`, the proof is one idea
/// about gate runs (not changes), the diagram has a Gate -> Rework return
/// in both colour versions, `LICENSE` is the unmodified official text
/// with the copyright/SPDX lines carried by the README, and the
/// Contributing section links working files (no dead `gastown.dev`).
#[test]
fn readme_ajustes_trim_proof_diagram_license_and_links() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let readme = readme_de_la_raiz();
    assert!(
        readme.contains("About 1 in 5 gate runs stops a change before it reaches `main`"),
        "proof is not the single gate-runs idea"
    );
    assert!(
        !readme.contains("retained in the event log for 2026-12-12"),
        "proof still joins the two cohorts"
    );
    assert!(
        !readme.contains("1 in 5 changes"),
        "gate runs are not distinct changes"
    );
    assert!(
        readme.contains("## Contributing")
            && readme.contains("[`CONTRIBUTING.md`](CONTRIBUTING.md)")
            && readme.contains("[`SECURITY.md`](SECURITY.md)"),
        "Contributing section does not link both files"
    );
    let security = raiz.join("SECURITY.md");
    assert!(security.is_file(), "SECURITY.md missing at the root");
    let security_txt = std::fs::read_to_string(&security).unwrap_or_default();
    assert!(
        security_txt.contains("Report a vulnerability"),
        "SECURITY.md does not say how to report"
    );
    assert!(
        readme.contains("Copyright (C) 2026 Marcelo Calzadilla")
            && readme.contains("SPDX-License-Identifier: AGPL-3.0-only"),
        "README does not carry the copyright/SPDX lines moved out of LICENSE"
    );
    let license = std::fs::read_to_string(raiz.join("LICENSE")).unwrap_or_default();
    assert!(
        license
            .trim_start()
            .starts_with("GNU AFFERO GENERAL PUBLIC LICENSE"),
        "LICENSE does not start with the unmodified official text"
    );
    for tema in ["light", "dark"] {
        let svg = std::fs::read_to_string(
            raiz.join(format!("docs/architecture/delivery-workflow-{tema}.svg")),
        )
        .unwrap_or_default();
        assert!(
            svg.contains(r#"data-edge-from="gate" data-edge-to="rework""#)
                && svg.contains(r#"data-edge-id="gate-rework""#),
            "delivery-workflow-{tema}.svg has no Gate -> Rework arrow"
        );
    }
    let flujo = std::fs::read_to_string(raiz.join("docs/architecture/delivery-workflow.json"))
        .unwrap_or_default();
    assert!(
        flujo.contains(r#""id": "gate-rework", "from": "gate", "to": "rework""#),
        "diagram source has no gate-rework edge"
    );
    assert!(
        readme.contains("red gate run") && readme.contains("supervisor-decided blocking lens"),
        "diagram alt text does not name both rework returns"
    );
    assert!(
        !readme.contains("gastown.dev")
            && readme.contains("https://github.com/gastownhall/gastown"),
        "dead gastown.dev link not replaced by the Gas Town repository"
    );
    let detalle = raiz.join("references/readme-detail.md");
    assert!(detalle.is_file(), "references/readme-detail.md missing");
    let detalle_txt = std::fs::read_to_string(&detalle).unwrap_or_default();
    for esperado in [
        "How to read two numbers that earlier versions left unexplained",
        "rollback refuses",
        "syspolicyd",
    ] {
        assert!(
            detalle_txt.contains(esperado),
            "moved detail missing in references/readme-detail.md: {esperado}"
        );
    }
    assert!(
        readme.contains("[`references/readme-detail.md`](references/readme-detail.md#updating)"),
        "README does not link the moved Updating detail"
    );
}
