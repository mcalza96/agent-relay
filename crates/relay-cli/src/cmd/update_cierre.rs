//! The one close of `relay update` after the new binary is in place,
//! shared by the package path ([`super::dist_update`]: updated,
//! already up to date, rolled back) and the clone path
//! ([`super::clone_update`]): project entries, the Claude plugin
//! copies and the motor, then the summary.

use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};
use relay_dist::update;

use crate::dist_update::casa_registro;

/// Runs the installed binary as a child (`<skill>/bin/relay ...`),
/// never in this process: after the swap this process is the old
/// program, and on Linux `/proc/self/exe` still resolves into
/// `<skill>.anterior`, so only the child writes the new entries.
/// `RELAY_REPO` is not inherited.
fn corre_instalado(skill: &Path, args: &[&str]) -> i32 {
    let binario = relay_core::fs::ruta_programa_instalado(skill);
    match std::process::Command::new(&binario)
        .args(args)
        .env_remove("RELAY_REPO")
        .status()
    {
        Ok(estado) => estado.code().unwrap_or(1),
        Err(e) => {
            eprintln!("update: cannot run {} ({e})", binario.display());
            1
        }
    }
}

/// Outcome of refreshing the registered projects' entries: the ones
/// whose `relay install` failed, and the registered repos that no
/// longer exist (named in the summary, never recreated).
pub(crate) struct Refresco {
    pub fallos: Vec<String>,
    pub ausentes: Vec<String>,
}

/// Refreshes every registered project's entries through the installed
/// binary's one `relay install` path; a failing project is named and
/// skipped, the rest still run (UPDATE-COMPLETO point 2). A registered
/// repo whose folder is gone is not touched at all: `relay install`
/// would recreate it, so it is only named as `ausente`.
pub(crate) fn refresca_entradas(skill: &Path, reg: &relay_config::Registro) -> Refresco {
    let mut refresco = Refresco {
        fallos: Vec::new(),
        ausentes: Vec::new(),
    };
    let mut vistos: Vec<String> = Vec::new();
    for entrada in reg.lista() {
        if entrada.repo.is_empty() || vistos.contains(&entrada.repo) {
            continue;
        }
        vistos.push(entrada.repo.clone());
        if !Path::new(&entrada.repo).exists() {
            refresco.ausentes.push(entrada.repo.clone());
            continue;
        }
        if corre_instalado(skill, &["install", "--repo", &entrada.repo]) != 0 {
            refresco.fallos.push(entrada.repo.clone());
        }
    }
    refresco
}

/// Reloads the motor service through the one install function
/// (MOTOR-INSTALAR-RECARGA) when this machine has it installed; a
/// machine without the service has nothing to restart (`Ok(false)`).
pub(crate) fn reinicia_motor(skill: &Path) -> Result<bool, String> {
    use relay_engine_base::instalacion;
    let home = PathBuf::from(Sistema.var("HOME").unwrap_or_default());
    let binario = relay_core::fs::ruta_programa_instalado(skill);
    let spec = instalacion::motor_spec(
        &binario.to_string_lossy(),
        &casa_registro().to_string_lossy(),
        &Sistema.var("PATH").unwrap_or_default(),
        &instalacion::self_hosted_para_instalar(
            &home,
            Sistema.var("AGENT_RELAY_SELF_HOSTED").as_deref(),
        ),
    );
    let instalado = {
        #[cfg(target_os = "macos")]
        {
            instalacion::agents_dir(&home)
                .join(format!("{}.plist", spec.label))
                .is_file()
        }
        #[cfg(target_os = "linux")]
        {
            instalacion::systemd_unit_path(&home, &spec).is_file()
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = &spec;
            true
        }
    };
    if !instalado {
        println!("motor: service not installed on this machine; skipping restart");
        return Ok(false);
    }
    // The installed binary reloads its own service as a child; this
    // process is the old program after the swap (see corre_instalado).
    if corre_instalado(skill, &["motor", "instalar"]) != 0 {
        return Err("motor service reload failed".to_string());
    }
    Ok(true)
}

/// Everything after the new binary is in place, the one close shared
/// by the package path (updated, already up to date, rolled back) and
/// the clone path: project entries, the Claude plugin copies and the
/// motor, then the summary. `detalle_version` only names where the
/// version came from (a release, the previous package, a commit), so
/// this close depends on no caller's result type. A step that failed
/// is named with the command that finishes it, and the exit code is 1;
/// a registered repo that no longer exists is named in the summary
/// (to be removed from `proyectos.toml`) without failing anything.
pub(crate) fn finish(
    skill: &Path,
    projects: &relay_config::Registro,
    detalle_version: &str,
) -> i32 {
    let mut pending: Vec<String> = Vec::new();

    let refresco = refresca_entradas(skill, projects);
    for project in &refresco.fallos {
        pending.push(format!(
            "refresh the entries of {project}: relay install --repo {}",
            relay_core::citar(project)
        ));
    }

    let moved = crate::skill_al_dia::plugin_claude::update_installed_in(skill);
    let stale = crate::skill_al_dia::plugin_claude::estado_plugin(
        skill,
        crate::skill_al_dia::plugin_claude::installed_file().as_deref(),
    );
    if let Some(stale) = &stale {
        pending.push(format!("update the buzon-relay plugin: {stale}"));
    }

    // The download or build takes a while: a merge may have started
    // meanwhile, and the restart would cut it.
    let motor = if crate::skill_al_dia::origen::merge_locked() {
        pending.push("restart the motor when the merge ends: relay motor instalar".to_string());
        "not restarted, a merge is in course"
    } else {
        match reinicia_motor(skill) {
            Ok(true) => "restarted",
            Ok(false) => "not installed on this machine",
            Err(detalle) => {
                pending.push(format!("{detalle}: relay motor instalar"));
                "NOT restarted"
            }
        }
    };

    let version = update::version_instalada(skill);
    println!("\nupdate: summary of {}", skill.display());
    if detalle_version.is_empty() {
        println!("  version:  {}", version.as_deref().unwrap_or("unknown"));
    } else {
        println!(
            "  version:  {} ({detalle_version})",
            version.as_deref().unwrap_or("unknown")
        );
    }
    println!(
        "  projects: {}",
        if refresco.fallos.is_empty() {
            "entries refreshed".to_string()
        } else {
            format!("NOT refreshed: {}", refresco.fallos.join(", "))
        }
    );
    for ausente in &refresco.ausentes {
        println!(
            "  missing:  {ausente} is registered but no longer exists; \
             remove it from proyectos.toml"
        );
    }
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
