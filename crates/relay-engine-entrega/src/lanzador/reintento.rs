//! Retry deadlines for refused launches (LANZADOR-REINTENTO-Y-CUPO).
//!
//! A tick refused for resources (disk, memory) or the machine quota records
//! a deadline instead of relying on luck: next try in 2 minutes, doubling
//! up to 10. It rides the engine's existing deadline mechanism
//! ([`relay_engine_base::plazos`]): the lease `<inbox>/.lanzar/reintento.plazo` is
//! already watched by the daemon (`arriendos_de`), whose fire wakes the
//! launcher for that inbox. No new timer or loop. When a dev of any project
//! ends, the projects refused for machine quota wake at once over the
//! `.cupo-rechazado` marker.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The retry-deadline lease the daemon watches (fires once, like any `*.plazo`).
pub const REINTENTO_PLAZO: &str = "reintento.plazo";
/// The backoff state (`espera_s`) of the next deadline.
const REINTENTO_ESTADO: &str = "reintento.json";
/// A project refused for machine quota waits for a freed slot.
const CUPO_RECHAZADO: &str = ".cupo-rechazado";
/// First retry after a refusal, in seconds.
const ESPERA_INICIAL_S: f64 = 120.0;
/// A refused project waits at most this long between tries.
const ESPERA_TOPE_S: f64 = 600.0;

fn archivo(root: &Path, nombre: &str) -> PathBuf {
    relay_engine_base::lanzador::tick::qdir(root).join(nombre)
}

/// Whether the refusal leaves a project waiting for a freed slot.
fn es_cupo(razon: &str) -> bool {
    razon.starts_with("sin cupo") || razon.starts_with("parte justa")
}

/// Whether the refusal retries by deadline: disk, memory or machine quota.
fn es_reintentable(razon: &str) -> bool {
    es_cupo(razon) || razon.starts_with("free disk") || razon == "low memory"
}

/// Backoff of the recorded deadline, in seconds (first 2 min, doubling to 10).
fn espera(estado: &HashMap<String, f64>) -> f64 {
    estado
        .get("espera_s")
        .copied()
        .filter(|e| *e > 0.0)
        .map_or(ESPERA_INICIAL_S, |e| (e * 2.0).min(ESPERA_TOPE_S))
}

