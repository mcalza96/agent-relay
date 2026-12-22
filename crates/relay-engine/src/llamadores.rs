//! Callers at delivery (LLAMADORES-AL-ENTREGAR): before a delivery is
//! recorded, every existing function whose body the diff changed and that
//! is called from a file the diff did not touch must be named in the
//! report's `## Llamadores` section, one line saying what the change does
//! to those callers (or why it does not reach them). Most returns of
//! 2026-12-20 were a caller outside the diff that the dev never read
//! (#2219 `drenar.rs`, #2227 `verificar.rs`, #2213 `revisar_aplicar.rs`);
//! the lens found them 25 minutes later.
//!
//! The structure comes from the output the delivery already has: the
//! `[mapa] duplicados` command (`mcview --diff {base} --json`) lists the
//! `changed_symbols` with their callers outside the diff
//! (LLAMADORES-CHANGED-SYMBOLS). Only a `body` change counts: a changed
//! signature already breaks its callers at build time.
//!
//! Fail-open, like the rest of the delivery map: an output without
//! `changed_symbols` (an older program, a text provider, a failure) asks
//! for nothing and the delivery proceeds.
//!
//! The same output's `untouched_arms` (LENTE-BRAZOS-SIN-TOCAR) names the
//! sibling arms of a changed body that the diff did not touch. They are
//! shown only to the behavior lens, never demanded from the dev: an arm
//! needs no `## Llamadores` answer, and a missing, empty or malformed
//! field changes no prompt.

use serde_json::Value;

/// Heading of the section where the dev answers for each affected caller.
pub const SECCION: &str = "## Llamadores";

/// Callers shown per function in the refusal.
const MAX_MOSTRADOS: usize = 4;

/// One sibling arm of a changed body that the diff did not touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrazoSinTocar {
    /// `file:line` of the arm.
    pub loc: String,
    /// The arm pattern or condition as the structure tool lists it.
    pub brazo: String,
}

/// One changed public function with callers outside the diff, untouched
/// sibling arms, or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Afectada {
    /// Function name as the structure tool lists it.
    pub funcion: String,
    /// `file:line` of the function.
    pub loc: String,
    /// Caller locations (`file:line`) in files the diff did not touch.
    pub llamadores: Vec<String>,
    /// Sibling arms the diff did not touch (`untouched_arms`).
    pub brazos_sin_tocar: Vec<BrazoSinTocar>,
}

impl Afectada {
    /// `funcion (loc) ← caller, caller (+N)`: the line the refusal shows.
    #[must_use]
    pub fn linea(&self) -> String {
        let mostrados: Vec<&str> = self
            .llamadores
            .iter()
            .take(MAX_MOSTRADOS)
            .map(String::as_str)
            .collect();
        let resto = self.llamadores.len().saturating_sub(MAX_MOSTRADOS);
        let mas = if resto > 0 {
            format!(" (+{resto})")
        } else {
            String::new()
        };
        format!(
            "{} ({}) ← {}{mas}",
            self.funcion,
            self.loc,
            mostrados.join(", ")
        )
    }
}

/// The untouched arms of one changed symbol. Fail-open: a missing field,
/// a non-array value or a malformed entry yields no arm, never a failure.
fn brazos_sin_tocar(c: &Value) -> Vec<BrazoSinTocar> {
    let Some(brazos) = c.get("untouched_arms").and_then(Value::as_array) else {
        return Vec::new();
    };
    brazos
        .iter()
        .filter_map(|b| {
            let loc = b.get("loc")?.as_str()?.to_string();
            let brazo = b.get("arm")?.as_str()?.to_string();
            (!loc.is_empty() && !brazo.is_empty()).then_some(BrazoSinTocar { loc, brazo })
        })
        .collect()
}

