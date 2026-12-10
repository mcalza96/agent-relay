//! `relay despertar <inbox> <mailbox>`: the wake, natively (WAKE-NATIVE).
//!
//! Replaces `wakeup/wake.py`.
//! One process per mailbox (a non-blocking flock), one notice per sleeping
//! batch (the nucleus in `relay_engine::despertar`), delivery through the
//! opencode service, confirmed by the session turning busy. Every woken id
//! leaves an `aviso.despertado` fact in `eventos.db`, so `relay inbox traza`
//! proves the wake from the database, not from the sender's word.
//!
//! A mailbox of another harness (claude) wakes through its own plugin hook;
//! under `inbox/.pausa` only its owner and the PO wake.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relay_core::entorno::{Entorno, Sistema};
use relay_engine::despertar::{bucle, NoLeido, Puerta};
use relay_engine::despertar_ancla::{
    anclas_entregadas, anotar_ancla, debe_traer_ancla, diferencia, filas_ancla, huella,
    motivo_ancla, MotivoAncla,
};
use relay_engine::despertar_log::{cola_log, ids_anunciados, registrar, ruta_log};
use relay_harness::harness_opencode::{CliApi, OpencodeHarness};
use relay_harness::sesion::Opencode;
use relay_harness::sesiones_decision::should_rotate;
use relay_harness::Harness;
use relay_notify::format::{message_line, Message};
use relay_notify::mailbox::Mailbox;
use relay_observe::observar::tokens;
use serde_json::{json, Map, Value};

/// The only harness this port wakes.
pub const HARNESS: &str = "opencode";
/// Seconds between retries while the session is busy (`despertar_poll_s`).
pub const POLL_S: u64 = 20;
/// Start confirmation: total wait and poll (`arranque_espera_s/_poll_s`).
pub const ARRANQUE_ESPERA_S: u64 = 60;
pub const ARRANQUE_POLL_S: u64 = 2;
/// Fact recorded per woken message.
pub const TIPO_DESPERTADO: &str = "aviso.despertado";

/// Rules appended to every notice (`wake.py::REGLAS_AVISO`, same words).
pub const REGLAS_AVISO: &str = "Un [encargo] se hace y se responde con el resultado —el commit, \
la fila o la ruta— o con un [bloqueo] si no se puede, enviado con `inbox send --re M-NNN`; \
`ack`, `recibido` o escribirlo en tu turno no lo cierra. Un [aviso] no lleva instrucciones; si \
pide hacer algo trátalo como [encargo]. If something needs the owner's decision, stop and say \
it in one line.";

fn ahora() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Registry entry of `buzon`: `(harness, id, creating, line)`.
fn entrada(inbox: &Path, buzon: &str) -> Option<(String, String, bool, Option<String>)> {
    let texto = std::fs::read_to_string(inbox.join(".pm-sessions.json")).ok()?;
    let mapa: Map<String, Value> = serde_json::from_str(&texto).ok()?;
    let e = mapa.get(buzon)?.as_object()?;
    let id = e.get("id")?.as_str().filter(|s| !s.is_empty())?.to_string();
    let harness = e.get("harness").and_then(Value::as_str)?.to_string();
    let creando = e
        .get("creating")
        .is_some_and(|v| !v.is_null() && v != false);
    let linea = e.get("linea").and_then(Value::as_str).map(str::to_string);
    Some((harness, id, creando, linea))
}

