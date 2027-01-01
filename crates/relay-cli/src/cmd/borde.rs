//! `relay borde <inbox> --sesion <sid> --estado idle|working|waiting
//! [--pid <pid>] [--fallo <error>]`: the inactivity edge of a session and the one channel an
//! agent reports its own state through, harness-agnostic.
//!
//! A wake that found the session busy (or a recent wake window) leaves its
//! mail pending; the edge is the event that retries it, with no clock. In
//! `idle` this runs one wake pass for every mailbox bound to the session,
//! without the start confirmation (a hook never waits). `working` changes
//! nothing: the wake on mail arrival already left the pending mark. Each
//! adapter calls it from the idle event its `adapter.toml` declares as
//! `evento_inactivo`; the core names no harness.
//!
//! ESTADO-POR-HOOKS: every call is also a fact. The state, the reporting
//! agent process (`--pid`, with its start time read here) and the time land
//! in `estado_agente` of `eventos.db`; the engine's liveness owner
//! (`reacciones::viveza_de`) reads it before any harness store or process
//! scan, and only while that same process runs.
//!
//! `--fallo` says the turn ended in an error instead of a reply. A session
//! nobody watches does not go on by itself after that, so if it is a dev
//! still working its order falls and the supervisor hears the harness's own
//! words, now: its process may stay up for hours and no later pass asks.
//!
//! SPOOL: when the store cannot take the fact, the line waits in
//! `.relay/spool/<sesion>.jsonl` and the next successful call (or the motor
//! pass) replays it in order; the hook always exits zero.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::despertar;

/// Exact usage of the command.
pub const USO: &str =
    "uso: relay borde <inbox> --sesion <sid> --estado idle|working|waiting|ended [--pid <pid>] [--fallo <error>]";

/// State the adapter reports for the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    /// The session is inactive: pending mail may be delivered.
    Idle,
    /// The session is working: nothing is delivered.
    Working,
    /// The session waits on its user (a permission, a question): nothing
    /// is delivered either.
    Waiting,
    /// The session is over (ESTADO-POR-HOOKS-OPENCODE): a terminal fact,
    /// trusted without its process.
    Ended,
}

impl Estado {
    /// The word the hook passed, as the fact stores it.
    #[must_use]
    pub fn nombre(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Ended => "ended",
        }
    }
}

/// One parsed call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub inbox: PathBuf,
    pub sesion: String,
    pub estado: Estado,
    /// The reporting agent process, when the hook named it.
    pub pid: Option<u32>,
    /// The error that ended the turn, when it did not end in a reply.
    pub fallo: Option<String>,
}

fn parsear(args: &[String]) -> Result<Args, String> {
    let sesion = crate::args::tomar_validado(args, "--sesion")?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "--sesion requiere un valor".to_string())?;
    let estado = match crate::args::tomar_validado(args, "--estado")?.as_deref() {
        Some("idle") => Estado::Idle,
        Some("working") => Estado::Working,
        Some("waiting") => Estado::Waiting,
        Some("ended") => Estado::Ended,
        Some(otro) => {
            return Err(format!(
                "estado desconocido {otro:?}: usa idle|working|waiting|ended"
            ))
        }
        None => return Err("--estado requiere un valor (idle|working|waiting|ended)".to_string()),
    };
    let pid = match crate::args::tomar_validado(args, "--pid")? {
        Some(p) => Some(
            p.parse::<u32>()
                .ok()
                .filter(|p| *p > 1)
                .ok_or_else(|| format!("--pid inválido {p:?}"))?,
        ),
        None => None,
    };
    let fallo = crate::args::tomar_validado(args, "--fallo")?.filter(|f| !f.trim().is_empty());
    let root = crate::args::posicional(args, &["--sesion", "--estado", "--pid", "--fallo"])
        .ok_or_else(|| "falta <inbox>".to_string())?;
    let inbox = relay_core::inbox::require_inbox_arg(Some(&root), USO)?;
    Ok(Args {
        inbox,
        sesion,
        estado,
        pid,
        fallo,
    })
}

/// Stores the report of `sesion` as a fact. The start time of `pid` is
/// read now, while the hook's parent runs: without it the report cannot
/// name its process and the reader will not trust it. Best effort: a hook
/// never fails its turn over the store.
pub fn reportar(inbox: &Path, sesion: &str, estado: Estado, pid: Option<u32>) {
    let proceso = pid.and_then(|p| relay_core::proceso::inicio(p).map(|i| (p, i)));
    let ts = relay_core::tiempo::ahora_iso();
    // SPOOL: when the store cannot take the report, the line waits on disk
    // and the next successful call (or the motor pass) replays it in order.
    if let Err(e) = relay_log::estado_agente::anotar(inbox, sesion, estado.nombre(), proceso, &ts) {
        eprintln!("[aviso] borde: the report of {sesion} was not stored ({e})");
    }
}

