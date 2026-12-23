//! RUST-50 daemon pass: one tick serves every project, the silent alarm
//! fires once plus once on recovery, and a single plist covers the machine.
//!
//! Criteria 3-5 run here with a simulated clock over tempdir registries.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::tiempo::instante_de;
use relay_engine_base::instalacion::{plist, proyectos_de};
use relay_engine_motor::daemon::{tick, Avisar, ReporteTick, Tick};
use std::path::{Path, PathBuf};

/// Recorded alarms: `(ticket, event, text)`.
#[derive(Default)]
struct Graba {
    avisos: Vec<(String, String, String)>,
}

impl Avisar for Graba {
    fn avisar(
        &mut self,
        _raiz: &Path,
        _po: &str,
        ticket: &str,
        evento: Option<&str>,
        texto: &str,
        _cuando: &str,
    ) {
        self.avisos.push((
            ticket.to_string(),
            evento.unwrap_or("").to_string(),
            texto.to_string(),
        ));
    }
}

struct Casa {
    dir: tempfile::TempDir,
    casa: PathBuf,
}

impl Casa {
    /// Registry with `n` projects (`repo{i}`, `gestion{i}`), all on disk.
    fn nueva(n: usize) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let casa = dir.path().join("casa");
        let mut toml = String::new();
        for i in 0..n {
            let repo = dir.path().join(format!("repo{i}"));
            let gestion = dir.path().join(format!("gestion{i}"));
            std::fs::create_dir_all(&repo).expect("repo");
            std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
            toml.push_str(&format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                repo.display(),
                gestion.display(),
            ));
        }
        std::fs::create_dir_all(&casa).expect("casa");
        std::fs::write(casa.join("proyectos.toml"), toml).expect("registro");
        Self { dir, casa }
    }

    fn gestion(&self, i: usize) -> PathBuf {
        self.dir.path().join(format!("gestion{i}"))
    }

    fn pasar(&self, ahora: f64, avisos: &mut Graba) -> ReporteTick {
        self.pasar_con(
            ahora,
            avisos,
            0,
            relay_engine_motor::daemon::RELAY_PROCESOS_ALARMA,
        )
    }

    fn pasar_con(
        &self,
        ahora: f64,
        avisos: &mut Graba,
        relay_procesos: usize,
        relay_umbral: usize,
    ) -> ReporteTick {
        let fuente: Vec<(f64, f64)> = Vec::new();
        tick(Tick {
            casa: &self.casa,
            ahora,
            // Simulated passes run a minute apart unless a test says the
            // scheduled wait itself is the variable under test.
            scheduled_wait_s: 60.0,
            sin_latido_min: relay_engine_motor::daemon::SIN_LATIDO_MIN,
            drenar: false,
            fuente: &fuente,
            avisos,
            relay_procesos,
            relay_umbral,
            sleep_hold: None,
            reconciliar: None,
            motor: None,
            tmp_roots: &[],
        })
    }

    fn pasar_con_hold(
        &self,
        ahora: f64,
        avisos: &mut Graba,
        hold: &mut dyn relay_core::wake::SleepHold,
    ) -> ReporteTick {
        let fuente: Vec<(f64, f64)> = Vec::new();
        tick(Tick {
            casa: &self.casa,
            ahora,
            scheduled_wait_s: 60.0,
            sin_latido_min: relay_engine_motor::daemon::SIN_LATIDO_MIN,
            drenar: false,
            fuente: &fuente,
            avisos,
            relay_procesos: 0,
            relay_umbral: relay_engine_motor::daemon::RELAY_PROCESOS_ALARMA,
            sleep_hold: Some(hold),
            reconciliar: None,
            motor: None,
            tmp_roots: &[],
        })
    }

    fn pasar_con_espera(
        &self,
        ahora: f64,
        avisos: &mut Graba,
        scheduled_wait_s: f64,
    ) -> ReporteTick {
        let fuente: Vec<(f64, f64)> = Vec::new();
        tick(Tick {
            casa: &self.casa,
            ahora,
            scheduled_wait_s,
            sin_latido_min: relay_engine_motor::daemon::SIN_LATIDO_MIN,
            drenar: false,
            fuente: &fuente,
            avisos,
            relay_procesos: 0,
            relay_umbral: relay_engine_motor::daemon::RELAY_PROCESOS_ALARMA,
            sleep_hold: None,
            reconciliar: None,
            motor: None,
            tmp_roots: &[],
        })
    }
}

