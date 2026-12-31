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
use std::sync::Mutex;

/// Serializes every test in this binary that mutates `AGENT_RELAY_SKILL` /
/// `AGENT_RELAY_DIR`: the vars are process-global, so two such tests in
/// parallel would read each other's values mid-assertion.
pub(crate) static SKILL_ENV_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn skill_env_lock() -> std::sync::MutexGuard<'static, ()> {
    SKILL_ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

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
    let _lock = skill_env_lock();
    let _env = CleanEnv::hold();
    let (_base, project, inbox) = layout(Some("esto no es toml [[[\n"));
    let err = vinculo(&inbox, &project, &git_for(&project)).expect_err("broken config refuses");
    assert!(err.contains("proyecto.toml"), "{err}");
    assert!(!err.contains("no corresponde"), "{err}");
}

/// A broken role entry also names the config file.
#[test]
fn invalid_role_errors_naming_the_file() {
    let _lock = skill_env_lock();
    let _env = CleanEnv::hold();
    let (_base, project, inbox) = layout(Some("[roles.po]\nbuzon = \"\"\n"));
    let err = vinculo(&inbox, &project, &git_for(&project)).expect_err("bad role refuses");
    assert!(err.contains("proyecto.toml"), "{err}");
    assert!(!err.contains("no corresponde"), "{err}");
}

/// A readable config with the declared gestion still links.
#[test]
fn readable_config_with_matching_inbox_links() {
    let _lock = skill_env_lock();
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

/// `AGENT_RELAY_SKILL`/`AGENT_RELAY_DIR` overrides for the skill-copy
/// checks; restored on drop.
struct SkillEnv {
    skill: Option<String>,
    dir: Option<String>,
}

impl SkillEnv {
    fn hold(skill: &Path, casa: &Path) -> Self {
        let guard = Self {
            skill: std::env::var("AGENT_RELAY_SKILL").ok(),
            dir: std::env::var("AGENT_RELAY_DIR").ok(),
        };
        unsafe {
            std::env::set_var("AGENT_RELAY_SKILL", skill);
            std::env::set_var("AGENT_RELAY_DIR", casa);
        }
        guard
    }
}

impl Drop for SkillEnv {
    fn drop(&mut self) {
        unsafe {
            match &self.skill {
                Some(v) => std::env::set_var("AGENT_RELAY_SKILL", v),
                None => std::env::remove_var("AGENT_RELAY_SKILL"),
            }
            match &self.dir {
                Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
                None => std::env::remove_var("AGENT_RELAY_DIR"),
            }
        }
    }
}

/// The skill-copy refusal text, unchanged for a real installed copy.
const SKILL_REFUSAL: &str = "es la skill instalada o un snapshot suyo, no la aplicación; \
     encola desde el checkout de la aplicación o con --repo <checkout de la aplicación>";

/// A project layout whose config declares its gestion, ready to link.
fn linked_layout() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let (base, project, inbox) = layout(None);
    let gestion = inbox.parent().expect("gestion");
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = {}\n",
            relay_core::testkit::repo::quoted_path(gestion)
        ),
    )
    .expect("config");
    (base, project, inbox)
}

/// The dev/dogfood layout: the installed skill is a symlink to the source
/// checkout. That checkout is the application, so it links — also when it
/// is named through the symlink itself (identity, not path form).
#[cfg(unix)]
#[test]
fn symlink_to_the_main_checkout_is_exempt() {
    let _lock = skill_env_lock();
    let _env = CleanEnv::hold();
    let (base, project, inbox) = linked_layout();
    let link = base.path().join("skill-link");
    std::os::unix::fs::symlink(&project, &link).expect("skill symlink");
    let _skill = SkillEnv::hold(&link, &base.path().join("casa"));
    let linked = vinculo(&inbox, &project, &git_for(&project)).expect("symlinked checkout links");
    assert_eq!(
        linked,
        relay_core::fs::canonical(&project).expect("canonical")
    );
    let via_link = vinculo(&inbox, &link, &git_for(&project)).expect("checkout via link links");
    assert_eq!(via_link, linked);
}

