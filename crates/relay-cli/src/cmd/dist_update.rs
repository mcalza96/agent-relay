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
/// binary, a package folder or a git clone run through its `bin/relay`.
/// A loose build inside a checkout (`target/…`) names no target.
fn skill_implicita() -> Result<PathBuf, String> {
    let exe = exe_real().ok_or_else(|| {
        "cannot locate the running binary; pass --destino DIR with the installed skill".to_string()
    })?;
    for anc in exe.ancestors() {
        if crate::raiz::es_checkout_dev(anc) {
            let instalado = relay_core::fs::ruta_programa_instalado(anc);
            if relay_core::fs::canonical(&instalado).is_ok_and(|real| real == exe) {
                return Ok(anc.to_path_buf());
            }
            return Err(format!(
                "running a loose build inside the clone {}, not its bin/relay; nothing \
                 changed. To update that clone, build included: relay update --destino {}",
                anc.display(),
                relay_core::citar(&anc.to_string_lossy())
            ));
        }
        if anc.join("SKILL.md").is_file() && relay_core::fs::ruta_programa_instalado(anc).is_file()
        {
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
    let nombre_instalado =
        relay_core::fs::ruta_programa_instalado_para(Path::new(""), std::env::consts::OS);
    let es_bin_relay = ruta.file_name() == nombre_instalado.file_name()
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

/// Registered projects (`proyectos.toml`), empty only when the file
/// is absent; an unreadable registry refuses, naming the file.
fn registro() -> Result<relay_config::Registro, String> {
    let ruta = casa_registro().join("proyectos.toml");
    relay_config::leer_registro(&ruta)
        .map_err(|e| format!("{}: {e}; nothing changed", ruta.display()))
}

/// Newest `eventos.db` schema version across the registered projects,
/// read through the store owner without migrating (rollback gate). A
/// store that exists but cannot be read refuses, naming its file;
/// only an absent store may be skipped.
fn version_db_registrada(reg: &relay_config::Registro) -> Result<Option<i64>, String> {
    let mut mas_nueva: Option<i64> = None;
    for e in reg.lista() {
        let db = relay_log::ruta_db(&Path::new(&e.gestion).join("inbox"));
        let version = relay_log::version_esquema_en(&db)
            .map_err(|err| format!("{}: {err}; nothing changed", db.display()))?;
        if let Some(version) = version {
            mas_nueva = Some(mas_nueva.map_or(version, |prev: i64| prev.max(version)));
        }
    }
    Ok(mas_nueva)
}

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

/// Refreshes every registered project's entries through the installed
/// binary's one `relay install` path; a failing project is named and
/// skipped, the rest still run (UPDATE-COMPLETO point 2).
pub(crate) fn refresca_entradas(skill: &Path, reg: &relay_config::Registro) -> Vec<String> {
    let mut fallos: Vec<String> = Vec::new();
    let mut vistos: Vec<String> = Vec::new();
    for entrada in reg.lista() {
        if entrada.repo.is_empty() || vistos.contains(&entrada.repo) {
            continue;
        }
        vistos.push(entrada.repo.clone());
        if corre_instalado(skill, &["install", "--repo", &entrada.repo]) != 0 {
            fallos.push(entrada.repo.clone());
        }
    }
    fallos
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

/// `relay dist update [--destino RUTA] [--releases R] [--rollback] [--check]`.
///
/// Whole-package update (UPDATE-COMPLETO): public download without
/// `gh` or token, digest verified, installed folder swapped whole,
/// registered projects' entries refreshed through `relay install`,
/// motor reloaded through the install function. A merge in course
/// (the merge queue lock, owner `skill_al_dia::origen::merge_locked`)
/// stops everything before any change. `--check` only compares
/// versions. A git clone of the skill is updated from its sources instead
/// ([`crate::clone_update`]). The API root pin (`AGENT_RELAY_RELEASES_API`) exists so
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
    // An unreadable registry refuses before anything is touched,
    // on every arm; only an absent `proyectos.toml` reads as empty.
    let reg = match registro() {
        Ok(reg) => reg,
        Err(detalle) => return falla(PROG, &detalle),
    };
    if crate::clone_update::is_clone(&skill) {
        return crate::clone_update::run(args, &skill, &reg);
    }
    if tiene(args, "--rollback") {
        if crate::skill_al_dia::origen::merge_locked() {
            return falla(
                PROG,
                "a merge is in course; not interrupting it, nothing changed",
            );
        }
        let version_db = match version_db_registrada(&reg) {
            Ok(version) => version,
            Err(detalle) => return falla(PROG, &detalle),
        };
        return match update::restaura(&skill, version_db) {
            Ok(()) => {
                println!(
                    "rollback: {} is the previous package again",
                    skill.display()
                );
                let fallos = refresca_entradas(&skill, &reg);
                if !fallos.is_empty() {
                    eprintln!("update: entry refresh failed for: {}", fallos.join(", "));
                }
                let motor_ok = match reinicia_motor(&skill) {
                    Ok(_) => true,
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
    // The merge lock is re-read just before the swap (inside
    // `actualiza_con_puerta`): a merge that starts during the
    // download deletes the staged tree instead of being cut by
    // the motor restart.
    match update::actualiza_con_puerta(
        &forge,
        &releases,
        &api,
        &skill,
        Some(relay_log::esquema::VERSION_ESQUEMA),
        &|| {
            if crate::skill_al_dia::origen::merge_locked() {
                Err("a merge is in course; not interrupting it, nothing changed".to_string())
            } else {
                Ok(())
            }
        },
    ) {
        Ok(update::ResultadoActualizacion::AlDia { version }) => {
            println!(
                "update: {} is already up to date ({version})",
                skill.display()
            );
            0
        }
        Ok(update::ResultadoActualizacion::SinPaqueteEnUltima { tag, version }) => {
            let paquete = update::paquete_objetivo().unwrap_or_else(|_| "a package".to_string());
            println!(
                "update: the latest release {tag} ({version}) has no package for this \
                 system ({paquete}) yet; keeping the installed version at {}; \
                 nothing changed",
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
            let fallos = refresca_entradas(&skill, &reg);
            if !fallos.is_empty() {
                eprintln!("update: entry refresh failed for: {}", fallos.join(", "));
            }
            let motor_ok = match reinicia_motor(&skill) {
                Ok(_) => true,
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
