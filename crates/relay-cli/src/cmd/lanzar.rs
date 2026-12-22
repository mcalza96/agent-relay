//! `relay lanzar`: the launcher consumer and `relay lanzar vigia`, the
//! watcher of one dev.

use crate::args::flag;
use relay_avisos::envio::{enviar, Envio};
use relay_core::entorno::Sistema;
use relay_engine::avisos_real::{asistente, config_de, EntornoReal};
use relay_engine::lanzador::encolar::PuertoHarness;
use relay_engine::lanzador::uno::{uno, Resultado};
use relay_engine_lanzador::lanzador::consumo::tick;
use relay_engine_lanzador::lanzador::vigia::{Fondo, Ojos, Vigia, Vigilado};
use relay_engine_motor::lanzador::tick_real::TickReal;
use relay_harness::sesion::Opencode;
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn relay() -> PathBuf {
    relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"))
}

pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some("vigia") {
        return vigia(&args[1..]);
    }
    const USO: &str = "usage: relay lanzar ROOT [--repo P] | relay lanzar vigia ROOT --sid S --pid N --harness H --ticket T --pedido P --pm PM --salida F --dir D";
    let Some(root) = args.first() else {
        eprintln!("{USO}");
        return 2;
    };
    // The positional root goes through the single chokepoint: a flag, a
    // missing dir, or a non-mailbox answers the exact usage (exit 2) and
    // the tick below never writes under an unchecked path.
    let root = match relay_core::inbox::require_inbox_arg(Some(root), USO) {
        Ok(resuelto) => resuelto,
        Err(texto) => return crate::salida::uso(&texto),
    };
    let project = flag(args, "--repo").map(PathBuf::from).or_else(|| {
        relay_log::launches_at(&root)
            .iter()
            .filter_map(|e| e.get("project").and_then(Value::as_str).map(PathBuf::from))
            .find(|p| p.is_dir())
    });
    let relay = relay();
    let mut lanzado: Option<String> = None;
    let trabajar = |arriendo: &mut relay_engine_lanzador::lanzador::consumo::ArriendoTick| {
        // One gather per pass for the auto launch, the wait checks and every
        // refusal (MOTOR-PASADA-COMPARTIDA).
        let _pasada = relay_engine::proyeccion::Pasada::abrir();
        let git = relay_git::arbol::GitCli;
        // One store snapshot for the tick and its port: two `del_entorno`
        // calls read the process table twice.
        let tienda = relay_harness::fabrica::tienda();
        let mut t = TickReal {
            root: &root,
            gestion: root.parent().unwrap_or(&root).to_path_buf(),
            project: project.clone(),
            relay: Some(&relay),
            git: &git,
            tienda: tienda.clone(),
            candado: None,
            candado_maquina: None,
            candado_ms: 0,
        };
        let puerto = PuertoHarness::new(&root, tienda);
        relay_engine_entrega::lanzador::auto::lanzar_auto(
            &root,
            project.as_deref(),
            Some(&relay),
            &puerto,
        );
        loop {
            arriendo.renovar();
            match uno(&mut t, &mut BTreeSet::new()) {
                Resultado::Fallo => continue,
                Resultado::Vacio => return lanzado.is_some(),
                Resultado::Lanzado(sid) => lanzado = Some(sid),
            }
        }
    };
    tick(&root, trabajar, || {
        crate::inbox_lanzar::evento_lanzar(&root)
    });
    println!(
        "{}",
        lanzado
            .as_deref()
            .unwrap_or("nada para lanzar o topes llenos")
    );
    0
}

struct OjosReales {
    root: PathBuf,
    salida: PathBuf,
    sid: String,
    pm: String,
    ticket: String,
    pedido: String,
    harness: String,
    /// The dev's worktree (the CLI's cwd), where its own work runs.
    directorio: PathBuf,
    opencode: Option<Opencode>,
    /// Epoch second the watcher started: only processes born after it are
    /// the dev's own work, not the harness's long-lived helpers.
    desde: u64,
}

impl OjosReales {
    /// Whether this harness adapter speaks the opencode service (the only
    /// one wired here; an empty name means opencode, the default).
    fn es_opencode(&self) -> bool {
        self.harness.is_empty() || self.harness == "opencode"
    }

