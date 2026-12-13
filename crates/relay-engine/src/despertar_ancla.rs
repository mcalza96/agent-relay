//! Focus anchor, delivered once (ANCLA-UNA-VEZ).
//! The anchor text itself comes from the nucleus (FOCO-PUERTO), never
//! from the adapter: this module only decides whether it goes out,
//! trims it to what is new, and records the delivery atomically.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use sha2::{Digest, Sha256};

use relay_harness::Harness;

/// Anchor record: `{buzon: {sid: {huella, ts, filas}}}`.
pub const ANCLA_ESTADO: &str = ".ancla-entregada.json";

/// Anchor sha (ANCLA-UNA-VEZ condition b).
#[must_use]
pub fn huella(texto: &str) -> String {
    Sha256::digest(texto.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Why the anchor goes out: (a) new session, (b) changed hash, (c) compacted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoAncla {
    /// Never delivered to this session.
    Nueva,
    /// The static anchor text changed since the last delivery.
    Cambiada,
    /// The session compacted since the recorded delivery.
    Compacto,
}

/// Stored anchor deliveries for one mailbox.
pub type RegistroAncla = HashMap<String, HashMap<String, RegistroFila>>;

/// One recorded anchor delivery.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RegistroFila {
    /// Anchor sha at delivery time.
    pub huella: String,
    /// Delivery epoch.
    pub ts: f64,
    /// Row ids and statuses the session already got.
    #[serde(default)]
    pub filas: BTreeMap<String, String>,
}

/// Reads `.ancla-entregada.json`; corrupt or shapeless means empty.
#[must_use]
pub fn anclas_entregadas(root: &Path) -> RegistroAncla {
    std::fs::read_to_string(root.join(ANCLA_ESTADO))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Decides the anchor motive without touching disk (`None` = no anchor).
#[must_use]
pub fn motivo_ancla(
    registro: &RegistroAncla,
    buzon: &str,
    sid: &str,
    huella_nueva: &str,
    compacto: Option<bool>,
) -> Option<MotivoAncla> {
    let previo = registro.get(buzon)?.get(sid)?;
    if previo.huella != huella_nueva {
        return Some(MotivoAncla::Cambiada);
    }
    if compacto == Some(true) {
        return Some(MotivoAncla::Compacto);
    }
    None
}

/// Whether the anchor goes out (conditions a/b/c).
#[must_use]
pub fn debe_traer_ancla(
    registro: &RegistroAncla,
    buzon: &str,
    sid: &str,
    huella_nueva: &str,
    compacto: Option<bool>,
) -> bool {
    if registro.get(buzon).and_then(|p| p.get(sid)).is_none() {
        return true;
    }
    motivo_ancla(registro, buzon, sid, huella_nueva, compacto).is_some()
}

/// Records the delivered anchor atomically; never blocks the wake on failure.
pub fn anotar_ancla(
    root: &Path,
    buzon: &str,
    sid: &str,
    huella_nueva: &str,
    ts: f64,
    filas: &BTreeMap<String, String>,
) {
    let mut datos = anclas_entregadas(root);
    datos.entry(buzon.to_string()).or_default().insert(
        sid.to_string(),
        RegistroFila {
            huella: huella_nueva.to_string(),
            ts,
            filas: filas.clone(),
        },
    );
    let ruta = root.join(ANCLA_ESTADO);
    let tmp = ruta.with_extension("json.tmp");
    if serde_json::to_string(&datos)
        .ok()
        .and_then(|t| std::fs::write(&tmp, t).ok())
        .is_some()
    {
        let _ = std::fs::rename(&tmp, &ruta);
    }
}

/// File with the last post-compaction map delivery per session
/// (MAPA-COMPACTACION): `{sid: ts}` epoch seconds.
pub const MAPA_ESTADO: &str = ".mapa-compactacion.json";

/// Reads `.mapa-compactacion.json`; corrupt or shapeless means empty.
#[must_use]
pub fn mapas_entregados(root: &Path) -> HashMap<String, f64> {
    std::fs::read_to_string(root.join(MAPA_ESTADO))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Whether a post-compaction map section goes out for `sid`: only on a
/// compaction since the last recorded map delivery (the caller probes
/// with `Harness::compacto_desde(sid, ts)` and records through
/// [`anotar_mapa`] after injecting, so a second pass without a new
/// compaction never repeats it).
#[must_use]
pub fn debe_traer_mapa(compacto: Option<bool>) -> bool {
    compacto == Some(true)
}

/// Records a post-compaction map delivery atomically; never blocks the
/// wake on failure.
pub fn anotar_mapa(root: &Path, sid: &str, ts: f64) {
    let mut datos = mapas_entregados(root);
    datos.insert(sid.to_string(), ts);
    let ruta = root.join(MAPA_ESTADO);
    let tmp = ruta.with_extension("json.tmp");
    if serde_json::to_string(&datos)
        .ok()
        .and_then(|t| std::fs::write(&tmp, t).ok())
        .is_some()
    {
        let _ = std::fs::rename(&tmp, &ruta);
    }
}

/// Row ids and statuses carried by the anchor text (never owner prose).
#[must_use]
pub fn filas_ancla(texto: &str) -> BTreeMap<String, String> {
    let mut filas = BTreeMap::new();
    let mut columnas: Vec<String> = Vec::new();
    for linea in texto.lines() {
        if !linea.starts_with('|') {
            continue;
        }
        let celdas: Vec<String> = linea
            .trim()
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect();
        if celdas.first().is_some_and(|c| c == "Id") {
            columnas = celdas;
            continue;
        }
        let id = celdas.first().cloned().unwrap_or_default();
        if !es_fila_d(&id) {
            continue;
        }
        let estado = if columnas.iter().any(|c| c == "Status") && columnas.len() == celdas.len() {
            let i = columnas.iter().position(|c| c == "Status").unwrap_or(0);
            celdas.get(i).cloned().unwrap_or_default()
        } else {
            celdas.last().cloned().unwrap_or_default()
        };
        filas.insert(id, estado);
    }
    filas
}

/// `D-` plus optional capital letters plus digits (`D-12`, `D-AB34`).
fn es_fila_d(id: &str) -> bool {
    let resto = id.strip_prefix("D-").unwrap_or("###");
    let letras = resto.trim_start_matches(|c: char| c.is_ascii_uppercase());
    !letras.is_empty() && letras.chars().all(|c| c.is_ascii_digit())
}

/// Only the rows that are new or changed since the last delivery.
#[must_use]
pub fn diferencia(texto: &str, previas: Option<&BTreeMap<String, String>>) -> String {
    let Some(entregadas) = previas else {
        return texto.to_string();
    };
    let actuales = filas_ancla(texto);
    let nuevas: Vec<&str> = texto
        .lines()
        .filter(|linea| {
            if !linea.starts_with('|') {
                return false;
            }
            let id = linea
                .trim()
                .trim_matches('|')
                .split('|')
                .next()
                .unwrap_or("")
                .trim();
            actuales
                .get(id)
                .is_some_and(|nuevo| entregadas.get(id) != Some(nuevo))
        })
        .collect();
    if nuevas.is_empty() {
        return texto.to_string();
    }
    format!(
        "Cambio de ancla desde tu último despertar (solo lo nuevo):\n\n{}",
        nuevas.join("\n")
    )
}

/// Runs one `Despertar` effect through the harness.
pub fn entregar_efecto<H: Harness>(
    buzon: &str,
    sesion: &str,
    aviso: &str,
    harness: &mut H,
) -> bool {
    harness.despertar(buzon, sesion, aviso)
}
