//! Mechanical presign of a PR: seven checks before notifying the PO.
//!
//! Ports `prefirma.chequear` with byte-identical details. All inputs arrive
//! gathered (git, thresholds and lock scan stay caller-side).

use std::collections::BTreeMap;

use crate::deuda::{parse_deuda, topes_r5};
use crate::diff::ArchivoDiff;
use crate::scan::{accesos_en_linea, cola_import, es_afirmacion, partir_nombres};
use crate::scopes::{lineas_doc, sentencias_por_linea};
use crate::token::tokenizar;
use serde::{Deserialize, Serialize};

/// Files both checks consult for added rows.
pub const ARCHIVOS_FRONTERA: [&str; 2] = ["scripts/capas.txt", "scripts/frontera.txt"];
/// New code stays this far below the core tope.
pub const MARGEN_TOPE: u64 = 50;
pub const TOPE_NUCLEO: u64 = 1000;

/// File contents at both ends of the diff.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TextoRev {
    /// `None` when the path does not exist at that revision.
    pub base: Option<String>,
    /// `None` when the path does not exist at that revision.
    pub head: Option<String>,
}

/// Everything `chequear` needs, gathered caller-side.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Entrada {
    /// Added/removed/hunks per path (`_diff`).
    #[serde(default)]
    pub archivos: BTreeMap<String, ArchivoDiff>,
    /// Contents at both revisions per path.
    #[serde(default)]
    pub textos: BTreeMap<String, TextoRev>,
    /// `frontera.txt` at head (for the R5 topes).
    #[serde(default)]
    pub deuda_txt: String,
    /// `merge-tree` conflicts, or the single failure line.
    #[serde(default)]
    pub conflictos: Vec<String>,
    /// One-line summary from the lock scan (`candados._resumen`).
    #[serde(default)]
    pub borrados_resumen: String,
    /// `(sha, path, line)` removed assertions.
    #[serde(default)]
    pub borrados: Vec<(String, String, String)>,
    /// Test paths (`es_test` per path).
    #[serde(default)]
    pub es_test: BTreeMap<String, bool>,
    /// Dotted module -> repo path (`MODULES`).
    #[serde(default)]
    pub modulos: BTreeMap<String, String>,
}

/// The `chequear` result: same shape and strings as Python.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Salida {
    /// True when nothing returns the PR.
    pub ok: bool,
    /// One line per check (`detalles`).
    pub detalles: Vec<String>,
    /// Findings that return the PR (`devoluciones`).
    pub devoluciones: Vec<String>,
    /// Quoted in the notice without returning (`avisos`).
    pub avisos: Vec<String>,
}

fn es_py(ruta: &str) -> bool {
    ruta.ends_with(".py")
}

/// Run the seven checks; same strings as Python.
pub fn chequear(e: &Entrada) -> Salida {
    let deuda = parse_deuda(Some(e.deuda_txt.as_str())).unwrap_or_default();
    let topes: BTreeMap<String, u64> = topes_r5(&deuda).into_iter().collect();

    let privados = accesos_privados(e);
    let filas = filas_frontera(e);
    let compactadas = compactacion(e, &topes);
    let docs = documentacion_borrada(e, &topes);
    let modificados = candados_modificados(e);

    let mut devoluciones = vec![];
    if !e.conflictos.is_empty() {
        devoluciones.push(format!(
            "merge-tree: conflicto en {}",
            primeros(&e.conflictos, ", ")
        ));
    }
    if !privados.is_empty() {
        devoluciones.push(format!(
            "accesos privados nuevos entre módulos: {}",
            primeros(&privados, "; ")
        ));
    }
    if !filas.is_empty() {
        devoluciones.push(format!(
            "filas nuevas en capas/frontera: {}",
            primeros(&filas, "; ")
        ));
    }
    devoluciones.extend(compactadas.iter().map(|h| format!("compactación: {h}")));
    devoluciones.extend(docs.iter().map(|h| format!("documentación: {h}")));

    let mut avisos = vec![];
    if !e.borrados.is_empty() {
        avisos.push(format!("asserts borrados: {}", e.borrados_resumen));
        for (sha, ruta, linea) in &e.borrados {
            let corto = sha.get(..12).unwrap_or(sha);
            avisos.push(format!("{corto} {ruta}: {linea}"));
        }
    }
    avisos.extend(
        modificados
            .iter()
            .map(|h| format!("prefirma: candado modificado: {h}")),
    );

    Salida {
        detalles: vec![
            format!(
                "merge-tree: {}",
                if e.conflictos.is_empty() {
                    "limpio"
                } else {
                    "conflicto"
                }
            ),
            format!("candados: {} asserts borrados", e.borrados.len()),
            format!("privados: {} accesos nuevos entre módulos", privados.len()),
            format!("frontera: {} filas nuevas", filas.len()),
            format!("compactación: {} funciones compactadas", compactadas.len()),
            format!(
                "documentación: {} archivos con borrado para caber",
                docs.len()
            ),
            format!(
                "candado modificado: {} asserts cambiados",
                modificados.len()
            ),
        ],
        ok: devoluciones.is_empty(),
        devoluciones,
        avisos,
    }
}

