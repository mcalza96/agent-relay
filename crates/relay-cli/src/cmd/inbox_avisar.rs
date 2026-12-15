//! `relay inbox avisar`: the production door over
//! [`relay_avisos::envio::enviar`] (routing + dedup + replacement + wake).
//! Callers invoke this subcommand for the notice instead of importing the
//! routing. The notice world is
//! [`relay_engine::avisos_real::EntornoReal`], the same one every engine
//! writer shares.
//!
//! `relay inbox avisar <root> --clase C --remitente R --texto T
//! [--pm P] [--ticket K] [--pr N] [--objeto O] [--head H] [--hecho F]`:
//! prints the id of the row written (or reused) and exits 0; a consultable
//! class prints nothing. Misuse exits 2, a rejected notice exits 1.

use relay_avisos::envio::Envio;
use relay_engine::avisos_real::EntornoReal;

/// Value flags of this subcommand.
const VALUE_FLAGS: &[&str] = &[
    "--clase",
    "--remitente",
    "--texto",
    "--pm",
    "--ticket",
    "--pr",
    "--objeto",
    "--head",
    "--hecho",
];

const USO: &str =
    "usage: relay inbox avisar <root> --clase CLASE --remitente REMITENTE --texto TEXTO \
     [--pm BUZON] [--ticket ID] [--pr N] [--objeto OBJETO] [--head HEAD] [--hecho HECHO]";

/// Native subcommand entry point.
pub fn run(args: &[String]) -> i32 {
    let crate::args::Parseados { pos, flags, .. } =
        crate::args::parsear(args, VALUE_FLAGS, &[], None, &[]);
    let Some(root) = pos.first() else {
        return crate::salida::uso(USO);
    };
    let (Some(clase), Some(remitente), Some(texto)) = (
        flags.get("--clase"),
        flags.get("--remitente"),
        flags.get("--texto"),
    ) else {
        return crate::salida::uso(USO);
    };
    if root.starts_with('-') || clase.is_empty() || remitente.is_empty() || texto.is_empty() {
        return crate::salida::uso(USO);
    }
    let pr: Option<u64> = match flags.get("--pr") {
        None => None,
        Some(raw) => match raw.parse() {
            Ok(n) => Some(n),
            Err(_) => {
                return crate::salida::falla("relay inbox avisar", &format!("invalid --pr {raw:?}"))
            }
        },
    };
    let resolved = match relay_core::inbox::require_inbox_arg(Some(root), USO) {
        Ok(resuelto) => resuelto,
        Err(texto) => return crate::salida::uso(&texto),
    };
    let entorno = EntornoReal {
        root: resolved.clone(),
        relay: crate::alarma::relay_para_despertar(),
    };
    let envio = Envio {
        clase,
        remitente,
        texto,
        ticket: flags.get("--ticket").map(String::as_str),
        pr,
        pm: flags.get("--pm").map(String::as_str),
        objeto: flags.get("--objeto").map(String::as_str),
        head: flags.get("--head").map(String::as_str),
        hecho: flags.get("--hecho").map(String::as_str),
    };
    match relay_avisos::envio::enviar(&resolved, &envio, &entorno) {
        Ok(Some(mid)) => {
            println!("{mid}");
            0
        }
        Ok(None) => 0,
        Err(e) => crate::salida::falla("relay inbox avisar", &e),
    }
}
