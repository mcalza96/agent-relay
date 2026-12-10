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
//! MANDATE-CORE: with `--to WHO` (and `--inbox DIR`), when the addressee has
//! a live mandate, nothing runs in the background and the close does not end
//! on a question, the hook hands the mandate and its next work back. The same
//! list handed back [`TOPE_EMPUJES`] times in a row with no progress in
//! between lets the turn close, and that close is shown to the owner
//! (`systemMessage`) instead of passing in silence (TURN-END-PROGRESO).
//!
//! Progress is what changed since the previous nudge: a branch head of the
//! session's repository or the last file write of the transcript. A PO that
//! commits or edits between nudges is working, so its count starts over.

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
/// Same next-work list handed back this many times in a row: the agent is stuck
/// (owner 2026-12-07: «con 2 crees que sea suficiente?» «Si»).
pub const TOPE_EMPUJES: usize = 2;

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
    // demasiado»): with a live mandate the decision reads facts only. A task
    // running in the background (a gate, a merge) is waiting, not mandate work,
    // so it no longer lets the turn close; only a closing question does. The
    // promise wording is read only by sessions without a mandate.
    let para = args
        .windows(2)
        .find(|w| w[0] == "--to")
        .map(|w| w[1].clone());
    let repo = evento["cwd"].as_str().map(std::path::Path::new);
    let mandato = para.as_ref().and_then(|p| {
        (!pregunta(&texto)).then_some(())?;
        // TURN-END-BUZON (owner 2026-12-07): an unread message is a prompt the
        // mailbox plugin is holding until the turn ends; keeping the turn
        // would starve it, so the close is let through.
        (!sin_leer(&crate::mandate::raiz(args), p, &crate::mandate::ahora())).then_some(())?;
        // One consult per stop: `lanzables` takes seconds and the hook has
        // a 10 s budget, so a second consult killed it (TURN-END-UNA-CONSULTA).
        let consulta = crate::mandate::consultar(&crate::mandate::raiz(args), p).ok()??;
        Some(por_mandato(
            &crate::mandate::raiz(args),
            consulta,
            &avance(&cola, repo),
            pendientes(&cola) > 0,
        ))
    });
    let salida = match mandato {
        Some(empuje) => empuje,
        None => veredicto(&texto, &cola, activo).map(Empuje::Seguir),
    };
    match salida {
        Some(Empuje::Seguir(razon)) => {
            println!("{}", json!({"decision": "block", "reason": razon}));
        }
        Some(Empuje::Tope(aviso)) => println!("{}", json!({"systemMessage": aviso})),
        None => {}
    }
    0
}

/// What the hook does with a live mandate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Empuje {
    /// Keep the turn: the reason hands the next work back.
    Seguir(String),
    /// The cap was reached with no progress: the turn closes, the owner sees it.
    Tope(String),
}

/// Progress marker: the branch heads of `repo` plus the id of the last file
/// write in the transcript tail. It changes iff a commit or an edit happened.
#[must_use]
pub fn avance(cola: &str, repo: Option<&std::path::Path>) -> String {
    let heads = repo
        .and_then(|r| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(r)
                .args(["for-each-ref", "--format=%(objectname)", "refs/heads"])
                .output()
                .ok()
        })
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    format!("{heads}|{}", ultima_escritura(cola).unwrap_or_default())
}

/// The id of the last Edit/Write/NotebookEdit tool call in the transcript tail.
fn ultima_escritura(cola: &str) -> Option<String> {
    cola.lines().rev().find_map(|linea| {
        let v: Value = serde_json::from_str(linea).ok()?;
        if v["type"] != "assistant" {
            return None;
        }
        v["message"]["content"]
            .as_array()?
            .iter()
            .rev()
            .find(|c| {
                c["type"] == "tool_use"
                    && matches!(c["name"].as_str(), Some("Edit" | "Write" | "NotebookEdit"))
            })
            .and_then(|c| c["id"].as_str().map(str::to_string))
    })
}

/// Unread rows newer than this are a plugin prompt still waiting; older ones
/// were already delivered and only left unacked.
pub const BUZON_RECIENTE_SEG: i64 = 30 * 60;

/// `para` has an unread row sent in the last [`BUZON_RECIENTE_SEG`] before
/// `ahora` (UTC RFC 3339); an unreadable mailbox or date counts as none.
pub fn sin_leer(inbox: &std::path::Path, para: &str, ahora: &str) -> bool {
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

/// Nudge fingerprint: the next list plus `avance`. Progress between two
/// nudges starts the count over.
#[must_use]
pub fn huella(s: &crate::mandate::Siguiente, avance: &str, esperando: bool) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.next.hash(&mut h);
    avance.hash(&mut h);
    esperando.hash(&mut h);
    format!("{:x}", h.finish())
}

