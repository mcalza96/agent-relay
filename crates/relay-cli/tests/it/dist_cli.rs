//! `relay dist` wiring: `build` packages only around a compiled binary and
//! refuses a dirty tree, and a rollback without a previous package fails
//! without touching the network.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

fn relay(args: &[&str], env_extra: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args);
    for (k, v) in env_extra {
        cmd.env(k, v);
    }
    cmd.env_remove("AGENT_RELAY_BUZON");
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn repo_fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path().join("repo");
    relay_core::testkit::repo::git::init(&repo, "Cargo.toml", "[workspace]\n").expect("repo");
    tmp
}

#[test]
fn build_without_a_binary_writes_nothing() {
    let tmp = repo_fixture();
    let repo = tmp.path().join("repo");
    let arg = repo.to_string_lossy().to_string();
    for extra in [None, Some("--seco")] {
        let mut args = vec!["dist", "build", "--repo", &arg];
        args.extend(extra);
        let (code, out, err) = relay(&args, &[]);
        assert_ne!(code, 0, "{out}");
        assert!(err.contains("missing --binario"), "{err}");
    }
    assert!(!repo.join("dist").exists());
}

#[test]
fn sucio_se_niega() {
    let tmp = repo_fixture();
    let repo = tmp.path().join("repo");
    std::fs::write(repo.join("Cargo.toml"), "sucio\n").expect("ensucia");
    let arg = repo.to_string_lossy().to_string();
    let (code, _, err) = relay(
        &[
            "dist",
            "build",
            "--repo",
            &arg,
            "--binario",
            "relay",
            "--plataforma",
            "linux-x86_64",
        ],
        &[],
    );
    assert_ne!(code, 0);
    assert!(err.contains("sucio"), "{err}");
}

#[test]
fn rollback_sin_anterior_falla() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("agent-relay");
    std::fs::create_dir_all(destino.join("bin")).expect("bin");
    std::fs::write(destino.join("bin/relay"), b"solo").expect("binario");
    let arg = destino.to_string_lossy().to_string();
    let (code, _, err) = relay(&["dist", "update", "--destino", &arg, "--rollback"], &[]);
    assert_ne!(code, 0);
    assert!(err.contains("previous"), "{err}");
    assert_eq!(
        std::fs::read(destino.join("bin/relay")).expect("lee"),
        b"solo"
    );
}

#[test]
fn sin_checkout_se_niega() {
    let arg = "/tmp/no-existe-relay-dist-ni-aqui".to_string();
    let (code, _, err) = relay(
        &["dist", "build", "--binario", "/bin/true", "--repo", &arg],
        &[],
    );
    assert_ne!(code, 0);
    assert!(err.contains("checkout"), "{err}");
}

#[test]
fn install_en_home_temporal_deja_entradas_y_verifica() {
    // Criterio 1 de RUST-92B-INSTALL: `relay dist install` en un HOME
    // temporal instala las entradas, `--check` las verifica y el binario
    // sigue respondiendo `--help`.
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&repo).expect("repo");
    let arg = repo.to_string_lossy().to_string();
    let home_arg = home.to_string_lossy().to_string();
    let env = [("HOME", home_arg.as_str())];
    // Install and check must use the same adapters dir: check verifies
    // exactly the entries install wrote.
    let adapters = "/tmp/ad-vacia-install-e2e";
    let (code, out, err) = relay(
        &[
            "dist",
            "install",
            "--repo",
            &arg,
            "--adapters-dir",
            adapters,
        ],
        &env,
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("instaladas"), "{out}");
    assert!(!repo.join("scripts/inbox.py").exists());
    assert!(repo.join("AGENTS.md").is_file());
    let (code, out, err) = relay(
        &[
            "dist",
            "install",
            "--repo",
            &arg,
            "--check",
            "--adapters-dir",
            adapters,
        ],
        &env,
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("verificadas"), "{out}");
    let (code, _, err) = relay(&["--help"], &env);
    assert_eq!(code, 0, "{err}");
}

#[test]
fn install_corto_con_proyecto_posicional_equivale_a_dist_install() {
    // El README instala con `relay install /ruta/al/proyecto`: el alias
    // pasa el proyecto como `--repo` y deja las mismas entradas.
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&repo).expect("repo");
    let arg = repo.to_string_lossy().to_string();
    let home_arg = home.to_string_lossy().to_string();
    let env = [("HOME", home_arg.as_str())];
    // Install and check must use the same adapters dir: check verifies
    // exactly the entries install wrote.
    let adapters = "/tmp/ad-vacia-install-corto";
    let (code, out, err) = relay(&["install", &arg, "--adapters-dir", adapters], &env);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("instaladas"), "{out}");
    assert!(repo.join("AGENTS.md").is_file());
    let (code, out, err) = relay(
        &["install", &arg, "--check", "--adapters-dir", adapters],
        &env,
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("verificadas"), "{out}");
}

