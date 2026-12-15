//! `relay mandate` (MANDATE-CORE, COMPROMISO-C2): standing orders as facts
//! of the event log.
//!
//! ```text
//! relay mandate open  --inbox DIR --by WHO --to WHO --words TEXT
//!                     [--epic DIR] [--ticket T]... [--until ISO] [--grant G]...
//! relay mandate close --inbox DIR MD-N [--reason R] [--by WHO]
//! relay mandate show  --inbox DIR [--to WHO]
//! ```
//!
//! The mandate stays the owner's literal order and its grants. It no
//! longer plans work (COMPROMISO-C2 deleted `next`, `nudge` and the
//! planner behind them): opening one ensures one open commitment per
//! in-scope ticket, held by the addressee and stamped `raiz = MD-N`, and
//! the commitments ladder pushes from there.

use crate::args::tomar;
use relay_core::entorno::Sistema;
use relay_engine::proyeccion::status::{ticket_rows, STATE_CELL};
use relay_log::mandato::{self, Alcance, Mandato};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const USO: &str = "usage: relay mandate open|close|show --inbox DIR ... (see `relay mandate` docs)";

/// Inbox root: `--inbox`, else `RELAY_INBOX`, else the cwd. A gestion root
/// resolves down to its inbox (`<gestion>/inbox`).
pub fn raiz(args: &[String]) -> PathBuf {
    use relay_core::entorno::Entorno;
    let raw = tomar(args, "--inbox")
        .or_else(|| Sistema.var("RELAY_INBOX"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    relay_core::inbox::resolve_inbox(&raw)
}

/// Current UTC instant conversion: `2026-12-06T08:00-03:00` (or `...:00Z`)
/// becomes UTC `2026-12-06T11:00:00Z`.
#[must_use]
pub fn a_utc(texto: &str) -> Option<String> {
    let t = texto.trim();
    let (fecha, resto) = t.split_once('T')?;
    let (hora, offset_min) = if let Some(h) = resto.strip_suffix('Z') {
        (h, 0i64)
    } else {
        let corte = resto.rfind(['+', '-'])?;
        let (h, o) = resto.split_at(corte);
        let signo = if o.starts_with('-') { -1 } else { 1 };
        let (oh, om) = o[1..].split_once(':').unwrap_or((&o[1..], "0"));
        (
            h,
            signo * (oh.parse::<i64>().ok()? * 60 + om.parse::<i64>().ok()?),
        )
    };
    let mut partes = fecha.split('-').map(|p| p.parse::<i64>());
    let (y, m, d) = (
        partes.next()?.ok()?,
        partes.next()?.ok()?,
        partes.next()?.ok()?,
    );
    let mut hp = hora.split(':').map(|p| p.parse::<i64>());
    let (hh, mm) = (hp.next()?.ok()?, hp.next()?.ok()?);
    let ss = hp.next().and_then(Result::ok).unwrap_or(0);
    // Days from civil via the single owner, then back: no clock, no
    // timezone database. The +719_468 shift is this fn's internal epoch
    // (its inverse below starts from the shifted count, as before).
    let dias = relay_core::entorno::dias_desde_civil(y, m, d) + 719_468;
    let total = dias * 86_400 + hh * 3_600 + mm * 60 + ss - offset_min * 60;
    let (dias, seg) = (total.div_euclid(86_400), total.rem_euclid(86_400));
    let era = dias.div_euclid(146_097);
    let doe = dias - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Some(format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        seg / 3_600,
        seg % 3_600 / 60,
        seg % 60
    ))
}

/// Tickets a mandate covers (COMPROMISO-C2): the explicit `--ticket` list
/// when it names any; otherwise every not-ended row of the epic's STATUS
/// board. A listed ticket set is the scope, even with an epic: the epic
/// is then only where the board could be read.
fn scope_tickets(inbox: &Path, m: &Mandato) -> Vec<String> {
    if !m.scope.tickets.is_empty() {
        return m.scope.tickets.clone();
    }
    let Some(epic) = &m.scope.epic else {
        return Vec::new();
    };
    let gestion = inbox.parent().unwrap_or(inbox);
    let texto = std::fs::read_to_string(gestion.join(epic).join("STATUS.md")).unwrap_or_default();
    let mut tickets = Vec::new();
    // Rows come normalized from `ticket_rows`: the `Estado` column is
    // already in cell 3 whatever the board's column order is.
    for (ticket, celdas) in ticket_rows(&texto) {
        if !(ticket
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
            && ticket.contains('-'))
        {
            continue;
        }
        let estado = celdas.get(STATE_CELL).map(String::as_str).unwrap_or("");
        let ended = ["closed", "dropped", "deferred"]
            .iter()
            .any(|f| estado.to_lowercase().starts_with(f));
        if !ended && !tickets.iter().any(|t| t == &ticket) {
            tickets.push(ticket);
        }
    }
    tickets
}

/// Ensure one open commitment per in-scope ticket, held by the mandate's
/// addressee and stamped with the mandate as `raiz` (COMPROMISO-C2).
/// Best-effort like the launcher's own ensure: the mandate is already a
/// fact of the log, and a failure here leaves the board pass to ensure
/// the same ticket from its row.
fn ensure_scope_commitments(inbox: &Path, m: &Mandato) {
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(inbox)) else {
        return;
    };
    let facts = relay_avisos::siguiente::Hechos::default();
    for ticket in scope_tickets(inbox, m) {
        let object = format!("ticket:{ticket}");
        if !relay_log::compromiso::objeto_valido(&object) {
            continue;
        }
        let message_id = format!("mandate:{}:{ticket}", m.id);
        let _ = relay_avisos::compromiso::asegurar_con_raiz(
            &base,
            &relay_avisos::compromiso::EnsureRequest {
                holder: &m.to,
                message_id: &message_id,
                sender: &m.by,
                when: &m.opened,
                object: &object,
                origin: "mandate",
                facts: &facts,
            },
            &m.id,
        );
    }
}

