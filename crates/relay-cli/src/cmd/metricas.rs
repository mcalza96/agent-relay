//! `relay metricas <gestion> [--dias N] [--ahora RFC3339] [--json]`.
//!
//! Honest metrics of a management, read-only; the only write is
//! `observabilidad/METRICAS-<date>.md`. Git and `gh` are the real CLIs here
//! (the derivation takes them as traits); the clock and `$HOME` come from
//! `relay_core::entorno`. `--ahora` fixes the instant for reproducible runs.
#![forbid(unsafe_code)]

use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_git::GitCli;
use relay_harness::fuente_tokens::{claude_root, claude_usage, opencode_messages, UsageRead};
use relay_harness::sesion::Opencode;
use relay_observe::metricas::uso::{m15_uso, UsageSource};
use relay_observe::metricas::{
    despliegue, escribir, fecha::Ts, medir, revisores, supervisor, tabla, Gh,
};
use relay_observe::observar::tokens::{self, FilaMensaje, Puerto};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const RELEASES_REPO: &str = "mcalza96/agent-relay-releases";

/// `gh release list` with a short timeout.
struct GhCli;

impl Gh for GhCli {
    fn releases(&self) -> Option<String> {
        let mut hijo = Command::new("gh")
            .args([
                "release",
                "list",
                "-R",
                RELEASES_REPO,
                "--json",
                "tagName,publishedAt",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut salida = hijo.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut texto = String::new();
            let _ = std::io::Read::read_to_string(&mut salida, &mut texto);
            let _ = tx.send(texto);
        });
        let Ok(texto) = rx.recv_timeout(Duration::from_secs(5)) else {
            let _ = hijo.kill();
            return None;
        };
        hijo.wait().ok()?.success().then_some(texto)
    }
}

/// The token port behind the harness adapter (METRICAS-POR-PR): per-session
/// window totals come from one bounded `json_extract` aggregate query each
/// (exact, read-only; only matching rows ever leave SQLite), so m4 reads
/// per-session totals instead of the full history. Window model names come
/// from one bounded `DISTINCT` query each, for the `sin tarifa` list. A
/// missing or unreadable store reads as no data (the measure says `sin
/// dato`, it never estimates). Sessions of another harness are refused
/// here too: the core names them.
pub(crate) struct PuertoTokens {
    pub(crate) tienda: Option<Opencode>,
}

impl Puerto for PuertoTokens {
    fn totales(&self, sid: &str) -> Option<tokens::Totales> {
        let t = self.tienda.as_ref()?.totales_sesion(sid)?;
        Some(tokens::Totales {
            entrada: t.get("entrada").and_then(Value::as_i64)?,
            cache: t.get("cache").and_then(Value::as_i64)?,
            salida: t.get("salida").and_then(Value::as_i64)?,
        })
    }

    fn totales_ventana(&self, sid: &str, desde_s: f64, hasta_s: f64) -> Option<(i64, i64, i64)> {
        let tienda = self.tienda.as_ref()?;
        #[allow(clippy::cast_possible_truncation)]
        let (desde_ms, hasta_ms) = ((desde_s * 1000.0) as i64, (hasta_s * 1000.0) as i64);
        relay_harness::fuente_tokens::suma_ventana(tienda.ruta(), sid, desde_ms, hasta_ms)
    }

    fn modelos_ventana(&self, sid: &str, desde_s: f64, hasta_s: f64) -> Vec<String> {
        let Some(tienda) = self.tienda.as_ref() else {
            return Vec::new();
        };
        #[allow(clippy::cast_possible_truncation)]
        let (desde_ms, hasta_ms) = ((desde_s * 1000.0) as i64, (hasta_s * 1000.0) as i64);
        relay_harness::fuente_tokens::modelos_ventana(tienda.ruta(), sid, desde_ms, hasta_ms)
    }

    fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
        let Some(tienda) = self.tienda.as_ref() else {
            return Vec::new();
        };
        opencode_messages(tienda.ruta(), sid, desde_s.map(|s| (s * 1000.0) as i64))
            .into_iter()
            .map(|m| FilaMensaje {
                id: m.id,
                ts: m.ts,
                sesion: m.session,
                modelo: m.model,
                entrada: m.input,
                cache: m.cache,
                salida: m.output,
            })
            .collect()
    }

    /// Turn summary of `sid` straight from the opencode store
    /// (`session`/`message` or the `session_message` mirror, whichever holds
    /// the session): turns, first/last context and tool calls per turn.
    fn resumen_turnos(&self, sid: &str) -> Option<tokens::ResumenTurnos> {
        let detalle = self.tienda.as_ref()?.detalle(sid).ok()?;
        Some(tokens::ResumenTurnos {
            turnos: detalle.turnos.len(),
            contexto_inicial: detalle.turnos.first().and_then(|t| t.contexto),
            contexto_final: detalle.turnos.last().and_then(|t| t.contexto),
            llamadas: detalle.turnos.iter().map(|t| t.herramientas.len()).sum(),
        })
    }

    fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
        false
    }
}

/// Claude Code usage of the management's repository (METRICAS-TOKENS-CLAUDE):
/// the transcripts under the Claude root, read-only. Opencode can answer
/// the same [`UsageSource`] later from its store.
pub(crate) struct ClaudeUsage {
    pub(crate) root: Option<PathBuf>,
    pub(crate) repo: Option<PathBuf>,
}

impl UsageSource for ClaudeUsage {
    fn harness(&self) -> &str {
        "claude"
    }

