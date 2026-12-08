//! `relay metricas <gestion> [--dias N] [--ahora RFC3339] [--json]` (RUST-82).
//!
//! Honest metrics of a management, read-only; the only write is
//! `observabilidad/METRICAS-<date>.md`. Git and `gh` are the real CLIs here
//! (the derivation takes them as traits); the clock and `$HOME` come from
//! `relay_core::entorno`. `--ahora` fixes the instant for reproducible runs.
#![forbid(unsafe_code)]

use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_git::GitCli;
use relay_observe::metricas::{escribir, fecha::Ts, medir, Gh};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const RELEASES_REPO: &str = "mcalza96/agent-relay-releases";

/// `gh release list` with the same short timeout as the Python.
struct GhCli;

impl Gh for GhCli {
    fn releases(&self) -> Option<String> {
        let mut hijo = Command::new("gh")
            .args([
                "release",
                "list",
                "-R",
                RELEASES_REPO,
                "--json",
                "tagName,publishedAt",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut salida = hijo.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut texto = String::new();
            let _ = std::io::Read::read_to_string(&mut salida, &mut texto);
            let _ = tx.send(texto);
        });
        let Ok(texto) = rx.recv_timeout(Duration::from_secs(5)) else {
            let _ = hijo.kill();
            return None;
        };
        hijo.wait().ok()?.success().then_some(texto)
    }
}

pub(crate) fn valor(args: &[String], flag: &str) -> Option<String> {
    args.iter().enumerate().find_map(|(i, a)| {
        a.strip_prefix(&format!("{flag}="))
            .map(str::to_string)
            .or_else(|| (a == flag).then(|| args.get(i + 1).cloned()).flatten())
    })
}

/// The first bare word that is not the value of `--dias` / `--ahora`.
pub(crate) fn gestion_de(args: &[String]) -> Option<String> {
    args.iter().enumerate().find_map(|(i, a)| {
        let es_valor = i > 0 && matches!(args[i - 1].as_str(), "--dias" | "--ahora");
        (!a.starts_with("--") && !es_valor).then(|| a.clone())
    })
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let Some(gestion) = gestion_de(args) else {
        eprintln!("uso: relay metricas <gestion> [--dias N] [--ahora RFC3339] [--json]");
        return 2;
    };
    let Some(gestion) = Path::new(&gestion)
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
    else {
        eprintln!("metricas: no existe la gestión {gestion}");
        return 2;
    };
    let dias = match valor(args, "--dias") {
        None => 7,
        Some(t) => match t.parse::<i64>() {
            Ok(d) if d > 0 => d,
            _ => {
                eprintln!("metricas: --dias debe ser positivo");
                return 2;
            }
        },
    };
    let ahora = match valor(args, "--ahora") {
        Some(t) => Ts::parse(&t),
        None => Ts::parse(Sistema.ahora().as_str()),
    };
    let Some(ahora) = ahora else {
        eprintln!("metricas: --ahora no es una fecha");
        return 2;
    };
    let skill: Option<PathBuf> = Sistema
        .var("HOME")
        .map(|h| Path::new(&h).join(".agent-relay").join("skill"));
    let informe = medir(&gestion, dias, ahora, &GitCli, &GhCli, skill.as_deref());
    let destino = match escribir(&informe) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("metricas: no se pudo escribir el informe: {e}");
            return 1;
        }
    };
    if args.iter().any(|a| a == "--json") {
        let mut j = informe.json();
        j["escrito"] = destino.display().to_string().into();
        println!("{j}");
        return 0;
    }
    println!("# Métricas sinceras — {}", informe.ventana.fin.fecha());
    println!("Comando: `{}`", informe.comando);
    println!("Ventana: {}", informe.ventana.texto());
    println!("Repo: `{}`", informe.repo_texto());
    println!();
    println!("{}", informe.tabla());
    println!();
    println!("escrito: {}", destino.display());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn management_is_the_first_bare_word_not_a_flag_value() {
        assert_eq!(
            gestion_de(&a(&["--dias", "3", "/g"])).as_deref(),
            Some("/g")
        );
        assert_eq!(gestion_de(&a(&["/g", "--json"])).as_deref(), Some("/g"));
        assert_eq!(gestion_de(&a(&["--dias=3"])), None);
        assert_eq!(
            valor(&a(&["/g", "--dias=3"]), "--dias").as_deref(),
            Some("3")
        );
        assert_eq!(
            valor(&a(&["/g", "--dias", "5"]), "--dias").as_deref(),
            Some("5")
        );
    }

    #[test]
    fn bad_arguments_exit_2_without_touching_anything() {
        assert_eq!(run(&a(&[])), 2);
        assert_eq!(run(&a(&["/no/such/management"])), 2);
        let dir = std::env::temp_dir();
        let g = dir.display().to_string();
        assert_eq!(run(&a(&[&g, "--dias", "0"])), 2);
        assert_eq!(run(&a(&[&g, "--ahora", "ayer"])), 2);
    }
}
