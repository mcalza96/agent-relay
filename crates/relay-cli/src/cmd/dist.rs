//! `relay dist build|publish|update|install` (RUST-92-DIST, part A;
//! RUST-92B-INSTALL).
//!
//! `build` packages the checkout (`--seco` only lists the manifest,
//! criterion 1); `publish` builds and creates the release behind the
//! owner gate; `update` downloads, verifies and swaps atomically, with
//! offline `--rollback`; `install` writes the project entries (pointer,
//! plugins, harness hooks).
//!
//! `install` resolves what Python resolved: `--repo` (or the checkout in
//! view), `relay` mode from the flag or the project config, and the
//! adapters checkout behind the hooks.

use relay_core::entorno::{Entorno, Sistema};
use relay_dist::{build, instalar, paquete, publish, respaldo, update};
use relay_git::GitCli;
use std::path::{Path, PathBuf};

use crate::args::flag_present as tiene;
use crate::args::tomar as valor;

pub const USO: &str = "uso: relay dist <build|publish|update|install> [--seco] ...";

/// The one usage line of each legacy alias (`publicar|update|build|install`):
/// the central `--help` dispatch prints it, and nothing else carries it.
pub fn ayuda(nombre: &str) -> &'static str {
    match nombre {
        "publicar" => {
            "usage: relay publicar [--repo DIR] [--salida DIR] [--releases R] [--gh G] [--notas N]"
        }
        "update" => {
            "usage: relay update [--destino RUTA] [--releases R] [--rollback] [--check]"
        }
        "install" => {
            "usage: relay install [PROJECT] [--gestion G] [--adapters-dir D] [--check] (same as relay dist install --repo PROJECT)"
        }
        _ => "usage: relay build [--repo DIR] [--salida DIR] [--binario BIN] [--plataforma NAME]",
    }
}

pub(crate) fn falla(prog: &str, detalle: &str) -> i32 {
    eprintln!("{prog}: error: {detalle}");
    1
}

/// Checkout root: `--repo` or the first ancestor [`crate::raiz::raiz_repo`] finds.
fn repo_arg(args: &[String]) -> Option<PathBuf> {
    if let Some(repo) = valor(args, "--repo") {
        return Some(PathBuf::from(repo));
    }
    crate::raiz::raiz_repo()
}

/// A dev-worktree checkout carries the identity marker (like
/// `worktree_marker.metadata`); an inconsistent marker counts too, exactly
/// like the Python owner gate it replaces.
fn es_dev(checkout: &Path) -> bool {
    let texto = match std::fs::read_to_string(checkout.join(".git")) {
        Ok(texto) => texto,
        Err(_) => return false,
    };
    let rel = texto.strip_prefix("gitdir:").map(str::trim).unwrap_or("");
    if rel.is_empty() {
        return false;
    }
    checkout.join(rel).join("relay-dev.json").is_file()
}

fn sesion_de(repo: &Path) -> publish::Sesion {
    let buzon = Sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
    let po = relay_config::po_de_en(repo);
    let es_pm = !buzon.trim().is_empty() && {
        let cfg = relay_engine::avisos_real::config_de(repo);
        relay_config::roles::es_pm(buzon.trim(), &cfg)
    };
    publish::sesion_de(
        if buzon.trim().is_empty() {
            None
        } else {
            Some(buzon.trim())
        },
        &po,
        es_pm,
        es_dev(repo),
        std::env::current_dir()
            .map(|cwd| es_dev(&cwd))
            .unwrap_or(false),
    )
}

fn path_sistema() -> String {
    Sistema.var("PATH").unwrap_or_default()
}

/// Platform suffix of this host (`macos-universal`, `linux-x86_64`):
/// the loose-binary asset of [`update::activo_objetivo`] without its
/// `relay-` prefix, so package and binary names stay paired.
fn plataforma_defecto() -> Option<String> {
    update::activo_objetivo()
        .ok()
        .map(|activo| activo.strip_prefix("relay-").unwrap_or(activo).to_string())
}

