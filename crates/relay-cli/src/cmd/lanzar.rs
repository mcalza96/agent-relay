//! `relay lanzar`: the launcher consumer and `relay lanzar vigia`, the
//! watcher of one dev.

use crate::args::flag;
use relay_avisos::envio::{enviar, Envio};
use relay_core::entorno::Sistema;
use relay_engine::avisos_real::{asistente, config_de, EntornoReal};
use relay_engine::lanzador::consumo::tick;
use relay_engine::lanzador::encolar::PuertoOpencode;
use relay_engine::lanzador::tick_real::TickReal;
use relay_engine::lanzador::uno::{uno, Resultado};
use relay_engine::lanzador::vigia::{NoInterrumpe, Ojos, Vigia, Vigilado};
use relay_harness::sesion::{interrumpir_opencode, Opencode};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn relay() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"))
}

pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some("vigia") {
        return vigia(&args[1..]);
    }
    const USO: &str = "usage: relay lanzar ROOT [--repo P] | relay lanzar vigia ROOT --sid S --pid N --harness H --ticket T --pedido P --pm PM --salida F";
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
    let trabajar = |arriendo: &mut relay_engine::lanzador::consumo::ArriendoTick| {
        let git = relay_git::arbol::GitCli;
        let mut t = TickReal {
            root: &root,
            gestion: root.parent().unwrap_or(&root).to_path_buf(),
            project: project.clone(),
            relay: Some(&relay),
            git: &git,
            opencode: Opencode::del_entorno(&Sistema),
            candado: None,
            candado_maquina: None,
        };
        let puerto = PuertoOpencode {
            root: root.clone(),
            opencode: Opencode::del_entorno(&Sistema),
        };
        let (vivos, _) = relay_engine::lanzador::uno::Tick::vivos(&mut t);
        relay_engine::lanzador::auto::lanzar_auto(
            &root,
            project.as_deref(),
            Some(&relay),
            vivos,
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
    opencode: Option<Opencode>,
    /// Epoch second the watcher started: only processes born after it are
    /// the dev's own work, not the harness's long-lived helpers.
    desde: u64,
}

/// The nudge after a cut: short, and it says why the turn stopped so the dev
/// resumes instead of repeating work.
const CONTINUAR: &str =
    "Continúa desde donde quedaste: el vigía interrumpió tu turno por inactividad. No repitas lo ya hecho.";

impl OjosReales {
    /// Whether this harness adapter speaks the opencode service (the only
    /// one wired here; an empty name means opencode, the default).
    fn es_opencode(&self) -> bool {
        self.harness.is_empty() || self.harness == "opencode"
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
    fn interrumpir(&mut self) -> Result<(), NoInterrumpe> {
        if !self.es_opencode() {
            return Err(NoInterrumpe::NoSoportado);
        }
        let binario = relay_harness::lanzar_opencode::binario();
        interrumpir_opencode(&binario, &self.sid).map_err(NoInterrumpe::Fallo)
    }
    fn reanudar(&mut self) -> bool {
        if !self.es_opencode() {
            return false;
        }
        let binario = relay_harness::lanzar_opencode::binario();
        relay_harness::sesion::reanudar_opencode(&binario, &self.sid, CONTINUAR).is_ok()
    }
    fn proceso_vivo(&self, vigilado: u32) -> bool {
        // The worktree process is the general fact; the exact-argv delivery
        // stays because a delivery may run from another cwd.
        relay_engine::recursos::trabajo_in_flight(vigilado, self.desde)
            || relay_engine::recursos::delivery_in_flight(&self.pedido, vigilado)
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
        "usage: relay lanzar vigia ROOT --sid S --pid N --harness H --ticket T --pedido P --pm PM --salida F";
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
    let po = relay_engine::avisos_real::buzon_de_rol(&root, "po")
        .unwrap_or_else(|| relay_config::roles::PO_POR_DEFECTO.to_string());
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
        asistente(&root) != po,
        topes.vigia_corte_gracia_s as u64,
    );
    let mut o = OjosReales {
        root: root.clone(),
        salida: Path::new(salida).to_path_buf(),
        sid: sid.into(),
        pm,
        ticket: flag(args, "--ticket").unwrap_or("").into(),
        pedido: flag(args, "--pedido").unwrap_or("").into(),
        harness: flag(args, "--harness").unwrap_or("").into(),
        opencode: Opencode::del_entorno(&Sistema),
        desde: u64::try_from(relay_core::entorno::epoch_now_millis() / 1000).unwrap_or(0),
    };
    v.vigilar(&mut o, &mut Vigilado::nuevo(pid), Duration::from_secs(5));
    v.eof(&mut o);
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
