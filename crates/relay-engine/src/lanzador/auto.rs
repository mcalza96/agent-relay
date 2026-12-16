//! Automatic launch (LANZAR-AUTO F2, RUST-91A-LANZADOR): ports
//! `launch.lanzar_auto`. Enqueues what `lanzables()` marks launchable
//! (`motivo` None), up to `lanzar_auto_por_tick` per pass, with the ticket's
//! own prompt, its `## Prompt dev` or the canonical one.

use super::cuota::{pausa, registros};
use super::encolar::{encolar, estado_de, Pedido, Puerto};
use super::reserva::escribir;
use super::tick::qdir;
use relay_avisos::envio::{enviar, Envio};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const AUTO_OFF: &str = ".lanzar-auto-off";
/// `umbrales.lanzar_auto_por_tick`.
pub const POR_TICK: usize = 1;

/// Why the automatic launch does not run, or `None`.
pub fn apagado(root: &Path) -> Option<String> {
    if root.join(AUTO_OFF).exists() {
        return Some(format!("{AUTO_OFF} presente"));
    }
    pausa(root).map(|d| {
        d.map_or("pausa vigente sin dueño".into(), |o| {
            format!("pausa vigente de {o}")
        })
    })
}

fn primero(gestion: &Path, sub: &str, nombre: &str) -> Option<PathBuf> {
    let mut rutas: Vec<PathBuf> = std::fs::read_dir(gestion)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("epic-"))
        .map(|e| e.path().join(sub).join(nombre))
        .filter(|p| p.is_file())
        .collect();
    rutas.sort();
    rutas.into_iter().next()
}

/// `_esperado_canonico`: `<epic>/reports/<T>.md` of the ticket's epic.
fn esperado(gestion: &Path, ticket: &str) -> Option<String> {
    let t = primero(gestion, "tickets", &format!("{ticket}.md"))?;
    let epic = t
        .parent()?
        .parent()?
        .file_name()?
        .to_string_lossy()
        .to_string();
    Some(format!("{epic}/reports/{ticket}.md"))
}

/// `_harness_de_pm`: the harness of the PM's registered session.
fn harness_de_pm(root: &Path, pm: &str) -> Option<String> {
    let t = std::fs::read_to_string(root.join(".pm-sessions.json")).ok()?;
    let v: Value = serde_json::from_str(&t).ok()?;
    v.get(pm)?
        .get("harness")?
        .as_str()
        .filter(|h| !h.is_empty())
        .map(str::to_string)
}

/// `_prompt_canonico`: the launcher's own prompt in `prompts-auto/`.
/// The delivery line comes from the shared builder
/// (`prompt::linea_entregar`), never written here: with `pedido` it is the
/// exact line for that request (inbox + `--pedido <id>` + worktree SHA);
/// without it (the request does not exist yet — `encolar` mints its id)
/// the builder's provisional variant, rewritten right after enqueueing.
fn canonico(
    root: &Path,
    gestion: &Path,
    ticket: &str,
    pedido: Option<&str>,
    project: Option<&Path>,
) -> std::io::Result<PathBuf> {
    let skill = super::comprobar::skill();
    let abs = |p: PathBuf| {
        std::path::absolute(&p)
            .unwrap_or(p)
            .to_string_lossy()
            .to_string()
    };
    let ruta_ticket = abs(primero(gestion, "tickets", &format!("{ticket}.md"))
        .unwrap_or_else(|| gestion.join(format!("{ticket}.md"))));
    let reporte = abs(gestion
        .join(esperado(gestion, ticket).unwrap_or_else(|| format!("epic-?/reports/{ticket}.md"))));
    let (skill_md, prompts_md, relay) = (
        abs(skill.join("SKILL.md")),
        abs(skill.join("references/prompts.md")),
        abs(skill.join("bin/relay")),
    );
    let helper = format!("{relay} dev_worktree");
    let dir_pedido = match (pedido, project) {
        (Some(id), Some(p)) => crate::lanzamiento::ubicacion(p, id)
            .0
            .to_string_lossy()
            .to_string(),
        _ => String::new(),
    };
    let entrega = super::prompt::linea_entregar(
        &helper,
        &abs(root.to_path_buf()),
        pedido.unwrap_or(""),
        &dir_pedido,
    );
    let texto = format!(
        "TO: dev-{ticket}\n\n\
         Sesión nueva, un solo encargo, one-shot. No tienes memoria de trabajo anterior: \
         todo lo que necesitas está en los archivos que cita este prompt.\n\n\
         1. Lee el ticket: {ruta_ticket}. Es la única fuente de la tarea.\n\
         2. Lee las reglas de la skill en {skill_md} y {prompts_md} antes de empezar (reporte y aviso al PM).\n\
         3. Entrega (D-26b): corre los tests de lo que tocaste; haz commit de tus archivos; nombra cada ruta tocada fuera del ticket en `## Decisiones fuera del ticket` con una línea de porqué; \
         escribe {reporte} citando el SHA (`git rev-parse HEAD`); regístralo con \
         `{entrega}`. \
         Sin el SHA la entrega no vale. Un test nuevo debe fallar en main con una aserción sobre el resultado esperado, no con una excepción ni con un error de import. Si el bug es justo una excepción, el test la captura y verifica el resultado que debería haber.\n\
         4. Prohibido: push, PR, merge o preview; publicar; cambiar modelo o configuración; \
         editar `STATUS.md`: el tablero se deriva de tu entrega; leer sets ocultos. \
         Lo que necesite sesión va en `## Qué mirar con sesión` del reporte.\n\
         5. Después de entregar avisa a tu PM por buzón con el ticket, el reporte y el `gate_pedido`, \
         y termina: no esperes el gate; el veredicto del gate le llega al PM. \
         Si algo del gate parece necesitar cambio: STOP y reporta.\n"
    );
    let dir = qdir(root).join("prompts-auto");
    std::fs::create_dir_all(&dir)?;
    let ruta = dir.join(format!("{ticket}-auto.md"));
    std::fs::write(&ruta, texto)?;
    Ok(ruta)
}

