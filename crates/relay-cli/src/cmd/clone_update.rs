//! `relay update` when the installed skill is a git clone: the whole update
//! in one command, with a summary of what was done and what is left by hand.
//! The package path stays in [`super::dist_update`].

use std::path::Path;

use crate::args::flag_present;
use crate::dist::falla;
use crate::dist_update::{refresca_entradas, reinicia_motor};
use crate::skill_al_dia::{clone, origen::merge_locked, plugin_claude};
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
        Ok(advance) => finish(skill, projects, &advance),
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

/// Everything after the new binary is in place: plugin copies, project
/// entries and motor, then the summary. A step that failed is named with
/// the command that finishes it, and the exit code is 1.
fn finish(skill: &Path, projects: &relay_config::Registro, advance: &clone::Advance) -> i32 {
    let mut pending: Vec<String> = Vec::new();

    let failed = refresca_entradas(skill, projects);
    for project in &failed {
        pending.push(format!(
            "refresh the entries of {project}: relay install --repo {}",
            relay_core::citar(project)
        ));
    }

    let moved = plugin_claude::update_installed_in(skill);
    let stale = plugin_claude::estado_plugin(skill, plugin_claude::installed_file().as_deref());
    if let Some(stale) = &stale {
        pending.push(format!("update the buzon-relay plugin: {stale}"));
    }

    // The build takes minutes: a merge may have started meanwhile, and the
    // restart would cut it.
    let motor = if merge_locked() {
        pending.push("restart the motor when the merge ends: relay motor instalar".to_string());
        "not restarted, a merge is in course"
    } else {
        match reinicia_motor(skill) {
            Ok(true) => "restarted",
            Ok(false) => "not installed on this machine",
            Err(detail) => {
                pending.push(format!("{detail}: relay motor instalar"));
                "NOT restarted"
            }
        }
    };

    let version = relay_dist::update::version_instalada(skill);
    println!("\nupdate: summary of {}", skill.display());
    println!(
        "  version:  {} (commit {}, {})",
        version.as_deref().unwrap_or("unknown"),
        corto(&advance.to),
        if advance.from == advance.to {
            "the clone was already there".to_string()
        } else {
            format!("was at {}", corto(&advance.from))
        }
    );
    println!(
        "  projects: {}",
        if failed.is_empty() {
            "entries refreshed".to_string()
        } else {
            format!("NOT refreshed: {}", failed.join(", "))
        }
    );
    println!(
        "  plugin:   {}",
        match (&stale, &moved) {
            (Some(_), _) => "NOT up to date",
            (None, Some(notice)) => notice.as_str(),
            (None, None) => "no copy behind the skill",
        }
    );
    println!("  motor:    {motor}");
    println!("  by hand:  restart the open agent sessions, so they load the new skill and plugin");
    for step in &pending {
        println!("  PENDING:  {step}");
    }
    i32::from(!pending.is_empty())
}