#[test]
fn install_check_avisa_gate_sin_gate_entrega_sin_cambiar_el_codigo() {
    // AVISO-SIN-GATE-ENTREGA: `relay install <app> --check` avisa cuando
    // hay `gate` sin `gate_entrega`, y el código de salida es el mismo
    // que sin el aviso (0 cuando las entradas verifican). Con ambos o
    // sin `gate` no sale.
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    let home_arg = home.to_string_lossy().to_string();
    let env = [("HOME", home_arg.as_str())];
    for (nombre, toml, espera_aviso) in [
        ("repo-sin-entrega", "gate = \"true\"\n", true),
        (
            "repo-con-ambos",
            "gate = \"true\"\ngate_entrega = \"true\"\n",
            false,
        ),
        ("repo-sin-gate", "gate_entrega = \"true\"\n", false),
    ] {
        let repo = tmp.path().join(nombre);
        std::fs::create_dir_all(repo.join(".agent-relay")).expect("repo");
        std::fs::write(repo.join(".agent-relay/proyecto.toml"), toml).expect("proyecto.toml");
        let arg = repo.to_string_lossy().to_string();
        let adapters = tmp
            .path()
            .join(format!("adapters-{nombre}"))
            .to_string_lossy()
            .to_string();
        let (code, out, err) = relay(&["install", &arg, "--adapters-dir", &adapters], &env);
        assert_eq!(code, 0, "{nombre}: {out}{err}");
        let (code, out, err) = relay(
            &["install", &arg, "--check", "--adapters-dir", &adapters],
            &env,
        );
        assert_eq!(code, 0, "{nombre}: {out}{err}");
        let todo = format!("{out}{err}");
        if espera_aviso {
            assert!(todo.contains("falta gate_entrega"), "{nombre}: {todo}");
            assert!(todo.contains("suite completa"), "{nombre}: {todo}");
            assert!(todo.contains("templates/gate/"), "{nombre}: {todo}");
        } else {
            assert!(!todo.contains("falta gate_entrega"), "{nombre}: {todo}");
        }
    }
}

#[test]
fn config_show_and_install_check_name_a_retired_key() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home").to_string_lossy().to_string();
    let env = [("HOME", home.as_str())];
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(repo.join(".agent-relay")).expect("repo");
    std::fs::write(
        repo.join(".agent-relay/proyecto.toml"),
        "compartidos = [\"Cargo.toml\"]\n",
    )
    .expect("proyecto.toml");
    let arg = repo.to_string_lossy().to_string();
    let adapters = tmp.path().join("adapters").to_string_lossy().to_string();
    let (code, out, err) = relay(&["config", "show", "--json", &arg], &env);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        err.contains("retired keys") && err.contains("compartidos"),
        "{err}"
    );
    assert!(!out.contains("compartidos"), "{out}");
    let install = ["install", arg.as_str(), "--adapters-dir", adapters.as_str()];
    let (_, _, err) = relay(&install, &env);
    assert!(
        !err.contains("retired keys"),
        "only the check names it: {err}"
    );
    let (_, _, err) = relay(&[&install[..], &["--check"]].concat(), &env);
    assert!(
        err.contains("retired keys") && err.contains("compartidos"),
        "{err}"
    );
}

