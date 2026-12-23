//! Launch queue choice: which requests may start, with which harness and
//! prompt, and why one is refused.
//! The adapter is read from its mark (`adapters/<name>/adapter.toml`), never
//! run: the capability matrix comes from `relay_rules::capacidades::firma_toml`.

use std::path::{Path, PathBuf};

use relay_config::roles;
use relay_rules::capacidades::{constantes_de, firma_toml};
use serde_json::Value;

const LANZAR: &str = "lanzar";
const GUARD: &str = "guard";

/// One pending request of the launch queue (`*.json`), with its file.
#[derive(Debug, Clone)]
pub struct Candidato {
    pub ruta: PathBuf,
    pub datos: Value,
    /// Queue-entry timestamp (row `ts`, or the file mtime).
    ts: String,
}

impl Candidato {
    /// A request read elsewhere (the claim file, a test).
    #[must_use]
    pub fn nuevo(ruta: PathBuf, datos: Value) -> Self {
        Self {
            ruta,
            datos,
            ts: String::new(),
        }
    }

    /// When the request arrived, in epoch seconds: the FIFO key. A returned
    /// request goes back to the queue with a new row time; its id keeps the
    /// original one, so a rework never pays the line twice.
    #[must_use]
    pub fn llegada(&self) -> f64 {
        let fila = relay_core::tiempo::parsear_iso(&self.ts).unwrap_or(0.0);
        self.pedida().map_or(fila, |p| p.min(fila))
    }

    /// The request's own time: the local stamp of its id
    /// (`<ticket>--YYYYMMDDHHMMSS-<pid>`), in the zone of its `created`.
    fn pedida(&self) -> Option<f64> {
        let (sello, _) = self.campo("id")?.rsplit("--").next()?.split_once('-')?;
        if sello.len() != 14 || !sello.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let (_, zona) = self.campo("created")?.rsplit_once(' ')?;
        let minuto = format!(
            "{}-{}-{} {}:{} {zona}",
            &sello[..4],
            &sello[4..6],
            &sello[6..8],
            &sello[8..10],
            &sello[10..12]
        );
        let segundos: f64 = sello[12..].parse().ok()?;
        Some(relay_core::tiempo::parsear_estampa(&minuto)? + segundos)
    }

    /// A text field of the request, if present.
    pub fn campo(&self, clave: &str) -> Option<&str> {
        self.datos.get(clave).and_then(Value::as_str)
    }
}

/// Pending requests of `root`, oldest first (FIFO by
/// [`Candidato::llegada`]); unreadable entries are skipped. The queue is served from
/// the table (`relay_log::show_queue`): a pending row whose file is gone
/// still launches, and a legacy file without a row still answers.
pub fn cola_pendiente(root: &Path) -> Vec<Candidato> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    let entradas = relay_log::show_queue(base.as_ref(), root);
    cola_pendiente_de(&entradas)
}

/// [`cola_pendiente`] over queue entries already read (a `Lecturas` of
/// the run): the same pending queue, without re-reading it.
#[must_use]
pub fn cola_pendiente_con(entradas: &[relay_log::QueueEntry]) -> Vec<Candidato> {
    cola_pendiente_de(entradas)
}

fn cola_pendiente_de(entradas: &[relay_log::QueueEntry]) -> Vec<Candidato> {
    let mut out: Vec<Candidato> = entradas
        .iter()
        .filter(|e| e.suffix == ".json")
        .map(|e| Candidato {
            ruta: e.path.clone(),
            datos: e.data.clone(),
            ts: e.ts.clone(),
        })
        .collect();
    out.sort_by(|a, b| {
        a.llegada()
            .total_cmp(&b.llegada())
            .then_with(|| a.ts.cmp(&b.ts))
            .then_with(|| a.ruta.cmp(&b.ruta))
    });
    out
}

/// The dev prompt; without a leading `TO:` line the launcher adds `TO: dev-<ticket>`.
pub fn prompt_dev(texto: &str, ticket: &str) -> String {
    let texto = texto.strip_prefix('\u{feff}').unwrap_or(texto);
    let primera = texto.split('\n').next().unwrap_or("");
    let resto = primera.strip_prefix("TO:").unwrap_or("");
    let con_destino = resto.starts_with([' ', '\t'])
        && resto
            .trim_start_matches([' ', '\t'])
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace());
    if con_destino {
        texto.to_string()
    } else {
        format!("TO: dev-{ticket}\n\n{texto}")
    }
}

/// The quoted form of an optional request field.
fn repr(valor: Option<&str>) -> String {
    valor.map_or_else(|| "None".to_string(), |v| format!("'{v}'"))
}

