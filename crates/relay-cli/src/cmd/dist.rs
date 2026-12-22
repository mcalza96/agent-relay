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

use relay_core::entorno::{exe_real, Entorno, Sistema};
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
            "usage: relay update [--destino RUTA] [--releases R] [--gh G] [--token-env V] [--rollback]"
        }
        "install" => {
            "usage: relay install [PROJECT] [--gestion G] [--adapters-dir D] [--check] (same as relay dist install --repo PROJECT)"
        }
        _ => "usage: relay build [--repo DIR] [--salida DIR] [--binario BIN] [--plataforma NAME]",
    }
}

fn falla(prog: &str, detalle: &str) -> i32 {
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
        if binario.is_some() {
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
            let binario = binario.as_ref().expect("binario checked above");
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

/// Implicit update target: the running binary, unless it lives in a checkout.
fn destino_implicito() -> Option<PathBuf> {
    let exe = exe_real()?;
    // Dev checkout only: an installed skill (SKILL.md + bin/relay) is the
    // update target, a binary built inside the tree never is.
    let en_checkout = exe.ancestors().any(crate::raiz::es_checkout_dev);
    if en_checkout {
        return None;
    }
    Some(exe)
}

/// Release repo for `dist update`: `--releases`, else `releases` in the
/// checkout's `proyecto.toml`, else [`update::RELEASES`]: never hard-coded
/// at the call site (RELEASE-V02).
fn releases_de(args: &[String]) -> String {
    if let Some(releases) = valor(args, "--releases") {
        return releases;
    }
    if let Some(repo) = repo_arg(args) {
        if let Ok(cfg) = relay_config::leer(&repo) {
            if let Some(releases) = cfg.releases {
                let releases = releases.trim().to_string();
                if !releases.is_empty() {
                    return releases;
                }
            }
        }
    }
    update::RELEASES.to_string()
}

/// `relay dist update [--destino RUTA] [--releases R] [--gh G] [--token-env V] [--rollback]`.
fn update_cli(args: &[String]) -> i32 {
    const PROG: &str = "relay dist update";
    let destino = match valor(args, "--destino")
        .map(PathBuf::from)
        .or_else(destino_implicito)
    {
        Some(destino) => destino,
        None => {
            return falla(
                PROG,
                "corre desde el checkout, no desde el binario instalado: pasa --destino RUTA con el binario instalado",
            );
        }
    };
    if tiene(args, "--rollback") {
        return match update::restaura(&destino) {
            Ok(()) => {
                println!(
                    "rollback: {} vuelve a la versión anterior",
                    destino.display()
                );
                0
            }
            Err(e) => falla(PROG, &e.to_string()),
        };
    }
    let releases = releases_de(args);
    let gh = valor(args, "--gh").unwrap_or_else(|| "gh".to_string());
    let var = valor(args, "--token-env").unwrap_or_else(|| update::TOKEN_ENV.to_string());
    let token = Sistema.var(&var).filter(|t| !t.is_empty());
    let forge = relay_dist::forge_cli::ForgeCli::con_path(path_sistema());
    match update::actualizar(
        &forge,
        &destino,
        &gh,
        &releases,
        token.as_deref(),
        update::API,
    ) {
        Ok(tag) => {
            println!("update: {} ahora es {tag}", destino.display());
            0
        }
        Err(detalle) => falla(PROG, &detalle),
    }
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
fn install_cli(args: &[String]) -> i32 {
    const PROG: &str = "relay dist install";
    let Some(repo) = repo_arg(args) else {
        return falla(PROG, "sin checkout a la vista (pasa --repo DIR)");
    };
    // AVISO-SIN-GATE-ENTREGA: `--check` revisa el proyecto; si declara
    // `gate` sin `gate_entrega` se avisa en stderr sin tocar el código
    // de salida (la función única decide y arma el texto).
    let aviso = if tiene(args, "--check") {
        relay_config::leer(&repo)
            .ok()
            .and_then(|config| relay_config::aviso_sin_gate_entrega(&config))
    } else {
        None
    };
    if let Some(aviso) = aviso {
        eprintln!("{aviso}");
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

/// The `buzon-relay` Claude plugin, installed per machine into
/// `<project>/.claude/settings.local.json` from the skill checkout this
/// binary runs from (else the installed skill). `--check` only reports.
/// True when the plugin is (or was left) installed.
fn plugin_claude(project: &Path, check: bool) -> bool {
    use super::skill_al_dia::plugin_claude::{ensure, estado, estado_plugin, installed_file};
    let skill = match relay_core::raiz::raiz_repo().or_else(|| {
        super::skill_al_dia::rutas::skill_dir()
            .ok()
            .map(PathBuf::from)
    }) {
        Some(skill) => skill,
        None => {
            println!("plugin buzon-relay: sin skill a la vista");
            return false;
        }
    };
    // A dev checkout has no `bin/relay` for the plugin to call: only an
    // installed skill gets the plugin.
    if !skill.join("bin").join("relay").is_file() {
        println!(
            "plugin buzon-relay: omitido ({} no es una skill instalada: falta bin/relay)",
            skill.display()
        );
        return true;
    }
    if check {
        let problema = estado(project, &skill).or_else(|| {
            let file = installed_file();
            estado_plugin(&skill, file.as_deref())
        });
        return match problema {
            None => {
                println!("plugin buzon-relay: instalado");
                true
            }
            Some(problema) => {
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
        Some("update") => update_cli(&args[1..]),
        Some("install") => install_cli(&args[1..]),
        _ => {
            eprintln!("{USO}");
            2
        }
    }
}