#[test]
fn install_deja_el_plugin_del_buzon_por_maquina_y_check_lo_verifica() {
    // Un equipo nuevo: `relay install` desde una skill instalada deja el
    // plugin buzon-relay en `.claude/settings.local.json` (rutas de esta
    // máquina), nunca en el `.claude/settings.json` compartido, y
    // `--check` lo reporta.
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    let skill = tmp.path().join("skill");
    for dir in [
        &home,
        &repo,
        &skill.join("bin"),
        &skill.join(".claude-plugin"),
    ] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    std::fs::write(skill.join("SKILL.md"), "# skill\n").expect("SKILL.md");
    std::fs::write(relay_core::fs::ruta_programa_instalado(&skill), "").expect("bin/relay");
    std::fs::write(skill.join(".claude-plugin/marketplace.json"), "{}").expect("marketplace");
    let arg = repo.to_string_lossy().to_string();
    let env = [
        ("HOME", home.to_str().expect("home")),
        ("RELAY_REPO", skill.to_str().expect("skill")),
    ];
    let vacia = "/tmp/ad-vacia-install-plugin";
    let (code, out, err) = relay(&["install", &arg, "--adapters-dir", vacia, "--check"], &env);
    assert_ne!(code, 0, "sin instalar, --check falla: {out}");
    assert!(out.contains("sin instalar"), "{out}{err}");

    let (code, out, err) = relay(&["install", &arg, "--adapters-dir", vacia], &env);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("plugin buzon-relay: instalado"), "{out}");
    let local: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(repo.join(".claude/settings.local.json")).expect("local"),
    )
    .expect("json");
    assert_eq!(local["enabledPlugins"]["buzon-relay@agent-relay"], true);
    assert_eq!(
        local["extraKnownMarketplaces"]["agent-relay"]["source"]["path"],
        relay_core::fs::canonical(&skill)
            .expect("canonical")
            .to_string_lossy()
            .as_ref()
    );
    assert!(
        !repo.join(".claude/settings.json").exists(),
        "el archivo compartido no se toca"
    );
    // El mismo install deja el hook SessionStart de ancla, sin matcher y
    // en la forma sin consola: command es el binario pelado y args lleva
    // `ancla` y `${CLAUDE_PROJECT_DIR}` por separado.
    let skill_canon = relay_core::fs::canonical(&skill).expect("canonical");
    let esperado = relay_core::fs::ruta_programa_instalado(&skill_canon)
        .display()
        .to_string();
    let grupos = local["hooks"]["SessionStart"]
        .as_array()
        .expect("SessionStart");
    assert_eq!(grupos.len(), 1, "un solo grupo SessionStart: {local}");
    assert!(
        grupos[0].get("matcher").is_none(),
        "sin matcher, corre tras compactar"
    );
    assert_eq!(grupos[0]["hooks"][0]["command"], esperado);
    assert_eq!(
        grupos[0]["hooks"][0]["args"],
        serde_json::json!(["ancla", "${CLAUDE_PROJECT_DIR}"]),
        "args por separado: sin linea de consola que pierda las barras en Windows"
    );
    // Correrlo dos veces no lo duplica.
    let (code, out, err) = relay(&["install", &arg, "--adapters-dir", vacia], &env);
    assert_eq!(code, 0, "{out}{err}");
    let local2: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(repo.join(".claude/settings.local.json")).expect("local"),
    )
    .expect("json");
    assert_eq!(
        local2["hooks"]["SessionStart"]
            .as_array()
            .expect("SessionStart")
            .len(),
        1,
        "el segundo install no duplica el hook: {local2}"
    );

    let (code, out, err) = relay(&["install", &arg, "--adapters-dir", vacia, "--check"], &env);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("plugin buzon-relay: instalado"), "{out}");
}