fn leer_estado(root: &Path) -> HashMap<String, f64> {
    std::fs::read_to_string(archivo(root, REINTENTO_ESTADO))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Records the retry deadline of `root` refused with `razon`: the lease
/// fires the launcher again after the backoff, and a quota refusal also
/// marks the project so a finished dev wakes it at once. Other refusals
/// (an unknown harness, a blocked ticket) never reach here.
pub fn registrar(root: &Path, razon: &str, ahora: f64) {
    if !es_reintentable(razon) {
        return;
    }
    let espera_s = espera(&leer_estado(root));
    let plazo = archivo(root, REINTENTO_PLAZO);
    let texto = serde_json::json!({"pid": std::process::id(), "fin": ahora + espera_s}).to_string();
    if std::fs::write(&plazo, texto).is_err() {
        return;
    }
    let estado = serde_json::json!({"espera_s": espera_s}).to_string();
    let _ = std::fs::write(archivo(root, REINTENTO_ESTADO), estado);
    if es_cupo(razon) {
        let _ = std::fs::write(archivo(root, CUPO_RECHAZADO), razon);
    }
}

/// Clears the retry deadline of `root`: the launch went through, so neither
/// the deadline nor the quota mark is waited on anymore.
pub fn limpiar(root: &Path) {
    for nombre in [REINTENTO_PLAZO, REINTENTO_ESTADO, CUPO_RECHAZADO] {
        let _ = std::fs::remove_file(archivo(root, nombre));
    }
}

/// The inbox whose retry deadline fired (`<inbox>/.lanzar/reintento.plazo`).
#[must_use]
pub fn inbox_de_plazo(id: &str) -> Option<PathBuf> {
    let plazo = Path::new(id);
    if plazo.file_name().and_then(|n| n.to_str()) != Some(REINTENTO_PLAZO) {
        return None;
    }
    let lanzar = plazo.parent()?;
    if lanzar.file_name().and_then(|n| n.to_str()) != Some(".lanzar") {
        return None;
    }
    Some(lanzar.parent()?.to_path_buf())
}

/// Wakes the launcher of `root` now: the same consumer event `relay inbox
/// lanzar` fires. In the suite it only bumps the generation (the consumer
/// itself refuses to spawn there); without an installed `relay` binary it
/// fires nothing and the motor's own tick still takes the queue.
pub fn disparar(root: &Path) {
    let relay = relay_engine::lanzador::comprobar::skill().join("bin/relay");
    let env = crate::merge_encolar::entorno_sin_identidad(&relay);
    let mut criador = relay_engine_base::consumidor::CriadorReal {
        env: &env,
        cwd: root,
    };
    disparar_con(root, &relay, relay_core::entorno::epoch_now(), &mut criador);
}

/// [`disparar`] with an injected relay binary, clock and spawner: the fire is
/// asserted without spawning in tests.
pub fn disparar_con<C: relay_core::entorno::Criador>(
    root: &Path,
    relay: &Path,
    ahora: f64,
    criador: &mut C,
) -> bool {
    if !relay.is_file() {
        return false;
    }
    let argv = vec![
        relay.to_string_lossy().into_owned(),
        "lanzar".into(),
        root.to_string_lossy().into_owned(),
    ];
    let qd = relay_engine_base::lanzador::tick::qdir(root);
    let candado = qd.join(relay_engine_lanzador::lanzador::consumo::TICK_LOCK);
    let log = relay_engine_base::consumidor::ruta(root, "lanzar", "log");
    let evento = relay_engine_base::consumidor::Evento {
        nombre: "lanzar",
        raiz: root,
        argv: &argv,
        log: Some(&log),
        candado: Some(&candado),
    };
    let _ = relay_engine_base::consumidor::asegurar(&evento, ahora, criador);
    true
}

/// A retry deadline fired: wakes that inbox's launcher. The tick records a
/// fresh deadline when it refuses again (the backoff doubles) or clears it
/// when the launch goes through.
pub fn al_vencer(id: &str) {
    if let Some(inbox) = inbox_de_plazo(id) {
        disparar(&inbox);
    }
}

/// Inboxes refused for machine quota: they wait for a freed slot.
#[must_use]
pub fn rechazados(casa: Option<&Path>) -> Vec<PathBuf> {
    relay_engine_base::contexto::proyectos_registrados(casa)
        .into_iter()
        .filter(|(_, g)| Path::new(g).is_dir())
        .map(|(_, g)| PathBuf::from(g).join("inbox"))
        .filter(|inbox| {
            inbox.is_dir()
                && relay_engine_base::lanzador::tick::qdir(inbox)
                    .join(CUPO_RECHAZADO)
                    .is_file()
        })
        .collect()
}

/// Wakes at once the projects refused for machine quota (a dev of any
/// project just ended and may have freed their slot): fires each one's
/// launcher and clears its mark, so a still-full quota marks it again.
/// Returns how many projects woke.
pub fn despertar_rechazados(casa: Option<&Path>) -> usize {
    despertar_con(casa, &disparar)
}

/// [`despertar_rechazados`] with an injected wake: the selection is asserted
/// without spawning in tests.
pub fn despertar_con(casa: Option<&Path>, lanzar: &dyn Fn(&Path)) -> usize {
    let mut despiertos = 0;
    for inbox in rechazados(casa) {
        lanzar(&inbox);
        let _ = std::fs::remove_file(
            relay_engine_base::lanzador::tick::qdir(&inbox).join(CUPO_RECHAZADO),
        );
        despiertos += 1;
    }
    despiertos
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;

    fn raiz(dir: &Path) -> PathBuf {
        let inbox = dir.join("inbox");
        std::fs::create_dir_all(relay_engine_base::lanzador::tick::qdir(&inbox)).expect("qdir");
        inbox
    }

    #[test]
    fn solo_disco_memoria_y_cupo_dejan_plazo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = raiz(dir.path());
        registrar(&inbox, "sin prompt", 1_000.0);
        assert!(!archivo(&inbox, REINTENTO_PLAZO).exists());
        registrar(&inbox, "free disk 1 GB < 20 GB", 1_000.0);
        assert!(archivo(&inbox, REINTENTO_PLAZO).exists());
        assert!(!archivo(&inbox, CUPO_RECHAZADO).exists());
    }

    #[test]
    fn el_plazo_dobla_hasta_diez_minutos() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = raiz(dir.path());
        let mut ahora = 1_000.0;
        let mut esperas = Vec::new();
        for _ in 0..5 {
            registrar(&inbox, "sin cupo de máquina (12/12)", ahora);
            let estado = leer_estado(&inbox);
            esperas.push(estado["espera_s"] as u64);
            ahora += estado["espera_s"];
        }
        assert_eq!(esperas, vec![120, 240, 480, 600, 600]);
        assert!(archivo(&inbox, CUPO_RECHAZADO).exists());
        limpiar(&inbox);
        assert!(!archivo(&inbox, REINTENTO_PLAZO).exists());
        assert!(!archivo(&inbox, REINTENTO_ESTADO).exists());
        assert!(!archivo(&inbox, CUPO_RECHAZADO).exists());
    }

    #[test]
    fn el_plazo_fired_llega_a_su_buzon() {
        assert_eq!(
            inbox_de_plazo("/g/inbox/.lanzar/reintento.plazo"),
            Some(PathBuf::from("/g/inbox"))
        );
        assert_eq!(inbox_de_plazo("/g/inbox/.lanzar/lanzar.plazo"), None);
        assert_eq!(inbox_de_plazo("/g/otro.plazo"), None);
    }
}
