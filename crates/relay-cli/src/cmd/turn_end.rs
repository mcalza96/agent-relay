//! `relay turn-end` (TURN-END, owner 2026-12-06): a PO turn does not close
//! on a promise with no work in flight.
//!
//! Reads the Stop-hook JSON on stdin (`transcript_path`, `stop_hook_active`,
//! optional `last_assistant_message`). When the last paragraph promises work,
//! asks nothing, and no background task of the session is still pending, it
//! prints `{"decision":"block","reason":…}` so the agent keeps the turn and
//! either starts the work or says what it is waiting for. One nudge per turn
//! (`stop_hook_active`), and fail-open: any error prints nothing.
//!
//! COMPROMISO-C2: with `--to WHO` (and `--inbox DIR`), the hook asks one
//! thing — the addressee's open commitments and their next action, the
//! same read `relay compromiso mios` prints — and holds the turn while
//! one of them has no running work behind it. The mandate planner and
//! the pendientes list that used to answer here are gone: board rows and
//! mandates open commitments, and the commitments pass pushes them.

use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};

/// Only the tail of the transcript is read: a session file can weigh GBs.
const COLA_BYTES: u64 = 4 << 20;

const PROMESAS: &[&str] = &[
    "ahora hago",
    "ahora sigo",
    "ahora lanzo",
    "ahora reviso",
    "ahora busco",
    "ahora paso",
    "luego hago",
    "luego sigo",
    "enseguida",
    "a continuación",
    "sigo con",
    "paso a ",
    "empiezo",
    "comienzo",
    "lanzo ",
    "voy a ",
    "después sigo",
    "despues sigo",
    "i'll ",
    "i will ",
    "next i ",
    "now i ",
];
const CONDICIONES: &[&str] = &[
    "cuando ",
    "apenas ",
    "en cuanto ",
    "si me ",
    "si sale",
    "si salen",
    "si pasa",
    "once you",
    "when you",
    "after you",
    "if you",
];
const LANZADA: &str = "running in background with ID: ";
const AVISO: &str = "<task-id>";
pub fn run(args: &[String]) -> i32 {
    let mut entrada = String::new();
    if std::io::stdin().read_to_string(&mut entrada).is_err() {
        return 0;
    }
    let Ok(evento) = serde_json::from_str::<Value>(&entrada) else {
        return 0;
    };
    let cola = evento["transcript_path"]
        .as_str()
        .map(leer_cola)
        .unwrap_or_default();
    let texto = evento["last_assistant_message"]
        .as_str()
        .map(str::to_string)
        .or_else(|| ultimo_texto(&cola))
        .unwrap_or_default();
    let activo = evento["stop_hook_active"].as_bool() == Some(true);
    // TURN-END-HECHOS (owner 2026-12-07, «desacoplarlo del texto porque mientes
    // demasiado»): with `--to` the decision reads facts only — the holder's
    // open commitments. A closing question never blocks. The promise
    // wording is read only when no commitment holds the turn.
    let para = args
        .windows(2)
        .find(|w| w[0] == "--to")
        .map(|w| w[1].clone());
    let raiz = crate::mandate::raiz(args);
    // COMPROMISO-C2: the holder's open commitments (with object) hold the
    // turn while none of the blocking one has running work, one injection
    // per turn (`stop_hook_active`).
    let compromiso = para.as_ref().and_then(|p| {
        (!pregunta(&texto)).then_some(())?;
        // TURN-END-BUZON (owner 2026-12-07): an unread message is a prompt the
        // mailbox plugin is holding until the turn ends; keeping the turn
        // would starve it, so the close is let through.
        (!sin_leer_reciente(&raiz, p, &relay_core::entorno::now_stamp())).then_some(())?;
        por_compromiso(&raiz, p, activo)
    });
    let promesa = if compromiso.is_none() {
        veredicto(&texto, &cola, activo)
    } else {
        None
    };
    if let Some(razon) = compromiso.or(promesa) {
        println!("{}", json!({"decision": "block", "reason": razon}));
    }
    0
}

