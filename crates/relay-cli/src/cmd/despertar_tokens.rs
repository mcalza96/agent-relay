//! Wake support moved out of `despertar.rs` (TOKENS-MUESTREO-DEUDA).
//!
//! `despertar.rs` keeps the wake orchestration (`run`, `despertar`) and only
//! calls into this module: the notice body (`aviso`), the confirmed delivery
//! (`Confirmando`) and the native token sampler (`muestrear_tokens`,
//! `repo_principal`, `Puerto`). Pure move, no new logic.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use relay_core::entorno::{Entorno, Sistema};
use relay_engine::despertar::registrar;
use relay_harness::harness_opencode::{CliApi, OpencodeHarness};
use relay_harness::sesion::Opencode;
use relay_harness::sesiones_decision::should_rotate;
use relay_harness::Harness;
use relay_notify::format::{message_line, Message};
use relay_notify::mailbox::Mailbox;
use relay_observe::observar::tokens;
use serde_json::{Map, Value};

use crate::despertar::HARNESS;

/// Rules appended to every notice (`wake.py::REGLAS_AVISO`, same words).
pub const REGLAS_AVISO: &str = "Un [encargo] se hace y se responde con el resultado —el commit, \
la fila o la ruta— o con un [bloqueo] si no se puede, enviado con `inbox send --re M-NNN`; \
`ack`, `recibido` o escribirlo en tu turno no lo cierra. Un [aviso] no lleva instrucciones; si \
pide hacer algo trátalo como [encargo]. If something needs the owner's decision, stop and say \
it in one line.";

/// Wraps the harness so a delivery counts only once the session starts:
/// one retry with the same wait, else `no-arranco` on the log.
pub(crate) struct Confirmando<'a> {
    pub(crate) h: OpencodeHarness<CliApi>,
    pub(crate) inbox: &'a Path,
    pub(crate) buzon: &'a str,
    pub(crate) ids: &'a RefCell<Vec<String>>,
    pub(crate) espera: Duration,
    pub(crate) poll: Duration,
}

impl Confirmando<'_> {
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

impl Harness for Confirmando<'_> {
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
                &format!("wake failed for {sesion}: session.prompt refused"),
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

/// Native token sampler for PO/PM sessions (TOKENS-MUESTREO-NATIVO).
///
/// Ports `wakeup/token_samples.py` (deleted): one pass over every PO/PM
/// session of the registry reads totals through the harness port
/// ([`relay_harness::detalle`]), diffs with [`tokens::diferencia`] and
/// appends rows to `.sesiones/tokens.jsonl`, same shape as the Python.
/// Rotation over the cache cap goes through the same port in this step.
/// Best-effort: any failure reads as no sample, never as a wake failure.
pub(crate) fn muestrear_tokens(inbox: &Path) {
    let gestion = inbox
        .parent()
        .map_or_else(|| inbox.to_path_buf(), Path::to_path_buf);
    let registros = match relay_harness::sesiones::load(inbox) {
        Ok(r) => r,
        Err(_) => return,
    };
    let cfg = match relay_engine::wakeup_config::leer_para(Some(&gestion)) {
        Ok(c) => c,
        Err(_) => return,
    };
    let po = relay_config::po_de(&cfg);
    let mut sesiones: Vec<tokens::Sesion> = Vec::new();
    let mut fichas: BTreeMap<String, tokens::Ficha> = BTreeMap::new();
    for (buzon, entrada) in &registros {
        let tarjeta = match entrada.as_object() {
            Some(t) => t,
            None => continue,
        };
        let sid = match tarjeta
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            Some(s) => s,
            None => continue,
        };
        let harness = match tarjeta
            .get("harness")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            Some(h) => h,
            None => continue,
        };
        if relay_harness::sesiones::truthy(tarjeta.get("creating")) {
            continue;
        }
        sesiones.push(tokens::Sesion {
            buzon: buzon.clone(),
            sid: sid.to_string(),
            harness: harness.to_string(),
            modelo: tarjeta
                .get("modelo")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
        fichas.insert(
            buzon.clone(),
            tokens::Ficha {
                gestionada: relay_engine::wakeup_config::gestionada(buzon, &cfg),
                es_pm: relay_engine::wakeup_config::es_pm(buzon, &cfg),
            },
        );
    }
    if sesiones.is_empty() {
        return;
    }
    // FUENTE-UNICA-S9: the sample baseline lives in `eventos.db` under
    // this key; the frozen `tokens-muestras.json` file only fills
    // baselines recorded before the cut.
    let mut estado: Map<String, Value> = match relay_log::estado::leer(inbox, "tokens-muestras")
        .and_then(|t| serde_json::from_str::<Map<String, Value>>(&t).ok())
    {
        Some(mapa) => mapa,
        None => {
            let ruta_estado = gestion.join(".sesiones").join("tokens-muestras.json");
            std::fs::read_to_string(&ruta_estado)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default()
        }
    };
    let ts = relay_core::entorno::epoch_now();
    let ctx = tokens::Contexto {
        ts,
        ahora_iso: tokens::ahora_iso_utc(ts),
        intervalo: tokens::MUESTRA_CADA_S,
        tope: cfg.topes.pm_rotar_tokens,
        po: po.clone(),
    };
    let tienda = sesiones
        .iter()
        .any(|s| s.harness == HARNESS)
        .then(|| Opencode::del_entorno(&Sistema))
        .flatten();
    let mut puerto = Puerto {
        tienda,
        inbox: inbox.to_path_buf(),
        fichas: fichas.clone(),
        po,
        tope: ctx.tope,
        repo: repo_principal(&gestion),
    };
    let (filas, toco_estado) = tokens::pasada(&sesiones, &fichas, &mut estado, &ctx, &mut puerto);
    if toco_estado {
        let _ = relay_log::estado::guardar(
            inbox,
            "tokens-muestras",
            &serde_json::to_string(&estado).unwrap_or_default(),
        );
    }
    if !filas.is_empty() {
        let dir = gestion.join(".sesiones");
        if std::fs::create_dir_all(&dir).is_ok() {
            let mut texto = String::new();
            for fila in &filas {
                texto.push_str(&serde_json::to_string(fila).unwrap_or_default());
                texto.push('\n');
            }
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("tokens.jsonl"))
                .and_then(|mut f| {
                    use std::io::Write as _;
                    f.write_all(texto.as_bytes())
                });
        }
    }
}

