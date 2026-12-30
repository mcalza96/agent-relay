//! ALARMA-SALE-POR-CANAL: supervisor/disk alarms through `relay canal`.
//!
//! Synthetic names throughout (`jefa-x`, `dueno-x`, tickets `ALX-*`):
//! this file reproduces the shape of the measured case without
//! encoding it.
#![allow(clippy::expect_used)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use relay_avisos::alarma::enviar_pendientes;
use relay_avisos::compromiso::{Supervisor, VidaSupervisor, PLAZO_SECS};
use relay_avisos::drenar::{pasar, Ejecutor};
use relay_core::epoch_of;
use relay_notify::mailbox::Mailbox;

const ABIERTA: &str = "2026-12-08 15:04 +0000";

/// Executor double: `po` and `tecnica` share `jefa-x`, the owner is
/// `dueno-x`. The channel is on unless the test says otherwise; the
/// detached drain is recorded and only runs when the test arms it.
#[derive(Default)]
struct DobleCanal {
    canal: bool,
    libre: f64,
    vida: Option<VidaSupervisor>,
    lanzamientos: RefCell<Vec<PathBuf>>,
    drenaje: RefCell<Option<(PathBuf, i64)>>,
}

impl DobleCanal {
    fn con_canal() -> Self {
        Self {
            canal: true,
            libre: f64::INFINITY,
            ..Default::default()
        }
    }
}

impl Ejecutor for DobleCanal {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "jefa-x".to_string())
    }
    fn dueno(&self) -> Option<String> {
        Some("dueno-x".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &Path) -> f64 {
        if self.libre == 0.0 {
            f64::INFINITY
        } else {
            self.libre
        }
    }
    fn candidatos_disco(&self) -> Vec<PathBuf> {
        relay_avisos::disco::top_candidates_en(
            relay_core::entorno::casa().as_deref(),
            &[std::env::temp_dir()],
            &self.top_extras(),
        )
    }
    fn despertar(&self, _: &str) {}
    fn supervisor(&self) -> Supervisor {
        Supervisor {
            dueno_secs: PLAZO_SECS,
            vida: self.vida.unwrap_or(VidaSupervisor::NoVerificable),
        }
    }
    fn canal_activa_para(&self, _: &Path) -> bool {
        self.canal
    }
    fn lanzar_canal(&self, raiz: &Path) {
        self.lanzamientos.borrow_mut().push(raiz.to_path_buf());
        if let Some((maquina, ahora)) = self.drenaje.borrow().clone() {
            enviar_pendientes(raiz, &maquina, ahora).expect("drain");
        }
    }
}

fn textos(inbox: &Path, buzon: &str) -> Vec<String> {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
}

fn alarmas(inbox: &Path) -> Vec<(String, serde_json::Value)> {
    relay_log::estado::con_prefijo(inbox, "alarma:")
        .into_iter()
        .map(|(clave, datos)| {
            (
                clave,
                serde_json::from_str::<serde_json::Value>(&datos).expect("payload"),
            )
        })
        .collect()
}

