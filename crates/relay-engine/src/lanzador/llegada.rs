//! One launch line for the whole machine (owner, 2026-12-21: «debería ser por
//! orden de llegada solamente»): a free dev slot goes to the oldest queued
//! request, whatever its project. Each project's launcher still serves its
//! own queue; before taking a slot it lets the older requests of the others
//! go first, as many as there are free slots.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::elegir::{cola_pendiente, default_dev_harness, Candidato};

/// A queued dev request that lacks only a slot.
struct Esperando {
    llegada: f64,
    ticket: String,
    /// The pedido's own id (`id`, its ticket when it has none): the key
    /// of its failure account in `tick` (`uno::id_de`).
    pedido: String,
    gestion: PathBuf,
}

/// The dev requests of `gestion` that would launch with a free slot. One the
/// launcher would skip or refuse (a paused project, a blocked request, an
/// open dependency, an exhausted harness) never holds the line for others.
///
/// TURNO-NO-RETENIDO: expiry is not judged here. This list answers
/// «would launch with a free slot» for the asking project itself, and
/// for its own turn nothing changes. Only [`turno`] drops, from the
/// others' `antes`, the individual pedidos whose own failure account
/// (`tick::EpisodioQuieto::fallo_vencido`, judged in the asking pass)
/// crossed the tope — and only those that would have counted there.
///
/// The motor-off filter applies only when listing the *other* projects
/// (`filtrar_motor_apagado` set by [`turno`]): the asker's own list stays
/// as it was before that filter existed, so a project with its motor off
/// asking its own turn still waits behind an older request of another.
fn esperando(gestion: &Path, filtrar_motor_apagado: bool) -> Vec<Esperando> {
    let inbox = gestion.join("inbox");
    if pausado(gestion) || relay_engine_base::despertar_cuota::pausa(&inbox).is_some() {
        return Vec::new();
    }
    // The project of a request is the one it names, else the repo the
    // registry pairs with this gestion. A request with neither keeps
    // counting: no project is known to have its motor off.
    let repo_registro = if filtrar_motor_apagado {
        relay_core::entorno::agent_relay_dir()
            .and_then(|casa| relay_config::repo_de_registro(gestion, &casa).map(PathBuf::from))
    } else {
        None
    };
    let mut motor: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let marcas = relay_engine_base::despertar_cuota::marcas(&inbox);
    let agotado = |c: &Candidato| {
        !marcas.is_empty()
            && marcas.contains(&c.campo("harness").filter(|h| !h.is_empty()).map_or_else(
                || default_dev_harness(Path::new(c.campo("project").unwrap_or(""))),
                str::to_string,
            ))
    };
    cola_pendiente(&inbox)
        .iter()
        .filter(|c| {
            !filtrar_motor_apagado || {
                let proyecto = c
                    .campo("project")
                    .filter(|p| !p.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| repo_registro.clone());
                proyecto.is_none_or(|p| {
                    *motor
                        .entry(p.clone())
                        .or_insert_with(|| relay_config::motor_encendido(&p))
                })
            }
        })
        .filter(|c| !crate::revisores::es_revision(&c.datos))
        .filter(|c| c.campo("status") != Some("blocked"))
        .filter(|c| !agotado(c))
        .filter(|c| {
            let retry = c.datos.get("retry").and_then(serde_json::Value::as_bool);
            crate::launch_check::check_launch(
                gestion,
                c.campo("id").unwrap_or(""),
                c.campo("ticket"),
                retry.unwrap_or(false),
            )
            .is_none()
        })
        .map(|c| Esperando {
            llegada: c.llegada(),
            ticket: c.campo("ticket").unwrap_or("").to_string(),
            pedido: c
                .campo("id")
                .or_else(|| c.campo("ticket"))
                .unwrap_or("")
                .to_string(),
            gestion: gestion.to_path_buf(),
        })
        .collect()
}

