//! `relay dist build|publish|update|install` (RUST-92-DIST, part A;
//! RUST-92B-INSTALL).
//!
//! `build` packages the checkout (`--seco` only lists the manifest,
//! criterion 1); `publish` builds and creates the release behind the
//! owner gate; `update` downloads, verifies and swaps atomically, with
//! offline `--rollback`; `install` writes the project entries (pointer,
//! plugins, harness hooks, binary-mode stubs). `--payload-json` serves the
//! Python bridges (`scripts/dist/*.py` keep the same CLI and delegate here).
//!
//! `install` resolves what Python resolved: `--repo` (or the checkout in
//! view), `relay` mode from the flag or the project config, `SCRUM_SELF_HOSTED`
//! for self-hosted checkouts, and the adapters checkout behind the hooks.

use relay_core::entorno::{Entorno, Sistema};
use relay_dist::{build, instalar, publish, respaldo, update};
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

pub(crate) fn po_de(repo: &Path) -> String {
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

/// Management root behind the adapters-replica check: `--gestion`, the
/// launcher variables, the project config, else the project itself
/// (parity with `core.config.raiz_gestion`, minus the dev-marker route the
/// bridge still owns).
pub(crate) fn gestion_de(args: &[String], repo: &Path) -> PathBuf {
    if let Some(gestion) = valor(args, "--gestion") {
        return PathBuf::from(gestion);
    }
    for var in ["SCRUM_GESTION", "GESTION"] {
        let crudo = Sistema.var(var).unwrap_or_default();
        if !crudo.trim().is_empty() {
            return PathBuf::from(crudo.trim());
        }
    }
    if let Some(gestion) = relay_config::leer(repo)
        .ok()
        .and_then(|cfg| cfg.gestion)
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty() && g != "." && g != "./")
    {
        let ruta = PathBuf::from(&gestion);
        if ruta.is_absolute() {
            return ruta;
        }
        return repo.join(ruta);
    }
    repo.to_path_buf()
}

/// Adapters checkout behind the hooks: `--adapters-dir`, the checkout in
/// view, else the project itself.
fn adapters_de(args: &[String], repo: &Path) -> PathBuf {
    if let Some(dir) = valor(args, "--adapters-dir") {
        return PathBuf::from(dir);
    }
    if let Some(raiz) = crate::enrutador::raiz_repo() {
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
    let Some(repo) = repo_de(args) else {
        return falla(PROG, "sin checkout a la vista (pasa --repo DIR)");
    };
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
    let auto =
        instalar::modo_auto_hospedado(&repo, &Sistema.var("SCRUM_SELF_HOSTED").unwrap_or_default());
    let gestion = gestion_de(args, &repo);
    let adapters_dir = adapters_de(args, &repo);
    // El prefijo sale del checkout en vista, como el puerto Python.
    let base = match (valor(args, "--adapters-dir"), crate::enrutador::raiz_repo()) {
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
        auto,
        pyz: pyz.as_deref(),
        modulos: relay_dist::entradas::ENTRADAS,
    };
    match instalar::instalar(&p) {
        Ok(hecho) => {
            print!("{}", instalar::informe(&hecho, p.check));
            if hecho.errores.is_empty() {
                0
            } else {
                1
            }
        }
        Err(e) => falla(PROG, &e.to_string()),
    }
}

/// `relay dist build|publish|update|install --payload-json {...}` (bridge mode).
fn puente(args: &[String]) -> i32 {
    const PROG: &str = "relay dist";
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        eprintln!(
            "uso: relay dist <build|publish|update|install> --payload-json {{\"op\":OP, ...}}"
        );
        return 2;
    };
    let Some(crudo) = args.get(indice + 1) else {
        eprintln!(
            "uso: relay dist <build|publish|update|install> --payload-json {{\"op\":OP, ...}}"
        );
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
        Some("install") => instalar::atender(&carga),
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

/// Legacy `relay publicar|update|build` (RUST-DIST-AWAY): direct aliases of
/// `dist publish|update|build`. No logic is rewritten: the argv is mapped to
/// the native subcommand and [`run`] does the rest.
pub fn alias(nombre: &str, args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        match nombre {
            "publicar" => println!(
                "usage: relay publicar [--repo DIR] [--salida DIR] [--releases R] [--gh G] [--notas N]"
            ),
            "update" => println!(
                "usage: relay update [--destino RUTA] [--releases R] [--gh G] [--token-env V] [--rollback]"
            ),
            _ => println!("usage: relay build [--repo DIR] [--salida DIR]"),
        }
        return 0;
    }
    let sub = match nombre {
        "publicar" => "publish",
        "update" => "update",
        _ => "build",
    };
    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push(sub.to_string());
    argv.extend(args.iter().cloned());
    run(&argv)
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
        Some("install") => install_cli(&args[1..]),
        _ => {
            eprintln!("uso: relay dist <build|publish|update|install> [--seco] ...");
            2
        }
    }
}
