//! RELANZAR-MOTIVO: `relay inbox lanzar --retry` refuses without a closed
//! `--causa`, with the exact usage. The usage refusal needs no mailbox
//! fixture; reaching the cause gate does (RUTA-NO-ES-BUZON: the entry
//! chokepoint only accepts mailboxes, so the gate tests provision one).
#![allow(clippy::unwrap_used, clippy::expect_used)]

fn relay(args: &[&str]) -> (i32, String, String) {
    match relay_core::testkit::bin::relay!().args(args).output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

/// A provisioned mailbox: the retry tests must pass the inbox chokepoint
/// to reach the cause gate.
fn buzon() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".relay")).unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    (dir, root)
}

/// One launchable world: app project whose `local.toml` points at the
/// mailbox, a prompt file and an empty skill dir (no installed binary, so
/// the CLI fires no consumer).
fn mundo() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    mundo_con("")
}

/// Same world, with `proyecto.toml` content for the app project (the
/// suite-warning tests declare `gate`/`gate_entrega` there).
fn mundo_con(
    proyecto_toml: &str,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let dir = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(dir.path()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(root.join(".relay")).unwrap();
    let project = base.join("app");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::write(
        project.join(".agent-relay/local.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(project.join(".agent-relay/proyecto.toml"), proyecto_toml).unwrap();
    let prompt = gestion.join("T-1.md");
    std::fs::write(&prompt, "TO: dev T-1\n").unwrap();
    let skill = base.join("skill-vacia");
    std::fs::create_dir_all(&skill).unwrap();
    // El mundo queda vigilado en la casa del testkit: entrada válida en el
    // registro y motor.pid vivo (este proceso). Sin binario en la skill
    // vacía, `inbox lanzar` solo sale 0 vigilado (PUE-4).
    let casa = relay_core::testkit::bin::test_home();
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            project.display(),
            gestion.display()
        ),
    )
    .unwrap();
    std::fs::write(casa.join("motor.pid"), std::process::id().to_string()).unwrap();
    (dir, project, root, prompt, skill)
}

/// LANZAR-SIN-PM: `inbox lanzar` no longer needs `--pm`; without it the
/// request is queued and the id printed.
#[test]
fn lanzar_without_pm_enqueues_the_request() {
    let (_dir, project, root, prompt, skill) = mundo();
    let (root_s, project_s, prompt_s) = (
        root.to_string_lossy().into_owned(),
        project.to_string_lossy().into_owned(),
        prompt.to_string_lossy().into_owned(),
    );
    let out = relay_core::testkit::bin::relay!()
        .env("AGENT_RELAY_SKILL", &skill)
        .args([
            "inbox", "lanzar", &root_s, "--ticket", "T-1", "--prompt", &prompt_s, "--repo",
            &project_s,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(!id.is_empty(), "prints the request id");
    assert!(id.starts_with("T-1--"), "{id}");
}

/// DEPENDIENTE-SE-LANZA-SOLO: an order whose predecessor is open is queued
/// (never refused); the launcher resolves the wait.
#[test]
fn lanzar_with_an_open_predecessor_queues_instead_of_refusing() {
    let (_dir, project, root, prompt, skill) = mundo();
    let gestion = root.parent().unwrap();
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::write(
        epic.join("STATUS.md"),
        "| Ticket | PM | Depende | Estado | Nota | Archivo | Actualizado |\n\
         |---|---|---|---|---|---|---|\n\
         | A primero | PM-x | — | pending 2026-12-20 | — | epic-x/tickets/A.md | 2026-12-20 |\n\
         | T-1 después | PM-x | depende: A | pending 2026-12-20 | — | epic-x/tickets/T-1.md | 2026-12-20 |\n",
    )
    .unwrap();
    for t in ["A", "T-1"] {
        std::fs::write(epic.join(format!("tickets/{t}.md")), format!("# {t}\n")).unwrap();
    }
    let out = relay_core::testkit::bin::relay!()
        .env("AGENT_RELAY_SKILL", &skill)
        .args([
            "inbox",
            "lanzar",
            root.to_str().unwrap(),
            "--ticket",
            "T-1",
            "--prompt",
            prompt.to_str().unwrap(),
            "--repo",
            project.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("T-1--"), "prints the request id: {stdout}");
}

/// LANZAR-SIN-PM: `--pm` is still accepted one stage, ignored with a
/// deprecation notice (ROLES-SIN-PREFIJO-PM deletes it).
#[test]
fn pm_is_accepted_and_ignored_with_a_deprecation_notice() {
    let (_dir, project, root, prompt, skill) = mundo();
    let (root_s, project_s, prompt_s) = (
        root.to_string_lossy().into_owned(),
        project.to_string_lossy().into_owned(),
        prompt.to_string_lossy().into_owned(),
    );
    let out = relay_core::testkit::bin::relay!()
        .env("AGENT_RELAY_SKILL", &skill)
        .args([
            "inbox", "lanzar", &root_s, "--pm", "PM-x", "--ticket", "T-1", "--prompt", &prompt_s,
            "--repo", &project_s,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("obsoleto"), "{err}");
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(!id.contains("PM-x"), "the pm is ignored: {id}");
}

/// The exact usage refusing a retry without a closed cause (RETRY-CAUSA-REVISION:
/// the retry accepts the review list).
const RETRY_USAGE: &str = "usage: relay inbox lanzar ROOT --ticket T --prompt P [--from X] [--repo R] [--harness H] [--modelo M] [--retry [SHA] --causa {rojo-dev|alcance-partido|sin-sesion|sin-avance|bug-flujo|choque-pr|premisa-falsa|revision-alcance|revision-calidad}]";

#[test]
fn retry_without_a_cause_refuses_with_the_exact_usage() {
    // No causa: the previous request's `Devuelto` cause is inherited inside
    // `encolar`, whose refusal is the exact usage.
    let (_dir, root) = buzon();
    let (code, _, err) = relay(&[
        "inbox",
        "lanzar",
        &root,
        "--ticket",
        "T-1",
        "--prompt",
        "/tmp/lejos.md",
        "--retry",
    ]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(err.trim(), RETRY_USAGE, "{err}");
}

#[test]
fn retry_with_a_free_text_cause_refuses_with_the_exact_usage() {
    for raw in ["ya no", "Rojo-dev", ""] {
        let (code, _, err) = relay(&[
            "inbox",
            "lanzar",
            "/tmp/lejos",
            "--ticket",
            "T-1",
            "--prompt",
            "/tmp/lejos.md",
            "--retry",
            "--causa",
            raw,
        ]);
        assert_eq!(code, 2, "{raw:?}: {err}");
        assert_eq!(err.trim(), RETRY_USAGE, "{raw:?}: {err}");
    }
}

#[test]
fn a_cause_without_retry_refuses_with_the_exact_usage() {
    let (code, _, err) = relay(&[
        "inbox",
        "lanzar",
        "/tmp/lejos",
        "--ticket",
        "T-1",
        "--prompt",
        "/tmp/lejos.md",
        "--causa",
        "bug-flujo",
    ]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(err.trim(), RETRY_USAGE, "{err}");
}

#[test]
fn retry_with_a_closed_cause_passes_the_cause_gate() {
    // The prompt file does not exist, so the launch fails later: anything
    // but the usage proves the closed cause was accepted.
    let (_dir, root) = buzon();
    let (code, _, err) = relay(&[
        "inbox",
        "lanzar",
        &root,
        "--ticket",
        "T-1",
        "--prompt",
        "/definitely/not/here.md",
        "--retry",
        "--causa",
        "bug-flujo",
    ]);
    assert_eq!(code, 2, "{err}");
    assert!(
        !err.contains(RETRY_USAGE),
        "a closed cause passes the cause gate: {err}"
    );
    assert!(err.contains("prompt not found"), "{err}");
}

#[test]
fn retry_with_a_revision_cause_passes_the_cause_gate() {
    // RETRY-CAUSA-REVISION: rework after a `devuelve` relaunches with its
    // real cause. Same shape as above: only the gate is under test.
    let (_dir, root) = buzon();
    let (code, _, err) = relay(&[
        "inbox",
        "lanzar",
        &root,
        "--ticket",
        "T-1",
        "--prompt",
        "/definitely/not/here.md",
        "--retry",
        "--causa",
        "revision-calidad",
    ]);
    assert_eq!(code, 2, "{err}");
    assert!(
        !err.contains(RETRY_USAGE),
        "a revision cause passes the cause gate: {err}"
    );
    assert!(err.contains("prompt not found"), "{err}");
}

/// AVISO-PROMPT-SUITE-COMPLETA: one launch of a world whose project
/// declares `proyecto_toml` and whose prompt text is `prompt`; returns
/// (exit code, stdout, stderr).
fn lanzar_con_prompt(proyecto_toml: &str, prompt: &str) -> (i32, String, String) {
    let (_dir, project, root, prompt_path, skill) = mundo_con(proyecto_toml);
    std::fs::write(&prompt_path, prompt).unwrap();
    let out = relay_core::testkit::bin::relay!()
        .env("AGENT_RELAY_SKILL", &skill)
        .args([
            "inbox",
            "lanzar",
            root.to_str().unwrap(),
            "--ticket",
            "T-1",
            "--prompt",
            prompt_path.to_str().unwrap(),
            "--repo",
            project.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Points 1, 2 and 5: a prompt naming the declared `gate` command warns
/// on stderr naming it and says to run only the affected modules, and
/// the request is still queued with exit 0.
#[test]
fn lanzar_avisa_si_el_prompt_pide_el_comando_de_gate_y_encola_igual() {
    let (code, stdout, err) = lanzar_con_prompt(
        "gate = [\"cargo nextest run --workspace\"]\n",
        "TO: dev T-1\ncorre cargo nextest run --workspace completo\n",
    );
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("cargo nextest run --workspace"), "{err}");
    assert!(err.contains("solo lo afectado"), "{err}");
    assert!(
        stdout.trim().starts_with("T-1--"),
        "the request is queued anyway: {stdout}"
    );
}

/// Point 3: saying «no corras la suite completa» without the declared
/// command does not warn.
#[test]
fn lanzar_no_avisa_con_la_frase_sin_el_comando_de_gate() {
    let (code, stdout, err) = lanzar_con_prompt(
        "gate = [\"cargo nextest run --workspace\"]\n",
        "TO: dev T-1\nno corras la suite completa; solo lo afectado\n",
    );
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("cargo nextest run --workspace"), "{err}");
    assert!(stdout.trim().starts_with("T-1--"), "{stdout}");
}

/// Point 4: a command declared in both `gate` and `gate_entrega` is one
/// the dev may run, so asking for it does not warn.
#[test]
fn lanzar_no_avisa_si_el_comando_tambien_esta_en_gate_entrega() {
    let (code, _stdout, err) = lanzar_con_prompt(
        "gate = [\"cargo nextest run --workspace\"]\ngate_entrega = [\"cargo nextest run --workspace\"]\n",
        "TO: dev T-1\ncorre cargo nextest run --workspace\n",
    );
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("cargo nextest run --workspace"), "{err}");
}

/// A project without `gate` declares nothing to warn about.
#[test]
fn lanzar_no_avisa_con_un_proyecto_sin_gate() {
    let (code, _stdout, err) =
        lanzar_con_prompt("", "TO: dev T-1\ncorre cargo nextest run --workspace\n");
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("cargo nextest run --workspace"), "{err}");
}
