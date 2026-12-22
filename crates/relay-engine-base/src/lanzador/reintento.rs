//! Retry deadlines for refused launches (LANZADOR-REINTENTO-Y-CUPO).
//!
//! A tick refused for resources (disk, memory) or the machine quota records
//! a deadline instead of relying on luck: next try in 2 minutes, doubling
//! up to 10. It rides the engine's existing deadline mechanism
//! ([`crate::plazos`]): the lease `<inbox>/.lanzar/reintento.plazo` is
//! already watched by the daemon (`arriendos_de`), whose fire wakes the
//! launcher for that inbox. No new timer or loop. When a dev of any project
//! ends, the projects refused for machine quota wake at once over the
//! `.cupo-rechazado` marker.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The retry-deadline lease the daemon watches (fires once, like any `*.plazo`).
pub const REINTENTO_PLAZO: &str = "reintento.plazo";
/// The backoff state (`espera_s`) of the next deadline.
const REINTENTO_ESTADO: &str = relay_log::proyectar_recibo::RETRY_STATE;
/// A project refused for machine quota waits for a freed slot.
const CUPO_RECHAZADO: &str = ".cupo-rechazado";
/// The harness service did not answer (`Caido.causa = servicio_caido`): the
/// launch waits for it instead of burning the attempt.
pub const SERVICIO_CAIDO: &str = "servicio caído";
/// The one notice of the current service-down episode already went out.
const SERVICIO_AVISADO: &str = ".servicio-caido-avisado";
/// A git fetch failed before the CLI (network down): preparation waits for
/// the deadline instead of blocking the request for a human.
pub const FETCH_FALLIDO: &str = "fetch failed";
/// The fetch-down episode is open (its deadline paces the next try).
const FETCH_AVISADO: &str = ".fetch-caido-avisado";
/// First retry after a refusal, in seconds.
const ESPERA_INICIAL_S: f64 = 120.0;
/// A refused project waits at most this long between tries.
const ESPERA_TOPE_S: f64 = 600.0;
/// Automatic retries a dead dev gets before the motor escalates (the third
/// death with the same cause is a person's judgment, not a rule): counted
/// from the event store per ticket and cause (the dead-dev sweep's `muertes_previas`).
pub const TOPE_REINTENTOS_AUTO: u32 = 2;

fn archivo(root: &Path, nombre: &str) -> PathBuf {
    crate::lanzador::tick::qdir(root).join(nombre)
}

/// Whether the refusal leaves a project waiting for a freed slot.
fn es_cupo(razon: &str) -> bool {
    razon.starts_with("sin cupo")
}

/// Whether the refusal retries by deadline: disk, memory, machine quota,
/// the harness service not answering, or a git fetch that did not land.
fn es_reintentable(razon: &str) -> bool {
    es_cupo(razon)
        || razon.starts_with("free disk")
        || razon == "low memory"
        || razon == SERVICIO_CAIDO
        || razon == FETCH_FALLIDO
}

/// Whether a preparation error is a git fetch that failed for the network
/// (a transient fact, never a request defect): git names it in several
/// dialects, so the markers are its own words, case-insensitive.
#[must_use]
pub fn es_fallo_fetch(error: &str) -> bool {
    let texto = error.to_lowercase();
    [
        "fetch",
        "unable to access",
        "could not resolve",
        "name or service not known",
        "connection timed out",
        "network is unreachable",
        "connection refused",
        "connection reset",
        "early eof",
        "rpc failed",
    ]
    .iter()
    .any(|m| texto.contains(m))
}

/// Counts one failed fetch of this request against the automatic-retry
/// tope ([`TOPE_REINTENTOS_AUTO`], the same bound the dead-dev
/// sweep uses) and reports whether this failure still gets an automatic
/// retry. The count rides the entry itself (`fetch_intentos`), never the
/// CLI attempt counter (`intentos`): a fetch the network did not answer is
/// not the dev's fault and must not burn CLI attempts, but it is not
/// free either — past the tope the caller stops requeuing and the request
/// takes the blocked path with its notice. Two failures requeue behind
/// the growing deadline; the third is exhausted.
pub fn registrar_fallo_fetch(entry: &mut serde_json::Value) -> bool {
    let previos = entry
        .get("fetch_intentos")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if previos >= u64::from(TOPE_REINTENTOS_AUTO) {
        return false;
    }
    if let Some(m) = entry.as_object_mut() {
        m.insert("fetch_intentos".into(), serde_json::json!(previos + 1));
    }
    true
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
    if razon == FETCH_FALLIDO {
        let _ = std::fs::write(archivo(root, FETCH_AVISADO), razon);
    }
}

/// Whether the owner still owes the notice of this service-down episode:
/// `true` the first time, `false` until a launch goes through again.
pub fn avisar_servicio(root: &Path) -> bool {
    let marca = archivo(root, SERVICIO_AVISADO);
    if marca.exists() {
        return false;
    }
    std::fs::write(marca, "").is_ok()
}

/// Ends the service-down episode: the next one notifies again.
pub fn limpiar_servicio(root: &Path) {
    let _ = std::fs::remove_file(archivo(root, SERVICIO_AVISADO));
}

/// Ends the fetch-down episode: a preparation succeeded, so the next
/// fetch failure waits again from the first backoff.
pub fn limpiar_fetch(root: &Path) {
    let _ = std::fs::remove_file(archivo(root, FETCH_AVISADO));
}

