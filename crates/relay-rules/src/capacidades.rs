//! Capability matrix of a harness adapter: the frozen capability names
//! ([`FUENTE_NATIVA`], read with [`constantes_de`]) and what an
//! `adapter.toml` declares about them ([`firma_toml`]).

use std::collections::BTreeMap;

/// `{NAME: value}` of every `NAME = "value"` line.
pub fn constantes_de(fuente: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for linea in fuente.lines() {
        let Some((n, resto)) = linea.split_once(" = \"") else {
            continue;
        };
        let nombre_ok = n
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase() || c == '_')
            && n.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        let Some(v) = resto.strip_suffix('"') else {
            continue;
        };
        if nombre_ok && !v.is_empty() && !v.contains('"') {
            m.insert(n.to_string(), v.to_string());
        }
    }
    m
}

/// `(state, ticket or evidence)` per capability value.
pub type Firma = BTreeMap<String, (String, Option<String>)>;

/// What an adapter declares in its port mark (`adapters/<n>/adapter.toml`,
/// `[matriz]`), without running it. Keys are capability values (or constant
/// names, resolved through `constantes`); each entry carries `estado` plus
/// `ticket` (pending), `evidencia` + `fecha` (verified) or `motivo`
/// (unsupported). Unparseable text or a missing table yields no firm.
pub fn firma_toml(texto: &str, constantes: &BTreeMap<String, String>) -> Firma {
    let tabla: toml::Table = texto.parse().unwrap_or_default();
    let Some(matriz) = tabla.get("matriz").and_then(toml::Value::as_table) else {
        return Firma::new();
    };
    let por_valor: BTreeMap<&str, &str> = constantes
        .iter()
        .map(|(n, v)| (v.as_str(), n.as_str()))
        .collect();
    let mut firma = Firma::new();
    for (clave, entrada) in matriz {
        let valor = if por_valor.contains_key(clave.as_str()) {
            clave.clone()
        } else if let Some(v) = constantes.get(clave) {
            v.clone()
        } else {
            continue;
        };
        let Some(tabla) = entrada.as_table() else {
            continue;
        };
        let estado = tabla
            .get("estado")
            .and_then(toml::Value::as_str)
            .unwrap_or("")
            .to_string();
        if !matches!(estado.as_str(), "verificado" | "pendiente" | "no-soporta") {
            continue;
        }
        let extra = ["ticket", "evidencia", "motivo"]
            .iter()
            .find_map(|k| tabla.get(*k).and_then(toml::Value::as_str))
            .map(str::to_string);
        firma.insert(valor, (estado, extra));
    }
    firma
}

/// Frozen port source (RUST-94-CORTE-FINAL): every `NAME = "value"` line of
/// the deleted `scripts/harness.py`. The launcher fed `constantes_de` with
/// that file; now it feeds it with this text, so the map is identical and no
/// installed skill ships the Python port anymore.
pub const FUENTE_NATIVA: &str = "\
BASICA = \"basica\"\n\
HISTORIAL = \"historial\"\n\
INTERRUMPIR = \"interrumpir\"\n\
PREGUNTAS = \"preguntas\"\n\
BORRAR = \"borrar\"\n\
LANZAR = \"lanzar\"\n\
LIBERAR = \"liberar\"\n\
GUARD = \"guard\"\n\
ENTORNO = \"entorno\"\n\
PERMISOS_RESUME = \"permisos-resume\"\n\
MODELO_POR_ROL = \"modelo-por-rol\"\n\
CUOTA = \"cuota\"\n\
ANCLA_COMPACTACION = \"ancla-compactacion\"\n\
COMPACTAR = \"compactar\"\n\
SOLO_LECTURA = \"solo_lectura\"\n\
TICKET_F2 = \"HARNESS-MATRIZ-F2\"\n\
FECHA_EVIDENCIA = \"2026-11-22\"\n\
RUTA_EVIDENCIA = \"harness-verificacion.jsonl\"\n\
FRASE_HUMO = \"responde ok\"\n\
RESULTADO_OK = \"ok\"\n\
RESULTADO_FALLO = \"fallo\"\n";

#[cfg(test)]
mod pruebas_fuente_nativa {
    use super::{constantes_de, FUENTE_NATIVA};

    #[test]
    fn el_puerto_congelado_trae_lanzar_y_guard() {
        let mapa = constantes_de(FUENTE_NATIVA);
        assert_eq!(mapa.get("LANZAR").map(String::as_str), Some("lanzar"));
        assert_eq!(mapa.get("GUARD").map(String::as_str), Some("guard"));
        assert_eq!(mapa.len(), 21, "{mapa:?}");
    }
}