/// New private-name uses from another module.
pub fn accesos_privados(e: &Entrada) -> Vec<String> {
    let mut hallados = vec![];
    for (ruta, datos) in &e.archivos {
        if !es_py(ruta) || datos.added.is_empty() {
            continue;
        }
        let fuente = e
            .textos
            .get(ruta)
            .and_then(|t| t.head.clone())
            .unwrap_or_else(|| datos.added.join("\n"));
        let alias = alias_modulos(&fuente);
        for linea in &datos.added {
            for (nombre, entero) in accesos_en_linea(linea) {
                if nombre == "self" || !alias.contains_key(&nombre) {
                    continue;
                }
                let destino = alias.get(&nombre).and_then(|m| e.modulos.get(m));
                if destino.is_none_or(|d| d == ruta) {
                    continue;
                }
                hallados.push(format!(
                    "{ruta}: {entero} (módulo {} ajeno)",
                    alias[&nombre]
                ));
            }
        }
        if e.es_test.get(ruta).copied().unwrap_or(false) {
            continue;
        }
        for linea in &datos.added {
            let Some(cola) = cola_import(linea) else {
                continue;
            };
            for nombre in partir_nombres(&cola) {
                let privado = nombre
                    .trim()
                    .trim_matches(|c| c == '(' || c == ')' || c == ' ');
                if !privado.starts_with('_') || !alias.contains_key(privado) {
                    continue;
                }
                let resuelto = &alias[privado];
                if !resuelto.contains('.') {
                    continue;
                }
                let modulo = resuelto.rsplit_once('.').map(|(m, _)| m).unwrap_or("");
                let destino = e.modulos.get(modulo);
                if destino.is_none_or(|d| d == ruta) {
                    continue;
                }
                hallados.push(format!(
                    "{ruta}: from {modulo} import {privado} (módulo {modulo} ajeno)"
                ));
            }
        }
    }
    deduplicar(hallados)
}

/// Added `capas.txt`/`frontera.txt` rows.
pub fn filas_frontera(e: &Entrada) -> Vec<String> {
    let mut hallados = vec![];
    for ruta in ARCHIVOS_FRONTERA {
        if let Some(datos) = e.archivos.get(ruta) {
            for linea in &datos.added {
                if !linea.trim().is_empty() && !linea.trim_start().starts_with('#') {
                    hallados.push(format!("{ruta}: +{}", linea.trim()));
                }
            }
        }
    }
    hallados
}

/// Functions squeezed onto one line that main kept apart.
pub fn compactacion(e: &Entrada, topes: &BTreeMap<String, u64>) -> Vec<String> {
    let mut hallados = vec![];
    for (ruta, datos) in &e.archivos {
        if !es_py(ruta) || datos.added.is_empty() {
            continue;
        }
        let Some((nuevo, viejo)) = textos(e, ruta) else {
            continue;
        };
        let lineas = nuevo.lines().count() as u64;
        let tope = topes.get(ruta).copied().unwrap_or(TOPE_NUCLEO);
        if !topes.contains_key(ruta) && lineas < tope.saturating_sub(MARGEN_TOPE) {
            continue;
        }
        let (nuevas, nuevas_ok) = sentencias_por_linea(&nuevo);
        let (viejas, viejas_ok) = sentencias_por_linea(&viejo);
        if !nuevas_ok || !viejas_ok {
            continue;
        }
        for (nombre, maxima) in &nuevas {
            let previa = viejas.get(nombre).copied().unwrap_or(0);
            if *maxima < 2 || previa == 0 || *maxima <= previa {
                continue;
            }
            hallados.push(format!(
                "{ruta} :: {nombre}: {maxima} sentencias por línea (en main: {previa})"
            ));
        }
    }
    hallados
}