/// Why `yo` must let others go first with `libres` free slots, or `None`
/// when one of them is its own: the older requests of the other projects are
/// fewer than the free slots. The reason keeps the quota prefix, so the
/// refusal retries and wakes like a full machine.
#[must_use]
pub fn turno(yo: &Path, gestiones: &[PathBuf], libres: usize) -> Option<String> {
    let propia = esperando(yo, false)
        .iter()
        .map(|e| e.llegada)
        .min_by(f64::total_cmp)?;
    let ahora = relay_core::entorno::epoch_now();
    let mut antes: Vec<Esperando> = Vec::new();
    for g in gestiones.iter().filter(|g| g.as_path() != yo) {
        let inbox = g.join("inbox");
        let ep = relay_engine_base::lanzador::tick::episodio_quieto(&inbox);
        let mut ya_avise = ep.as_ref().is_some_and(|e| e.avisado);
        for e in esperando(g, true) {
            if e.llegada >= propia {
                continue;
            }
            // TURNO-NO-RETENIDO: a pedido that would have counted in
            // `antes` and whose own failure account crossed the tope
            // stops counting here, and only that pedido. The crossing
            // notices its supervisor once per episode; a pedido that
            // never reaches `antes` (not launchable, or younger than
            // the asker's own) triggers no notice.
            if let Some(ep) = &ep {
                if ep.fallo_vencido(&e.pedido, ahora) {
                    if !ya_avise {
                        if let Some(fallo) = ep.fallos.get(&e.pedido) {
                            avisar_cola_quieta_vencida(g, &inbox, ep, fallo);
                        }
                        ya_avise = true;
                    }
                    continue;
                }
            }
            antes.push(e);
        }
    }
    if antes.len() < libres {
        return None;
    }
    antes.sort_by(|a, b| a.llegada.total_cmp(&b.llegada));
    antes.first().map(|e| {
        let nombre = e.gestion.file_name().unwrap_or_default().to_string_lossy();
        format!(
            "sin cupo: antes llegó {} de {}",
            e.ticket,
            nombre.strip_suffix("-gestion").unwrap_or(&nombre)
        )
    })
}

/// One notice to the supervisor of `gestion` when one of its pedidos
/// that would have counted in `antes` crosses its own 5 minutes, with
/// that pedido's recorded failure motivo. The class decides the
/// mailbox: `decision` lands on the supervisor (the role that merges,
/// per `[hechos] supervisor` in `proyecto.toml`), and the
/// `(objeto, head)` key — the episode start — dedups the send itself;
/// the episode mark is flipped only once the send landed, so a failed
/// send retries on the next pass.
fn avisar_cola_quieta_vencida(
    gestion: &Path,
    inbox: &Path,
    ep: &relay_engine_base::lanzador::tick::EpisodioQuieto,
    fallo: &relay_engine_base::lanzador::tick::FalloPedido,
) {
    if ep.avisado {
        return;
    }
    let nombre = gestion.file_name().unwrap_or_default().to_string_lossy();
    let nombre = nombre.strip_suffix("-gestion").unwrap_or(&nombre);
    let texto = format!(
        "[decisión] cola quieta de {nombre} hace más de 5 minutos: {}; el pedido \
         deja de retener el turno hasta que el proyecto lance algo.",
        fallo.texto
    );
    let desde = (ep.desde as i64).to_string();
    let envio = relay_avisos::envio::Envio {
        clase: "decision",
        remitente: "lanzador",
        texto: &texto,
        objeto: Some("cola-quieta"),
        head: Some(&desde),
        ..relay_avisos::envio::Envio::default()
    };
    let entorno = crate::avisos_real::EntornoReal {
        root: inbox.to_path_buf(),
        relay: None,
    };
    if relay_avisos::envio::enviar(inbox, &envio, &entorno).is_ok() {
        relay_engine_base::lanzador::tick::marcar_cola_quieta_avisada(inbox);
    }
}

/// A paused project (`[[pausado]]` in `proyectos.toml`) launches nothing.
fn pausado(gestion: &Path) -> bool {
    let Some(casa) = relay_core::entorno::agent_relay_dir() else {
        return false;
    };
    let real = |p: &Path| relay_core::fs::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    relay_config::leer_registro(&casa.join("proyectos.toml")).is_ok_and(|r| {
        r.pausado
            .iter()
            .any(|p| real(Path::new(&p.gestion)) == real(gestion))
    })
}
