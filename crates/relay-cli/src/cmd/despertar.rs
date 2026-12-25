//! `relay despertar <inbox> <mailbox>`: the wake, natively.
//!
//! One process per mailbox (a non-blocking flock), one notice per sleeping
//! batch (the nucleus in `relay_engine_servicio::despertar`), delivery through the
//! opencode service, confirmed by the session turning busy. Every woken id
//! leaves an `aviso.despertado` fact in `eventos.db`, so `relay inbox traza`
//! proves the wake from the database, not from the sender's word.
//!
//! Wake support (notice body, confirmed delivery, token sampling) lives in
//! `despertar_tokens`; this module keeps the wake orchestration and only
//! calls into it.
//!
//! A mailbox of another harness (claude) wakes through its own plugin hook;
//! under `inbox/.pausa` only its owner and the PO wake.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use relay_core::entorno::Sistema;
use relay_engine_servicio::despertar::{bucle, NoLeido, Puerta};
use relay_engine_servicio::despertar::{cola_log, ids_anunciados, leer_log, registrar};
use relay_engine_servicio::despertar_ancla::{
    anclas_entregadas, anotar_ancla, anotar_mapa, debe_traer_ancla, diferencia, filas_ancla,
    huella, motivo_ancla, MotivoAncla,
};
use relay_harness::fabrica::{despertar_con, DespertarCtx};
use relay_harness::Harness;
use relay_notify::format::Message;
use relay_notify::mailbox::Mailbox;
use serde_json::{json, Map, Value};

use crate::despertar_tokens::{aviso, Confirmando};

/// Default harness when the registry omits one (opencode PMs).
pub(crate) const HARNESS_OPENCODE: &str = "opencode";
/// Seconds between retries while the session is busy (`despertar_poll_s`).
pub const POLL_S: u64 = 20;
/// Start confirmation: total wait and poll (`arranque_espera_s/_poll_s`).
pub const ARRANQUE_ESPERA_S: u64 = 60;
pub const ARRANQUE_POLL_S: u64 = 2;
/// Fact recorded per woken message.
pub const TIPO_DESPERTADO: &str = "aviso.despertado";
/// Fact recorded per message a wake left pending (busy or grouped).
pub const TIPO_PENDIENTE: &str = "aviso.pendiente";

/// Registry entry of `buzon`: `(harness, id, creating)`.
///
/// A PM lives in `.pm-sessions.json`; a dev does not, so a `dev-<ticket>`
/// mailbox falls back to its live launch session (the manual wake of an idle
/// dev used to answer «no hay sesion registrada»).
fn entrada(inbox: &Path, buzon: &str) -> Option<(String, String, bool)> {
    let en_registro = std::fs::read_to_string(inbox.join(".pm-sessions.json"))
        .ok()
        .and_then(|texto| serde_json::from_str::<Map<String, Value>>(&texto).ok())
        .and_then(|mapa| {
            let e = mapa.get(buzon)?.as_object()?;
            let id = e.get("id")?.as_str().filter(|s| !s.is_empty())?.to_string();
            let harness = e.get("harness").and_then(Value::as_str)?.to_string();
            let creando = e
                .get("creating")
                .is_some_and(|v| !v.is_null() && v != false);
            Some((harness, id, creando))
        });
    en_registro.or_else(|| sesion_de_dev(inbox, buzon).map(|(harness, id)| (harness, id, false)))
}

