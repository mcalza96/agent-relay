//! `relay update` when the installed skill is a git clone: the whole update
//! in one command, with a summary of what was done and what is left by hand.
//! The package path stays in [`super::dist_update`].

use std::path::Path;

use crate::args::flag_present;
use crate::dist::falla;
use crate::skill_al_dia::{clone, origen::merge_locked};
use relay_core::texto::corto;

const PROG: &str = "relay update";

/// Whether `skill` is a git clone of the program, updated from its sources.
pub(crate) fn is_clone(skill: &Path) -> bool {
    skill.join(".git").exists() && crate::raiz::es_checkout_dev(skill)
}

/// Updates, compares (`--check`) or refuses (`--rollback`) the clone at
/// `skill`; returns the exit code.
pub(crate) fn run(args: &[String], skill: &Path, projects: &relay_config::Registro) -> i32 {
    if flag_present(args, "--rollback") {
        return falla(
            PROG,
            &format!(
                "{} is a git clone and keeps no previous package to roll back to; \
                 nothing changed",
                skill.display()
            ),
        );
    }
    if flag_present(args, "--check") {
        return check(skill);
    }
    if cfg!(windows) {
        return falla(
            PROG,
            "on Windows a running program cannot replace itself, so a clone is not \
             updated in place; nothing changed. Move the clone aside and use the \
             package install: irm https://github.com/mcalza96/agent-relay/releases/\
             latest/download/install.ps1 | iex",
        );
    }
    if merge_locked() {
        return falla(
            PROG,
            "a merge is in course; not interrupting it, nothing changed",
        );
    }
    match clone::update(skill) {
        Ok(advance) => {
            let detalle = format!(
                "commit {}, {}",
                corto(&advance.to),
                if advance.from == advance.to {
                    "the clone was already there".to_string()
                } else {
                    format!("was at {}", corto(&advance.from))
                }
            );
            crate::update_cierre::finish(skill, projects, &detalle)
        }
        Err(detail) => falla(PROG, &detail),
    }
}

/// `--check`: the commit the binary was built from against the remote main.
fn check(skill: &Path) -> i32 {
    match clone::heads(skill) {
        Ok((built, remote)) => {
            let current = built.as_deref() == Some(remote.as_str());
            println!(
                "update: clone {}: bin/relay built from {}, origin/main is {}; {}",
                skill.display(),
                built.as_deref().map_or("an unknown commit", corto),
                corto(&remote),
                if current {
                    "up to date"
                } else {
                    "update available"
                }
            );
            0
        }
        Err(detail) => falla(PROG, &detail),
    }
}
