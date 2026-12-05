#![forbid(unsafe_code)]
//! Main evidence: did every `origin/main` commit enter green on its tree?
//!
//! Ports `scripts/worktree/evidence.py`. Read-only: it crosses the `git log`
//! trees (parsed by the caller) with the judge book rows. Infrastructure
//! motives are never a real red.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Infrastructure motives: never a real red.
pub const INFRA: &[&str] = &[
    "sin-conteo",
    "sin-resultados",
    "error",
    "tope",
    "conteo-ambiguo",
];
/// One line: the main sha already notified to the owner.
pub const AVISADO: &str = "main-rojo-avisado";
/// Row size cap of the book (LIBRO-GATE-INDEXADO).
pub const TOPE_FILA_BYTES: usize = 64 * 1024;

/// A judge row, as read from the book (only the keys this module reads).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FilaJuez {
    /// Book result (`ok`, `rojo`, …).
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub resultado: String,
    /// `completa`, `seleccion` or `incremental`.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub modo: String,
    /// Tree the suite ran on.
    #[serde(default, rename = "tree", deserialize_with = "crate::nulo::texto")]
    pub arbol: String,
    /// Commit under gate.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub sha: String,
    /// Dev commit variant.
    #[serde(default)]
    pub sha_dev: Option<String>,
    /// Count summary (`tests`, …).
    #[serde(default)]
    pub tests: Option<HashMap<String, Value>>,
    /// Named failures.
    #[serde(default, deserialize_with = "crate::nulo::lista")]
    pub fallos: Vec<String>,
    /// Free motive (`sin-resultados: …`).
    #[serde(default)]
    pub motivo: Option<String>,
    /// Caller-computed judge green (`runner.verde`, already native via
    /// `veredicto.verde`): the fold does not re-judge rows.
    #[serde(default, rename = "_verde")]
    pub verde: bool,
}

impl FilaJuez {
    /// Build from a generic book row, ignoring unknown keys.
    #[must_use]
    pub fn desde_valor(valor: &Value) -> Self {
        serde_json::from_value(valor.clone()).unwrap_or_default()
    }
}

/// Real red on the single result: JUnit count plus named failures.
///
/// `tests` is the count summary the book writes (`corridos`/`fallidos`/…):
/// any dict counts, like the Python it ports (`isinstance(tests, dict)`).
/// Infrastructure motives are never a real red.
#[must_use]
pub fn rojo_real(fila: &FilaJuez) -> bool {
    if fila.resultado != "rojo" || fila.modo == "cache" {
        return false;
    }
    if fila.tests.is_none() || fila.fallos.is_empty() {
        return false;
    }
    let motivo = fila.motivo.as_deref().unwrap_or("");
    !INFRA.iter().any(|m| motivo.contains(m))
}

/// Whether any row is green judge evidence of `arbol` at full level.
#[must_use]
pub fn tiene_evidencia(filas: &[FilaJuez], arbol: &str) -> bool {
    filas
        .iter()
        .any(|f| f.arbol == arbol && f.verde && f.modo == "completa")
}

/// The current green row of the tree, or `None`.
///
/// A selection green never clears an older real red; for `completa` only a
/// full green counts (a selection green does not count either).
#[must_use]
pub fn verde_vigente(filas: &[FilaJuez], arbol: &str, nivel: &str) -> Option<FilaJuez> {
    let mut ok: Option<FilaJuez> = None;
    let mut rojo = false;
    for f in filas {
        if f.arbol != arbol {
            continue;
        }
        if f.verde {
            if f.modo != "incremental" {
                ok = Some(f.clone());
                rojo = false;
            } else if nivel == "seleccion" && !rojo {
                ok = Some(f.clone());
            }
        } else if rojo_real(f) {
            ok = None;
            rojo = true;
        }
    }
    ok
}

/// Tests failing on `arbol`; `[]` with current green or no real red.
#[must_use]
pub fn fallos_en(filas: &[FilaJuez], arbol: &str) -> Vec<String> {
    if verde_vigente(filas, arbol, "seleccion").is_some() {
        return Vec::new();
    }
    filas
        .iter()
        .rev()
        .find(|f| f.arbol == arbol && rojo_real(f))
        .map(|f| f.fallos.clone())
        .unwrap_or_default()
}

