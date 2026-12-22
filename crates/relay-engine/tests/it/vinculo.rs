//! `vinculo` fails closed naming the broken config (CHECKOUT-TRAS-MERGE-MANO).
//!
//! An unreadable config loses the declared gestion and used to fall through
//! to `el buzón no corresponde al proyecto explícito`; now the error names
//! the broken file. The mismatch error still fires on a readable config.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use relay_engine_base::lanzamiento::vinculo;
use relay_git::arbol::FalsoGit;
use std::path::{Path, PathBuf};

/// Env overrides that would shadow the config under test; restored on drop.
struct CleanEnv {
    gestion: Option<String>,
    agent_relay_gestion: Option<String>,
}

impl CleanEnv {
    fn hold() -> Self {
        let guard = Self {
            gestion: std::env::var("GESTION").ok(),
            agent_relay_gestion: std::env::var("AGENT_RELAY_GESTION").ok(),
        };
        unsafe {
            std::env::set_var("GESTION", "");
            std::env::set_var("AGENT_RELAY_GESTION", "");
        }
        guard
    }
}

impl Drop for CleanEnv {
    fn drop(&mut self) {
        unsafe {
            match &self.gestion {
                Some(v) => std::env::set_var("GESTION", v),
                None => std::env::remove_var("GESTION"),
            }
            match &self.agent_relay_gestion {
                Some(v) => std::env::set_var("AGENT_RELAY_GESTION", v),
                None => std::env::remove_var("AGENT_RELAY_GESTION"),
            }
        }
    }
}

fn layout(config: Option<&str>) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let base = tempfile::tempdir().expect("tempdir");
    let project = base.path().join("app");
    let gestion = base.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).expect("config dir");
    std::fs::create_dir_all(&inbox).expect("inbox dir");
    if let Some(body) = config {
        std::fs::write(project.join(".agent-relay/proyecto.toml"), body).expect("config");
    }
    (base, project, inbox)
}

fn git_for(project: &Path) -> FalsoGit {
    let top = project.to_string_lossy().into_owned();
    FalsoGit::default()
        .con("rev-parse --show-toplevel", Ok(&top))
        .con(
            "worktree list --porcelain",
            Ok(&format!("worktree {top}\nbranch refs/heads/main\n")),
        )
}

/// A broken `proyecto.toml` errors naming it, never as an inbox mismatch.
#[test]
fn unreadable_config_errors_naming_the_file() {
    let _env = CleanEnv::hold();
    let (_base, project, inbox) = layout(Some("esto no es toml [[[\n"));
    let err = vinculo(&inbox, &project, &git_for(&project)).expect_err("broken config refuses");
    assert!(err.contains("proyecto.toml"), "{err}");
    assert!(!err.contains("no corresponde"), "{err}");
}

/// A broken role entry also names the config file.
#[test]
fn invalid_role_errors_naming_the_file() {
    let _env = CleanEnv::hold();
    let (_base, project, inbox) = layout(Some("[roles.po]\nbuzon = \"\"\n"));
    let err = vinculo(&inbox, &project, &git_for(&project)).expect_err("bad role refuses");
    assert!(err.contains("proyecto.toml"), "{err}");
    assert!(!err.contains("no corresponde"), "{err}");
}

/// A readable config with the declared gestion still links.
#[test]
fn readable_config_with_matching_inbox_links() {
    let _env = CleanEnv::hold();
    let (_base, project, inbox) = layout(None);
    let gestion = inbox.parent().expect("gestion");
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = {}\n",
            relay_core::testkit::repo::quoted_path(gestion)
        ),
    )
    .expect("config");
    let linked = vinculo(&inbox, &project, &git_for(&project)).expect("matching inbox links");
    assert_eq!(
        linked,
        relay_core::fs::canonical(&project).expect("canonical")
    );
}

/// A readable config pointing elsewhere keeps the mismatch error.
#[test]
fn readable_config_with_foreign_inbox_mismatches() {
    let _env = CleanEnv::hold();
    let (_base, project, inbox) = layout(Some("gestion = \"/otra/gestion\"\n"));
    let err = vinculo(&inbox, &project, &git_for(&project)).expect_err("foreign inbox refuses");
    assert!(
        err.contains("el buzón no corresponde al proyecto explícito"),
        "{err}"
    );
}
