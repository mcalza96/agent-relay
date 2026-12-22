//! Wake support moved out of `despertar.rs` (TOKENS-MUESTREO-DEUDA).
//!
//! `despertar.rs` keeps the wake orchestration (`run`, `despertar`) and only
//! calls into this module: the notice body (`aviso`) and the confirmed
//! delivery (`Confirmando`). `repo_principal` names the app checkout a wake
//! runs in.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use relay_core::entorno::{Entorno, Sistema};
use relay_engine_servicio::despertar::registrar;
use relay_harness::Harness;
use relay_notify::format::{message_line, Message};

/// Rules appended to every notice (`wake.py::REGLAS_AVISO`, same words).
pub const REGLAS_AVISO: &str = "Un [encargo] se hace y se responde con el resultado —el commit, \
la fila o la ruta— o con un [bloqueo] si no se puede, enviado con `inbox send --re M-NNN`; \
`ack`, `recibido` o escribirlo en tu turno no lo cierra. Un [aviso] no lleva instrucciones; si \
pide hacer algo trátalo como [encargo]. If something needs the owner's decision, stop and say \
it in one line.";

/// Wraps the harness so a delivery counts only once the session starts:
/// one retry with the same wait, else `no-arranco` on the log.
pub(crate) struct Confirmando<'a, H: Harness + ?Sized> {
    pub(crate) h: &'a mut H,
    pub(crate) inbox: &'a Path,
    pub(crate) buzon: &'a str,
    pub(crate) ids: &'a RefCell<Vec<String>>,
    pub(crate) espera: Duration,
    pub(crate) poll: Duration,
    /// Log label when delivery refuses (opencode service vs grok spawn).
    pub(crate) fallo_etiqueta: &'static str,
}

impl<H: Harness + ?Sized> Confirmando<'_, H> {
    fn arranco(&self, sid: &str) -> bool {
        let limite = Instant::now() + self.espera;
        loop {
            if self.h.ocupada(sid) {
                return true;
            }
            if Instant::now() >= limite {
                return false;
            }
            std::thread::sleep(self.poll);
        }
    }
}

impl<H: Harness + ?Sized> Harness for Confirmando<'_, H> {
    fn encontrar_sesion(&self, buzon: &str) -> Option<String> {
        self.h.encontrar_sesion(buzon)
    }
    fn ocupada(&self, sesion: &str) -> bool {
        self.h.ocupada(sesion)
    }
    fn despertable(&self, sesion: &str) -> bool {
        self.h.despertable(sesion)
    }
    fn compacto_desde(&self, sesion: &str, ts: f64) -> Option<bool> {
        self.h.compacto_desde(sesion, ts)
    }
    fn entregar(&mut self, sesion: &str, aviso: &str) -> bool {
        if !self.h.entregar(sesion, aviso) {
            let _ = registrar(
                self.inbox,
                self.buzon,
                &format!("wake failed for {sesion}: {}", self.fallo_etiqueta),
                relay_core::entorno::epoch_now(),
                0,
            );
            return false;
        }
        if self.arranco(sesion) || (self.h.entregar(sesion, aviso) && self.arranco(sesion)) {
            return true;
        }
        let ids = self.ids.borrow().join(" ");
        let _ = registrar(
            self.inbox,
            self.buzon,
            &format!("no-arranco {sesion} for {ids}"),
            relay_core::entorno::epoch_now(),
            0,
        );
        false
    }
}

/// Times each unread id was already announced to `pm` (M-598 cap).
fn conteo_wakes(log: &str, pm: &str, ids: &[String]) -> BTreeMap<String, usize> {
    let mut conteo = BTreeMap::new();
    let marca = format!(" {pm} woke ");
    for linea in log.lines() {
        let Some(pos) = linea.find(&marca) else {
            continue;
        };
        let Some(lista) = linea[pos..].split(" for ").nth(1) else {
            continue;
        };
        let vistos: HashSet<&str> = lista.split_whitespace().collect();
        for id in ids {
            if vistos.contains(id.as_str()) {
                *conteo.entry(id.clone()).or_insert(0) += 1;
            }
        }
    }
    conteo
}

