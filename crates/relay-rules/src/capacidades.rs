//! D-41 capability gate (RUST-66 B): ports `harness.exigir_capacidades_nuevas`
//! and its readers (`_constantes_de`, `_conocidas_de`, `_firma_adapter`,
//! `_primitivas`) without a Python parser.
//! The source reader is `pylit`; the adapter mark (`adapter.toml`) reads
//! through [`firma_toml`].

use std::collections::{BTreeMap, BTreeSet};

use crate::pylit::{asignaciones, literal, Expr, Tok};

/// `{NAME: value}` of every `NAME = "value"` line (`_constantes_de`).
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

/// Capability values listed in `CONOCIDAS = frozenset({...})`.
pub fn conocidas_de(fuente: &str) -> BTreeSet<String> {
    let valores = constantes_de(fuente);
    let Some(desde) = fuente.find("CONOCIDAS = frozenset({") else {
        return BTreeSet::new();
    };
    let cuerpo = &fuente[desde + "CONOCIDAS = frozenset({".len()..];
    let Some(hasta) = cuerpo.find("})") else {
        return BTreeSet::new();
    };
    cuerpo[..hasta]
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
        .filter_map(|w| valores.get(w).cloned())
        .collect()
}

fn nombre_cap(e: &Expr) -> Option<&str> {
    match e {
        Expr::Nombre(p) => p.last().map(String::as_str),
        _ => None,
    }
}

/// `(state, ticket or evidence)` per capability value.
pub type Firma = BTreeMap<String, (String, Option<String>)>;

fn por_nombres(tokens: &[Tok], constantes: &BTreeMap<String, String>) -> Firma {
    tokens
        .iter()
        .filter_map(|t| match t {
            Tok::Nombre(n) => constantes.get(n),
            _ => None,
        })
        .map(|v| (v.clone(), ("verificado".to_string(), None)))
        .collect()
}

/// What an adapter declares, without running it (`_firma_adapter`).
pub fn firma_adapter(fuente: &str, constantes: &BTreeMap<String, String>) -> Firma {
    let asig = asignaciones(fuente);
    let hallada = ["MATRIZ", "CAPACIDADES"]
        .iter()
        .find_map(|n| asig.iter().find(|(ts, _, _)| ts.iter().any(|t| t == n)));
    let Some((_, valor, tokens)) = hallada else {
        return Firma::new();
    };
    let Expr::Llamada(func, args, kw) = valor else {
        return por_nombres(tokens, constantes);
    };
    if nombre_cap(func) != Some("matriz") {
        return por_nombres(tokens, constantes);
    }
    let mut primer = args.first();
    let mut evidencia = args.get(1).and_then(literal);
    for (k, v) in kw {
        match k.as_str() {
            "pendientes" => primer = Some(v),
            "evidencia" => evidencia = literal(v),
            _ => {}
        }
    }
    let mut pendientes: BTreeMap<String, Option<String>> = BTreeMap::new();
    if let Some(Expr::Dict(pares)) = primer {
        for (k, v) in pares {
            if let Some(n) = k.as_ref().and_then(nombre_cap) {
                pendientes.insert(n.to_string(), literal(v));
            }
        }
    }
    constantes
        .iter()
        .map(|(n, v)| {
            let estado = match pendientes.get(n) {
                Some(t) => ("pendiente".to_string(), t.clone()),
                None => ("verificado".to_string(), evidencia.clone()),
            };
            (v.clone(), estado)
        })
        .collect()
}

/// What an adapter declares in its port mark (`adapters/<n>/adapter.toml`,
/// `[matriz]`), without running it. Keys are capability values (or constant
/// names, resolved through `constantes`); each entry carries `estado` plus
/// `ticket` (pending), `evidencia` + `fecha` (verified) or `motivo`
/// (unsupported). Unparseable text or a missing table yields no firm, like
/// [`firma_adapter`] without a matrix.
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

/// The adapter firm whatever the mark holds: the TOML matrix when the
/// source declares one, else the Python matrix ([`firma_adapter`]). Python
/// adapter sources never parse as a TOML table with `[matriz]`, so the
/// fallback keeps the D-41 parity tests exact.
fn firma_auto(fuente: &str, constantes: &BTreeMap<String, String>) -> Firma {
    let es_toml = fuente
        .parse::<toml::Table>()
        .is_ok_and(|t| t.get("matriz").is_some_and(|m| m.is_table()));
    if es_toml {
        firma_toml(fuente, constantes)
    } else {
        firma_adapter(fuente, constantes)
    }
}