/// Unread rows newer than this are a plugin prompt still waiting; older ones
/// were already delivered and only left unacked.
pub const BUZON_RECIENTE_SEG: i64 = 30 * 60;

/// `para` has an unread row sent in the last [`BUZON_RECIENTE_SEG`] before
/// `ahora` (UTC RFC 3339); an unreadable mailbox or date counts as none.
pub fn sin_leer_reciente(inbox: &std::path::Path, para: &str, ahora: &str) -> bool {
    use relay_notify::mailbox::seconds;
    let Some(ahora) = seconds(ahora) else {
        return false;
    };
    relay_notify::Mailbox::new(inbox, para)
        .and_then(|b| b.messages())
        .is_ok_and(|ms| {
            ms.iter().any(|m| {
                m.unread() && seconds(&m.sent).is_some_and(|s| ahora - s <= BUZON_RECIENTE_SEG)
            })
        })
}

/// The close ends asking something (a decision for the owner): never blocked.
fn pregunta(texto: &str) -> bool {
    ultimo_parrafo(texto).trim_end().ends_with('?')
}

/// Open-commitment block (COMPROMISO-C2): the addressee's oldest open
/// commitment with a declared object and no running work for it holds
/// the turn, rendered exactly as `relay compromiso mios` prints it
/// (`crate::compromiso::line_for`). `activo` is the same-stop dedup as
/// [`veredicto`]: the second stop of the same turn never injects, and a
/// later turn asks again while the commitment stays open — nobody gives
/// up, the ladder pass is what paces the pushing. Object-less rows are
/// plain mailbox questions (already injected at turn start) and never
/// hold the turn; an unreadable store fails open.
pub fn por_compromiso(inbox: &std::path::Path, para: &str, activo: bool) -> Option<String> {
    if activo {
        return None;
    }
    // DETENER-ABORTA-SESION: a proven-stopped dev's turn is never held open
    // by an injected commitment; it closed when the stop was proven.
    if para
        .strip_prefix("dev-")
        .is_some_and(|ticket| relay_log::detenido_ticket_at(inbox, ticket))
    {
        return None;
    }
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).ok()?;
    let abiertas = relay_log::compromiso::abiertas_de(&base, para).ok()?;
    let po = relay_config::po_de_en(inbox);
    for e in abiertas.into_iter().filter(|e| e.objeto.is_some()) {
        let objeto = e.objeto.as_deref().unwrap_or("");
        // EMPUJE-ESPERA-PO: a ticket whose registered PR awaits the PO's
        // signature or merge, or whose holder already sent the PO an open
        // `[bloqueo]` on it, holds no turn (like a dependency wait): the
        // commitment stays in `compromiso mios`, and the wait escalates to
        // the PO exactly once, as its own commitment on the same object.
        if let Some(detalle) = relay_avisos::siguiente::espera_po_vivo(&base, para, objeto, &po) {
            let cuando = relay_core::fmt_cuando(relay_core::entorno::epoch_now() as i64);
            let _ = relay_avisos::siguiente::escalar_espera_po(
                &base, inbox, &po, &e, &cuando, &detalle,
            );
            continue;
        }
        // COMPROMISO-C2 criterion 5: a ticket waiting on an open
        // dependency holds no turn — `siguiente` says `espera Y` and the
        // commitment stays quiet (`compromiso mios` still lists it).
        let hechos = relay_avisos::siguiente::hechos_de(&e);
        if matches!(
            relay_avisos::siguiente::siguiente(e.objeto.as_deref(), &hechos),
            relay_avisos::siguiente::Accion::WaitingDependency { .. }
                | relay_avisos::siguiente::Accion::WaitingPo { .. }
                | relay_avisos::siguiente::Accion::WaitingGate { .. }
        ) {
            continue;
        }
        if tiene_trabajo(&base, inbox, objeto) {
            continue;
        }
        let linea = crate::compromiso::line_for(inbox, &e);
        // EMPUJE-UNICO: the same line already pushed inside the window (by
        // this hook or the idle push) lets the turn close; the mailbox
        // wakes the holder on news.
        let ahora = relay_core::entorno::epoch_now();
        return relay_engine_servicio::sondeo::empuje(inbox, para, &linea, ahora)
            .then(|| format!("[compromiso abierto] {linea}"));
    }
    None
}

