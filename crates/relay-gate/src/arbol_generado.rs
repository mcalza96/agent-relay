//! El árbol generado como check del árbol (REGISTRO-TRAS-MERGE A).
//!
//! Puerto de `fuente`/`contenidos`/`limpiar`/`hash_fuente`/`hash_archivos`/
//! `vigente` de `scripts/cli/relay.py`: el texto es función pura de archivos
//! commiteados (config y roles versionados) y el hash es reproducible en
//! cualquier clon. El gate (selección y la completa de `mergear`) lo verifica
//! sobre el árbol que prueba y rechaza con el arreglo en el mensaje cuando
//! difiere del versionado; main nunca recibe un árbol no vigente.
//!
//! La limpieza vive en [`crate::arbol_limpieza`], la fuente y su texto en
//! [`crate::arbol_fuente`] y la config fusionada en [`crate::arbol_config`];
//! aquí solo queda el check del gate, con la misma superficie pública.

pub use crate::arbol_config::{escribir_vigente, hash_archivos};
pub use crate::arbol_fuente::{contenidos, fuente_de, hash_de, Fuente, SKILL_MIN};
pub use crate::arbol_limpieza::limpiar;

use crate::arbol_config::{fuente_de_config, fusionar_config, leer_archivo, RUTA_CONFIG};
use std::collections::BTreeMap;
use std::path::Path;

/// Archivos generados, en el orden del hash (igual que `sorted()` en Python).
pub const ARCHIVOS_GENERADOS: [&str; 3] = ["FLUJO.md", "ORG.md", "README.md"];

/// El proyecto declara árbol generado: `.agent-relay/proyecto.toml` presente.
/// Sin esa declaración no hay nada que medir y el check no aplica (un repo
/// de test con solo `local.toml` en esa carpeta pasa).
fn declara_en_disco(arbol: &Path) -> bool {
    arbol.join(RUTA_CONFIG).is_file()
}

/// Rechazo con el arreglo, o `None` cuando el árbol está vigente.
fn divergencia(
    esperados: &BTreeMap<String, String>,
    reales: &BTreeMap<String, String>,
) -> Option<String> {
    let mut mal: Vec<&str> = Vec::new();
    for nombre in ARCHIVOS_GENERADOS {
        let esperado = esperados
            .get(nombre)
            .map(|t| relay_core::texto::normalizar_finales(t));
        let real = reales
            .get(nombre)
            .map(|t| relay_core::texto::normalizar_finales(t));
        if esperado != real {
            mal.push(nombre);
        }
    }
    if mal.is_empty() {
        return None;
    }
    Some(format!(
        ".agent-relay/ no vigente (difieren: {}): corre `relay generar .` y commitea",
        mal.join(", ")
    ))
}

/// Verifica el árbol en disco: `Ok(hash)` vigente, `Err(motivo)` si no.
///
/// Sin `.agent-relay/proyecto.toml` el proyecto no declara árbol generado y
/// no se mide.
pub fn verificar(arbol: &Path) -> Result<String, String> {
    if !declara_en_disco(arbol) {
        return Ok(String::new());
    }
    let propio = std::fs::read_to_string(arbol.join(RUTA_CONFIG)).ok();
    // The expected tree never merges local.toml: unversioned install data
    // must not demand a change to a versioned file.
    let valor = fusionar_config(propio.as_deref(), None)?;
    let esperados = contenidos(&fuente_de_config(&valor));
    let mut reales = BTreeMap::new();
    for nombre in ARCHIVOS_GENERADOS {
        match leer_archivo(arbol, nombre) {
            Some(texto) => {
                reales.insert(nombre.to_string(), texto);
            }
            None => {
                return Err(format!(
                    ".agent-relay/ no vigente (falta {nombre}): corre `relay generar .` y commitea"
                ));
            }
        }
    }
    if let Some(motivo) = divergencia(&esperados, &reales) {
        return Err(motivo);
    }
    Ok(hash_de(&reales))
}

/// Lee un archivo versionado en `commit`, byte a byte (`git show` sin
/// recorte: `Git::correr` recorta los blancos y rompería la igualdad con lo
/// generado). `None` si ausente o si git falla.
fn mostrar(project: &Path, commit: &str, ruta: &str) -> Option<String> {
    let salida = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(project)
        .args(["show", &format!("{commit}:{ruta}")])
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    String::from_utf8(salida.stdout).ok()
}

/// Verifica el árbol versionado en `commit`: lo que el gate va a probar.
///
/// Sin `.agent-relay/proyecto.toml` versionado el proyecto no declara árbol
/// generado y no se mide: un repo de test sin esa declaración pasa.
pub fn verificar_commit(project: &Path, commit: &str) -> Result<String, String> {
    let propio = mostrar(project, commit, RUTA_CONFIG);
    if propio.is_none() {
        return Ok(String::new());
    }
    // The expected tree never merges local.toml: unversioned install data
    // must not demand a change to a versioned file.
    let valor = fusionar_config(propio.as_deref(), None)?;
    let esperados = contenidos(&fuente_de_config(&valor));
    let mut reales = BTreeMap::new();
    for nombre in ARCHIVOS_GENERADOS {
        match mostrar(project, commit, &format!(".agent-relay/{nombre}")) {
            Some(texto) => {
                reales.insert(
                    nombre.to_string(),
                    relay_core::texto::normalizar_finales(&texto),
                );
            }
            None => {
                return Err(format!(
                    ".agent-relay/ no vigente (falta {nombre}): corre `relay generar .` y commitea"
                ));
            }
        }
    }
    if let Some(motivo) = divergencia(&esperados, &reales) {
        return Err(motivo);
    }
    Ok(hash_de(&reales))
}