fn abrir(base: &rusqlite::Connection, para: &str, id: &str, objeto: Option<&str>) {
    relay_log::compromiso::abrir(
        base,
        para,
        id,
        "remitente-x",
        ABIERTA,
        objeto,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
}

fn sh() -> String {
    relay_core::proceso::shell()
        .expect("shell")
        .to_string_lossy()
        .into_owned()
}

/// Machine dir with a canal recorder: every send is appended to
/// `recibido`. `script` is the recorder body with `{}` placeholders
/// for the received file, or the fixed `ATODO` script below.
fn maquina_con_recorder(dir: &Path, script: &str) -> PathBuf {
    let recibido = dir.join("recibido.txt");
    let cuerpo = script.replace("{}", &recibido.to_string_lossy());
    relay_config::alarma::configurar_en(dir, &[sh(), "-c".to_string(), cuerpo, "sh".to_string()])
        .expect("configure canal");
    recibido
}

#[test]
fn supervisor_sin_senal_una_alarma_pendiente_que_no_se_repite() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let maquina = tmp.path().join("maquina");
    let recibido = maquina_con_recorder(&maquina, "cat >> \"{}\"");
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    assert_eq!(textos(inbox, "dueno-x").len(), 1, "owner notice went out");
    let filas = alarmas(inbox);
    assert_eq!(filas.len(), 1, "one pending alarm: {filas:?}");
    let (clave, p) = &filas[0];
    assert!(clave.starts_with("alarma:supervisor:jefa-x:"), "{clave}");
    assert_eq!(p["estado"], "pendiente");
    let texto = p["texto"].as_str().expect("text");
    assert!(texto.contains("jefa-x"), "{texto}");
    assert!(texto.contains("M-7"), "{texto}");
    assert!(texto.contains("1 obligación"), "{texto}");
    assert!(texto.contains("sin dar señal"), "{texto}");
    assert!(!texto.contains("sin proceso"), "{texto}");
    assert!(!texto.contains('@'), "no addresses: {texto}");
    assert!(
        !texto.contains(&inbox.to_string_lossy().to_string()),
        "no routes: {texto}"
    );
    assert_eq!(
        ejecutor.lanzamientos.borrow().len(),
        1,
        "detached drain released"
    );

    // Another pass escalates nothing new and creates no second alarm.
    pasar(&base, inbox, t0 + 3 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    let filas2 = alarmas(inbox);
    assert_eq!(filas2.len(), 1, "alarm repeated: {filas2:?}");
    assert_eq!(filas2[0].0, *clave);
    assert_eq!(filas2[0].1["texto"], p["texto"]);

    // The drain sends it once and marks it; a later pass adds nothing.
    let resumen = enviar_pendientes(inbox, &maquina, t0 + 3 * PLAZO_SECS).expect("drain");
    assert_eq!(resumen.enviadas.len(), 1);
    assert_eq!(std::fs::read_to_string(&recibido).expect("recibido"), texto);
    let filas3 = alarmas(inbox);
    assert_eq!(filas3[0].1["estado"], "enviada");
    let lanzamientos = ejecutor.lanzamientos.borrow().len();
    pasar(&base, inbox, t0 + 4 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    assert_eq!(alarmas(inbox).len(), 1);
    assert_eq!(
        ejecutor.lanzamientos.borrow().len(),
        lanzamientos,
        "nothing pending, nothing launched"
    );
}

#[test]
fn con_ack_reciente_no_hay_alarma_y_el_aviso_queda_igual() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");
    relay_log::buzon::record_ack(
        &base,
        "jefa-x",
        "M-1",
        "semilla-ack",
        &relay_core::fmt_cuando(t0 + PLAZO_SECS),
        "jefa-x",
    )
    .expect("ack");

    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    let dueno = textos(inbox, "dueno-x");
    assert_eq!(dueno.len(), 1, "mailbox notice unchanged: {dueno:?}");
    assert!(alarmas(inbox).is_empty(), "alarm despite the ack");
    assert!(ejecutor.lanzamientos.borrow().is_empty());
}

/// The system closes notices by itself (a replaced or resolved one) and
/// stamps them read: that is not the supervisor answering.
#[test]
fn a_system_note_is_not_a_signal() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let cuando = relay_core::fmt_cuando(t0 + PLAZO_SECS);
    relay_log::buzon::record_sent(&base, "jefa-x", "M-8", "motor", "[aviso] x", ABIERTA, 0)
        .expect("notice");
    assert!(Mailbox::new(inbox, "jefa-x")
        .and_then(|m| m.anotar_no_leido("M-8", "sistema: reemplazado por M-9", &cuando))
        .expect("system note"));
    relay_log::buzon::record_ack(&base, "jefa-x", "M-6", ABIERTA, &cuando, "motor")
        .expect("motor ack");
    assert_eq!(
        relay_log::buzon::ultima_senal(&base, "jefa-x").expect("signal"),
        None
    );

    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    assert_eq!(alarmas(inbox).len(), 1, "a system ack silenced the alarm");
}

#[test]
fn con_mensaje_enviado_por_el_buzon_no_hay_alarma() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");
    relay_log::buzon::record_sent(
        &base,
        "otro-buzen",
        "M-5",
        "jefa-x",
        "mensaje de prueba",
        &relay_core::fmt_cuando(t0 + PLAZO_SECS + 60),
        0,
    )
    .expect("sent by the mailbox");

    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    assert_eq!(textos(inbox, "dueno-x").len(), 1);
    assert!(alarmas(inbox).is_empty(), "alarm despite a sent message");
}