fn imprimir(valor: &Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string_pretty(valor).unwrap_or_default()
    );
    0
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    // An explicit `--inbox` goes through the single chokepoint, so a flag
    // or an id answers the exact usage (exit 2) instead of creating a
    // directory under it. The environment and the working directory keep
    // today's resolution.
    if let Some(dir) = tomar(args, "--inbox") {
        if let Err(texto) = relay_core::inbox::require_inbox_arg(Some(&dir), USO) {
            return crate::salida::uso(&texto);
        }
    }
    let inbox = raiz(args);
    let resultado = match args.first().map(String::as_str) {
        Some("open") => abrir(&inbox, args),
        Some("close") => cerrar(&inbox, args),
        Some("show") => mostrar(&inbox, args),
        _ => return crate::salida::uso(USO),
    };
    match resultado {
        Ok(valor) => imprimir(&valor),
        Err(e) => crate::salida::falla("relay mandate", &e),
    }
}

fn abrir(inbox: &Path, args: &[String]) -> Result<Value, String> {
    let (Some(by), Some(to), Some(words)) = (
        tomar(args, "--by"),
        tomar(args, "--to"),
        tomar(args, "--words"),
    ) else {
        return Err("open needs --by, --to and --words".into());
    };
    let until = match tomar(args, "--until") {
        Some(t) => Some(a_utc(&t).ok_or(format!(
            "--until {t}: use ISO with offset, e.g. 2026-12-06T08:00-03:00"
        ))?),
        None => None,
    };
    let nuevo = Mandato {
        id: String::new(),
        by,
        to,
        words,
        scope: Alcance {
            epic: tomar(args, "--epic"),
            tickets: crate::args::tomar_todos(args, "--ticket"),
        },
        until,
        grants: crate::args::tomar_todos(args, "--grant"),
        opened: relay_core::entorno::now_stamp(),
    };
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let m = mandato::abrir(&mut base, nuevo).map_err(|e| e.to_string())?;
    drop(base);
    ensure_scope_commitments(inbox, &m);
    serde_json::to_value(m).map_err(|e| e.to_string())
}

fn cerrar(inbox: &Path, args: &[String]) -> Result<Value, String> {
    let id = args
        .get(1)
        .filter(|a| a.starts_with("MD-"))
        .ok_or("close needs MD-N")?;
    let motivo = tomar(args, "--reason").unwrap_or_else(|| "owner".into());
    let por = tomar(args, "--by").unwrap_or_else(|| "owner".into());
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let hecho = mandato::cerrar(
        &mut base,
        id,
        &motivo,
        &por,
        &relay_core::entorno::now_stamp(),
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({"closed": hecho, "id": id}))
}

fn mostrar(inbox: &Path, args: &[String]) -> Result<Value, String> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let lista =
        mandato::vigentes(&base, &relay_core::entorno::now_stamp()).map_err(|e| e.to_string())?;
    let para = tomar(args, "--to");
    let lista: Vec<_> = lista
        .into_iter()
        .filter(|m| para.as_ref().is_none_or(|p| &m.to == p))
        .collect();
    serde_json::to_value(lista).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_tickets_follows_the_header_on_reordered_boards() {
        let dir = tempfile::tempdir().unwrap();
        let gest = dir.path();
        std::fs::create_dir_all(gest.join("inbox")).unwrap();
        std::fs::create_dir_all(gest.join("epic-optim")).unwrap();
        std::fs::write(
            gest.join("epic-optim").join("STATUS.md"),
            "| Linea | PM | Fase | Lane | Estado |\n|---|---|---|---|---|\n\
             | D-319 | PM-calidad | f | skill agent-relay fix/x | closed |\n\
             | E-7 | PM-calidad | f | pm/b | in progress |\n",
        )
        .unwrap();
        let m = Mandato {
            id: "MD-1".to_string(),
            by: "owner".to_string(),
            to: "claude".to_string(),
            words: "x".to_string(),
            scope: Alcance {
                epic: Some("epic-optim".to_string()),
                tickets: Vec::new(),
            },
            until: None,
            grants: Vec::new(),
            opened: "2026-12-14T00:00:00Z".to_string(),
        };
        assert_eq!(
            scope_tickets(&gest.join("inbox"), &m),
            vec!["E-7".to_string()]
        );
    }

    #[test]
    fn local_time_with_offset_becomes_utc() {
        assert_eq!(
            a_utc("2026-12-06T08:00-03:00").as_deref(),
            Some("2026-12-06T11:00:00Z")
        );
        assert_eq!(
            a_utc("2026-12-31T23:30-03:00").as_deref(),
            Some("2027-01-01T02:30:00Z")
        );
        assert_eq!(
            a_utc("2026-12-06T08:00:00Z").as_deref(),
            Some("2026-12-06T08:00:00Z")
        );
        assert_eq!(a_utc("mañana"), None);
    }
}