/// Whether the service-down wait still runs: the episode is open and its
/// deadline has not passed. The tick skips the queue meanwhile, so a launch
/// never happens before the wait ends.
pub fn servicio_esperando(root: &Path, ahora: f64) -> bool {
    if !archivo(root, SERVICIO_AVISADO).exists() {
        return false;
    }
    std::fs::read_to_string(archivo(root, REINTENTO_PLAZO))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("fin").and_then(serde_json::Value::as_f64))
        .is_some_and(|fin| fin > ahora)
}

/// Whether a fetch-down wait still runs: the episode is open and its
/// deadline has not passed. The tick skips the queue meanwhile, so a launch
/// never happens before the wait ends.
pub fn fetch_esperando(root: &Path, ahora: f64) -> bool {
    if !archivo(root, FETCH_AVISADO).exists() {
        return false;
    }
    std::fs::read_to_string(archivo(root, REINTENTO_PLAZO))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("fin").and_then(serde_json::Value::as_f64))
        .is_some_and(|fin| fin > ahora)
}

/// Clears the retry deadline of `root`: the launch went through, so neither
/// the deadline nor the quota mark is waited on anymore.
pub fn limpiar(root: &Path) {
    for nombre in [
        REINTENTO_PLAZO,
        REINTENTO_ESTADO,
        CUPO_RECHAZADO,
        FETCH_AVISADO,
    ] {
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
    let relay = relay_core::fs::ruta_programa_instalado(&relay_core::fs::skill_dir());
    let env = crate::consumidor::entorno_sin_identidad(&relay);
    let mut criador = crate::consumidor::CriadorReal {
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
    let qd = crate::lanzador::tick::qdir(root);
    let candado = qd.join(crate::lanzador::tick::TICK_LOCK);
    let log = crate::consumidor::ruta(root, "lanzar", "log");
    let evento = crate::consumidor::Evento {
        nombre: "lanzar",
        raiz: root,
        argv: &argv,
        log: Some(&log),
        candado: Some(&candado),
    };
    let _ = crate::consumidor::asegurar(&evento, ahora, criador);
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
    crate::contexto::proyectos_registrados(casa)
        .into_iter()
        .filter(|(_, g)| Path::new(g).is_dir())
        .map(|(_, g)| PathBuf::from(g).join("inbox"))
        .filter(|inbox| {
            inbox.is_dir()
                && crate::lanzador::tick::qdir(inbox)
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
        let _ = std::fs::remove_file(crate::lanzador::tick::qdir(&inbox).join(CUPO_RECHAZADO));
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
        std::fs::create_dir_all(crate::lanzador::tick::qdir(&inbox)).expect("qdir");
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

    /// LANZAMIENTO-SIN-DEV: the service wait gates the queue until its
    /// deadline; the notice stays one per episode until a launch succeeds.
    #[test]
    fn el_servicio_caido_espera_y_avisa_una_vez() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = raiz(dir.path());
        registrar(&inbox, SERVICIO_CAIDO, 1_000.0);
        assert!(avisar_servicio(&inbox), "primer aviso del episodio");
        assert!(!avisar_servicio(&inbox), "el mismo episodio no repite");
        assert!(servicio_esperando(&inbox, 1_100.0));
        assert!(!servicio_esperando(&inbox, 1_121.0), "el plazo venció");
        limpiar_servicio(&inbox);
        assert!(avisar_servicio(&inbox), "un episodio nuevo vuelve a avisar");
    }

    #[test]
    fn un_fetch_caido_espera_y_se_clasifica_por_sus_marcas() {
        assert!(es_fallo_fetch(
            "fatal: unable to access 'https://x/r.git/': Could not resolve host: x"
        ));
        assert!(es_fallo_fetch(
            "fatal: 'origin' does not appear to be a git repository; fetch failed"
        ));
        assert!(!es_fallo_fetch(
            "el directorio existente pertenece a otro pedido"
        ));
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = raiz(dir.path());
        registrar(&inbox, FETCH_FALLIDO, 1_000.0);
        assert!(fetch_esperando(&inbox, 1_100.0), "el plazo del fetch corre");
        assert!(!fetch_esperando(&inbox, 1_121.0), "el plazo venció");
        limpiar_fetch(&inbox);
        assert!(
            !fetch_esperando(&inbox, 1_100.0),
            "sin episodio no hay espera"
        );
    }

    /// RELANZAR-ACOTADO ronda 1: a fetch failure is counted per request
    /// against the automatic-retry tope — two failures still requeue
    /// (the deadline paces them), the third is exhausted and must take
    /// the blocked path instead of requeueing forever.
    #[test]
    fn los_fallos_de_fetch_se_cuentan_hasta_el_tope() {
        let mut entry = serde_json::json!({"id": "P1", "ticket": "T"});
        assert!(
            registrar_fallo_fetch(&mut entry),
            "primer fallo: reintento 1"
        );
        assert_eq!(entry["fetch_intentos"], 1);
        assert!(
            registrar_fallo_fetch(&mut entry),
            "segundo fallo: reintento 2"
        );
        assert_eq!(entry["fetch_intentos"], 2);
        assert!(
            !registrar_fallo_fetch(&mut entry),
            "tercer fallo: tope alcanzado, sin reintento"
        );
        assert_eq!(entry["fetch_intentos"], 2, "el tope no se pasa contando");
        assert!(
            entry.get("intentos").is_none(),
            "el contador de CLI no se quema por un fetch"
        );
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