#[test]
fn install_check_reporta_el_hook_de_ancla_ausente_y_el_roto() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    let skill = tmp.path().join("skill");
    for d in [
        &home,
        &repo,
        &skill.join("bin"),
        &skill.join(".claude-plugin"),
    ] {
        std::fs::create_dir_all(d).expect("dir");
    }
    std::fs::write(skill.join("SKILL.md"), "# skill\n").expect("SKILL.md");
    std::fs::write(relay_core::fs::ruta_programa_instalado(&skill), "").expect("bin/relay");
    std::fs::write(skill.join(".claude-plugin/marketplace.json"), "{}").expect("marketplace");
    let arg = repo.to_string_lossy().to_string();
    let vacia = tmp.path().join("ad-vacia");
    let vacia_arg = vacia.to_string_lossy().to_string();
    let env = [
        ("HOME", home.to_str().expect("home")),
        ("RELAY_REPO", skill.to_str().expect("skill")),
    ];
    let settings = repo.join(".claude/settings.local.json");
    std::fs::create_dir_all(settings.parent().expect("parent")).expect("dir");
    std::fs::write(
        &settings,
        serde_json::json!({
            "hooks": {"SessionStart": [{"matcher": "startup", "hooks": [
                {"type": "command", "command": "otro"},
            ]}]},
            "otraClave": true,
        })
        .to_string(),
    )
    .expect("settings previo");
    let lee = |leer: &Path| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(leer).expect("settings")).expect("json")
    };
    let escribe = |leer: &Path, valor: &serde_json::Value| {
        std::fs::write(leer, serde_json::to_string_pretty(valor).expect("json")).expect("settings");
    };
    let instala =
        |env: &[(&str, &str)]| relay(&["install", &arg, "--adapters-dir", &vacia_arg], env);

    // Con otro SessionStart previo: queda intacto y el hook se agrega una vez.
    let (code, out, err) = instala(&env);
    assert_eq!(code, 0, "{out}{err}");
    let local = lee(&settings);
    let grupos = local["hooks"]["SessionStart"].as_array().expect("grupos");
    assert_eq!(grupos.len(), 2, "el otro grupo y el de ancla: {local}");
    assert_eq!(
        grupos[0]["hooks"][0]["command"], "otro",
        "el hook previo queda intacto"
    );
    assert_eq!(local["otraClave"], true, "las demás claves quedan intactas");
    let (code, out, err) = instala(&env);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        lee(&settings)["hooks"]["SessionStart"]
            .as_array()
            .expect("grupos")
            .len(),
        2,
        "el segundo install no duplica el hook"
    );

    // Sin el hook: --check lo dice y sale 1, como cuando falta el plugin.
    let mut local = lee(&settings);
    local["hooks"]["SessionStart"] = serde_json::json!([]);
    escribe(&settings, &local);
    let (code, out, err) = relay(
        &["install", &arg, "--adapters-dir", &vacia_arg, "--check"],
        &env,
    );
    assert_eq!(code, 1, "sin hook, --check sale 1: {out}{err}");
    assert!(
        out.contains("falta el hook") && out.contains("ancla"),
        "el check nombra el hook que falta: {out}"
    );

    // Con el hook apuntando a un binario que no existe: --check lo dice.
    let (code, out, err) = instala(&env);
    assert_eq!(code, 0, "{out}{err}");
    let bogus = tmp.path().join("no-existe").join("relay");
    let mut local = lee(&settings);
    local["hooks"]["SessionStart"][0]["hooks"][0]["command"] =
        serde_json::Value::String(format!("{} ancla \"$CLAUDE_PROJECT_DIR\"", bogus.display()));
    escribe(&settings, &local);
    let (code, out, err) = relay(
        &["install", &arg, "--adapters-dir", &vacia_arg, "--check"],
        &env,
    );
    assert_eq!(code, 1, "con el hook roto, --check sale 1: {out}{err}");
    assert!(
        out.contains("no existe") && out.contains(bogus.display().to_string().as_str()),
        "el check nombra el binario que no existe: {out}"
    );

    // Con matcher "startup" solo, el hook no corre tras compactar:
    // --check lo dice y sale 1, aunque el binario exista.
    let (code, out, err) = instala(&env);
    assert_eq!(code, 0, "{out}{err}");
    let skill_canon = relay_core::fs::canonical(&skill).expect("canonical");
    let binario_canon = relay_core::fs::ruta_programa_instalado(&skill_canon)
        .display()
        .to_string();
    let mut local = lee(&settings);
    local["hooks"]["SessionStart"] = serde_json::json!([{"matcher": "startup", "hooks": [
        {"type": "command", "command": format!("{} ancla \"$CLAUDE_PROJECT_DIR\"", binario_canon)},
        {"type": "command", "command": "otro"},
    ]}]);
    escribe(&settings, &local);
    let (code, out, err) = relay(
        &["install", &arg, "--adapters-dir", &vacia_arg, "--check"],
        &env,
    );
    assert_eq!(
        code, 1,
        "con matcher startup solo, --check sale 1: {out}{err}"
    );
    assert!(
        out.contains("compactar") && out.contains("startup"),
        "el check nombra el matcher que no compacta: {out}"
    );
    // Install retira solo el hook de ancla viejo de ese grupo: el vecino
    // y su matcher quedan intactos, y agrega el grupo sin matcher.
    let (code, out, err) = instala(&env);
    assert_eq!(code, 0, "{out}{err}");
    let local = lee(&settings);
    let grupos = local["hooks"]["SessionStart"].as_array().expect("grupos");
    assert_eq!(
        grupos.len(),
        2,
        "el grupo startup y el nuevo sin matcher: {local}"
    );
    assert_eq!(
        grupos[0]["matcher"], "startup",
        "el matcher vecino queda intacto"
    );
    assert_eq!(
        grupos[0]["hooks"],
        serde_json::json!([{"type": "command", "command": "otro"}]),
        "solo salio el hook de ancla viejo: {local}"
    );
    assert!(
        grupos[1].get("matcher").is_none(),
        "sin matcher, corre tras compactar"
    );
    assert_eq!(grupos[1]["hooks"][0]["command"], binario_canon);
    assert_eq!(
        grupos[1]["hooks"][0]["args"],
        serde_json::json!(["ancla", "${CLAUDE_PROJECT_DIR}"])
    );
    let (code, out, err) = instala(&env);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        lee(&settings)["hooks"]["SessionStart"]
            .as_array()
            .expect("grupos")
            .len(),
        2,
        "el segundo install no duplica el hook"
    );
    // La forma antigua de una linea, sana y sin matcher, pasa el check.
    let mut local = lee(&settings);
    local["hooks"]["SessionStart"] = serde_json::json!([{"hooks": [
        {"type": "command", "command": format!("{} ancla \"$CLAUDE_PROJECT_DIR\"", binario_canon)},
    ]}]);
    escribe(&settings, &local);
    let (code, out, err) = relay(
        &["install", &arg, "--adapters-dir", &vacia_arg, "--check"],
        &env,
    );
    assert_eq!(code, 0, "la forma antigua sana pasa el check: {out}{err}");
    // Y la forma nueva, sana y sin matcher, tambien.
    let mut local = lee(&settings);
    local["hooks"]["SessionStart"] = serde_json::json!([{"hooks": [
        {"type": "command", "command": binario_canon, "args": ["ancla", "${CLAUDE_PROJECT_DIR}"]},
    ]}]);
    escribe(&settings, &local);
    let (code, out, err) = relay(
        &["install", &arg, "--adapters-dir", &vacia_arg, "--check"],
        &env,
    );
    assert_eq!(code, 0, "la forma nueva sana pasa el check: {out}{err}");

    // Y si se borra el binario al que apunta, el check tambien lo nota.
    let (code, out, err) = instala(&env);
    assert_eq!(code, 0, "{out}{err}");
    std::fs::remove_file(relay_core::fs::ruta_programa_instalado(&skill)).expect("borrar bin");
    let (code, out, err) = relay(
        &["install", &arg, "--adapters-dir", &vacia_arg, "--check"],
        &env,
    );
    assert_eq!(
        code, 1,
        "con el binario borrado, --check sale 1: {out}{err}"
    );
    assert!(
        out.contains("no existe"),
        "el check nombra la ausencia: {out}"
    );
}