/// `(harness, session)` of the live session behind a `dev-<ticket>` mailbox:
/// the ticket's latest launch record and receipt. A reviewer's record is not
/// the dev's, and a dead session is not wakeable, so both answer `None`.
fn sesion_de_dev(inbox: &Path, buzon: &str) -> Option<(String, String)> {
    let ticket = buzon.strip_prefix("dev-").filter(|t| !t.is_empty())?;
    let entry = relay_log::launches_at(inbox).into_iter().rev().find(|e| {
        e.get("ticket").and_then(Value::as_str) == Some(ticket)
            && !relay_engine::revisores::es_revision(e)
    })?;
    let id = entry.get("id").and_then(Value::as_str)?.to_string();
    // DETENER-ABORTA-SESION: a proven-stopped dev is not wakeable; the
    // wake waits for a relaunch (a new request), never prompts the old one.
    if relay_log::detenido_at(inbox, &id) {
        return None;
    }
    let recibo = relay_log::receipt_at(inbox, &id).unwrap_or(Value::Null);
    let campo = |k: &str| {
        recibo
            .get(k)
            .and_then(Value::as_str)
            .or_else(|| entry.get(k).and_then(Value::as_str))
    };
    let sesion = campo("session").filter(|s| !s.is_empty())?;
    let harness = campo("harness")
        .filter(|h| !h.is_empty())
        .unwrap_or(HARNESS_OPENCODE);
    // The recorded dev process (`dev: {pid, inicio}`) is part of liveness: an
    // idle session whose process still runs is alive, not dead.
    let datos = json!({
        "id": id, "session": sesion, "harness": harness, "dev": recibo.get("dev"),
    });
    relay_engine::efectos_motor::sesion_viva(inbox, &datos)
        .then(|| (harness.to_string(), sesion.to_string()))
}

/// `inbox/.pausa`: only its owner and the PO wake while it exists.
pub(crate) fn pausa_niega(inbox: &Path, gestion: &Path, buzon: &str) -> bool {
    let Some(pausa) = relay_engine_base::despertar_cuota::pausa(inbox) else {
        return false;
    };
    let po = relay_board::ancla::buzon_po(gestion).unwrap_or_default();
    pausa.dueno() != Some(buzon) && buzon != po
}

/// Lock directory of the wakes. The name is historical (it held the retired
/// pending marks): only the `.en-curso` locks live here now, and keeping the
/// path lets a wake from an older binary exclude a newer one during upgrade.
fn dir_candado(inbox: &Path) -> PathBuf {
    inbox.join(".consumidores").join("despertar-pendiente")
}

/// Non-blocking flock for the whole retry; `None` when another waker holds it.
pub(crate) fn en_curso(inbox: &Path, buzon: &str) -> Option<File> {
    let dir = dir_candado(inbox);
    std::fs::create_dir_all(&dir).ok()?;
    relay_core::fs::try_lock_path(&dir.join(format!("{buzon}.en-curso"))).ok()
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

/// The PM's in-flight request worktree for the post-compaction map
/// (MAPA-COMPACTACION): the first claim naming `buzon` as PM, resolved
/// to its managed worktree with the marker's base. The queue is read
/// through `relay_log::queue_at` — the reader the engine uses for
/// claims — never by walking `.lanzar` here.
/// Fail-open: no claim, no worktree or no marker means no map.
fn pedido_en_curso(inbox: &Path, buzon: &str) -> Option<(PathBuf, PathBuf, String)> {
    for entrada in relay_log::queue_at(inbox) {
        if entrada.suffix != relay_log::CLAIM_SUFFIX {
            continue;
        }
        let datos = &entrada.data;
        if datos.get("pm").and_then(Value::as_str) != Some(buzon) {
            continue;
        }
        let (Some(id), Some(proyecto)) = (
            datos.get("id").and_then(Value::as_str),
            datos.get("project").and_then(Value::as_str),
        ) else {
            continue;
        };
        let (wt, _) = relay_engine_base::lanzamiento::ubicacion(Path::new(proyecto), id);
        let Ok(Some(marcador)) = relay_engine::delivery::marker(&wt) else {
            continue;
        };
        let base = marcador
            .get("base")
            .and_then(Value::as_str)
            .filter(|b| !b.trim().is_empty());
        if let Some(base) = base {
            return Some((wt, PathBuf::from(proyecto), base.to_string()));
        }
    }
    None
}

/// Records one `aviso.despertado` fact per woken id (fail-open).
fn anotar_despertados(inbox: &Path, buzon: &str, sid: &str, ids: &[&str], harness: &str) {
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(inbox)) else {
        return;
    };
    let cuando = crate::salida::ahora_sello();
    for id in ids {
        let _ = relay_log::aviso::registrar(
            &base,
            buzon,
            id,
            TIPO_DESPERTADO,
            &json!({"sesion": sid}),
            &format!("{harness}:{sid}"),
            &cuando,
        );
    }
}