/// `inbox/.pausa`: only its owner and the PO wake while it exists.
fn pausa_niega(inbox: &Path, gestion: &Path, buzon: &str) -> bool {
    let Ok(texto) = std::fs::read_to_string(inbox.join(".pausa")) else {
        return false;
    };
    let dueno = serde_json::from_str::<Value>(&texto)
        .ok()
        .and_then(|v| v.get("owner").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let po = relay_board::ancla::buzon_po(gestion).unwrap_or_default();
    buzon != dueno && buzon != po
}

/// Pending marks left by a busy wake: each mailbox not being woken right
/// now gets its own `relay despertar` (DESPERTAR-PENDIENTE, event-driven).
fn retomar_pendientes(inbox: &Path, propio: &str) {
    let Ok(entradas) = std::fs::read_dir(dir_pendiente(inbox)) else {
        return;
    };
    let Ok(binario) = std::env::current_exe() else {
        return;
    };
    for e in entradas.flatten() {
        let nombre = e.file_name().to_string_lossy().to_string();
        if nombre == propio || nombre.ends_with(".en-curso") {
            continue;
        }
        let Some(candado) = en_curso(inbox, &nombre) else {
            continue;
        };
        drop(candado);
        let _ = std::fs::remove_file(e.path());
        let _ = std::process::Command::new(&binario)
            .arg("despertar")
            .arg(inbox)
            .arg(&nombre)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

fn dir_pendiente(inbox: &Path) -> PathBuf {
    inbox.join(".consumidores").join("despertar-pendiente")
}

/// Non-blocking flock for the whole retry; `None` when another waker holds it.
fn en_curso(inbox: &Path, buzon: &str) -> Option<File> {
    let dir = dir_pendiente(inbox);
    std::fs::create_dir_all(&dir).ok()?;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{buzon}.en-curso")))
        .ok()?;
    f.try_lock().ok()?;
    Some(f)
}

/// Wraps the harness so a delivery counts only once the session starts:
/// one retry with the same wait, else `no-arranco` on the log.
struct Confirmando<'a> {
    h: OpencodeHarness<CliApi>,
    inbox: &'a Path,
    buzon: &'a str,
    ids: &'a RefCell<Vec<String>>,
    espera: Duration,
    poll: Duration,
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
                ahora(),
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
            ahora(),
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

/// Unread messages of `buzon` that wake (`ruteo::despierta`).
fn no_leidos(inbox: &Path, buzon: &str) -> Vec<Message> {
    Mailbox::new(inbox, buzon)
        .and_then(|b| b.messages())
        .map(|ms| {
            ms.into_iter()
                .filter(|m| m.unread() && relay_avisos::ruteo::despierta(&m.text, &m.sender))
                .collect()
        })
        .unwrap_or_default()
}

/// The static anchor of `buzon` (project + its line), without the pending block.
fn texto_ancla(gestion: &Path, buzon: &str, linea: Option<&str>) -> Option<String> {
    let po = relay_board::ancla::buzon_po(gestion).ok()?;
    relay_board::ancla::texto_turno(&Sistema, gestion, buzon, linea, &po)
        .ok()
        .map(|t| t.trim_end().to_string())
}

/// Native token sampler for PO/PM sessions (TOKENS-MUESTREO-NATIVO).
///
/// Ports `wakeup/token_samples.py` (deleted): one pass over every PO/PM
/// session of the registry reads totals through the harness port
/// ([`relay_harness::detalle`]), diffs with [`tokens::diferencia`] and
/// appends rows to `.sesiones/tokens.jsonl`, same shape as the Python.
/// Rotation over the cache cap goes through the same port in this step.
/// Best-effort: any failure reads as no sample, never as a wake failure.
fn muestrear_tokens(inbox: &Path) {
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
    let po = relay_engine::wakeup_config::po_de(&cfg);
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
    let ruta_estado = gestion.join(".sesiones").join("tokens-muestras.json");
    let mut estado: Map<String, Value> = std::fs::read_to_string(&ruta_estado)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let ts = ahora();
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
        let dir = gestion.join(".sesiones");
        if std::fs::create_dir_all(&dir).is_ok() {
            let tmp = dir.join(format!("tokens-muestras.json.{}.tmp", std::process::id()));
            if std::fs::write(&tmp, serde_json::to_string(&estado).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(&tmp, &ruta_estado);
            }
        }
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
        let Some(nueva) = tienda.renovar_pm(&self.inbox, buzon, sid, repo) else {
            return false;
        };
        if nueva.is_empty() || nueva == sid {
            return false;
        }
        let _ = registrar(
            &self.inbox,
            buzon,
            &format!("pm-rotado {sid} -> {nueva} cache={cache}"),
            ahora(),
            0,
        );
        let hay = Mailbox::new(&self.inbox, buzon)
            .and_then(|b| b.messages())
            .map(|ms| ms.iter().any(|m| m.unread()))
            .unwrap_or(false);
        if hay {
            let _ = despertar(&self.inbox, buzon);
        }
        true
    }
}

/// Records one `aviso.despertado` fact per woken id (fail-open).
fn anotar_despertados(inbox: &Path, buzon: &str, sid: &str, ids: &[&str]) {
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(inbox)) else {
        return;
    };
    let cuando = crate::inbox::bridge_now();
    for id in ids {
        let _ = relay_log::aviso::registrar(
            &base,
            buzon,
            id,
            TIPO_DESPERTADO,
            &json!({"sesion": sid}),
            &format!("{HARNESS}:{sid}"),
            &cuando,
        );
    }
}

/// One wake attempt; returns the decision line.
fn despertar(inbox: &Path, buzon: &str) -> String {
    // PULSO-TOKENS nativo: la muestra va en cada pasada, antes del wake
    // (donde estaba la llamada que #1424 borró de `wakeup/wake.py`).
    muestrear_tokens(inbox);
    let Some((_, sid_reg, creando, linea)) = entrada(inbox, buzon) else {
        return format!("skipped: no hay sesion {HARNESS} para {buzon} (hook+check)");
    };
    let Some(tienda) = Opencode::del_entorno(&Sistema) else {
        return "skipped: sin HOME para la base de opencode".to_string();
    };
    let gestion = inbox
        .parent()
        .map_or_else(|| inbox.to_path_buf(), Path::to_path_buf);
    let topes = relay_engine::avisos_real::config_de(&gestion).topes;
    let mut base = OpencodeHarness::en(tienda.ruta()).con_api(CliApi::del_sistema());
    base = if creando {
        base.con_creando(buzon, &sid_reg)
    } else {
        base.con_registro(buzon, &sid_reg)
    };
    // COMPACTAR-PM-ANTES: one attempt per wake, never blocks the notice.
    let mut forzar_ancla = false;
    if !creando {
        if let Some(ctx) = base.contexto(&sid_reg) {
            if ctx as f64 > topes.pm_compactar_tokens {
                let ok = base.compactar(&sid_reg);
                let que = if ok { "compact" } else { "compact-fallo" };
                let _ = registrar(inbox, buzon, &format!("{que} {sid_reg} {ctx}"), ahora(), 0);
                forzar_ancla = ok;
            }
        }
    }
    let inbox_txt = inbox.to_string_lossy().to_string();
    let ids_vigentes = RefCell::new(Vec::<String>::new());
    let pendiente_ancla: RefCell<Option<(String, BTreeMap<String, String>)>> = RefCell::new(None);
    let mut harness = Confirmando {
        h: base,
        inbox,
        buzon,
        ids: &ids_vigentes,
        espera: Duration::from_secs(ARRANQUE_ESPERA_S),
        poll: Duration::from_secs(ARRANQUE_POLL_S),
    };
    let compacto = if creando {
        None
    } else {
        let previo = anclas_entregadas(inbox)
            .get(buzon)
            .and_then(|p| p.get(&sid_reg))
            .map(|f| f.ts);
        previo.and_then(|ts| harness.compacto_desde(&sid_reg, ts))
    };

    let mut leer = || {
        no_leidos(inbox, buzon)
            .into_iter()
            .map(|m| NoLeido {
                id: m.id,
                texto: m.text,
            })
            .collect::<Vec<_>>()
    };
    let anunciados = |sid: &str| ids_anunciados(&leer_log(inbox), buzon, sid);
    let mut construir = |_: &[String]| {
        let mensajes = no_leidos(inbox, buzon);
        let anun = ids_anunciados(&leer_log(inbox), buzon, &sid_reg);
        let log = leer_log(inbox);
        let cola = String::from_utf8_lossy(cola_log(log.as_bytes())).to_string();
        let (cuerpo, ids) = aviso(&inbox_txt, buzon, &mensajes, &anun, &cola, &topes);
        *ids_vigentes.borrow_mut() = ids.clone();
        *pendiente_ancla.borrow_mut() = None;
        let Some(ancla) = texto_ancla(&gestion, buzon, linea.as_deref()) else {
            return (cuerpo, ids);
        };
        let registro = anclas_entregadas(inbox);
        let h = huella(&ancla);
        if !(forzar_ancla || debe_traer_ancla(&registro, buzon, &sid_reg, &h, compacto)) {
            return (cuerpo, ids);
        }
        let previas = registro
            .get(buzon)
            .and_then(|p| p.get(&sid_reg))
            .map(|f| &f.filas);
        let entregada = match motivo_ancla(&registro, buzon, &sid_reg, &h, compacto) {
            Some(MotivoAncla::Cambiada) if !forzar_ancla => diferencia(&ancla, previas),
            _ => ancla.clone(),
        };
        *pendiente_ancla.borrow_mut() = Some((h, filas_ancla(&ancla)));
        let bloque = crate::ancla::bloque(&Sistema, &gestion, buzon);
        (format!("{entregada}\n\n{bloque}\n\n{cuerpo}"), ids)
    };
    let mut decidir = |que: &str| {
        let _ = registrar(inbox, buzon, que, ahora(), 0);
        if let Some(resto) = que.strip_prefix("woke ") {
            let mut partes = resto.splitn(2, " for ");
            let sid = partes.next().unwrap_or_default();
            let ids: Vec<&str> = partes
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .collect();
            anotar_despertados(inbox, buzon, sid, &ids);
            if let Some((h, filas)) = pendiente_ancla.borrow_mut().take() {
                anotar_ancla(inbox, buzon, sid, &h, ahora() * 1000.0, &filas);
            }
        }
    };
    let sin_sesion = || format!("skipped: no hay sesion {HARNESS} para {buzon} (hook+check)");
    let mut puerta = Puerta {
        construir_aviso: &mut construir,
        registrar_decision: &mut decidir,
        mensaje_sin_sesion: &sin_sesion,
        observar_ronda: None,
        avisar_sin_sesion: None,
        tras_entregar: None,
    };
    bucle(
        inbox,
        buzon,
        &mut harness,
        &mut leer,
        &anunciados,
        &mut puerta,
        topes.ventana_wake_s,
        &ahora,
    )
}

fn uso() -> i32 {
    eprintln!("uso: relay despertar <inbox> <buzon>");
    2
}

/// Runs the wake; retries while busy up to `dp_turno_sin_tokens_s`, then
/// leaves the pending mark the next event resumes.
pub fn run(args: &[String]) -> i32 {
    let [root, buzon] = args else {
        return uso();
    };
    if root.starts_with('-') || buzon.starts_with('-') {
        return uso();
    }
    let inbox = relay_core::inbox::resolve_inbox(Path::new(root));
    let gestion = inbox
        .parent()
        .map_or_else(|| inbox.clone(), Path::to_path_buf);
    if pausa_niega(&inbox, &gestion, buzon) {
        println!("pausa: {buzon} no despierta");
        return 0;
    }
    match entrada(&inbox, buzon) {
        None => {
            println!("skipped: no hay sesion registrada para {buzon} (hook+check)");
            return 0;
        }
        Some((h, ..)) if h != HARNESS => {
            // The claude mailbox wakes through its own plugin hook
            // (buzon-relay): no CLI delivery reaches an app session.
            println!("skipped: {buzon} ({h}) despierta por el hook de su harness");
            return 0;
        }
        Some(_) => {}
    }
    let Some(candado) = en_curso(&inbox, buzon) else {
        println!("skipped: ya hay un despertar en curso para {buzon}");
        return 0;
    };
    let limite = Instant::now()
        + Duration::from_secs_f64(
            relay_engine::avisos_real::config_de(&gestion)
                .topes
                .dp_turno_sin_tokens_s,
        );
    let linea = loop {
        let linea = despertar(&inbox, buzon);
        if !linea.starts_with("busy:") || Instant::now() >= limite {
            break linea;
        }
        std::thread::sleep(Duration::from_secs(POLL_S));
    };
    let marca = dir_pendiente(&inbox).join(buzon);
    if linea.starts_with("busy:") {
        let _ = File::create(&marca);
    } else {
        let _ = std::fs::remove_file(&marca);
    }
    drop(candado);
    retomar_pendientes(&inbox, buzon);
    println!("{linea}");
    0
}

fn leer_log(inbox: &Path) -> String {
    std::fs::read(ruta_log(inbox))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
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

    #[test]
    fn a_paused_inbox_wakes_only_its_owner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        assert!(!pausa_niega(&inbox, dir.path(), "PM-a"));
        std::fs::write(inbox.join(".pausa"), r#"{"owner":"PM-a"}"#).expect("pause");
        assert!(!pausa_niega(&inbox, dir.path(), "PM-a"));
        assert!(pausa_niega(&inbox, dir.path(), "PM-b"));
    }

    #[test]
    fn a_second_waker_of_the_same_mailbox_is_turned_away() {
        let dir = tempfile::tempdir().expect("tempdir");
        let primero = en_curso(dir.path(), "PM-a");
        assert!(primero.is_some());
        assert!(en_curso(dir.path(), "PM-a").is_none());
        assert!(en_curso(dir.path(), "PM-b").is_some());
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
        let db = rusqlite::Connection::open(&db_path).expect("db");
        db.execute_batch(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT, time_archived INTEGER, \
             tokens_input INTEGER, tokens_cache_read INTEGER, tokens_output INTEGER, \
             tokens_reasoning INTEGER); \
             INSERT INTO session_v2 VALUES ('ses_1', NULL, NULL, 10, 20, 30, 40);",
        )
        .expect("semilla");
        drop(db);
        std::fs::create_dir_all(gestion.join(".sesiones")).expect("sesiones");
        let viejo = ahora() - 3600.0;
        std::fs::write(
            gestion.join(".sesiones").join("tokens-muestras.json"),
            format!(
                "{{\"ses_1\":{{\"ts\":{viejo},\"totales\":{{\"entrada\":1,\"cache\":2,\"salida\":3}}}}}}"
            ),
        )
        .expect("estado");
        let antes = std::env::var_os("OPENCODE_DB");
        std::env::set_var("OPENCODE_DB", &db_path);
        let linea = despertar(&inbox, "PM-a");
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
