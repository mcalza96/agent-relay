//! Native `dist install` (RUST-92B-INSTALL): parity port of `dist/install.py`.
//!
//! Installs project entries (the `AGENTS.md`/`CLAUDE.md` pointer, `.opencode`
//! plugins, per-harness hooks, `fija_modo_binario`), not just binary plus
//! skill. Entry contents live in [`super::entradas`], gate presets in
//! [`super::presets`]; the atomic skill install already lives in
//! [`super::snapshot`] (RUST-56) and is reused, not repeated here.
//!
//! Split of effects (PLAN 6.0, same as RUST-56): the binary decides and
//! performs the file writes; the Python bridge keeps what only its runtime
//! owns (harness adapter loading for `conectar_anclas`/`instalar_enganches`,
//! the merge-driver registration owned by the receipts ticket, the gate
//! preset prompt plus `contrato.main` matrix). Intentional gaps are listed
//! in the PR, like `update` documents its own.

use std::path::{Path, PathBuf};
use thiserror::Error;

use super::entradas::Modo;

/// Splits the self-hosted value without breaking a drive letter (parity with
/// `core.installation._separar_rutas`, E4 D-8).
fn separar_rutas(crudo: &str) -> Vec<String> {
    let mut partes = Vec::new();
    let mut actual = String::new();
    let letras: Vec<char> = crudo.chars().collect();
    for (i, c) in letras.iter().enumerate() {
        if *c == ',' || *c == ';' || *c == '\n' {
            partes.push(std::mem::take(&mut actual));
        } else if *c == ':' {
            let nucleo = actual.trim_start_matches([' ', '\t', '"', '\'']);
            let es_unidad = nucleo.len() == 1
                && nucleo
                    .chars()
                    .next()
                    .is_some_and(|l| l.is_ascii_alphabetic())
                && matches!(letras.get(i + 1), Some(s) if *s == '\\' || *s == '/');
            if es_unidad {
                actual.push(*c);
            } else {
                partes.push(std::mem::take(&mut actual));
            }
        } else {
            actual.push(*c);
        }
    }
    partes.push(actual);
    partes
}

/// Whether the launcher marks this project self-hosted (parity with
/// `core.installation.modo_auto_hospedado`).
///
/// `crudo_env` is the `SCRUM_SELF_HOSTED` value the bridge gathers; only a
/// listed path enables the mode, never a bare boolean.
#[must_use]
pub fn modo_auto_hospedado(project: &Path, crudo_env: &str) -> bool {
    let esperado = project.to_string_lossy().into_owned();
    for parte in separar_rutas(crudo_env) {
        let token = parte.trim().trim_matches(['"', '\'']).trim().to_string();
        if token.is_empty() || VALORES_BOOLEANOS.contains(&token.to_lowercase().as_str()) {
            continue;
        }
        if token == esperado {
            return true;
        }
    }
    false
}

/// Values that never authorize the self-hosted mode on their own (parity).
const VALORES_BOOLEANOS: &[&str] = &["1", "true", "sí", "si", "yes", "on"];

/// What can fail while installing entries.
#[derive(Debug, Error)]
pub enum Error {
    /// A filesystem step failed.
    #[error("install {paso}: {detalle}")]
    Falla {
        /// Step being performed (`leer`, `escribir`).
        paso: &'static str,
        /// OS detail.
        detalle: String,
    },
}

/// Inputs the bridge gathers (env, config, repo layout); the binary decides.
pub struct Parametros<'a> {
    /// Project receiving the entries.
    pub project: &'a Path,
    /// Management root holding the adapters replicas (`raiz_gestion`).
    pub gestion: &'a Path,
    /// Adapters checkout the hooks are scanned from.
    pub adapters_dir: &'a Path,
    /// Running default whose folder name prefixes the modules.
    pub adapters_base: &'a Path,
    /// How the project runs (validated).
    pub modo: Modo,
    /// Only verify, write nothing.
    pub check: bool,
    /// Replace reviewed old implementations.
    pub replace: bool,
    /// Self-hosted checkout: its sources are not required.
    pub auto: bool,
    /// Project binary (binary mode only, resolved via `ruta_binario`).
    pub pyz: Option<&'a Path>,
    /// Source module names (`MODULOS_FUENTE`, today `layout.ENTRADAS`).
    pub modulos: &'a [&'a str],
}