    /// Commands of this dev already resumed, one `pid:start` per line.
    fn reanudados(&self) -> PathBuf {
        relay_engine_base::lanzador::tick::qdir(&self.root).join(".reanudados")
    }
}

impl Ojos for OjosReales {
    fn tamano(&self) -> u64 {
        std::fs::metadata(&self.salida).map_or(0, |m| m.len())
    }
    fn herramienta(&self) -> Option<Option<(String, i64)>> {
        let o = self.opencode.as_ref().filter(|_| self.es_opencode())?;
        Some(o.herramienta_en_curso(&self.sid))
    }
    fn proceso_vivo(&self, vigilado: u32) -> bool {
        // The worktree process is the general fact; the exact-argv delivery
        // stays because a delivery may run from another cwd.
        relay_engine::recursos::trabajo_in_flight(vigilado, self.desde)
            || relay_engine::recursos::delivery_in_flight(&self.pedido, vigilado)
    }
    fn fondo(&self, _vigilado: u32) -> Vec<Fondo> {
        // The CLI died and its row is gone: the same work under its worktree
        // is listed by directory, born after the watcher (its own origin).
        // A dev already delivering or delivered is not waiting on it.
        if self.directorio.as_os_str().is_empty()
            || relay_engine::recursos::delivery_in_flight(&self.pedido, 0)
        {
            return Vec::new();
        }
        // VIGIA-IGNORA-AUXILIARES point 2: a lens whose verdict is already
        // written is done; whatever still lives under the worktree never
        // resumes it.
        if relay_engine::revisores::veredicto_escrito(&self.root, &self.pedido) {
            return Vec::new();
        }
        let recibo = relay_log::receipt_at(&self.root, &self.pedido).unwrap_or_default();
        // DETENER-ABORTA-SESION: a proven-stopped dev is never resumed for
        // background work; its shells were stopped with the session.
        if recibo.get("detencion").and_then(Value::as_str) == Some("detenido") {
            return Vec::new();
        }
        // Delivered/verified is not final, but the dev already delivered:
        // the engine's own reader groups it, no second list here.
        if relay_engine_motor::reconciliar::abierto(&recibo)
            || recibo
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(relay_log::consultas::es_final)
        {
            return Vec::new();
        }
        // VIGIA-IGNORA-AUXILIARES point 1: only work the turn launched
        // counts; the harness's auxiliaries (declared by its adapter) and
        // the CLI itself never resume a finished turn.
        relay_engine::recursos::trabajo_suelto_con(
            &self.directorio,
            self.desde,
            &relay_harness::auxiliares::es_auxiliar,
        )
        .into_iter()
        .map(|(pid, inicio, comando)| Fondo {
            clave: format!("{pid}:{inicio}"),
            comando,
        })
        .collect()
    }
    fn reanudar(&mut self, mensaje: &str) -> bool {
        let Some(tienda) = self.opencode.as_ref() else {
            return false;
        };
        let mut api = relay_harness::harness_opencode::CliApi::del_sistema();
        relay_harness::despertar_opencode::reanudar(tienda, &mut api, &self.sid, mensaje)
    }
    fn ya_reanudado(&self, clave: &str) -> bool {
        std::fs::read_to_string(self.reanudados())
            .is_ok_and(|texto| texto.lines().any(|linea| linea.trim() == clave))
    }
    fn marcar_reanudado(&mut self, clave: &str) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.reanudados())
        {
            let _ = writeln!(f, "{clave}");
        }
    }
    fn avisar(&mut self, clase: &str, texto: &str) {
        let e = Envio {
            clase,
            remitente: "vigilante",
            texto,
            ticket: Some(&self.ticket),
            pm: Some(&self.pm),
            ..Envio::default()
        };
        let entorno = EntornoReal {
            root: self.root.clone(),
            relay: Some(relay()),
        };
        let _ = enviar(&self.root, &e, &entorno);
    }
    fn registrar(&mut self, sin_s: u64, accion: &str, detalle: &str) {
        let linea = serde_json::json!({"sid": self.sid, "sin_tokens_s": sin_s, "accion": accion, "detalle": detalle});
        if let Ok(mut f) = relay_core::fs::lock_path(&self.root.join(".vigilante-turnos.log")) {
            use std::io::{Seek, SeekFrom};
            let _ = f.seek(SeekFrom::End(0));
            let _ = writeln!(f, "{linea}");
        }
    }
    fn ahora_ms(&self) -> i64 {
        relay_core::entorno::epoch_now_millis()
    }
    fn dormir(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

fn vigia(args: &[String]) -> i32 {
    const USO: &str =
        "usage: relay lanzar vigia ROOT --sid S --pid N --harness H --ticket T --pedido P --pm PM --salida F --dir D";
    // The positional root goes through the single chokepoint: a flag, a
    // missing dir, or a non-mailbox answers the exact usage (exit 2) and
    // the watch below never writes under an unchecked path.
    let Some(root) = args.first() else {
        eprintln!("{USO}");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox_arg(Some(root), USO) {
        Ok(resuelto) => resuelto,
        Err(texto) => return crate::salida::uso(&texto),
    };
    let (Some(sid), Some(pid), Some(salida)) = (
        flag(args, "--sid"),
        flag(args, "--pid").and_then(|p| p.parse().ok()),
        flag(args, "--salida"),
    ) else {
        eprintln!("{USO}");
        return 2;
    };
    let po = relay_config::po_de_en(&root);
    let pm = flag(args, "--pm")
        .filter(|p| !p.is_empty())
        .map_or_else(|| po.clone(), str::to_string);
    let topes = config_de(&root).topes;
    let mut v = Vigia::nuevo(
        sid,
        flag(args, "--ticket").unwrap_or(""),
        &pm,
        topes.dp_turno_sin_tokens_s as u64,
        topes.busy_largo_min,
        topes.vigia_silencio_modelo_min,
        asistente(&root) != po,
    );
    let mut o = OjosReales {
        root: root.clone(),
        salida: Path::new(salida).to_path_buf(),
        sid: sid.into(),
        pm,
        ticket: flag(args, "--ticket").unwrap_or("").into(),
        pedido: flag(args, "--pedido").unwrap_or("").into(),
        harness: flag(args, "--harness").unwrap_or("").into(),
        directorio: PathBuf::from(flag(args, "--dir").unwrap_or("")),
        opencode: Opencode::del_entorno(&Sistema),
        desde: u64::try_from(relay_core::entorno::epoch_now_millis() / 1000).unwrap_or(0),
    };
    v.vigilar(&mut o, &mut Vigilado::nuevo(pid), Duration::from_secs(5));
    // VENCIMIENTO-ACOTADO point 3 (round 6): the watched process ended, so
    // wake this mailbox's `lanzar` consumer now — the same consumer event
    // `relay inbox lanzar` fires. Its scoped pass records what the ending
    // left behind (lens verdicts `Revisado`/`RoundDecided`) at once,
    // instead of those facts waiting for the periodic full pass.
    relay_engine_base::lanzador::reintento::disparar(&root);
    0
}

#[cfg(test)]
mod positional_guard {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn flag_or_id_as_root_answers_usage_and_creates_nothing() {
        assert_eq!(run(&args(&["--help"])), 2);
        assert_eq!(run(&args(&["G-1"])), 2);
        assert_eq!(
            run(&args(&[
                "vigia", "G-1", "--sid", "s", "--pid", "1", "--salida", "f"
            ])),
            2
        );
        assert!(
            !std::path::Path::new("--help").exists() && !std::path::Path::new("G-1").exists(),
            "a flag or an id as <root> must not create directories"
        );
    }
}

#[cfg(test)]
mod fondo_guard {
    use super::*;
    use std::process::{Child, Command, Stdio};

    /// A real child of this test, alive under its directory until dropped.
    struct Hijo(Child);

    impl Drop for Hijo {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn ojos(root: &Path, directorio: &Path, pedido: &str) -> OjosReales {
        OjosReales {
            root: root.to_path_buf(),
            salida: PathBuf::new(),
            sid: String::new(),
            pm: String::new(),
            ticket: String::new(),
            pedido: pedido.into(),
            harness: String::new(),
            directorio: directorio.to_path_buf(),
            opencode: None,
            desde: 0,
        }
    }

    fn dejar_recibo(root: &Path, pedido: &str, estado: &str) {
        let dir = root.join(".lanzar");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{pedido}.delivery")),
            serde_json::json!({"id": pedido, "status": estado}).to_string(),
        )
        .unwrap();
    }

    /// A delivered receipt is not a turn still working: the live command
    /// under the worktree no longer resumes the session. `delivered` and
    /// `verified` come from the engine's own reader, not a new list here.
    #[test]
    fn a_delivered_receipt_with_live_work_does_not_resume() {
        let root = tempfile::tempdir().unwrap();
        let directorio = tempfile::tempdir().unwrap();
        let pedido = "DEV-PRUEBA--20260101000000-1";
        let _hijo = Hijo(
            Command::new("sh")
                .args(["-c", "sleep 30"])
                .current_dir(directorio.path())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        dejar_recibo(root.path(), pedido, "launched");
        assert!(
            !ojos(root.path(), directorio.path(), pedido)
                .fondo(0)
                .is_empty(),
            "the live child must be listed while the turn is in progress"
        );
        dejar_recibo(root.path(), pedido, "delivered");
        assert!(
            ojos(root.path(), directorio.path(), pedido)
                .fondo(0)
                .is_empty(),
            "a delivered dev is not waiting on its background work"
        );
        dejar_recibo(root.path(), pedido, "verified");
        assert!(
            ojos(root.path(), directorio.path(), pedido)
                .fondo(0)
                .is_empty(),
            "verified is the same delivered state"
        );
    }

    /// VIGIA-IGNORA-AUXILIARES point 2: a lens whose verdict is already
    /// written never resumes, whatever process is still alive under the
    /// worktree; without the verdict the same live work is listed.
    #[test]
    fn una_lente_con_veredicto_escrito_no_se_reanuda() {
        let root = tempfile::tempdir().unwrap();
        let directorio = tempfile::tempdir().unwrap();
        let pedido = "REV-DEV-PRUEBA--20260101000000-1--0123456789ab--inverso";
        let _hijo = Hijo(
            Command::new("sh")
                .args(["-c", "sleep 30"])
                .current_dir(directorio.path())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        dejar_recibo(root.path(), pedido, "launched");
        assert!(
            !ojos(root.path(), directorio.path(), pedido)
                .fondo(0)
                .is_empty(),
            "without a written verdict the live work is still listed"
        );
        let dir = relay_engine::revisores::dir(root.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{pedido}.json")),
            r#"{"pedido":"DEV-PRUEBA--20260101000000-1","head_revisado":"abc1234","lente":"inverso","veredicto":"ok","hallazgos":[]}"#,
        )
        .unwrap();
        assert!(
            ojos(root.path(), directorio.path(), pedido)
                .fondo(0)
                .is_empty(),
            "a lens with its verdict written never resumes"
        );
    }

    /// VENCIMIENTO-ACOTADO point 3 (round 6): when the watched process has
    /// ended, `vigia` fires this mailbox's `lanzar` consumer — its
    /// generation rises by one — so verdicts left behind are recorded by a
    /// scoped pass at once instead of waiting for the periodic full pass.
    #[test]
    fn vigia_fires_the_lanzar_consumer_when_the_watched_process_ended() {
        let root = tempfile::tempdir().unwrap();
        // Mailbox marker the positional-root guard requires.
        std::fs::write(root.path().join(".relay"), "").unwrap();
        let salida = root.path().join("salida.txt");
        std::fs::write(&salida, "").unwrap();
        // The fire needs an installed `relay`: a stand-in, so the test does
        // not depend on the skill of the machine it runs on.
        let skill = root.path().join("skill");
        std::fs::create_dir_all(skill.join("bin")).unwrap();
        std::fs::write(skill.join("bin/relay"), "").unwrap();
        std::env::set_var("AGENT_RELAY_SKILL", &skill);
        // A watched process that is already over.
        let mut hijo = Command::new("true").spawn().unwrap();
        let pid = hijo.id();
        hijo.wait().unwrap();
        // Consumer generation seeded at a known value.
        let gen = root.path().join(".consumidores").join("lanzar.gen");
        std::fs::create_dir_all(gen.parent().unwrap()).unwrap();
        std::fs::write(&gen, "3").unwrap();

        let args = vec![
            root.path().to_string_lossy().into_owned(),
            "--sid".into(),
            "s1".into(),
            "--pid".into(),
            pid.to_string(),
            "--salida".into(),
            salida.to_string_lossy().into_owned(),
            "--dir".into(),
            root.path().to_string_lossy().into_owned(),
        ];
        assert_eq!(vigia(&args), 0);
        let g: i64 = std::fs::read_to_string(&gen)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(
            g, 4,
            "the lanzar consumer generation must rise when the watched process ends"
        );
    }
}
