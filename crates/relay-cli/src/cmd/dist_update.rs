//! `relay update` / `relay dist update` runner (UPDATE-COMPLETO).
//!
//! Split out of [`super::dist`] by the 400-line cap: whole-package
//! update orchestration (target resolution, merge-lock gate, entry
//! refresh through the one `relay install` path, motor reload through
//! the one install function). The pure swap lives in
//! `relay_dist::update`.

use relay_core::entorno::{exe_real, Entorno, Sistema};
use relay_dist::update;
use std::path::{Path, PathBuf};

use crate::args::flag_present as tiene;
use crate::args::tomar as valor;
use crate::dist::{falla, releases_de};

/// Implicit update target: the installed skill holding the running
/// binary. A binary built inside a dev checkout is never a target
/// (UPDATE-COMPLETO point 5: `skill_al_dia` keeps clones current).
fn skill_implicita() -> Result<PathBuf, String> {
    let exe = exe_real().ok_or_else(|| {
        "cannot locate the running binary; pass --destino DIR with the installed skill".to_string()
    })?;
    for anc in exe.ancestors() {
        if crate::raiz::es_checkout_dev(anc) {
            return Err(format!(
                "running from a development clone ({}); `relay update` does not \
                 touch it: skill_al_dia / git pull keeps it current",
                anc.display()
            ));
        }
        if anc.join("SKILL.md").is_file() && anc.join("bin").join("relay").is_file() {
            return Ok(anc.to_path_buf());
        }
    }
    Err("no installed skill around the running binary; pass --destino DIR".to_string())
}

/// `--destino` names the installed skill folder (or, for old habits,
/// its `bin/relay` file); without it the running binary's skill is used.
fn skill_destino(args: &[String]) -> Result<PathBuf, String> {
    let Some(destino) = valor(args, "--destino") else {
        return skill_implicita();
    };
    let ruta = PathBuf::from(&destino);
    if ruta.is_dir() {
        return Ok(ruta);
    }
    let es_bin_relay = ruta.file_name().is_some_and(|n| n == "relay")
        && ruta
            .parent()
            .and_then(|b| b.file_name())
            .is_some_and(|n| n == "bin");
    if es_bin_relay {
        if let Some(skill) = ruta.parent().and_then(|b| b.parent()) {
            return Ok(skill.to_path_buf());
        }
    }
    Err(format!(
        "--destino {destino} is neither an installed skill folder nor its bin/relay"
    ))
}

/// Machine registry dir (`AGENT_RELAY_DIR` or `~/.agent-relay`).
fn casa_registro() -> PathBuf {
    relay_core::entorno::agent_relay_dir().unwrap_or_else(|| PathBuf::from(".agent-relay"))
}

/// Registered projects (`proyectos.toml`), empty when none is recorded.
fn registro() -> relay_config::Registro {
    relay_config::leer_registro(&casa_registro().join("proyectos.toml")).unwrap_or_default()
}

/// Newest `eventos.db` schema version across the registered projects,
/// read through the store owner without migrating (rollback gate).
fn version_db_registrada(reg: &relay_config::Registro) -> Option<i64> {
    reg.lista()
        .iter()
        .filter_map(|e| {
            let db = relay_log::ruta_db(&Path::new(&e.gestion).join("inbox"));
            relay_log::version_esquema_en(&db)
        })
        .max()
}

/// Refreshes every registered project's entries through the one
/// `relay install` path; a failing project is named and skipped, the
/// rest still run (UPDATE-COMPLETO point 2).
fn refresca_entradas(reg: &relay_config::Registro) -> Vec<String> {
    let mut fallos: Vec<String> = Vec::new();
    let mut vistos: Vec<String> = Vec::new();
    for entrada in reg.lista() {
        if entrada.repo.is_empty() || vistos.contains(&entrada.repo) {
            continue;
        }
        vistos.push(entrada.repo.clone());
        let codigo = crate::dist::install_cli(&["--repo".to_string(), entrada.repo.clone()]);
        if codigo != 0 {
            fallos.push(entrada.repo.clone());
        }
    }
    fallos
}

