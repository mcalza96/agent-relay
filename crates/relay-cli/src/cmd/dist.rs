//! `relay dist build|publish|update` (RUST-92-DIST, part A).
//!
//! `build` packages the checkout (`--seco` only lists the manifest,
//! criterion 1); `publish` builds and creates the release behind the
//! owner gate; `update` downloads, verifies and swaps atomically, with
//! offline `--rollback`. `--payload-json` serves the Python bridges
//! (`scripts/dist/*.py` keep the same CLI and delegate here).

use relay_core::entorno::{Entorno, Sistema};
use relay_dist::{build, publish, respaldo, update};
use relay_git::GitCli;
use std::path::{Path, PathBuf};

fn valor(args: &[String], nombre: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == nombre)
        .map(|w| w[1].clone())
}

fn tiene(args: &[String], nombre: &str) -> bool {
    args.iter().any(|a| a == nombre)
}

fn falla(prog: &str, detalle: &str) -> i32 {
    eprintln!("{prog}: error: {detalle}");
    1
}

/// Checkout root: `--repo` or the first ancestor with `scripts/cli/relay.py`.
fn repo_de(args: &[String]) -> Option<PathBuf> {
    if let Some(repo) = valor(args, "--repo") {
        return Some(PathBuf::from(repo));
    }
    crate::enrutador::raiz_repo()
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
    checkout.join(rel).join("scrum-dev.json").is_file()
}

fn po_de(repo: &Path) -> String {
    relay_config::leer(repo)
        .ok()
        .map(|cfg| cfg.roles_vigentes())
        .and_then(|roles| relay_config::roles::buzon_de_rol(&roles, "po").map(str::to_string))
        .unwrap_or_else(|| "PO".to_string())
}

fn sesion_de(repo: &Path) -> publish::Sesion {
    let buzon = Sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
    let po = po_de(repo);
    let es_pm = !buzon.trim().is_empty() && (buzon.trim() == po || buzon.trim().starts_with("PM-"));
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

/// `relay dist build [--repo DIR] [--salida DIR] [--seco]`.
fn build_cli(args: &[String]) -> i32 {
    const PROG: &str = "relay dist build";
    let Some(repo) = repo_de(args) else {
        return falla(PROG, "sin checkout a la vista (pasa --repo DIR)");
    };
    let git = GitCli;
    if tiene(args, "--seco") {
        let version = match build::prepara(&git, &repo) {
            Ok(version) => version,
            Err(e) => return falla(PROG, &e.to_string()),
        };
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
    let Some(repo) = repo_de(args) else {
        return falla(PROG, "sin checkout a la vista (pasa --repo DIR)");
    };
    let salida = valor(args, "--salida")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("dist"));
    let salida = match salida
        .canonicalize()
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
    let exe = std::env::current_exe().ok()?;
    let en_checkout = exe
        .ancestors()
        .any(|a| a.join("scripts").join("cli").join("relay.py").is_file());
    if en_checkout {
        return None;
    }
    Some(exe)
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
                "corre desde el checkout, no desde relay.pyz: pasa --destino RUTA con el relay.pyz instalado",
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
    let releases = valor(args, "--releases").unwrap_or_else(|| update::RELEASES.to_string());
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

/// `relay dist build|publish|update --payload-json {...}` (bridge mode).
fn puente(args: &[String]) -> i32 {
    const PROG: &str = "relay dist";
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        eprintln!("uso: relay dist <build|publish|update> --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let Some(crudo) = args.get(indice + 1) else {
        eprintln!("uso: relay dist <build|publish|update> --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let carga: serde_json::Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("{PROG}: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let path = path_sistema();
    let respuesta = match args.first().map(String::as_str) {
        Some("build") => build::atender(&carga),
        Some("publish") => publish::atender(&carga, &path),
        Some("update") => update::atender(&carga, &path),
        Some(otro) => Err(format!("dist: subcomando desconocido ({otro})")),
        None => Err("dist: falta el subcomando (build|publish|update)".to_string()),
    };
    match respuesta {
        Ok(valor) => match serde_json::to_string(&valor) {
            Ok(texto) => {
                println!("{texto}");
                0
            }
            Err(e) => {
                eprintln!("{PROG}: no serializa ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("{PROG}: {e}");
            1
        }
    }
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--payload-json") {
        return puente(args);
    }
    match args.first().map(String::as_str) {
        Some("build") => build_cli(&args[1..]),
        Some("publish") => publish_cli(&args[1..]),
        Some("update") => update_cli(&args[1..]),
        _ => {
            eprintln!("uso: relay dist <build|publish|update> [--seco] ...");
            2
        }
    }
}