/// Documentation deleted to fit.
pub fn documentacion_borrada(e: &Entrada, topes: &BTreeMap<String, u64>) -> Vec<String> {
    let mut hallados = vec![];
    for (ruta, datos) in &e.archivos {
        if !es_py(ruta) || datos.added.is_empty() {
            continue;
        }
        let Some((nuevo, viejo)) = textos(e, ruta) else {
            continue;
        };
        let tope = topes.get(ruta).copied().unwrap_or(TOPE_NUCLEO);
        if (nuevo.lines().count() as u64) < tope.saturating_sub(MARGEN_TOPE) {
            continue;
        }
        let codigo = datos
            .added
            .iter()
            .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .count();
        let borradas = lineas_doc(&viejo).saturating_sub(lineas_doc(&nuevo));
        if borradas > 10 && codigo > 0 {
            hallados.push(format!(
                "{ruta}: {borradas} líneas de documentación borradas para caber; \
                 mueve el código nuevo a un módulo propio"
            ));
        }
    }
    hallados
}

/// Changed asserts of a test that already existed in main.
pub fn candados_modificados(e: &Entrada) -> Vec<String> {
    let mut avisos = vec![];
    for (ruta, datos) in &e.archivos {
        if !e.es_test.get(ruta).copied().unwrap_or(false) {
            continue;
        }
        for (viejas, nuevas) in &datos.hunks {
            let modificadas: Vec<String> = nuevas
                .iter()
                .filter(|l| es_afirmacion(l))
                .map(|l| l.trim().to_string())
                .collect();
            let borradas: Vec<&String> = viejas.iter().filter(|l| es_afirmacion(l)).collect();
            for linea in modificadas.into_iter().take(borradas.len()) {
                avisos.push(format!("{ruta}: {linea}"));
            }
        }
    }
    deduplicar(avisos)
}

/// `alias -> módulo` from imports, whole file.
pub fn alias_modulos(fuente: &str) -> BTreeMap<String, String> {
    let mut alias = BTreeMap::new();
    let f = tokenizar(fuente);
    if f.error_sintaxis {
        return alias;
    }
    for logica in &f.logicas {
        let texto = logica.texto.trim();
        if let Some(resto) = texto.strip_prefix("import ") {
            for parte in partir_nombres(resto) {
                let mut dos = parte.split_whitespace();
                match (dos.next(), dos.next(), dos.next()) {
                    (Some(nombre), None, None) => {
                        let clave = nombre.split('.').next().unwrap_or(nombre);
                        alias.insert(clave.to_string(), nombre.to_string());
                    }
                    (Some(nombre), Some("as"), Some(nuevo)) => {
                        alias.insert(nuevo.to_string(), nombre.to_string());
                    }
                    _ => {}
                }
            }
        } else if let Some(resto) = texto.strip_prefix("from ") {
            let Some((modulo_crudo, nombres)) = partir_from(resto) else {
                continue;
            };
            let modulo = modulo_crudo.trim().trim_start_matches('.');
            if modulo.is_empty() {
                continue;
            }
            for nombre in partir_nombres(nombres) {
                let nombre = nombre.trim();
                if nombre == "*" || nombre.is_empty() {
                    continue;
                }
                let mut dos = nombre.split_whitespace();
                match (dos.next(), dos.next(), dos.next()) {
                    (Some(n), None, None) => {
                        alias.insert(n.to_string(), format!("{modulo}.{n}"));
                    }
                    (Some(n), Some("as"), Some(nuevo)) => {
                        alias.insert(nuevo.to_string(), format!("{modulo}.{n}"));
                    }
                    _ => {}
                }
            }
        }
    }
    alias
}

/// Split `from` remainder at the word `import`.
fn partir_from(resto: &str) -> Option<(&str, &str)> {
    let b = resto.as_bytes();
    let mut i = 0;
    while i + 6 <= b.len() {
        if &resto[i..i + 6] == "import"
            && (i == 0 || (b[i - 1] as char).is_whitespace())
            && (i + 6 == b.len() || (b[i + 6] as char).is_whitespace() || b[i + 6] == b'(')
        {
            return Some((resto[..i].trim(), resto[i + 6..].trim()));
        }
        i += 1;
    }
    None
}

/// First five findings joined for a `devoluciones` line (Python takes `[:5]`).
fn primeros(items: &[String], sep: &str) -> String {
    items.iter().take(5).cloned().collect::<Vec<_>>().join(sep)
}

/// Contents at both revisions, when the path exists in both.
fn textos(e: &Entrada, ruta: &str) -> Option<(String, String)> {
    let t = e.textos.get(ruta)?;
    Some((t.head.clone()?, t.base.clone()?))
}

fn deduplicar(items: Vec<String>) -> Vec<String> {
    let mut vistos = std::collections::BTreeSet::new();
    items
        .into_iter()
        .filter(|i| vistos.insert(i.clone()))
        .collect()
}
