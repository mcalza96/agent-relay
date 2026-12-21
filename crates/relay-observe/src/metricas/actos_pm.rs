//! Measure 14: the acts of each PM line, mechanical apart from judgement
//! (ACTOS-PM-MEDIDOS).
//!
//! Read-only over facts that already exist; there is no act register. The
//! criterion to retire a PM is «0 judgement acts in 3 days», so each row
//! says whether its mailbox is retirable. Attribution:
//!
//! - by the row's actor: `EncoladaMerge` (mechanical), `Devuelto`
//!   (judgement) and the PM's approval (`Approved { pm }`, legacy
//!   `RevisionPm`);
//! - by the PM segment of the request id (`TICKET--PM-x--stamp`):
//!   `Lanzado` (the launcher records it) and a `Descartado` run through
//!   `descartar`;
//! - by sender: the messages, counted per class.
//!
//! A PM approval equal to the shadow decision (every lens on the head
//! `ok`) is mechanical; any other one is judgement. Tickets written have no
//! author fact and stay `sin dato`, never estimated.

use super::fecha::Ts;
use super::fuentes::TypedEvent;
use super::medir::{citados_en, etiqueta};
use super::{Medida, Ventana, SIN};
use relay_log::buzon::Row;
use relay_log::consultas::{ReviewFact, ReviewFactKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// Days the retire criterion looks back from the end of the window.
pub const RETIRE_DAYS: i64 = 3;

const NAME: &str = "14. Actos de PM";

const SOURCE: &str = "eventos.db: EncoladaMerge/Devuelto/Approved{pm}/RevisionPm por actor; \
     Lanzado y Descartado (descartar) por el PM del pedido; sombra = todas las lentes \
     (Revisado) ok sobre el head; mensaje.enviado por emisor y clase; tickets redactados: \
     sin dato (el alta no registra autor)";

/// Whether an act needed the PM's judgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Mechanical,
    Judgement,
    Message,
}

/// One act of one PM mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Act {
    pub pm: String,
    pub ts: Ts,
    pub kind: Kind,
    pub what: String,
}

/// Everything measure 14 reads.
#[derive(Debug, Clone, Default)]
pub struct Fuente {
    /// Whether `inbox/.relay/eventos.db` answered.
    pub db: bool,
    pub events: Vec<TypedEvent>,
    pub reviews: Vec<ReviewFact>,
    pub messages: Vec<Row>,
    pub mailboxes: Vec<String>,
}

impl Fuente {
    /// Reads the review facts and every mailbox row of `gestion` without
    /// creating or importing anything; `events` are the typed rows the
    /// report already read.
    pub fn leer(gestion: &Path, events: &[TypedEvent]) -> Fuente {
        let inbox = gestion.join("inbox");
        let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) else {
            return Fuente::default();
        };
        let mailboxes = relay_log::buzon::mailboxes(&base).unwrap_or_default();
        let messages = mailboxes
            .iter()
            .flat_map(|m| relay_log::buzon::all(&base, m).unwrap_or_default())
            .collect();
        Fuente {
            db: true,
            events: events.to_vec(),
            reviews: relay_log::consultas::review_facts(&base),
            messages,
            mailboxes,
        }
    }
}

/// The PM line named in a request id (`TICKET--PM-x--stamp`).
fn owner<'a>(pedido: &'a str, is_pm: &dyn Fn(&str) -> bool) -> Option<&'a str> {
    pedido.split("--").nth(1).filter(|pm| is_pm(pm))
}

