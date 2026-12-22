//! One launch line for the whole machine (owner, 2026-12-21: «debería ser por
//! orden de llegada solamente»): a free dev slot goes to the oldest queued
//! request, whatever its project. Each project's launcher still serves its
//! own queue; before taking a slot it lets the older requests of the others
//! go first, as many as there are free slots.

use std::path::{Path, PathBuf};

use super::elegir::{cola_pendiente, default_dev_harness, Candidato};

/// A queued dev request that lacks only a slot.
struct Esperando {
    llegada: f64,
    ticket: String,
    gestion: PathBuf,
}

/// The dev requests of `gestion` that would launch with a free slot. One the
/// launcher would skip or refuse (a paused project, a blocked request, an
/// open dependency, an exhausted harness) never holds the line for others.
fn esperando(gestion: &Path) -> Vec<Esperando> {
    let inbox = gestion.join("inbox");
    if pausado(gestion) {
        return Vec::new();
    }
    let pausa = relay_engine_base::despertar_cuota::pausa(&inbox);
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
        .filter(|c| !crate::revisores::es_revision(&c.datos))
        .filter(|c| c.campo("status") != Some("blocked"))
        .filter(|c| pausa.as_ref().is_none_or(|d| c.campo("pm") == d.as_deref()))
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
    let propia = esperando(yo)
        .iter()
        .map(|e| e.llegada)
        .min_by(f64::total_cmp)?;
    let mut antes: Vec<Esperando> = gestiones
        .iter()
        .filter(|g| g.as_path() != yo)
        .flat_map(|g| esperando(g))
        .filter(|e| e.llegada < propia)
        .collect();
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