#[test]
fn install_check_fails_when_an_installed_plugin_is_behind() {
    // La skill ofrece 0.3.2 y `installed_plugins.json` registra 0.3.0:
    // `--check` nombra ambas y falla.
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    let skill = tmp.path().join("skill");
    for dir in [
        &home,
        &repo,
        &skill.join("bin"),
        &skill.join(".claude-plugin"),
    ] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    std::fs::write(skill.join("SKILL.md"), "# skill\n").expect("SKILL.md");
    std::fs::write(relay_core::fs::ruta_programa_instalado(&skill), "").expect("bin/relay");
    std::fs::write(
        skill.join(".claude-plugin/marketplace.json"),
        r#"{"plugins": [{"name": "buzon-relay", "version": "0.3.2"}]}"#,
    )
    .expect("marketplace");
    let plugins = home.join(".claude/plugins");
    std::fs::create_dir_all(&plugins).expect("plugins");
    std::fs::write(
        plugins.join("installed_plugins.json"),
        format!(
            r#"{{"version": 2, "plugins": {{"buzon-relay@agent-relay": [{{"scope": "project", "projectPath": {}, "version": "0.3.0"}}]}}}}"#,
            relay_core::testkit::repo::quoted_path(&repo)
        ),
    )
    .expect("installed");
    let arg = repo.to_string_lossy().to_string();
    let env = [
        ("HOME", home.to_str().expect("home")),
        ("RELAY_REPO", skill.to_str().expect("skill")),
    ];
    let vacia = "/tmp/ad-vacia-install-plugin-version";
    let (code, out, err) = relay(&["install", &arg, "--adapters-dir", vacia], &env);
    assert_eq!(code, 0, "{out}{err}");
    let (code, out, err) = relay(&["install", &arg, "--adapters-dir", vacia, "--check"], &env);
    assert_ne!(code, 0, "una versión atrasada falla --check: {out}{err}");
    assert!(out.contains("0.3.0") && out.contains("0.3.2"), "{out}");
}

