//! `relay compromiso mios <inbox> --buzon B` (COMPROMISO-C2): the holder's
//! open commitments, one short line each.
//!
//! The single read the stop hook and the opencode idle plugin ask: who
//! owes what, since when it has been quiet, and the next action
//! `relay-avisos`' `siguiente` derives from the row's producer facts.
//! Read-only; an empty answer prints nothing.

use crate::args::tomar;
use relay_log::compromiso::Encargo;
use std::path::{Path, PathBuf};

fn uso() -> i32 {
    eprintln!("{USO}");
    2
}

const USO: &str = "usage: relay compromiso mios <inbox> --buzon BUXON [--empuje]";

/// One short line for an open commitment: holder, object (or the message
/// id when the row carries none), quiet-since, and its next action.
pub fn line_for(inbox: &Path, e: &Encargo) -> String {
    let po = relay_config::po_de_en(inbox);
    let hechos = relay_avisos::siguiente::hechos_de(e);
    let accion = relay_avisos::siguiente::siguiente(e.objeto.as_deref(), &hechos);
    let text = relay_avisos::siguiente::texto(&accion, e, &inbox.to_string_lossy(), &po)
        .replace('\n', " ");
    let object = e.objeto.as_deref().unwrap_or(&e.id);
    format!(
        "{} {} quiet-since {}: {}",
        e.para,
        object,
        e.quieto_desde(),
        text
    )
}

/// The holder's open commitments as `line_for` lines, oldest first.
pub fn mios_lines(inbox: &Path, buzon: &str) -> Result<Vec<String>, String> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let rows = relay_log::compromiso::abiertas_de(&base, buzon).map_err(|e| e.to_string())?;
    let po = relay_config::po_de_en(inbox);
    Ok(rows
        .iter()
        .map(|e| {
            // EMPUJE-ESPERA-PO: the live wait shows in `mios` at once, not
            // only after the drain pass syncs the fact onto the row.
            let mut fila = e.clone();
            if let Some(objeto) = e.objeto.as_deref() {
                if let Some(detalle) =
                    relay_avisos::siguiente::espera_po_vivo(&base, buzon, objeto, &po)
                {
                    let mut hechos = relay_avisos::siguiente::hechos_de(e);
                    hechos.waiting_po = Some(detalle);
                    if let Ok(json) = serde_json::to_string(&hechos) {
                        fila.hechos = Some(json);
                    }
                }
            }
            line_for(inbox, &fila)
        })
        .collect())
}

/// Inbox root for `mios`: the explicit `--inbox`, else the positional
/// argument, else the mandate resolution (`--inbox`, `RELAY_INBOX`, cwd).
/// Explicit paths go through the single chokepoint, so a flag (`--buzon`
/// spilling into the positional) or an id answers the exact usage
/// (exit 2) instead of creating a directory under it. A gestion root
/// resolves down to its inbox.
fn inbox_of(args: &[String]) -> Result<PathBuf, String> {
    if let Some(raw) = tomar(args, "--inbox") {
        return relay_core::inbox::require_inbox_arg(Some(&raw), USO);
    }
    if let Some(raw) = crate::args::posicional(args, &["--inbox", "--buzon"]) {
        return relay_core::inbox::require_inbox_arg(Some(&raw), USO);
    }
    Ok(crate::mandate::raiz(args))
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("mios") {
        return uso();
    }
    let Some(buzon) = tomar(args, "--buzon") else {
        return uso();
    };
    let inbox = match inbox_of(&args[1..]) {
        Ok(resuelto) => resuelto,
        Err(texto) => {
            eprintln!("{texto}");
            return 2;
        }
    };
    // DETENER-ABORTA-SESION: the idle push (`--empuje`) never prompts a
    // proven-stopped dev; a relaunch (new request) is what re-enables it.
    let empuje = args.iter().any(|a| a == "--empuje");
    if empuje
        && buzon
            .strip_prefix("dev-")
            .is_some_and(|ticket| relay_log::detenido_ticket_at(&inbox, ticket))
    {
        return 0;
    }
    match mios_lines(&inbox, &buzon) {
        Ok(lines) => {
            // `--empuje`: the adapter's idle push. EMPUJE-UNICO prints only
            // the lines not pushed inside the window, so an idle PM is not
            // re-woken by the same line every idle.
            let ahora = relay_core::entorno::epoch_now();
            for line in lines {
                if !empuje || relay_engine_servicio::sondeo::empuje(&inbox, &buzon, &line, ahora) {
                    println!("{line}");
                }
            }
            0
        }
        Err(e) => {
            eprintln!("relay compromiso mios: {e}");
            1
        }
    }
}