#[test]
fn tres_obligaciones_en_el_mismo_silencio_una_alarma_con_el_conteo() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    for (id, ticket) in [
        ("M-101", "ticket:ALX-101"),
        ("M-102", "ticket:ALX-102"),
        ("M-103", "ticket:ALX-103"),
    ] {
        abrir(&base, "jefa-x", id, Some(ticket));
    }
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    assert_eq!(
        textos(inbox, "dueno-x").len(),
        3,
        "each obligation escalates"
    );
    let filas = alarmas(inbox);
    assert_eq!(filas.len(), 1, "one alarm per silence: {filas:?}");
    let texto = filas[0].1["texto"].as_str().expect("text");
    assert!(texto.contains("3 obligación"), "{texto}");
    assert!(texto.contains("M-101"), "oldest first: {texto}");
    assert!(texto.contains("ALX-101"), "oldest ticket: {texto}");
}

#[test]
fn tras_una_senal_y_un_silencio_nuevo_nace_una_alarma_nueva() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let maquina = tmp.path().join("maquina");
    let _recibido = maquina_con_recorder(&maquina, "cat >> \"{}\"");
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");
    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    enviar_pendientes(inbox, &maquina, t0 + 2 * PLAZO_SECS).expect("drain");
    assert_eq!(alarmas(inbox).len(), 1);

    // The mailbox signals, then a new obligation goes quiet again.
    let t_signal = t0 + 2 * PLAZO_SECS + 60;
    relay_log::buzon::record_ack(
        &base,
        "jefa-x",
        "M-7",
        "semilla-2",
        &relay_core::fmt_cuando(t_signal),
        "jefa-x",
    )
    .expect("ack");
    let t_nueva = t_signal + 60;
    relay_log::compromiso::abrir(
        &base,
        "jefa-x",
        "M-9",
        "remitente-x",
        &relay_core::fmt_cuando(t_nueva),
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open new");
    pasar(
        &base,
        inbox,
        t_nueva + 2 * PLAZO_SECS,
        &ejecutor,
        &|_: &str| false,
    )
    .expect("pass");
    let filas = alarmas(inbox);
    assert_eq!(filas.len(), 2, "new episode, new alarm: {filas:?}");
    let textos_alarma: Vec<&str> = filas
        .iter()
        .map(|(_, p)| p["texto"].as_str().expect("text"))
        .collect();
    assert!(
        textos_alarma.iter().any(|t| t.contains("M-9")),
        "{textos_alarma:?}"
    );
}

#[test]
fn supervisor_sin_proceso_es_alarma_aunque_el_buzon_hubiera_senalado() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ejecutor = DobleCanal {
        vida: Some(VidaSupervisor::Terminada),
        ..DobleCanal::con_canal()
    };
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-31", Some("pedido:PED-X"));
    let t0 = epoch_of(ABIERTA).expect("epoch");
    relay_log::buzon::record_ack(
        &base,
        "jefa-x",
        "M-1",
        "semilla-3",
        &relay_core::fmt_cuando(t0 + 600),
        "jefa-x",
    )
    .expect("ack");

    pasar(&base, inbox, t0 + PLAZO_SECS, &ejecutor, &|_: &str| false).expect("pass");
    let dueno = textos(inbox, "dueno-x");
    assert_eq!(dueno.len(), 1, "{dueno:?}");
    assert!(
        dueno[0].starts_with("[al-dueño] supervisor sin proceso"),
        "{}",
        dueno[0]
    );
    let filas = alarmas(inbox);
    assert_eq!(
        filas.len(),
        1,
        "sin proceso alarms without waiting: {filas:?}"
    );
    let texto = filas[0].1["texto"].as_str().expect("text");
    assert!(texto.contains("sin proceso"), "{texto}");
    assert!(texto.contains("PED-X"), "{texto}");
}

#[test]
fn titular_que_no_es_el_supervisor_no_alarm() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "pm-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + 4 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    assert!(
        textos(inbox, "jefa-x")
            .iter()
            .any(|t| t.starts_with("[al-dueño]")),
        "the owner rung still fires on the mailbox"
    );
    assert!(alarmas(inbox).is_empty(), "channel alarm for a PM holder");
    assert!(ejecutor.lanzamientos.borrow().is_empty());
}

#[test]
fn sin_canal_configurado_no_se_guarda_ni_se_lanza_nada() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ejecutor = DobleCanal::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    assert_eq!(textos(inbox, "dueno-x").len(), 1, "mailbox notice as today");
    assert!(alarmas(inbox).is_empty(), "stored without a channel");
    assert!(
        ejecutor.lanzamientos.borrow().is_empty(),
        "launched without a channel"
    );
}

