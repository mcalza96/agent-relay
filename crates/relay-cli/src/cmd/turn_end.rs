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
//! list handed back [`TOPE_EMPUJES`] times in a row lets the turn close.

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
/// Same next-work list handed back this many times in a row: the agent is stuck.
pub const TOPE_EMPUJES: usize = 3;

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
    let razon = veredicto(&texto, &cola, activo).or_else(|| {
        let para = args
            .windows(2)
            .find(|w| w[0] == "--to")
            .map(|w| w[1].clone())?;
        (pendientes(&cola) == 0 && !pregunta(&texto)).then_some(())?;
        por_mandato(&crate::mandate::raiz(args), &para)
    });
    if let Some(razon) = razon {
        println!("{}", json!({"decision": "block", "reason": razon}));
    }
    0
}

/// The close ends asking something (a decision for the owner): never blocked.
fn pregunta(texto: &str) -> bool {
    ultimo_parrafo(texto).trim_end().ends_with('?')
}

/// The live mandate's next work as a block reason; `None` lets the turn close.
pub fn por_mandato(inbox: &std::path::Path, para: &str) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let (m, s) = crate::mandate::consultar(inbox, para).ok()??;
    if s.next.is_empty() {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.next.hash(&mut h);
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).ok()?;
    let seguidos = relay_log::mandato::empujar(
        &mut base,
        &m.id,
        &format!("{:x}", h.finish()),
        &crate::mandate::ahora(),
    )
    .ok()?;
    (seguidos <= TOPE_EMPUJES).then(|| razon_mandato(&m, &s))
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
        "turn-end: mandate {}{} from {} is live: «{}». Nothing is running in the background. \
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
    fn a_promise_with_nothing_running_keeps_the_turn() {
        let r = veredicto(
            "Listo el commit.\n\nAhora hago la PR y el merge.",
            "",
            false,
        );
        assert!(r.unwrap().contains("Ahora hago la PR"));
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
