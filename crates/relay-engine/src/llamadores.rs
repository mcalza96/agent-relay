//! Callers at delivery (LLAMADORES-AL-ENTREGAR): before a delivery is
//! recorded, every existing public function the diff changed and that is
//! called from a file the diff did not touch must be named in the report's
//! `## Llamadores` section, one line saying what the change does to those
//! callers (or why it does not reach them). Most returns of 2026-12-20 were
//! a caller outside the diff that the dev never read (#2219 `drenar.rs`,
//! #2227 `verificar.rs`, #2213 `revisar_aplicar.rs`); the lens found them
//! 25 minutes later.
//!
//! The structure comes from the delivery-diff program
//! ([`crate::mapa::DIFF_PROGRAMA`]): `--orient <file> --json` lists each
//! public function with its start line and its firm callers. The diff's
//! own hunks say which lines changed. Nothing here reads a language: a
//! function spans from its start line to the first later non-blank line
//! indented no deeper than it (closing brackets included).
//!
//! Fail-open, like the rest of the delivery map: no program, a failure, a
//! timeout or an unreadable output leave that file out and the delivery
//! proceeds. The run is capped in files and in total time.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use relay_git::arbol::Git;
use serde_json::Value;

use crate::lanzador::mapa::correr;
use crate::mapa::DIFF_PROGRAMA;

/// Heading of the section where the dev answers for each affected caller.
pub const SECCION: &str = "## Llamadores";

/// Most changed files asked about in one delivery.
pub const MAX_ARCHIVOS: usize = 12;

/// Hardest wait of one `--orient` call, in seconds.
pub const TOPE_ARCHIVO_S: u64 = 15;

/// Hardest wait of the whole run, in seconds: past it the remaining files
/// are left out (fail-open).
pub const TOPE_TOTAL_S: u64 = 45;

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

/// New-side line ranges (`start..=end`) of a `git diff -U0` text. A pure
/// deletion (`+c,0`) counts as the line it happened before.
#[must_use]
pub fn lineas_cambiadas(diff_u0: &str) -> Vec<(u32, u32)> {
    diff_u0
        .lines()
        .filter_map(|l| l.strip_prefix("@@ "))
        .filter_map(|l| l.split_whitespace().find(|p| p.starts_with('+')))
        .filter_map(|p| {
            let mut partes = p.trim_start_matches('+').splitn(2, ',');
            let inicio: u32 = partes.next()?.parse().ok()?;
            let n: u32 = partes.next().map_or(Some(1), |n| n.parse().ok())?;
            Some((inicio.max(1), inicio.max(1) + n.saturating_sub(1)))
        })
        .collect()
}

/// Last line (1-based) of the function starting at `inicio` in `texto`:
/// the first later non-blank line indented no deeper than the start line.
/// A line that opens with a closing bracket belongs to the function (the
/// signature's `) -> T {` and the body's `}`), except when it is the end.
#[must_use]
pub fn fin_de_funcion(texto: &str, inicio: u32) -> u32 {
    let lineas: Vec<&str> = texto.lines().collect();
    let Some(primera) = lineas.get(inicio.saturating_sub(1) as usize) else {
        return inicio;
    };
    let sangria = |l: &str| l.len() - l.trim_start().len();
    let base = sangria(primera);
    let mut n = inicio;
    for l in lineas.iter().skip(inicio as usize) {
        n += 1;
        if l.trim().is_empty() || sangria(l) > base {
            continue;
        }
        let t = l.trim_start();
        if t.starts_with('}') || t.starts_with("end") {
            return n;
        }
        if t.starts_with(')') || t.starts_with(']') || t.starts_with('{') {
            continue;
        }
        return n - 1;
    }
    n
}

/// The public functions of one `--orient <archivo> --json` output whose
/// span intersects `cambiadas`, with their callers outside `tocados`.
#[must_use]
pub fn afectadas_de(
    orient: &Value,
    archivo: &str,
    texto: &str,
    cambiadas: &[(u32, u32)],
    tocados: &BTreeSet<String>,
) -> Vec<Afectada> {
    let Some(funciones) = orient.get("public_functions").and_then(Value::as_array) else {
        return Vec::new();
    };
    let fuera = |loc: &str| {
        let f = loc.rsplit_once(':').map_or(loc, |(f, _)| f);
        !tocados.contains(f)
    };
    funciones
        .iter()
        .filter_map(|f| {
            let funcion = f.get("symbol")?.as_str()?.to_string();
            let loc = f.get("loc")?.as_str()?.to_string();
            let (de, linea) = loc.rsplit_once(':')?;
            if de != archivo {
                return None;
            }
            let inicio: u32 = linea.parse().ok()?;
            let fin = fin_de_funcion(texto, inicio);
            if !cambiadas.iter().any(|(a, b)| *a <= fin && *b >= inicio) {
                return None;
            }
            let llamadores: Vec<String> = f
                .get("first")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .filter(|l| fuera(l))
                .map(str::to_string)
                .collect();
            (!llamadores.is_empty()).then_some(Afectada {
                funcion,
                loc,
                llamadores,
            })
        })
        .collect()
}