/// The tree object of `.agent-relay/` at `commit`, or `None`.
fn arbol_de(project: &Path, commit: &str) -> Option<String> {
    let salida = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(project)
        .args([
            "rev-parse",
            "--verify",
            "-q",
            &format!("{commit}:.agent-relay"),
        ])
        .output()
        .ok()?;
    salida
        .status
        .success()
        .then(|| String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

/// [`verificar_commit`] for a gate over a delivery or a merge: drift the
/// base already carries does not reject it.
///
/// When `commit`'s versioned `.agent-relay/` is the very same tree as
/// `base`'s, the delivery did not cause the drift: the generator moved (a
/// new skill template) and the base is stale too. Rejecting it would turn
/// every delivery red until someone regenerates main (2026-12-12: six
/// mcview deliveries and every agent-relay merge after FILES-PURGA's
/// template line). Inherited drift passes with a note; a delivery that
/// touched `.agent-relay/` and left it stale is still refused.
pub fn verificar_commit_frente_a(
    project: &Path,
    commit: &str,
    base: Option<&str>,
) -> Result<String, String> {
    let motivo = match verificar_commit(project, commit) {
        Ok(hash) => return Ok(hash),
        Err(motivo) => motivo,
    };
    let Some(base) = base.filter(|b| !b.trim().is_empty()) else {
        return Err(motivo);
    };
    match (arbol_de(project, commit), arbol_de(project, base)) {
        (Some(propio), Some(heredado)) if propio == heredado => {
            eprintln!(
                "[gate] {motivo}: heredado de la base {} (la entrega no toca .agent-relay/); \
                 no rechaza — regenera en main",
                base.get(..12).unwrap_or(base)
            );
            Ok(String::new())
        }
        _ if cambia_el_generador(project, base, commit) => {
            eprintln!(
                "[gate] {motivo}: la entrega cambia el generador; la plantilla del binario \
                 instalado es la vieja y no la juzga — no rechaza"
            );
            Ok(String::new())
        }
        _ => Err(motivo),
    }
}

/// Sources of the templates this binary renders, as the workspace names them.
const GENERADOR: [&str; 4] = [
    crate::arbol_fuente::FUENTE,
    crate::arbol_fuente::FUENTE_CLAVES,
    crate::arbol_config::FUENTE,
    crate::arbol_limpieza::FUENTE,
];

/// Whether `base..commit` edits the generator itself: then the expected
/// tree comes from a template the installed binary does not have yet, so
/// it cannot reject the regenerated files. Only the generator's own repo
/// carries these paths; every other project never matches.
fn cambia_el_generador(project: &Path, base: &str, commit: &str) -> bool {
    let mut git = relay_core::entorno::entorno_git();
    git.arg("-C")
        .arg(project)
        .args(["diff", "--name-only", "--no-renames", base, commit, "--"]);
    git.args(GENERADOR);
    git.output()
        .ok()
        .filter(|s| s.status.success())
        .is_some_and(|s| !s.stdout.trim_ascii().is_empty())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn fuente_vacia() -> Fuente {
        fuente_de(&BTreeMap::new(), "PO", "claude", None)
    }

    #[test]
    fn limpiar_quita_uuid_sesion_y_ruta() {
        let texto = "hola ses_abc123 mundo 12345678-1234-1234-1234-1234567890ab fin /Users/yo/x";
        assert_eq!(limpiar(texto), "hola mundo fin");
    }

    #[test]
    fn limpiar_no_toca_palabras_normales() {
        assert_eq!(limpiar("sesión abierta"), "sesión abierta");
        assert_eq!(limpiar("a  b\n c"), "a b c");
    }

    #[test]
    fn contenidos_cierran_con_linea_en_blanco() {
        // Python: `"\n".join([...]) + "\n"` con `""` final: cada archivo
        // cierra con línea en blanco.
        let textos = contenidos(&fuente_vacia());
        assert_eq!(textos.len(), 3);
        for texto in textos.values() {
            assert!(texto.ends_with("\n\n"), "{texto:?}");
        }
    }

    #[test]
    fn hash_ordena_por_nombre() {
        let mut a = BTreeMap::new();
        a.insert("README.md".to_string(), "r".to_string());
        a.insert("ORG.md".to_string(), "o".to_string());
        a.insert("FLUJO.md".to_string(), "f".to_string());
        let mut b = BTreeMap::new();
        b.insert("FLUJO.md".to_string(), "f".to_string());
        b.insert("ORG.md".to_string(), "o".to_string());
        b.insert("README.md".to_string(), "r".to_string());
        assert_eq!(hash_de(&a), hash_de(&b));
    }
}
