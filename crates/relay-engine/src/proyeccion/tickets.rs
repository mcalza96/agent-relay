//! Ticket headers: files, declared lines, parts and derived verdicts.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::diffs::Diffs;
use super::rutas::{glob_simple, repo_registrado, ruta_relativa};

/// Ticket file (`epic-*/tickets/<T>.md`), sorted first match, if any.
pub(crate) fn ruta_ticket(gestion: &Path, ticket: &str) -> Option<PathBuf> {
    let patron = gestion.join("epic-*");
    let mut rutas: Vec<PathBuf> = Vec::new();
    for epica in glob_simple(&patron).unwrap_or_default() {
        let p = epica.join("tickets").join(format!("{ticket}.md"));
        if p.is_file() {
            rutas.push(p);
        }
    }
    rutas.sort();
    rutas.into_iter().next()
}

/// `(files, **Línea:**)` of a ticket header, like `_datos_ticket`.
pub fn datos_ticket(gestion: &Path, repo: &Path, ticket: &str) -> (Vec<String>, Option<String>) {
    let Some(ruta) = ruta_ticket(gestion, ticket) else {
        return (Vec::new(), None);
    };
    let texto = match std::fs::read_to_string(&ruta) {
        Ok(t) => t,
        Err(_) => return (Vec::new(), None),
    };
    let mut declarada = None;
    let mut dentro = false;
    let mut archivos = BTreeSet::new();
    for linea in texto.lines() {
        if declarada.is_none() {
            if let Some(l) = linea_declarada(linea) {
                declarada = Some(l);
            }
        }
        if linea.trim_start().to_lowercase().starts_with("##") {
            let titulo = linea.trim().trim_start_matches('#').trim();
            let es_files = titulo.to_lowercase() == "files";
            dentro = es_files;
            continue;
        }
        if !dentro {
            continue;
        }
        let primero = primero_item(linea);
        for m in backticks(linea) {
            if m.contains('/') || primero.as_deref() == Some(&m) {
                archivos.insert(ruta_relativa(&m, repo));
            }
        }
    }
    (archivos.into_iter().collect(), declarada)
}

/// `## Files` with the new-file mark of each line (`(new)` / `New module`,
/// case-insensitive): `(relativized path, is_new)`, like [`datos_ticket`].
/// A path marked on any line counts as new.
pub(crate) fn archivos_marcados(gestion: &Path, repo: &Path, ticket: &str) -> Vec<(String, bool)> {
    let Some(ruta) = ruta_ticket(gestion, ticket) else {
        return Vec::new();
    };
    let texto = match std::fs::read_to_string(&ruta) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut dentro = false;
    let mut archivos = BTreeMap::new();
    for linea in texto.lines() {
        if linea.trim_start().to_lowercase().starts_with("##") {
            let titulo = linea.trim().trim_start_matches('#').trim();
            dentro = titulo.to_lowercase() == "files";
            continue;
        }
        if !dentro {
            continue;
        }
        let baja = linea.to_lowercase();
        let nuevo = baja.contains("(new)") || baja.contains("new module");
        let primero = primero_item(linea);
        for m in backticks(linea) {
            if m.contains('/') || primero.as_deref() == Some(&m) {
                let rel = ruta_relativa(&m, repo);
                if !rel.is_empty() {
                    archivos
                        .entry(rel)
                        .and_modify(|n: &mut bool| *n = *n || nuevo)
                        .or_insert(nuevo);
                }
            }
        }
    }
    archivos.into_iter().collect()
}
pub(crate) fn linea_integrada(datos: &serde_json::Value) -> bool {
    let v = match datos.get("linea_integrada") {
        Some(v) => v,
        None => return false,
    };
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_u64().is_some_and(|v| v != 0),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(m) => !m.is_empty(),
        serde_json::Value::Null => false,
    }
}

/// Ticket `## Files` (`_archivos_ticket`); relativized against the registered repo.
pub(crate) fn archivos_ticket(gestion: &Path, casa: Option<&Path>, ticket: &str) -> Vec<String> {
    let repo = repo_registrado(gestion, casa);
    datos_ticket(gestion, &repo, ticket).0
}