/// The affected functions `reporte` does not answer for: one line of its
/// `## Llamadores` section must name the function.
#[must_use]
pub fn sin_respuesta<'a>(reporte: &str, afectadas: &'a [Afectada]) -> Vec<&'a Afectada> {
    let seccion = crate::mapa::cuerpo_de_seccion(reporte, SECCION).unwrap_or_default();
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

/// Production entry: the affected functions of the delivered `sha` in
/// `worktree` against `base`, asking the structure program per file.
#[must_use]
pub fn de_entrega(git: &dyn Git, worktree: &Path, base: &str, sha: &str) -> Vec<Afectada> {
    de_entrega_con(git, worktree, base, sha, |args, dir, tope| {
        correr(DIFF_PROGRAMA, args, dir, tope)
    })
}

/// [`de_entrega`] with the structure program injected (tests run a stub).
pub fn de_entrega_con(
    git: &dyn Git,
    worktree: &Path,
    base: &str,
    sha: &str,
    mut orient: impl FnMut(&[String], &str, Duration) -> Result<String, &'static str>,
) -> Vec<Afectada> {
    let rango = format!("{base}..{sha}");
    let lista = |filtro: &str| -> BTreeSet<String> {
        git.correr(worktree, &["diff", "--name-only", filtro, &rango])
            .map(|s| {
                s.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let tocados = lista("--diff-filter=ACMRD");
    let modificados = lista("--diff-filter=M");
    let inicio = Instant::now();
    let dir = worktree.to_string_lossy().into_owned();
    let mut afectadas = Vec::new();
    for archivo in modificados.iter().take(MAX_ARCHIVOS) {
        let resta = Duration::from_secs(TOPE_TOTAL_S).saturating_sub(inicio.elapsed());
        if resta.is_zero() {
            break;
        }
        let Ok(diff) = git.correr(worktree, &["diff", "-U0", &rango, "--", archivo]) else {
            continue;
        };
        let cambiadas = lineas_cambiadas(&diff);
        if cambiadas.is_empty() {
            continue;
        }
        let Ok(texto) = std::fs::read_to_string(worktree.join(archivo)) else {
            continue;
        };
        let args = vec![
            "--orient".to_string(),
            archivo.clone(),
            "--json".to_string(),
        ];
        let tope = resta.min(Duration::from_secs(TOPE_ARCHIVO_S));
        let Some(salida) = orient(&args, &dir, tope)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        else {
            continue;
        };
        afectadas.extend(afectadas_de(&salida, archivo, &texto, &cambiadas, &tocados));
    }
    afectadas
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FUENTE: &str = "pub fn a(\n    x: u32,\n) -> u32 {\n    x + 1\n}\n\nfn privada() {}\n\npub fn b() {\n    todo!()\n}\n";

    #[test]
    fn hunks_give_new_side_ranges() {
        let diff = "@@ -3,2 +3,3 @@ fn a\n+x\n@@ -10 +11 @@\n@@ -20,4 +21,0 @@\n";
        assert_eq!(lineas_cambiadas(diff), vec![(3, 5), (11, 11), (21, 21)]);
    }

    #[test]
    fn a_function_ends_at_its_closing_bracket_not_its_signature() {
        assert_eq!(fin_de_funcion(FUENTE, 1), 5);
        assert_eq!(fin_de_funcion(FUENTE, 9), 11);
    }

    #[test]
    fn only_changed_functions_with_outside_callers_are_affected() {
        let orient = json!({"public_functions": [
            {"symbol": "a", "loc": "src/x.rs:1", "first": ["src/otro.rs:4", "src/x.rs:20"]},
            {"symbol": "b", "loc": "src/x.rs:9", "first": ["src/tocado.rs:2"]},
        ]});
        let tocados: BTreeSet<String> = ["src/x.rs", "src/tocado.rs"]
            .into_iter()
            .map(str::to_string)
            .collect();
        // Line 4 is inside `a`; line 10 inside `b`, whose only caller is in the diff.
        let afectadas = afectadas_de(&orient, "src/x.rs", FUENTE, &[(4, 4), (10, 10)], &tocados);
        assert_eq!(
            afectadas,
            vec![Afectada {
                funcion: "a".into(),
                loc: "src/x.rs:1".into(),
                llamadores: vec!["src/otro.rs:4".into()],
            }]
        );
        // A change only in the private function between them touches neither.
        assert!(afectadas_de(&orient, "src/x.rs", FUENTE, &[(7, 7)], &tocados).is_empty());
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
}