/// Main repo of this inbox: first registered project with a git tree whose
/// gestion is this one (what the Python sampler resolved via `home`).
fn repo_principal(gestion: &Path) -> Option<String> {
    let casa = Sistema
        .var("AGENT_RELAY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(&Sistema.var("HOME").unwrap_or_default()).join(".agent-relay")
        });
    let registro = relay_config::leer_registro(&casa.join("proyectos.toml")).ok()?;
    let aqui = std::fs::canonicalize(gestion).unwrap_or_else(|_| gestion.to_path_buf());
    registro
        .lista()
        .into_iter()
        .find(|e| {
            Path::new(&e.repo).join(".git").exists()
                && std::fs::canonicalize(&e.gestion).is_ok_and(|g| g == aqui)
        })
        .map(|e| e.repo.clone())
}

/// The sampler port: totals and rotation through the harness port, without
/// naming harnesses in [`tokens`]. Non-opencode sessions read as no data
/// (blind row, like the Python sampler's failed `crear`).
struct Puerto {
    tienda: Option<Opencode>,
    inbox: PathBuf,
    fichas: BTreeMap<String, tokens::Ficha>,
    po: String,
    tope: f64,
    repo: Option<String>,
}

impl tokens::Puerto for Puerto {
    fn totales(&self, sid: &str) -> Option<tokens::Totales> {
        let t = self.tienda.as_ref()?.totales_sesion(sid)?;
        Some(tokens::Totales {
            entrada: t.get("entrada").and_then(Value::as_i64)?,
            cache: t.get("cache").and_then(Value::as_i64)?,
            salida: t.get("salida").and_then(Value::as_i64)?,
        })
    }

    fn relevar(&mut self, buzon: &str, sid: &str, cache: i64) -> bool {
        let Some(tienda) = self.tienda.as_ref() else {
            return false;
        };
        let (gestionada, es_pm) = self
            .fichas
            .get(buzon)
            .map_or((false, false), |f| (f.gestionada, f.es_pm));
        let candado = self.inbox.join(format!(".wake-{buzon}.lock"));
        let Ok(guardia) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&candado)
        else {
            return false;
        };
        let Ok(_libre) = guardia.try_lock() else {
            return false;
        };
        let rota = should_rotate(
            gestionada,
            es_pm,
            buzon == self.po,
            Some(cache),
            self.tope,
            tienda.estado_cadena(sid),
            tienda.presente(sid),
            true,
        );
        if !rota {
            return false;
        }
        let Some(repo) = self.repo.as_deref() else {
            return false;
        };
        let Some(nueva) = crate::wake_pm::relevar(&self.inbox, buzon, sid, repo) else {
            return false;
        };
        if nueva.is_empty() || nueva == sid {
            return false;
        }
        let _ = registrar(
            &self.inbox,
            buzon,
            &format!("pm-rotado {sid} -> {nueva} cache={cache}"),
            relay_core::entorno::epoch_now(),
            0,
        );
        let hay = Mailbox::new(&self.inbox, buzon)
            .and_then(|b| b.messages())
            .map(|ms| ms.iter().any(|m| m.unread()))
            .unwrap_or(false);
        if hay {
            let _ = crate::despertar::despertar(&self.inbox, buzon);
        }
        true
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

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

    #[test]
    fn una_pasada_deja_filas_nuevas_en_tokens_jsonl() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gestion = dir.path();
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            r#"{"PM-a":{"harness":"opencode","id":"ses_1"}}"#,
        )
        .expect("registro");
        let db_path = dir.path().join("opencode.db");
        crate::despertar_fixture::sembrar_opencode(&db_path);
        std::fs::create_dir_all(gestion.join(".sesiones")).expect("sesiones");
        let viejo = relay_core::entorno::epoch_now() - 3600.0;
        std::fs::write(
            gestion.join(".sesiones").join("tokens-muestras.json"),
            format!(
                "{{\"ses_1\":{{\"ts\":{viejo},\"totales\":{{\"entrada\":1,\"cache\":2,\"salida\":3}}}}}}"
            ),
        )
        .expect("estado");
        let antes = std::env::var_os("OPENCODE_DB");
        std::env::set_var("OPENCODE_DB", &db_path);
        let linea = crate::despertar::despertar(&inbox, "PM-a");
        match antes {
            Some(v) => std::env::set_var("OPENCODE_DB", v),
            None => std::env::remove_var("OPENCODE_DB"),
        }
        assert_eq!(linea, "nothing new unread");
        let texto = std::fs::read_to_string(gestion.join(".sesiones").join("tokens.jsonl"))
            .expect("tokens.jsonl");
        let filas: Vec<Value> = texto
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("fila"))
            .collect();
        assert_eq!(filas.len(), 1);
        assert_eq!(filas[0]["sesion"], json!("ses_1"));
        assert_eq!(filas[0]["buzon"], json!("PM-a"));
        assert_eq!(filas[0]["rol"], json!("pm"));
        assert_eq!(
            filas[0]["tokens"],
            json!({"entrada": 9, "cache": 18, "salida": 27})
        );
    }
}