fn mandar(root: &Path, relay: Option<&Path>, e: &Envio) {
    let entorno = crate::avisos_real::EntornoReal {
        root: root.into(),
        relay: relay.map(Path::to_path_buf),
    };
    let _ = enviar(root, e, &entorno);
}

/// `_avisar_cumplidas`: one `[encargo]` per ticket and milestone set.
fn avisar_cumplidas(root: &Path, relay: Option<&Path>, fila: &Value) {
    let cumplidas: Vec<&str> = fila
        .get("cumplidas")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let (Some(avisar), Some(ticket)) = (
        fila.get("avisar").and_then(Value::as_str),
        fila.get("ticket").and_then(Value::as_str),
    ) else {
        return;
    };
    if cumplidas.is_empty() {
        return;
    }
    let Ok(_candado) = relay_request::lineas_descarte::candado_lanzar(root) else {
        return;
    };
    let ruta = qdir(root).join("hitos-avisados.json");
    let mut marcas: BTreeMap<String, bool> = std::fs::read_to_string(&ruta)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let claves: Vec<String> = cumplidas.iter().map(|c| format!("{ticket}:{c}")).collect();
    if claves.iter().all(|c| marcas.contains_key(c)) {
        return;
    }
    let texto = format!(
        "[encargo] {ticket}: hitos cumplidos ({})",
        cumplidas.join(", ")
    );
    let pm = avisar.trim_start_matches("avisar:");
    mandar(
        root,
        relay,
        &Envio {
            clase: "resultado",
            remitente: "lanzador",
            texto: &texto,
            pm: Some(pm),
            ..Envio::default()
        },
    );
    marcas.extend(claves.into_iter().map(|c| (c, true)));
    let tmp = ruta.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_string(&marcas).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &ruta);
    }
}