/// Running work for an obligation object: a live attempt still owned by
/// someone else (a dev session running, a launcher order waiting for a
/// slot inside its normal wait, or a gate row in progress). The queue
/// records (`.lanzar`, `.delivery`) never vote alone: a stale `.delivery`
/// outlives the discard it shadows (DESCARTE-CIERRA-RECIBO), so a
/// discarded request with a `lanzado` delivery still pushes. A `delivered` or
/// `blocked` row waits on the PM, so it never counts as running work.
/// COMPROMISO-DEV-VIVO: a `lanzado` row only counts while its session still
/// runs (the same liveness the launcher and the motor use for
/// `sin-dev-vivo`), and a queued launcher order only counts inside its
/// normal slot wait; a dead session without delivery pushes again.
pub(crate) fn tiene_trabajo(
    base: &rusqlite::Connection,
    inbox: &std::path::Path,
    objeto: &str,
) -> bool {
    if let Some((_, pr, _)) = relay_log::compromiso::pr_de_objeto(objeto) {
        return trabajo_para_pr(base, inbox.parent().unwrap_or(inbox), pr);
    }
    match objeto.split_once(':') {
        Some(("ticket", id)) if !id.is_empty() => trabajo_para_ticket(base, inbox, id),
        _ => false,
    }
}

/// A ticket has running work while a live row of one of its requests carries
/// a work status with its session alive, while a launcher order waits for a
/// slot inside its normal wait, or while the gate holds a live row for it.
/// Liveness comes from [`relay_log::consultas::vivos`]; the row status from
/// [`relay_log::consultas::estado_fila`] (the table vote, never the file
/// fallback); the session liveness from
/// [`relay_engine::efectos_motor::sesion_viva`] and the queue wait from
/// [`relay_engine::efectos_motor::cola_con_espera_normal`], the same
/// readings the launcher and the motor use.
fn trabajo_para_ticket(base: &rusqlite::Connection, inbox: &std::path::Path, ticket: &str) -> bool {
    let gestion = inbox.parent().unwrap_or(inbox);
    if relay_gate::cola_io::leer(gestion).is_ok_and(|filas| {
        filas.iter().any(|f| {
            f.ticket.as_deref() == Some(ticket)
                && matches!(f.estado.as_str(), "encolado" | "corriendo" | "espera")
        })
    }) {
        return true;
    }
    let Ok(vivos) = relay_log::consultas::vivos(base) else {
        return false;
    };
    // COMPROMISO-DEV-VIVO: a launcher order waiting for a slot holds the
    // turn while the wait is normal; the PM's launch is done.
    if relay_engine::efectos_motor::cola_con_espera_normal(inbox, ticket) {
        return true;
    }
    let prefijo = format!("{ticket}--");
    vivos
        .iter()
        .filter(|id| id.starts_with(&prefijo))
        .any(|id| {
            let Some(estado) = relay_log::consultas::estado_fila(base, id) else {
                return false;
            };
            if !recibo_corre(&estado) {
                return false;
            }
            // A queued receipt alone never holds: only the launcher queue file
            // inside its normal wait does (checked above), so a stale queue
            // receipt past the wait pushes again.
            if matches!(
                relay_log::consultas::normalizar(&estado),
                "queued" | "encolado"
            ) {
                return false;
            }
            // A launched attempt only holds while its session still runs; a
            // dead session without delivery pushes again.
            if matches!(estado.as_str(), "lanzado" | "launched" | "launching") {
                return datos_recibo(base, id)
                    .is_some_and(|datos| relay_engine::efectos_motor::sesion_viva(inbox, &datos));
            }
            true
        })
}

