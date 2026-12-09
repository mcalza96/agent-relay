//! File-visible context (RUST-52): freezes, decisions, quota and margins.
//!
//! Pure file reads mirroring `core.lecturas.congelado`, the `decisiones/`
//! scan, `records.puede_lanzar` inputs, the `barrido` demand memo and the
//! `frontera.txt` R5 tops. No clock, no env, no processes: the caller passes
//! paths and `ahora` values in.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// One freeze rule: decision file, glob list, exempt tickets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Congelamiento {
    /// Decision file basename (`M-1234.md`).
    pub decision: String,
    /// Frozen patterns (`fnmatch` against normalized files).
    pub globs: Vec<String>,
    /// Exempt tickets (`congela-para:` / `congela-dueño:`).
    pub exentos: BTreeSet<String>,
}

/// Freeze rules with a current state (`vigente`/`temporal`), sorted by file.
pub fn congelamientos(gestion: &Path) -> Vec<Congelamiento> {
    let mut out = Vec::new();
    let patron = gestion.join("decisiones");
    let mut rutas: Vec<_> = match std::fs::read_dir(&patron) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect(),
        Err(_) => Vec::new(),
    };
    rutas.sort();
    for ruta in rutas {
        let texto = match std::fs::read_to_string(&ruta) {
            Ok(t) => t,
            Err(_) => continue,
        };
        if !estado_vigente(&texto) {
            continue;
        }
        let globs = campo_multivalor(&texto, "congela");
        if globs.is_empty() {
            continue;
        }
        let mut exentos = BTreeSet::new();
        exentos.extend(campo_multivalor(&texto, "congela-para"));
        exentos.extend(campo_multivalor(&texto, "congela-dueño"));
        exentos.extend(campo_multivalor(&texto, "congela-dueno"));
        let decision = ruta.file_name().map_or_else(
            || "decisión".to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        out.push(Congelamiento {
            decision,
            globs,
            exentos,
        });
    }
    out
}

/// The rest of `t` after an ASCII `prefix` (case-insensitive), or `None`.
/// `get` keeps a line that opens with a multi-byte char (`ñ`, `→`) from panicking.
fn strip_prefix_ci<'a>(t: &'a str, prefix: &str) -> Option<&'a str> {
    t.get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(prefix))
        .and_then(|_| t.get(prefix.len()..))
}

/// A freeze state counts when it opens with `vigente` or `temporal`.
fn estado_vigente(texto: &str) -> bool {
    for linea in texto.lines() {
        let t = linea.trim();
        if let Some(valor) = strip_prefix_ci(t, "estado:") {
            let valor = valor.trim().to_lowercase();
            return valor.starts_with("vigente") || valor.starts_with("temporal");
        }
    }
    false
}

/// Values of a `nombre:` line, split on commas and whitespace.
fn campo_multivalor(texto: &str, nombre: &str) -> Vec<String> {
    let mut valores = Vec::new();
    for linea in texto.lines() {
        let t = linea.trim();
        if let Some(resto) = strip_prefix_ci(t, nombre)
            .filter(|r| !r.is_empty())
            .and_then(|r| r.trim_start().strip_prefix(':'))
        {
            let resto = resto.trim();
            for g in resto.split(|c: char| c == ',' || c.is_whitespace()) {
                let g = g.trim();
                if !g.is_empty() {
                    valores.push(g.to_string());
                }
            }
        }
    }
    valores
}

/// The freeze rejection for `ticket` touching `archivos`, if any.
pub fn congelado(
    reglas: &[Congelamiento],
    archivos: &BTreeSet<String>,
    ticket: &str,
) -> Option<String> {
    if archivos.is_empty() || ticket.is_empty() {
        return None;
    }
    for regla in reglas {
        if regla.exentos.contains(ticket) {
            continue;
        }
        for patron in &regla.globs {
            let mut tocados: Vec<&String> = archivos
                .iter()
                .filter(|a| {
                    crate::lanzables::glob_match(patron, a)
                        || crate::lanzables::glob_match(patron, a.trim_start_matches("./"))
                })
                .collect();
            tocados.sort();
            if let Some(primero) = tocados.first() {
                return Some(format!(
                    "la decisión {} congela `{}` y {ticket} toca `{}`",
                    regla.decision, patron, primero
                ));
            }
        }
    }
    None
}