/// `{capability: primitive signatures}` of the port (`_primitivas`).
pub fn primitivas(
    fuente: &str,
    constantes: &BTreeMap<String, String>,
) -> BTreeMap<String, Vec<Option<String>>> {
    let mut tablas: BTreeMap<String, Vec<(Option<Expr>, Expr)>> = BTreeMap::new();
    for (ts, valor, _) in asignaciones(fuente) {
        if let (1, Expr::Dict(pares)) = (ts.len(), valor) {
            if ts[0] == "PRIMITIVAS" || ts[0] == "_PRIMITIVA_CAPACIDAD" {
                tablas.insert(ts[0].clone(), pares);
            }
        }
    }
    let cap = |e: &Expr| nombre_cap(e).and_then(|n| constantes.get(n)).cloned();
    let mut salida: BTreeMap<String, Vec<Option<String>>> = BTreeMap::new();
    if let Some(d) = tablas.get("PRIMITIVAS") {
        for (k, v) in d {
            if let (Some(c), Expr::Seq('(' | '[', elems)) = (k.as_ref().and_then(cap), v) {
                salida.insert(c, elems.iter().map(literal).collect());
            }
        }
        return salida;
    }
    for (k, v) in tablas.get("_PRIMITIVA_CAPACIDAD").into_iter().flatten() {
        if let (Some(f), Some(c)) = (
            k.as_ref().and_then(literal).filter(|f| !f.is_empty()),
            cap(v),
        ) {
            salida.entry(c).or_default().push(Some(f));
        }
    }
    salida
}

/// D-41: every capability added or modified stays complete in every
/// adapter. `renombres` is `{new: old}` adapter names.
pub fn exigir_capacidades_nuevas(
    base_source: &str,
    head_source: &str,
    adapter_sources: &BTreeMap<String, String>,
    base_adapter_sources: &BTreeMap<String, String>,
    renombres: &BTreeMap<String, String>,
) -> Result<(), String> {
    let (base_v, head_v) = (constantes_de(base_source), constantes_de(head_source));
    let mut afectadas: BTreeSet<String> = conocidas_de(head_source)
        .difference(&conocidas_de(base_source))
        .cloned()
        .collect();
    afectadas.extend(
        head_v
            .iter()
            .filter(|(k, v)| base_v.get(*k).is_some_and(|b| b != *v))
            .map(|(_, v)| v.clone()),
    );
    let renombres: BTreeMap<&String, &String> = renombres
        .iter()
        .filter(|(n, v)| {
            adapter_sources.contains_key(*n)
                && !base_adapter_sources.contains_key(*n)
                && base_adapter_sources.contains_key(*v)
                && !adapter_sources.contains_key(*v)
        })
        .collect();
    let firmas: BTreeMap<&String, Firma> = adapter_sources
        .iter()
        .map(|(a, f)| (a, firma_auto(f, &head_v)))
        .collect();
    let viejos: BTreeSet<&String> = renombres.values().copied().collect();
    let todos: BTreeSet<&String> = firmas
        .keys()
        .copied()
        .chain(base_adapter_sources.keys())
        .collect();
    for adapter in todos.into_iter().filter(|a| !viejos.contains(a)) {
        let origen = renombres.get(adapter).copied().unwrap_or(adapter);
        let antes = firma_auto(
            base_adapter_sources.get(origen).map_or("", String::as_str),
            &base_v,
        );
        if let Some(f) = firmas.get(adapter) {
            afectadas.extend(
                f.iter()
                    .filter(|(v, e)| antes.get(*v) != Some(e))
                    .map(|(v, _)| v.clone()),
            );
        }
    }
    let (mut bp, mut hp) = (
        primitivas(base_source, &base_v),
        primitivas(head_source, &head_v),
    );
    if !base_source.contains("PRIMITIVAS") || !head_source.contains("PRIMITIVAS") {
        let reducir = |m: &mut BTreeMap<String, Vec<Option<String>>>| {
            for fs in m.values_mut() {
                let s: BTreeSet<String> = fs
                    .iter()
                    .flatten()
                    .map(|f| f.split('(').next().unwrap_or(f).to_string())
                    .collect();
                *fs = s.into_iter().map(Some).collect();
            }
        };
        reducir(&mut bp);
        reducir(&mut hp);
    }
    let claves: BTreeSet<&String> = bp.keys().chain(hp.keys()).collect();
    afectadas.extend(
        claves
            .into_iter()
            .filter(|c| bp.get(*c) != hp.get(*c))
            .cloned(),
    );
    let faltantes: Vec<String> = firmas
        .iter()
        .filter_map(|(a, f)| {
            let vs: Vec<&str> = afectadas
                .iter()
                .filter(|v| {
                    !matches!(
                        f.get(*v).map(|e| e.0.as_str()),
                        Some("verificado" | "no-soporta")
                    )
                })
                .map(String::as_str)
                .collect();
            (!vs.is_empty()).then(|| format!("{a}: {}", vs.join(", ")))
        })
        .collect();
    if faltantes.is_empty() {
        return Ok(());
    }
    Err(format!(
        "capacidades nuevas o modificadas sin declarar completa: {}",
        faltantes.join("; ")
    ))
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
