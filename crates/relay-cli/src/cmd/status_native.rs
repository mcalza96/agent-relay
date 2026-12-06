//! `relay status` as a native command (RUST-70).
//!
//! End-to-end row commands: argument parsing, board reads and writes on
//! disk, and the commit live here. The pure decisions stay in `relay-board`;
//! the derivation facts come from [`super::status_eval`]. The Python side
//! folds into one-line bridges calling back into this module through
//! `--payload-json`, so both surfaces share the same file behavior.
#![forbid(unsafe_code)]

use clap::{Parser, Subcommand};
use relay_board::archivo;
use relay_board::status::{self};
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_git::{Git, GitCli};
use std::path::Path;

use super::status_eval;
use super::status_filas;

/// Board command: the same eight subcommands `status.py` offers.
#[derive(Debug, Parser)]
#[command(name = "relay status", about = "board rows (native, RUST-70)")]
struct Cli {
    #[command(subcommand)]
    comando: Comando,
}

/// Subcommands and help kept identical to `status.py --help`.
#[derive(Debug, Subcommand)]
enum Comando {
    /// escribe una decisión a mano (deferred/dropped/returned)
    Marcar {
        raiz: String,
        ticket: String,
        estado: String,
        #[arg(long)]
        nota: Option<String>,
    },
    /// devuelve una fila deferred al flujo derivado
    Reactivar {
        raiz: String,
        ticket: String,
        #[arg(long)]
        nota: String,
    },
    /// agrega una fila nueva al STATUS de la épica del ticket
    Alta {
        raiz: String,
        ticket: String,
        #[arg(long)]
        titulo: String,
        #[arg(long)]
        pm: String,
        #[arg(long, default_value = "—")]
        depende: String,
    },
    /// reemplaza la celda «Depende» de una fila
    Depende {
        raiz: String,
        ticket: String,
        /// IDs separados por comas, o — para ninguna
        deps: String,
    },
    /// cambia el PM dueño (celda Lane) de una fila
    Reasignar {
        raiz: String,
        ticket: String,
        /// buzón del PM, ej. PM-rust
        pm: String,
    },
    /// marca las filas con estado no reconocido
    Revisar { raiz: String },
    /// informa las filas cuyo estado escrito difiere del derivado
    Migrar { raiz: String },
    /// deriva con origin/main y con el head sobre la misma gestión
    SinRetroceso {
        project: String,
        head: String,
        /// raíz de gestión del pedido (inbox)
        root: String,
        #[arg(long, default_value = "origin/main")]
        main: String,
    },
}

/// Run the native board command; returns the process exit code.
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_con(args, &GitCli, &Sistema, &Sistema)
}

/// Same command with injected seams (tests drive tempdirs and doubles).
pub fn ejecutar_con(
    args: &[String],
    git: &impl Git,
    entorno: &impl Entorno,
    reloj: &impl Reloj,
) -> i32 {
    let cli = match Cli::try_parse_from(std::iter::once(&"relay status".to_string()).chain(args)) {
        Ok(cli) => cli,
        Err(e) => {
            let _ = e.print();
            return e.exit_code();
        }
    };
    match cli.comando {
        Comando::Marcar {
            raiz,
            ticket,
            estado,
            nota,
        } => match marcar(git, reloj, &raiz, &ticket, &estado, nota.as_deref(), None) {
            Ok(salida) => {
                println!("{salida}");
                0
            }
            Err(e) => falla(e),
        },
        Comando::Reactivar { raiz, ticket, nota } => {
            match reactivar(git, entorno, reloj, &raiz, &ticket, &nota, None) {
                Ok((salida, _)) => {
                    println!("{salida}");
                    0
                }
                Err(e) => falla(e),
            }
        }
        Comando::Alta {
            raiz,
            ticket,
            titulo,
            pm,
            depende,
        } => {
            match status_filas::alta(
                git, entorno, reloj, &raiz, &ticket, &titulo, &pm, &depende, None,
            ) {
                Ok(salida) => {
                    println!("{salida}");
                    0
                }
                Err(e) => falla(e),
            }
        }
        Comando::Depende { raiz, ticket, deps } => {
            match status_filas::depende(git, &raiz, &ticket, &deps) {
                Ok(salida) => {
                    println!("{salida}");
                    0
                }
                Err(e) => falla(e),
            }
        }
        Comando::Reasignar { raiz, ticket, pm } => {
            match status_filas::reasignar(git, &raiz, &ticket, &pm) {
                Ok(salida) => {
                    println!("{salida}");
                    0
                }
                Err(e) => falla(e),
            }
        }
        Comando::Revisar { raiz } => {
            let flags = status_filas::revisar(&raiz, entorno);
            for flag in &flags {
                println!("FLAG {flag}");
            }
            if flags.is_empty() {
                println!("ok");
                0
            } else {
                1
            }
        }
        Comando::Migrar { raiz } => {
            match status_filas::migrar(git, &raiz, entorno, &std::collections::BTreeMap::new()) {
                Ok(cambios) => {
                    if cambios.is_empty() {
                        println!("ok");
                    } else {
                        for cambio in cambios {
                            println!("{cambio}");
                        }
                    }
                    0
                }
                Err(e) => falla(e),
            }
        }
        Comando::SinRetroceso {
            project,
            head,
            root,
            main,
        } => match super::status_freno::frenar(git, entorno, &project, &head, &root, &main, None) {
            Ok((estado, nota, retrocedidos)) => {
                println!("{nota}");
                for ticket in retrocedidos {
                    println!("RETROCESO {ticket}");
                }
                match estado.as_str() {
                    "ok" => 0,
                    "rojo" => 1,
                    _ => 2,
                }
            }
            Err(e) => falla(e),
        },
    }
}

