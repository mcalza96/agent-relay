//! Duplicate warning at delivery (MAPA-DUPLICADOS-ENTREGA): `entregar`
//! runs the `[mapa] duplicados` command of the project config over the
//! dev's diff and leaves its lines in the delivery report under
//! `## Posibles duplicados`. It is a warning, never a refusal: the gate
//! gains no new check and the PM decides.
//!
//! The core names no tool: the command template comes from config and
//! `{worktree}`/`{base}` become whole argv entries, never a shell string
//! (the spawn/wait/pipe draining is `lanzador::mapa::correr`, shared with
//! the launch map). Fail-open: a missing table or key, a missing program,
//! a failure, a timeout or an empty output all append one
//! `Duplicados no revisados: motivo=…` line to the report instead of the
//! section, and the delivery proceeds exactly as without this step.
//! Every run leaves one measurement event (provider, candidates, chars,
//! ms, or omitted reason) in the launcher tick log.

use std::path::Path;
use std::time::{Duration, Instant};

use relay_config::proyecto::MapaCfg;

use crate::lanzador::mapa::{correr, partir};

/// Post-compaction map (MAPA-COMPACTACION): the primitive lives with
/// the launch map's spawn/wait machinery; see
/// [`crate::lanzador::mapa::tras_compactar`].
pub use crate::lanzador::mapa::tras_compactar;

/// What one duplicate-warning run measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resultado {
    /// Program the `duplicados` template names (`"-"` without config).
    pub proveedor: String,
    /// Candidate lines kept (`0` when omitted).
    pub candidatos: usize,
    /// Output chars kept (`0` when omitted).
    pub chars: usize,
    /// Why the warning was omitted (`None` when the section is written).
    pub motivo: Option<&'static str>,
    /// Wall time of the whole attempt, in milliseconds.
    pub ms: u128,
    /// Provider output kept for the report section (`None` when omitted).
    pub cuerpo: Option<String>,
}

/// Program plus argv with `{worktree}` and `{base}` replaced by whole
/// values; `None` without a program or without a `duplicados` command.
#[must_use]
pub fn argv_duplicados(comando: &str, worktree: &str, base: &str) -> Option<(String, Vec<String>)> {
    let mut partes = partir(comando).into_iter();
    let programa = partes.next().filter(|p| !p.is_empty())?;
    let args = partes
        .map(|p| p.replace("{worktree}", worktree).replace("{base}", base))
        .collect();
    Some((programa, args))
}

/// Run `[mapa] duplicados` once over the delivery diff. Never waits past
/// `timeout_s`; the returned measurement always describes the attempt.
#[must_use]
pub fn duplicados(cfg: Option<&MapaCfg>, worktree: &str, base: &str) -> Resultado {
    let inicio = Instant::now();
    let fin = |proveedor: &str,
               candidatos: usize,
               chars: usize,
               motivo: Option<&'static str>,
               cuerpo: Option<String>|
     -> Resultado {
        Resultado {
            proveedor: proveedor.to_string(),
            candidatos,
            chars,
            motivo,
            ms: inicio.elapsed().as_millis(),
            cuerpo,
        }
    };
    let Some(cfg) = cfg else {
        return fin("-", 0, 0, Some("sin-config"), None);
    };
    let Some(comando) = cfg.duplicados.as_deref().filter(|s| !s.trim().is_empty()) else {
        return fin("-", 0, 0, Some("sin-config"), None);
    };
    let Some((programa, args)) = argv_duplicados(comando, worktree, base) else {
        return fin("-", 0, 0, Some("vacio"), None);
    };
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    match correr(&programa, &args, worktree, tope) {
        Ok(salida) => {
            let recorte: String = salida.chars().take(max).collect();
            let recorte = recorte.trim().to_string();
            if recorte.is_empty() {
                return fin(&programa, 0, 0, Some("vacio"), None);
            }
            let candidatos = recorte.lines().filter(|l| !l.trim().is_empty()).count();
            let chars = recorte.chars().count();
            fin(&programa, candidatos, chars, None, Some(recorte))
        }
        Err(motivo) => fin(&programa, 0, 0, Some(motivo), None),
    }
}

/// One line per run in the tick log: provider, candidates, chars and
/// time (or why the warning was omitted). Single line: the provider is
/// restricted to filename characters, like the launch map's event.
pub fn registrar(root: &Path, resultado: &Resultado) {
    let proveedor: String = resultado
        .proveedor
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    let linea = match resultado.motivo {
        None => format!(
            "mapa-duplicados proveedor={proveedor} candidatos={} chars={} ms={}",
            resultado.candidatos, resultado.chars, resultado.ms
        ),
        Some(motivo) => format!(
            "mapa-duplicados omitido proveedor={proveedor} motivo={motivo} ms={}",
            resultado.ms
        ),
    };
    crate::consumidor::linea(
        &crate::lanzador::tick::qdir(root).join(crate::lanzador::tick::TICK_LOG),
        &linea,
    );
}

/// The report block for one run: the section with the provider lines, or
/// the single fail-open line naming the motive.
#[must_use]
pub fn bloque(resultado: &Resultado) -> String {
    match &resultado.cuerpo {
        Some(cuerpo) => format!("## Posibles duplicados\n\n{}\n", cuerpo.trim()),
        None => format!(
            "Duplicados no revisados: motivo={}\n",
            resultado.motivo.unwrap_or("fallo")
        ),
    }
}

/// `texto` with any previous duplicate block (section or fail-open line)
/// replaced by this run's, appended at the end. Re-delivering the same
/// commit therefore never stacks sections.
#[must_use]
pub fn en_el_reporte(texto: &str, resultado: &Resultado) -> String {
    let mut conservado: Vec<&str> = Vec::new();
    let mut dentro = false;
    for linea in texto.lines() {
        let recorte = linea.trim();
        if recorte == "## Posibles duplicados" {
            dentro = true;
            continue;
        }
        if dentro {
            if recorte.starts_with("## ") {
                dentro = false;
            } else {
                continue;
            }
        }
        if linea.starts_with("Duplicados no revisados:") {
            continue;
        }
        conservado.push(linea);
    }
    while conservado.last().is_some_and(|l| l.trim().is_empty()) {
        conservado.pop();
    }
    let base = conservado.join("\n");
    if base.is_empty() {
        bloque(resultado)
    } else {
        format!("{base}\n\n{}", bloque(resultado))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn resultado(cuerpo: Option<&str>, motivo: Option<&'static str>) -> Resultado {
        Resultado {
            proveedor: "doble".to_string(),
            candidatos: cuerpo.map_or(0, |c| c.lines().count()),
            chars: cuerpo.map_or(0, str::len),
            motivo,
            ms: 1,
            cuerpo: cuerpo.map(str::to_string),
        }
    }

    #[test]
    fn el_reporte_reemplaza_el_bloque_sin_apilarlo() {
        let texto = "# R\n\n## Decisiones fuera del ticket\n\nNinguna.\n";
        let ok = resultado(Some("nuevo a -> b.rs:1"), None);
        let una = en_el_reporte(texto, &ok);
        let dos = en_el_reporte(&una, &ok);
        assert_eq!(una, dos, "{una}");
        assert_eq!(una.matches("## Posibles duplicados").count(), 1, "{una}");
        let fallo = resultado(None, Some("fallo"));
        let tres = en_el_reporte(&dos, &fallo);
        assert!(!tres.contains("## Posibles duplicados"), "{tres}");
        assert!(
            tres.contains("Duplicados no revisados: motivo=fallo"),
            "{tres}"
        );
        assert_eq!(en_el_reporte(&tres, &fallo), tres, "{tres}");
    }
}
