//! The real world of a system notice (RUST-66 B): ports `ruteo._destinos`,
//! `_pedido`, `_buzon_firma`, `_ventana`, `al_dueno.asistente` and the wake
//! of `proyectos.suelto("despertar")` for [`relay_avisos::envio::enviar`].
//! The roles come from the config found walking up from the inbox (the
//! inbox lives in `<gestion>/inbox`, the config one level up), never above
//! the git root that holds it.

use relay_avisos::envio::Entorno;
use relay_avisos::ruteo;
use relay_config::{buzon_de_rol_en, po_con_accion, proyecto, ProyectoConfig};
use relay_core::Reloj;
use relay_request::recibos;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The config that governs `desde`: the first folder up with one, without
/// leaving its git checkout; empty when none declares it.
#[must_use]
pub fn config_de(desde: &Path) -> ProyectoConfig {
    let mut d = desde.to_path_buf();
    loop {
        let declara = d.join(".agent-relay").is_dir() || d.join(".scrum.toml").is_file();
        if declara {
            if let Ok(c) = proyecto::leer(&d) {
                return c;
            }
        }
        if d.join(".git").exists() || !d.pop() {
            return ProyectoConfig::vacia();
        }
    }
}

/// The owner's assistant: `asistente_dueno`, else the declared PO mailbox
/// (the single resolver fills the historic one when nothing is declared).
#[must_use]
pub fn asistente(root: &Path) -> String {
    let mut d = root.to_path_buf();
    loop {
        let c = config_de(&d);
        if let Some(a) = c.asistente_dueno.clone().filter(|a| !a.is_empty()) {
            return a;
        }
        if d.join(".git").exists() || !d.pop() {
            break;
        }
    }
    buzon_de_rol_en(root, "po").unwrap_or_default()
}

/// The receipt of the request the notice is about: by ticket, else by PR.
/// Review requests share the queue and carry the ticket, but they are not
/// the request: they never answer for it (their id could sort first).
fn pedido(root: &Path, ticket: Option<&str>, pr: Option<u64>) -> Value {
    let todos: Vec<(String, Value)> = relay_log::receipts_at(root)
        .into_iter()
        .filter(|(_, d)| !crate::revisores::es_entrada(d))
        .collect();
    if let Some(t) = ticket {
        if let Some(d) = todos.iter().find_map(|(id, d)| {
            (id == t || d.get("ticket").and_then(Value::as_str) == Some(t)).then_some(d)
        }) {
            return d.clone();
        }
    }
    if let Some(pr) = pr {
        let ids = recibos::pedidos_de_pr(root, pr);
        if let Some(d) = todos
            .iter()
            .find_map(|(id, d)| ids.contains(id).then_some(d))
        {
            return d.clone();
        }
    }
    Value::Null
}

/// Mailboxes of the roles that sign this PR under the policy in force.
fn buzon_firma(root: &Path, pedido: &Value, pr: Option<u64>) -> Vec<String> {
    let Some(project) = pedido.get("project").and_then(Value::as_str) else {
        return Vec::new();
    };
    let ui = pr.is_none_or(|pr| {
        crate::firma_nativa::ui_de_pr(root, pr, &relay_git::arbol::GitCli) != Ok(Some(false))
    });
    let Ok(cfg) = proyecto::leer(Path::new(project)) else {
        return Vec::new();
    };
    let configuradas =
        (ui && !cfg.merge_autoriza.is_empty()).then_some(cfg.merge_autoriza.as_slice());
    crate::firmar::politica(ui, configuradas)
        .unwrap_or_default()
        .iter()
        .filter_map(|rol| buzon_de_rol_en(root, rol))
        .collect()
}

/// The real notice world of an inbox.
pub struct EntornoReal {
    pub root: PathBuf,
    /// The `relay` binary that wakes a mailbox; `None` wakes nobody.
    pub relay: Option<PathBuf>,
}

impl Entorno for EntornoReal {
    fn destinos(&self, clase: &str, ticket: Option<&str>, pr: Option<u64>) -> Vec<String> {
        let Ok(c) = ruteo::validar_clase(clase) else {
            return Vec::new();
        };
        match c.rol() {
            "al-dueno" => vec![self.asistente()],
            "pm" => pedido(&self.root, ticket, pr)
                .get("pm")
                .and_then(Value::as_str)
                .filter(|b| !b.is_empty())
                .map(|b| vec![b.to_string()])
                .unwrap_or_default(),
            "firma" => buzon_firma(&self.root, &pedido(&self.root, ticket, pr), pr),
            rol => buzon_de_rol_en(&self.root, rol).into_iter().collect(),
        }
    }

    fn asistente(&self) -> String {
        asistente(&self.root)
    }

    /// The supervisor is the role that merges (`[roles] mergear`), else the
    /// project's PO: the same resolver the engine escalates to.
    fn supervisor(&self) -> Option<String> {
        Some(po_con_accion(&self.root, "mergear"))
    }

    fn ventana_s(&self) -> f64 {
        config_de(&self.root).topes.aviso_ventana_s
    }

    fn epoch(&self) -> f64 {
        relay_core::entorno::epoch_now()
    }

    /// `store.py::FMT`, like `relay inbox send`.
    fn cuando(&self) -> String {
        let iso = relay_core::Sistema.ahora().as_str().to_string();
        iso.get(..16)
            .map_or(iso.clone(), |m| format!("{} +0000", m.replace('T', " ")))
    }