/// Receipt document of `id` from the `recibos` table, if it parses.
fn datos_recibo(base: &rusqlite::Connection, id: &str) -> Option<serde_json::Value> {
    let texto: String = base
        .query_row(
            "SELECT datos FROM recibos WHERE id = ?1",
            rusqlite::params![id],
            |f| f.get(0),
        )
        .ok()?;
    serde_json::from_str(&texto).ok()
}

/// A row status counts as running work unless it is final or it waits on the
/// PM (`delivered`, `blocked`): the normalized legacy spellings
/// (`descartado`, `bloqueado`, `cerrado`, `dropped`) count the same.
fn recibo_corre(estado: &str) -> bool {
    !matches!(
        relay_log::consultas::normalizar(estado),
        "closed" | "discarded" | "superseded" | "delivered" | "blocked" | "sin_entrega"
    )
}

/// A PR has running work while the gate holds a live row for it or one of
/// its DB rows still carries a work status. `delivered` rows never count:
/// they wait on the PM.
fn trabajo_para_pr(base: &rusqlite::Connection, gestion: &std::path::Path, pr: u64) -> bool {
    if relay_gate::cola_io::leer(gestion).is_ok_and(|filas| {
        filas.iter().any(|f| {
            f.pr == Some(pr) && matches!(f.estado.as_str(), "encolado" | "corriendo" | "espera")
        })
    }) {
        return true;
    }
    let Ok(numero) = i64::try_from(pr) else {
        return false;
    };
    relay_log::consultas::pedidos_de_pr(base, numero).is_ok_and(|ids| {
        ids.iter()
            .any(|id| relay_log::consultas::estado_fila(base, id).is_some_and(|s| recibo_corre(&s)))
    })
}

fn leer_cola(ruta: &str) -> String {
    let Ok(mut f) = std::fs::File::open(ruta) else {
        return String::new();
    };
    let largo = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(largo.saturating_sub(COLA_BYTES)));
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Text of the last assistant entry in the transcript tail.
fn ultimo_texto(cola: &str) -> Option<String> {
    cola.lines().rev().find_map(|linea| {
        let v: Value = serde_json::from_str(linea).ok()?;
        if v["type"] != "assistant" {
            return None;
        }
        let textos: Vec<&str> = v["message"]["content"]
            .as_array()?
            .iter()
            .filter(|c| c["type"] == "text")
            .filter_map(|c| c["text"].as_str())
            .collect();
        (!textos.is_empty()).then(|| textos.join("\n"))
    })
}

/// Pure verdict: the reason to keep the turn open, or `None` to let it close.
pub fn veredicto(texto: &str, cola: &str, activo: bool) -> Option<String> {
    if activo || pendientes(cola) > 0 {
        return None;
    }
    let parrafo = ultimo_parrafo(texto);
    let promesa = parrafo
        .split_inclusive(['.', '!', '?', '\n'])
        .map(str::trim)
        .find(|o| promete(o))?;
    Some(format!(
        "turn-end: your closing promises work («{promesa}») but nothing is running in the \
         background to wake you. Do it now with a tool, or close by reporting what is done, \
         asking a concrete decision, or naming the work that is running."
    ))
}

fn ultimo_parrafo(texto: &str) -> String {
    let sin_codigo: String = texto.split('`').step_by(2).collect::<Vec<_>>().join(" ");
    sin_codigo
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .last()
        .unwrap_or_default()
        .to_string()
}

fn promete(oracion: &str) -> bool {
    let o = oracion.to_lowercase();
    !o.ends_with('?')
        && PROMESAS.iter().any(|p| o.contains(p))
        && !CONDICIONES.iter().any(|c| o.contains(c))
}

