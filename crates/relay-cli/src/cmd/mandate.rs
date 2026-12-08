//! `relay mandate` (MANDATE-CORE): standing orders as facts of the event log.
//!
//! ```text
//! relay mandate open  --inbox DIR --by WHO --to WHO --words TEXT
//!                     [--epic DIR] [--ticket T]... [--until ISO] [--grant G]...
//! relay mandate close --inbox DIR MD-N [--reason R] [--by WHO]
//! relay mandate show  --inbox DIR [--to WHO]
//! relay mandate next  --inbox DIR --to WHO
//! relay mandate nudge --inbox DIR --to WHO [--send]
//! ```
//!
//! `next` is the pull side of the design: what the addressee can do now
//! inside the mandate's scope, from the launch query and the epic board.
//! It never chooses work of its own; the selection is the planner's.

use relay_core::entorno::{Reloj, Sistema};
use relay_log::mandato::{self, Alcance, Mandato};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn uso() -> i32 {
    eprintln!(
        "usage: relay mandate open|close|show|next|nudge --inbox DIR ... (see `relay mandate` docs)"
    );
    2
}

fn tomar(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn todos(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .collect()
}

/// Inbox root: `--inbox`, else `RELAY_INBOX`, else the cwd. A gestion root
/// resolves down to its inbox (`<gestion>/inbox`).
pub fn raiz(args: &[String]) -> PathBuf {
    use relay_core::entorno::Entorno;
    let raw = tomar(args, "--inbox")
        .or_else(|| Sistema.var("RELAY_INBOX"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    relay_core::inbox::resolve_inbox(&raw)
}

/// Current UTC instant, `YYYY-MM-DDTHH:MM:SSZ`.
pub fn ahora() -> String {
    Sistema.ahora().as_str().to_string()
}

/// `2026-12-06T08:00-03:00` (or `...:00Z`) → UTC `2026-12-06T11:00:00Z`.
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
    // Days from civil (Hinnant), then back: no clock, no timezone database.
    let (yy, mp) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let dias = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy;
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

/// What the addressee can do now, and what is in scope but blocked.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Siguiente {
    /// Actions, most direct first.
    pub next: Vec<String>,
    /// In scope, not doable now, with the planner's reason.
    pub blocked: Vec<String>,
}

/// Open rows of an epic board: `(ticket, pm, state)` not closed nor dropped.
#[must_use]
pub fn filas_abiertas(status: &str) -> Vec<(String, String, String)> {
    status
        .lines()
        .filter(|l| l.starts_with("| "))
        .filter_map(|l| {
            let celdas: Vec<&str> = l.split('|').map(str::trim).collect();
            let ticket = celdas.get(1)?.split_whitespace().next()?.to_string();
            let estado = celdas.get(4)?.to_string();
            let abierto = !["closed", "dropped", "deferred"]
                .iter()
                .any(|f| estado.starts_with(f));
            let es_ticket = ticket
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase())
                && ticket.contains('-');
            (abierto && es_ticket)
                .then(|| (ticket, celdas.get(2).unwrap_or(&"").to_string(), estado))
        })
        .collect()
}

/// A listed ticket set is the scope, even with an epic: the epic is then only
/// where the board is read. Without tickets, the whole epic is the scope.
fn en_alcance(alcance: &Alcance, ticket: &str, del_epic: &[String]) -> bool {
    if alcance.tickets.is_empty() {
        del_epic.iter().any(|t| t == ticket)
    } else {
        alcance.tickets.iter().any(|t| t == ticket)
    }
}

/// Pure: the mandate's next work from the launch rows and the epic board.
#[must_use]
/// Tickets with a receipt already integrated in main (`cerrado-por: integracion-*`):
/// their written row may still say «in progress» until the fondo syncs it.
pub fn integrados(inbox: &Path) -> BTreeSet<String> {
    relay_engine::proyeccion::recibos::leer_recibos(inbox)
        .iter()
        .filter(|(_, d)| {
            d.get("cerrado-por")
                .and_then(Value::as_str)
                .is_some_and(|c| c.starts_with("integracion"))
        })
        .map(|(id, d)| {
            d.get("ticket")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map_or_else(
                    || id.split("--").next().unwrap_or("").to_string(),
                    str::to_string,
                )
        })
        .collect()
}

pub fn siguiente(
    m: &Mandato,
    lanzables: &Value,
    status: &str,
    integrados: &BTreeSet<String>,
) -> Siguiente {
    let abiertas = filas_abiertas(status);
    let del_epic: Vec<String> = if m.scope.epic.is_some() {
        status
            .lines()
            .filter_map(|l| {
                l.split('|')
                    .nth(1)?
                    .split_whitespace()
                    .next()
                    .map(str::to_string)
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut fuera = Siguiente::default();
    let mut vistos: Vec<String> = Vec::new();
    let filas = lanzables
        .get("filas")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for fila in &filas {
        let ticket = fila.get("ticket").and_then(Value::as_str).unwrap_or("");
        if !en_alcance(&m.scope, ticket, &del_epic) {
            continue;
        }
        vistos.push(ticket.to_string());
        let pm = fila.get("pm").and_then(Value::as_str).unwrap_or("?");
        match fila.get("motivo").and_then(Value::as_str) {
            None => fuera.next.push(format!("launch {ticket} (PM {pm})")),
            Some(motivo) => fuera.blocked.push(format!("{ticket}: {motivo}")),
        }
    }
    for (ticket, pm, estado) in abiertas {
        if vistos.contains(&ticket) || integrados.contains(&ticket) {
            continue;
        }
        let listado = m.scope.tickets.contains(&ticket);
        if (m.scope.epic.is_none() || !m.scope.tickets.is_empty()) && !listado {
            continue;
        }
        fuera
            .next
            .push(format!("advance {ticket} ({pm}: {estado})"));
    }
    if fuera.next.is_empty() {
        if let Some(epic) = &m.scope.epic {
            fuera.next.push(format!(
                "{epic} has no launchable or open ticket: write the next ones from its plan, or close the mandate"
            ));
        }
    }
    fuera
}

/// The addressee's live mandate and its next work, read from disk.
pub fn consultar(inbox: &Path, para: &str) -> Result<Option<(Mandato, Siguiente)>, String> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let Some(m) = mandato::vigente(&base, para, &ahora()).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let gestion = inbox.parent().unwrap_or(inbox).to_path_buf();
    let status = m
        .scope
        .epic
        .as_ref()
        .and_then(|e| std::fs::read_to_string(gestion.join(e).join("STATUS.md")).ok())
        .unwrap_or_default();
    let vacio: Vec<String> = Vec::new();
    let filas = crate::lanzables::filas(
        &gestion,
        &crate::lanzables::casa_de(&vacio),
        &crate::lanzables::memo_de(&vacio),
    )
    .unwrap_or_else(|_| json!({"filas": []}));
    let s = siguiente(&m, &filas, &status, &integrados(inbox));
    Ok(Some((m, s)))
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
    let inbox = raiz(args);
    let resultado = match args.first().map(String::as_str) {
        Some("open") => abrir(&inbox, args),
        Some("close") => cerrar(&inbox, args),
        Some("show") => mostrar(&inbox, args),
        Some("next") => match tomar(args, "--to") {
            Some(para) => consultar(&inbox, &para).map(|r| match r {
                None => json!({"mandate": null}),
                Some((m, s)) => json!({"mandate": m, "next": s.next, "blocked": s.blocked}),
            }),
            None => return uso(),
        },
        // MANDATO-OPENCODE: an idle harness session asks whether to go on;
        // the same next list pushed more than TOPE_EMPUJES times with no new
        // commit in between answers null (the first time, with `stalled`).
        Some("nudge") => match tomar(args, "--to") {
            Some(para) => Ok(empujar(&inbox, &para, args.iter().any(|a| a == "--send"))),
            None => return uso(),
        },
        _ => return uso(),
    };
    match resultado {
        Ok(valor) => imprimir(&valor),
        Err(e) => {
            eprintln!("relay mandate: {e}");
            1
        }
    }
}

/// The mandate's next work for an idle session; with `--send` it lands as an
/// `[encargo]` in the addressee's mailbox, which wakes it like any message.
/// Without `--send` it is a dry consult: the reason that would be pushed
/// and its current count, with nothing written (the cap is not spent).
fn empujar(inbox: &Path, para: &str, enviar: bool) -> Value {
    let avance = crate::turn_end::avance("", Some(Path::new(".")));
    let Some(consulta) = consultar(inbox, para).ok().flatten() else {
        return json!({"nudge": null});
    };
    if !enviar {
        return match crate::turn_end::por_mandato_seco(inbox, consulta, &avance, false) {
            Some((crate::turn_end::Empuje::Seguir(razon), n)) => {
                json!({"nudge": razon, "sent": Value::Null, "nudges": n})
            }
            Some((crate::turn_end::Empuje::Tope(aviso), n)) => {
                json!({"nudge": Value::Null, "stalled": aviso, "nudges": n})
            }
            None => json!({"nudge": Value::Null}),
        };
    }
    let by = consulta.0.by.clone();
    let razon = match crate::turn_end::por_mandato(inbox, consulta, &avance, false) {
        Some(crate::turn_end::Empuje::Seguir(razon)) => razon,
        Some(crate::turn_end::Empuje::Tope(aviso)) => {
            return json!({"nudge": null, "stalled": aviso})
        }
        None => return json!({"nudge": null}),
    };
    let mut id = Value::Null;
    if enviar {
        let texto = format!("[encargo] {razon}");
        let req = relay_notify::mailbox::SendRequest {
            sender: if by.is_empty() { "mandato" } else { &by },
            text: &texto,
            when: &crate::inbox::bridge_now(),
            ticket: "",
            event: None,
        };
        if let Ok(r) = relay_notify::mailbox::Mailbox::new(inbox, para).and_then(|b| b.send(&req)) {
            id = Value::from(r.id);
        }
    }
    json!({"nudge": razon, "sent": id})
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
            tickets: todos(args, "--ticket"),
        },
        until,
        grants: todos(args, "--grant"),
        opened: ahora(),
    };
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let m = mandato::abrir(&mut base, nuevo).map_err(|e| e.to_string())?;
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
    let hecho =
        mandato::cerrar(&mut base, id, &motivo, &por, &ahora()).map_err(|e| e.to_string())?;
    Ok(json!({"closed": hecho, "id": id}))
}

fn mostrar(inbox: &Path, args: &[String]) -> Result<Value, String> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let lista = mandato::vigentes(&base, &ahora()).map_err(|e| e.to_string())?;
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

    fn md(epic: Option<&str>, tickets: &[&str]) -> Mandato {
        Mandato {
            id: "MD-1".into(),
            by: "owner".into(),
            to: "claude".into(),
            words: "hasta las 8 saca tickets de migración".into(),
            scope: Alcance {
                epic: epic.map(str::to_string),
                tickets: tickets.iter().map(|t| t.to_string()).collect(),
            },
            until: None,
            grants: vec![],
            opened: "2026-12-06T03:00:00Z".into(),
        }
    }

    const STATUS: &str = "| Ticket | PM | x | Estado |\n\
        | RUST-60 entregar | claude | x | in progress (auto) |\n\
        | RUST-61 algo | PM-rust | x | pending |\n\
        | RUST-10 viejo | PM-rust | x | closed 2026-12-01 |\n";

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

    #[test]
    fn launchables_in_scope_come_first_and_blocked_carry_the_reason() {
        let filas = json!({"filas": [
            {"ticket": "RUST-61", "pm": "PM-rust", "motivo": null},
            {"ticket": "RUST-62", "pm": "PM-rust", "motivo": "depende de RUST-60"},
            {"ticket": "OTRO-1", "pm": "PM-x", "motivo": null},
        ]});
        let status = format!("{STATUS}| RUST-62 dep | PM-rust | x | pending |\n");
        let s = siguiente(
            &md(Some("epic-rust"), &[]),
            &filas,
            &status,
            &BTreeSet::new(),
        );
        assert_eq!(
            s.next,
            vec![
                "launch RUST-61 (PM PM-rust)",
                "advance RUST-60 (claude: in progress (auto))"
            ]
        );
        assert_eq!(s.blocked, vec!["RUST-62: depende de RUST-60"]);
    }

    #[test]
    fn an_epic_with_nothing_open_asks_for_the_next_tickets() {
        let s = siguiente(
            &md(Some("epic-rust"), &[]),
            &json!({"filas": []}),
            "| RUST-10 viejo | PM-rust | x | closed |\n",
            &BTreeSet::new(),
        );
        assert_eq!(s.next.len(), 1);
        assert!(s.next[0].contains("write the next ones"));
    }

    #[test]
    fn a_ticket_scope_ignores_the_rest_of_the_board() {
        let s = siguiente(
            &md(None, &["RUST-61"]),
            &json!({"filas": []}),
            STATUS,
            &BTreeSet::new(),
        );
        assert_eq!(s.next, vec!["advance RUST-61 (PM-rust: pending)"]);
        assert!(siguiente(
            &md(None, &["NADA-1"]),
            &json!({"filas": []}),
            STATUS,
            &BTreeSet::new()
        )
        .next
        .is_empty());
    }

    #[test]
    fn an_epic_with_listed_tickets_keeps_to_the_tickets() {
        // MD-3: PM-rust's mandate names epic-rust and 14 tickets; another
        // owner's ticket on the same board must not become its next work.
        let s = siguiente(
            &md(Some("epic-rust"), &["RUST-61"]),
            &json!({"filas": [{"ticket": "RUST-62", "pm": "PM-rust"}]}),
            STATUS,
            &BTreeSet::new(),
        );
        assert_eq!(s.next, vec!["advance RUST-61 (PM-rust: pending)"]);
        assert!(s.blocked.is_empty(), "{:?}", s.blocked);
    }

    #[test]
    fn a_ticket_integrated_in_main_is_not_advanced_while_its_row_lags() {
        let hechos: BTreeSet<String> = ["RUST-60".to_string()].into();
        let s = siguiente(
            &md(Some("epic-rust"), &[]),
            &json!({"filas": []}),
            STATUS,
            &hechos,
        );
        assert!(
            s.next.iter().all(|n| !n.contains("RUST-60")),
            "{:?}",
            s.next
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".lanzar")).unwrap();
        std::fs::write(
            dir.path()
                .join(".lanzar")
                .join("RUST-60--PM-rust--1.delivery"),
            r#"{"id": "RUST-60--PM-rust--1", "cerrado-por": "integracion-en-main abc"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.path()
                .join(".lanzar")
                .join("RUST-61--PM-rust--1.delivery"),
            r#"{"id": "RUST-61--PM-rust--1"}"#,
        )
        .unwrap();
        assert_eq!(integrados(dir.path()), ["RUST-60".to_string()].into());
    }
}