/// A business rejection prints `error: ...` and exits 2, like `status.main`.
pub(crate) fn falla(error: anyhow::Error) -> i32 {
    eprintln!("error: {error:#}");
    2
}

/// Single-row lookup: exactly one live row, else the Python rejection.
pub(crate) fn fila_unica(
    gestion: &Path,
    ticket: &str,
) -> anyhow::Result<relay_board::archivo::Hallazgo> {
    let filas =
        archivo::hallar(gestion, ticket, "STATUS.md").map_err(|e| anyhow::anyhow!("{e}"))?;
    if filas.is_empty() {
        anyhow::bail!("{ticket}: sin fila en los epic-*/STATUS.md");
    }
    if filas.len() > 1 {
        let rutas: Vec<String> = filas.iter().map(|f| f.ruta.display().to_string()).collect();
        anyhow::bail!("{ticket}: fila duplicada en {}", rutas.join(", "));
    }
    Ok(filas.into_iter().next().expect("una fila"))
}

/// Write one decided cell and commit it (`_escribir_decision`).
pub(crate) fn escribir_decision(
    git: &impl Git,
    gestion: &Path,
    ruta: &Path,
    ticket: &str,
    decision: &status::Decision,
    verbo: &str,
    estado: &str,
) -> anyhow::Result<String> {
    let contenido = archivo::leer(ruta).map_err(|e| anyhow::anyhow!("{e}"))?;
    let nuevo = status::escribir_celda(&contenido, ticket, &decision.texto, &decision.actualizado)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let lineas: Vec<String> = nuevo.split('\n').map(str::to_string).collect();
    archivo::guardar(ruta, &contenido, &lineas).map_err(|e| match e {
        relay_board::status::Error::Cambio => {
            anyhow::anyhow!(
                "{ticket}: no se escribió; otro proceso movió {ruta}, reintenta",
                ruta = ruta.display()
            )
        }
        relay_board::status::Error::Rechazo(m) => anyhow::anyhow!("{m}"),
    })?;
    let rel = ruta
        .strip_prefix(gestion)
        .map_or(ruta.display().to_string(), |r| r.display().to_string());
    super::status_sync::comprometer(
        git,
        gestion,
        &[rel],
        &format!("gestion: status.py {verbo} {ticket} {estado}"),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(format!(
        "{ticket}: {} → {estado} en {ruta}",
        decision.anterior,
        ruta = ruta.display()
    ))
}

/// `marcar`: validate, decide, write, commit.
pub fn marcar(
    git: &impl Git,
    reloj: &impl Reloj,
    raiz: &str,
    ticket: &str,
    nuevo: &str,
    nota: Option<&str>,
    hoy: Option<&str>,
) -> anyhow::Result<String> {
    status::validar_marcar(ticket, nuevo, nota).map_err(|e| anyhow::anyhow!("{e}"))?;
    let gestion = status_eval::gestion_de(raiz);
    let hallazgo = fila_unica(&gestion, ticket)?;
    let ahora = status_eval::ahora_fmt(reloj);
    let decision = status::decidir(ticket, &hallazgo.celdas, nuevo, nota, hoy, &ahora, "marcar")
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    escribir_decision(
        git,
        &gestion,
        &hallazgo.ruta,
        ticket,
        &decision,
        "marcar",
        nuevo,
    )
}

/// `reactivar`: derive over `pending`, decide, write, commit.
pub fn reactivar(
    git: &impl Git,
    entorno: &impl Entorno,
    reloj: &impl Reloj,
    raiz: &str,
    ticket: &str,
    nota: &str,
    hoy: Option<&str>,
) -> anyhow::Result<(String, String)> {
    if nota.trim().is_empty() {
        anyhow::bail!("{ticket}: reactivar exige --nota con el porqué");
    }
    let gestion = status_eval::gestion_de(raiz);
    let root = status_eval::inbox_de(&gestion);
    let (derivado, _motivo) = status_eval::derivar_ticket(
        git,
        &gestion,
        &root,
        ticket,
        "pending",
        entorno,
        &mut status_eval::Ascendientes::new(),
        None,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let base = nota.split_whitespace().collect::<Vec<_>>().join(" ");
    let hallazgo = fila_unica(&gestion, ticket)?;
    let ahora = status_eval::ahora_fmt(reloj);
    let decision = status::decidir(
        ticket,
        &hallazgo.celdas,
        &derivado,
        Some(&format!("reactivado: {base}")),
        hoy,
        &ahora,
        "reactivar",
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    escribir_decision(
        git,
        &gestion,
        &hallazgo.ruta,
        ticket,
        &decision,
        "reactivar",
        &derivado,
    )
    .map(|salida| (salida, derivado))
}
