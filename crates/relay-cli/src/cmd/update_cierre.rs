//! The one close of `relay update` after the new binary is in place,
//! shared by the package path ([`super::dist_update`]: updated,
//! already up to date, rolled back) and the clone path
//! ([`super::clone_update`]): project entries and generated files, the
//! Claude plugin copies and the motor, then the summary.

use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};
use relay_dist::update;
use relay_git::{Git, GitCli};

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

/// Outcome of refreshing the registered projects: the ones whose
/// `relay install` failed (or whose path could not be read), and the
/// registered repos that no longer exist (named in the summary, never
/// recreated).
#[derive(Default)]
pub(crate) struct Refresco {
    pub fallos: Vec<String>,
    pub ausentes: Vec<String>,
    /// Projects whose `relay generar` failed.
    pub not_regenerated: Vec<String>,
    /// Per project, the files relay writes that are not committed.
    pub uncommitted: Vec<(String, Vec<String>)>,
    /// Per project, why git could not tell what is uncommitted.
    pub unchecked: Vec<(String, String)>,
}

/// Every file `relay install` and `relay generar` leave to commit in a
/// project, from the lists their owners already keep: the ones `relay
/// setup --check` guards, the dev extract, and the loader under its old
/// name, which `install` deletes.
fn files_relay_writes(skill: &Path) -> Vec<String> {
    let mut names = crate::setup::archivos_versionados(&skill.join("adapters"));
    let old_loaders: Vec<String> = names
        .iter()
        .filter_map(|name| relay_dist::entradas::ruta_loader_vieja(name))
        .collect();
    names.push(format!(".agent-relay/{}", relay_dist::extracto::ARCHIVO));
    names.extend(old_loaders);
    names
}

/// The files of `names` with changes not committed in `project`: staged,
/// not staged, deleted or untracked. A file git ignores is left out, as
/// asking to commit it would be wrong, and a folder outside any git
/// repository has nothing to commit. Any other git failure is an error,
/// never read as a clean project.
fn uncommitted_files(project: &Path, names: &[String]) -> Result<Vec<String>, String> {
    let mut args = vec![
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        "--untracked-files=all",
        "--",
    ];
    args.extend(names.iter().map(String::as_str));
    let output = match GitCli.correr_bytes(project, &args) {
        Ok(output) => output,
        Err(relay_git::Error::Git { detalle, .. }) => {
            return if detalle.contains("not a git repository") {
                Ok(Vec::new())
            } else {
                Err(relay_core::texto::primera_linea(&detalle, "no detail"))
            };
        }
        Err(e) => return Err(e.to_string()),
    };
    // `XY <path>`, the path from the top of the repository: a project in
    // a subfolder of it is matched by the end of the path.
    let output = String::from_utf8_lossy(&output);
    let changed: Vec<&str> = output.split('\0').filter_map(|l| l.get(3..)).collect();
    Ok(names
        .iter()
        .filter(|name| {
            changed.iter().any(|path| {
                path.strip_suffix(name.as_str())
                    .is_some_and(|top| top.is_empty() || top.ends_with('/'))
            })
        })
        .cloned()
        .collect())
}

