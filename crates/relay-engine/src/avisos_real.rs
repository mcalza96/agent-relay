//! The real world of a system notice (RUST-66 B): ports `ruteo._destinos`,
//! `_pedido`, `_buzon_firma`, `_ventana`, `al_dueno.asistente` and the wake
//! of `proyectos.suelto("despertar")` for [`relay_avisos::envio::enviar`].
//! The roles come from the config found walking up from the inbox (the
//! inbox lives in `<gestion>/inbox`, the config one level up), never above
//! the git root that holds it.

use relay_avisos::envio::Entorno;
use relay_avisos::ruteo;
use relay_config::{proyecto, roles, ProyectoConfig};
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

/// Mailbox of `rol` under the config that governs `root`.
#[must_use]
pub fn buzon_de_rol(root: &Path, rol: &str) -> Option<String> {
    let mapa = config_de(root).roles_vigentes();
    roles::buzon_de_rol(&mapa, rol).map(str::to_string)
}

/// The owner's assistant: `asistente_dueno`, else the declared PO mailbox,
/// else the historic PO mailbox (`po` and `tecnica` shared it).
#[must_use]
pub fn asistente(root: &Path) -> String {
    let mut d = root.to_path_buf();
    let mut vistos = Vec::new();
    loop {
        let c = config_de(&d);
        if let Some(a) = c.asistente_dueno.clone().filter(|a| !a.is_empty()) {
            return a;
        }
        vistos.push(c);
        if d.join(".git").exists() || !d.pop() {
            break;
        }
    }
    vistos
        .iter()
        .find_map(|c| c.roles.get("po").and_then(|r| r.buzon.clone()))
        .unwrap_or_else(|| {
            buzon_de_rol(root, "po").unwrap_or_else(|| roles::BUZON_TECNICO_HISTORICO.to_string())
        })
}

/// The receipt of the request the notice is about: by ticket, else by PR.
fn pedido(root: &Path, ticket: Option<&str>, pr: Option<u64>) -> Value {
    let todos = recibos::leer_recibos(root);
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
        .filter_map(|rol| buzon_de_rol(root, rol))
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
            rol => buzon_de_rol(&self.root, rol).into_iter().collect(),
        }
    }

    fn asistente(&self) -> String {
        asistente(&self.root)
    }

    fn ventana_s(&self) -> f64 {
        config_de(&self.root).topes.aviso_ventana_s
    }

    fn ahora(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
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
    if std::env::var("SCRUM_TEST_REPO").is_ok_and(|v| !v.trim().is_empty()) {
        return;
    }
    use std::os::unix::process::CommandExt;
    let mut mando = std::process::Command::new(exe);
    mando
        .arg("despertar")
        .arg(root)
        .arg(buzon)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0);
    let _ = relay_core::proceso::soltar(&mut mando);
}