/// Injected platform hold: records takes and releases.
#[derive(Default)]
struct HoldFalso {
    held: bool,
    holds: usize,
    releases: usize,
}

impl relay_core::wake::SleepHold for HoldFalso {
    fn hold(&mut self, _pid: u32) {
        self.holds += 1;
        self.held = true;
    }
    fn release(&mut self) {
        self.releases += 1;
        self.held = false;
    }
    fn is_held(&self) -> bool {
        self.held
    }
}

/// The pass rotates the logs the JS adapters write once over the cap; a
/// paused project keeps its own untouched.
#[test]
fn the_pass_rotates_adapter_logs_except_in_a_paused_project() {
    let c = Casa::nueva(2);
    let registro = c.casa.join("proyectos.toml");
    let mut toml = std::fs::read_to_string(&registro).unwrap();
    toml.push_str(&format!(
        "[[pausado]]\ngestion = '{}'\n",
        c.gestion(1).display()
    ));
    std::fs::write(&registro, toml).unwrap();
    let cap = relay_core::rotation::MAILBOX_LOG.max_bytes;
    let log = |i: usize, name: &str| c.gestion(i).join("inbox").join(name);
    for i in 0..2 {
        let full = std::fs::File::create(log(i, ".bloqueos.log")).unwrap();
        full.set_len(cap).unwrap();
        std::fs::write(log(i, ".turn-end.log"), "small\n").unwrap();
    }
    c.pasar(1_000_000.0, &mut Graba::default());
    let kept = std::fs::metadata(log(0, ".bloqueos.log.1")).unwrap();
    assert_eq!(kept.len(), cap);
    assert!(!log(0, ".bloqueos.log").exists());
    assert!(!log(0, ".turn-end.log.1").exists());
    assert!(!log(1, ".bloqueos.log.1").exists());
}

#[test]
fn tick_atiende_todos_los_proyectos() {
    let casa = Casa::nueva(2);
    let mut graba = Graba::default();
    let reporte = casa.pasar(1000.0, &mut graba);
    assert_eq!(reporte.proyectos.len(), 2);
    assert_eq!(reporte.latidos, 2);
    for i in 0..2 {
        let latido = std::fs::read_to_string(
            casa.gestion(i)
                .join(".sesiones")
                .join("motor")
                .join("latido.json"),
        )
        .expect("latido");
        assert!(
            latido.contains("1000"),
            "heartbeat carries the tick: {latido}"
        );
    }
}

#[test]
fn alarma_silencio_una_vez_y_otra_al_volver() {
    let casa = Casa::nueva(1);
    let mut graba = Graba::default();
    // The daemon ticks every minute while alive: heartbeat stays fresh.
    casa.pasar(0.0, &mut graba);
    assert!(graba.avisos.is_empty());
    // Restart after 31 silent minutes: a single silence alarm.
    casa.pasar(31.0 * 60.0, &mut graba);
    assert_eq!(graba.avisos.len(), 1);
    assert_eq!(graba.avisos[0].1, "motor-sin-latido");
    // The next pass already sees the fresh heartbeat: a single recovery.
    casa.pasar(31.0 * 60.0, &mut graba);
    assert_eq!(graba.avisos.len(), 2);
    assert_eq!(graba.avisos[1].1, "motor-latido");
    // Steady state is silent.
    casa.pasar(31.0 * 60.0, &mut graba);
    assert_eq!(graba.avisos.len(), 2);
}