/// The notice body (`wake.py::aviso_wake`): unread not yet announced, oldest
/// first, within the message and char caps; returns it with the ids loaded.
#[must_use]
pub fn aviso(
    inbox: &str,
    pm: &str,
    noleidos: &[Message],
    anunciados: &HashSet<String>,
    log: &str,
    topes: &relay_config::topes::Topes,
) -> (String, Vec<String>) {
    let todos: Vec<String> = noleidos.iter().map(|m| m.id.clone()).collect();
    let tope_reenvios = topes.dp_tope_reenvios as usize;
    if conteo_wakes(log, pm, &todos)
        .values()
        .any(|n| *n > tope_reenvios)
    {
        return (
            format!(
                "tienes {} pendientes: {}, haz ack",
                todos.len(),
                todos.join(", ")
            ),
            todos,
        );
    }
    let tope_n = topes.dp_aviso_max_mensajes as usize;
    let tope_chars = topes.dp_aviso_max_chars as usize;
    let (nuevos, viejos): (Vec<&Message>, Vec<&Message>) =
        noleidos.iter().partition(|m| !anunciados.contains(&m.id));
    let mut cargados: Vec<(String, String)> = Vec::new();
    let mut quedan: Vec<String> = Vec::new();
    let mut chars = 0usize;
    for (i, m) in nuevos.iter().enumerate() {
        let linea = message_line(m, inbox);
        let largo = linea.chars().count();
        if !cargados.is_empty() && (cargados.len() >= tope_n || chars + largo + 1 > tope_chars) {
            quedan = nuevos[i..].iter().map(|x| x.id.clone()).collect();
            break;
        }
        if chars + largo + 1 > tope_chars {
            let hueco = tope_chars.saturating_sub(chars + 1);
            let corto: String = linea.chars().take(hueco).collect();
            cargados.push((m.id.clone(), format!("{corto}… (completo con `read`)")));
            quedan = nuevos[i + 1..].iter().map(|x| x.id.clone()).collect();
            break;
        }
        cargados.push((m.id.clone(), linea));
        chars += largo + 1;
    }
    let ids: Vec<String> = cargados.iter().map(|(id, _)| id.clone()).collect();
    let mut partes = vec![format!(
        "{pm}: {} mensajes; no corras `read`: están aquí.",
        ids.len()
    )];
    partes.extend(cargados.into_iter().map(|(_, l)| l));
    if !quedan.is_empty() {
        partes.push(format!(
            "quedan {}: {}; para verlos corre `relay inbox read {inbox} {pm}`",
            quedan.len(),
            quedan.join(" ")
        ));
    }
    if !viejos.is_empty() {
        let v: Vec<&str> = viejos.iter().map(|m| m.id.as_str()).collect();
        partes.push(format!("siguen sin ack: {}", v.join(", ")));
    }
    let mut cierre: Vec<String> = ids.clone();
    cierre.extend(viejos.iter().map(|m| m.id.clone()));
    if !cierre.is_empty() {
        partes.push(format!(
            "Tras actuar: `relay inbox ack {inbox} {pm} {}`",
            cierre.join(" ")
        ));
    }
    partes.push(REGLAS_AVISO.to_string());
    (partes.join("\n"), ids)
}

/// Main repo of this inbox: first registered project with a git tree whose
/// gestion is this one.
pub(crate) fn repo_principal(gestion: &Path) -> Option<String> {
    let casa = Sistema
        .var("AGENT_RELAY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(&Sistema.var("HOME").unwrap_or_default()).join(".agent-relay")
        });
    let registro = relay_config::leer_registro(&casa.join("proyectos.toml")).ok()?;
    let aqui = relay_core::fs::canonical(gestion).unwrap_or_else(|_| gestion.to_path_buf());
    registro
        .lista()
        .into_iter()
        .find(|e| {
            Path::new(&e.repo).join(".git").exists()
                && relay_core::fs::canonical(Path::new(&e.gestion)).is_ok_and(|g| g == aqui)
        })
        .map(|e| e.repo.clone())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn msg(id: &str, texto: &str) -> Message {
        Message {
            id: id.to_string(),
            sender: "PM-x".to_string(),
            sent: "2026-12-09 18:00 +0000".to_string(),
            text: texto.to_string(),
            read: "unread".to_string(),
            ack_by: String::new(),
        }
    }

    #[test]
    fn the_notice_carries_new_messages_and_names_announced_ones() {
        let topes = relay_config::topes::Topes::default();
        let ms = [msg("M-1", "[encargo] uno"), msg("M-2", "[encargo] dos")];
        let anunciados: HashSet<String> = ["M-1".to_string()].into();
        let (texto, ids) = aviso("/g/inbox", "PM-a", &ms, &anunciados, "", &topes);
        assert_eq!(ids, vec!["M-2".to_string()]);
        assert!(texto.contains("[encargo] dos"));
        assert!(!texto.contains("[encargo] uno"));
        assert!(texto.contains("siguen sin ack: M-1"));
        assert!(texto.contains("relay inbox ack /g/inbox PM-a M-2 M-1"));
        assert!(texto.ends_with(REGLAS_AVISO));
    }

    #[test]
    fn past_the_resend_cap_only_the_summary_goes() {
        let topes = relay_config::topes::Topes::default();
        let tope = topes.dp_tope_reenvios as usize;
        let log: String = (0..=tope)
            .map(|_| "2026-12-09 18:00 +0000 PM-a woke ses_1 for M-1\n")
            .collect();
        let (texto, ids) = aviso(
            "/g",
            "PM-a",
            &[msg("M-1", "[encargo] x")],
            &HashSet::new(),
            &log,
            &topes,
        );
        assert_eq!(texto, "tienes 1 pendientes: M-1, haz ack");
        assert_eq!(ids, vec!["M-1".to_string()]);
    }

    #[test]
    fn wakes_of_another_mailbox_do_not_count_toward_the_cap() {
        let log = "t PM-b woke ses_1 for M-1\nt PM-a woke ses_1 for M-1 M-2\n";
        let c = conteo_wakes(log, "PM-a", &["M-1".to_string(), "M-3".to_string()]);
        assert_eq!(c.get("M-1"), Some(&1));
        assert_eq!(c.get("M-3"), None);
    }

    #[test]
    fn the_char_cap_cuts_and_names_the_rest() {
        let topes = relay_config::topes::Topes {
            dp_aviso_max_chars: 80.0,
            ..Default::default()
        };
        let largo = "x".repeat(60);
        let ms = [msg("M-1", &largo), msg("M-2", &largo)];
        let (texto, ids) = aviso("/g", "PM-a", &ms, &HashSet::new(), "", &topes);
        assert_eq!(ids, vec!["M-1".to_string()]);
        assert!(texto.contains("quedan 1: M-2"));
    }
}