/// The dev of `sesion`, if it was still working, falls with `error`: one
/// line per order. Any other session (the supervisor's, a delivered dev's)
/// has no order to fall and answers nothing.
fn caer(inbox: &Path, sesion: &str, error: &str) -> Vec<String> {
    let relay = relay_core::entorno::exe_actual();
    relay_engine_entrega::lanzador::reap::cosechar(inbox, relay.as_deref(), &|s| {
        (s == sesion).then(|| error.to_string())
    })
    .into_iter()
    .map(|m| format!("borde: {} fell: {}", m.id, m.error))
    .collect()
}

/// Mailboxes the registry binds to `sesion`, sorted. A binding whose
/// creation is still pending is not one yet (the wake would find nobody).
fn buzones_de_sesion(inbox: &Path, sesion: &str) -> Vec<String> {
    let Ok(texto) = std::fs::read_to_string(inbox.join(".pm-sessions.json")) else {
        return Vec::new();
    };
    let Ok(mapa) = serde_json::from_str::<Map<String, Value>>(&texto) else {
        return Vec::new();
    };
    let mut buzones: Vec<String> = mapa
        .into_iter()
        .filter(|(_, e)| {
            e.get("id").and_then(Value::as_str) == Some(sesion)
                && !e
                    .get("creating")
                    .is_some_and(|v| !v.is_null() && v != false)
        })
        .map(|(buzon, _)| buzon)
        .collect();
    buzones.sort();
    buzones
}