    /// `relay despertar <root> <buzon>`, detached; nothing under the suite.
    fn despertar(&self, buzon: &str) {
        if let Some(exe) = &self.relay {
            despertar_buzon(exe, &self.root, buzon);
        }
    }
}

/// Wakes the session of `buzon` with `relay despertar` (detached, own
/// process group): the one wake every engine writer shares.
pub fn despertar_buzon(exe: &Path, root: &Path, buzon: &str) {
    if relay_core::entorno::en_suite() {
        return;
    }
    let mut mando = std::process::Command::new(exe);
    mando
        .arg("despertar")
        .arg(root)
        .arg(buzon)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _ = relay_core::proceso::soltar(&mut mando);
}

/// Life of the supervisor session, as ESTADO-POR-HOOKS reports it: the
/// latest session registered for the supervisor mailbox (the same
/// `po_con_accion("mergear")` the engine escalates to) is looked up in
/// `estado_agente`. A terminal `ended` report is `Terminada`; another report
/// counts only while the process it named still runs; a report that names no
/// process falls back to the harness process the mailbox registry keeps
/// (`.pm-sessions.json`) before concluding `NoVerificable`.
#[must_use]
pub fn vida_supervisor(raiz: &Path) -> relay_avisos::compromiso::VidaSupervisor {
    use relay_avisos::compromiso::VidaSupervisor;
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(raiz)) else {
        return VidaSupervisor::NoVerificable;
    };
    let supervisor = po_con_accion(raiz, "mergear");
    let sesiones = relay_log::consultas::sesiones(&base).unwrap_or_default();
    let sesion = sesiones
        .iter()
        .filter(|fila| fila.get("buzon").and_then(Value::as_str) == Some(supervisor.as_str()))
        .max_by_key(|fila| fila.get("ts").and_then(Value::as_str).unwrap_or(""))
        .and_then(|fila| fila.get("sesion").and_then(Value::as_str))
        .map(str::to_string);
    let reporte = sesion.and_then(|s| relay_log::estado_agente::todos(&base).get(&s).cloned());
    match reporte {
        Some(r) if r.estado == "ended" => VidaSupervisor::Terminada,
        Some(r) => match r.proceso {
            Some((pid, inicio)) if relay_core::proceso::sigue(pid, inicio) => VidaSupervisor::Viva,
            Some(_) => VidaSupervisor::NoVerificable,
            None => por_registro(raiz, &supervisor),
        },
        None => por_registro(raiz, &supervisor),
    }
}

/// Life the mailbox registry still proves when the hook report named no
/// process: the harness process stored for `buzon`, if it runs.
fn por_registro(raiz: &Path, buzon: &str) -> relay_avisos::compromiso::VidaSupervisor {
    use relay_avisos::compromiso::VidaSupervisor;
    if proceso_registrado(raiz, buzon) {
        VidaSupervisor::Viva
    } else {
        VidaSupervisor::NoVerificable
    }
}

/// Whether `.pm-sessions.json` records a process for `buzon` that still runs
/// (`pid` plus its start time, the token [`relay_core::proceso::sigue`]
/// checks).
fn proceso_registrado(raiz: &Path, buzon: &str) -> bool {
    let Ok(registro) = relay_harness::sesiones::load(raiz) else {
        return false;
    };
    let Some(proceso) = registro.get(buzon).and_then(|e| e.get("proceso")) else {
        return false;
    };
    let pid = proceso
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok());
    let inicio = proceso.get("inicio").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    });
    matches!((pid, inicio), (Some(pid), Some(inicio)) if relay_core::proceso::sigue(pid, inicio))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use relay_avisos::compromiso::VidaSupervisor;

    /// VIGIA-SUPERVISOR: the supervisor's life is the hook report of the
    /// session registered for the mailbox the engine escalates to, and the
    /// mailbox's own registered process answers when the report names none.
    #[test]
    fn supervisor_life_comes_from_the_hook_report_of_its_session() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".agent-relay")).unwrap();
        std::fs::write(
            inbox.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PO\"\n",
        )
        .unwrap();
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let ts = "2026-12-20 00:00 +0000";
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::NoVerificable,
            "no session, no life"
        );
        relay_log::sesiones::registrar(&base, "po", "h", Some("PO"), "claude", "ses-po", ts)
            .unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::NoVerificable,
            "a session without a report proves nothing"
        );
        // The registry keeps the harness process of the mailbox: an idle
        // report that names no process still finds the supervisor alive.
        let pid = std::process::id();
        let inicio = relay_core::proceso::inicio(pid).unwrap();
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            serde_json::json!({"PO": {"proceso": {"pid": pid, "inicio": inicio.to_string()}}})
                .to_string(),
        )
        .unwrap();
        relay_log::estado_agente::reportar(&base, "ses-po", "idle", None, ts).unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::Viva,
            "the registered mailbox process lives"
        );
        relay_log::estado_agente::reportar(&base, "ses-po", "ended", None, ts).unwrap();
        assert_eq!(vida_supervisor(&inbox), VidaSupervisor::Terminada);
        relay_log::estado_agente::reportar(&base, "ses-po", "working", Some((pid, inicio)), ts)
            .unwrap();
        assert_eq!(vida_supervisor(&inbox), VidaSupervisor::Viva);
        relay_log::estado_agente::reportar(
            &base,
            "ses-po",
            "working",
            Some((pid, inicio.saturating_sub(1))),
            ts,
        )
        .unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::NoVerificable,
            "a report whose process does not match proves nothing"
        );
    }
}