/// The `lanzables()` rows with liveness resolved here (`_base`).
fn filas(root: &Path, project: &Path, p: &dyn Puerto) -> Vec<Value> {
    let gestion = root.parent().unwrap_or(root);
    let log = registros(root);
    let ids: Vec<String> = log
        .iter()
        .filter_map(|e| e.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let estados = log
        .iter()
        .filter_map(|e| {
            Some((
                e.get("id")?.as_str()?.to_string(),
                estado_de(root, e, &ids, p),
            ))
        })
        .collect();
    let casa = std::env::var("AGENT_RELAY_DIR")
        .ok()
        .filter(|c| !c.is_empty())
        .map(PathBuf::from);
    let memo = std::env::temp_dir().join("agent-relay-demanda-memo");
    let ahora = relay_core::entorno::Reloj::ahora(&relay_core::entorno::Sistema);
    let entrada = crate::proyeccion::Entrada {
        gestion,
        casa: casa.as_deref(),
        ahora_min: crate::lanzables::minutos_de_instante(ahora.as_str()),
        ahora_epoch: relay_core::tiempo::parsear_iso(ahora.as_str()),
        memo_dir: &memo,
        registros_linea: Some(crate::proyeccion::cupo::registros_por_linea(project)),
        estados: Some(estados),
    };
    let diffs = crate::proyeccion::CacheDiffs::persistente(gestion);
    let proyeccion = crate::proyeccion::leer(&entrada, &diffs);
    crate::lanzables::evaluar(&proyeccion)
        .iter()
        .filter_map(|f| serde_json::to_value(f).ok())
        .collect()
}

/// One pass of the automatic launch; returns the enqueued ids.
pub fn lanzar_auto(
    root: &Path,
    project: Option<&Path>,
    relay: Option<&Path>,
    vivos: usize,
    p: &dyn Puerto,
) -> Vec<String> {
    let Some(project) = project.filter(|_| apagado(root).is_none()) else {
        return Vec::new();
    };
    let gestion = root.parent().unwrap_or(root).to_path_buf();
    let candidatos = filas(root, project, p);
    for f in &candidatos {
        avisar_cumplidas(root, relay, f);
    }
    if vivos >= super::cupo_maquina::tope() {
        return Vec::new();
    }
    let mut encolados = Vec::new();
    for c in candidatos
        .iter()
        .filter(|c| c.get("motivo").is_none_or(Value::is_null))
    {
        if encolados.len() >= POR_TICK {
            break;
        }
        let (Some(ticket), Some(pm)) = (
            c.get("ticket").and_then(Value::as_str),
            c.get("pm").and_then(Value::as_str),
        ) else {
            continue;
        };
        let (prompt, es_canonico) = match primero(&gestion, "prompts", &format!("{ticket}-dev.md"))
        {
            Some(propio) => (propio, false),
            None => match crate::proyeccion::tickets::prompt_dev(&gestion, ticket) {
                Some(dev) => {
                    let dir = qdir(root).join("prompts-auto");
                    let ruta = dir.join(format!("{ticket}-dev.md"));
                    if std::fs::create_dir_all(&dir)
                        .and_then(|()| std::fs::write(&ruta, dev))
                        .is_err()
                    {
                        continue;
                    }
                    (ruta, false)
                }
                // Provisional: `encolar` exige el archivo y acuña el id del
                // pedido; tras encolar se reescribe con la línea exacta.
                None => match canonico(root, &gestion, ticket, None, Some(project)) {
                    Ok(r) => (r, true),
                    Err(_) => continue,
                },
            },
        };
        let harness = harness_de_pm(root, pm);
        let (prompt_s, project_s) = (prompt.to_string_lossy(), project.to_string_lossy());
        let q = Pedido {
            root,
            pm,
            ticket,
            prompt: &prompt_s,
            sender: Some("lanzador"),
            retry: false,
            cause: None,
            retry_sha: None,
            project: Some(&project_s),
            linea: None,
            harness: harness.as_deref(),
        };
        let Ok(qid) = encolar(&q, p) else { continue };
        if es_canonico {
            // Con el id ya acuñado, el prompt auto trae la línea exacta de
            // entrega (mismo constructor que `armar`); si la reescritura
            // falla, el lanzamiento igual la agrega al entregar el prompt.
            let _ = canonico(root, &gestion, ticket, Some(&qid), Some(project));
        }
        let ruta = qdir(root).join(format!("{qid}.json"));
        if let Some(mut pedido) = std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            pedido["auto"] = json!(true);
            if pedido.get("expected").is_none_or(Value::is_null) {
                if let Some(e) = esperado(&gestion, ticket) {
                    pedido["expected"] = json!(e);
                }
            }
            let _ = escribir(root, &ruta, &pedido, "lanzar_auto");
        }
        let aviso = format!("[aviso] lanzado solo: {qid}");
        mandar(
            root,
            relay,
            &Envio {
                clase: "resultado",
                remitente: "lanzador",
                texto: &aviso,
                pm: Some(pm),
                ticket: Some(ticket),
                ..Envio::default()
            },
        );
        encolados.push(qid);
    }
    encolados
}