/// Runs the edge for one session and returns one line per mailbox.
///
/// `idle` runs the wake pass of `despertar` (the same nucleus) for each
/// mailbox of the session, under the same per-mailbox lock as any wake.
/// `working` only reports: the pending mark was already left by the wake.
pub fn borde(inbox: &Path, sesion: &str, estado: Estado) -> Vec<String> {
    if estado != Estado::Idle {
        return vec![format!("borde: {} {sesion}", estado.nombre())];
    }
    let buzones = buzones_de_sesion(inbox, sesion);
    if buzones.is_empty() {
        return vec![format!("borde: no mailbox for {sesion}")];
    }
    let gestion = inbox
        .parent()
        .map_or_else(|| inbox.to_path_buf(), Path::to_path_buf);
    let mut lineas = Vec::new();
    for buzon in buzones {
        if despertar::pausa_niega(inbox, &gestion, &buzon) {
            lineas.push(format!("borde: {buzon} pausa"));
            continue;
        }
        let Some(candado) = despertar::en_curso(inbox, &buzon) else {
            lineas.push(format!("borde: {buzon} wake in progress"));
            continue;
        };
        let linea = despertar::despertar_sin_confirmar(inbox, &buzon);
        drop(candado);
        lineas.push(format!("borde: {buzon} {linea}"));
    }
    lineas
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let a = match parsear(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n{USO}");
            return 2;
        }
    };
    reportar(&a.inbox, &a.sesion, a.estado, a.pid);
    if let Some(error) = a.fallo.as_deref() {
        for linea in caer(&a.inbox, &a.sesion, error) {
            println!("{linea}");
        }
    }
    for linea in borde(&a.inbox, &a.sesion, a.estado) {
        println!("{linea}");
    }
    0
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn inbox(texto_registro: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".relay")).expect("dirs");
        relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("eventos.db");
        std::fs::write(inbox.join(".pm-sessions.json"), texto_registro).expect("registro");
        dir
    }

    #[test]
    fn the_mailboxes_of_a_session_are_one_source_and_skip_creating() {
        let dir = inbox(
            r#"{"PM-a":{"id":"ses-1"},"PM-b":{"id":"ses-2"},"PM-c":{"id":"ses-1","creating":true}}"#,
        );
        assert_eq!(
            buzones_de_sesion(&dir.path().join("inbox"), "ses-1"),
            vec!["PM-a".to_string()]
        );
        assert!(buzones_de_sesion(&dir.path().join("inbox"), "ses-x").is_empty());
    }

    #[test]
    fn working_is_a_no_op_and_an_unknown_session_wakes_nobody() {
        let dir = inbox(r#"{"PM-a":{"id":"ses-1"}}"#);
        let raiz = dir.path().join("inbox");
        assert_eq!(
            borde(&raiz, "ses-1", Estado::Working),
            vec!["borde: working ses-1".to_string()]
        );
        assert_eq!(
            borde(&raiz, "ses-x", Estado::Idle),
            vec!["borde: no mailbox for ses-x".to_string()]
        );
    }

    #[test]
    fn flags_are_validated_before_touching_the_inbox() {
        let v = |xs: &[&str]| xs.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert!(parsear(&v(&["/x", "--sesion", "s"])).is_err());
        assert!(parsear(&v(&["/x", "--sesion", "s", "--estado", "otro"])).is_err());
        assert!(parsear(&v(&["--sesion", "s", "--estado", "idle"])).is_err());
        assert!(parsear(&v(&[
            "/x", "--sesion", "s", "--estado", "idle", "--pid", "1"
        ]))
        .is_err());
        assert!(parsear(&v(&[
            "/x", "--sesion", "s", "--estado", "idle", "--pid", "x"
        ]))
        .is_err());
    }

    #[test]
    fn a_report_is_a_fact_naming_its_process() {
        let dir = inbox(r#"{"PM-a":{"id":"ses-1"}}"#);
        let raiz = dir.path().join("inbox");
        let yo = std::process::id();
        reportar(&raiz, "ses-1", Estado::Working, Some(yo));
        reportar(&raiz, "ses-2", Estado::Waiting, None);
        reportar(&raiz, "ses-3", Estado::Ended, Some(yo));
        let base = relay_log::conectar(&relay_log::ruta_db(&raiz)).expect("store");
        let r = relay_log::estado_agente::todos(&base);
        assert_eq!(r["ses-1"].estado, "working");
        assert_eq!(r["ses-1"].proceso.map(|p| p.0), Some(yo));
        assert_eq!(r["ses-2"].estado, "waiting");
        assert_eq!(r["ses-2"].proceso, None);
        assert_eq!(r["ses-3"].estado, "ended");
        assert_eq!(
            borde(&raiz, "ses-1", Estado::Waiting),
            vec!["borde: waiting ses-1".to_string()]
        );
        assert_eq!(
            borde(&raiz, "ses-1", Estado::Ended),
            vec!["borde: ended ses-1".to_string()]
        );
    }

    /// A registered order of `sesion`, held and still working: the state a
    /// dev is in when its harness gives up on the turn.
    fn working_order(raiz: &Path, ticket: &str, sesion: &str) -> String {
        let id = format!("{ticket}--1");
        let recibo = serde_json::json!({
            "id": id, "ticket": ticket, "session": sesion, "status": "lanzado",
            "project": raiz, "branch": format!("dev/{id}"), "retenido": "owner first",
        });
        let cola = raiz.join(".lanzar");
        std::fs::create_dir_all(&cola).expect("queue");
        std::fs::write(cola.join(format!("{id}.delivery")), recibo.to_string()).expect("receipt");
        // Any first write imports the file into the store.
        let cambio = relay_request::recibo_escritor::Cambio {
            datos: [("title".to_string(), Value::from("dev"))]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        relay_request::recibo_escritor::actualizar(raiz, &id, &cambio, "test").expect("stored");
        id
    }

    fn status_of(raiz: &Path, id: &str) -> String {
        relay_log::proyectar_recibo::receipt_at(raiz, id).expect("receipt")["status"]
            .as_str()
            .expect("status")
            .to_string()
    }

    fn supervisor_mail(raiz: &Path) -> Vec<String> {
        relay_notify::mailbox::Mailbox::new(raiz, "PO")
            .and_then(|m| m.messages())
            .map(|ms| ms.into_iter().map(|m| m.text).collect())
            .unwrap_or_default()
    }

    fn call(raiz: &Path, sesion: &str, fallo: Option<&str>) -> i32 {
        let pid = std::process::id().to_string();
        let raiz = raiz.to_string_lossy();
        let mut args = vec![
            &*raiz, "--sesion", sesion, "--estado", "idle", "--pid", &pid,
        ];
        if let Some(f) = fallo {
            args.extend(["--fallo", f]);
        }
        run(&args.into_iter().map(str::to_string).collect::<Vec<_>>())
    }

    /// The process of the session stays up after the failed turn and the
    /// order is held: neither hides the failure. A plain `idle` (a turn that
    /// ended in a reply) fells nobody, nor does a failure of a session
    /// without a working order.
    #[test]
    fn a_failed_turn_fells_the_working_order_at_once_and_tells_the_supervisor() {
        let dir = inbox("{}");
        let raiz = dir.path().join("inbox");
        std::fs::create_dir_all(raiz.join(".agent-relay")).expect("config");
        std::fs::write(
            raiz.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PO\"\n",
        )
        .expect("config");
        let id = working_order(&raiz, "T-1", "ses-1");
        let otra = working_order(&raiz, "T-2", "ses-2");

        assert_eq!(call(&raiz, "ses-1", None), 0);
        assert_eq!(call(&raiz, "ses-supervisor", Some("rate_limit")), 0);
        assert_eq!(status_of(&raiz, &id), "lanzado");
        assert!(supervisor_mail(&raiz).is_empty());

        assert_eq!(call(&raiz, "ses-1", Some("Autocompact is thrashing")), 0);
        assert_eq!(status_of(&raiz, &id), "sin_entrega");
        let recibo = relay_log::proyectar_recibo::receipt_at(&raiz, &id).expect("receipt");
        assert_eq!(recibo["motivo"], "Autocompact is thrashing");
        assert_eq!(status_of(&raiz, &otra), "lanzado");
        let correo = supervisor_mail(&raiz);
        assert_eq!(correo.len(), 1, "{correo:?}");
        assert!(
            correo[0].contains("[bloqueo] T-1 dev ses-1")
                && correo[0].contains("Autocompact is thrashing"),
            "{correo:?}"
        );

        // The same failure reported again is not news.
        assert_eq!(call(&raiz, "ses-1", Some("Autocompact is thrashing")), 0);
        assert_eq!(supervisor_mail(&raiz).len(), 1);
    }
}
