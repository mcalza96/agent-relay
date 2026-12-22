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
            sin_latido_min: relay_engine_motor::daemon::SIN_LATIDO_MIN,
            drenar: false,
            fuente: &fuente,
            avisos,
            relay_procesos,
            relay_umbral,
            sleep_hold: None,
            legacy: None,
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
            sin_latido_min: relay_engine_motor::daemon::SIN_LATIDO_MIN,
            drenar: false,
            fuente: &fuente,
            avisos,
            relay_procesos: 0,
            relay_umbral: relay_engine_motor::daemon::RELAY_PROCESOS_ALARMA,
            sleep_hold: Some(hold),
            legacy: None,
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