/// Ids named by the ticket header's `**Depende de:**`, in declaration
/// order. Only the leading comma-separated ids count: `—`, `nada` and
/// `ninguno` name none, and prose after the first id (`en main`, `porque…`)
/// is not a dependency. The segment ends at the next bold field.
pub fn depende_declarada(gestion: &Path, ticket: &str) -> Vec<String> {
    let Some(ruta) = ruta_ticket(gestion, ticket) else {
        return Vec::new();
    };
    let Ok(texto) = std::fs::read_to_string(&ruta) else {
        return Vec::new();
    };
    for linea in texto.lines() {
        let Some(ini) = linea.find("**Depende de:**") else {
            continue;
        };
        let resto = &linea[ini + "**Depende de:**".len()..];
        let segmento = resto.split("**").next().unwrap_or("");
        return ids_declarados(segmento);
    }
    Vec::new()
}

/// Leading uppercase ids of a `**Depende de:**` segment, comma-separated.
fn ids_declarados(segmento: &str) -> Vec<String> {
    let mut salida = Vec::new();
    let mut resto = segmento;
    loop {
        resto = resto.trim_start();
        let Some(id) = crate::lanzables::deps::id_al_inicio(resto) else {
            break;
        };
        let id_len = id.len();
        if !salida.contains(&id) {
            salida.push(id);
        }
        resto = resto.trim_start();
        // Advance past the id just read plus the separator.
        resto = &resto[id_len..];
        resto = resto.trim_start();
        if let Some(siguiente) = resto.strip_prefix(',').or_else(|| resto.strip_prefix(';')) {
            resto = siguiente;
            continue;
        }
        break;
    }
    salida
}

fn linea_declarada(linea: &str) -> Option<String> {
    let ini = linea.find("**Línea:**")?;
    let resto = linea[ini + "**Línea:**".len()..].trim_start();
    let mut fin = 0;
    for (i, c) in resto.char_indices() {
        if !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.') {
            break;
        }
        fin = i + c.len_utf8();
    }
    let nombre = &resto[..fin];
    if nombre.is_empty() {
        return None;
    }
    Some(nombre.to_string())
}

/// Backtick item opening a list line (`.gitignore` counts: no `/` needed).
fn primero_item(linea: &str) -> Option<String> {
    let t = linea.trim_start();
    let t = t
        .strip_prefix('-')
        .or_else(|| t.strip_prefix('*'))?
        .trim_start();
    if !t.starts_with('`') {
        return None;
    }
    let fin = t[1..].find('`')?;
    Some(t[1..1 + fin].to_string())
}

fn backticks(linea: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut resto = linea;
    while let Some(ini) = resto.find('`') {
        let despues = &resto[ini + 1..];
        if let Some(fin) = despues.find('`') {
            let m = despues[..fin].trim();
            if !m.is_empty() {
                out.push(m.to_string());
            }
            resto = &despues[fin + 1..];
        } else {
            break;
        }
    }
    out
}

/// Ticket from a request id (the id prefix before the first `--`).
pub(crate) fn ticket_de_pedido(pid: &str) -> Option<String> {
    relay_request::recibos::ticket_de_pedido(pid)
}

/// Derived verdict for an open-written row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Derivacion {
    /// Stays a candidate.
    Abierta,
    /// Proven closed: excluded and counted as closed.
    Cerrada,
    /// In progress / reported: excluded, not closed.
    Excluida,
}

/// Derived terminal state for an open-written row (closed/reported/progress).
///
/// A non-terminal receipt excludes the row (in progress, like Python); a
/// `closed` receipt or a commit already in main closes it — but only when the
/// deliveries cover the declared `## Partes`
/// (`len(entregas) >= len(declaradas)`, like `status.estado_derivado`):
/// with pending parts the row grafts to `pending` and stays a candidate.
/// Anything else (only terminal receipts, no queue) stays a candidate.
pub(crate) fn derivacion<D: Diffs>(
    ticket: &str,
    recibos: &BTreeMap<String, serde_json::Value>,
    diffs: &D,
    gestion: &std::path::Path,
) -> Derivacion {
    let entregas: Vec<&serde_json::Value> = recibos
        .values()
        .filter(|d| d.get("ticket").and_then(|v| v.as_str()) == Some(ticket))
        .filter(|d| !es_sin_entrega(d.get("status").and_then(|v| v.as_str()).unwrap_or("")))
        .collect();
    if entregas.is_empty() {
        return Derivacion::Abierta;
    }
    let cerrada = entregas.iter().any(|e| {
        let estado = e.get("status").and_then(|v| v.as_str()).unwrap_or("");
        estado == "closed" || en_main_recibo(e, diffs)
    });
    if cerrada {
        let declaradas = partes_de(gestion, ticket).len().max(1);
        if entregas.len() >= declaradas {
            return Derivacion::Cerrada;
        }
        return Derivacion::Abierta;
    }
    if entregas
        .iter()
        .any(|e| !es_final(e.get("status").and_then(|v| v.as_str()).unwrap_or("")))
    {
        return Derivacion::Excluida;
    }
    Derivacion::Abierta
}

