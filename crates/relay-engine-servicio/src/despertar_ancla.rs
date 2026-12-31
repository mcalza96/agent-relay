//! Focus anchor, delivered once (ANCLA-UNA-VEZ).
//! The anchor text itself comes from the nucleus (FOCO-PUERTO), never
//! from the adapter: this module only decides whether it goes out,
//! trims it to what is new, and records the delivery atomically.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use sha2::{Digest, Sha256};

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

/// Why an anchor already delivered to the session goes out again: changed
/// hash or compaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoAncla {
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
    if let Ok(texto) = serde_json::to_string(&datos) {
        let _ = relay_core::fs::write_atomic(&ruta, texto);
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
    if let Ok(texto) = serde_json::to_string(&datos) {
        let _ = relay_core::fs::write_atomic(&ruta, texto);
    }
}

/// Directive rows carried by the anchor text, as the wake delivers it:
/// one line per in-force directive, `- D-1 (project): <text>` (or
/// `- D-1: <text>` when it has no scope). The recorded value is the
/// whole line, never owner prose beyond the directive itself, so a
/// directive whose text changes under the same id counts as changed.
#[must_use]
pub fn filas_ancla(texto: &str) -> BTreeMap<String, String> {
    let mut filas = BTreeMap::new();
    for linea in texto.lines() {
        if let Some((id, valor)) = fila_directiva(linea) {
            filas.insert(id, valor);
        }
    }
    filas
}

/// One delivered directive line: id and the whole trimmed line.
fn fila_directiva(linea: &str) -> Option<(String, String)> {
    let recortada = linea.trim();
    let resto = recortada.strip_prefix("- ")?;
    let fin = resto.find([' ', ':'])?;
    let id = &resto[..fin];
    if !es_fila_d(id) {
        return None;
    }
    let despues = &resto[fin..];
    let forma_valida =
        despues.starts_with(": ") || (despues.starts_with(" (") && despues.contains("): "));
    forma_valida.then(|| (id.to_string(), recortada.to_string()))
}

/// `D-` plus an alphanumeric id (`D-12`, `D-AB34`, `D-3b`), the same
/// shape the focus homework accepts when it reads the directives.
fn es_fila_d(id: &str) -> bool {
    let Some(resto) = id.strip_prefix("D-") else {
        return false;
    };
    !resto.is_empty()
        && resto.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && resto
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && resto
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric())
}

/// The `[pendientes]` section of the anchor text, if it carries one.
fn bloque_pendientes(texto: &str) -> Option<&str> {
    texto
        .split("\n\n")
        .find(|seccion| seccion.starts_with("[pendientes]"))
}

/// The notice sections the anchor prints above its first objective,
/// directive or bracketed block: the recorded hash covers them, so a
/// difference that dropped them would count them as delivered unseen.
fn avisos_de_cabeza(texto: &str) -> impl Iterator<Item = &str> {
    texto.split("\n\n").take_while(|seccion| {
        !(seccion.starts_with("<!-- ")
            || seccion.starts_with("- D-")
            || seccion.starts_with("[pendientes]")
            || seccion.starts_with("[compromiso]"))
    })
}