/// `relay dist build [--repo DIR] [--salida DIR] [--seco] [--binario BIN] [--plataforma NAME]`.
///
/// Without `--binario` it builds the legacy `relay.pyz`; with it, the
/// release tarball (`bin/relay` staged from `BIN`) the workflow
/// publishes per platform.
fn build_cli(args: &[String]) -> i32 {
    const PROG: &str = "relay dist build";
    let Some(repo) = repo_arg(args) else {
        return falla(PROG, "sin checkout a la vista (pasa --repo DIR)");
    };
    let git = GitCli;
    let binario = valor(args, "--binario").map(PathBuf::from);
    if tiene(args, "--seco") {
        let version = match build::prepara(&git, &repo) {
            Ok(version) => version,
            Err(e) => return falla(PROG, &e.to_string()),
        };
        if let Some(binario) = &binario {
            let plataforma = match valor(args, "--plataforma").or_else(plataforma_defecto) {
                Some(plataforma) => plataforma,
                None => {
                    return falla(
                        PROG,
                        "no published platform for this OS/arch; pass --plataforma NAME",
                    )
                }
            };
            let rutas = match paquete::listar(&git, &repo) {
                Ok(rutas) => rutas,
                Err(e) => return falla(PROG, &e.to_string()),
            };
            // `--seco` promises the same verdict as the real build:
            // platform name, required entries and binary existence are
            // validated before the manifest is printed.
            if let Err(e) = paquete::validar_armado(&rutas, binario, &plataforma) {
                return falla(PROG, &e.to_string());
            }
            print!("{}", paquete::manifiesto(&rutas, &version, &plataforma));
            return 0;
        }
        // Native runs have no building checkout at hand: the manifest
        // describes exactly `repo` (the bridge passes its own respaldo).
        let archivos = match respaldo::listar_con_respaldo(&git, &repo, None) {
            Ok(archivos) => archivos,
            Err(e) => return falla(PROG, &e.to_string()),
        };
        print!("{}", build::manifiesto(&archivos, &version));
        return 0;
    }
    let salida = valor(args, "--salida")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("dist"));
    if let Some(binario) = binario {
        let plataforma = match valor(args, "--plataforma").or_else(plataforma_defecto) {
            Some(plataforma) => plataforma,
            None => {
                return falla(
                    PROG,
                    "no published platform for this OS/arch; pass --plataforma NAME",
                )
            }
        };
        return match paquete::construye(&git, &repo, &binario, &plataforma, &salida) {
            Ok(hecho) => {
                print!("{}", paquete::informe(&hecho));
                0
            }
            Err(e) => falla(PROG, &e.to_string()),
        };
    }
    match build::construye(&git, &repo, &salida, None) {
        Ok(hecho) => {
            print!("{}", build::informe(&hecho));
            0
        }
        Err(e) => falla(PROG, &e.to_string()),
    }
}

/// `relay dist publish [--repo DIR] [--salida DIR] [--releases R] [--gh G] [--notas N]`.
fn publish_cli(args: &[String]) -> i32 {
    const PROG: &str = "relay dist publish";
    let Some(repo) = repo_arg(args) else {
        return falla(PROG, "sin checkout a la vista (pasa --repo DIR)");
    };
    let salida = valor(args, "--salida")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("dist"));
    let salida = match relay_core::fs::canonical(&salida)
        .or_else(|_| std::fs::create_dir_all(&salida).map(|_| salida.clone()))
    {
        Ok(salida) => salida,
        Err(e) => return falla(PROG, &format!("sin salida ({e})")),
    };
    let releases = valor(args, "--releases").unwrap_or_else(|| publish::RELEASES.to_string());
    let gh = valor(args, "--gh").unwrap_or_else(|| "gh".to_string());
    let notas = valor(args, "--notas");
    let forge = relay_dist::forge_cli::ForgeCli::con_path(path_sistema());
    let notas = notas.as_deref();
    let parametros = publish::Parametros {
        repo: &repo,
        salida: &salida,
        gh: &gh,
        releases: &releases,
        notas,
        respaldo: None,
        sesion: &sesion_de(&repo),
    };
    match publish::publicar(&GitCli, &forge, &parametros) {
        Ok(hecho) => {
            print!(
                "{}",
                publish::informe(&hecho.tag, &releases, &hecho.pyz, &hecho.sha)
            );
            0
        }
        Err(e) => falla(PROG, &e.to_string()),
    }
}

