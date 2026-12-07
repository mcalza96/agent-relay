//! Production [`Puertos`]: shells out to `ps`, `lsof` and `kill` (RUST-66).
//!
//! Only moves strings; every rule lives in [`crate::preview`]. `LC_ALL=C`
//! keeps the output parseable; exit 1 means "nothing found", any other
//! failure is reported.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use relay_core::entorno::Puertos;

/// `ps`/`lsof`/`kill` of this machine.
pub struct Lsof;

fn correr(programa: &str, args: &[&str]) -> Result<String, String> {
    let salida = Command::new(programa)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("{programa}: {e}"))?;
    match salida.status.code() {
        Some(0 | 1) => Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string()),
        _ => Err(format!(
            "{programa}: {}",
            String::from_utf8_lossy(&salida.stderr).trim()
        )),
    }
}

fn nombres(salida: &str) -> Vec<String> {
    salida
        .lines()
        .filter_map(|l| l.strip_prefix('n'))
        .map(str::to_string)
        .collect()
}

impl Puertos for Lsof {
    fn inicio(&self, pid: u32) -> Result<Option<String>, String> {
        let texto = correr("ps", &["-p", &pid.to_string(), "-o", "lstart="])?;
        Ok((!texto.is_empty()).then_some(texto))
    }

    fn cwds(&self, pid: u32) -> Result<Vec<String>, String> {
        let salida = correr("lsof", &["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])?;
        Ok(nombres(&salida)
            .into_iter()
            .map(|n| {
                Path::new(&n)
                    .canonicalize()
                    .map_or(n, |r| r.to_string_lossy().into_owned())
            })
            .collect())
    }

    fn escuchas(&self, puerto: u16) -> Result<Vec<u32>, String> {
        let salida = correr(
            "lsof",
            &["-nP", &format!("-tiTCP:{puerto}"), "-sTCP:LISTEN"],
        )?;
        Ok(salida
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect())
    }

    fn direcciones(&self, pid: u32, puerto: u16) -> Result<Vec<String>, String> {
        let salida = correr(
            "lsof",
            &[
                "-nP",
                "-a",
                "-p",
                &pid.to_string(),
                &format!("-iTCP:{puerto}"),
                "-sTCP:LISTEN",
                "-Fn",
            ],
        )?;
        Ok(nombres(&salida))
    }

    fn grupo(&self, pid: u32) -> Option<u32> {
        correr("ps", &["-o", "pgid=", "-p", &pid.to_string()])
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    fn terminar(&mut self, pid: u32, grupo: bool) -> Result<bool, String> {
        let blanco = if grupo {
            match self.grupo(pid) {
                Some(g) => format!("-{g}"),
                None => return Ok(false),
            }
        } else {
            pid.to_string()
        };
        let estado = Command::new("kill")
            .args(["-TERM", "--", &blanco])
            .status()
            .map_err(|e| format!("kill: {e}"))?;
        Ok(estado.success())
    }

    fn esperar(&mut self, segundos: f64) {
        std::thread::sleep(Duration::from_secs_f64(segundos));
    }
}