/// Reloads the motor service through the one install function
/// (MOTOR-INSTALAR-RECARGA) when this machine has it installed; a
/// machine without the service has nothing to restart.
fn reinicia_motor(skill: &Path) -> Result<(), String> {
    use relay_engine_base::instalacion;
    let home = PathBuf::from(Sistema.var("HOME").unwrap_or_default());
    let binario = skill.join("bin").join("relay");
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
            true
        }
    };
    if !instalado {
        println!("motor: service not installed on this machine; skipping restart");
        return Ok(());
    }
    if crate::motor_install::execute(&spec, false) != 0 {
        return Err("motor service reload failed".to_string());
    }
    Ok(())
}

/// `relay dist update [--destino RUTA] [--releases R] [--rollback] [--check]`.
///
/// Whole-package update (UPDATE-COMPLETO): public download without
/// `gh` or token, digest verified, installed folder swapped whole,
/// registered projects' entries refreshed through `relay install`,
/// motor reloaded through the install function. A merge in course
/// (the merge queue lock, owner `skill_al_dia::origen::merge_locked`)
/// stops everything before any change. `--check` only compares
/// versions. The API root pin (`AGENT_RELAY_RELEASES_API`) exists so
/// tests can serve a fake release locally, like `RELAY_REPO`.
pub(crate) fn update_cli(args: &[String]) -> i32 {
    const PROG: &str = "relay dist update";
    let skill = match skill_destino(args) {
        Ok(skill) => skill,
        Err(detalle) => return falla(PROG, &detalle),
    };
    let forge = relay_dist::forge_cli::ForgeCli::con_path(Sistema.var("PATH").unwrap_or_default());
    let releases = releases_de(args);
    let api = Sistema
        .var("AGENT_RELAY_RELEASES_API")
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| update::API.to_string());
    if tiene(args, "--rollback") {
        if crate::skill_al_dia::origen::merge_locked() {
            return falla(
                PROG,
                "a merge is in course; not interrupting it, nothing changed",
            );
        }
        let version_db = version_db_registrada(&registro());
        return match update::restaura(&skill, version_db) {
            Ok(()) => {
                println!(
                    "rollback: {} is the previous package again",
                    skill.display()
                );
                match reinicia_motor(&skill) {
                    Ok(()) => 0,
                    Err(detalle) => falla(PROG, &detalle),
                }
            }
            Err(e) => falla(PROG, &e.to_string()),
        };
    }
    if tiene(args, "--check") {
        let instalada = update::version_instalada(&skill);
        return match update::comprueba(&forge, &releases, &api, instalada.as_deref()) {
            Ok(chequeo) => {
                println!(
                    "update: installed {}, latest {} ({}); {}",
                    chequeo.instalada.as_deref().unwrap_or("unknown"),
                    chequeo.disponible,
                    chequeo.tag,
                    if chequeo.al_dia {
                        "up to date"
                    } else {
                        "update available"
                    }
                );
                0
            }
            Err(detalle) => falla(PROG, &detalle),
        };
    }
    if crate::skill_al_dia::origen::merge_locked() {
        return falla(
            PROG,
            "a merge is in course; not interrupting it, nothing changed",
        );
    }
    match update::actualiza(
        &forge,
        &releases,
        &api,
        &skill,
        Some(relay_log::esquema::VERSION_ESQUEMA),
    ) {
        Ok(update::ResultadoActualizacion::AlDia { version }) => {
            println!(
                "update: {} is already up to date ({version})",
                skill.display()
            );
            0
        }
        Ok(update::ResultadoActualizacion::Actualizado(informe)) => {
            println!(
                "update: {} is now {} ({})",
                skill.display(),
                informe.tag,
                informe.version
            );
            if let Some(anterior) = &informe.anterior {
                println!("update: previous package kept at {}", anterior.display());
            }
            let fallos = refresca_entradas(&registro());
            if !fallos.is_empty() {
                eprintln!("update: entry refresh failed for: {}", fallos.join(", "));
            }
            let motor_ok = match reinicia_motor(&skill) {
                Ok(()) => true,
                Err(detalle) => {
                    eprintln!("update: {detalle}");
                    false
                }
            };
            if fallos.is_empty() && motor_ok {
                0
            } else {
                1
            }
        }
        Err(detalle) => falla(PROG, &detalle),
    }
}