/// Refreshes every registered project's entries through the installed
/// binary's one `relay install` path, then its generated files through
/// `relay generar` when it declares them (`.agent-relay/proyecto.toml`):
/// a new version may bring a new template, and a stale tree stops every
/// registration. A failing project is named and the rest still run
/// (UPDATE-COMPLETO point 2). A registered repo whose folder is gone is
/// not touched at all: `relay install` would recreate it, so it is only
/// named as `ausente`. A path that cannot be read is not gone: it stays
/// pending, with nothing run on it.
pub(crate) fn refresca_entradas(skill: &Path, reg: &relay_config::Registro) -> Refresco {
    let mut refresco = Refresco::default();
    let names = files_relay_writes(skill);
    let mut vistos: Vec<String> = Vec::new();
    for entrada in reg.lista() {
        if entrada.repo.is_empty() || vistos.contains(&entrada.repo) {
            continue;
        }
        vistos.push(entrada.repo.clone());
        let project = Path::new(&entrada.repo);
        match project.try_exists() {
            Ok(true) => {}
            Ok(false) => {
                refresco.ausentes.push(entrada.repo.clone());
                continue;
            }
            Err(e) => {
                eprintln!("update: cannot read {} ({e})", entrada.repo);
                refresco.fallos.push(entrada.repo.clone());
                continue;
            }
        }
        if corre_instalado(skill, &["install", "--repo", &entrada.repo]) != 0 {
            refresco.fallos.push(entrada.repo.clone());
        }
        if project
            .join(relay_gate::arbol_config::RUTA_CONFIG)
            .is_file()
            && corre_instalado(skill, &["generar", &entrada.repo]) != 0
        {
            refresco.not_regenerated.push(entrada.repo.clone());
        }
        match uncommitted_files(project, &names) {
            Ok(files) if files.is_empty() => {}
            Ok(files) => refresco.uncommitted.push((entrada.repo.clone(), files)),
            Err(detail) => refresco.unchecked.push((entrada.repo.clone(), detail)),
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
/// the clone path: project entries and generated files, the Claude
/// plugin copies and the motor, then the summary. `detalle_version` only names where the
/// version came from (a release, the previous package, a commit), so
/// this close depends on no caller's result type. A step that failed
/// is named with the command that finishes it, and the exit code is 1;
/// a registered repo that no longer exists is named in the summary
/// (to be removed from `proyectos.toml`) without failing anything, and
/// so are the files left to commit, which relay never commits itself.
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
    for project in &refresco.not_regenerated {
        pending.push(format!(
            "regenerate the files of {project}: relay generar {}",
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
    let mut projects_line = if refresco.fallos.is_empty() {
        "entries refreshed".to_string()
    } else {
        format!("NOT refreshed: {}", refresco.fallos.join(", "))
    };
    if !refresco.not_regenerated.is_empty() {
        projects_line.push_str("; NOT regenerated: ");
        projects_line.push_str(&refresco.not_regenerated.join(", "));
    }
    println!("  projects: {projects_line}");
    for ausente in &refresco.ausentes {
        println!(
            "  missing:  {ausente} is registered but no longer exists; \
             remove it from proyectos.toml"
        );
    }
    for (project, files) in &refresco.uncommitted {
        println!(
            "  commit:   {project} has uncommitted changes in files relay writes; \
             commit them and push them to main: {}",
            files.join(", ")
        );
    }
    for (project, detail) in &refresco.unchecked {
        println!("  commit:   git could not tell what is uncommitted in {project}: {detail}");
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

#[cfg(test)]
mod tests {
    use super::*;
    use relay_core::testkit::git;

    fn names() -> Vec<String> {
        ["AGENTS.md", ".agent-relay/ORG.md", ".agent-relay/README.md"]
            .map(str::to_string)
            .to_vec()
    }

    fn write(project: &Path, rel: &str, text: &str) -> std::io::Result<()> {
        let path = project.join(rel);
        std::fs::create_dir_all(path.parent().unwrap_or(project))?;
        std::fs::write(path, text)
    }

    /// Staged, edited, deleted and untracked files count, in the order of
    /// the list; a file outside the list never does. The project is a
    /// subfolder with a space and an accent in its name.
    #[test]
    fn uncommitted_files_reads_every_kind_of_change() {
        let tmp = tempfile::tempdir().expect("tempdir");
        git::init(tmp.path(), "top.txt", "x\n").expect("git");
        let project = tmp.path().join("mi app ñandú");
        write(&project, "AGENTS.md", "one\n").expect("write");
        write(&project, ".agent-relay/ORG.md", "one\n").expect("write");
        git::commit_file(tmp.path(), "top.txt", "y\n", "project").expect("commit");
        let found = || uncommitted_files(&project, &names()).expect("git answers");
        assert_eq!(found(), Vec::<String>::new(), "clean");

        write(&project, "own.txt", "mine\n").expect("write");
        write(&project, "docs/AGENTS.md", "mine\n").expect("write");
        assert_eq!(found(), Vec::<String>::new(), "not files relay writes");

        write(&project, ".agent-relay/README.md", "new\n").expect("write");
        assert_eq!(found(), [".agent-relay/README.md"], "untracked");
        write(&project, "AGENTS.md", "two\n").expect("write");
        git::run(&project, &["add", "AGENTS.md"]);
        std::fs::remove_file(project.join(".agent-relay/ORG.md")).expect("delete");
        assert_eq!(found(), names(), "staged and deleted too");
    }

    /// An ignored file cannot be committed as asked, so it is not named;
    /// one that is tracked counts even if a rule would ignore it.
    #[test]
    fn uncommitted_files_leaves_ignored_files_out() {
        let tmp = tempfile::tempdir().expect("tempdir");
        write(tmp.path(), ".agent-relay/ORG.md", "one\n").expect("write");
        git::init(tmp.path(), "top.txt", "x\n").expect("git");
        git::commit_file(tmp.path(), ".gitignore", ".agent-relay/\n", "ignore").expect("commit");
        write(tmp.path(), ".agent-relay/README.md", "new\n").expect("write");
        write(tmp.path(), ".agent-relay/ORG.md", "two\n").expect("write");
        assert_eq!(
            uncommitted_files(tmp.path(), &names()).expect("git answers"),
            [".agent-relay/ORG.md"]
        );
    }

    /// A git that fails is reported, never read as nothing to commit.
    #[test]
    fn uncommitted_files_reports_a_broken_repository() {
        let tmp = tempfile::tempdir().expect("tempdir");
        git::init(tmp.path(), "top.txt", "x\n").expect("git");
        std::fs::write(tmp.path().join(".git/index"), "broken").expect("index");
        let detail = uncommitted_files(tmp.path(), &names()).expect_err("broken index");
        assert!(detail.contains("index"), "{detail}");
    }

    /// The list comes from the owners of each name.
    #[test]
    fn files_relay_writes_covers_install_and_generar() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let files = files_relay_writes(tmp.path());
        for name in relay_gate::arbol_generado::ARCHIVOS_GENERADOS {
            assert!(files.contains(&format!(".agent-relay/{name}")), "{files:?}");
        }
        for name in relay_dist::canonicas::entradas(&tmp.path().join("adapters")).keys() {
            assert!(files.contains(name), "{files:?}");
        }
    }
}