/// Outcome of [`clasificar`]: the row state plus whether to notify once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clasificacion {
    /// `rojo` stays, or turns into `rojo-base`.
    pub base_roja: bool,
    /// Notify the owner once per main sha.
    pub avisar_dueno: bool,
}

/// `rojo` turns into `rojo-base` when every PR failure already fails on
/// main: the PR waits for the fix, no bounce, one notice per main sha.
#[must_use]
pub fn clasificar(estado: &str, fila: Option<&FilaJuez>, fallos_main: &[String]) -> Clasificacion {
    let cierra = Clasificacion {
        base_roja: false,
        avisar_dueno: false,
    };
    if estado != "rojo" {
        return cierra;
    }
    let fila = match fila {
        Some(f) => f,
        None => return cierra,
    };
    if fallos_main.is_empty() {
        return cierra;
    }
    let propios: Vec<&str> = fila.fallos.iter().map(String::as_str).collect();
    if propios.iter().all(|f| fallos_main.iter().any(|m| m == f)) {
        Clasificacion {
            base_roja: true,
            avisar_dueno: true,
        }
    } else {
        cierra
    }
}

/// Time notices as they go into the `gates.jsonl` row.
///
/// Time notices judge the global history, not the run: the row keeps the
/// first ones plus a summary.
#[must_use]
pub fn para_libro(avisos: Option<Vec<String>>, tope: usize) -> Option<Vec<String>> {
    let avisos = avisos?;
    let tiempo: Vec<&String> = avisos
        .iter()
        .filter(|a| a.contains(" ms en ") && a.contains(": mediana "))
        .collect();
    if tiempo.len() <= tope {
        return Some(avisos);
    }
    let resto: Vec<String> = avisos
        .iter()
        .filter(|a| !tiempo.contains(a))
        .cloned()
        .collect();
    let mut salida = resto;
    salida.extend(tiempo.iter().take(tope).map(|s| (*s).clone()));
    salida.push(format!(
        "{} avisos de tiempo más ({} en total; detalle en frontera.avisos_tiempo)",
        tiempo.len() - tope,
        tiempo.len()
    ));
    Some(salida)
}

/// The row as written to `gates.jsonl`: the single size gate of the book.
///
/// Trims `avisos` (`para_libro`, count kept in `avisos_n`) and drops the
/// `junit` lists (only counters survive). Never mutates the caller row:
/// it works on a cloned [`Value`].
#[must_use]
pub fn fila_para_libro(fila: &Value, tope_avisos: usize) -> Value {
    let mut out = fila.clone();
    let Some(mapa) = out.as_object_mut() else {
        return out;
    };
    if let Some(avisos) = mapa.get("avisos").and_then(Value::as_array) {
        let total = avisos.len();
        let textos: Vec<String> = avisos
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if let Some(recorte) = para_libro(Some(textos), tope_avisos) {
            mapa.insert(
                "avisos".to_string(),
                Value::Array(recorte.into_iter().map(Value::String).collect()),
            );
            mapa.insert("avisos_n".to_string(), Value::from(total));
        }
    }
    if let Some(junit) = mapa.get("junit").and_then(Value::as_object).cloned() {
        if junit.values().any(|v| v.is_array()) {
            let recorte: Map<String, Value> =
                junit.into_iter().filter(|(_, v)| !v.is_array()).collect();
            mapa.insert("junit".to_string(), Value::Object(recorte));
        }
    }
    out
}

/// `[(sha, arbol, asunto)]` of `ref` commits with no full green on its tree.
#[must_use]
pub fn sin_evidencia(
    commits: &[(String, String, String)],
    filas: &[FilaJuez],
) -> Vec<(String, String, String)> {
    commits
        .iter()
        .filter(|(_, arbol, _)| !tiene_evidencia(filas, arbol))
        .cloned()
        .collect()
}