/// The functions of one `--diff --json` output whose body changed and that
/// have callers outside the diff or untouched sibling arms. Empty when the
/// output has no `changed_symbols` (fail-open).
#[must_use]
pub fn de_diff(salida: &Value) -> Vec<Afectada> {
    let Some(cambiados) = salida.get("changed_symbols").and_then(Value::as_array) else {
        return Vec::new();
    };
    cambiados
        .iter()
        .filter(|c| c.get("change").and_then(Value::as_str) == Some("body"))
        .filter_map(|c| {
            let llamadores: Vec<String> = c
                .get("callers_outside_diff")
                .and_then(Value::as_array)
                .map(|externos| {
                    externos
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let brazos_sin_tocar = brazos_sin_tocar(c);
            if llamadores.is_empty() && brazos_sin_tocar.is_empty() {
                return None;
            }
            Some(Afectada {
                funcion: c.get("symbol")?.as_str()?.to_string(),
                loc: c.get("loc")?.as_str()?.to_string(),
                llamadores,
                brazos_sin_tocar,
            })
        })
        .collect()
}

/// The affected functions `reporte` does not answer for: one line of its
/// `## Llamadores` section must name the function. Only a function with
/// callers outside the diff needs an answer; untouched arms alone never
/// raise a new requirement for the dev.
#[must_use]
pub fn sin_respuesta<'a>(reporte: &str, afectadas: &'a [Afectada]) -> Vec<&'a Afectada> {
    let seccion =
        relay_engine_base::lanzador::mapa::cuerpo_de_seccion(reporte, SECCION).unwrap_or_default();
    afectadas
        .iter()
        .filter(|a| !a.llamadores.is_empty())
        .filter(|a| !seccion.lines().any(|l| contiene_nombre(l, &a.funcion)))
        .collect()
}

/// `linea` names `nombre` as a whole identifier (not as part of a longer one).
fn contiene_nombre(linea: &str, nombre: &str) -> bool {
    let es_id = |c: char| c.is_alphanumeric() || c == '_';
    linea.match_indices(nombre).any(|(i, _)| {
        let antes = linea[..i].chars().next_back();
        let despues = linea[i + nombre.len()..].chars().next();
        !antes.is_some_and(es_id) && !despues.is_some_and(es_id)
    })
}

/// The refusal for the unanswered functions, or `None` when every one is
/// answered.
#[must_use]
pub fn rechazo(pendientes: &[&Afectada]) -> Option<String> {
    if pendientes.is_empty() {
        return None;
    }
    let lineas: Vec<String> = pendientes.iter().map(|a| a.linea()).collect();
    Some(format!(
        "{} función(es) existente(s) que cambiaste tienen llamadores fuera de tu diff: {}. \
         Lee cada llamador y agrega al reporte la sección `{SECCION}` con una línea por función \
         (función → qué cambia para sus llamadores, o por qué no les afecta)",
        lineas.len(),
        lineas.join("; ")
    ))
}

/// The caller section of [`para_revisar`]: the affected functions and the
/// dev's answer. With no function it says so, without adding any claim
/// about untouched arms.
fn seccion_llamadores(afectadas: &[Afectada], reporte: Option<&str>) -> String {
    if afectadas.is_empty() {
        return "No existing function body changed with callers outside the diff.\n".to_string();
    }
    let lista: Vec<String> = afectadas
        .iter()
        .map(|a| format!("- {}", a.linea()))
        .collect();
    let respuesta = reporte
        .and_then(|r| relay_engine_base::lanzador::mapa::cuerpo_de_seccion(r, SECCION))
        .unwrap_or_else(|| "(the report has no such section)".to_string());
    format!(
        "Changed function bodies with callers outside the diff:\n\n{}\n\n\
         The dev's answer (`{SECCION}` of the report):\n\n{}\n",
        lista.join("\n"),
        respuesta.trim()
    )
}

/// The untouched arms section: one short list per function, bounded like
/// the callers (`MAX_MOSTRADOS` shown, the rest counted).
fn seccion_brazos(afectadas: &[&Afectada]) -> String {
    let mut lineas: Vec<String> = Vec::new();
    for a in afectadas {
        let resto = a.brazos_sin_tocar.len().saturating_sub(MAX_MOSTRADOS);
        for brazo in a.brazos_sin_tocar.iter().take(MAX_MOSTRADOS) {
            lineas.push(format!(
                "- {} ({}): {} {}",
                a.funcion, a.loc, brazo.loc, brazo.brazo
            ));
        }
        if resto > 0 {
            lineas.push(format!(
                "- {} ({}): (+{resto} more untouched arms)",
                a.funcion, a.loc
            ));
        }
    }
    format!(
        "\nUntouched sibling arms in changed function bodies (the diff changed \
         another arm of each function; check whether each arm below needed \
         the same change):\n\n{}\n",
        lineas.join("\n")
    )
}