/// What the install decided: written entries plus blocking ones.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Hecho {
    /// Entries written (`check` leaves it empty).
    pub escritos: Vec<String>,
    /// Entries missing or shadowing live code.
    pub errores: Vec<String>,
}

/// Old mark composed so removing the root stops matching it (parity: the
/// Python composes the mark for the same `git grep` reason).
const MARCA_VIEJA: &str = "Generado por scrum-kanban-agents/scripts/install.py";

/// Stale helper only the plugin copies used (parity).
const LEGADO: &str = ".opencode/lib/gestion.js";

/// Reads one entry, `None` when absent; any other IO error fails closed.
fn leer_viejo(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read_to_string(path) {
        Ok(texto) => Ok(Some(texto)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::Falla {
            paso: "leer",
            detalle: format!("no se puede leer {} ({e})", path.display()),
        }),
    }
}

/// Installs (or verifies with `check`) every entry (parity with
/// `dist.install.install`).
///
/// Hooks, the merge driver and the gate preset stay with the bridge (see the
/// module docs); everything decided here (freshness, pointer appends,
/// shadows, the binary-mode requirement, the legacy removal and the
/// management replicas) is reported in [`Hecho`].
pub fn instalar(p: &Parametros<'_>) -> Result<Hecho, Error> {
    let mut hecho = Hecho::default();
    let nombre_adapters = p
        .adapters_base
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    for (relative, content) in
        super::entradas::entries(p.modo, p.adapters_dir, p.adapters_base, p.modulos)
    {
        let path = p.project.join(&relative);
        let viejo = leer_viejo(&path)?;
        let es_proyecto = super::entradas::ENTRADAS_DE_PROYECTO.contains(&relative.as_str());
        if super::entradas::entrada_vigente(
            viejo.as_deref(),
            &content,
            es_proyecto,
            super::entradas::PUNTERO,
        ) {
            continue;
        }
        if p.auto
            && relative.starts_with("scripts/")
            && relative[8..]
                .strip_suffix(".py")
                .is_some_and(|n| p.modulos.contains(&n))
        {
            continue;
        }
        if es_proyecto && viejo.is_some() && !p.check {
            let viejo = viejo.unwrap_or_default();
            let separador = if viejo.is_empty() || viejo.ends_with("\n\n") {
                ""
            } else if viejo.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let nuevo = format!("{viejo}{separador}{}", super::entradas::PUNTERO);
            super::entradas::asegurar_padre(&path)?;
            std::fs::write(&path, nuevo).map_err(|e| Error::Falla {
                paso: "escribir",
                detalle: format!("no se puede escribir {} ({e})", path.display()),
            })?;
            hecho.escritos.push(relative);
            continue;
        }
        let vigente = viejo.as_deref().is_some_and(|v| {
            v.contains("Generado por relay install")
                || v.contains(MARCA_VIEJA)
                || v.contains("Generado por relay init")
        });
        if p.check || (viejo.is_some() && !vigente && !p.replace) {
            hecho.errores.push(relative);
            continue;
        }
        super::entradas::asegurar_padre(&path)?;
        std::fs::write(&path, content).map_err(|e| Error::Falla {
            paso: "escribir",
            detalle: format!("no se puede escribir {} ({e})", path.display()),
        })?;
        hecho.escritos.push(relative);
    }
    if p.modo == Modo::Binario {
        let falta = match p.pyz {
            Some(pyz) if pyz.is_file() => None,
            Some(pyz) => Some(pyz.to_string_lossy().into_owned()),
            None => Some("relay.pyz".to_string()),
        };
        if let Some(falta) = falta {
            hecho
                .errores
                .push(format!("{falta} (falta: instala con el pyz)"));
        }
    }
    let legado = p.project.join(LEGADO);
    if legado.exists() {
        if !p.check && p.replace {
            let _ = std::fs::remove_file(&legado);
        } else {
            hecho.errores.push(LEGADO.to_string());
        }
    }
    let copias = p.gestion.join(&nombre_adapters);
    if copias.is_dir() {
        let mut resto: Vec<String> = Vec::new();
        let mut pendientes = vec![copias];
        while let Some(dir) = pendientes.pop() {
            let Ok(lectura) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entrada in lectura.flatten() {
                let ruta = entrada.path();
                if ruta.is_dir() {
                    pendientes.push(ruta);
                } else if ruta.is_file() {
                    resto.push(
                        ruta.strip_prefix(p.gestion)
                            .unwrap_or(&ruta)
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        resto.sort();
        hecho.errores.extend(resto);
    }
    Ok(hecho)
}

/// The `relay dist install` report lines (parity with `install.main`).
#[must_use]
pub fn informe(hecho: &Hecho, check: bool) -> String {
    if hecho.errores.is_empty() {
        format!(
            "OK: entradas canónicas {}\n",
            if check { "verificadas" } else { "instaladas" }
        )
    } else {
        format!(
            "Entradas ausentes o replicadas: {}\n",
            hecho.errores.join(", ")
        )
    }
}

/// Reads the `modulos` list out of a bridge payload.
fn modulos_de(payload: &serde_json::Value) -> Vec<&str> {
    payload
        .get("modulos")
        .and_then(serde_json::Value::as_array)
        .map(|a| a.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default()
}

/// Serves the `dist install` bridge calls; `Err` is a usage error.
pub fn atender(payload: &serde_json::Value) -> Result<serde_json::Value, String> {
    let op = payload
        .get("op")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "dist: la carga trae {\"op\": …}".to_string())?;
    let texto = |k: &str| {
        payload
            .get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
    };
    // Bridge key, new name first (`dir_adapters` / `dir_base`), old name
    // while old checkouts still call (RUST-93B5-RESTO renames the Python side).
    let texto_o = |nueva: &str, vieja: &str| {
        let t = texto(nueva);
        if t.is_empty() {
            texto(vieja)
        } else {
            t
        }
    };
    let modo_txt = texto("modo");
    let modo = || {
        super::entradas::modo_de(if modo_txt.is_empty() {
            None
        } else {
            Some(modo_txt)
        })
    };
    match op {
        "dist.entries" => {
            let dir = Path::new(texto_o("dir_adapters", "adapters_dir"));
            let base_txt = texto_o("dir_base", "adapters_base");
            let base = if base_txt.is_empty() {
                dir
            } else {
                Path::new(base_txt)
            };
            let mapa = super::entradas::entries(modo()?, dir, base, &modulos_de(payload));
            Ok(serde_json::json!({ "entries": mapa }))
        }
        "dist.install" => {
            let pyz_txt = texto("pyz");
            let pyz = (!pyz_txt.is_empty()).then(|| PathBuf::from(pyz_txt));
            let modulos = modulos_de(payload);
            let check = payload
                .get("check")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let dir = Path::new(texto_o("dir_adapters", "adapters_dir"));
            let base_txt = texto_o("dir_base", "adapters_base");
            let p = Parametros {
                project: Path::new(texto("project")),
                gestion: Path::new(texto("gestion")),
                adapters_dir: dir,
                adapters_base: if base_txt.is_empty() {
                    dir
                } else {
                    Path::new(base_txt)
                },
                modo: modo()?,
                check,
                replace: payload
                    .get("replace")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                auto: payload
                    .get("auto")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                pyz: pyz.as_deref(),
                modulos: &modulos,
            };
            let hecho = instalar(&p).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "escritos": hecho.escritos,
                "errores": hecho.errores,
                "informe": informe(&hecho, check),
            }))
        }
        "dist.fija_modo" => {
            super::entradas::fija_modo_binario(Path::new(texto("project")))
                .map_err(|e| e.to_string())?;
            Ok(serde_json::json!({"ok": true}))
        }
        "dist.preset" => {
            super::presets::validar_humo()?;
            let eco = super::presets::detectar_ecosistema(Path::new(texto("project")));
            let (nombre, contenido) = match &eco {
                Some(e) => super::presets::preset_texto(e, Path::new(texto("plantillas")))?,
                None => (
                    "sin ecosistema".to_string(),
                    super::presets::SIN_ECOSISTEMA.to_string(),
                ),
            };
            Ok(serde_json::json!({
                "ecosistema": eco,
                "nombre": nombre,
                "texto": contenido,
            }))
        }
        _ => Err(format!("dist: op desconocida ({op})")),
    }
}