/// Parse one `git log --format=%H<TAB>%T<TAB>%s` line.
#[must_use]
pub fn parse_log_linea(linea: &str) -> Option<(String, String, String)> {
    let mut partes = linea.splitn(3, '\t');
    match (partes.next(), partes.next(), partes.next()) {
        (Some(sha), Some(arbol), Some(asunto)) if !sha.is_empty() => {
            Some((sha.to_string(), arbol.to_string(), asunto.to_string()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use serde_json::json;

    fn roja(arbol: &str, sha: &str, fallos: &[&str]) -> FilaJuez {
        FilaJuez {
            resultado: "rojo".to_string(),
            modo: "completa".to_string(),
            arbol: arbol.to_string(),
            sha: sha.to_string(),
            tests: Some(HashMap::from([("tests".to_string(), json!(10))])),
            fallos: fallos.iter().map(ToString::to_string).collect(),
            verde: false,
            ..FilaJuez::default()
        }
    }

    fn verde(arbol: &str, sha: &str) -> FilaJuez {
        FilaJuez {
            resultado: "ok".to_string(),
            modo: "completa".to_string(),
            arbol: arbol.to_string(),
            sha: sha.to_string(),
            verde: true,
            ..FilaJuez::default()
        }
    }

    #[test]
    fn rojo_real_pide_conteo_y_fallos_sin_infra() {
        assert!(rojo_real(&roja("t", "s", &["a"])));
        let mut sin_fallos = roja("t", "s", &[]);
        assert!(!rojo_real(&sin_fallos));
        sin_fallos.motivo = Some("sin-resultados: vacio".to_string());
        assert!(!rojo_real(&sin_fallos));
        let mut cache = roja("t", "s", &["a"]);
        cache.modo = "cache".to_string();
        assert!(!rojo_real(&cache));
    }

    #[test]
    fn rojo_real_acepta_el_conteo_del_libro() {
        // The book writes `tests` as the JUnit summary
        // (`corridos`/`fallidos`/`errores`/`saltados`), with no `tests` key
        // inside: `test_gate_no_repite` rows must read as real red.
        let fila = FilaJuez {
            resultado: "rojo".to_string(),
            modo: "completa".to_string(),
            arbol: "t".to_string(),
            sha: "s".to_string(),
            tests: Some(HashMap::from([
                ("corridos".to_string(), json!(2299)),
                ("fallidos".to_string(), json!(0)),
                ("errores".to_string(), json!(0)),
                ("saltados".to_string(), json!(1)),
            ])),
            fallos: vec!["eco > ejemplo_falla".to_string()],
            verde: false,
            ..FilaJuez::default()
        };
        assert!(rojo_real(&fila));
    }

    #[test]
    fn seleccion_no_limpia_un_rojo_anterior() {
        let filas = vec![roja("t", "s", &["a"]), verde("t", "s2")];
        assert!(verde_vigente(&filas, "t", "completa").is_some());
        let al_reves = vec![verde("t", "s2"), roja("t", "s", &["a"])];
        assert!(verde_vigente(&al_reves, "t", "completa").is_none());
        assert_eq!(fallos_en(&al_reves, "t"), vec!["a".to_string()]);
        let solo_verde = vec![verde("t", "s")];
        assert!(fallos_en(&solo_verde, "t").is_empty());
        assert!(tiene_evidencia(&solo_verde, "t"));
        assert!(!tiene_evidencia(&solo_verde, "otro"));
    }

    #[test]
    fn clasificar_base_roja_solo_si_todo_falla_en_main() {
        let fila = roja("t1", "b", &["r"]);
        let cierra = clasificar("rojo", Some(&fila), &["r".to_string()]);
        assert!(cierra.base_roja && cierra.avisar_dueno);
        let abre = clasificar("rojo", Some(&fila), &["r".to_string(), "otro".to_string()]);
        assert!(abre.base_roja);
        let propia = clasificar(
            "rojo",
            Some(&roja("t1", "b", &["r", "mio"])),
            &["r".to_string()],
        );
        assert!(!propia.base_roja);
        assert!(!clasificar("ok", Some(&fila), &["r".to_string()]).base_roja);
        assert!(!clasificar("rojo", None, &["r".to_string()]).base_roja);
    }
}
