//! `relay despertar <inbox> <mailbox>`: the wake, natively.
//!
//! One process per mailbox (a non-blocking flock), one notice per sleeping
//! batch (the nucleus in `relay_engine::despertar`), delivery through the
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
use relay_engine::despertar::{bucle, NoLeido, Puerta};
use relay_engine::despertar::{cola_log, ids_anunciados, leer_log, registrar};
use relay_engine::despertar_ancla::{
    anclas_entregadas, anotar_ancla, anotar_mapa, debe_traer_ancla, diferencia, filas_ancla,
    huella, motivo_ancla, MotivoAncla,
};
use relay_harness::fabrica::DespertarCtx;
use relay_harness::harness_opencode::{CliApi, OpencodeHarness};
use relay_harness::sesion::Opencode;
use relay_harness::Harness;
use relay_notify::format::Message;
use relay_notify::mailbox::Mailbox;
use serde_json::{json, Map, Value};

use crate::despertar_tokens::{aviso, muestrear_tokens, Confirmando};

/// Default harness when the registry omits one (opencode PMs).
pub(crate) const HARNESS_OPENCODE: &str = "opencode";
/// Harnesses this CLI delivers to (others wake through their plugin hook).
const HARNESS_CLI: &[&str] = &["opencode", "grok"];
/// Seconds between retries while the session is busy (`despertar_poll_s`).
pub const POLL_S: u64 = 20;
/// Start confirmation: total wait and poll (`arranque_espera_s/_poll_s`).
pub const ARRANQUE_ESPERA_S: u64 = 60;
pub const ARRANQUE_POLL_S: u64 = 2;
/// Fact recorded per woken message.
pub const TIPO_DESPERTADO: &str = "aviso.despertado";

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
/// now gets its own `relay despertar` (event-driven).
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
        let (wt, _) = relay_engine::lanzamiento::ubicacion(Path::new(proyecto), id);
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

/// The model `proyecto.toml` declares for `buzon` when it runs on this
/// harness: a role bound to that very mailbox (`buzon = "PM-x"`) first, so
/// one PM can switch model alone; else `po` for the PO mailbox and `pm`
/// for the rest.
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

fn repo_principal_gestion(gestion: &Path) -> PathBuf {
    crate::despertar_tokens::repo_principal(gestion)
        .map(PathBuf::from)
        .unwrap_or_else(|| gestion.to_path_buf())
}

/// [`modelo_del_rol`] with the projects registry dir (`casa`) explicit.
/// The roles live in the app checkout registered for `gestion`, the config
/// the launcher reads; the gestion's own file declares no PM role, so
/// reading only it never applied a role model and a PM stayed on a model
/// the service had retired (PM-ejecutable, 2026-12-16). Without a
/// registered app the gestion's file still answers.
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
        relay_engine::wakeup_config::leer_para(Some(app.as_deref().unwrap_or(gestion))).ok()?;
    let general = if buzon == relay_config::po_de(&cfg) {
        "po"
    } else {
        "pm"
    };
    relay_config::roles::roles_de_buzon(buzon, &cfg)
        .iter()
        .map(String::as_str)
        .chain([general])
        .find_map(
            |rol| match relay_engine::wakeup_config::harness_modelo(rol, &cfg) {
                (Some(h), Some(m)) if h == harness && !m.is_empty() => Some(m),
                _ => None,
            },
        )
}

