//! Shared command output: the single usage/error exit shape every
//! subcommand used to copy, plus the mailbox stamp clock.

use relay_core::entorno::{Entorno, Reloj, Sistema};

/// Prints `texto` on stderr and returns the misuse exit code (`2`).
pub fn uso(texto: &str) -> i32 {
    eprintln!("{texto}");
    2
}

/// Prints `{prefijo}: {razon}` on stderr and returns the failure exit
/// code (`1`).
pub fn falla(prefijo: &str, razon: &str) -> i32 {
    eprintln!("{prefijo}: {razon}");
    1
}

/// Mailbox stamp (`YYYY-MM-DD HH:MM +0000`): `RELAY_INBOX_CUANDO` pins it
/// for the suite, otherwise the current UTC minute. Every `Sent` cell and
/// aviso fact that carries this shape reads it from here.
pub fn ahora_sello() -> String {
    let sistema = Sistema;
    if let Some(fixed) = sistema.var("RELAY_INBOX_CUANDO") {
        return fixed;
    }
    let iso = sistema.ahora().as_str().to_string();
    match iso.get(..16) {
        Some(minutes) => format!("{} +0000", minutes.replace('T', " ")),
        None => iso,
    }
}