/// Release repo for `dist update`: `--releases`, else the checkout's
/// [`project_releases`] (RELEASE-V02).
pub(crate) fn releases_de(args: &[String]) -> String {
    if let Some(releases) = valor(args, "--releases") {
        return releases;
    }
    project_releases(repo_arg(args).as_deref())
}

/// Repo that publishes the releases of `project`: `releases` in its
/// `proyecto.toml`, else [`update::RELEASES`]. `relay update` and
/// `relay metricas` both ask here.
pub(crate) fn project_releases(project: Option<&Path>) -> String {
    project
        .and_then(|p| relay_config::leer(p).ok())
        .and_then(|cfg| cfg.releases)
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| update::RELEASES.to_string())
}

/// Raw `relay` config value of the project (`--modo` wins over it).
fn modo_crudo(args: &[String], repo: &Path) -> Result<Option<String>, String> {
    if let Some(modo) = valor(args, "--modo") {
        return Ok(Some(modo));
    }
    Ok(relay_config::leer(repo)
        .ok()
        .and_then(|cfg| cfg.relay)
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty()))
}

/// Adapters checkout behind the hooks: `--adapters-dir`, the checkout in
/// view, else the project itself.
fn adapters_de(args: &[String], repo: &Path) -> PathBuf {
    if let Some(dir) = valor(args, "--adapters-dir") {
        return PathBuf::from(dir);
    }
    if let Some(raiz) = crate::raiz::raiz_repo() {
        let dir = raiz.join("adapters");
        if dir.is_dir() {
            return dir;
        }
    }
    repo.join("adapters")
}

/// `relay dist install`: entradas del proyecto (`--check` verifica, `--replace` reescribe).
pub(crate) fn install_cli(args: &[String]) -> i32 {
    const PROG: &str = "relay dist install";
    let Some(repo) = repo_arg(args) else {
        return falla(PROG, "sin checkout a la vista (pasa --repo DIR)");
    };
    // AVISO-SIN-GATE-ENTREGA: `--check` revisa el proyecto; si declara
    // `gate` sin `gate_entrega` se avisa en stderr sin tocar el código
    // de salida (la función única decide y arma el texto).
    // The retired keys the project still declares go the same way.
    if tiene(args, "--check") {
        let sin_entrega = relay_config::leer(&repo)
            .ok()
            .and_then(|config| relay_config::aviso_sin_gate_entrega(&config));
        for aviso in sin_entrega
            .into_iter()
            .chain(relay_config::retired_notice(&repo))
        {
            eprintln!("{aviso}");
        }
    }
    let crudo = match modo_crudo(args, &repo) {
        Ok(crudo) => crudo,
        Err(e) => return falla(PROG, &e),
    };
    let modo = match relay_dist::entradas::modo_de(crudo.as_deref()) {
        Ok(modo) => modo,
        Err(e) => return falla(PROG, &e),
    };
    // Binario sin pyz no instala nada (paridad con `install.py`).
    let pyz = match modo {
        relay_dist::entradas::Modo::Binario => {
            relay_dist::entradas::ruta_binario(&repo, crudo.as_deref())
        }
        relay_dist::entradas::Modo::Codigo => None,
    };
    let gestion = relay_config::gestion_de_args(valor(args, "--gestion"), &repo);
    let adapters_dir = adapters_de(args, &repo);
    // El prefijo sale del checkout en vista, como el puerto Python.
    let base = match (valor(args, "--adapters-dir"), crate::raiz::raiz_repo()) {
        (Some(_), Some(raiz)) => raiz.join("adapters"),
        _ => adapters_dir.clone(),
    };
    let p = instalar::Parametros {
        project: &repo,
        gestion: &gestion,
        adapters_dir: &adapters_dir,
        adapters_base: &base,
        modo,
        check: tiene(args, "--check"),
        replace: tiene(args, "--replace"),
        pyz: pyz.as_deref(),
    };
    match instalar::instalar(&p) {
        Ok(hecho) => {
            print!("{}", instalar::informe(&hecho, p.check));
            if !p.check {
                if let Err(e) = relay_request::worktree_marca::migrar_marca(&repo) {
                    eprintln!(
                        "relay dist install: migración de marca en {} ({e})",
                        repo.display()
                    );
                }
                // A pre-rename installed skill moves to `agent-relay` and
                // the project configs naming the old path are rewritten;
                // both are no-ops once migrated.
                super::skill_al_dia::rutas::migrar_si_hace_falta();
                if let Err(e) = relay_dist::skill::migrar_configs(&repo) {
                    eprintln!("relay dist install: migración de configs ({e})");
                }
            }
            let plugin_ok = plugin_claude(&repo, p.check);
            if hecho.errores.is_empty() && plugin_ok {
                0
            } else {
                1
            }
        }
        Err(e) => falla(PROG, &e.to_string()),
    }
}