/// Only the rows that are new or changed since the last delivery,
/// under the head notices ([`avisos_de_cabeza`]) and with the
/// `[pendientes]` block of the new text kept alongside, as
/// the wake on `main` appended it after the difference. When no
/// directive row is new or changed, the whole text goes out.
#[must_use]
pub fn diferencia(texto: &str, previas: Option<&BTreeMap<String, String>>) -> String {
    let Some(entregadas) = previas else {
        return texto.to_string();
    };
    let nuevas: Vec<&str> = texto
        .lines()
        .filter(|linea| {
            fila_directiva(linea).is_some_and(|(id, valor)| entregadas.get(&id) != Some(&valor))
        })
        .collect();
    if nuevas.is_empty() {
        return texto.to_string();
    }
    let mut salida = String::from("Cambio de ancla desde tu último despertar (solo lo nuevo):\n\n");
    for aviso in avisos_de_cabeza(texto) {
        salida.push_str(aviso);
        salida.push_str("\n\n");
    }
    salida.push_str(&nuevas.join("\n"));
    if let Some(bloque) = bloque_pendientes(texto) {
        salida.push_str("\n\n");
        salida.push_str(bloque);
    }
    salida
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const UNO: &str = "- D-1 (project): primera instrucción\n- D-2 (project): segunda instrucción\n\n[pendientes]\nPO: nada";

    #[test]
    fn filas_leen_el_formato_entregado_y_no_el_de_tabla() {
        let filas = filas_ancla(UNO);
        assert_eq!(filas.len(), 2);
        assert_eq!(filas["D-1"], "- D-1 (project): primera instrucción");
        assert!(filas_ancla("| Id | Status |\n| D-1 | open |\n").is_empty());
        assert!(filas_ancla("- nota D-1 sin forma\nPO: nada").is_empty());
        let raras = filas_ancla("- D-3b (project): con sufijo\n- D-4: sin ámbito");
        assert_eq!(raras.len(), 2, "{raras:?}");
    }

    #[test]
    fn diferencia_trae_solo_la_nueva_y_conserva_pendientes() {
        let previas = filas_ancla(UNO);
        let entregado = "- D-1 (project): primera instrucción\n- D-2 (project): segunda instrucción\n- D-3 (project): tercera instrucción\n\n[pendientes]\nPO: nada";
        let salida = diferencia(entregado, Some(&previas));
        assert!(
            salida.contains("- D-3 (project): tercera instrucción"),
            "{salida}"
        );
        assert!(!salida.contains("- D-1 "), "{salida}");
        assert!(!salida.contains("- D-2 "), "{salida}");
        assert!(salida.contains("[pendientes]\nPO: nada"), "{salida}");
    }

    #[test]
    fn diferencia_conserva_los_avisos_de_cabeza_y_omite_el_objetivo() {
        let previas = filas_ancla(UNO);
        let entregado = "Última instrucción anotada: D-3.\n\nHay 10 reglas nuevas sin revisar\n\n<!-- PROJECT.md -->\n> objetivo sintético\n\n- D-1 (project): primera instrucción\n- D-3 (project): tercera instrucción\n\n[pendientes]\nPO: nada";
        let salida = diferencia(entregado, Some(&previas));
        assert_eq!(
            salida,
            "Cambio de ancla desde tu último despertar (solo lo nuevo):\n\nÚltima instrucción anotada: D-3.\n\nHay 10 reglas nuevas sin revisar\n\n- D-3 (project): tercera instrucción\n\n[pendientes]\nPO: nada"
        );
    }

    #[test]
    fn registro_vacio_previo_trae_todas_las_directivas_y_pendientes() {
        // A record written before this format was read holds no rows
        // (or old status values): every directive counts as new once,
        // but the objectives still stay out.
        let previas = BTreeMap::new();
        let salida = diferencia(UNO, Some(&previas));
        assert!(
            salida.contains("- D-1 (project): primera instrucción"),
            "{salida}"
        );
        assert!(
            salida.contains("- D-2 (project): segunda instrucción"),
            "{salida}"
        );
        assert!(salida.contains("[pendientes]\nPO: nada"), "{salida}");
    }

    #[test]
    fn misma_directiva_con_otro_texto_cuenta_como_cambiada() {
        let previas = filas_ancla(UNO);
        let cambiado = "- D-1 (project): primera instrucción retocada\n- D-2 (project): segunda instrucción\n\n[pendientes]\nPO: nada";
        let salida = diferencia(cambiado, Some(&previas));
        assert!(
            salida.contains("- D-1 (project): primera instrucción retocada"),
            "{salida}"
        );
        assert!(!salida.contains("- D-2 "), "{salida}");
    }
}