#[test]
fn install_migra_la_skill_vieja_y_reescribe_los_configs() {
    // NOMBRE-5-SKILL: `relay install` mueve la carpeta instalada
    // `scrum-kanban-agents` a `agent-relay` y reescribe los configs del
    // proyecto que nombraban la ruta vieja. Sin override de skill ni
    // marca de suite: la migración corre contra el HOME temporal.
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    let vieja = home.join(".agents/skills/scrum-kanban-agents");
    std::fs::create_dir_all(&vieja).expect("old folder");
    std::fs::write(vieja.join("marca.txt"), "installed").expect("marker");
    std::fs::create_dir_all(repo.join(".claude")).expect("claude dir");
    let compartidos = repo.join(".claude/settings.json");
    std::fs::write(
        &compartidos,
        format!(
            "{{\"env\": {{\"AGENT_RELAY_RELAY\": \"[\\\"{}/bin/relay\\\"]\"}}}}",
            vieja.display()
        ),
    )
    .expect("settings");
    let loader = repo.join(".opencode/lib/scrum.js");
    std::fs::create_dir_all(loader.parent().expect("parent")).expect("parent");
    std::fs::write(
        &loader,
        "// Generado por relay install. Lógica en la skill.\nconst skill = join(homedir(), \".agents/skills/scrum-kanban-agents\");\n",
    )
    .expect("loader");

    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(["dist", "install", "--repo", repo.to_str().expect("repo")])
        .args(["--adapters-dir", "/tmp/ad-vacia-install-migra"])
        .env("HOME", home.to_str().expect("home"))
        .env_remove("AGENT_RELAY_SKILL")
        .env_remove("AGENT_RELAY_TEST_REPO")
        .env_remove("AGENT_RELAY_BUZON");
    let salida = cmd.output().expect("relay runs");
    let out = String::from_utf8_lossy(&salida.stdout).to_string();
    let err = String::from_utf8_lossy(&salida.stderr).to_string();
    assert!(salida.status.success(), "install migrates: {out}{err}");
    let nueva = home.join(".agents/skills/agent-relay");
    assert_eq!(
        std::fs::read_to_string(nueva.join("marca.txt")).expect("folder moved"),
        "installed"
    );
    assert!(
        std::fs::symlink_metadata(&vieja)
            .expect("compat link")
            .file_type()
            .is_symlink()
            && std::fs::read_link(&vieja).expect("compat target") == nueva,
        "the old .agents name stays as a compat link to the new folder"
    );
    assert_eq!(
        std::fs::read_to_string(vieja.join("marca.txt")).expect("old path resolves"),
        "installed"
    );
    let settings_texto = std::fs::read_to_string(&compartidos).expect("settings");
    assert!(
        settings_texto.contains(".agents/skills/agent-relay/bin/relay"),
        "shared settings rewritten: {settings_texto}"
    );
    let loader_texto = std::fs::read_to_string(&loader).expect("loader");
    assert!(
        loader_texto.contains(".agents/skills/agent-relay"),
        "loader rewritten: {loader_texto}"
    );
    assert!(err.contains("migrada"), "migration said: {err}");
}

/// Every `relay <command> <action>` a gate template runs must exist: a new
/// project copies the template as is. Asked without the other arguments, a
/// known action answers with its usage and an unknown one is unrecognized.
#[test]
fn gate_templates_only_run_relay_commands_that_exist() {
    fn commands(value: &toml::Value, found: &mut Vec<Vec<String>>) {
        match value {
            toml::Value::String(text) => {
                let words: Vec<&str> = text.split_whitespace().collect();
                for (i, _) in words.iter().enumerate().filter(|(_, w)| **w == "relay") {
                    let call = words[i + 1..].iter().take(2);
                    found.push(call.map(ToString::to_string).collect());
                }
            }
            toml::Value::Array(items) => items.iter().for_each(|v| commands(v, found)),
            toml::Value::Table(table) => table.values().for_each(|v| commands(v, found)),
            _ => {}
        }
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/gate");
    let mut read = 0;
    for entry in std::fs::read_dir(&dir).expect("templates/gate") {
        let path = entry.expect("entry").path();
        let text = std::fs::read_to_string(&path).expect("template");
        let table: toml::Table = text.parse().expect("template is TOML");
        read += 1;
        let mut found = Vec::new();
        commands(&toml::Value::Table(table), &mut found);
        for call in found {
            let args: Vec<&str> = call.iter().map(String::as_str).collect();
            let (_, _, err) = relay(&args, &[]);
            assert!(
                !err.contains("unrecognized subcommand"),
                "{}: `relay {}`: {err}",
                path.display(),
                args.join(" ")
            );
        }
    }
    assert!(read > 0, "no templates in {}", dir.display());
}