/// A real installed copy (a directory, not a symlink) is still refused
/// with the current message.
#[test]
fn a_real_installed_copy_is_still_refused_with_the_current_message() {
    let _lock = skill_env_lock();
    let _env = CleanEnv::hold();
    let (base, project, inbox) = layout(None);
    let _skill = SkillEnv::hold(&project, &base.path().join("casa"));
    let err = vinculo(&inbox, &project, &git_for(&project)).expect_err("real copy refuses");
    assert!(err.contains(SKILL_REFUSAL), "{err}");
}

/// A snapshot under `<machine dir>/skill` stays refused, even when the
/// installed skill symlinks to it and git would call it the main checkout:
/// the snapshot branch wins over the exemption.
#[cfg(unix)]
#[test]
fn a_snapshot_under_the_machine_dir_is_still_refused() {
    let _lock = skill_env_lock();
    let _env = CleanEnv::hold();
    let (base, _project, inbox) = layout(None);
    let casa = base.path().join("casa");
    let snapshot = casa.join("skill").join("snap-1");
    std::fs::create_dir_all(&snapshot).expect("snapshot dir");
    let link = base.path().join("skill-link");
    std::os::unix::fs::symlink(&snapshot, &link).expect("skill symlink");
    let _skill = SkillEnv::hold(&link, &casa);
    let err = vinculo(&inbox, &snapshot, &git_for(&snapshot)).expect_err("snapshot refuses");
    assert!(err.contains(SKILL_REFUSAL), "{err}");
}

/// A symlink to a subdirectory of the checkout is not the main checkout:
/// git resolves its toplevel to the parent, so no exemption.
#[cfg(unix)]
#[test]
fn a_symlink_to_a_subdirectory_is_not_exempt() {
    let _lock = skill_env_lock();
    let _env = CleanEnv::hold();
    let (base, project, inbox) = linked_layout();
    let sub = project.join("sub");
    std::fs::create_dir_all(&sub).expect("subdir");
    let link = base.path().join("skill-link");
    std::os::unix::fs::symlink(&sub, &link).expect("skill symlink");
    let _skill = SkillEnv::hold(&link, &base.path().join("casa"));
    let err = vinculo(&inbox, &sub, &git_for(&project)).expect_err("subdir refuses");
    assert!(err.contains(SKILL_REFUSAL), "{err}");
}

/// A symlink to a linked worktree is not the first worktree: no exemption.
#[cfg(unix)]
#[test]
fn a_symlink_to_a_linked_worktree_is_not_exempt() {
    let _lock = skill_env_lock();
    let _env = CleanEnv::hold();
    let (base, project, inbox) = linked_layout();
    let otro = base.path().join("app-wt");
    std::fs::create_dir_all(&otro).expect("linked worktree dir");
    let link = base.path().join("skill-link");
    std::os::unix::fs::symlink(&otro, &link).expect("skill symlink");
    let _skill = SkillEnv::hold(&link, &base.path().join("casa"));
    // Git sees `otro` as a toplevel, but the first worktree stays `project`.
    let git = FalsoGit::default()
        .con(
            "rev-parse --show-toplevel",
            Ok(&otro.to_string_lossy().into_owned()),
        )
        .con(
            "worktree list --porcelain",
            Ok(&format!(
                "worktree {}\nbranch refs/heads/main\n\nworktree {}\nbranch refs/heads/dev/x\n",
                project.display(),
                otro.display()
            )),
        );
    let err = vinculo(&inbox, &otro, &git).expect_err("linked worktree refuses");
    assert!(err.contains(SKILL_REFUSAL), "{err}");
}

/// A readable config pointing elsewhere keeps the mismatch error.
#[test]
fn readable_config_with_foreign_inbox_mismatches() {
    let _lock = skill_env_lock();
    let _env = CleanEnv::hold();
    let (_base, project, inbox) = layout(Some("gestion = \"/otra/gestion\"\n"));
    let err = vinculo(&inbox, &project, &git_for(&project)).expect_err("foreign inbox refuses");
    assert!(
        err.contains("el buzón no corresponde al proyecto explícito"),
        "{err}"
    );
}