/// Receipt states without delivery (`records.SIN_ENTREGA`): never an `entrega`.
pub(crate) fn es_sin_entrega(estado: &str) -> bool {
    matches!(estado, "descartado" | "superseded" | "dropped")
}

/// Terminal receipt states (`records.FINAL`).
pub(crate) fn es_final(estado: &str) -> bool {
    matches!(estado, "closed" | "descartado" | "superseded" | "dropped")
}

/// `en_main`: closed receipt, or its commit merged into the repo main.
fn en_main_recibo<D: Diffs>(datos: &serde_json::Value, diffs: &D) -> bool {
    if datos.get("status").and_then(|v| v.as_str()) == Some("closed") {
        return true;
    }
    let project = datos.get("project").and_then(|v| v.as_str()).unwrap_or("");
    if project.is_empty() {
        return false;
    }
    for clave in ["commit", "integrado"] {
        if let Some(sha) = datos.get(clave).and_then(|v| v.as_str()) {
            if es_sha(sha) && diffs.is_on_main(project, sha) {
                return true;
            }
        }
    }
    false
}

fn es_sha(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| (b as char).is_ascii_hexdigit())
}

/// `(siguiente, anterior_en_main, deps)`: `None` without `## Partes`.
pub(crate) fn siguiente_parte<D: Diffs>(
    gestion: &Path,
    ticket: &str,
    recibos: &BTreeMap<String, serde_json::Value>,
    diffs: &D,
) -> Option<(String, bool, Vec<String>)> {
    let declaradas = partes_de(gestion, ticket);
    if declaradas.is_empty() {
        return None;
    }
    let entregas: Vec<&serde_json::Value> = recibos
        .values()
        .filter(|d| d.get("ticket").and_then(|v| v.as_str()) == Some(ticket))
        .collect();
    let i = entregas.len();
    if i >= declaradas.len() {
        return None;
    }
    let anterior = entregas.is_empty() || entregas.last().is_some_and(|e| en_main_recibo(e, diffs));
    Some((declaradas[i].0.clone(), anterior, declaradas[i].1.clone()))
}

/// `## Partes` items: `(nombre, dependencias)`.
pub(crate) fn partes_de(gestion: &Path, ticket: &str) -> Vec<(String, Vec<String>)> {
    let patron = gestion.join("epic-*");
    let mut rutas: Vec<PathBuf> = Vec::new();
    for epica in glob_simple(&patron).unwrap_or_default() {
        let p = epica.join("tickets").join(format!("{ticket}.md"));
        if p.is_file() {
            rutas.push(p);
        }
    }
    rutas.sort();
    let Some(ruta) = rutas.first() else {
        return Vec::new();
    };
    let texto = match std::fs::read_to_string(ruta) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut dentro = false;
    let mut salida = Vec::new();
    for linea in texto.lines() {
        if linea.trim_start().to_lowercase().starts_with("##") {
            let titulo = linea.trim().trim_start_matches('#').trim();
            if titulo.to_lowercase() == "partes" || titulo.to_lowercase().starts_with("partes ") {
                dentro = true;
            } else if dentro {
                break;
            }
            continue;
        }
        if !dentro {
            continue;
        }
        let t = linea.trim_start();
        if let Some(resto) = t.strip_prefix('-').or_else(|| t.strip_prefix('*')) {
            let resto = resto.trim_start();
            let mut fin = 0;
            for (i, c) in resto.char_indices() {
                if !(c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-') {
                    break;
                }
                fin = i + c.len_utf8();
            }
            if fin == 0 {
                continue;
            }
            let nombre = resto[..fin].to_string();
            let deps = ids_dep(&resto[fin..]);
            salida.push((nombre, deps));
        }
    }
    salida
}