/// Decision ids taken in `decisiones/` or `focus/` directives citing them.
pub fn decisiones_tomadas(gestion: &Path) -> BTreeSet<String> {
    let mut tomadas = BTreeSet::new();
    for base in ["decisiones", "focus"] {
        let raiz = gestion.join(base);
        let mut pila = vec![raiz];
        while let Some(dir) = pila.pop() {
            let entradas = match std::fs::read_dir(&dir) {
                Ok(rd) => rd,
                Err(_) => continue,
            };
            for entrada in entradas.filter_map(|e| e.ok()) {
                let ruta = entrada.path();
                if ruta.is_dir() {
                    pila.push(ruta);
                    continue;
                }
                if ruta.extension().is_none_or(|x| x != "md") {
                    continue;
                }
                let texto = match std::fs::read_to_string(&ruta) {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                let nombre = ruta
                    .file_stem()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                if !documento_vigente(&texto) {
                    continue;
                }
                for id in candidatos_decision(&nombre, &texto) {
                    if texto.contains(&id) {
                        tomadas.insert(id);
                    }
                }
            }
        }
    }
    tomadas
}

/// Candidate ids: the file stem plus `M-NNN`/`D-NN`-shaped tokens in the text.
fn candidatos_decision(nombre: &str, texto: &str) -> Vec<String> {
    let mut ids = Vec::new();
    if !nombre.is_empty() {
        ids.push(nombre.to_string());
    }
    let bytes = texto.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if (c == 'M' || c == 'D') && bytes.get(i + 1) == Some(&b'-') {
            let mut j = i + 2;
            while j < bytes.len() && (bytes[j] as char).is_ascii_digit() {
                j += 1;
            }
            let antes = i == 0 || {
                let a = bytes[i - 1] as char;
                a == '_' || !a.is_alphanumeric()
            };
            let despues = j >= bytes.len() || {
                let b = bytes[j] as char;
                b == '_' || !b.is_alphanumeric()
            };
            if j > i + 2 && antes && despues {
                ids.push(texto[i..j].to_string());
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

/// A taken decision document: `estado: cumplida|vigente|tomada`, `in force`,
/// `OK del dueño` or `[decisión-dueño]`; an id it cites is taken. It does not
/// depend on the id, so it is computed once per file.
fn documento_vigente(texto: &str) -> bool {
    let lower = texto.to_lowercase();
    for linea in lower.lines() {
        let t = linea.trim();
        if let Some(valor) = t.strip_prefix("estado:") {
            let valor = valor.trim();
            if valor.starts_with("cumplida")
                || valor.starts_with("vigente")
                || valor.starts_with("tomada")
            {
                return true;
            }
        }
    }
    lower.contains("in force")
        || lower.contains("ok del dueño")
        || lower.contains("[decisión-dueño]")
}

/// `[[proyecto]]` entries of `casa/proyectos.toml`: (repo, gestion) realpaths.
pub fn proyectos_registrados(casa: Option<&Path>) -> Vec<(String, String)> {
    let Some(casa) = casa else { return Vec::new() };
    let texto = match std::fs::read_to_string(casa.join("proyectos.toml")) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut repo: Option<String> = None;
    let mut gestion: Option<String> = None;
    let mut dentro = false;
    for linea in texto.lines() {
        let t = linea.trim();
        if t == "[[proyecto]]" {
            if let (Some(r), Some(g)) = (repo.take(), gestion.take()) {
                out.push((r, g));
            }
            dentro = true;
            continue;
        }
        if t.starts_with("[[") && t.ends_with("]]") {
            dentro = false;
            continue;
        }
        if dentro && !t.starts_with('#') && t.contains('=') {
            let (clave, valor) = t.split_once('=').unwrap_or(("", ""));
            let valor = valor
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_string();
            match clave.trim() {
                "repo" => repo = Some(valor),
                "gestion" => gestion = Some(valor),
                _ => {}
            }
            if repo.is_some() && gestion.is_some() {
                out.push((
                    repo.take().unwrap_or_default(),
                    gestion.take().unwrap_or_default(),
                ));
            }
        }
    }
    if let (Some(r), Some(g)) = (repo, gestion) {
        out.push((r, g));
    }
    out
}

/// Current sweep turn (`casa/fondo-estado.json`, `0` without a registry).
pub fn turno_actual(casa: Option<&Path>) -> i64 {
    let Some(casa) = casa else { return 0 };
    let texto = match std::fs::read_to_string(casa.join("fondo-estado.json")) {
        Ok(t) => t,
        Err(_) => return 0,
    };
    serde_json::from_str::<serde_json::Value>(&texto)
        .ok()
        .and_then(|v| v.get("turno").and_then(serde_json::Value::as_i64))
        .unwrap_or(0)
}

/// Sweep demand memo for another gestion (fail-closed: `true` when unknown).
///
/// `memo_dir` is the system temp dir's `agent-relay-demanda-memo` (resolved
/// by the caller: env access lives outside the libraries). `ahora` is epoch
/// seconds from the caller's clock; `None` (unknown age) means demand.
pub fn demanda_de_barrido(memo_dir: &Path, gestion: &str, turno: i64, ahora: Option<f64>) -> bool {
    memo_de_demanda(memo_dir, gestion, turno, ahora).unwrap_or(true)
}

/// Memo file of a gestion: sha256 of its resolved path, first 24 hex
/// (`_ruta_demanda_memo`).
fn ruta_memo(memo_dir: &Path, real: &str) -> std::path::PathBuf {
    use sha2::{Digest, Sha256};
    let mut hex = String::with_capacity(64);
    for b in Sha256::digest(real.as_bytes()) {
        hex.push_str(&format!("{b:02x}"));
    }
    memo_dir.join(format!("{}.json", &hex[..24]))
}

/// The fresh memoized demand of `gestion`, or `None` when the memo is
/// missing, broken, from another gestion, older than one sweep (120 s) or
/// more than one turn behind, or when the clock is unknown.
pub fn memo_de_demanda(
    memo_dir: &Path,
    gestion: &str,
    turno: i64,
    ahora: Option<f64>,
) -> Option<bool> {
    let real = crate::proyeccion::rutas::realpath(Path::new(gestion));
    let texto = std::fs::read_to_string(ruta_memo(memo_dir, &real)).ok()?;
    let dato: serde_json::Value = serde_json::from_str(&texto).ok()?;
    if dato.get("gestion").and_then(serde_json::Value::as_str) != Some(real.as_str()) {
        return None;
    }
    let ts = dato.get("ts").and_then(serde_json::Value::as_f64)?;
    let turno_memo = dato.get("turno").and_then(serde_json::Value::as_i64)?;
    let ahora = ahora?;
    // `umbrales.barrido_intervalo_s` (120 s): older than one sweep = stale.
    if ahora - ts > 120.0 || turno - turno_memo > 1 {
        return None;
    }
    dato.get("demanda").and_then(serde_json::Value::as_bool)
}

/// Writes the demand memo of `gestion` (atomic rename; best-effort: a write
/// failure only means the next reader computes it again).
pub fn escribir_memo_demanda(
    memo_dir: &Path,
    gestion: &str,
    turno: i64,
    ahora: f64,
    demanda: bool,
) {
    let real = crate::proyeccion::rutas::realpath(Path::new(gestion));
    let ruta = ruta_memo(memo_dir, &real);
    let dato = serde_json::json!({
        "demanda": demanda,
        "gestion": real,
        "ts": ahora,
        "turno": turno,
    });
    if std::fs::create_dir_all(memo_dir).is_err() {
        return;
    }
    let tmp = ruta.with_extension(format!("json.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, dato.to_string()).is_ok() && std::fs::rename(&tmp, &ruta).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Short gestion name for the fair-share motive (`-gestion` suffix trimmed).
#[must_use]
pub fn nombre_proyecto(gestion_real: &str) -> String {
    let base = gestion_real.trim_end_matches('/');
    let nombre = base.rsplit('/').next().unwrap_or(base);
    nombre
        .strip_suffix("-gestion")
        .unwrap_or(nombre)
        .to_string()
}

/// `frontera.txt` R5 tops: route → top, from the repo root.
pub fn topes_r5(repo: &Path) -> BTreeMap<String, u64> {
    let mut topes = BTreeMap::new();
    let texto = match std::fs::read_to_string(repo.join("scripts").join("frontera.txt")) {
        Ok(t) => t,
        Err(_) => return topes,
    };
    for linea in texto.lines() {
        let t = linea.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let mut partes = t.split_whitespace();
        let (regla, ruta_det, _ticket) = match (partes.next(), partes.next(), partes.next()) {
            (Some(a), Some(b), Some(c)) => (a, b, c),
            _ => continue,
        };
        if regla != "R5" {
            continue;
        }
        let (ruta, detalle) = ruta_det.split_once(':').unwrap_or((ruta_det, ""));
        if let Ok(tope) = detalle.parse::<u64>() {
            topes.insert(ruta.to_string(), tope);
        }
    }
    topes
}
