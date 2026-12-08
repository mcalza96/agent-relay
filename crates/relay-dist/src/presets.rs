//! Gate presets of `dist install` (RUST-92B-INSTALL): parity port of the
//! preset half of `dist/install.py`.
//!
//! Detection reads the project root files; preset texts come from the
//! `templates/gate` dir the bridge resolves. The interactive prompt, the
//! write into the gate config and the `contrato.main` matrix stay in the
//! Python bridge (gate-contract owned; see `instalar` docs).

use std::path::Path;

/// Gate preset per ecosystem (parity with `dist.install.PRESETS`).
pub const PRESETS: &[(&str, &str)] = &[
    ("go", "go.toml"),
    ("pytest", "pytest.toml"),
    ("unittest", "unittest.toml"),
    ("vitest", "vitest.toml"),
];

/// Text when no ecosystem is recognized (parity).
pub const SIN_ECOSISTEMA: &str = "# Sin ecosistema reconocido: completa `gate` y declara el resto del contrato.\n# gate = \"<comando de la suite completa>\"\n# Las otras cuatro capacidades siguen sin declarar (matriz al final).\n";

/// Smoke evidence per preset: name, state, date, evidence-or-ticket
/// (parity with `dist.install.HUMO`).
#[allow(clippy::doc_markdown)]
const HUMO: &[(&str, &str, &str, &str)] = &[
    (
        "unittest",
        "verificado",
        "2026-11-26",
        "agent-relay-gestion/.sesiones/gates.jsonl sha=df9405f02a32adcfeee24e7fc3a3b6503fbf3f5e tests=2828/0/0 resultado=ok",
    ),
    (
        "vitest",
        "verificado",
        "2026-11-26",
        "costos-gestion/.sesiones/gates.jsonl:457 sha=ce123588498b83b5efac9b720365f540b8251254 tests=1765/0/0 resultado=ok",
    ),
    ("pytest", "pendiente", "", "GATE-PRESETS-HUMO-PYTEST"),
    ("go", "pendiente", "", "GATE-PRESETS-HUMO-GO"),
];

/// Lock: every preset carries a state, and per state a date plus evidence of
/// a real run, or a ticket (parity with `dist.install.validar_humo`).
pub fn validar_humo() -> Result<(), String> {
    let mut nombres: Vec<&str> = HUMO.iter().map(|(n, _, _, _)| *n).collect();
    nombres.sort_unstable();
    let mut presets: Vec<&str> = PRESETS.iter().map(|(n, _)| *n).collect();
    presets.sort_unstable();
    if nombres != presets {
        return Err(format!("humo sin preset o preset sin humo: {nombres:?}"));
    }
    for (nombre, estado, fecha, prueba) in HUMO {
        match *estado {
            "verificado" => {
                if fecha.is_empty() || prueba.is_empty() {
                    return Err(format!("{nombre}: verificado exige fecha y evidencia"));
                }
                let bien = fecha.len() == 10
                    && fecha.as_bytes()[4] == b'-'
                    && fecha.as_bytes()[7] == b'-'
                    && fecha[..4].bytes().all(|b| b.is_ascii_digit())
                    && fecha[5..7].bytes().all(|b| b.is_ascii_digit())
                    && fecha[8..].bytes().all(|b| b.is_ascii_digit());
                if !bien {
                    return Err(format!(
                        "{nombre}: fecha de humo no es YYYY-MM-DD: {fecha:?}"
                    ));
                }
                let trae_sha = prueba
                    .split("sha=")
                    .nth(1)
                    .is_some_and(|r| r.bytes().take(7).all(|b| b.is_ascii_hexdigit()));
                if !trae_sha {
                    return Err(format!(
                        "{nombre}: evidencia no cita una corrida real: {prueba:?}"
                    ));
                }
            }
            "pendiente" => {
                if prueba.is_empty() {
                    return Err(format!("{nombre}: pendiente exige ticket"));
                }
            }
            otro => {
                return Err(format!("{nombre}: estado de humo inválido: {otro:?}"));
            }
        }
    }
    Ok(())
}

/// Ecosystem by root files, `None` when unrecognized (parity with
/// `dist.install.detectar_ecosistema`).
///
/// Precedence: vitest (`package.json` with vitest), Python
/// (`pyproject.toml`), go (`go.mod`). One preset per install, no silent
/// ambiguity.
#[must_use]
pub fn detectar_ecosistema(project: &Path) -> Option<String> {
    let lee = |nombre: &str| std::fs::read_to_string(project.join(nombre)).ok();
    if lee("package.json").is_some_and(|t| t.contains("vitest")) {
        return Some("vitest".to_string());
    }
    if let Some(texto) = lee("pyproject.toml") {
        return Some(
            if texto.contains("pytest") {
                "pytest"
            } else {
                "unittest"
            }
            .to_string(),
        );
    }
    if project.join("go.mod").is_file() {
        return Some("go".to_string());
    }
    None
}

/// Preset name and text for the ecosystem (parity with
/// `dist.install.preset_texto`; `vitest` is only read).
///
/// `plantillas` is the `templates/gate` dir the bridge resolves.
pub fn preset_texto(ecosistema: &str, plantillas: &Path) -> Result<(String, String), String> {
    let archivo = PRESETS
        .iter()
        .find(|(n, _)| *n == ecosistema)
        .map(|(_, a)| a)
        .ok_or_else(|| format!("ecosistema desconocido: {ecosistema}"))?;
    let texto = std::fs::read_to_string(plantillas.join(archivo)).map_err(|e| e.to_string())?;
    Ok((ecosistema.to_string(), texto))
}