#[test]
fn proyecto_nuevo_sin_latido_no_alama_en_las_dos_primeras_pasadas() {
    let casa = Casa::nueva(1);
    let mut graba = Graba::default();
    // No latido.json yet: there is no previous heartbeat to compare
    // against, so neither pass may warn, and the file gets written.
    casa.pasar(1_000_000.0, &mut graba);
    assert_eq!(graba.avisos.len(), 0, "{:?}", graba.avisos);
    let latido = casa
        .gestion(0)
        .join(".sesiones")
        .join("motor")
        .join("latido.json");
    assert!(latido.exists(), "first pass writes the heartbeat");
    casa.pasar(1_000_060.0, &mut graba);
    assert_eq!(graba.avisos.len(), 0, "{:?}", graba.avisos);
}

#[test]
fn latido_viejo_escrito_avisa_una_vez() {
    let casa = Casa::nueva(1);
    let estado = casa.gestion(0).join(".sesiones").join("motor");
    std::fs::create_dir_all(&estado).expect("estado");
    std::fs::write(
        estado.join("latido.json"),
        serde_json::json!({"ts": 1_000_000.0 - 31.0 * 60.0}).to_string(),
    )
    .expect("latido viejo");
    let mut graba = Graba::default();
    casa.pasar(1_000_000.0, &mut graba);
    assert_eq!(graba.avisos.len(), 1, "{:?}", graba.avisos);
    assert_eq!(graba.avisos[0].1, "motor-sin-latido");
}

#[test]
fn latido_ilegible_cuenta_como_silencio() {
    let casa = Casa::nueva(1);
    let estado = casa.gestion(0).join(".sesiones").join("motor");
    std::fs::create_dir_all(&estado).expect("estado");
    std::fs::write(estado.join("latido.json"), "esto no es json").expect("latido ilegible");
    let mut graba = Graba::default();
    casa.pasar(1_000_000.0, &mut graba);
    assert_eq!(graba.avisos.len(), 1, "{:?}", graba.avisos);
    assert_eq!(graba.avisos[0].1, "motor-sin-latido");
}

#[test]
fn plazo_vence_y_escala_una_vez_entre_reinicios() {
    let casa = Casa::nueva(1);
    let dir = casa.gestion(0).join(".sesiones").join(".consumidores");
    std::fs::create_dir_all(&dir).expect("consumidores");
    // Dead owner, expired lease: warn once and escalate once.
    std::fs::write(
        dir.join("tick.plazo"),
        serde_json::json!({"pid": 2_000_000_000, "inicio": 0.0, "fin": 100.0}).to_string(),
    )
    .expect("arriendo");
    let mut graba = Graba::default();
    let reporte = casa.pasar(200.0, &mut graba);
    assert!(reporte
        .acciones
        .iter()
        .any(|(_, a)| matches!(a, relay_engine_base::plazos::Accion::Vence(_))));
    assert!(reporte
        .acciones
        .iter()
        .any(|(_, a)| matches!(a, relay_engine_base::plazos::Accion::Escala(_))));
    assert_eq!(graba.avisos.len(), 2);
    // A restarted daemon reloads the persisted memory: no second fire.
    let mut otra = Graba::default();
    let reporte = casa.pasar(300.0, &mut otra);
    assert!(reporte.acciones.is_empty());
    assert!(otra.avisos.is_empty());
}

