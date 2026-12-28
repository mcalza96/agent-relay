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
        let declara = d.join(".agent-relay").is_dir();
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
    relay_engine_base::firmar::politica(ui, configuradas)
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
        // Supervisor único: técnico, resultado y bloqueo land on the
        // supervisor (the role that merges), never on a PM mailbox read
        // from the order record.
        if matches!(
            c,
            ruteo::Clase::Tecnico | ruteo::Clase::Resultado | ruteo::Clase::Bloqueo
        ) {
            return vec![po_con_accion(&self.root, "mergear")];
        }
        match c.rol() {
            "al-dueno" => vec![self.asistente()],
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

    /// The PO mailbox: the one declared for the `po` role. A distinct
    /// technical/supervisor mailbox is not the PO box, even when it is
    /// the role that merges.
    fn es_po(&self, buzon: &str) -> bool {
        buzon_de_rol_en(&self.root, "po").is_some_and(|po| po == buzon)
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
/// session the `po` mailbox is assigned to in the identidad registry
/// ([`relay_avisos::identidad::Registro`]) is decoded by
/// [`crate::reacciones::reportada`]. With no assignment (no entry, an
/// empty or still-being-created one, or an unreadable registry) nothing
/// proves the supervisor's life and the answer is `NoVerificable`: the
/// `sesiones` table rows are not ordered by `ts`, so picking the latest
/// registered `po` row could answer for a session that no longer holds
/// the mailbox. A terminal `ended` report is `Terminada`; a report whose
/// process still runs is `Viva`; anything else proves nothing and reads
/// `NoVerificable`.
#[must_use]
pub fn vida_supervisor(raiz: &Path) -> relay_avisos::compromiso::VidaSupervisor {
    use crate::reacciones::Reporte;
    use relay_avisos::compromiso::VidaSupervisor;
    if relay_log::connect_if_present(&relay_log::ruta_db(raiz)).is_none() {
        return VidaSupervisor::NoVerificable;
    }
    let po = buzon_de_rol_en(raiz, "po");
    let sesion = po
        .as_deref()
        .and_then(|po| {
            relay_avisos::identidad::Registro::leer(raiz)
                .ok()
                .and_then(|registro| registro.entrada(po).cloned())
        })
        .filter(|entrada| !entrada.id.is_empty() && !entrada.creando)
        .map(|entrada| Value::String(entrada.id));
    let puerto = crate::lanzador::encolar::PuertoHarness::new(raiz, None);
    let puerto: &dyn crate::lanzador::encolar::Puerto = &puerto;
    match crate::reacciones::reportada(sesion.as_ref(), Some(puerto), &relay_core::proceso::sigue) {
        Some(Reporte::Terminado) => VidaSupervisor::Terminada,
        Some(_) => VidaSupervisor::Viva,
        None => VidaSupervisor::NoVerificable,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use relay_avisos::compromiso::VidaSupervisor;

    /// VIGIA-SUPERVISOR: the supervisor's life is the hook report of the
    /// session registered for its mailbox, decoded by the one owner of that
    /// reading (`reacciones::reportada`).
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
        relay_avisos::identidad::asignar_buzon(&inbox, "PO", "ses-po", None, "claude", None)
            .unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::NoVerificable,
            "a session without a report proves nothing"
        );
        relay_log::estado_agente::reportar(&base, "ses-po", "idle", None, ts).unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::NoVerificable,
            "a report that names no process proves nothing"
        );
        let pid = std::process::id();
        let inicio = relay_core::proceso::inicio(pid).unwrap();
        relay_log::estado_agente::reportar(&base, "ses-po", "working", Some((pid, inicio)), ts)
            .unwrap();
        assert_eq!(vida_supervisor(&inbox), VidaSupervisor::Viva);
        relay_log::estado_agente::reportar(&base, "ses-po", "ended", None, ts).unwrap();
        assert_eq!(vida_supervisor(&inbox), VidaSupervisor::Terminada);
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

    /// The escalation is owed by the `po` mailbox (the drain's recipient),
    /// never by another role that happens to hold `mergear`: the po session
    /// ended while the merging one still runs, and the answer follows po.
    #[test]
    fn la_vida_del_supervisor_se_lee_del_buzon_po_y_no_del_rol_que_mergea() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".agent-relay")).unwrap();
        std::fs::write(
            inbox.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PO\"\n\n[roles.tecnica]\nbuzon = \"TEC\"\nacciones = [\"mergear\"]\n",
        )
        .unwrap();
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let ts = "2026-12-20 00:00 +0000";
        relay_log::sesiones::registrar(&base, "po", "h", Some("PO"), "claude", "ses-po", ts)
            .unwrap();
        relay_avisos::identidad::asignar_buzon(&inbox, "PO", "ses-po", None, "claude", None)
            .unwrap();
        relay_log::estado_agente::reportar(&base, "ses-po", "ended", None, ts).unwrap();
        relay_log::sesiones::registrar(&base, "tecnica", "h", Some("TEC"), "claude", "ses-tec", ts)
            .unwrap();
        let pid = std::process::id();
        let inicio = relay_core::proceso::inicio(pid).unwrap();
        relay_log::estado_agente::reportar(&base, "ses-tec", "working", Some((pid, inicio)), ts)
            .unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::Terminada,
            "the po mailbox holds the escalation, not the live role that merges"
        );
    }

    /// A `po` session whose `sesiones` row names a mailbox other than the
    /// configured one still counts as the supervisor's when identidad
    /// assigns it the `po` mailbox: the registry assignment, not the
    /// row's `buzon`, decides whose reports to follow.
    #[test]
    fn la_vida_del_supervisor_se_lee_del_rol_po_aunque_el_buzon_registrado_difiera() {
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
        relay_log::sesiones::registrar(&base, "po", "h", Some("OTRO"), "claude", "ses-po-otro", ts)
            .unwrap();
        relay_avisos::identidad::asignar_buzon(&inbox, "PO", "ses-po-otro", None, "claude", None)
            .unwrap();
        let pid = std::process::id();
        let inicio = relay_core::proceso::inicio(pid).unwrap();
        relay_log::estado_agente::reportar(
            &base,
            "ses-po-otro",
            "working",
            Some((pid, inicio)),
            ts,
        )
        .unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::Viva,
            "the po role session in another mailbox is the supervisor's"
        );
        relay_log::estado_agente::reportar(&base, "ses-po-otro", "ended", None, ts).unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::Terminada,
            "its ended report is the supervisor's, whatever mailbox it registered"
        );
    }

    /// SUPERVISOR-VIGENTE-UNICO 1: two sessions registered for `po`, the
    /// later one alive. Without an identidad assignment the answer is
    /// `NoVerificable` (not the latest row's life); assigning the mailbox
    /// to the first session makes the answer follow the first, even
    /// though the second registered after it. A still-being-created
    /// entry is not an assignment either.
    #[test]
    fn dos_sesiones_registradas_la_vida_sigue_al_buzon_asignado() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".agent-relay")).unwrap();
        std::fs::write(
            inbox.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PO\"\n",
        )
        .unwrap();
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let ts_antes = "2026-12-20 00:00 +0000";
        let ts_despues = "2026-12-20 01:00 +0000";
        relay_log::sesiones::registrar(
            &base,
            "po",
            "h",
            Some("PO"),
            "claude",
            "ses-primera",
            ts_antes,
        )
        .unwrap();
        relay_log::estado_agente::reportar(&base, "ses-primera", "ended", None, ts_antes).unwrap();
        relay_log::sesiones::registrar(
            &base,
            "po",
            "h",
            Some("PO"),
            "claude",
            "ses-segunda",
            ts_despues,
        )
        .unwrap();
        let pid = std::process::id();
        let inicio = relay_core::proceso::inicio(pid).unwrap();
        relay_log::estado_agente::reportar(
            &base,
            "ses-segunda",
            "working",
            Some((pid, inicio)),
            ts_despues,
        )
        .unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::NoVerificable,
            "registered but with no assigned mailbox: no life is verifiable"
        );
        std::fs::write(inbox.join(".pm-sessions.json"), "{no json").unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::NoVerificable,
            "an unreadable registry assigns nothing"
        );
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            r#"{"PO": {"id": "ses-primera", "creating": true, "harness": "claude"}}"#,
        )
        .unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::NoVerificable,
            "a still-being-created entry is not an assignment"
        );
        relay_avisos::identidad::asignar_buzon(&inbox, "PO", "ses-primera", None, "claude", None)
            .unwrap();
        assert_eq!(
            vida_supervisor(&inbox),
            VidaSupervisor::Terminada,
            "the life follows the session attending the mailbox, not the later registration"
        );
    }
}
