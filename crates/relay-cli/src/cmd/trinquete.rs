//! `relay trinquete list|suite` (RUST-DIST-AWAY): the known-failures ratchet.
//!
//! `list <list> <parent>` exits 1 when the commit under test names a failure
//! its parent did not (the list can only shrink). `suite <log> <list>`
//! checks the failures of a log against the list (`--fail-re` and
//! `--summary-re` override the `node --test` defaults); `--junit <report>`
//! reads them from a JUnit report instead, runner-agnostic. Exit 0 is green.

use std::path::PathBuf;

use relay_gate::ratchet;

const USO: &str = "usage: relay trinquete <list|suite> ...\n\
    relay trinquete list <list> <parent>\n\
    relay trinquete suite <log> <list> [--fail-re RE] [--summary-re RE]\n\
    relay trinquete suite --junit <report> <list>";

fn opcion(args: &[String], nombre: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == nombre)
        .map(|w| w[1].clone())
}

fn posicionales(args: &[String]) -> Vec<&String> {
    let mut fuera = Vec::new();
    let mut resto: &[String] = args;
    while let Some((primero, cola)) = resto.split_first() {
        if primero == "--fail-re" || primero == "--summary-re" || primero == "--junit" {
            resto = cola.get(1..).unwrap_or(&[]);
        } else if primero.starts_with("--") {
            resto = cola;
        } else {
            fuera.push(primero);
            resto = cola;
        }
    }
    fuera
}

fn rechaza(mensaje: &str, nombres: &[String]) -> i32 {
    eprintln!("trinquete: {mensaje}");
    for nombre in nombres {
        eprintln!("  {nombre}");
    }
    1
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("{USO}");
        return 2;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USO}");
        return 0;
    }
    match args.first().map(String::as_str) {
        Some("list") => {
            let pos = posicionales(&args[1..]);
            if pos.len() != 2 {
                eprintln!("{USO}");
                return 2;
            }
            let (actual, padre) = match (
                ratchet::leer_conocidos(PathBuf::from(pos[0]).as_path()),
                ratchet::leer_conocidos(PathBuf::from(pos[1]).as_path()),
            ) {
                (Ok(actual), Ok(padre)) => (actual, padre),
                (Err(e), _) | (_, Err(e)) => {
                    eprintln!("trinquete: {e}");
                    return 1;
                }
            };
            match ratchet::check_list(&actual, &padre) {
                Ok(()) => 0,
                Err(alta) => rechaza(
                    "the known-failures list can only shrink; this commit adds:",
                    &alta,
                ),
            }
        }
        Some("suite") => {
            let resto = &args[1..];
            let junit = opcion(resto, "--junit");
            let fail_re =
                opcion(resto, "--fail-re").unwrap_or_else(|| ratchet::NODE_FAIL.to_string());
            let summary_re =
                opcion(resto, "--summary-re").unwrap_or_else(|| ratchet::NODE_SUMMARY.to_string());
            if let Some(reporte) = junit {
                let pos = posicionales(resto);
                let Some(lista) = pos.first() else {
                    eprintln!("{USO}");
                    return 2;
                };
                let conocidos = match ratchet::leer_conocidos(PathBuf::from(lista).as_path()) {
                    Ok(conocidos) => conocidos,
                    Err(e) => {
                        eprintln!("trinquete: {e}");
                        return 1;
                    }
                };
                let fallos = match ratchet::fallos_junit(PathBuf::from(&reporte).as_path()) {
                    Ok(fallos) => fallos,
                    Err((mensaje, nombres)) => return rechaza(&mensaje, &nombres),
                };
                return match ratchet::check_suite(&fallos, &conocidos) {
                    Ok(()) => 0,
                    Err((mensaje, nombres)) => rechaza(&mensaje, &nombres),
                };
            }
            let pos = posicionales(resto);
            if pos.len() != 2 {
                eprintln!("{USO}");
                return 2;
            }
            let log = match ratchet::leer_log(PathBuf::from(pos[0]).as_path()) {
                Ok(log) => log,
                Err(e) => {
                    eprintln!("trinquete: {e}");
                    return 1;
                }
            };
            let conocidos = match ratchet::leer_conocidos(PathBuf::from(pos[1]).as_path()) {
                Ok(conocidos) => conocidos,
                Err(e) => {
                    eprintln!("trinquete: {e}");
                    return 1;
                }
            };
            match ratchet::suite_log(&log, &conocidos, &fail_re, &summary_re) {
                Ok(()) => 0,
                Err((mensaje, nombres)) => rechaza(&mensaje, &nombres),
            }
        }
        _ => {
            eprintln!("{USO}");
            2
        }
    }
}