/// One wake attempt; returns the decision line.
pub(crate) fn despertar(inbox: &Path, buzon: &str) -> String {
    // Token sampling runs on every pass, before the wake.
    muestrear_tokens(inbox);
    let Some((harness_name, sid_reg, creando, linea)) = entrada(inbox, buzon) else {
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
    let mut forzar_ancla = false;
    let fallo_etiqueta;
    let mut opencode: Option<OpencodeHarness<CliApi>> = None;
    let mut grok: Option<relay_harness::despertar_grok::GrokDespertarHarness> = None;
    match harness {
        "grok" => {
            grok = Some(relay_harness::despertar_grok::GrokDespertarHarness::nuevo(
                relay_harness::fabrica::binario_de("grok"),
                skill.join("adapters/grok/hook.js"),
                inbox,
                buzon,
                &sid_reg,
                modelo,
                &repo,
            ));
            let _ = ctx;
            fallo_etiqueta = "grok spawn failed";
        }
        "" | "opencode" => {
            let Some(tienda) = Opencode::del_entorno(&Sistema) else {
                return "skipped: sin HOME para la base de opencode".to_string();
            };
            let mut base = OpencodeHarness::en(tienda.ruta()).con_api(CliApi::del_sistema());
            base = if creando {
                base.con_creando(buzon, &sid_reg)
            } else {
                base.con_registro(buzon, &sid_reg)
            };
            if !creando {
                if let Some(ctx) = base.contexto(&sid_reg) {
                    if ctx as f64 > topes.pm_compactar_tokens {
                        let ok = base.compactar(&sid_reg);
                        let que = if ok { "compact" } else { "compact-fallo" };
                        let _ = registrar(
                            inbox,
                            buzon,
                            &format!("{que} {sid_reg} {ctx}"),
                            relay_core::entorno::epoch_now(),
                            0,
                        );
                        forzar_ancla = ok;
                    }
                }
            }
            if !creando {
                if let Some(modelo) = modelo.as_deref() {
                    let linea = match base.fijar_modelo(&sid_reg, modelo) {
                        Ok(false) => None,
                        Ok(true) => Some(format!("modelo {sid_reg} {modelo}")),
                        Err(e) => Some(format!("modelo-fallo {sid_reg} {modelo}: {e}")),
                    };
                    if let Some(linea) = linea {
                        let _ =
                            registrar(inbox, buzon, &linea, relay_core::entorno::epoch_now(), 0);
                    }
                }
            }
            opencode = Some(base);
            fallo_etiqueta = "session.prompt refused";
        }
        otro => {
            return format!("skipped: {buzon} ({otro}) despierta por el hook de su harness");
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
    let compacto = if let Some(ref base) = opencode {
        compacto_probe(base)
    } else {
        compacto_probe(grok.as_ref().expect("grok or opencode"))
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
        *pendiente_mapa.borrow_mut() = false;
        // The static anchor (project + line), without the pending block.
        let ancla = relay_board::ancla::buzon_po(&gestion).ok().and_then(|po| {
            relay_board::ancla::texto_turno(&Sistema, &gestion, buzon, linea.as_deref(), &po)
                .ok()
                .map(|t| t.trim_end().to_string())
        });
        let Some(ancla) = ancla else {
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
        // MAPA-COMPACTACION: on a compaction motive the anchor carries
        // the code map of the PM's in-flight request, once (the anchor
        // timestamp moves with this delivery, so the next wake probes
        // `compacto_desde` false). Fail-open: no request or no
        // `[mapa] compactacion` adds nothing.
        let compactado = forzar_ancla
            || matches!(
                motivo_ancla(&registro, buzon, &sid_reg, &huella(&ancla), compacto),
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
        (
            format!("{entregada}\n\n{bloque}{mapa_txt}\n\n{cuerpo}"),
            ids,
        )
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
    let mut puerta = Puerta {
        construir_aviso: &mut construir,
        registrar_decision: &mut decidir,
        mensaje_sin_sesion: &sin_sesion,
        observar_ronda: None,
        avisar_sin_sesion: None,
        tras_entregar: None,
    };
    if let Some(ref mut base) = opencode {
        let mut confirmando = Confirmando {
            h: base,
            inbox,
            buzon,
            ids: &ids_vigentes,
            espera: Duration::from_secs(ARRANQUE_ESPERA_S),
            poll: Duration::from_secs(ARRANQUE_POLL_S),
            fallo_etiqueta,
        };
        return bucle(
            inbox,
            buzon,
            &mut confirmando,
            &mut leer,
            &anunciados,
            &mut puerta,
            topes.ventana_wake_s,
            &relay_core::entorno::epoch_now,
        );
    }
    let g = grok.as_mut().expect("grok or opencode");
    let mut confirmando = Confirmando {
        h: g,
        inbox,
        buzon,
        ids: &ids_vigentes,
        espera: Duration::from_secs(ARRANQUE_ESPERA_S),
        poll: Duration::from_secs(ARRANQUE_POLL_S),
        fallo_etiqueta,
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
    match entrada(&inbox, buzon) {
        None => {
            println!("skipped: no hay sesion registrada para {buzon} (hook+check)");
            return 0;
        }
        Some((h, ..)) if !HARNESS_CLI.contains(&h.as_str()) => {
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

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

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
            format!(
                "[roles.pm]\nharness = \"opencode\"\nmodelo = \"p/general\"\n\
                 [roles.pm-x]\nbuzon = \"PM-x\"\nharness = \"opencode\"\nmodelo = \"p/propio\"\n"
            ),
        )
        .expect("app");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
                app.display(),
                gestion.display()
            ),
        )
        .expect("registro");
        let modelo = |buzon| modelo_del_rol_en(&gestion, Some(&casa), buzon, "opencode");
        assert_eq!(modelo("PM-x").as_deref(), Some("p/propio"));
        assert_eq!(modelo("PM-y").as_deref(), Some("p/general"));
        assert_eq!(modelo_del_rol_en(&gestion, None, "PM-y", "opencode"), None);
        assert_eq!(
            modelo_del_rol_en(&gestion, Some(&casa), "PM-y", "grok"),
            None
        );
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            "[roles.pm]\nharness = \"grok\"\nmodelo = \"composer-2.5\"\n",
        )
        .expect("grok pm");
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
