//! The dev worktree of the Rust launcher (RUST-91A-LANZADOR L3): prompt, prepare, seed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[test]
fn the_dev_prompt_points_to_the_worktree_and_gestion_and_ends_with_entregar() {
    use relay_engine_base::lanzador::prompt::{armar, Contexto};
    let d = tempfile::tempdir().unwrap();
    let g = d.path().join("g");
    std::fs::create_dir_all(g.join("epic-x")).unwrap();
    let (gs, wt) = (g.to_str().unwrap().to_string(), d.path().join("wt"));
    std::fs::create_dir_all(&wt).unwrap();
    let mut c = Contexto {
        id: "P1",
        ticket: "T",
        pm: "PM-a",
        root: "/g/inbox",
        project: "/repo",
        gestion: &gs,
        directorio: wt.to_str().unwrap(),
        rama: "dev/P1",
        base: "abc",
        helper: "dw.py",
        area: None,
        puntos: None,
        resultados: None,
        maqueta: None,
        solo_lectura: None,
        report_path: None,
        report_is_filled: false,
        mapas: None,
        dudas: 0,
        devoluciones: &[],
    };
    let p = armar(
        "Lee epic-x/T.md y /repo/src/a.rs, no /repo2 ni /g/inbox/PM-a.md",
        &c,
    );
    assert!(
        p.contains(&format!("{gs}/epic-x/T.md")),
        "gestion path made absolute"
    );
    assert!(
        p.contains(&format!("{}/src/a.rs", c.directorio))
            && p.contains("/repo2")
            && p.contains("/g/inbox/PM-a.md")
    );
    // PROMPT-SIN-LISTO: `entregar` notifies the PM on accept, so the prompt
    // carries no hand-sent notice: no `[listo]`, no `inbox send --to PM`.
    assert!(
        !p.contains("[listo]") && !p.contains("inbox send --to PM-a"),
        "{p}"
    );
    assert!(p.contains("--pedido P1 --commit $(git -C "));
    assert!(!p.contains("--commit <SHA>"), "{p}");
    c.solo_lectura = Some("cerrar P1");
    let ro = armar("ya: inbox send --to PM-a hecho", &c);
    assert!(
        !ro.contains("5. Tell the PM")
            && !ro.contains("[listo]")
            && ro.contains("solo lectura (P1)")
            && ro.contains("cerrar P1")
    );
}