#[test]
fn corte_entre_guardar_y_enviar_la_pasada_siguiente_envia() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let maquina = tmp.path().join("maquina");
    let recibido = maquina_con_recorder(&maquina, "cat >> \"{}\"");
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");
    // First pass: alarm stored, process "dies" before sending.
    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");
    assert_eq!(alarmas(inbox).len(), 1);
    assert!(!recibido.exists(), "nothing sent yet");

    // Next pass releases the drain (armed double) and the alarm goes out.
    let ejecutor2 = DobleCanal::con_canal();
    *ejecutor2.drenaje.borrow_mut() = Some((maquina.clone(), t0 + 3 * PLAZO_SECS));
    pasar(&base, inbox, t0 + 3 * PLAZO_SECS, &ejecutor2, &|_: &str| {
        false
    })
    .expect("pass");
    let texto = alarmas(inbox)[0].1["texto"]
        .as_str()
        .expect("text")
        .to_string();
    assert_eq!(std::fs::read_to_string(&recibido).expect("recibido"), texto);
    assert_eq!(alarmas(inbox)[0].1["estado"], "enviada");
}

#[test]
fn fallo_del_canal_queda_pendiente_y_se_reintenta_hasta_enviar() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let maquina = tmp.path().join("maquina");
    let intentos = tmp.path().join("intentos.txt");
    let script = format!(
        "n=0; if [ -f {i} ]; then n=$(cat {i}); fi; n=$((n+1)); echo $n > {i}; \
         if [ $n -lt 2 ]; then exit 3; fi; cat >> \"{{}}\"",
        i = intentos.display()
    );
    let recibido = maquina_con_recorder(&maquina, &script);
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");
    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &ejecutor, &|_: &str| {
        false
    })
    .expect("pass");

    let r1 = enviar_pendientes(inbox, &maquina, t0 + 3 * PLAZO_SECS).expect("drain 1");
    assert_eq!(r1.fallidas.len(), 1);
    let filas = alarmas(inbox);
    assert_eq!(filas[0].1["estado"], "pendiente");
    assert_eq!(filas[0].1["intentos"], 1);
    assert!(
        filas[0].1["ultimo_error"]
            .as_str()
            .expect("error")
            .contains("code 3"),
        "{filas:?}"
    );
    let estado_canal = relay_config::alarma::leer_estado_en(&maquina);
    assert!(
        estado_canal
            .ultimo_error
            .as_deref()
            .is_some_and(|e| e.contains("code 3")),
        "the panel source records the failure: {estado_canal:?}"
    );

    let r2 = enviar_pendientes(inbox, &maquina, t0 + 4 * PLAZO_SECS).expect("drain 2");
    assert_eq!(r2.enviadas.len(), 1);
    let texto = filas[0].1["texto"].as_str().expect("text");
    assert_eq!(std::fs::read_to_string(&recibido).expect("recibido"), texto);
    assert_eq!(alarmas(inbox)[0].1["estado"], "enviada");
}

#[test]
fn dos_drenajes_a_la_vez_envian_una_sola_vez() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().to_path_buf();
    let maquina = tmp.path().join("maquina");
    let recibido = maquina_con_recorder(&maquina, "sleep 1; cat >> \"{}\"");
    let ejecutor = DobleCanal::con_canal();
    let base = relay_log::conectar(&relay_log::ruta_db(tmp.path())).expect("db");
    abrir(&base, "jefa-x", "M-7", None);
    let t0 = epoch_of(ABIERTA).expect("epoch");
    pasar(
        &base,
        tmp.path(),
        t0 + 2 * PLAZO_SECS,
        &ejecutor,
        &|_: &str| false,
    )
    .expect("pass");
    let texto = alarmas(tmp.path())[0].1["texto"]
        .as_str()
        .expect("text")
        .to_string();

    let ahora = t0 + 3 * PLAZO_SECS;
    let (r1, r2) = std::thread::scope(|s| {
        let a = s.spawn(|| enviar_pendientes(&inbox, &maquina, ahora).expect("drain a"));
        let b = s.spawn(|| enviar_pendientes(&inbox, &maquina, ahora).expect("drain b"));
        (a.join().expect("a"), b.join().expect("b"))
    });
    assert_eq!(r1.enviadas.len() + r2.enviadas.len(), 1, "{r1:?} {r2:?}");
    let recibido_txt = std::fs::read_to_string(&recibido).expect("recibido");
    assert_eq!(recibido_txt.matches(&texto).count(), 1, "{recibido_txt}");
}