#[test]
fn tick_toma_la_aseveracion_con_trabajo_y_la_suelta_sin_el() {
    // MAQUINA-DESPIERTA-Y-DISCO: the platform process is injected, so the
    // test asserts the hold/release decision, never a real `caffeinate`.
    let casa = Casa::nueva(1);
    let mut graba = Graba::default();
    // Idle machine: a held assertion releases.
    let mut hold = HoldFalso {
        held: true,
        ..Default::default()
    };
    casa.pasar_con_hold(1000.0, &mut graba, &mut hold);
    assert!(!hold.held, "nothing pending releases the hold");
    assert_eq!(hold.releases, 1);
    // An open lease is pending work: the hold is taken, once.
    let dir = casa.gestion(0).join(".sesiones").join(".consumidores");
    std::fs::create_dir_all(&dir).expect("consumidores");
    std::fs::write(
        dir.join("t.plazo"),
        serde_json::json!({"pid": 2_000_000_000, "fin": 2000.0}).to_string(),
    )
    .expect("arriendo");
    casa.pasar_con_hold(1000.0, &mut graba, &mut hold);
    casa.pasar_con_hold(1000.0, &mut graba, &mut hold);
    assert!(hold.held, "an open lease keeps the machine awake");
    assert_eq!(hold.holds, 1, "one take while work remains");
    assert!(graba.avisos.is_empty(), "an open lease fires no alarm");
}