/// What a review lens reads about the changed code (LENTE-VERIFICA): the
/// same affected functions the delivery asked the dev about, then the
/// dev's answer from the report's `## Llamadores` section. The lens checks
/// those answers instead of searching the repository for the callers.
/// When any affected function has untouched arms, the behavior lens also
/// reads them as a short list (LENTE-BRAZOS-SIN-TOCAR); with none, the
/// text is exactly what it was before that field existed.
#[must_use]
pub fn para_revisar(afectadas: &[Afectada], reporte: Option<&str>) -> String {
    let con_brazos: Vec<&Afectada> = afectadas
        .iter()
        .filter(|a| !a.brazos_sin_tocar.is_empty())
        .collect();
    if con_brazos.is_empty() {
        return seccion_llamadores(afectadas, reporte);
    }
    let con_llamadores: Vec<Afectada> = afectadas
        .iter()
        .filter(|a| !a.llamadores.is_empty())
        .cloned()
        .collect();
    let mut salida = seccion_llamadores(&con_llamadores, reporte);
    salida.push_str(&seccion_brazos(&con_brazos));
    salida
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_body_changes_with_outside_callers_are_affected() {
        let salida = json!({"verdict": "clean", "changed_symbols": [
            {"symbol": "a", "loc": "src/x.rs:1", "end_line": 5, "change": "body",
             "callers_outside_diff": ["src/otro.rs:4"], "callers_total": 2},
            {"symbol": "b", "loc": "src/x.rs:9", "end_line": 11, "change": "signature",
             "callers_outside_diff": ["src/otro.rs:7"], "callers_total": 1},
            {"symbol": "c", "loc": "src/x.rs:13", "end_line": 15, "change": "body",
             "callers_outside_diff": [], "callers_total": 1},
        ]});
        assert_eq!(
            de_diff(&salida),
            vec![Afectada {
                funcion: "a".into(),
                loc: "src/x.rs:1".into(),
                llamadores: vec!["src/otro.rs:4".into()],
                brazos_sin_tocar: vec![],
            }]
        );
    }

    #[test]
    fn an_output_without_changed_symbols_asks_for_nothing() {
        assert!(de_diff(&json!({"verdict": "clean", "duplicacion_introducida": []})).is_empty());
        assert!(de_diff(&Value::Null).is_empty());
    }

    #[test]
    fn the_report_answers_by_whole_function_name() {
        let afectadas = vec![
            Afectada {
                funcion: "leer".into(),
                loc: "a.rs:1".into(),
                llamadores: vec!["b.rs:2".into()],
                brazos_sin_tocar: vec![],
            },
            Afectada {
                funcion: "muerta".into(),
                loc: "a.rs:9".into(),
                llamadores: vec!["c.rs:3".into()],
                brazos_sin_tocar: vec![],
            },
        ];
        let reporte = "# R\n\n## Llamadores\n\nleer_todo → nada\nmuerta → verificar.rs la lee igual\n\n## Otra\nleer\n";
        let pendientes = sin_respuesta(reporte, &afectadas);
        assert_eq!(pendientes.len(), 1);
        assert_eq!(pendientes[0].funcion, "leer");
        let msg = rechazo(&pendientes).unwrap_or_default();
        assert!(msg.contains("leer (a.rs:1) ← b.rs:2"), "{msg}");
        assert!(rechazo(&[]).is_none());
    }

    #[test]
    fn the_lens_reads_the_affected_functions_and_the_dev_answer() {
        let afectadas = vec![Afectada {
            funcion: "decidir".into(),
            loc: "src/dec.rs:1".into(),
            llamadores: vec!["src/app.rs:7".into()],
            brazos_sin_tocar: vec![],
        }];
        let con = para_revisar(
            &afectadas,
            Some("# R\n\n## Llamadores\n\ndecidir → app.rs sigue igual\n"),
        );
        assert!(
            con.contains("- decidir (src/dec.rs:1) ← src/app.rs:7"),
            "{con}"
        );
        assert!(con.contains("decidir → app.rs sigue igual"), "{con}");
        let sin = para_revisar(&afectadas, None);
        assert!(sin.contains("(the report has no such section)"), "{sin}");
        assert!(para_revisar(&[], None).starts_with("No existing function body changed"));
    }

    #[test]
    fn two_untouched_arms_appear_in_the_behavior_prompt_with_their_lines() {
        let salida = json!({"verdict": "clean", "changed_symbols": [
            {"symbol": "decidir", "loc": "src/dec.rs:1", "end_line": 30, "change": "body",
             "callers_outside_diff": ["src/app.rs:7"], "callers_total": 2,
             "untouched_arms": [
                 {"loc": "src/dec.rs:20", "arm": "Estado::B"},
                 {"loc": "src/dec.rs:24", "arm": "Estado::C"},
             ]},
        ]});
        let afectadas = de_diff(&salida);
        assert_eq!(afectadas.len(), 1);
        assert_eq!(
            afectadas[0].brazos_sin_tocar,
            vec![
                BrazoSinTocar {
                    loc: "src/dec.rs:20".into(),
                    brazo: "Estado::B".into(),
                },
                BrazoSinTocar {
                    loc: "src/dec.rs:24".into(),
                    brazo: "Estado::C".into(),
                },
            ]
        );
        let prompt = para_revisar(&afectadas, None);
        assert!(prompt.contains("decidir"), "{prompt}");
        assert!(prompt.contains("src/dec.rs:20"), "{prompt}");
        assert!(prompt.contains("Estado::B"), "{prompt}");
        assert!(prompt.contains("src/dec.rs:24"), "{prompt}");
        assert!(prompt.contains("Estado::C"), "{prompt}");
        assert!(prompt.contains("needed the same change"), "{prompt}");
    }

    #[test]
    fn a_function_without_outside_callers_but_with_untouched_arms_also_appears() {
        let salida = json!({"verdict": "clean", "changed_symbols": [
            {"symbol": "decidir", "loc": "src/dec.rs:1", "end_line": 30, "change": "body",
             "callers_outside_diff": [], "callers_total": 1,
             "untouched_arms": [{"loc": "src/dec.rs:20", "arm": "Estado::B"}]},
            {"symbol": "renombrada", "loc": "src/dec.rs:40", "end_line": 44, "change": "signature",
             "callers_outside_diff": [],
             "untouched_arms": [{"loc": "src/dec.rs:42", "arm": "Nunca"}]},
        ]});
        let afectadas = de_diff(&salida);
        // Only the body change appears; the signature change (whose callers
        // break at build time) does not, arms or not.
        assert_eq!(afectadas.len(), 1);
        assert!(afectadas[0].llamadores.is_empty());
        let prompt = para_revisar(&afectadas, None);
        assert!(prompt.contains("src/dec.rs:20 Estado::B"), "{prompt}");
        assert!(!prompt.contains("Nunca"), "{prompt}");
        // No new requirement for the dev: arms alone ask for no answer.
        assert!(sin_respuesta("# R\n", &afectadas).is_empty());
        assert!(rechazo(&sin_respuesta("# R\n", &afectadas)).is_none());
    }

    #[test]
    fn without_untouched_arms_the_prompt_is_identical_to_today() {
        // The exact text `para_revisar` produced before the field existed.
        let esperado = "Changed function bodies with callers outside the diff:\n\n\
            - a (src/x.rs:1) ← src/otro.rs:4\n\n\
            The dev's answer (`## Llamadores` of the report):\n\n\
            (the report has no such section)\n";
        for salida in [
            json!({"changed_symbols": [
                {"symbol": "a", "loc": "src/x.rs:1", "change": "body",
                 "callers_outside_diff": ["src/otro.rs:4"]},
            ]}),
            json!({"changed_symbols": [
                {"symbol": "a", "loc": "src/x.rs:1", "change": "body",
                 "callers_outside_diff": ["src/otro.rs:4"], "untouched_arms": []},
            ]}),
            // Unexpected formats are fail-open: same text, no arms invented.
            json!({"changed_symbols": [
                {"symbol": "a", "loc": "src/x.rs:1", "change": "body",
                 "callers_outside_diff": ["src/otro.rs:4"], "untouched_arms": "basura"},
            ]}),
            json!({"changed_symbols": [
                {"symbol": "a", "loc": "src/x.rs:1", "change": "body",
                 "callers_outside_diff": ["src/otro.rs:4"],
                 "untouched_arms": [{"loc": "src/x.rs:3"}, "texto", 42,
                                    {"loc": "", "arm": "Vacio"}]},
            ]}),
        ] {
            let afectadas = de_diff(&salida);
            assert_eq!(para_revisar(&afectadas, None), esperado, "{salida}");
        }
        // And with no affected function at all, the closing line is unchanged.
        assert_eq!(
            para_revisar(&[], None),
            "No existing function body changed with callers outside the diff.\n"
        );
    }

    #[test]
    fn the_untouched_arms_list_is_bounded_like_the_callers() {
        let brazos_sin_tocar: Vec<BrazoSinTocar> = (0..6)
            .map(|i| BrazoSinTocar {
                loc: format!("src/dec.rs:{}", 20 + i),
                brazo: format!("Estado::{i}"),
            })
            .collect();
        let afectadas = vec![Afectada {
            funcion: "decidir".into(),
            loc: "src/dec.rs:1".into(),
            llamadores: vec![],
            brazos_sin_tocar,
        }];
        let prompt = para_revisar(&afectadas, None);
        assert!(prompt.contains("Estado::3"), "{prompt}");
        assert!(!prompt.contains("Estado::4"), "{prompt}");
        assert!(!prompt.contains("Estado::5"), "{prompt}");
        assert!(prompt.contains("(+2 more untouched arms)"), "{prompt}");
    }
}