#[test]
fn disco_bajo_en_dos_proyectos_una_alarma_por_maquina_y_sin_rutas() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let tmp_vacia = tempfile::tempdir().expect("tmp");
    let maquina = tmp.path().join("maquina");
    let recibido = maquina_con_recorder(&maquina, "cat >> \"{}\"");
    let inbox_a = tmp.path().join("proyecto-a");
    let inbox_b = tmp.path().join("proyecto-b");
    std::fs::create_dir_all(&inbox_a).expect("mkdir a");
    std::fs::create_dir_all(&inbox_b).expect("mkdir b");
    let previo_dir = std::env::var_os("AGENT_RELAY_DIR");
    let previo_tmp = std::env::var_os("TMPDIR");
    std::env::set_var("AGENT_RELAY_DIR", &maquina);
    std::env::set_var("TMPDIR", tmp_vacia.path());
    let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // Empty home through the shared primitive: the disk notice
        // then measures almost nothing under it.
        let _home = relay_core::testkit::IsolatedHome::new();
        let ejecutor = DobleCanal {
            libre: 1.0,
            ..DobleCanal::con_canal()
        };
        let t0 = epoch_of(ABIERTA).expect("epoch");
        let base_a = relay_log::conectar(&relay_log::ruta_db(&inbox_a)).expect("db a");
        pasar(&base_a, &inbox_a, t0, &ejecutor, &|_: &str| false).expect("pass a");
        let base_b = relay_log::conectar(&relay_log::ruta_db(&inbox_b)).expect("db b");
        pasar(&base_b, &inbox_b, t0 + 3_600, &ejecutor, &|_: &str| false).expect("pass b");
        assert_eq!(alarmas(&inbox_a).len(), 1, "project a stores its alarm");
        assert_eq!(alarmas(&inbox_b).len(), 1, "project b stores its own row");

        let ra = enviar_pendientes(&inbox_a, &maquina, t0 + 3_600).expect("drain a");
        let rb = enviar_pendientes(&inbox_b, &maquina, t0 + 7_200).expect("drain b");
        assert_eq!(ra.enviadas.len(), 1);
        assert_eq!(rb.enviadas.len(), 0, "second project suppressed: {rb:?}");
        assert_eq!(rb.omitidas.len(), 1);
        let lanzamientos = ejecutor.lanzamientos.borrow().len();
        // Still low past midnight: the day's mailbox notice goes out,
        // the alarm waits for its 24 h and then fires that same day.
        let enviado = t0 + 3_600;
        for (t, filas) in [(enviado + 10 * 3_600, 1), (enviado + 24 * 3_600, 2)] {
            pasar(&base_a, &inbox_a, t, &ejecutor, &|_: &str| false).expect("pass a, day 2");
            assert_eq!(alarmas(&inbox_a).len(), filas, "rows at {t}");
        }
        (
            lanzamientos,
            std::fs::read_to_string(&recibido).expect("recibido"),
            textos(&inbox_a, "jefa-x").len(),
            textos(&inbox_b, "jefa-x").len(),
            alarmas(&inbox_b)[0].1["suprimida"]
                .as_bool()
                .expect("suprimida"),
        )
    }));
    for (clave, valor) in [("AGENT_RELAY_DIR", previo_dir), ("TMPDIR", previo_tmp)] {
        match valor {
            Some(v) => std::env::set_var(clave, v),
            None => std::env::remove_var(clave),
        }
    }
    let (lanzamientos, recibido_txt, avisos_a, avisos_b, suprimida_b) =
        resultado.expect("disco test");
    assert!(lanzamientos >= 1, "each pass released its drain");
    assert_eq!(
        recibido_txt.matches("[alarma disco-bajo]").count(),
        1,
        "{recibido_txt}"
    );
    assert!(recibido_txt.contains("GB libres"), "{recibido_txt}");
    assert!(
        !recibido_txt.contains(&inbox_a.to_string_lossy().to_string()),
        "{recibido_txt}"
    );
    assert!(
        !recibido_txt.contains(&tmp.path().to_string_lossy().to_string()),
        "{recibido_txt}"
    );
    assert_eq!(avisos_a, 2, "one mailbox notice per day in a");
    assert_eq!(avisos_b, 1, "mailbox notice as today in b");
    assert!(suprimida_b, "b's row suppressed by the machine alarm");
}