/// `(capability -> state, ticket)` the adapter `nombre` declares, or the load error.
fn matriz(
    adapters: &Path,
    puerto: &str,
    nombre: &str,
) -> Result<relay_rules::capacidades::Firma, String> {
    if !relay_core::names::adapter_name_valid(nombre) {
        return Err(format!("harness invalido '{nombre}'"));
    }
    let ruta = relay_dist::entradas::adapter_mark(&adapters.join(nombre));
    let texto = std::fs::read_to_string(&ruta)
        .map_err(|_| format!("sin puerto para '{nombre}' ({})", ruta.display()))?;
    Ok(firma_toml(&texto, &constantes_de(puerto)))
}

/// Default harness of a dev request: `[roles.dev].harness` of the project
/// config governing `project`; empty when the project declares none.
pub fn default_dev_harness(project: &Path) -> String {
    let roles = crate::avisos_real::config_de(project).roles_vigentes();
    roles::harness(&roles, "dev")
        .unwrap_or_default()
        .to_string()
}

/// Why the request cannot launch on its harness, or `None`.
///
/// `pedido` is the harness the request names; `nombre` the one in force
/// (request or project default); `project` the application checkout, whose
/// `[roles.dev].harness` is the default an explicit harness must equal to
/// skip the guard check; `puerto` the frozen port source
/// (`relay_rules::capacidades::FUENTE_NATIVA`, the capability constants).
pub fn rechazo_harness(
    adapters: &Path,
    puerto: &str,
    pedido: Option<&str>,
    nombre: &str,
    project: &Path,
) -> Option<String> {
    let desconocido = |e: String| {
        format!(
            "harness desconocido {}: {e}; reencola el pedido sin harness o con uno que tenga puerto",
            repr(pedido)
        )
    };
    let firma = match matriz(adapters, puerto, nombre) {
        Ok(f) => f,
        Err(e) => return Some(desconocido(e)),
    };
    let estado = |cap: &str| firma.get(cap).map(|(e, t)| (e.as_str(), t.clone()));
    if estado(LANZAR).map(|(e, _)| e) != Some("verificado") {
        return Some(desconocido(format!(
            "{nombre}: su puerto no declara la capacidad lanzar"
        )));
    }
    if nombre == default_dev_harness(project) {
        return None;
    }
    match estado(GUARD) {
        Some(("verificado", _)) => None,
        otro => {
            let ticket = otro
                .and_then(|(_, t)| t)
                .unwrap_or_else(|| "el ticket pendiente de GUARD de este adapter".to_string());
            Some(format!(
                "{nombre}: su puerto no declara la capacidad guard (la cubre {ticket}); no se lanza sin guard"
            ))
        }
    }
}

/// The dev model the launcher starts: the request's own, else
/// `[roles.dev].modelo`, else the legacy claude field. One role source,
/// whatever harness the request names.
#[must_use]
pub fn modelo_dev(
    del_pedido: Option<&str>,
    del_rol: Option<&str>,
    claude: Option<&str>,
    harness: &str,
) -> Option<String> {
    let texto = |m: Option<&str>| m.filter(|m| !m.is_empty()).map(str::to_string);
    texto(del_pedido)
        .or_else(|| texto(del_rol))
        .or_else(|| (harness == "claude").then(|| texto(claude)).flatten())
}

/// Why the harness cannot launch `modelo`, or `None`. The adapter answers
/// [`Some`]`(false)` for a model it does not offer; `None` (it cannot tell)
/// never blocks.
#[must_use]
pub fn rechazo_modelo(
    harness: &str,
    modelo: Option<&str>,
    declarado: Option<&Path>,
    ofrece: Option<bool>,
) -> Option<String> {
    let modelo = modelo?;
    (ofrece == Some(false)).then(|| {
        format!(
            "modelo {modelo} no disponible en {harness}: lo declara {}; corrige [roles.dev].modelo o el adapter",
            declarado.map_or_else(
                || "la config del proyecto".to_string(),
                |p| p.display().to_string()
            )
        )
    })
}

/// ENTREGA-EN-COLA-VIVA: a ticket with a live delivery in the gate queue is not relaunched.
pub fn rechazo_entrega_en_cola(ticket: Option<&str>, gate: &[Value]) -> Option<String> {
    let ticket = ticket.filter(|t| !t.is_empty())?;
    let viva = gate.iter().find(|p| {
        p.get("tipo").and_then(Value::as_str) == Some("entrega")
            && p.get("ticket").and_then(Value::as_str) == Some(ticket)
            && p.get("estado")
                .and_then(Value::as_str)
                .is_some_and(|e| relay_gate::cola::VIVOS.contains(&e))
    })?;
    let campo = |k: &str| {
        viva.get(k)
            .and_then(Value::as_str)
            .unwrap_or("None")
            .to_string()
    };
    Some(format!(
        "en cola, no reintentes: {ticket} tiene la entrega {} esperando en la cola del gate ({}); espera a que termine antes de relanzar",
        campo("id"),
        campo("estado")
    ))
}