#[test]
fn tick_desplaza_plazos_ante_un_salto_de_reloj() {
    // MAQUINA-DESPIERTA-Y-DISCO: the Mac slept with no pmset trail (a wall
    // jump of 9000 s between ticks). The open obligation shifts instead of
    // firing at the owner, and the jump is logged.
    let casa = Casa::nueva(1);
    let dir = casa.gestion(0).join(".sesiones").join(".consumidores");
    std::fs::create_dir_all(&dir).expect("consumidores");
    std::fs::write(
        dir.join("t.plazo"),
        serde_json::json!({"pid": 2_000_000_000, "fin": 2000.0}).to_string(),
    )
    .expect("arriendo");
    std::fs::create_dir_all(casa.casa.join("motor")).expect("estado");
    std::fs::write(casa.casa.join("motor").join("ultimo.json"), r#"{"ts":0.0}"#).expect("ultimo");
    let mut graba = Graba::default();
    let mut hold = HoldFalso::default();
    let reporte = casa.pasar_con_hold(9000.0, &mut graba, &mut hold);
    assert!(reporte.acciones.is_empty(), "shifted, never fired");
    assert!(
        graba
            .avisos
            .iter()
            .all(|(_, evento, _)| evento != "motor-plazo" && evento != "motor-escala"),
        "no expired alarm after a sleep: {:?}",
        graba.avisos
    );
    let log = std::fs::read_to_string(casa.casa.join("motor.log")).expect("motor.log");
    assert!(log.contains("suspensión"), "the jump is logged: {log}");
    assert!(hold.held, "the lease is still open work");
}

/// One jump scenario: a lease open since `ts=0`, one tick at `ahora`
/// with the given scheduled wait. Returns the persisted sleep discount
/// of the lease and the motor log text.
fn corrida_con_salto(ahora: f64, scheduled_wait_s: f64) -> (f64, String) {
    let casa = Casa::nueva(1);
    let dir = casa.gestion(0).join(".sesiones").join(".consumidores");
    std::fs::create_dir_all(&dir).expect("consumidores");
    std::fs::write(
        dir.join("t.plazo"),
        serde_json::json!({"pid": 2_000_000_000, "fin": 20000.0}).to_string(),
    )
    .expect("arriendo");
    std::fs::create_dir_all(casa.casa.join("motor")).expect("estado");
    std::fs::write(casa.casa.join("motor").join("ultimo.json"), r#"{"ts":0.0}"#).expect("ultimo");
    let mut graba = Graba::default();
    casa.pasar_con_espera(ahora, &mut graba, scheduled_wait_s);
    let plazos: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(casa.casa.join("motor").join("plazos.json")).expect("plazos"),
    )
    .expect("plazos json");
    let dormido = plazos
        .as_object()
        .expect("plazos object")
        .values()
        .filter_map(|v| v.get("dormido_s"))
        .filter_map(serde_json::Value::as_f64)
        .next()
        .expect("lease discount row");
    let log = std::fs::read_to_string(casa.casa.join("motor.log")).unwrap_or_default();
    (dormido, log)
}

#[test]
fn normal_wait_is_not_a_suspension() {
    // A 602 s jump after a 600 s scheduled wait is the motor's own pause
    // plus jitter: no deadline shifts and no suspension line is written.
    let (dormido, log) = corrida_con_salto(602.0, 600.0);
    assert_eq!(dormido, 0.0, "the normal wait never shifts a deadline");
    assert!(
        !log.contains("suspensión"),
        "no suspension line for a normal wait: {log}"
    );
}

#[test]
fn real_suspension_shifts_only_the_excess() {
    // A 9000 s jump after a 600 s wait shifts only the excess over the
    // wait plus margin (9000 - 600 - 120), never the whole jump.
    let (dormido, log) = corrida_con_salto(9000.0, 600.0);
    assert_eq!(dormido, 8280.0, "only the excess shifts");
    assert!(log.contains("suspensión"), "the jump is logged: {log}");
    assert!(
        log.contains("8280 s"),
        "the logged span is the excess: {log}"
    );
}

#[test]
fn threshold_moves_with_scheduled_wait() {
    // The same 300 s jump: a suspension after a 60 s scheduled wait,
    // the normal pause after a 600 s one. The threshold follows `--cada`.
    let (con_espera_corta, log_corto) = corrida_con_salto(300.0, 60.0);
    assert_eq!(con_espera_corta, 120.0, "300 - 60 - margin");
    assert!(
        log_corto.contains("suspensión"),
        "logged against a short wait: {log_corto}"
    );
    let (con_espera_larga, log_largo) = corrida_con_salto(300.0, 600.0);
    assert_eq!(con_espera_larga, 0.0, "inside a long scheduled wait");
    assert!(
        !log_largo.contains("suspensión"),
        "not logged against a long wait: {log_largo}"
    );
}

#[test]
fn instalar_imprime_un_plist_para_toda_la_maquina() {
    let casa = Casa::nueva(2);
    let proyectos = proyectos_de(&casa.casa);
    assert_eq!(proyectos.len(), 2);
    let texto = plist(
        "/opt/relay/bin/relay",
        &casa.casa.to_string_lossy(),
        "/usr/bin:/bin",
        "/src/app",
    );
    // A single installation: one label, one machine registry.
    assert_eq!(texto.matches("<key>Label</key>").count(), 1);
    assert!(texto.contains("<string>cl.jitdata.relay.motor</string>"));
    assert!(texto.contains("<string>motor</string>"));
    assert!(texto.contains(&casa.casa.to_string_lossy() as &str));
    assert!(texto.contains("<key>KeepAlive</key>"));
    // The launcher it runs keeps the self-hosted mode of the install shell.
    assert!(texto.contains("<key>AGENT_RELAY_SELF_HOSTED</key>\n\t\t<string>/src/app</string>"));
    let sin = plist("relay", "casa", "PATH", "");
    assert!(!sin.contains("AGENT_RELAY_SELF_HOSTED"));
}

#[test]
fn instante_formato() {
    assert_eq!(instante_de(0.0), "1970-01-01T00:00:00Z");
    assert_eq!(instante_de(1796083200.0), "2026-12-01T00:00:00Z");
}

/// GUARDA-RECURSOS: a relay process storm alarms once per episode, not per tick.
#[test]
fn alarma_tormenta_un_solo_aviso_por_episodio() {
    let casa = Casa::nueva(1);
    let mut graba = Graba::default();
    // 201 live relay processes: a single storm alarm.
    casa.pasar_con(0.0, &mut graba, 201, 200);
    assert_eq!(graba.avisos.len(), 1);
    assert_eq!(graba.avisos[0].1, "motor-procesos");
    // Second tick of the same episode: no new alarm.
    casa.pasar_con(60.0, &mut graba, 205, 200);
    assert_eq!(graba.avisos.len(), 1, "one episode, one alarm");
    // Storm over clears the latch; the next storm alarms again.
    casa.pasar_con(120.0, &mut graba, 3, 200);
    casa.pasar_con(180.0, &mut graba, 201, 200);
    assert_eq!(graba.avisos.len(), 2);
    assert_eq!(graba.avisos[1].1, "motor-procesos");
}
