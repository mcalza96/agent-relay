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

use serde_json::Value;

/// Heading of the section where the dev answers for each affected caller.
pub const SECCION: &str = "## Llamadores";

/// Callers shown per function in the refusal.
const MAX_MOSTRADOS: usize = 4;

/// One changed public function with callers outside the diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Afectada {
    /// Function name as the structure tool lists it.
    pub funcion: String,
    /// `file:line` of the function.
    pub loc: String,
    /// Caller locations (`file:line`) in files the diff did not touch.
    pub llamadores: Vec<String>,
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

/// The functions of one `--diff --json` output whose body changed and that
/// have callers outside the diff. Empty when the output has no
/// `changed_symbols` (fail-open).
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
                .get("callers_outside_diff")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            (!llamadores.is_empty()).then_some(Afectada {
                funcion: c.get("symbol")?.as_str()?.to_string(),
                loc: c.get("loc")?.as_str()?.to_string(),
                llamadores,
            })
        })
        .collect()
}

/// The affected functions `reporte` does not answer for: one line of its
/// `## Llamadores` section must name the function.
#[must_use]
pub fn sin_respuesta<'a>(reporte: &str, afectadas: &'a [Afectada]) -> Vec<&'a Afectada> {
    let seccion =
        relay_engine_base::lanzador::mapa::cuerpo_de_seccion(reporte, SECCION).unwrap_or_default();
    afectadas
        .iter()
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

/// What a review lens reads about the changed code (LENTE-VERIFICA): the
/// same affected functions the delivery asked the dev about, then the
/// dev's answer from the report's `## Llamadores` section. The lens checks
/// those answers instead of searching the repository for the callers.
#[must_use]
pub fn para_revisar(afectadas: &[Afectada], reporte: Option<&str>) -> String {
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
            },
            Afectada {
                funcion: "muerta".into(),
                loc: "a.rs:9".into(),
                llamadores: vec!["c.rs:3".into()],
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
}