/// What the `--check` half of the `buzon-relay` plugin probe found,
/// without printing or writing: the verdict [`plugin_claude`] prints
/// and [`chequeo_install`] reports as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PluginEstado {
    /// Installed and current.
    Instalado,
    /// A dev checkout has no `bin/relay` for the plugin to call: only an
    /// installed skill gets the plugin (the omitted text).
    Omitido(String),
    /// No skill checkout in view at all.
    SinSkill,
    /// Installed skill or settings disagree (the problem text).
    Problema(String),
}

/// The skill checkout behind the plugin: the checkout this binary runs
/// from, else the installed skill.
fn skill_para_plugin() -> Option<PathBuf> {
    relay_core::raiz::raiz_repo().or_else(|| {
        super::skill_al_dia::rutas::skill_dir()
            .ok()
            .map(PathBuf::from)
    })
}

/// Read-only plugin verdict for [`chequeo_install`]: same probes as
/// [`plugin_claude`] in check mode (`estado` plus `estado_plugin`),
/// decided here and printed by nobody.
pub(crate) fn plugin_estado_check(project: &Path) -> PluginEstado {
    use super::skill_al_dia::plugin_claude::{estado, estado_plugin, installed_file};
    let Some(skill) = skill_para_plugin() else {
        return PluginEstado::SinSkill;
    };
    if !relay_core::fs::ruta_programa_instalado(&skill).is_file() {
        return PluginEstado::Omitido(format!(
            "omitido ({} no es una skill instalada: falta bin/relay)",
            skill.display()
        ));
    }
    match estado(project, &skill).or_else(|| {
        let file = installed_file();
        estado_plugin(&skill, file.as_deref())
    }) {
        None => PluginEstado::Instalado,
        Some(problema) => PluginEstado::Problema(problema),
    }
}

/// The `buzon-relay` Claude plugin, installed per machine into
/// `<project>/.claude/settings.local.json` from the skill checkout this
/// binary runs from (else the installed skill). `--check` only reports.
/// True when the plugin is (or was left) installed.
fn plugin_claude(project: &Path, check: bool) -> bool {
    use super::skill_al_dia::plugin_claude::ensure;
    let skill = match skill_para_plugin() {
        Some(skill) => skill,
        None => {
            println!("plugin buzon-relay: sin skill a la vista");
            return false;
        }
    };
    // A dev checkout has no `bin/relay` for the plugin to call: only an
    // installed skill gets the plugin.
    if !relay_core::fs::ruta_programa_instalado(&skill).is_file() {
        println!(
            "plugin buzon-relay: omitido ({} no es una skill instalada: falta bin/relay)",
            skill.display()
        );
        return true;
    }
    if check {
        return match plugin_estado_check(project) {
            PluginEstado::Instalado => {
                println!("plugin buzon-relay: instalado");
                true
            }
            PluginEstado::Omitido(motivo) => {
                println!("plugin buzon-relay: {motivo}");
                true
            }
            PluginEstado::SinSkill => {
                println!("plugin buzon-relay: sin skill a la vista");
                false
            }
            PluginEstado::Problema(problema) => {
                println!("plugin buzon-relay: {problema}");
                false
            }
        };
    }
    match ensure(project, &skill) {
        Ok(hecho) => {
            let que = if hecho.changed {
                "instalado"
            } else {
                "ya estaba"
            };
            println!(
                "plugin buzon-relay: {que} en {}/.claude/settings.local.json; \
                 al abrir Claude Code en el proyecto, acepta el marketplace agent-relay",
                project.display()
            );
            true
        }
        Err(e) => {
            println!("plugin buzon-relay: {e}");
            false
        }
    }
}