    fn read(&self, start_s: f64, end_s: f64) -> UsageRead {
        match (&self.root, &self.repo) {
            (Some(root), Some(repo)) => claude_usage(root, repo, start_s, end_s),
            _ => UsageRead::default(),
        }
    }
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let Some(gestion) = crate::args::posicional(args, &["--dias", "--ahora"]) else {
        return crate::salida::uso(
            "uso: relay metricas <gestion> [--dias N] [--ahora RFC3339] [--json]",
        );
    };
    let Some(gestion) = Path::new(&gestion)
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
    else {
        eprintln!("metricas: no existe la gestión {gestion}");
        return 2;
    };
    let dias = match crate::args::tomar_o_igual(args, "--dias") {
        None => 7,
        Some(t) => match t.parse::<i64>() {
            Ok(d) if d > 0 => d,
            _ => {
                eprintln!("metricas: --dias debe ser positivo");
                return 2;
            }
        },
    };
    let ahora = match crate::args::tomar_o_igual(args, "--ahora") {
        Some(t) => Ts::parse(&t),
        None => Ts::parse(Sistema.ahora().as_str()),
    };
    let Some(ahora) = ahora else {
        eprintln!("metricas: --ahora no es una fecha");
        return 2;
    };
    let skill: Option<PathBuf> = Sistema
        .var("HOME")
        .map(|h| Path::new(&h).join(".agent-relay").join("skill"));
    let puerto = PuertoTokens {
        tienda: Opencode::del_entorno(&Sistema),
    };
    let lector = despliegue::LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let tiempos = relay_core::entorno::agent_relay_dir();
    let mut informe = medir(
        &gestion,
        dias,
        ahora,
        &GitCli,
        &GhCli,
        skill.as_deref(),
        Some(lector),
        tiempos.as_deref(),
    );
    let claude = ClaudeUsage {
        root: claude_root(&Sistema),
        repo: informe.repo.clone(),
    };
    informe.medidas.extend(m15_uso(&claude, &informe.ventana));
    let destino = match escribir(&informe) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("metricas: no se pudo escribir el informe: {e}");
            return 1;
        }
    };
    // REVISORES-MEDIDOS: the lenses against the human returns, over the last
    // N comparable heads (not the day window), from the event log only.
    let revisores =
        revisores::measures(&revisores::Fuente::leer(&gestion, informe.repo.as_deref()));
    // VIGIA-SUPERVISOR: the supervisor's path, from the event log and the
    // send-key store only.
    let supervisor =
        supervisor::measures(&supervisor::Fuente::leer(&gestion, informe.repo.as_deref()));
    if args.iter().any(|a| a == "--json") {
        let mut j = informe.json();
        j["escrito"] = destino.display().to_string().into();
        j["revisores"] = revisores.iter().map(|m| m.json()).collect::<Value>();
        j["supervisor"] = supervisor.iter().map(|m| m.json()).collect::<Value>();
        println!("{j}");
        return 0;
    }
    println!("# Métricas sinceras — {}", informe.ventana.fin.fecha());
    println!("Comando: `{}`", informe.comando);
    println!("Ventana: {}", informe.ventana.texto());
    println!("Repo: `{}`", informe.repo_texto());
    println!();
    println!("{}", informe.tabla());
    println!();
    println!("{}", informe.linea.render());
    println!();
    println!("{}", informe.perdidas.render());
    println!();
    println!("{}", tabla(&revisores));
    println!();
    println!("{}", tabla(&supervisor));
    println!();
    println!("escrito: {}", destino.display());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn management_is_the_first_bare_word_not_a_flag_value() {
        assert_eq!(
            crate::args::posicional(&a(&["--dias", "3", "/g"]), &["--dias", "--ahora"]).as_deref(),
            Some("/g")
        );
        assert_eq!(
            crate::args::posicional(&a(&["/g", "--json"]), &["--dias", "--ahora"]).as_deref(),
            Some("/g")
        );
        assert_eq!(
            crate::args::posicional(&a(&["--dias=3"]), &["--dias", "--ahora"]),
            None
        );
        assert_eq!(
            crate::args::tomar_o_igual(&a(&["/g", "--dias=3"]), "--dias").as_deref(),
            Some("3")
        );
        assert_eq!(
            crate::args::tomar_o_igual(&a(&["/g", "--dias", "5"]), "--dias").as_deref(),
            Some("5")
        );
    }

    #[test]
    fn bad_arguments_exit_2_without_touching_anything() {
        assert_eq!(run(&a(&[])), 2);
        assert_eq!(run(&a(&["/no/such/management"])), 2);
        let dir = std::env::temp_dir();
        let g = dir.display().to_string();
        assert_eq!(run(&a(&[&g, "--dias", "0"])), 2);
        assert_eq!(run(&a(&[&g, "--ahora", "ayer"])), 2);
    }

    /// The harness adapter reads the sample opencode store read-only:
    /// known sessions answer their row totals, unknown ones answer `None`
    /// (the measure then says `sin dato`, it never estimates).
    #[test]
    fn the_port_reads_totals_from_the_sample_store() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("opencode.db");
        crate::despertar_fixture::sembrar_opencode(&db);
        let puerto = PuertoTokens {
            tienda: Some(Opencode::en(&db)),
        };
        assert_eq!(
            puerto.totales("ses_1"),
            Some(tokens::Totales {
                entrada: 10,
                cache: 20,
                salida: 30,
            })
        );
        assert_eq!(puerto.totales("ses-otra"), None);
        let vacio = PuertoTokens { tienda: None };
        assert_eq!(vacio.totales("ses_1"), None);
        // Rotation never fires from the metrics port.
        let mut puerto = puerto;
        assert!(!puerto.relevar("PM-x", "ses_1", 999_999));
    }

    /// TURNOS-AGRUPADOS: the same port answers turn summaries from the
    /// same store (turns, first/last context, tool calls per turn), never
    /// from the agent. A known session without turn rows answers `Some`
    /// with zero turns; an unknown one answers `None`.
    #[test]
    fn the_port_reads_turn_summaries_from_the_sample_store() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("opencode.db");
        {
            let base = rusqlite::Connection::open(&db).expect("db");
            base.execute_batch(
                "CREATE TABLE session (id TEXT PRIMARY KEY); \
                 INSERT INTO session VALUES ('ses_t'); \
                 CREATE TABLE message (id TEXT, session_id TEXT, time_created INTEGER, \
                 time_updated INTEGER, data TEXT); \
                 INSERT INTO message VALUES ('m1', 'ses_t', 1000, 1100, \
                 '{\"role\":\"assistant\",\"tokens\":{\"total\":16000}}'); \
                 INSERT INTO message VALUES ('m2', 'ses_t', 2000, 2100, \
                 '{\"role\":\"assistant\",\"tokens\":{\"total\":98000}}');",
            )
            .expect("semilla");
        }
        let puerto = PuertoTokens {
            tienda: Some(Opencode::en(&db)),
        };
        assert_eq!(
            puerto.resumen_turnos("ses_t"),
            Some(tokens::ResumenTurnos {
                turnos: 2,
                contexto_inicial: Some(16_000),
                contexto_final: Some(98_000),
                llamadas: 0,
            })
        );
        assert_eq!(puerto.resumen_turnos("ses-otra"), None);
        let vacio = PuertoTokens { tienda: None };
        assert_eq!(vacio.resumen_turnos("ses_t"), None);
    }
}