/// Uppercase hyphenated ids in prose (`DEP_ID_RE`).
fn ids_dep(texto: &str) -> Vec<String> {
    let bytes = texto.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if (bytes[i] as char).is_ascii_uppercase() {
            let ini = i;
            let mut j = i;
            while j < bytes.len() && (bytes[j] as char).is_ascii_uppercase() {
                j += 1;
            }
            while j < bytes.len() && (bytes[j] as char).is_ascii_digit() {
                j += 1;
            }
            let mut grupos = 0;
            loop {
                if bytes.get(j) != Some(&b'-') {
                    break;
                }
                let mut k = j + 1;
                let mut len = 0;
                while k < bytes.len()
                    && ((bytes[k] as char).is_ascii_uppercase()
                        || (bytes[k] as char).is_ascii_digit())
                {
                    k += 1;
                    len += 1;
                }
                if len == 0 {
                    break;
                }
                j = k;
                grupos += 1;
            }
            if grupos > 0 {
                let antes = ini > 0 && {
                    let c = bytes[ini - 1] as char;
                    c == '_' || c.is_alphanumeric()
                };
                let despues = j < bytes.len() && {
                    let c = bytes[j] as char;
                    c == '_' || c.is_alphanumeric()
                };
                if !antes && !despues && !out.contains(&texto[ini..j].to_string()) {
                    out.push(texto[ini..j].to_string());
                }
            }
            i = j.max(ini + 1);
        } else {
            i += 1;
        }
    }
    out.sort();
    out
}

/// `## Prompt dev` body with its `TO:`; `None` when unusable.
///
/// Same single read as [`datos_ticket`]: the section runs to the next `##`
/// header, blank edges trim, the first line names the recipient and at least
/// one more non-blank line makes it self-contained (prompts.md, regla 5).
#[must_use]
pub fn prompt_dev(gestion: &Path, ticket: &str) -> Option<String> {
    let ruta = ruta_ticket(gestion, ticket)?;
    let texto = std::fs::read_to_string(&ruta).ok()?;
    let mut dentro = false;
    let mut cuerpo: Vec<String> = Vec::new();
    for linea in texto.lines() {
        let recortada = linea.trim();
        if es_prompt_dev(recortada) {
            dentro = true;
            continue;
        }
        if dentro && es_seccion(recortada) {
            break;
        }
        if dentro {
            cuerpo.push(linea.to_string());
        }
    }
    while cuerpo.first().is_some_and(|l| l.trim().is_empty()) {
        cuerpo.remove(0);
    }
    while cuerpo.last().is_some_and(|l| l.trim().is_empty()) {
        cuerpo.pop();
    }
    if cuerpo.is_empty() || !es_para(cuerpo[0].trim()) {
        return None;
    }
    if !cuerpo[1..].iter().any(|l| !l.trim().is_empty()) {
        return None;
    }
    let mut salida = cuerpo.join("\n");
    salida.push('\n');
    Some(salida)
}

/// `## Prompt dev` header (`^##\s+Prompt\s+dev\s*$`, case-insensitive).
fn es_prompt_dev(recortada: &str) -> bool {
    let t = match recortada.strip_prefix("##") {
        Some(r) if r.starts_with(char::is_whitespace) => r,
        _ => return false,
    };
    let mut partes = t.split_whitespace();
    partes
        .next()
        .is_some_and(|a| a.eq_ignore_ascii_case("prompt"))
        && partes.next().is_some_and(|b| b.eq_ignore_ascii_case("dev"))
        && partes.next().is_none()
}

/// Any `##` section header (`^##\s+`), which ends the prompt section.
fn es_seccion(recortada: &str) -> bool {
    matches!(recortada.strip_prefix("##"), Some(r) if r.starts_with(char::is_whitespace))
}

/// `TO:` with a recipient (`^TO:\s+\S`, case-insensitive).
fn es_para(primera: &str) -> bool {
    if primera.len() < 3 || !primera[..3].eq_ignore_ascii_case("to:") {
        return false;
    }
    let resto = &primera[3..];
    let recortado = resto.trim_start();
    recortado.len() < resto.len() && !recortado.is_empty()
}
