//! Automatic launch (LANZAR-AUTO F2, RUST-91A-LANZADOR): ports
//! `launch.lanzar_auto`. Enqueues what `lanzables()` marks launchable
//! (`motivo` None), up to `lanzar_auto_por_tick` per pass, with the ticket's
//! own prompt, its `## Prompt dev` or the canonical one.

use relay_avisos::envio::{enviar, Envio};
use relay_engine::lanzador::encolar::{encolar, estado_de, Pedido, Puerto};
use relay_engine::lanzador::reserva::escribir;
use relay_engine_base::cupo::Tipo;
use relay_engine_base::lanzador::tick::qdir;
use relay_engine_lanzador::lanzador::cuota::pausa;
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

/// The pieces the canonical prompt renders; text only, no filesystem.
struct Encargo<'a> {
    ticket: &'a str,
    ruta_ticket: &'a str,
    reporte: &'a str,
    entrega: &'a str,
}

/// The canonical prompt text, pure so its lock is testable: it never names
/// the full skill. The dev extract is appended at launch (`real.rs`).
fn texto_encargo(e: &Encargo<'_>) -> String {
    format!(
        "TO: dev-{ticket}\n\n\
         Sesión nueva, un solo encargo, one-shot. No tienes memoria de trabajo anterior: \
         todo lo que necesitas está en los archivos que cita este prompt.\n\n\
         1. Lee el ticket: {ruta_ticket}. Es la única fuente de la tarea.\n\
         2. Entrega (D-26b): corre los tests de lo que tocaste; haz commit de tus archivos; nombra cada ruta tocada fuera del ticket en `## Decisiones fuera del ticket` con una línea de porqué; \
         escribe {reporte} citando el SHA (`git rev-parse HEAD`); regístralo con \
         `{entrega}`. \
         Sin el SHA la entrega no vale. Un test nuevo debe fallar en main con una aserción sobre el resultado esperado, no con una excepción ni con un error de import. Si el bug es justo una excepción, el test la captura y verifica el resultado que debería haber.\n\
         3. Prohibido: push, PR, merge o preview; publicar; cambiar modelo o configuración; \
         editar `STATUS.md`: el tablero se deriva de tu entrega; leer sets ocultos. \
         Lo que necesite sesión va en `## Qué mirar con sesión` del reporte.\n\
         4. Si algo del gate parece necesitar cambio: STOP y reporta. Entrega y termina.\n",
        ticket = e.ticket,
        ruta_ticket = e.ruta_ticket,
        reporte = e.reporte,
        entrega = e.entrega,
    )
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
    let skill = relay_engine::lanzador::comprobar::skill();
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
    let relay = abs(skill.join("bin/relay"));
    let helper = format!("{relay} dev_worktree");
    let dir_pedido = match (pedido, project) {
        (Some(id), Some(p)) => relay_engine_base::lanzamiento::ubicacion(p, id)
            .0
            .to_string_lossy()
            .to_string(),
        _ => String::new(),
    };
    let entrega = relay_engine_base::lanzador::prompt::linea_entregar(
        &helper,
        &abs(root.to_path_buf()),
        pedido.unwrap_or(""),
        &dir_pedido,
    );
    let texto = texto_encargo(&Encargo {
        ticket,
        ruta_ticket: &ruta_ticket,
        reporte: &reporte,
        entrega: &entrega,
    });
    let dir = qdir(root).join("prompts-auto");
    std::fs::create_dir_all(&dir)?;
    let ruta = dir.join(format!("{ticket}-auto.md"));
    std::fs::write(&ruta, texto)?;
    Ok(ruta)
}

fn mandar(root: &Path, relay: Option<&Path>, e: &Envio) {
    let entorno = relay_engine::avisos_real::EntornoReal {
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
    let Ok(_candado) = relay_request::candado::candado_lanzar(root) else {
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
    let _ = relay_core::fs::write_atomic(&ruta, serde_json::to_string(&marcas).unwrap_or_default());
}

/// The `lanzables()` rows with liveness resolved here (`_base`).
fn filas(root: &Path, p: &dyn Puerto) -> Vec<Value> {
    let gestion = root.parent().unwrap_or(root);
    let log = relay_log::launches_at(root);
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
    let entrada = relay_engine::proyeccion::armar::Entrada {
        gestion,
        casa: casa.as_deref(),
        ahora_min: relay_engine_base::lanzables::espera::minutos_de_instante(ahora.as_str()),
        ahora_epoch: relay_core::tiempo::parsear_iso(ahora.as_str()),
        memo_dir: &memo,
        estados: Some(estados),
    };
    let diffs = relay_engine::proyeccion::diffs::CacheDiffs::persistente(gestion);
    let proyeccion = relay_engine::proyeccion::armar::leer(&entrada, &diffs);
    relay_engine::lanzables::evaluar(&proyeccion)
        .iter()
        .filter_map(|f| serde_json::to_value(f).ok())
        .collect()
}

/// One pass of the automatic launch; returns the enqueued ids. `vivos` is
/// the live dev count of the inbox: the review lane has its own cap and
/// never holds these enqueues.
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
    let candidatos = filas(root, p);
    for f in &candidatos {
        avisar_cumplidas(root, relay, f);
    }
    if vivos >= relay_engine::lanzador::cupo_maquina::tope(Tipo::Dev) {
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
        let Some(ticket) = c.get("ticket").and_then(Value::as_str) else {
            continue;
        };
        let (prompt, es_canonico) = match primero(&gestion, "prompts", &format!("{ticket}-dev.md"))
        {
            Some(propio) => (propio, false),
            None => match relay_engine::proyeccion::tickets::prompt_dev(&gestion, ticket) {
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
        let (prompt_s, project_s) = (prompt.to_string_lossy(), project.to_string_lossy());
        let q = Pedido {
            root,
            pm: None,
            ticket,
            prompt: &prompt_s,
            sender: Some("lanzador"),
            retry: false,
            cause: None,
            retry_sha: None,
            project: Some(&project_s),
            // The dev's harness is the project's `[roles.dev].harness`,
            // resolved by `encolar`; never the PM's own session harness.
            harness: None,
            modelo: None,
            rework: None,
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
                pm: None,
                ticket: Some(ticket),
                ..Envio::default()
            },
        );
        encolados.push(qid);
    }
    encolados
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// The canonical prompt never sends the dev to the full skill: the
    /// extract (appended at launch) is the only rules text.
    #[test]
    fn el_prompt_canonico_no_nombra_la_skill_completa() {
        let texto = texto_encargo(&Encargo {
            ticket: "T",
            ruta_ticket: "/g/epic-x/tickets/T.md",
            reporte: "/g/epic-x/reports/T.md",
            entrega: "/s/bin/relay dev_worktree entregar /g/inbox --pedido T--PM-a--1 \
                      --commit $(git -C /w rev-parse HEAD)",
        });
        assert_eq!(relay_dist::extracto::nombre_vetado(&texto), None, "{texto}");
        assert!(texto.contains("--pedido T--PM-a--1"), "{texto}");
    }
}