/// Records one `aviso.pendiente` fact per id left pending (fail-open).
///
/// The pending is unread and unannounced mail, so no queue is written: the
/// fact keeps the first moment it waited (its `ts`) and the reason, which is
/// what the motor backstop ages and what the wake metric pairs.
fn anotar_pendientes(inbox: &Path, buzon: &str, sid: &str, ids: &[String], motivo: &str) {
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(inbox)) else {
        return;
    };
    let cuando = crate::salida::ahora_sello();
    for id in ids {
        let _ = relay_log::aviso::registrar(
            &base,
            buzon,
            id,
            TIPO_PENDIENTE,
            &json!({"sesion": sid, "motivo": motivo}),
            &format!("{motivo}:{sid}"),
            &cuando,
        );
    }
}

/// The model `proyecto.toml` declares for `buzon` when it runs on this
/// harness: a role bound to that very mailbox first, so one mailbox can
/// switch model alone; else `po` for the PO mailbox and `dev` for dev
/// mailboxes. No `pm` role fallback: PM roles left `proyecto.toml`.
fn modelo_del_rol(gestion: &Path, buzon: &str, harness: &str) -> Option<String> {
    modelo_del_rol_en(
        gestion,
        relay_core::entorno::agent_relay_dir().as_deref(),
        buzon,
        harness,
    )
}

fn sin_sesion_msg(buzon: &str, harness: &str) -> String {
    format!("skipped: no hay sesion {harness} para {buzon} (hook+check)")
}

/// A format notice line (`[focus] … is ignored` or `[ancla] …`): not
/// focus, so appearing or vanishing must never re-deliver the anchor.
fn es_aviso_formato(linea: &str) -> bool {
    let t = linea.trim();
    t.starts_with("[ancla]") || (t.starts_with("[focus]") && t.contains(" is ignored"))
}