/// Every act of every PM, in log order per source.
pub fn acts(f: &Fuente, is_pm: &dyn Fn(&str) -> bool) -> Vec<Act> {
    let mut out = Vec::new();
    let mut push = |pm: &str, ts: Option<Ts>, kind: Kind, what: &str| {
        if let Some(ts) = ts {
            out.push(Act {
                pm: pm.to_string(),
                ts,
                kind,
                what: what.to_string(),
            });
        }
    };
    let mut launched: BTreeSet<String> = BTreeSet::new();
    for e in &f.events {
        match e.kind.as_str() {
            "EncoladaMerge" if is_pm(&e.actor) => {
                push(&e.actor, e.ts, Kind::Mechanical, "encolado");
            }
            "Devuelto" if is_pm(&e.actor) => push(&e.actor, e.ts, Kind::Judgement, "devuelto"),
            "Lanzado" => {
                let ticket = relay_core::ticket_id::ticket_de_pedido(&e.request)
                    .unwrap_or_else(|| e.request.clone());
                let first = launched.insert(ticket);
                if let Some(pm) = owner(&e.request, is_pm) {
                    let what = if first {
                        "lanzamiento"
                    } else {
                        "relanzamiento"
                    };
                    push(pm, e.ts, Kind::Mechanical, what);
                }
            }
            "Descartado" => {
                let pm = if is_pm(&e.actor) {
                    Some(e.actor.as_str())
                } else if e.actor == "descartar" {
                    owner(&e.request, is_pm)
                } else {
                    None
                };
                if let Some(pm) = pm {
                    if e.reason
                        .as_deref()
                        .is_some_and(relay_log::causa_derivada::es_derivada)
                    {
                        push(pm, e.ts, Kind::Mechanical, "descarte");
                    } else {
                        push(pm, e.ts, Kind::Judgement, "descarte con causa propia");
                    }
                }
            }
            _ => {}
        }
    }
    let mut lenses: HashMap<(&str, &str), Vec<Option<&str>>> = HashMap::new();
    for r in &f.reviews {
        if let ReviewFactKind::Lens(l) = &r.kind {
            lenses
                .entry((r.pedido.as_str(), l.head.as_str()))
                .or_default()
                .push(l.veredicto.as_deref());
        }
    }
    for r in &f.reviews {
        let ReviewFactKind::HumanOk(head) = &r.kind else {
            continue;
        };
        if !is_pm(&r.actor) {
            continue;
        }
        let shadow_approves = lenses
            .get(&(r.pedido.as_str(), head.as_str()))
            .is_some_and(|v| v.iter().all(|x| *x == Some("ok")));
        if shadow_approves {
            push(
                &r.actor,
                Ts::parse(&r.ts),
                Kind::Mechanical,
                "aprobado = sombra",
            );
        } else {
            push(
                &r.actor,
                Ts::parse(&r.ts),
                Kind::Judgement,
                "aprobado ≠ sombra",
            );
        }
    }
    let class: HashMap<(&str, &str), String> = f
        .messages
        .iter()
        .map(|m| ((m.mailbox.as_str(), m.id.as_str()), etiqueta(&m.text)))
        .collect();
    for m in f.messages.iter().filter(|m| is_pm(&m.sender)) {
        let ts = Ts::parse(&m.sent);
        let tag = etiqueta(&m.text);
        push(&m.sender, ts, Kind::Message, &tag);
        if tag == "aviso" {
            push(&m.sender, ts, Kind::Mechanical, "aviso reenviado");
        } else if tag == "respuesta"
            && citados_en(&m.text).iter().any(|id| {
                class
                    .get(&(m.sender.as_str(), id.as_str()))
                    .is_some_and(|c| c == "bloqueo" || c == "decisión")
            })
        {
            push(
                &m.sender,
                ts,
                Kind::Judgement,
                "respuesta a bloqueo/decisión",
            );
        }
    }
    out
}

/// `total (what n, …)` of the acts of one kind.
fn count(acts: &[&Act], kind: Kind) -> String {
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for a in acts.iter().filter(|a| a.kind == kind) {
        *by.entry(a.what.as_str()).or_insert(0) += 1;
    }
    let total: usize = by.values().sum();
    if total == 0 {
        return "0".to_string();
    }
    let parts: Vec<String> = by.iter().map(|(w, n)| format!("{w} {n}")).collect();
    format!("{total} ({})", parts.join(", "))
}

/// Judgement acts of `pm` in the last [`RETIRE_DAYS`] days up to `fin`.
#[must_use]
pub fn judgement_recent(acts: &[Act], pm: &str, fin: Ts) -> usize {
    let since = fin.utc - RETIRE_DAYS * 86_400;
    acts.iter()
        .filter(|a| a.pm == pm && a.kind == Kind::Judgement)
        .filter(|a| since <= a.ts.utc && a.ts.utc <= fin.utc)
        .count()
}

