//! NOMBRE-5-SKILL: the skill is `agent-relay` (name and installed path),
//! and a pre-rename installation migrates idempotently — the folder
//! moves, the configs naming it are rewritten, nothing else is touched.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_dist::entradas::JS_LOADER;
use relay_dist::skill::{
    migrar_configs, migrar_instalacion, SKILL_CLAUDE_DIR_REL, SKILL_DIR_REL, SKILL_NAME,
};
use std::path::{Path, PathBuf};

#[test]
fn the_skill_name_and_installed_paths_are_agent_relay() {
    assert_eq!(SKILL_NAME, "agent-relay");
    assert_eq!(SKILL_DIR_REL, ".agents/skills/agent-relay");
    assert_eq!(SKILL_CLAUDE_DIR_REL, ".claude/skills/agent-relay");
    assert!(
        JS_LOADER.contains(".agents/skills/agent-relay"),
        "the loader stub points at the new dir: {JS_LOADER}"
    );
    assert!(
        !JS_LOADER.contains("scrum-kanban-agents"),
        "the loader stub no longer names the old dir: {JS_LOADER}"
    );
}

#[test]
fn migration_moves_both_old_folders_and_is_idempotent() {
    let casa = tempfile::tempdir().expect("tempdir");
    for base in [".agents/skills", ".claude/skills"] {
        let vieja = casa.path().join(base).join("scrum-kanban-agents");
        std::fs::create_dir_all(&vieja).expect("old folder");
        std::fs::write(vieja.join("marca.txt"), "installed").expect("marker");
    }
    let movidas = migrar_instalacion(casa.path()).expect("migration runs");
    assert_eq!(movidas.len(), 2, "{movidas:?}");
    for base in [".agents/skills", ".claude/skills"] {
        let nueva = casa.path().join(base).join("agent-relay");
        assert_eq!(
            std::fs::read_to_string(nueva.join("marca.txt")).expect("marker moved"),
            "installed"
        );
        assert!(!casa.path().join(base).join("scrum-kanban-agents").exists());
    }
    let segunda = migrar_instalacion(casa.path()).expect("second run");
    assert!(segunda.is_empty(), "idempotent: {segunda:?}");
}

#[test]
fn migration_repoints_a_link_between_the_old_bases() {
    #[cfg(unix)]
    {
        let casa = tempfile::tempdir().expect("tempdir");
        let vieja_claude = casa.path().join(".claude/skills/scrum-kanban-agents");
        std::fs::create_dir_all(&vieja_claude).expect("old claude folder");
        std::fs::write(vieja_claude.join("marca.txt"), "installed").expect("marker");
        let vieja_agents = casa.path().join(".agents/skills/scrum-kanban-agents");
        std::fs::create_dir_all(vieja_agents.parent().expect("parent")).expect("agents base");
        std::os::unix::fs::symlink(&vieja_claude, &vieja_agents).expect("link");
        let movidas = migrar_instalacion(casa.path()).expect("migration runs");
        assert_eq!(movidas.len(), 2, "{movidas:?}");
        let nueva_agents = casa.path().join(".agents/skills/agent-relay");
        let nueva_claude = casa.path().join(".claude/skills/agent-relay");
        assert_eq!(
            std::fs::read_to_string(nueva_agents.join("marca.txt")).expect("link resolves"),
            "installed"
        );
        assert_eq!(
            std::fs::read_link(&nueva_agents).expect("link kept"),
            nueva_claude
        );
        assert!(migrar_instalacion(casa.path())
            .expect("second run")
            .is_empty());
    }
    #[cfg(not(unix))]
    {
        let _ = Path::new("");
    }
}

#[test]
fn migration_leaves_both_folders_when_the_new_one_exists() {
    let casa = tempfile::tempdir().expect("tempdir");
    let base = casa.path().join(".agents/skills");
    let vieja = base.join("scrum-kanban-agents");
    let nueva = base.join("agent-relay");
    std::fs::create_dir_all(&vieja).expect("old folder");
    std::fs::create_dir_all(&nueva).expect("new folder");
    std::fs::write(vieja.join("marca.txt"), "old").expect("old marker");
    std::fs::write(nueva.join("marca.txt"), "new").expect("new marker");
    let movidas = migrar_instalacion(casa.path()).expect("migration runs");
    assert!(movidas.is_empty(), "{movidas:?}");
    assert_eq!(
        std::fs::read_to_string(nueva.join("marca.txt")).expect("new kept"),
        "new"
    );
    assert_eq!(
        std::fs::read_to_string(vieja.join("marca.txt")).expect("old kept"),
        "old"
    );
}

fn escribir(ruta: &Path, texto: &str) {
    std::fs::create_dir_all(ruta.parent().expect("parent")).expect("parent dir");
    std::fs::write(ruta, texto).expect("writes");
}

#[test]
fn config_migration_rewrites_only_the_known_config_files() {
    let proyecto = tempfile::tempdir().expect("tempdir");
    let root: PathBuf = proyecto.path().to_path_buf();
    let settings = root.join(".claude/settings.local.json");
    escribir(
        &settings,
        "{\"env\": {\"AGENT_RELAY_RELAY\": \"[\\\"/h/.agents/skills/scrum-kanban-agents/bin/relay\\\"]\"}, \
         \"extraKnownMarketplaces\": {\"agent-relay\": {\"source\": {\"source\": \"directory\", \"path\": \"/h/.claude/skills/scrum-kanban-agents\"}}}, \"OTRA\": \"1\"}",
    );
    let loader = root.join(".opencode/lib/scrum.js");
    escribir(
        &loader,
        "const skill = join(homedir(), \".agents/skills/scrum-kanban-agents\");\n",
    );
    let notas = root.join("notas.txt");
    escribir(&notas, "ver ~/.agents/skills/scrum-kanban-agents\n");
    let en_git = root.join(".git/settings.json");
    escribir(
        &en_git,
        "{\"path\": \"/h/.agents/skills/scrum-kanban-agents\"}",
    );

    let tocados = migrar_configs(&root).expect("config migration runs");
    assert_eq!(tocados, 2, "settings + loader");
    let settings_texto = std::fs::read_to_string(&settings).expect("settings");
    assert!(
        settings_texto.contains("/h/.agents/skills/agent-relay/bin/relay"),
        "{settings_texto}"
    );
    assert!(
        settings_texto.contains("\"/h/.claude/skills/agent-relay\""),
        "{settings_texto}"
    );
    assert!(
        settings_texto.contains("\"OTRA\": \"1\""),
        "{settings_texto}"
    );
    let loader_texto = std::fs::read_to_string(&loader).expect("loader");
    assert!(
        loader_texto.contains(".agents/skills/agent-relay"),
        "{loader_texto}"
    );
    assert!(
        std::fs::read_to_string(&notas)
            .expect("notes")
            .contains("scrum-kanban-agents"),
        "unrelated files keep their bytes"
    );
    assert!(
        std::fs::read_to_string(&en_git)
            .expect("git dir")
            .contains("scrum-kanban-agents"),
        ".git is never walked"
    );
    assert_eq!(migrar_configs(&root).expect("second run"), 0, "idempotent");
}
