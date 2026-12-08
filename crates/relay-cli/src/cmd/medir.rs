//! `relay medir buzon|rojos-post-merge` (RUST-97): nativo, solo lectura.
//!
//! Espejo de `scripts/observe/measure.py` (borrado en el mismo PR). `--rol`
//! se resuelve con `relay-config` (como `roles.buzon_de_rol`); el alias `PO`
//! solo cambia el vivo (como `path_of`). `--hasta` por defecto es
//! hoy (UTC, sin zona local en std); la ventana se valida como Python.

#![forbid(unsafe_code)]

use super::metricas::valor;
use relay_config::roles;
use relay_core::entorno::{Reloj, Sistema};
use relay_observe::metricas::{fecha::Ts, medir};
use std::path::Path;

/// Primera palabra que no es valor de `--rol/--buzon/--desde/--hasta`.
fn gestion_de(args: &[String]) -> Option<String> {
    const VALOR: &[&str] = &["--rol", "--buzon", "--desde", "--hasta"];
    args.iter().enumerate().find_map(|(i, a)| {
        let es_valor = i > 0 && VALOR.contains(&args[i - 1].as_str());
        (!a.starts_with("--") && !es_valor).then(|| a.clone())
    })
}

fn uso() -> i32 {
    eprintln!(
        "uso: relay medir buzon <gestion> (--rol R | --buzon B) --desde AAAA-MM-DD [--hasta AAAA-MM-DD] [--json]"
    );
    eprintln!(
        "     relay medir rojos-post-merge <gestion> --desde AAAA-MM-DD [--hasta AAAA-MM-DD] [--json]"
    );
    2
}

fn hoy() -> String {
    Ts::parse(Sistema.ahora().as_str())
        .map(|t| t.fecha())
        .unwrap_or_default()
}

/// Buzón final de `--rol R` o `--buzon B` (`None` = uso inválido).
/// El nombre va crudo (el alias `PO` solo cambia el vivo, como `path_of`).
fn buzon_de(gestion: &Path, args: &[String]) -> Result<String, i32> {
    let rol = valor(args, "--rol");
    let buzon = valor(args, "--buzon");
    match (rol, buzon) {
        (Some(_), Some(_)) | (None, None) => Err(uso()),
        (Some(r), None) => {
            let config = leer_config(gestion)?;
            let vigentes = config.roles_vigentes();
            roles::buzon_de_rol(&vigentes, &r)
                .map(str::to_string)
                .ok_or_else(|| {
                    eprintln!("sin buzón declarado para el rol {r}");
                    2
                })
        }
        (None, Some(b)) => {
            if !medir::nombre_valido(&b) {
                eprintln!("medir: nombre de buzón inválido: {b}");
                return Err(2);
            }
            Ok(b)
        }
    }
}

fn leer_config(gestion: &Path) -> Result<relay_config::proyecto::ProyectoConfig, i32> {
    relay_config::proyecto::leer(gestion).map_err(|e| {
        eprintln!("medir: {e}");
        2
    })
}

fn ventana(args: &[String]) -> Result<(String, String), i32> {
    let Some(desde) = valor(args, "--desde") else {
        return Err(uso());
    };
    Ok((desde, valor(args, "--hasta").unwrap_or_else(hoy)))
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let (sub, resto) = match args.first().map(String::as_str) {
        Some("buzon") | Some("rojos-post-merge") => (args[0].clone(), &args[1..]),
        _ => return uso(),
    };
    let Some(gestion) = gestion_de(resto) else {
        return uso();
    };
    let Some(gestion) = Path::new(&gestion)
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
    else {
        eprintln!(
            "medir: no existe la gestión {}",
            resto.first().unwrap_or(&"?".to_string())
        );
        return 2;
    };
    let (desde, hasta) = match ventana(resto) {
        Ok(v) => v,
        Err(c) => return c,
    };
    let json = resto.iter().any(|a| a == "--json");
    if sub == "rojos-post-merge" {
        match medir::medir_rojos(&gestion, &desde, &hasta) {
            Err(e) => {
                eprintln!("medir: {e}");
                2
            }
            Ok(r) => {
                if json {
                    println!("{:#}", r.json());
                } else {
                    println!("{}", r.texto());
                }
                0
            }
        }
    } else {
        let buzon = match buzon_de(&gestion, resto) {
            Ok(b) => b,
            Err(c) => return c,
        };
        let po = match leer_config(&gestion) {
            Ok(c) => roles::buzon_de_rol(&c.roles_vigentes(), "po")
                .unwrap_or("PO")
                .to_string(),
            Err(c) => return c,
        };
        match medir::medir_buzon(&gestion, &buzon, &po, &desde, &hasta) {
            Err(e) => {
                eprintln!("medir: {e}");
                2
            }
            Ok(r) => {
                if json {
                    println!("{:#}", r.json());
                } else {
                    println!("{}", r.texto());
                }
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn rechaza_uso_invalido_sin_tocar_nada() {
        assert_eq!(run(&a(&[])), 2);
        assert_eq!(run(&a(&["buzon"])), 2);
        assert_eq!(run(&a(&["otro", "/tmp", "--desde", "2026-12-08"])), 2);
        assert_eq!(
            run(&a(&[
                "buzon",
                "/no/existe",
                "--buzon",
                "PM-a",
                "--desde",
                "2026-12-08"
            ])),
            2
        );
        let dir = std::env::temp_dir();
        let g = dir.display().to_string();
        assert_eq!(run(&a(&["buzon", &g, "--desde", "2026-12-08"])), 2);
        assert_eq!(
            run(&a(&[
                "buzon",
                &g,
                "--rol",
                "r",
                "--buzon",
                "b",
                "--desde",
                "2026-12-08"
            ])),
            2
        );
        assert_eq!(
            run(&a(&[
                "buzon",
                &g,
                "--buzon",
                "../x",
                "--desde",
                "2026-12-08"
            ])),
            2
        );
        assert_eq!(
            run(&a(&["buzon", &g, "--buzon", "PM-a", "--desde", "ayer"])),
            2
        );
    }
}