/// What `relay install --check` decides, as data: the entries verdict
/// (`instalar` with `check: true`, which writes nothing) plus the
/// plugin verdict ([`plugin_estado_check`]). No line is printed and no
/// file is touched, so `relay setup --check` reuses this exact check
/// for its install row instead of copying it. `Err` carries the same
/// failure text `install_cli` would print after `relay dist install: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChequeoInstall {
    /// Entries missing or out of date (empty when current).
    pub errores: Vec<String>,
    /// Non-blocking notices from the entries check.
    pub avisos: Vec<String>,
    /// The `buzon-relay` plugin verdict.
    pub plugin: PluginEstado,
}

/// The read-only half of [`install_cli`]: same `modo` resolution, same
/// `gestion`/`adapters` resolution (`--gestion`/`--adapters-dir` flags
/// as `install_cli` takes them), same binary-mode requirement, decided
/// by [`instalar::instalar`] with `check: true`.
pub(crate) fn chequeo_install(
    repo: &Path,
    gestion_flag: Option<String>,
    adapters_dir: Option<PathBuf>,
) -> Result<ChequeoInstall, String> {
    let mut cmd_args: Vec<String> = Vec::new();
    if let Some(gestion) = &gestion_flag {
        cmd_args.push("--gestion".to_string());
        cmd_args.push(gestion.clone());
    }
    if let Some(dir) = &adapters_dir {
        cmd_args.push("--adapters-dir".to_string());
        cmd_args.push(dir.to_string_lossy().into_owned());
    }
    let crudo = modo_crudo(&cmd_args, repo)?;
    let modo = relay_dist::entradas::modo_de(crudo.as_deref()).map_err(|e| e.to_string())?;
    let pyz = match modo {
        relay_dist::entradas::Modo::Binario => {
            relay_dist::entradas::ruta_binario(repo, crudo.as_deref())
        }
        relay_dist::entradas::Modo::Codigo => None,
    };
    let gestion = relay_config::gestion_de_args(gestion_flag, repo);
    let adapters = adapters_de(&cmd_args, repo);
    let base = match (valor(&cmd_args, "--adapters-dir"), crate::raiz::raiz_repo()) {
        (Some(_), Some(raiz)) => raiz.join("adapters"),
        _ => adapters.clone(),
    };
    let p = instalar::Parametros {
        project: repo,
        gestion: &gestion,
        adapters_dir: &adapters,
        adapters_base: &base,
        modo,
        check: true,
        replace: false,
        pyz: pyz.as_deref(),
    };
    let hecho = instalar::instalar(&p).map_err(|e| e.to_string())?;
    Ok(ChequeoInstall {
        errores: hecho.errores,
        avisos: hecho.warnings,
        plugin: plugin_estado_check(repo),
    })
}

/// Legacy `relay publicar|update|build` (RUST-DIST-AWAY) and the README's
/// `relay install [PROJECT]`: direct aliases of `dist publish|update|build|install`.
/// No logic is rewritten: the argv is mapped to the native subcommand and
/// [`run`] does the rest; `install`'s leading positional becomes `--repo`.
pub fn alias(nombre: &str, args: &[String]) -> i32 {
    let sub = match nombre {
        "publicar" => "publish",
        "update" => "update",
        "install" => "install",
        _ => "build",
    };
    let mut argv = Vec::with_capacity(args.len() + 2);
    argv.push(sub.to_string());
    match args.split_first() {
        Some((proyecto, resto)) if sub == "install" && !proyecto.starts_with('-') => {
            argv.push("--repo".to_string());
            argv.push(proyecto.clone());
            argv.extend(resto.iter().cloned());
        }
        _ => argv.extend(args.iter().cloned()),
    }
    run(&argv)
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("build") => build_cli(&args[1..]),
        Some("publish") => publish_cli(&args[1..]),
        Some("update") => crate::dist_update::update_cli(&args[1..]),
        Some("install") => install_cli(&args[1..]),
        _ => {
            eprintln!("{USO}");
            2
        }
    }
}