#[test]
fn prepare_creates_the_locked_worktree_once_and_refuses_another_requests_folder() {
    use relay_engine::lanzador::preparar::{preparar, Comprobaciones};
    use relay_git::arbol::{Git, GitCli};
    use std::path::Path;
    struct C;
    impl Comprobaciones for C {
        fn main_fresco(&self, p: &Path) -> Result<String, String> {
            GitCli
                .correr(p, &["rev-parse", "HEAD"])
                .map_err(|e| e.to_string())
        }
        fn validar_base(&self, _: &Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn sembrar(&self, _: &Path, _: &Path) {}
    }
    let d = tempfile::tempdir().unwrap();
    let d = relay_core::fs::canonical(d.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", d.join(".agent-relay"));
    let (repo, root) = (d.join("app"), d.join("g/inbox"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    for a in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=a",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "x",
        ],
    ] {
        GitCli.correr(&repo, a).unwrap();
    }
    let e = serde_json::json!({"id": "P1"});
    let m = preparar(&GitCli, &C, &root, &repo, &e).unwrap();
    let dir = relay_core::fs::worktrees_root(&repo).join("P1");
    assert_eq!(m["directory"], dir.to_string_lossy().as_ref());
    assert_eq!(m["branch"], "dev/P1");
    assert!(GitCli
        .correr(&repo, &["worktree", "list", "--porcelain"])
        .unwrap()
        .contains("locked"));
    assert_eq!(
        preparar(&GitCli, &C, &root, &repo, &e).unwrap(),
        m,
        "recovered, not recreated"
    );
    let otro = serde_json::json!({"id": "P1", "rama_pr": "feat/x"});
    assert!(preparar(&GitCli, &C, &root, &repo, &otro)
        .unwrap_err()
        .contains("otro pedido"));
}

/// A marker written by a previous binary may spell its paths differently
/// (on Windows the verbatim prefix `std::fs::canonicalize` added to
/// `gestion`); relaunched after the upgrade, `preparar` must recover that
/// worktree, not refuse it as another request's. Here the legacy spelling
/// is a trailing `/.`, which resolves to the same path on every platform.
#[test]
fn prepare_recovers_a_marker_whose_paths_a_previous_binary_spelled_differently() {
    use relay_engine::lanzador::preparar::{preparar, Comprobaciones};
    use relay_git::arbol::{Git, GitCli};
    use std::path::Path;
    struct C;
    impl Comprobaciones for C {
        fn main_fresco(&self, p: &Path) -> Result<String, String> {
            GitCli
                .correr(p, &["rev-parse", "HEAD"])
                .map_err(|e| e.to_string())
        }
        fn validar_base(&self, _: &Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn sembrar(&self, _: &Path, _: &Path) {}
    }
    let d = tempfile::tempdir().unwrap();
    let d = relay_core::fs::canonical(d.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", d.join(".agent-relay"));
    let (repo, root) = (d.join("app"), d.join("g/inbox"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    for a in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=a",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "x",
        ],
    ] {
        GitCli.correr(&repo, a).unwrap();
    }
    let e = serde_json::json!({"id": "P1"});
    let m = preparar(&GitCli, &C, &root, &repo, &e).unwrap();
    let dir = relay_core::fs::worktrees_root(&repo).join("P1");
    let gitdir = GitCli
        .correr(&dir, &["rev-parse", "--path-format=absolute", "--git-dir"])
        .unwrap();
    let marker = Path::new(gitdir.trim()).join(relay_engine::delivery::MARKER);
    let respell = |m: &serde_json::Value| {
        let mut m = m.clone();
        for k in ["project", "gestion", "directory"] {
            let v = format!("{}/.", m[k].as_str().unwrap());
            m[k] = serde_json::Value::String(v);
        }
        std::fs::write(&marker, serde_json::to_string_pretty(&m).unwrap()).unwrap();
    };
    respell(&m);
    let recuperado = preparar(&GitCli, &C, &root, &repo, &e)
        .expect("a marker spelled by the previous binary is still this request's");
    assert_eq!(recuperado["id"], "P1");
    // The tolerance is for spellings of the same path, not for any path:
    // a `gestion` that names another directory is another request's tree.
    let mut ajeno = recuperado.clone();
    ajeno["gestion"] = serde_json::json!(d.join("otra-gestion").to_string_lossy());
    std::fs::write(&marker, serde_json::to_string_pretty(&ajeno).unwrap()).unwrap();
    assert!(
        preparar(&GitCli, &C, &root, &repo, &e)
            .unwrap_err()
            .contains("otro pedido"),
        "a gestion naming another directory must still be refused"
    );
}

#[test]
fn a_retry_branch_without_the_rescued_sha_fails_loudly_and_the_normal_case_uses_the_branch() {
    use relay_engine::lanzador::preparar::{preparar, Comprobaciones};
    use relay_git::arbol::{Git, GitCli};
    use std::path::Path;
    struct C;
    impl Comprobaciones for C {
        fn main_fresco(&self, p: &Path) -> Result<String, String> {
            GitCli
                .correr(p, &["rev-parse", "HEAD"])
                .map_err(|e| e.to_string())
        }
        fn validar_base(&self, _: &Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn sembrar(&self, _: &Path, _: &Path) {}
    }
    let d = tempfile::tempdir().unwrap();
    let d = relay_core::fs::canonical(d.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", d.join(".agent-relay"));
    let (repo, root) = (d.join("app"), d.join("g/inbox"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    let g = |args: &[&str]| GitCli.correr(&repo, args).unwrap();
    let commit = |m: &str| {
        g(&[
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=a",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            m,
        ])
    };
    g(&["init", "-q", "-b", "main"]);
    commit("base");
    let viejo = g(&["rev-parse", "HEAD"]).trim().to_string();
    g(&["branch", "feat/heredada"]);
    commit("rescatado");
    let rescatado = g(&["rev-parse", "HEAD"]).trim().to_string();
    // RED: `feat/heredada` is at the parent, it does not contain the rescued
    // commit, so today the worktree is created on the branch and the rescue
    // is silently ignored.
    let e = serde_json::json!({"id": "P1", "rama_pr": "feat/heredada", "retry_sha": rescatado});
    let err = preparar(&GitCli, &C, &root, &repo, &e)
        .expect_err("the branch does not contain the rescued sha: must fail");
    assert!(err.contains(&rescatado), "names the sha: {err}");
    assert!(err.contains(&viejo), "names the branch tip: {err}");
    assert!(
        !relay_core::fs::worktrees_root(&repo).join("P1").exists(),
        "fails before touching disk"
    );
    // A branch that does not exist is not the same case: the ancestry check
    // cannot run, and the error says the branch or the sha is missing.
    let e = serde_json::json!({"id": "P3", "rama_pr": "feat/inexistente", "retry_sha": rescatado});
    let err = preparar(&GitCli, &C, &root, &repo, &e)
        .expect_err("an unknown branch cannot be checked: must fail");
    assert!(err.contains("feat/inexistente"), "names the branch: {err}");
    assert!(err.contains(&rescatado), "names the sha: {err}");
    assert!(err.contains("no existen"), "says they do not exist: {err}");
    assert!(
        !relay_core::fs::worktrees_root(&repo).join("P3").exists(),
        "fails before touching disk"
    );
    // GREEN normal case: the inherited branch is the rescued commit plus the
    // PM rebase, so it contains the sha and the worktree is created on it.
    g(&["checkout", "-q", "-b", "feat/contiene", &rescatado]);
    commit("rebase pm");
    let punta = g(&["rev-parse", "HEAD"]).trim().to_string();
    g(&["checkout", "-q", "main"]);
    // RAMA-COMPARTIDA: the previous attempt's worktree still has the branch
    // checked out, with uncommitted work of its own.
    let viejo = d.join("viejo");
    g(&[
        "worktree",
        "add",
        "-q",
        &viejo.to_string_lossy(),
        "feat/contiene",
    ]);
    std::fs::write(viejo.join("suelto.txt"), "sin commit\n").unwrap();
    let e = serde_json::json!({"id": "P2", "rama_pr": "feat/contiene", "retry_sha": rescatado});
    let m = preparar(&GitCli, &C, &root, &repo, &e).unwrap();
    assert_eq!(m["branch"], "feat/contiene");
    assert_eq!(m["retry_sha"], rescatado.as_str());
    let dir = relay_core::fs::worktrees_root(&repo).join("P2");
    assert_eq!(
        GitCli.correr(&dir, &["rev-parse", "HEAD"]).unwrap().trim(),
        punta
    );
    // The old worktree let go of the branch at its own commit and kept its
    // work: only the new attempt moves the branch from now on.
    let lista = GitCli
        .correr(&repo, &["worktree", "list", "--porcelain"])
        .unwrap();
    let holders = relay_engine::lanzador::preparar::con_rama(&lista, "feat/contiene");
    assert_eq!(holders.len(), 1, "one holder: {holders:?}");
    assert!(holders[0].ends_with("P2"), "{holders:?}");
    assert_eq!(
        GitCli
            .correr(&viejo, &["rev-parse", "HEAD"])
            .unwrap()
            .trim(),
        punta
    );
    assert!(viejo.join("suelto.txt").exists(), "its work stays");
}

/// RETRY-BASE-DE-ORIGIN: with the local branch deleted and only the remote
/// PR head alive (`origin/dev/P1`), a retry on that PR branch starts from
/// the remote head instead of failing on the missing local ref.
#[test]
fn a_retry_with_no_local_branch_starts_from_the_remote_pr_head() {
    use relay_engine::lanzador::preparar::{preparar, Comprobaciones};
    use relay_git::arbol::{Git, GitCli};
    use std::path::Path;
    struct C;
    impl Comprobaciones for C {
        fn main_fresco(&self, p: &Path) -> Result<String, String> {
            GitCli
                .correr(p, &["rev-parse", "HEAD"])
                .map_err(|e| e.to_string())
        }
        fn validar_base(&self, _: &Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn sembrar(&self, _: &Path, _: &Path) {}
    }
    let d = tempfile::tempdir().unwrap();
    let d = relay_core::fs::canonical(d.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", d.join(".agent-relay"));
    let (repo, root, origin) = (d.join("app"), d.join("g/inbox"), d.join("origin.git"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    let g = |args: &[&str]| GitCli.correr(&repo, args).unwrap();
    let commit = |m: &str| {
        g(&[
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=a",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            m,
        ])
    };
    g(&["init", "-q", "--bare", origin.to_str().unwrap()]);
    g(&["init", "-q", "-b", "main"]);
    commit("base");
    g(&["remote", "add", "origin", origin.to_str().unwrap()]);
    g(&["push", "-q", "origin", "main"]);
    g(&["checkout", "-q", "-b", "dev/P1"]);
    commit("wip");
    let cabeza_remota = g(&["rev-parse", "HEAD"]).trim().to_string();
    g(&["push", "-q", "origin", "dev/P1"]);
    g(&["checkout", "-q", "main"]);
    g(&["branch", "-D", "dev/P1"]);
    // Only the remote keeps the PR head: no local branch, no tracking ref.
    let _ = GitCli.correr(&repo, &["update-ref", "-d", "refs/remotes/origin/dev/P1"]);
    assert!(
        GitCli
            .correr(&repo, &["rev-parse", "--verify", "refs/heads/dev/P1"])
            .is_err(),
        "the local branch is gone"
    );
    let e = serde_json::json!({"id": "P1", "rama_pr": "dev/P1"});
    let m = preparar(&GitCli, &C, &root, &repo, &e).unwrap();
    assert_eq!(m["branch"], "dev/P1");
    assert_eq!(
        m["base"],
        cabeza_remota.as_str(),
        "the retry base is the remote PR head"
    );
    let dir = relay_core::fs::worktrees_root(&repo).join("P1");
    assert_eq!(
        GitCli.correr(&dir, &["rev-parse", "HEAD"]).unwrap().trim(),
        cabeza_remota,
        "the worktree starts at the remote head"
    );
}

#[test]
fn the_seed_pins_the_trees_own_target_and_keeps_a_versioned_config() {
    use relay_engine::lanzador::preparar::sembrar;
    let d = tempfile::tempdir().unwrap();
    let (app, wt) = (d.path().join("app"), d.path().join("wt"));
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(wt.join("Cargo.toml"), "").unwrap();
    std::env::remove_var("CARGO_TARGET_DIR");
    sembrar(&app, &wt).unwrap();
    let c = std::fs::read_to_string(wt.join(".cargo/config.toml")).unwrap();
    // Compare as a path, never as text: the seeded value is spelled with
    // `/` on Windows (`ruta_externa`), the canonical tree with `\`.
    let v: toml::Value = toml::from_str(&c).unwrap();
    assert_eq!(
        std::path::Path::new(v["build"]["target-dir"].as_str().unwrap()),
        relay_core::fs::canonical(&wt)
            .unwrap()
            .join("target")
            .as_path(),
        "{c}"
    );
    std::fs::write(wt.join(".cargo/config.toml"), "propio").unwrap();
    sembrar(&app, &wt).unwrap();
    assert_eq!(
        std::fs::read_to_string(wt.join(".cargo/config.toml")).unwrap(),
        "propio"
    );
}

#[test]
fn a_project_without_its_canonical_entries_is_refused_before_the_worktree() {
    use relay_engine::lanzador::comprobar::Reales;
    use relay_engine::lanzador::preparar::Comprobaciones;
    use relay_git::arbol::GitCli;
    let d = tempfile::tempdir().unwrap();
    let r = Reales {
        root: d.path(),
        git: &GitCli,
    };
    let e = r.validar_base(d.path(), "abc", "abc").unwrap_err();
    assert!(
        e.starts_with("instala las entradas canónicas antes de lanzar: faltan "),
        "{e}"
    );
    assert!(e.contains("lista completa: relay setup --check"), "{e}");
    assert!(e.len() < 400, "{} chars: {e}", e.len());
    assert!(
        e.contains(&format!(
            "relay install {}",
            relay_core::citar(&d.path().display().to_string())
        )),
        "debe nombrar relay install con la ruta del proyecto: {e}"
    );
}

#[test]
fn the_seed_carries_the_projects_build_cache_into_cargo() {
    use relay_config::cache_arbol::{asegurar, Estado};
    let d = tempfile::tempdir().unwrap();
    let wt = d.path();
    std::fs::write(wt.join("Cargo.toml"), "").unwrap();
    let mut cache = std::collections::BTreeMap::new();
    cache.insert("RUSTC_WRAPPER".to_string(), "sccache".to_string());
    cache.insert("SCCACHE_DIR".to_string(), "/c/build \"cache\"".to_string());
    cache.insert("PATH".to_string(), "/shims:/bin".to_string());
    std::fs::create_dir_all(wt.join(".cargo")).unwrap();
    std::fs::write(
        wt.join(".cargo/config.toml"),
        "[build]\ntarget-dir = \"/wt/target\"\n",
    )
    .unwrap();
    assert_eq!(
        asegurar(&cache, wt, true).unwrap(),
        Estado::Faltaban(vec!["build.rustc-wrapper".into(), "env.SCCACHE_DIR".into()])
    );
    let v: toml::Value =
        toml::from_str(&std::fs::read_to_string(wt.join(".cargo/config.toml")).unwrap()).unwrap();
    assert_eq!(v["build"]["target-dir"].as_str(), Some("/wt/target"));
    assert_eq!(v["build"]["rustc-wrapper"].as_str(), Some("sccache"));
    assert_eq!(v["env"]["SCCACHE_DIR"].as_str(), Some("/c/build \"cache\""));
    assert!(v["env"].get("PATH").is_none());
    assert!(v["env"].get("RUSTC_WRAPPER").is_none());
    assert_eq!(asegurar(&cache, wt, true).unwrap(), Estado::Activa);
    assert_eq!(
        asegurar(&std::collections::BTreeMap::new(), wt, true).unwrap(),
        Estado::NoAplica
    );
}

#[test]
fn the_cache_never_overrides_what_the_trees_owner_set_and_a_dry_run_writes_nothing() {
    use relay_config::cache_arbol::{asegurar, Estado};
    let d = tempfile::tempdir().unwrap();
    let wt = d.path();
    std::fs::write(wt.join("Cargo.toml"), "").unwrap();
    std::fs::create_dir_all(wt.join(".cargo")).unwrap();
    let propio = "[build]\nrustc-wrapper = \"mio\"\n";
    std::fs::write(wt.join(".cargo/config.toml"), propio).unwrap();
    let mut cache = std::collections::BTreeMap::new();
    cache.insert("RUSTC_WRAPPER".to_string(), "sccache".to_string());
    cache.insert("SCCACHE_DIR".to_string(), "/c".to_string());
    assert_eq!(
        asegurar(&cache, wt, false).unwrap(),
        Estado::Faltaban(vec!["env.SCCACHE_DIR".into()])
    );
    assert_eq!(
        std::fs::read_to_string(wt.join(".cargo/config.toml")).unwrap(),
        propio
    );
    let sin_cargo = tempfile::tempdir().unwrap();
    assert_eq!(
        asegurar(&cache, sin_cargo.path(), true).unwrap(),
        Estado::NoAplica
    );
    assert!(!sin_cargo.path().join(".cargo").exists());
}

#[test]
fn the_seed_writes_the_declared_shared_target_for_both_devs() {
    use relay_engine::lanzador::preparar::sembrar_con;
    let d = tempfile::tempdir().unwrap();
    let app = d.path().join("app");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    std::fs::write(
        app.join(".agent-relay/proyecto.toml"),
        "[entorno_dev]\nCARGO_TARGET_DIR = \"/c/compartido/target\"\n",
    )
    .unwrap();
    // Two devs of the same project seed different trees: both point at the
    // same directory (criterion 1); the user value still wins.
    for (i, usuario) in [None, Some("/u/mio")].into_iter().enumerate() {
        let wt = d.path().join(format!("wt{i}"));
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join("Cargo.toml"), "").unwrap();
        sembrar_con(&app, &wt, usuario).unwrap();
        let c = std::fs::read_to_string(wt.join(".cargo/config.toml")).unwrap();
        let esperado = usuario.unwrap_or("/c/compartido/target");
        assert!(c.contains(&format!("target-dir = \"{esperado}\"")), "{c}");
    }
}

#[test]
fn the_seed_keeps_the_trees_own_target_without_the_key() {
    use relay_engine::lanzador::preparar::sembrar_con;
    let d = tempfile::tempdir().unwrap();
    let (app, wt) = (d.path().join("app"), d.path().join("wt"));
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(wt.join("Cargo.toml"), "").unwrap();
    // No `[entorno_dev]` anywhere: per-tree target, as today (criterion 2).
    sembrar_con(&app, &wt, None).unwrap();
    let c = std::fs::read_to_string(wt.join(".cargo/config.toml")).unwrap();
    // Compare as a path, never as text: the seeded value is spelled with
    // `/` on Windows (`ruta_externa`), the canonical tree with `\`.
    let v: toml::Value = toml::from_str(&c).unwrap();
    assert_eq!(
        std::path::Path::new(v["build"]["target-dir"].as_str().unwrap()),
        relay_core::fs::canonical(&wt)
            .unwrap()
            .join("target")
            .as_path(),
        "{c}"
    );
}

// CODEGRAPH-SIN-INDICE: a fresh worktree reuses the checkout's code index,
// like it reuses the compiled build dirs, and never overwrites its own.
#[test]
fn the_seed_clones_the_code_indexes_the_checkout_already_has() {
    use relay_engine::lanzador::preparar::sembrar_con;
    let d = tempfile::tempdir().unwrap();
    let (app, wt) = (d.path().join("app"), d.path().join("wt"));
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    std::fs::write(
        app.join(".agent-relay/proyecto.toml"),
        "[mapa]\nherramientas = [\"mcview\", \"codegraph\"]\n",
    )
    .unwrap();
    std::fs::create_dir_all(app.join(".codegraph")).unwrap();
    std::fs::write(app.join(".codegraph/codegraph.db"), "db\n").unwrap();
    std::fs::create_dir_all(app.join(".mcview/cache")).unwrap();
    std::fs::write(app.join(".mcview/cache/pack.frm"), "frm\n").unwrap();
    std::fs::create_dir_all(wt.join(".mcview")).unwrap();
    std::fs::write(wt.join(".mcview/propio.txt"), "dev\n").unwrap();
    sembrar_con(&app, &wt, None).unwrap();
    assert_eq!(
        std::fs::read_to_string(wt.join(".codegraph/codegraph.db")).unwrap(),
        "db\n"
    );
    assert!(
        !wt.join(".mcview/cache/pack.frm").exists(),
        "its own index is not overwritten"
    );
    assert!(wt.join(".mcview/propio.txt").is_file());

    // Only `[mapa] herramientas` decides: without it nothing is seeded.
    std::fs::write(
        app.join(".agent-relay/proyecto.toml"),
        "[mapa]\nracha = 6\n",
    )
    .unwrap();
    let otro = d.path().join("wt2");
    std::fs::create_dir_all(&otro).unwrap();
    sembrar_con(&app, &otro, None).unwrap();
    assert!(!otro.join(".codegraph").exists());
}

/// REINTENTO-AL-DIA: a retry that resumes a rescued head starts with fresh
/// main merged in; when that merge conflicts the tree stays at the rescued
/// head, the merge is aborted and the conflicting files reach the marker
/// (and through it the first step of the dev's prompt).
#[test]
fn a_resumed_tree_merges_fresh_main_or_names_the_conflict() {
    use relay_engine::lanzador::preparar::{preparar, Comprobaciones, CHOQUE_MAIN};
    use relay_git::arbol::{Git, GitCli};
    use std::path::Path;
    struct C(String);
    impl Comprobaciones for C {
        fn main_fresco(&self, _: &Path) -> Result<String, String> {
            Ok(self.0.clone())
        }
        fn validar_base(&self, _: &Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn sembrar(&self, _: &Path, _: &Path) {}
    }
    let d = tempfile::tempdir().unwrap();
    let d = relay_core::fs::canonical(d.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", d.join(".agent-relay"));
    let (repo, root) = (d.join("app"), d.join("g/inbox"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    let g = |args: &[&str]| GitCli.correr(&repo, args).unwrap();
    let escribir = |f: &str, t: &str, m: &str| {
        std::fs::write(repo.join(f), t).unwrap();
        g(&["add", f]);
        g(&["commit", "-q", "-m", m]);
        g(&["rev-parse", "HEAD"]).trim().to_string()
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["config", "user.email", "a@b"]);
    g(&["config", "user.name", "a"]);
    escribir("a.txt", "base\n", "base");
    g(&["checkout", "-q", "-b", "limpio"]);
    let limpio = escribir("b.txt", "dev\n", "dev limpio");
    g(&["checkout", "-q", "main"]);
    g(&["checkout", "-q", "-b", "choca"]);
    let choca = escribir("a.txt", "dev\n", "dev choca");
    g(&["checkout", "-q", "main"]);
    let main = escribir("a.txt", "main\n", "main avanza");

    let e = serde_json::json!({"id": "P1", "retry_sha": limpio});
    let m = preparar(&GitCli, &C(main.clone()), &root, &repo, &e).unwrap();
    assert!(m.get(CHOQUE_MAIN).is_none(), "clean merge: {m}");
    let dir = relay_core::fs::worktrees_root(&repo).join("P1");
    let corre = |args: &[&str]| GitCli.correr(&dir, args).unwrap().trim().to_string();
    corre(&["merge-base", "--is-ancestor", &main, "HEAD"]);
    corre(&["merge-base", "--is-ancestor", &limpio, "HEAD"]);

    let e = serde_json::json!({"id": "P2", "retry_sha": choca});
    let m = preparar(&GitCli, &C(main.clone()), &root, &repo, &e).unwrap();
    assert_eq!(m[CHOQUE_MAIN], serde_json::json!(["a.txt"]), "{m}");
    let dir = relay_core::fs::worktrees_root(&repo).join("P2");
    assert_eq!(
        GitCli.correr(&dir, &["rev-parse", "HEAD"]).unwrap().trim(),
        choca,
        "the conflicting merge is aborted: the tree stays at the rescued head"
    );
    assert!(GitCli
        .correr(&dir, &["status", "--porcelain"])
        .unwrap()
        .trim()
        .is_empty());

    let nota = relay_engine_base::lanzador::prompt::primero_main(&["a.txt".to_string()]);
    assert!(
        nota.contains("a.txt") && nota.contains("git merge --no-edit origin/main"),
        "{nota}"
    );
    assert!(relay_engine_base::lanzador::prompt::primero_main(&[]).is_empty());
}
