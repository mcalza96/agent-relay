//! `relay lanzar`: the launcher consumer and `relay lanzar vigia`, the
//! watcher of one dev.

use crate::args::flag;
use relay_avisos::envio::{enviar, Envio};
use relay_core::entorno::Sistema;
use relay_engine::avisos_real::{asistente, config_de, EntornoReal};
use relay_engine::lanzador::encolar::PuertoHarness;
use relay_engine::lanzador::uno::drain;
use relay_engine_lanzador::lanzador::consumo::tick;
use relay_engine_lanzador::lanzador::vigia::{Fondo, Ojos, Vigia, Vigilado};
use relay_engine_motor::lanzador::tick_real::TickReal;
use relay_harness::sesion::{Estado, ObservarSesion, Opencode};
use serde_json::Value;
use std::collections::BTreeSet;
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
        let mut vista = BTreeSet::new();
        let pass = drain(&mut t, &mut vista, &mut || {
            let _ = arriendo.renovar();
        });
        lanzado = pass.last_launched.clone();
        pass.launched()
    };
    tick(&root, trabajar, || {
        let _ = crate::inbox_lanzar::evento_lanzar(&root, None);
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
        relay_engine_base::lanzador::tick::qdir(&self.root)
            .join(relay_engine_base::lanzador::tick::REANUDADOS)
    }

    /// Whether this pedido no longer waits on the dev (shared by the
    /// finished-turn resume and the closed-turn wake): a lens whose
    /// verdict is already written is done, a proven-stopped dev is never
    /// resumed, a live `entrega` row in the gate queue means the dev
    /// already delivered and the gate owns the pedido until its verdict
    /// (the receipt still reads `launched` meanwhile), and
    /// delivered/verified or a final status means the dev already
    /// delivered — the engine's own readers group those, no second list
    /// here.
    fn pedido_ya_no_espera(&self) -> bool {
        if relay_engine::revisores::veredicto_escrito(&self.root, &self.pedido) {
            return true;
        }
        let recibo = relay_log::receipt_at(&self.root, &self.pedido).unwrap_or_default();
        // Relaunched with another session (the delivery was returned and
        // the pedido launched again): this watcher follows the old
        // session, which no longer waits to be woken here — waking it
        // would put two devs in the same worktree. A receipt without a
        // session says nothing about which session waits.
        if let Some(sesion) = recibo
            .get("session")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if !self.sid.is_empty() && sesion != self.sid {
                return true;
            }
        }
        // DETENER-ABORTA-SESION: a proven-stopped dev is never resumed for
        // background work; its shells were stopped with the session.
        if recibo.get("detencion").and_then(Value::as_str) == Some("detenido") {
            return true;
        }
        // A live gate row (`encolado`/`corriendo`) for this pedido: the
        // delivery is queued or running and the turn ended on purpose,
        // so waking the dev would spend its one cut resume and mark on
        // a finished turn. `en_gate` is the single live-row reader, by
        // pedido id: another pedido's row or an already-judged row does
        // not count, and an unreadable queue reads `false` here, which
        // keeps today's resume behavior.
        if !self.pedido.is_empty()
            && relay_engine_base::vida_lecturas::en_gate(
                self.root.parent().unwrap_or(&self.root),
                Some(&self.pedido),
                None,
            )
        {
            return true;
        }
        relay_engine_motor::reconciliar::abierto(&recibo)
            || recibo
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(relay_log::consultas::es_final)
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
        // The worktree process is the general fact, measured with the
        // same rule as after the CLI ends: the harness's auxiliaries
        // never count as the dev's live work. The exact-argv delivery
        // stays because a delivery may run from another cwd.
        relay_engine::recursos::trabajo_in_flight(
            vigilado,
            self.desde,
            &relay_harness::auxiliares::es_auxiliar,
        ) || relay_engine::recursos::delivery_in_flight(&self.pedido, vigilado)
    }
    fn turno_cerrado(&self) -> bool {
        // The store is the fact: its last turn ended (`inactiva`). A busy
        // session (the model is generating) or an unobservable one never
        // reads as closed.
        let Some(o) = self.opencode.as_ref().filter(|_| self.es_opencode()) else {
            return false;
        };
        // Fresh photo, not the one frozen at watch start: after the CLI
        // was ended to wake the session, that snapshot still lists its
        // run, so a resumed turn that dies without writing idle would
        // read busy forever and the one `[bloqueo]` never goes out.
        matches!(o.con_foto_fresca().estado(&self.sid), Ok(Estado::Inactiva))
    }
    fn actividad(&self) -> Option<i64> {
        // After a wake the dev's turn runs in the shared service: the
        // store is its only progress signal (the CLI output is over).
        let o = self.opencode.as_ref().filter(|_| self.es_opencode())?;
        o.ultima_actividad(&self.sid)
    }
    fn ultima_herramienta(&self) -> Option<i64> {
        // After a wake, only a tool part newer than the wake is the dev
        // moving again: the wake's own user message also lands in the
        // store and must not restart the stretch.
        let o = self.opencode.as_ref().filter(|_| self.es_opencode())?;
        o.ultima_herramienta(&self.sid)
    }
    fn pedido_cerrado(&self) -> bool {
        self.pedido_ya_no_espera() || relay_engine::recursos::delivery_in_flight(&self.pedido, 0)
    }
    fn ultimo_texto(&self) -> String {
        let Some(o) = self.opencode.as_ref().filter(|_| self.es_opencode()) else {
            return String::new();
        };
        o.ultimo_texto_asistente(&self.sid).unwrap_or_default()
    }
    fn pedido(&self) -> String {
        self.pedido.clone()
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
        if self.pedido_ya_no_espera() {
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
        if self.pedido_ya_no_espera() {
            return false;
        }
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
        let _ = relay_core::rotation::append_line(
            &self.root.join(relay_log::causa_derivada::LOG_VIGIA),
            &linea.to_string(),
            &relay_core::rotation::MAILBOX_LOG,
        );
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

    /// The closed-turn wake shares the finished-turn guards: a pedido
    /// already delivered/final, proven stopped, or a lens with its
    /// verdict written never wakes; one still in progress does not read
    /// as closed.
    #[test]
    fn un_pedido_entregado_detenido_o_con_veredicto_no_se_despierta() {
        let root = tempfile::tempdir().unwrap();
        let directorio = tempfile::tempdir().unwrap();
        let pedido = "DEV-PRUEBA--20260101000000-1";
        dejar_recibo(root.path(), pedido, "launched");
        assert!(
            !ojos(root.path(), directorio.path(), pedido).pedido_cerrado(),
            "un pedido en curso sí puede despertarse"
        );
        dejar_recibo(root.path(), pedido, "delivered");
        assert!(
            ojos(root.path(), directorio.path(), pedido).pedido_cerrado(),
            "uno entregado ya no espera al dev"
        );
        // Proven stopped, still at `launched`.
        let dir = root.path().join(".lanzar");
        std::fs::write(
            dir.join(format!("{pedido}.delivery")),
            serde_json::json!({"id": pedido, "status": "launched", "detencion": "detenido"})
                .to_string(),
        )
        .unwrap();
        assert!(
            ojos(root.path(), directorio.path(), pedido).pedido_cerrado(),
            "uno detenido nunca se reanuda"
        );
        // A lens pedido with its verdict already written.
        let lente = "REV-DEV-PRUEBA--20260101000000-1--0123456789ab--inverso";
        dejar_recibo(root.path(), lente, "launched");
        let dir = relay_engine::revisores::dir(root.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{lente}.json")),
            r#"{"pedido":"DEV-PRUEBA--20260101000000-1","head_revisado":"abc1234","lente":"inverso","veredicto":"ok","hallazgos":[]}"#,
        )
        .unwrap();
        assert!(
            ojos(root.path(), directorio.path(), lente).pedido_cerrado(),
            "una lente con veredicto escrito no se despierta"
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

    fn dejar_recibo_con_sesion(root: &Path, pedido: &str, sesion: &str) {
        let dir = root.join(".lanzar");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{pedido}.delivery")),
            serde_json::json!({"id": pedido, "status": "launched", "session": sesion}).to_string(),
        )
        .unwrap();
    }

    /// The pedido was returned and relaunched with another session
    /// while this watcher still followed the old one: the pedido no
    /// longer waits on this watcher — it neither wakes nor resumes
    /// the old session (two devs in one worktree). A receipt naming
    /// the watched session, or none at all, still waits.
    #[test]
    fn un_pedido_relanzado_con_otra_sesion_ya_no_espera_a_este_vigia() {
        let root = tempfile::tempdir().unwrap();
        let directorio = tempfile::tempdir().unwrap();
        let pedido = "DEV-PRUEBA--20260101000000-1";
        let mut vigilante = ojos(root.path(), directorio.path(), pedido);
        vigilante.sid = "ses-vieja".into();
        // No session recorded yet: says nothing about who waits.
        dejar_recibo(root.path(), pedido, "launched");
        assert!(
            !vigilante.pedido_cerrado(),
            "sin sesión en el recibo, el pedido sigue esperando a este vigía"
        );
        dejar_recibo_con_sesion(root.path(), pedido, "ses-vieja");
        assert!(
            !vigilante.pedido_cerrado(),
            "la sesión vigente es la vigilada: sí espera"
        );
        dejar_recibo_con_sesion(root.path(), pedido, "ses-nueva");
        assert!(
            vigilante.pedido_cerrado(),
            "relanzado con otra sesión: este vigía ya no despierta ni avisa"
        );
        assert!(
            vigilante.fondo(0).is_empty(),
            "tampoco reanuda trabajo del turno viejo tras el fin"
        );
    }

    fn caja_con_recibo(pedido: &str) -> (tempfile::TempDir, tempfile::TempDir, PathBuf, PathBuf) {
        let gestion = tempfile::tempdir().unwrap();
        let root = gestion.path().join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        dejar_recibo(&root, pedido, "launched");
        let directorio = tempfile::tempdir().unwrap();
        let ruta_directorio = directorio.path().to_path_buf();
        (gestion, directorio, root, ruta_directorio)
    }

    fn dejar_gate(gestion: &Path, filas: &str) {
        let dir = gestion.join(".sesiones");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gate-cola.jsonl"), filas).unwrap();
    }

    fn fila_entrega(request_id: &str, estado: &str) -> String {
        serde_json::json!({
            "id": "G-1", "seq": 1, "tipo": "entrega", "estado": estado,
            "ticket": "DEV-GATEPRUEBA", "request_id": request_id
        })
        .to_string()
    }

    /// A dev that already queued its delivery and ended its turn on
    /// purpose: the receipt still reads `launched`, but the live gate
    /// row owns the pedido, so the watcher neither wakes it nor spends
    /// the one cut mark, queued or running alike.
    #[test]
    fn un_dev_con_entrega_viva_en_gate_no_se_despierta_ni_marca() {
        let pedido = "DEV-GATEPRUEBA--20260101000000-7";
        for estado in ["encolado", "corriendo"] {
            let (gestion, _directorio, root, ruta_directorio) = caja_con_recibo(pedido);
            dejar_gate(
                gestion.path(),
                &format!("{}\n", fila_entrega(pedido, estado)),
            );
            let mut vigilante = ojos(&root, &ruta_directorio, pedido);
            vigilante.sid = "ses-gate".into();
            assert!(
                vigilante.pedido_cerrado(),
                "fila {estado}: la entrega viva en gate ya no espera al dev"
            );
            assert!(
                vigilante.fondo(0).is_empty(),
                "fila {estado}: tampoco reanuda trabajo tras el fin"
            );
            Vigia::nuevo("ses-gate", "DEV-GATEPRUEBA", "PM-x", 60, 30.0, 10.0, false)
                .tras_fin(&mut vigilante, 0);
            assert!(
                !vigilante
                    .ya_reanudado(&relay_engine_base::lanzador::tick::clave_corte("ses-gate")),
                "fila {estado}: sin marca de corte en .reanudados"
            );
        }
    }

    /// Another pedido's live row, or this pedido's row already judged
    /// red, is not a delivery in flight: a truly cut dev still resumes
    /// once and takes the mark, and a second pass does not repeat it.
    #[test]
    fn una_fila_ajena_o_ya_juzgada_no_apaga_el_reanudar_por_corte() {
        let pedido = "DEV-GATEPRUEBA--20260101000000-7";
        let otro = "DEV-OTRAPRUEBA--20260101000000-8";
        for fila in [fila_entrega(otro, "encolado"), fila_entrega(pedido, "rojo")] {
            let (gestion, _directorio, root, ruta_directorio) = caja_con_recibo(pedido);
            dejar_gate(gestion.path(), &format!("{fila}\n"));
            let mut vigilante = ojos(&root, &ruta_directorio, pedido);
            vigilante.sid = "ses-gate".into();
            assert!(
                !vigilante.pedido_cerrado(),
                "sin entrega viva de este pedido, el pedido sigue esperando al dev"
            );
            let mut vigia =
                Vigia::nuevo("ses-gate", "DEV-GATEPRUEBA", "PM-x", 60, 30.0, 10.0, false);
            vigia.tras_fin(&mut vigilante, 0);
            let clave = relay_engine_base::lanzador::tick::clave_corte("ses-gate");
            assert!(
                vigilante.ya_reanudado(&clave),
                "un dev cortado de verdad se reanuda una vez y marca"
            );
            vigia.tras_fin(&mut vigilante, 0);
            let texto = std::fs::read_to_string(vigilante.reanudados()).unwrap_or_default();
            assert_eq!(
                texto.lines().filter(|linea| linea.trim() == clave).count(),
                1,
                "la segunda pasada no vuelve a marcar"
            );
        }
    }

    /// An unreadable gate queue says nothing: today's behavior stands
    /// (the cut turn resumes once and takes the mark).
    #[test]
    fn sin_poder_leer_la_cola_del_gate_se_reanuda_como_hoy() {
        let pedido = "DEV-GATEPRUEBA--20260101000000-7";
        let (gestion, _directorio, root, ruta_directorio) = caja_con_recibo(pedido);
        dejar_gate(gestion.path(), "{no es json\n");
        let mut vigilante = ojos(&root, &ruta_directorio, pedido);
        vigilante.sid = "ses-gate".into();
        assert!(
            !vigilante.pedido_cerrado(),
            "cola ilegible: el pedido sigue esperando al dev, como hoy"
        );
        Vigia::nuevo("ses-gate", "DEV-GATEPRUEBA", "PM-x", 60, 30.0, 10.0, false)
            .tras_fin(&mut vigilante, 0);
        assert!(
            vigilante.ya_reanudado(&relay_engine_base::lanzador::tick::clave_corte("ses-gate")),
            "como hoy: el corte se reanuda y marca"
        );
    }

    /// The store built at watch start freezes the CLI's run: after the
    /// wake ended that CLI, `turno_cerrado` reads state with a fresh
    /// photo, so the resumed turn that dies without writing idle
    /// reads closed (the frozen reader still says busy) and the
    /// watcher's one `[bloqueo]` can go out.
    #[test]
    fn turno_cerrado_lee_con_foto_fresca_tras_cerrar_el_cli() {
        let root = tempfile::tempdir().unwrap();
        let directorio = tempfile::tempdir().unwrap();
        let db_path = root.path().join("opencode.db");
        let titulo = "dev FOTO-FRESCA-PRUEBA-9q7 [DEV-PRUEBA--20260101000000-1]";
        {
            let db = rusqlite::Connection::open(&db_path).unwrap();
            db.execute_batch(
                "create table session_v2 (id text primary key, title text, \
                 time_archived integer, time_busy integer, time_idle integer);",
            )
            .unwrap();
            db.execute(
                "insert into session_v2 (id, title, time_busy, time_idle) \
                 values ('ses-x', ?1, 30000, 20000)",
                [titulo],
            )
            .unwrap();
        }
        let congelada = Opencode::en(&db_path).con_procesos(Some(vec![format!(
            "opencode run --model m --title {titulo} --format json"
        )]));
        assert_eq!(
            congelada.estado("ses-x"),
            Ok(Estado::Ocupada),
            "control: la foto congelada aún lista la corrida del CLI \
             y lee el turno ocupado"
        );
        let mut vigilante = ojos(
            root.path(),
            directorio.path(),
            "DEV-PRUEBA--20260101000000-1",
        );
        vigilante.sid = "ses-x".into();
        vigilante.opencode = Some(congelada);
        assert!(
            vigilante.turno_cerrado(),
            "con foto fresca el turno reanudado muerto sin idle lee cerrado"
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
        std::fs::write(relay_core::fs::ruta_programa_instalado(&skill), "").unwrap();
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
