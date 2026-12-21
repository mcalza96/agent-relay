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

/// Time notices as they go into the gate event row.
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

/// The row as recorded: the single size gate of the book.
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

/// ROJO-DEL-FLUJO: whether a dev-side red of `ticket` is the flow's and
/// not its code's. Since the latest merge-gate row (`etapa` `mergear`),
/// which must be green (main passes every test), each of `fallos` also
/// failed in a dev-side run (`etapa` `entrega`) of another ticket: a red
/// shared by unrelated trees while main is green comes from how the dev
/// runs are made, not from any of them (2026-12-20: one environment leak
/// failed the same four tests in 28 deliveries of different tickets, and
/// every one went back to its dev as a rework). All or nothing, like the
/// inherited red: `Some(fallos)` only when every failure is shared.
/// `filas` are the book rows, oldest first.
#[must_use]
pub fn rojo_del_flujo(filas: &[Value], ticket: &str, fallos: &[String]) -> Option<Vec<String>> {
    if fallos.is_empty() || ticket.is_empty() {
        return None;
    }
    let texto = |f: &Value, k: &str| f.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    // A `cache` row repeats an earlier verdict of the same tree: the last
    // real merge verdict decides.
    let ultimo_merge = filas
        .iter()
        .rposition(|f| texto(f, "etapa") == "mergear" && texto(f, "resultado") != "cache")?;
    let merge = filas[ultimo_merge].as_object()?;
    if !crate::delivery::green(merge) {
        return None;
    }
    let ajenos: Vec<&Value> = filas[ultimo_merge + 1..]
        .iter()
        .filter(|f| texto(f, "etapa") == "entrega")
        .filter(|f| !texto(f, "ticket").is_empty() && texto(f, "ticket") != ticket)
        .collect();
    let compartido = |test: &String| {
        ajenos.iter().any(|f| {
            f.get("fallos")
                .and_then(Value::as_array)
                .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(test.as_str())))
        })
    };
    fallos.iter().all(compartido).then(|| fallos.to_vec())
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

    fn libro(filas: &[(&str, &str, &str, &[&str])]) -> Vec<Value> {
        filas
            .iter()
            .map(|(etapa, ticket, resultado, fallos)| {
                let modo = if *etapa == "mergear" {
                    "completa"
                } else {
                    "seleccion"
                };
                json!({"etapa": etapa, "ticket": ticket, "resultado": resultado,
                       "modo": modo, "sha": "a".repeat(40), "salida_por_hilo": true,
                       "tests": {"corridos": 10, "fallidos": fallos.len()},
                       "fallos": fallos})
            })
            .collect()
    }

    /// ROJO-DEL-FLUJO: a red another ticket's dev run shares, with main
    /// green, is the flow's; one the dev's tree alone shows is its own.
    #[test]
    fn rojo_del_flujo_pide_otro_ticket_y_main_verde() {
        let a = ["crate > modulo::un_test".to_string()];
        let filas = libro(&[
            ("mergear", "", "ok", &[]),
            ("entrega", "OTRO", "rojo", &["crate > modulo::un_test"]),
        ]);
        assert_eq!(rojo_del_flujo(&filas, "MIO", &a), Some(a.to_vec()));
        // A cached merge row after the real verdict changes nothing.
        let con_cache = libro(&[
            ("mergear", "", "ok", &[]),
            ("entrega", "OTRO", "rojo", &["crate > modulo::un_test"]),
            ("mergear", "", "cache", &[]),
        ]);
        assert_eq!(rojo_del_flujo(&con_cache, "MIO", &a), Some(a.to_vec()));
        // Only my own earlier red: the red is mine.
        let solo_mio = libro(&[
            ("mergear", "", "ok", &[]),
            ("entrega", "MIO", "rojo", &["crate > modulo::un_test"]),
        ]);
        assert_eq!(rojo_del_flujo(&solo_mio, "MIO", &a), None);
        // Shared before the last merge gate only: main was re-proven since.
        let viejo = libro(&[
            ("entrega", "OTRO", "rojo", &["crate > modulo::un_test"]),
            ("mergear", "", "ok", &[]),
        ]);
        assert_eq!(rojo_del_flujo(&viejo, "MIO", &a), None);
        // Main itself red: not the flow's to excuse.
        let main_rojo = libro(&[
            ("mergear", "", "rojo", &["crate > modulo::un_test"]),
            ("entrega", "OTRO", "rojo", &["crate > modulo::un_test"]),
        ]);
        assert_eq!(rojo_del_flujo(&main_rojo, "MIO", &a), None);
        // All or nothing: one failure nobody else has keeps the red mine.
        let dos = [
            "crate > modulo::un_test".to_string(),
            "crate > otro::test".to_string(),
        ];
        assert_eq!(rojo_del_flujo(&filas, "MIO", &dos), None);
    }
}