/// `texto` without its transient sections (`[compromiso]`, `[pendientes]`)
/// and without format-notice lines: the focus proper, trailing "Sin
/// caber" footer included. The wake hashes and diffs this part, so
/// churn in the pending block or in a format notice alone never
/// re-delivers the anchor (`ANCLA-UNA-VEZ`).
fn solo_foco(texto: &str) -> String {
    texto
        .split("\n\n")
        .filter_map(|seccion| {
            if seccion.starts_with("[compromiso]") || seccion.starts_with("[pendientes]") {
                return None;
            }
            let lineas: Vec<&str> = seccion
                .lines()
                .filter(|linea| !es_aviso_formato(linea))
                .collect();
            if lineas.iter().all(|linea| linea.trim().is_empty()) {
                None
            } else {
                Some(lineas.join("\n"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(crate) fn repo_principal_gestion(gestion: &Path) -> PathBuf {
    crate::despertar_tokens::repo_principal(gestion)
        .map(PathBuf::from)
        .unwrap_or_else(|| gestion.to_path_buf())
}

/// [`modelo_del_rol`] with the projects registry dir (`casa`) explicit.
/// The roles live in the app checkout registered for `gestion`, the config
/// the launcher reads; reading only the gestion's own file would miss a
/// declared role model. Without a registered app the gestion's file
/// still answers.
pub(crate) fn modelo_del_rol_en(
    gestion: &Path,
    casa: Option<&Path>,
    buzon: &str,
    harness: &str,
) -> Option<String> {
    let app = casa
        .and_then(|c| relay_config::rutas::repo_de_registro(gestion, c))
        .map(std::path::PathBuf::from)
        .filter(|r| r.is_dir());
    let cfg =
        relay_engine_servicio::wakeup_config::leer_para(Some(app.as_deref().unwrap_or(gestion)))
            .ok()?;
    let general = if buzon == relay_config::po_de(&cfg) {
        Some("po")
    } else if buzon.starts_with("dev-") {
        Some("dev")
    } else {
        None
    };
    relay_config::roles::roles_de_buzon(buzon, &cfg)
        .iter()
        .map(String::as_str)
        .chain(general)
        .find_map(
            |rol| match relay_engine_servicio::wakeup_config::harness_modelo(rol, &cfg) {
                (Some(h), Some(m)) if h == harness && !m.is_empty() => Some(m),
                _ => None,
            },
        )
}

/// One wake attempt; returns the decision line.
pub(crate) fn despertar(inbox: &Path, buzon: &str) -> String {
    despertar_con_espera(
        inbox,
        buzon,
        Some((
            Duration::from_secs(ARRANQUE_ESPERA_S),
            Duration::from_secs(ARRANQUE_POLL_S),
        )),
    )
}

/// One wake attempt without waiting for the session to start: the
/// inactivity edge already knows the session is idle and a hook must never
/// block its turn.
pub(crate) fn despertar_sin_confirmar(inbox: &Path, buzon: &str) -> String {
    despertar_con_espera(inbox, buzon, None)
}

/// [`despertar`] with the start confirmation optional: `Some((espera,
/// poll))` wraps the driver in [`Confirmando`], `None` delivers once.
fn despertar_con_espera(
    inbox: &Path,
    buzon: &str,
    confirmar: Option<(Duration, Duration)>,
) -> String {
    let Some((harness_name, sid_reg, creando)) = entrada(inbox, buzon) else {
        return sin_sesion_msg(buzon, HARNESS_OPENCODE);
    };
    let harness = if harness_name.is_empty() {
        HARNESS_OPENCODE
    } else {
        harness_name.as_str()
    };
    let gestion = inbox
        .parent()
        .map_or_else(|| inbox.to_path_buf(), Path::to_path_buf);
    let topes = relay_engine::avisos_real::config_de(&gestion).topes;
    let repo = repo_principal_gestion(&gestion);
    let modelo = modelo_del_rol(&gestion, buzon, harness);
    let skill = relay_core::fs::skill_dir();
    let ctx = DespertarCtx {
        inbox: inbox.to_path_buf(),
        buzon: buzon.to_string(),
        sid: sid_reg.clone(),
        creando,
        modelo: modelo.clone(),
        repo: repo.clone(),
    };
    let Some(mut driver) = despertar_con(harness, &skill, ctx) else {
        return format!("skipped: {buzon} ({harness}) despierta por el hook de su harness");
    };
    let mut forzar_ancla = false;
    if !creando {
        if let Some(ctx_tokens) = driver.contexto(&sid_reg) {
            if ctx_tokens as f64 > topes.pm_compactar_tokens {
                let ok = driver.compactar(&sid_reg);
                let que = if ok { "compact" } else { "compact-fallo" };
                let _ = registrar(
                    inbox,
                    buzon,
                    &format!("{que} {sid_reg} {ctx_tokens}"),
                    relay_core::entorno::epoch_now(),
                    0,
                );
                forzar_ancla = ok;
            }
        }
        if let Some(modelo) = modelo.as_deref() {
            let linea = match driver.fijar_modelo(&sid_reg, modelo) {
                Ok(false) => None,
                Ok(true) => Some(format!("modelo {sid_reg} {modelo}")),
                Err(e) => Some(format!("modelo-fallo {sid_reg} {modelo}: {e}")),
            };
            if let Some(linea) = linea {
                let _ = registrar(inbox, buzon, &linea, relay_core::entorno::epoch_now(), 0);
            }
        }
    }
    let inbox_txt = inbox.to_string_lossy().to_string();
    let ids_vigentes = RefCell::new(Vec::<String>::new());
    let pendiente_ancla: RefCell<Option<(String, BTreeMap<String, String>)>> = RefCell::new(None);
    let pendiente_mapa: RefCell<bool> = RefCell::new(false);
    let harness_fact: &str = harness;
    let compacto_probe = |h: &dyn Harness| {
        if creando {
            None
        } else {
            let previo = anclas_entregadas(inbox)
                .get(buzon)
                .and_then(|p| p.get(&sid_reg))
                .map(|f| f.ts);
            previo.and_then(|ts| h.compacto_desde(&sid_reg, ts))
        }
    };
    let compacto = compacto_probe(driver.as_ref());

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
        *pendiente_mapa.borrow_mut() = false;
        // The anchor is the very text `relay ancla` prints, its pending
        // block included (`crate::ancla::ancla_completa`); the delivered-once hash
        // below runs over its focus-only part (`solo_foco`).
        let ancla = crate::ancla::ancla_completa(&Sistema, &gestion, buzon, None)
            .ok()
            .map(|t| t.trim_end().to_string());
        let Some(ancla) = ancla else {
            return (cuerpo, ids);
        };
        let registro = anclas_entregadas(inbox);
        let h = huella(&solo_foco(&ancla));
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
        // MAPA-COMPACTACION: on a compaction motive the anchor carries
        // the code map of the PM's in-flight request, once (the anchor
        // timestamp moves with this delivery, so the next wake probes
        // `compacto_desde` false). Fail-open: no request or no
        // `[mapa] compactacion` adds nothing.
        let compactado = forzar_ancla
            || matches!(
                motivo_ancla(
                    &registro,
                    buzon,
                    &sid_reg,
                    &huella(&solo_foco(&ancla)),
                    compacto
                ),
                Some(MotivoAncla::Compacto)
            );
        let seccion_mapa = if compactado {
            pedido_en_curso(inbox, buzon).and_then(|(wt, py, base)| {
                crate::mapa_compactacion::consultar(
                    inbox,
                    &sid_reg,
                    &wt,
                    &py,
                    &base,
                    Some(true),
                    false,
                )
            })
        } else {
            None
        };
        if seccion_mapa.is_some() {
            *pendiente_mapa.borrow_mut() = true;
        }
        let mapa_txt = seccion_mapa.map_or_else(String::new, |s| format!("\n\n{s}"));
        (format!("{entregada}{mapa_txt}\n\n{cuerpo}"), ids)
    };
    let mut decidir = |que: &str| {
        let _ = registrar(inbox, buzon, que, relay_core::entorno::epoch_now(), 0);
        if let Some(resto) = que.strip_prefix("woke ") {
            let mut partes = resto.splitn(2, " for ");
            let sid = partes.next().unwrap_or_default();
            let ids: Vec<&str> = partes
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .collect();
            anotar_despertados(inbox, buzon, sid, &ids, harness_fact);
            if *pendiente_mapa.borrow_mut() {
                anotar_mapa(inbox, sid, relay_core::entorno::epoch_now() * 1000.0);
            }
            if let Some((h, filas)) = pendiente_ancla.borrow_mut().take() {
                anotar_ancla(
                    inbox,
                    buzon,
                    sid,
                    &h,
                    relay_core::entorno::epoch_now() * 1000.0,
                    &filas,
                );
            }
        }
    };
    let sin_sesion = || sin_sesion_msg(buzon, harness_fact);
    let mut pendiente =
        |ids: &[String], motivo: &str| anotar_pendientes(inbox, buzon, &sid_reg, ids, motivo);
    let mut puerta = Puerta {
        construir_aviso: &mut construir,
        registrar_decision: &mut decidir,
        dejar_pendiente: Some(&mut pendiente),
        mensaje_sin_sesion: &sin_sesion,
    };
    match confirmar {
        Some((espera, poll)) => {
            let mut confirmando = Confirmando {
                h: driver.as_mut(),
                inbox,
                buzon,
                ids: &ids_vigentes,
                espera,
                poll,
                fallo_etiqueta: "session.prompt refused",
            };
            bucle(
                inbox,
                buzon,
                &mut confirmando,
                &mut leer,
                &anunciados,
                &mut puerta,
                topes.ventana_wake_s,
                &relay_core::entorno::epoch_now,
            )
        }
        None => bucle(
            inbox,
            buzon,
            driver.as_mut(),
            &mut leer,
            &anunciados,
            &mut puerta,
            topes.ventana_wake_s,
            &relay_core::entorno::epoch_now,
        ),
    }
}

fn uso() -> i32 {
    eprintln!("uso: relay despertar <inbox> <buzon>");
    2
}

/// Runs the wake; retries while busy up to `dp_turno_sin_tokens_s`, then
/// leaves the pending fact the idle edge (or the motor backstop) resumes.
pub fn run(args: &[String]) -> i32 {
    let [root, buzon] = args else {
        return uso();
    };
    if buzon.starts_with('-') {
        return uso();
    }
    // The positional inbox goes through the single chokepoint: a flag or
    // an id answers the exact usage (exit 2) and nothing below creates a
    // directory under it.
    const USO_INBOX: &str = "uso: relay despertar <inbox> <buzon>";
    let inbox = match relay_core::inbox::require_inbox_arg(Some(root), USO_INBOX) {
        Ok(resuelto) => resuelto,
        Err(texto) => {
            eprintln!("{texto}");
            return 2;
        }
    };
    let gestion = inbox
        .parent()
        .map_or_else(|| inbox.clone(), Path::to_path_buf);
    if pausa_niega(&inbox, &gestion, buzon) {
        println!("pausa: {buzon} no despierta");
        return 0;
    }
    if entrada(&inbox, buzon).is_none() {
        println!("skipped: no hay sesion registrada para {buzon} (hook+check)");
        return 0;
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
    drop(candado);
    println!("{linea}");
    0
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn solo_foco_ignora_los_bloques_transitorios_y_conserva_el_pie() {
        let texto = "avisos\n\n<!-- f -->\nobjetivo\n\n- D-1 (project): instrucción\n\n[compromiso]\nc1\n\n[pendientes]\nfilas: una\n\nSin caber en la salida: D-2 — f";
        let foco = solo_foco(texto);
        assert_eq!(
            foco,
            "avisos\n\n<!-- f -->\nobjetivo\n\n- D-1 (project): instrucción\n\nSin caber en la salida: D-2 — f",
            "sin transitorios, con pie:\n{foco}"
        );
        let otro = texto.replace("filas: una", "filas: ninguna sin cerrar");
        assert_eq!(
            solo_foco(&otro),
            foco,
            "un cambio solo en pendientes no mueve la huella del foco"
        );
        // Format notices are not focus either, wherever they sit.
        let con_formato = format!(
            "{texto}\n\n[focus] /x/lines is ignored: there is no line level.\n[ancla] PROJECT.md: anchor is 61 lines (max 60)"
        );
        assert_eq!(
            solo_foco(&con_formato),
            foco,
            "un aviso de formato no mueve la huella del foco:\n{}",
            solo_foco(&con_formato)
        );
        let otro_formato = con_formato.replace("61 lines", "62 lines");
        assert_eq!(
            solo_foco(&otro_formato),
            foco,
            "que cambie el aviso tampoco la mueve"
        );
    }

    #[test]
    fn un_aviso_de_formato_del_ancla_real_no_mueve_la_huella_del_foco() {
        let dir = tempfile::tempdir().expect("tempdir");
        let raiz = dir.path();
        std::fs::create_dir_all(raiz.join(".agent-relay")).expect("config");
        std::fs::create_dir_all(raiz.join("focus")).expect("foco");
        std::fs::create_dir_all(raiz.join("inbox")).expect("inbox");
        std::fs::write(
            raiz.join(".agent-relay").join("local.toml"),
            format!("gestion = '{}'\n", raiz.display()),
        )
        .expect("local");
        std::fs::write(
            raiz.join("focus").join("PROJECT.md"),
            "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> probar el ancla\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | constraint | project | regla permanente de prueba | 2026-12-01 | — | in force |\n",
        )
        .expect("PROJECT.md");
        // Buzón no vacío a propósito: dentro del binario de tests el
        // hijo `pendientes` no existe como subcomando real y el bloque
        // degrada de forma determinista a `[pendientes] no calculado`
        // en vez de volcar la salida ajena del runner anidado.
        let antes = crate::ancla::ancla_completa(&Sistema, raiz, "PM-prueba", None)
            .expect("ancla real sin lines")
            .trim_end()
            .to_string();
        std::fs::create_dir_all(raiz.join("focus").join("lines")).expect("lines");
        let despues = crate::ancla::ancla_completa(&Sistema, raiz, "PM-prueba", None)
            .expect("ancla real con lines")
            .trim_end()
            .to_string();
        assert!(
            !antes.contains("is ignored"),
            "sin lines no hay aviso:\n{antes}"
        );
        assert!(
            despues.contains("is ignored"),
            "el aviso de formato sale en la salida real:\n{despues}"
        );
        assert_eq!(
            solo_foco(&despues),
            solo_foco(&antes),
            "solo cambió el aviso de formato:\n{despues}\n---\n{antes}"
        );
        assert_eq!(
            huella(&solo_foco(&despues)),
            huella(&solo_foco(&antes)),
            "la huella del foco no se mueve: el despertar no reenvía"
        );
    }

    #[test]
    fn the_role_model_comes_from_the_registered_app_checkout() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (gestion, app, casa) = (
            dir.path().join("gestion"),
            dir.path().join("app"),
            dir.path().join("casa"),
        );
        for d in [&gestion, &app, &casa] {
            std::fs::create_dir_all(d.join(".agent-relay")).expect("dir");
        }
        std::fs::write(
            gestion.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"claude\"\n",
        )
        .expect("gestion");
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            "[roles.sup-x]\nbuzon = \"SUP-x\"\nharness = \"opencode\"\nmodelo = \"p/propio\"\n",
        )
        .expect("app");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = {}\ngestion = {}\n",
                relay_core::testkit::repo::quoted_path(&app),
                relay_core::testkit::repo::quoted_path(&gestion)
            ),
        )
        .expect("registro");
        let modelo = |buzon| modelo_del_rol_en(&gestion, Some(&casa), buzon, "opencode");
        assert_eq!(modelo("SUP-x").as_deref(), Some("p/propio"));
        // Candado RETIRO-PMS-CODIGO: an undeclared mailbox gets no model
        // from a `pm` role fallback (PM roles left `proyecto.toml`).
        assert_eq!(modelo("PM-y"), None);
        assert_eq!(modelo_del_rol_en(&gestion, None, "PM-y", "opencode"), None);
        assert_eq!(
            modelo_del_rol_en(&gestion, Some(&casa), "SUP-x", "grok"),
            None
        );
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            "[roles.sup-y]\nbuzon = \"PM-y\"\nharness = \"grok\"\nmodelo = \"composer-2.5\"\n",
        )
        .expect("grok sup-y");
        assert_eq!(
            modelo_del_rol_en(&gestion, Some(&casa), "PM-y", "grok").as_deref(),
            Some("composer-2.5")
        );
    }

    #[test]
    fn a_paused_inbox_wakes_only_its_owner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        assert!(!pausa_niega(&inbox, dir.path(), "PM-a"));
        std::fs::write(inbox.join(".pausa"), "dev-a T-1 history rewrite\n").expect("pause");
        assert!(!pausa_niega(&inbox, dir.path(), "dev-a"));
        assert!(pausa_niega(&inbox, dir.path(), "PM-b"));
        std::fs::write(inbox.join(".pausa"), "").expect("empty pause");
        assert!(pausa_niega(&inbox, dir.path(), "dev-a"));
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
    fn unknown_harness_is_skipped_without_delivery() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        std::fs::create_dir_all(inbox.join(".relay")).expect("relay");
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            r#"{"PM-a":{"harness":"claude","id":"ses-claude-1"}}"#,
        )
        .expect("registry");
        std::fs::write(
            inbox.join("PM-a.md"),
            "# Inbox of PM-a\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
             | M-1 | claude | 2026-12-17 10:00 +0000 | [aviso] hola | unread |\n",
        )
        .expect("mailbox");
        let linea = despertar(&inbox, "PM-a");
        assert_eq!(
            linea,
            "skipped: PM-a (claude) despierta por el hook de su harness"
        );
        assert!(
            !inbox.join(".wakes.log").exists(),
            "unknown harness must not record a wake"
        );
    }

    /// CAUSA-DESCARTE-SEPARADA: un dev ocioso con sesión viva no está en el
    /// registro de PMs, pero su buzón sí se resuelve desde el lanzamiento y
    /// el recibo del ticket; un revisor no es el dev.
    #[test]
    fn a_dev_mailbox_resolves_its_launch_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).expect("lanzar");
        let linea = |v: serde_json::Value| v.to_string();
        std::fs::write(
            inbox.join(".lanzar/log"),
            format!(
                "{}\n{}\n",
                linea(serde_json::json!({
                    "id": "T-1--PM-x--1", "ticket": "T-1", "session": "ses-dev",
                    "harness": "claude",
                })),
                linea(serde_json::json!({
                    "id": "REV-T-1--abc--inverso", "ticket": "T-1",
                    "session": "ses-rev", "harness": "claude",
                })),
            ),
        )
        .expect("log");
        assert_eq!(
            sesion_de_dev(&inbox, "dev-T-1"),
            Some(("claude".to_string(), "ses-dev".to_string()))
        );
        assert_eq!(sesion_de_dev(&inbox, "dev-T-2"), None);
        assert_eq!(sesion_de_dev(&inbox, "PM-x"), None);
    }

    /// DEV-SIN-REVIVIR: a dev that already delivered keeps its session in the
    /// harness store (idle, not archived) while its process is gone. The
    /// store keeping the row is not liveness: the mailbox must not wake it.
    #[test]
    fn a_delivered_dev_with_its_session_in_the_store_is_not_wakeable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).expect("lanzar");

        // The opencode store keeps the session: idle and not archived.
        let db = dir.path().join("opencode.db");
        crate::despertar_fixture::sembrar_sesion_ociosa(&db, "ses_dev");
        let previo = std::env::var("OPENCODE_DB").ok();
        std::env::set_var("OPENCODE_DB", &db);

        // The launch names the session; the receipt, its dead process.
        let id = "T-1--PM-x--1";
        std::fs::write(
            inbox.join(".lanzar/log"),
            json!({
                "id": id, "ticket": "T-1", "session": "ses_dev", "harness": "opencode",
            })
            .to_string()
                + "\n",
        )
        .expect("log");
        std::fs::write(
            inbox.join(".lanzar").join(format!("{id}.delivery")),
            json!({"dev": {"pid": 2_000_000_000u32, "inicio": 0}}).to_string(),
        )
        .expect("receipt");

        let resolucion = sesion_de_dev(&inbox, "dev-T-1");

        match previo {
            Some(valor) => std::env::set_var("OPENCODE_DB", valor),
            None => std::env::remove_var("OPENCODE_DB"),
        }
        assert_eq!(resolucion, None);
    }

    #[test]
    fn flag_or_id_as_inbox_answers_usage_and_creates_nothing() {
        let flag = vec!["--help".to_string(), "PM-a".to_string()];
        assert_eq!(run(&flag), 2);
        let id = vec!["G-1".to_string(), "PM-a".to_string()];
        assert_eq!(run(&id), 2);
        assert!(
            !Path::new("--help").exists() && !Path::new("G-1").exists(),
            "a flag or an id as <inbox> must not create directories"
        );
    }
}