/// One row per PM mailbox: retirable first, then its acts per UTC day.
#[must_use]
pub fn measures(f: &Fuente, is_pm: &dyn Fn(&str) -> bool, v: &Ventana) -> Vec<Medida> {
    let denominador = format!(
        "actos del buzón por día UTC en la ventana; retirable: 0 de juicio en los últimos \
         {RETIRE_DAYS} días hasta el fin de la ventana"
    );
    if !f.db {
        return vec![Medida::nueva(
            NAME,
            format!("{SIN}: sin inbox/.relay/eventos.db"),
            SOURCE,
            denominador,
            v,
        )];
    }
    let all = acts(f, is_pm);
    let mut pms: BTreeSet<&str> = f
        .mailboxes
        .iter()
        .map(String::as_str)
        .filter(|m| is_pm(m))
        .collect();
    pms.extend(all.iter().map(|a| a.pm.as_str()));
    pms.into_iter()
        .map(|pm| {
            let recent = judgement_recent(&all, pm, v.fin);
            let retirable = if recent == 0 {
                format!("retirable: sí (juicio en {RETIRE_DAYS} d: 0)")
            } else {
                format!("retirable: no (juicio en {RETIRE_DAYS} d: {recent})")
            };
            let mut days: BTreeMap<String, Vec<&Act>> = BTreeMap::new();
            for a in all.iter().filter(|a| a.pm == pm && v.dentro(Some(a.ts))) {
                let utc = Ts {
                    utc: a.ts.utc,
                    off: 0,
                };
                days.entry(utc.fecha()).or_default().push(a);
            }
            let per_day: Vec<String> = days
                .iter()
                .map(|(day, acts)| {
                    format!(
                        "{day}: mecánicos {} · juicio {} · mensajes {}",
                        count(acts, Kind::Mechanical),
                        count(acts, Kind::Judgement),
                        count(acts, Kind::Message)
                    )
                })
                .collect();
            let detail = if per_day.is_empty() {
                "sin actos en la ventana".to_string()
            } else {
                per_day.join("; ")
            };
            Medida::nueva(
                &format!("{NAME} · {pm}"),
                format!("{retirable} · {detail}"),
                SOURCE,
                denominador.clone(),
                v,
            )
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use relay_log::consultas::Revision;

    const FIN: i64 = 1_800_000_000;

    /// The fixture's only PM mailbox.
    fn is_pm(a: &str) -> bool {
        a == "PM-a"
    }

    fn ts(minutes_before_end: i64) -> Option<Ts> {
        Some(Ts {
            utc: FIN - minutes_before_end * 60,
            off: 0,
        })
    }

    fn ventana() -> Ventana {
        Ventana::nueva(7, ts(0).unwrap())
    }

    fn event(request: &str, kind: &str, actor: &str, reason: Option<&str>) -> TypedEvent {
        TypedEvent {
            request: request.into(),
            kind: kind.into(),
            ts: ts(60),
            reason: reason.map(str::to_string),
            sesion: None,
            pr: None,
            actor: actor.into(),
        }
    }

    fn review(pedido: &str, actor: &str, kind: ReviewFactKind) -> ReviewFact {
        ReviewFact {
            pedido: pedido.into(),
            actor: actor.into(),
            ts: "2027-01-15T07:00:00Z".into(),
            kind,
        }
    }

    fn lens(pedido: &str, head: &str, verdict: &str) -> ReviewFact {
        review(
            pedido,
            "revisor",
            ReviewFactKind::Lens(Revision {
                pedido: pedido.into(),
                head: head.into(),
                lente: "inverso".into(),
                veredicto: Some(verdict.into()),
                n_hallazgos: 0,
                motivo: None,
                confidence: relay_core::evento::Confidence::High,
                n_blocking: 0,
                ts: "2026-12-19T00:00:00Z".into(),
            }),
        )
    }

    fn fuente(events: Vec<TypedEvent>, reviews: Vec<ReviewFact>) -> Fuente {
        Fuente {
            db: true,
            events,
            reviews,
            messages: Vec::new(),
            mailboxes: vec!["PM-a".into(), "claude".into()],
        }
    }

    fn judgement(f: &Fuente) -> usize {
        judgement_recent(&acts(f, &is_pm), "PM-a", ts(0).unwrap())
    }

    // (a) Three queued merges and no return: 0 judgement, retirable.
    #[test]
    fn three_queued_merges_are_mechanical_and_retirable() {
        let f = fuente(
            (0..3)
                .map(|n| event(&format!("PO-{n}"), "EncoladaMerge", "PM-a", None))
                .collect(),
            Vec::new(),
        );
        assert_eq!(judgement(&f), 0);
        let rows = measures(&f, &is_pm, &ventana());
        assert_eq!(rows.len(), 1, "one row per PM mailbox");
        assert_eq!(rows[0].nombre, "14. Actos de PM · PM-a");
        assert!(
            rows[0].valor.starts_with("retirable: sí"),
            "{}",
            rows[0].valor
        );
        assert!(
            rows[0].valor.contains("mecánicos 3 (encolado 3)"),
            "{}",
            rows[0].valor
        );
    }

    // (b) A `Devuelto` by the PM is one judgement act; a `Devuelto` the
    // CLI records on a replacement is nobody's act.
    #[test]
    fn a_return_by_the_pm_is_judgement() {
        let f = fuente(
            vec![
                event("T--PM-a--1", "Devuelto", "PM-a", None),
                event("T--PM-a--2", "Devuelto", "relay-cli", None),
            ],
            Vec::new(),
        );
        assert_eq!(judgement(&f), 1);
        let rows = measures(&f, &is_pm, &ventana());
        assert!(
            rows[0]
                .valor
                .starts_with("retirable: no (juicio en 3 d: 1)"),
            "{}",
            rows[0].valor
        );
    }

    // (c) A PM approval equal to the shadow decision is mechanical.
    #[test]
    fn an_approval_equal_to_the_shadow_is_mechanical() {
        let f = fuente(
            Vec::new(),
            vec![
                lens("PO-1", "h1", "ok"),
                review("PO-1", "PM-a", ReviewFactKind::HumanOk("h1".into())),
            ],
        );
        let all = acts(&f, &is_pm);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].kind, Kind::Mechanical);
        assert_eq!(judgement(&f), 0);
    }

    // (d) A PM approval the shadow did not take (a lens returned, or no
    // lens ran) is judgement.
    #[test]
    fn an_approval_other_than_the_shadow_is_judgement() {
        let f = fuente(
            Vec::new(),
            vec![
                lens("PO-1", "h1", "devuelve"),
                review("PO-1", "PM-a", ReviewFactKind::HumanOk("h1".into())),
                review("PO-2", "PM-a", ReviewFactKind::HumanOk("h2".into())),
            ],
        );
        assert_eq!(judgement(&f), 2);
    }

    // Launches by the request's PM, a relaunch of the same ticket, a
    // discard with a derived cause (mechanical) and one with a typed cause
    // (judgement); the motor's discard is nobody's act.
    #[test]
    fn launches_and_discards_go_to_the_request_pm() {
        let f = fuente(
            vec![
                event("T--PM-a--1", "Lanzado", "lanzador", None),
                event("T--PM-a--2", "Lanzado", "lanzador", None),
                event("T--PM-a--1", "Descartado", "descartar", Some("vigia")),
                event(
                    "T--PM-a--2",
                    "Descartado",
                    "descartar",
                    Some("premisa-falsa"),
                ),
                event("T--PM-a--3", "Descartado", "motor", Some("bug-flujo")),
            ],
            Vec::new(),
        );
        let whats: Vec<(Kind, String)> = acts(&f, &is_pm)
            .into_iter()
            .map(|a| (a.kind, a.what))
            .collect();
        assert_eq!(
            whats,
            vec![
                (Kind::Mechanical, "lanzamiento".into()),
                (Kind::Mechanical, "relanzamiento".into()),
                (Kind::Mechanical, "descarte".into()),
                (Kind::Judgement, "descarte con causa propia".into()),
            ]
        );
    }

    // Messages count per class; a reply citing a `[bloqueo]` of the PM's
    // own mailbox is judgement, a forwarded `[aviso]` mechanical.
    #[test]
    fn replies_to_a_block_are_judgement_and_messages_count_by_class() {
        let row = |mailbox: &str, id: &str, sender: &str, text: &str| Row {
            id: id.into(),
            mailbox: mailbox.into(),
            sender: sender.into(),
            text: text.into(),
            sent: "2027-01-15 07:00 +0000".into(),
            read: None,
        };
        let mut f = fuente(Vec::new(), Vec::new());
        f.messages = vec![
            row("PM-a", "M-7", "motor", "[bloqueo] merge rojo"),
            row("claude", "M-90", "PM-a", "[respuesta] M-7 relanzado"),
            row("claude", "M-91", "PM-a", "[respuesta] M-3 hecho"),
            row("dev-X", "M-1", "PM-a", "[aviso] reenvío"),
        ];
        let all = acts(&f, &is_pm);
        let judged: Vec<&str> = all
            .iter()
            .filter(|a| a.kind == Kind::Judgement)
            .map(|a| a.what.as_str())
            .collect();
        assert_eq!(judged, vec!["respuesta a bloqueo/decisión"]);
        let rows = measures(&f, &is_pm, &ventana());
        assert!(
            rows[0].valor.contains("mensajes 3 (aviso 1, respuesta 2)"),
            "{}",
            rows[0].valor
        );
        assert!(
            rows[0].valor.contains("mecánicos 1 (aviso reenviado 1)"),
            "{}",
            rows[0].valor
        );
    }

    #[test]
    fn without_the_event_log_the_row_says_so() {
        let rows = measures(&Fuente::default(), &is_pm, &ventana());
        assert_eq!(rows.len(), 1);
        assert!(rows[0].valor.starts_with(SIN), "{}", rows[0].valor);
        assert!(!rows[0].fuente.is_empty() && !rows[0].denominador.is_empty());
    }
}