/// Background tasks launched in the tail whose completion notice is not there yet.
fn pendientes(cola: &str) -> usize {
    let ids = |marca: &str, fin: char| -> Vec<String> {
        cola.match_indices(marca)
            .map(|(i, _)| {
                cola[i + marca.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() && *c != fin)
                    .collect()
            })
            .filter(|s: &String| !s.is_empty())
            .collect()
    };
    let avisadas = ids(AVISO, '<');
    let mut lanzadas = ids(LANZADA, '.');
    lanzadas.sort();
    lanzadas.dedup();
    lanzadas.iter().filter(|id| !avisadas.contains(id)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANZO: &str = "Command running in background with ID: b123. Output";
    const AVISO_B123: &str = "<task-notification><task-id>b123</task-id>";

    #[test]
    fn a_recent_unread_message_lets_the_turn_close() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ahora = "2026-12-07T15:50:00Z";
        assert!(!sin_leer_reciente(dir.path(), "claude", ahora));
        // Staged through the mailbox doors (FUENTE-UNICA-S3): the view file
        // is generated, so hand-writing it stages nothing anymore.
        let mb = relay_notify::Mailbox::new(dir.path(), "claude").expect("mailbox");
        let send = |cuando: &str| {
            mb.send(&relay_notify::SendRequest {
                sender: "PM-x",
                text: "[aviso] hola",
                when: cuando,
                ticket: "",
                event: None,
            })
            .expect("send")
            .id
        };
        let id = send("2026-12-07 12:40 -0300");
        assert!(sin_leer_reciente(dir.path(), "claude", ahora));
        mb.ack(&[id], "2026-12-07 15:41 +0000", "claude")
            .expect("ack");
        assert!(!sin_leer_reciente(dir.path(), "claude", ahora));
        // An old unread row was already delivered: the mandate push stays on.
        send("2026-12-04 20:34 -0300");
        assert!(!sin_leer_reciente(dir.path(), "claude", ahora));
    }

    #[test]
    fn a_promise_with_nothing_running_keeps_the_turn() {
        let r = veredicto(
            "Listo el commit.\n\nAhora hago la PR y el merge.",
            "",
            false,
        );
        assert!(r.unwrap().contains("Ahora hago la PR"));
    }

    // TURN-END-OPENCODE-VIVO (owner 2026-12-09): both example closings push,
    // one test each. `veredicto` reads the last paragraph only, so each
    // closing is covered as a whole message here.
    #[test]
    fn reviso_y_firmo_pushes_the_turn() {
        let r = veredicto("Ahora reviso la PR y luego la firmo.", "", false);
        assert!(r.unwrap().contains("Ahora reviso la PR y luego la firmo."));
    }

    #[test]
    fn hago_el_merge_pushes_the_turn() {
        let r = veredicto("Ahora hago el merge.", "", false);
        assert!(r.unwrap().contains("Ahora hago el merge."));
    }

    const ENCARGO_TS: &str = "2026-12-10 12:00 +0000";

    /// Open a fixture commitment through the single ensure point
    /// (COMPROMISO C4); an object-less row is inserted directly, as no
    /// producer may open one any more.
    fn asegurar_fixture(base: &rusqlite::Connection, para: &str, id: &str, objeto: Option<&str>) {
        match objeto {
            Some(objeto) => {
                let facts = relay_avisos::siguiente::Hechos::default();
                relay_avisos::compromiso::asegurar_compromiso(
                    base,
                    &relay_avisos::compromiso::EnsureRequest {
                        holder: para,
                        message_id: id,
                        sender: "claude",
                        when: ENCARGO_TS,
                        object: objeto,
                        origin: "",
                        facts: &facts,
                    },
                )
                .expect("ensure");
            }
            None => {
                base.execute(
                    "INSERT INTO compromiso(para, id, de, abierta_ts) VALUES (?1, ?2, 'claude', ?3)",
                    rusqlite::params![para, id, ENCARGO_TS],
                )
                .expect("insert object-less fixture");
            }
        }
    }

    /// The block reason is the `compromiso mios` line: holder, object,
    /// quiet-since, and the `siguiente` ticket action (COMPROMISO-C2/C4).
    fn assert_ticket_block(r: &Option<String>) {
        assert!(
            r.as_deref().is_some_and(|t| {
                t.starts_with("[compromiso abierto] PM-x ticket:T-1 quiet-since ")
                    && t.contains("el ticket T-1 sigue sin integrarse")
            }),
            "{r:?}"
        );
    }

    fn encargo_inbox(ticket: &str, objeto: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = relay_log::conectar(&relay_log::ruta_db(dir.path())).expect("db");
        asegurar_fixture(&base, "PM-x", "M-1", objeto);
        assert_eq!(
            relay_log::compromiso::abiertos(&base).expect("rows").len(),
            1,
            "fixture for {ticket}"
        );
        let _ = ticket;
        dir
    }

    /// One `recibos` table row straight into `eventos.db`, the only vote
    /// `por_compromiso` reads.
    fn fila_recibo(dir: &tempfile::TempDir, id: &str, datos: serde_json::Value, sufijo: &str) {
        let base = relay_log::conectar(&relay_log::ruta_db(dir.path())).expect("db");
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, datos.to_string(), "h", sufijo, ENCARGO_TS],
        )
        .expect("recibo");
    }

    #[test]
    fn an_open_encargo_without_work_blocks_the_close() {
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        let r = por_compromiso(dir.path(), "PM-x", false);
        assert_ticket_block(&r);
    }

    #[test]
    fn a_launched_pedido_in_the_db_is_running_work_for_its_ticket() {
        // COMPROMISO-DEV-VIVO: a `lanzado` row only holds while its session
        // still runs (numeric pid here, alive, through the same liveness
        // the launcher and the motor use).
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        let vivo = std::process::id() as i64;
        fila_recibo(
            &dir,
            "T-1--PM-x--1",
            serde_json::json!({"id": "T-1--PM-x--1", "ticket": "T-1", "status": "lanzado", "session": vivo}),
            ".delivery",
        );
        assert_eq!(por_compromiso(dir.path(), "PM-x", false), None);
    }

    #[test]
    fn a_launched_pedido_with_a_dead_session_pushes_again() {
        // COMPROMISO-DEV-VIVO: the session died without delivering, so the
        // commitment shows again instead of waiting on nobody.
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        fila_recibo(
            &dir,
            "T-1--PM-x--1",
            serde_json::json!({"id": "T-1--PM-x--1", "ticket": "T-1", "status": "lanzado", "session": 2147483647i64}),
            ".delivery",
        );
        assert_ticket_block(&por_compromiso(dir.path(), "PM-x", false));
    }

    #[test]
    fn a_queued_launcher_order_holds_the_turn() {
        // COMPROMISO-DEV-VIVO: a launcher queue order waiting for a slot
        // holds the turn; the PM's launch is done.
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        std::fs::create_dir_all(dir.path().join(".lanzar")).expect("cola");
        std::fs::write(
            dir.path().join(".lanzar").join("T-1--PM-x--1.json"),
            r#"{"id":"T-1--PM-x--1","ticket":"T-1"}"#,
        )
        .expect("cola");
        assert_eq!(por_compromiso(dir.path(), "PM-x", false), None);
    }

    #[test]
    fn a_discarded_pedido_with_a_stale_launch_delivery_pushes() {
        // DESCARTE-CIERRA-RECIBO: the discard left a stale `.delivery` naming
        // `lanzado`; the table vote is `descartado`, and only it counts.
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        fila_recibo(
            &dir,
            "T-1--PM-x--1",
            serde_json::json!({"id": "T-1--PM-x--1", "ticket": "T-1", "status": "descartado"}),
            ".delivery",
        );
        std::fs::create_dir_all(dir.path().join(".lanzar")).expect("cola");
        std::fs::write(
            dir.path().join(".lanzar").join("T-1--PM-x--1.delivery"),
            r#"{"id":"T-1--PM-x--1","ticket":"T-1","status":"lanzado"}"#,
        )
        .expect("stale delivery");
        assert_ticket_block(&por_compromiso(dir.path(), "PM-x", false));
    }

    #[test]
    fn a_delivered_receipt_pushes() {
        // Delivered waits on the PM, so it never counts as running work.
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        fila_recibo(
            &dir,
            "T-1--PM-x--1",
            serde_json::json!({"id": "T-1--PM-x--1", "ticket": "T-1", "status": "delivered"}),
            ".delivery",
        );
        assert_ticket_block(&por_compromiso(dir.path(), "PM-x", false));
    }

    #[test]
    fn a_blocked_receipt_pushes() {
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        fila_recibo(
            &dir,
            "T-1--PM-x--1",
            serde_json::json!({"id": "T-1--PM-x--1", "ticket": "T-1", "status": "bloqueado"}),
            ".delivery",
        );
        assert_ticket_block(&por_compromiso(dir.path(), "PM-x", false));
    }

    #[test]
    fn a_delivered_receipt_for_its_pr_pushes() {
        let dir = encargo_inbox("T-9", Some("pr:1288"));
        fila_recibo(
            &dir,
            "T-9--PM-x--1",
            serde_json::json!({"id": "T-9--PM-x--1", "ticket": "T-9", "pr": 1288, "status": "delivered"}),
            ".delivery",
        );
        let r = por_compromiso(dir.path(), "PM-x", false);
        assert!(
            r.as_deref()
                .is_some_and(|t| t.contains("M-1 de claude sigue abierto")),
            "{r:?}"
        );
    }

    /// `por_compromiso` of `PM-x` owing `objeto`, with one gate row of PR `pr`
    /// in `estado`. The inbox lives under the gestion, which holds the queue.
    fn block_with_gate_row(objeto: &str, pr: u64, estado: &str) -> Option<String> {
        let dir = tempfile::tempdir().expect("tempdir");
        let gestion = dir.path().join("gestion");
        std::fs::create_dir_all(gestion.join(".sesiones")).expect("sesiones");
        let row = serde_json::json!({"id": "G-1", "seq": 1, "proyecto": "p", "tipo": "entrega",
            "estado": estado, "encolado_ts": 0, "pr": pr});
        std::fs::write(
            gestion.join(".sesiones").join("gate-cola.jsonl"),
            row.to_string(),
        )
        .expect("gate queue");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
        asegurar_fixture(&base, "PM-x", "M-7", Some(objeto));
        drop(base);
        por_compromiso(&inbox, "PM-x", false)
    }

    #[test]
    fn a_live_gate_row_is_running_work_for_its_pr() {
        assert_eq!(block_with_gate_row("pr:1288", 1288, "corriendo"), None);
    }

    /// TURNO-VE-GATE-DE-PR: the object producers write today names the repo
    /// and the head; its running gate lets the turn close.
    #[test]
    fn a_live_gate_row_is_running_work_for_a_pr_object_with_repo_and_head() {
        let objeto = "pr:mcalza96/agent-relay#2392@cad23f5";
        assert_eq!(block_with_gate_row(objeto, 2392, "corriendo"), None);
    }

    #[test]
    fn an_ended_gate_row_holds_the_turn_of_a_pr_object_with_repo_and_head() {
        let objeto = "pr:mcalza96/agent-relay#2392@cad23f5";
        let r = block_with_gate_row(objeto, 2392, "verde");
        assert!(r.is_some_and(|t| t.starts_with("[compromiso abierto]")));
    }

    #[test]
    fn an_open_commitment_blocks_once_per_window_not_every_turn() {
        // EMPUJE-UNICO (12-12): the second stop of the same turn never
        // injects (`activo`), and the next turn inside the window lets the
        // same line close too: pushing it every turn woke one PM 375 times
        // an hour. Past the window, or with a changed fact, it pushes again
        // (relay-engine it::sondeo).
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        assert!(por_compromiso(dir.path(), "PM-x", false).is_some());
        assert_eq!(por_compromiso(dir.path(), "PM-x", true), None);
        assert_eq!(por_compromiso(dir.path(), "PM-x", false), None);
    }

    #[test]
    fn the_second_stop_of_the_same_turn_never_injects() {
        let dir = encargo_inbox("T-1", Some("ticket:T-1"));
        assert_eq!(por_compromiso(dir.path(), "PM-x", true), None);
    }

    /// COMPROMISO-C2 criterion 5: a ticket waiting on an open dependency
    /// holds no turn (`espera Y`, no push).
    #[test]
    fn a_commitment_waiting_on_a_dependency_holds_no_turn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = relay_log::conectar(&relay_log::ruta_db(dir.path())).expect("db");
        let hechos = relay_avisos::siguiente::Hechos {
            stuck: Some(relay_avisos::siguiente::Stuck::WaitingDependency(
                "FUENTE-UNICA-R4".to_string(),
            )),
            ..Default::default()
        };
        relay_avisos::compromiso::asegurar_compromiso(
            &base,
            &relay_avisos::compromiso::EnsureRequest {
                holder: "PM-x",
                message_id: "M-1",
                sender: "tablero",
                when: ENCARGO_TS,
                object: "ticket:T-1",
                origin: "tablero",
                facts: &hechos,
            },
        )
        .expect("ensure");
        drop(base);
        assert_eq!(por_compromiso(dir.path(), "PM-x", false), None);
    }

    #[test]
    fn no_obligations_closes_like_today() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(por_compromiso(dir.path(), "PM-x", false), None);
    }

    #[test]
    fn an_encargo_without_object_and_another_mailbox_close_like_today() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = relay_log::conectar(&relay_log::ruta_db(dir.path())).expect("db");
        asegurar_fixture(&base, "PM-x", "M-1", None);
        asegurar_fixture(&base, "PM-y", "M-2", Some("ticket:T-9"));
        drop(base);
        assert_eq!(por_compromiso(dir.path(), "PM-x", false), None);
    }

    #[test]
    fn a_pending_background_task_lets_it_close_until_its_notice_arrives() {
        let texto = "Después sigo con turn-end.";
        assert_eq!(veredicto(texto, LANZO, false), None);
        let cola = format!("{LANZO}\n{AVISO_B123}");
        assert!(veredicto(texto, &cola, false).is_some());
    }

    #[test]
    fn questions_conditionals_reports_and_the_second_stop_close() {
        assert_eq!(veredicto("¿Hago la versión mínima ahora?", "", false), None);
        assert_eq!(
            veredicto("Cuando mergees, empiezo la etapa 3.", "", false),
            None
        );
        assert_eq!(
            veredicto("Mergeé la PR #1151 y bajó el Python.", "", false),
            None
        );
        assert_eq!(veredicto("Ahora hago la PR.", "", true), None);
    }

    #[test]
    fn only_the_last_paragraph_counts_and_code_is_ignored() {
        assert_eq!(
            veredicto("Ahora hago X.\n\nHecho: X mergeado.", "", false),
            None
        );
        assert_eq!(
            veredicto("Corrí `lanzo algo` sin promesa.", "", false),
            None
        );
    }

    #[test]
    fn the_last_assistant_text_comes_from_the_transcript_tail() {
        let cola = concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"viejo"}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use"},{"type":"text","text":"nuevo"}]}}"#,
            "\n",
            r#"{"type":"user","message":{"content":"x"}}"#
        );
        assert_eq!(ultimo_texto(cola).as_deref(), Some("nuevo"));
    }
}