/// The hook's answer for a consecutive-nudge count (this nudge included).
/// The first nudge past the cap is a [`Empuje::Tope`]; later ones close
/// quietly (one notice per stall).
fn decidir(
    m: &relay_log::mandato::Mandato,
    s: &crate::mandate::Siguiente,
    seguidos: usize,
    esperando: bool,
) -> Option<Empuje> {
    if seguidos <= TOPE_EMPUJES {
        return Some(Empuje::Seguir(razon_mandato(m, s)));
    }
    (!esperando && seguidos == TOPE_EMPUJES + 1).then(|| Empuje::Tope(aviso_tope(m, &m.to)))
}

/// The live mandate's next work as a block reason; `None` lets the turn close.
/// Records the nudge, so the cap sees it.
///
/// `esperando`: a background task the agent launched has no completion notice
/// yet. Those nudges count apart (the fingerprint carries the wait), and
/// past the cap the turn closes quietly: waiting is not a stall, so the owner
/// gets no notice, and a stall after the wait starts its own count.
pub fn por_mandato(
    inbox: &std::path::Path,
    (m, s): (relay_log::mandato::Mandato, crate::mandate::Siguiente),
    avance: &str,
    esperando: bool,
) -> Option<Empuje> {
    if s.next.is_empty() {
        return None;
    }
    let h = huella(&s, avance, esperando);
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).ok()?;
    let seguidos =
        relay_log::mandato::empujar(&mut base, &m.id, &h, &crate::mandate::ahora()).ok()?;
    decidir(&m, &s, seguidos, esperando)
}

/// Dry consult for `mandate nudge` without `--send`: what the next real
/// nudge would hand back, with the consecutive nudges already recorded for
/// its fingerprint. Writes nothing, so asking never spends the cap.
pub fn por_mandato_seco(
    inbox: &std::path::Path,
    (m, s): (relay_log::mandato::Mandato, crate::mandate::Siguiente),
    avance: &str,
    esperando: bool,
) -> Option<(Empuje, usize)> {
    if s.next.is_empty() {
        return None;
    }
    let h = huella(&s, avance, esperando);
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).ok()?;
    let seguidos = relay_log::mandato::seguidos(&base, &m.id, &h).ok()?;
    decidir(&m, &s, seguidos + 1, esperando).map(|e| (e, seguidos))
}

/// Owner-facing notice when the cap closes a turn with the mandate still live.
#[must_use]
pub fn aviso_tope(m: &relay_log::mandato::Mandato, para: &str) -> String {
    format!(
        "turn-end: {para} stopped with mandate {} live after {TOPE_EMPUJES} nudges with no \
         commit or edit in between. Ask it what blocks it, or close the mandate.",
        m.id
    )
}

/// Block text: the order word for word, its deadline and the work in reach.
#[must_use]
pub fn razon_mandato(m: &relay_log::mandato::Mandato, s: &crate::mandate::Siguiente) -> String {
    let hasta = m
        .until
        .as_deref()
        .map(|u| format!(" until {u}"))
        .unwrap_or_default();
    let lista: Vec<&str> = s.next.iter().take(8).map(String::as_str).collect();
    format!(
        "turn-end: mandate {}{} from {} is live: «{}». A task waiting in the background is not mandate work. \
         Next in scope: {}{}. Do one now with a tool; if none is doable by you, say why and ask \
         the owner a concrete question.",
        m.id,
        hasta,
        m.by,
        m.words,
        lista.join("; "),
        if s.blocked.is_empty() {
            String::new()
        } else {
            format!(" ({} blocked in scope)", s.blocked.len())
        },
    )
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
        assert!(!sin_leer(dir.path(), "claude", ahora));
        let fila = |cuando: &str, leido: &str| {
            format!("| M-1 | PM-x | {cuando} | [aviso] hola | {leido} |\n")
        };
        let escribir = |texto: String| {
            std::fs::write(dir.path().join("claude.md"), texto).expect("mailbox");
        };
        escribir(fila("2026-12-07 12:40 -0300", "unread"));
        assert!(sin_leer(dir.path(), "claude", ahora));
        escribir(fila("2026-12-07 12:40 -0300", "2026-12-07 15:41 +0000"));
        assert!(!sin_leer(dir.path(), "claude", ahora));
        // An old unread row was already delivered: the mandate push stays on.
        escribir(fila("2026-12-04 20:34 -0300", "unread"));
        assert!(!sin_leer(dir.path(), "claude", ahora));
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
    fn the_last_write_id_marks_an_edit_and_ignores_reads() {
        let cola = concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","id":"e1"}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","id":"r1"}]}}"#,
        );
        assert_eq!(ultima_escritura(cola).as_deref(), Some("e1"));
        assert_eq!(ultima_escritura(""), None);
        assert_ne!(avance(cola, None), avance("", None));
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
