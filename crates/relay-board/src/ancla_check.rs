//! Focus lint for `relay ancla` flags (RUST-ANCLA).
//!
//! Native port of the per-file `board/focus.py::check`: what lets an
//! objective drift, one flag per line. `check_dir` (folder lint, stale
//! lines, decisiones) is NOT part of the anchor: `ancla_flags` only calls
//! this on the files the anchor included.

use super::ancla::{encabezado, estado, lineas_ancla, lineas_objetivo};

/// Row of the directives table.
#[derive(Debug, Clone)]
pub struct Directiva {
    /// `D-<n>` id.
    pub id: String,
    /// objective, constraint, nuance or decision.
    pub clase: String,
    /// Date cell.
    pub fecha: String,
    /// Status cell.
    pub estado: String,
    /// Line number (1-based) in the anchor.
    pub linea: usize,
    /// Supersedes cell, when the table has the column.
    pub sustituye: Option<String>,
    /// Scope cell (`Scope` column, or the third cell in the plain shape).
    pub ambito: String,
    /// Human's words cell (`Human's words` column, or the fourth cell).
    pub texto: String,
    /// `When` cell: empty when the table has no such column (always).
    pub cuando: String,
}

impl Directiva {
    /// Whether the row only applies when creating tickets.
    #[must_use]
    pub fn es_solo_ticket(&self) -> bool {
        cuando_es_ticket(&self.cuando)
    }

    /// Whether the `When` value is one of the known values.
    #[must_use]
    pub fn cuando_conocido(&self) -> bool {
        cuando_conocido(&self.cuando)
    }
}

/// `ticket` in a `When` cell (surrounding space does not count).
#[must_use]
pub fn cuando_es_ticket(cuando: &str) -> bool {
    cuando.trim().eq_ignore_ascii_case("ticket")
}

/// Known `When` values: always (empty, `—` or `-`) or `ticket`.
#[must_use]
pub fn cuando_conocido(cuando: &str) -> bool {
    let v = cuando.trim();
    v.is_empty() || v == "—" || v == "-" || cuando_es_ticket(v)
}

const CLASES: [&str; 4] = ["constraint", "decision", "nuance", "objective"];
const MAX_FILA: usize = 1500;

/// A directive id: `D-` plus alphanumerics and inner dashes (`D-51`,
/// `D-3b`, `D-CIFRAS`, `D-PO1` in the real files), starting and ending
/// on an alphanumeric.
#[must_use]
pub fn es_id(texto: &str) -> bool {
    let Some(resto) = texto.strip_prefix("D-") else {
        return false;
    };
    !resto.is_empty()
        && resto.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && resto
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && resto
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric())
}

/// Split a table row through the one board reader (`\|` stays inside its
/// cell). A row without outer pipes keeps the plain `strip("|")` split.
#[must_use]
pub fn celdas(linea: &str) -> Vec<String> {
    relay_core::status_table::cells(linea).unwrap_or_else(|| {
        linea
            .trim()
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect()
    })
}

/// Lowercased title when `linea` is a `##` section heading.
pub(crate) fn titulo_seccion(linea: &str) -> Option<String> {
    let t = linea.trim();
    if !t.starts_with("##") || t.starts_with("###") {
        return None;
    }
    Some(t.trim_start_matches('#').trim().to_lowercase())
}

/// Whether every cell is only dashes (and optional alignment colons):
/// the markdown separator row, as opposed to a row whose text holds `---`.
pub(crate) fn es_separador(cs: &[String]) -> bool {
    !cs.is_empty()
        && cs.iter().all(|c| {
            let c = c.trim();
            !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':')
        })
}

/// Whether a header row names a directives (rules) table.
pub(crate) fn es_tabla_reglas(cs: &[String]) -> bool {
    let tiene = |nombre: &str| cs.iter().any(|c| c.trim().eq_ignore_ascii_case(nombre));
    tiene("Id") && tiene("Kind") && tiene("Human's words")
}

/// Whether any cell already reads as retired (`executed (`,
/// `superseded by D-` or `suspended by D-`): such a malformed row is
/// not delivered whole to the anchor.
fn tiene_celda_retirada(cs: &[String]) -> bool {
    cs.iter().any(|c| {
        let v = c.trim().to_lowercase();
        v.starts_with("executed (")
            || v.starts_with("superseded by d-")
            || v.starts_with("suspended by d-")
    })
}

/// A malformed row of a directives table: above `## Archived`, under a
/// header naming `Id`, `Kind` and `Human's words`, first cell a valid
/// id, and a cell count different from the header's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaRota {
    /// 1-based line number over the given lines.
    pub linea: usize,
    /// Directive id (first cell).
    pub id: String,
    /// Cells the row actually has.
    pub celdas: usize,
    /// Cells the header has.
    pub esperadas: usize,
}

/// Malformed rows over `ancla`, in file order. The header is forgotten
/// on every `##` heading, so a `## Resultados` table is never a rules
/// table; rows under `## Archived`/`## Log` never count.
#[must_use]
pub fn filas_rotas(ancla: &[&str]) -> Vec<FilaRota> {
    let mut rotas = Vec::new();
    let mut esperadas: Option<usize> = None;
    let mut es_reglas = false;
    let mut archivada = false;
    for (i, linea) in ancla.iter().enumerate() {
        if let Some(titulo) = titulo_seccion(linea) {
            esperadas = None;
            es_reglas = false;
            archivada = titulo == "archived" || titulo == "log";
            continue;
        }
        let cs = celdas(linea);
        if cs.first().is_some_and(|c| c.eq_ignore_ascii_case("id")) {
            es_reglas = es_tabla_reglas(&cs);
            esperadas = Some(cs.len());
            continue;
        }
        if archivada || !es_reglas || es_separador(&cs) {
            continue;
        }
        let Some(esperadas) = esperadas else {
            continue;
        };
        if cs.len() != esperadas && cs.first().is_some_and(|c| es_id(c)) {
            rotas.push(FilaRota {
                linea: i + 1,
                id: cs[0].clone(),
                celdas: cs.len(),
                esperadas,
            });
        }
    }
    rotas
}

/// Rows of the directives table over the anchor lines.
#[must_use]
pub fn directivas(ancla: &[&str]) -> Vec<Directiva> {
    let mut encontradas = Vec::new();
    let mut cols: Option<Vec<String>> = None;
    let mut archivada = false;
    let mut en_resultados = false;
    for (i, linea) in ancla.iter().enumerate() {
        if let Some(titulo) = titulo_seccion(linea) {
            cols = None;
            archivada = titulo == "archived" || titulo == "log";
            en_resultados = titulo == "resultados" || titulo.starts_with("resultados ");
            continue;
        }
        let cs = celdas(linea);
        if cs.first().is_some_and(|c| c.eq_ignore_ascii_case("Id")) {
            cols = Some(cs);
        } else if en_resultados {
            continue;
        } else if cs.first().is_some_and(|c| es_id(c)) {
            let n = i + 1;
            if let Some(ref columnas) = cols {
                if es_tabla_reglas(columnas) && cs.len() != columnas.len() {
                    // Malformed row: delivered whole, unparsed, unless
                    // already retired or under `## Archived`.
                    if archivada || tiene_celda_retirada(&cs) {
                        continue;
                    }
                    encontradas.push(Directiva {
                        id: cs[0].clone(),
                        clase: cs.get(1).cloned().unwrap_or_default(),
                        fecha: String::new(),
                        estado: "in force".to_string(),
                        linea: n,
                        sustituye: None,
                        ambito: cs.get(2).cloned().unwrap_or_default(),
                        texto: format!(
                            "fila mal escrita ({} celdas de {}): {}",
                            cs.len(),
                            columnas.len(),
                            linea.trim()
                        ),
                        cuando: String::new(),
                    });
                    continue;
                }
            }
            if cs.len() < 6 {
                continue;
            }
            let con_columnas = match cols {
                Some(ref columnas) => {
                    cs.len() == columnas.len()
                        && columnas.contains(&"Date".to_string())
                        && columnas.contains(&"Human's words".to_string())
                        && columnas.contains(&"Status".to_string())
                }
                None => false,
            };
            if con_columnas {
                let Some(ref columnas) = cols else { continue };
                let fila: std::collections::HashMap<&str, &str> = columnas
                    .iter()
                    .zip(cs.iter())
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                encontradas.push(Directiva {
                    id: cs[0].clone(),
                    clase: cs[1].clone(),
                    fecha: fila.get("Date").unwrap_or(&"").to_string(),
                    estado: fila.get("Status").unwrap_or(&"").to_string(),
                    linea: n,
                    sustituye: fila.get("Supersedes").map(|s| s.to_string()),
                    ambito: fila.get("Scope").unwrap_or(&"").to_string(),
                    texto: fila.get("Human's words").unwrap_or(&"").to_string(),
                    cuando: fila.get("When").map(|s| s.to_string()).unwrap_or_default(),
                });
            } else {
                encontradas.push(Directiva {
                    id: cs[0].clone(),
                    clase: cs[1].clone(),
                    fecha: cs[cs.len() - 2].clone(),
                    estado: cs[cs.len() - 1].clone(),
                    linea: n,
                    sustituye: None,
                    ambito: cs.get(2).cloned().unwrap_or_default(),
                    texto: cs.get(3).cloned().unwrap_or_default(),
                    cuando: String::new(),
                });
            }
        }
    }
    encontradas
}

/// `superseded by <id>` search (the lint cites drift, it never edits).
fn cita_sustituido(texto: &str) -> Option<String> {
    for (i, _) in texto.char_indices() {
        if let Some(cola) = texto[i..].strip_prefix("superseded by D-") {
            let id = id_desde(cola);
            if !id.is_empty() {
                return Some(format!("D-{id}"));
            }
        }
    }
    None
}

/// DID tail at the start of `cola` (`[A-Z]*\d+` prefix).
fn id_desde(cola: &str) -> String {
    let mut fin = 0;
    for c in cola.chars() {
        if c.is_ascii_uppercase() {
            fin += c.len_utf8();
        } else {
            break;
        }
    }
    let mut digitos = 0;
    for c in cola[fin..].chars() {
        if c.is_ascii_digit() {
            digitos += c.len_utf8();
        } else {
            break;
        }
    }
    if digitos == 0 {
        return String::new();
    }
    cola[..fin + digitos].to_string()
}

/// Whether a status cell counts as in force (`STATUS_OK.match`, prefix).
fn estado_ok(estado: &str) -> bool {
    if estado == "in force" {
        return true;
    }
    if let Some(resto) = estado.strip_prefix("in force") {
        if resto
            .chars()
            .next()
            .is_some_and(|c| !c.is_alphanumeric() && c != '_')
        {
            return true;
        }
    }
    for prefijo in ["superseded by D-", "suspended by D-"] {
        if let Some(cola) = estado.strip_prefix(prefijo) {
            if !id_desde(cola).is_empty() {
                return true;
            }
        }
    }
    if let Some(cola) = estado.strip_prefix("executed (") {
        if cola.find(')').is_some_and(|cierre| cierre > 0) {
            return true;
        }
    }
    false
}

/// The one size measure behind `relay ancla` and `relay focus check`:
/// `(lines, bytes)` over the counted lines, bytes as their
/// `"\n"`-joined length. `ticket`-only rows never count (they are not
/// printed whole in the anchor). In an epic only the objective lines
/// and the in-force rows count, so an `EPIC.md` plan in prose is not
/// measured; everywhere else every anchor line but the `ticket` rows
/// counts.
#[must_use]
pub fn medida_tamano(texto: &str, es_epica: bool) -> (usize, usize) {
    let ancla = lineas_ancla(texto);
    let ds = directivas(&ancla);
    let contadas: Vec<&str> = if es_epica {
        let mut v = lineas_objetivo(texto);
        for d in ds
            .iter()
            .filter(|d| d.estado.trim() == "in force" && !d.es_solo_ticket())
        {
            if let Some(linea) = ancla.get(d.linea - 1) {
                v.push(linea);
            }
        }
        v
    } else {
        let ticket: std::collections::HashSet<usize> = ds
            .iter()
            .filter(|d| d.es_solo_ticket())
            .map(|d| d.linea)
            .collect();
        ancla
            .iter()
            .enumerate()
            .filter(|(i, _)| !ticket.contains(&(i + 1)))
            .map(|(_, l)| *l)
            .collect()
    };
    (contadas.len(), contadas.join("\n").len())
}

/// Flags of one focus file (empty when the file is clean). The caller
/// names the file kind (`es_epica`, by file name) because an `EPIC.md`
/// header need not say so.
#[must_use]
pub fn revisar_con_epica(
    texto: &str,
    max_lineas: usize,
    max_bytes: usize,
    es_epica: bool,
) -> Vec<String> {
    let mut flags = Vec::new();
    match estado(texto) {
        None => flags
            .push("no \"**State:**\" line (active, paused, or closed (YYYY-MM-DD))".to_string()),
        Some(e) => {
            let cerrada = (e == "active" || e == "paused")
                || (e.starts_with("closed (")
                    && e.ends_with(')')
                    && e.len() == "closed (YYYY-MM-DD)".len()
                    && e[8..18].chars().enumerate().all(|(i, c)| {
                        if [4, 7].contains(&i) {
                            c == '-'
                        } else {
                            c.is_ascii_digit()
                        }
                    }));
            if !cerrada {
                flags.push(format!(
                    "state '{e}': expected active, paused, or closed (YYYY-MM-DD)"
                ));
            }
        }
    }
    match encabezado(texto, "Level") {
        Some(nivel) if nivel == "line" => flags.push(
            "level 'line': the line level is gone; its directives live in the epic's EPIC.md"
                .to_string(),
        ),
        Some(nivel) if nivel == "project" || nivel == "epic" => {}
        Some(nivel) => flags.push(format!(
            "level '{nivel}': expected a \"**Level:**\" line with project or epic"
        )),
        None => flags
            .push("level 'None': expected a \"**Level:**\" line with project or epic".to_string()),
    }
    let ancla = lineas_ancla(texto);
    let (lineas_medidas, tamano) = medida_tamano(texto, es_epica);
    if lineas_medidas > max_lineas {
        flags.push(format!(
            "anchor is {} lines (max {max_lineas}): archive superseded directives, or the work has too many open fronts (rule 7)",
            lineas_medidas
        ));
    }
    if tamano > max_bytes {
        flags.push(format!(
            "anchor is {tamano} bytes (max {max_bytes}): archive executed and superseded directives; never summarize the human's words to fit"
        ));
    }
    let ds = directivas(&ancla);
    let rotas = filas_rotas(&ancla);
    let lineas_rotas: std::collections::HashSet<usize> = rotas.iter().map(|r| r.linea).collect();
    let mut todas: std::collections::HashMap<String, Directiva> = std::collections::HashMap::new();
    for d in directivas(&texto.lines().collect::<Vec<_>>()) {
        todas.insert(d.id.clone(), d);
    }
    let normales: Vec<&Directiva> = ds
        .iter()
        .filter(|d| !lineas_rotas.contains(&d.linea))
        .collect();
    if !normales.is_empty() && normales.iter().all(|d| d.sustituye.is_none()) {
        flags.push(
            "the directives table has no Supersedes column: add it before Status and fill each row with the ids it makes obsolete, or — after checking"
                .to_string(),
        );
    }
    flags.extend(banderas_sustituye(&ds, &todas));
    for rota in &rotas {
        flags.push(format!(
            "line {}: {} has {} cells, the table has {}",
            rota.linea, rota.id, rota.celdas, rota.esperadas
        ));
    }
    let mut vistas: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for d in &ds {
        if lineas_rotas.contains(&d.linea) {
            continue;
        }
        if let Some(primera) = vistas.insert(d.id.as_str(), d.linea) {
            flags.push(format!(
                "line {}: {} repeats (first at line {primera})",
                d.linea, d.id
            ));
        }
        if !CLASES.contains(&d.clase.as_str()) {
            flags.push(format!(
                "line {}: {} has kind '{}', expected one of constraint, decision, nuance, objective",
                d.linea, d.id, d.clase
            ));
        }
        if !d.cuando_conocido() {
            flags.push(format!(
                "line {}: {} has When '{}', expected empty, —, - or ticket (treated as always)",
                d.linea,
                d.id,
                d.cuando.trim()
            ));
        }
        if !estado_ok(&d.estado) {
            flags.push(format!(
                "line {}: {} has status '{}', expected in force, superseded or suspended by D-<n>, or executed (<report>)",
                d.linea, d.id, d.estado
            ));
        }
        let verbo = d.estado.split_whitespace().next().unwrap_or("");
        if verbo == "executed" || verbo == "superseded" {
            flags.push(format!(
                "line {}: {} is {verbo}: move it to ## Archived",
                d.linea, d.id
            ));
        }
        if ancla[d.linea - 1].chars().count() > MAX_FILA {
            flags.push(format!(
                "line {}: {} row is {} chars (max {MAX_FILA}): one directive per row",
                d.linea,
                d.id,
                ancla[d.linea - 1].chars().count()
            ));
        }
    }
    // A superseded status naming an id that does not exist is drift.
    let todos_ids: std::collections::HashSet<&str> =
        todas.values().map(|d| d.id.as_str()).collect();
    let mut por_linea: Vec<&Directiva> = todas.values().collect();
    por_linea.sort_by_key(|d| d.linea);
    for d in por_linea {
        let Some(citado) = cita_sustituido(&d.estado) else {
            continue;
        };
        if !todos_ids.contains(citado.as_str()) {
            flags.push(format!(
                "line {}: {} is superseded by {citado}, which does not exist",
                d.linea, d.id
            ));
        }
    }
    let vigentes: Vec<&Directiva> = ds
        .iter()
        .filter(|d| {
            d.clase == "objective" && d.estado == "in force" && !lineas_rotas.contains(&d.linea)
        })
        .collect();
    if vigentes.len() != 1 {
        let nombres = vigentes
            .iter()
            .map(|d| d.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let nombres = if nombres.is_empty() {
            "none".to_string()
        } else {
            nombres
        };
        flags.push(format!(
            "{} objectives in force ({nombres}): exactly one is expected",
            vigentes.len()
        ));
    }
    flags
}

/// A new directive names what it makes obsolete, and each name it cites is
/// marked superseded by it.
fn banderas_sustituye(
    ds: &[Directiva],
    todas: &std::collections::HashMap<String, Directiva>,
) -> Vec<String> {
    let mut flags = Vec::new();
    for d in ds {
        let Some(sust) = d.sustituye.as_deref() else {
            continue;
        };
        let v = sust.trim();
        if v.is_empty() {
            flags.push(format!(
                "line {}: {} has an empty Supersedes: write the ids it makes obsolete, or — after checking the directives in force",
                d.linea, d.id
            ));
            continue;
        }
        if v == "—" || v == "-" {
            continue;
        }
        for viejo in v
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
        {
            if !es_id(viejo) {
                flags.push(format!(
                    "line {}: {} supersedes '{viejo}': expected D-<n> ids or —",
                    d.linea, d.id
                ));
            } else if !todas.contains_key(viejo) {
                flags.push(format!(
                    "line {}: {} supersedes {viejo}, which does not exist",
                    d.linea, d.id
                ));
            } else if todas[viejo].estado != format!("superseded by {}", d.id) {
                flags.push(format!(
                    "line {}: {} supersedes {viejo}, which is still '{}': mark it superseded by {} and move it to ## Archived",
                    d.linea, d.id, todas[viejo].estado, d.id
                ));
            }
        }
    }
    flags
}

#[cfg(test)]
mod pruebas {
    use super::{directivas, medida_tamano, revisar_con_epica};

    const ENCABEZADO: &str = "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n\
         |---|---|---|---|---|---|---|\n";
    const OBJETIVO: &str =
        "| D-101 | objective | project | objetivo sintetico | 2026-01-01 | — | in force |\n";

    fn buscar<'a>(ds: &'a [super::Directiva], id: &str) -> Option<&'a super::Directiva> {
        ds.iter().find(|d| d.id == id)
    }

    #[test]
    fn directivas_entrega_fila_rota_cruda_con_menos_y_mas_celdas() {
        let texto = format!(
            "# Foco sintetico\n\n{ENCABEZADO}{OBJETIVO}\
             | D-102 | decision | project | texto sintetico de cuatro celdas |\n\
             | D-103 | constraint | project | texto partido | con pipe suelto | 2026-01-02 | — | in force |\n\
             | D-104 |\n"
        );
        let ds = directivas(&texto.lines().collect::<Vec<_>>());
        let corta = buscar(&ds, "D-102");
        assert!(corta.is_some(), "la fila de 4 celdas se entrega: {ds:?}");
        let corta = corta.unwrap();
        assert_eq!(
            corta.texto,
            "fila mal escrita (4 celdas de 7): | D-102 | decision | project | texto sintetico de cuatro celdas |"
        );
        assert_eq!(
            corta.clase, "decision",
            "ordena por su segunda celda conocida"
        );
        assert_eq!(
            corta.estado, "in force",
            "llega al ancla como cualquier fila en vigor"
        );
        assert!(!corta.es_solo_ticket(), "vale siempre, sin When adivinado");
        let larga = buscar(&ds, "D-103");
        assert!(
            larga.is_some(),
            "la fila de 8 celdas se entrega entera: {ds:?}"
        );
        let larga = larga.unwrap();
        assert_eq!(
            larga.texto,
            "fila mal escrita (8 celdas de 7): | D-103 | constraint | project | texto partido | con pipe suelto | 2026-01-02 | — | in force |"
        );
        let de_una = buscar(&ds, "D-104");
        assert!(
            de_una.is_some(),
            "la fila de 1 celda no se pierde ni rompe: {ds:?}"
        );
        let de_una = de_una.unwrap();
        assert_eq!(de_una.texto, "fila mal escrita (1 celdas de 7): | D-104 |");
        assert_eq!(
            de_una.clase, "",
            "sin segunda celda no hay clase que adivinar"
        );
    }

    #[test]
    fn directivas_no_entrega_fila_rota_retirada_ni_archivada() {
        let texto = format!(
            "# Foco sintetico\n\n{ENCABEZADO}{OBJETIVO}\
             | D-105 | decision | project | texto | superseded by D-101 | extra | otra | sobra |\n\
             | D-106 | decision | project | texto | suspended by D-101 |\n\
             | D-107 | decision | project | texto | executed (informe) |\n\
             ## Archived\n\n\
             | D-108 | decision | project | texto archivado | 2026-01-01 |\n"
        );
        let ds = directivas(&texto.lines().collect::<Vec<_>>());
        for id in ["D-105", "D-106", "D-107", "D-108"] {
            assert!(buscar(&ds, id).is_none(), "{id} no se entrega: {ds:?}");
        }
    }

    #[test]
    fn directivas_no_trata_un_resultado_como_regla() {
        let texto = format!(
            "# Epica sintetica\n\n{ENCABEZADO}{OBJETIVO}\n\
             ## Resultados\n\n\
             | D-111 | Condicion sin cabecera | cumple | informe | parte | otra |\n\
             | Id | Resultado | Estado | Evidencia |\n\
             |---|---|---|---|\n\
             | D-109 | Condicion sintetica | cumple | informe sintetico |\n\
             | D-110 | Condicion con pipes | cumple | informe | parte | otra |\n"
        );
        let ds = directivas(&texto.lines().collect::<Vec<_>>());
        assert!(buscar(&ds, "D-101").is_some(), "la regla verdadera sigue");
        for id in ["D-109", "D-110", "D-111"] {
            assert!(
                buscar(&ds, id).is_none(),
                "{id} es resultado, no regla: {ds:?}"
            );
        }
    }

    /// Renaming a column must not silence the rules under it.
    #[test]
    fn directivas_lee_una_tabla_con_otro_nombre_de_columna() {
        let texto = "# Foco sintetico\n\n\
             | Id | Kind | Scope | Words | Date | Supersedes | Status |\n\
             |---|---|---|---|---|---|---|\n\
             | D-112 | decision | project | texto sintetico | 2026-01-02 | — | in force |\n";
        let ds = directivas(&texto.lines().collect::<Vec<_>>());
        let fila = buscar(&ds, "D-112");
        assert!(fila.is_some(), "la regla no se pierde: {ds:?}");
        assert_eq!(fila.unwrap().estado, "in force");
        assert_eq!(fila.unwrap().texto, "texto sintetico");
    }

    #[test]
    fn revisar_avisa_una_sola_vez_por_fila_rota_y_no_la_cuenta_objetivo() {
        let texto = format!(
            "# Foco sintetico\n\n**Level:** project\n**State:** active\n\n{ENCABEZADO}{OBJETIVO}\
             | D-102 | raro | project | texto sintetico roto |\n\
             | D-103 | objective | project | objetivo sintetico roto |\n"
        );
        let flags = revisar_con_epica(&texto, 60, 12000, false);
        assert_eq!(
            flags
                .iter()
                .filter(|f| f.contains("has 4 cells, the table has 7"))
                .count(),
            2,
            "una advertencia por fila rota: {flags:?}"
        );
        assert!(
            flags
                .iter()
                .any(|f| f == "line 9: D-102 has 4 cells, the table has 7"),
            "el aviso nombra línea, id y conteos: {flags:?}"
        );
        assert!(
            !flags.iter().any(|f| f.contains("D-102")
                && (f.contains("kind") || f.contains("status") || f.contains("When"))),
            "no opina de tipo, estado ni When de la rota: {flags:?}"
        );
        assert!(
            !flags.iter().any(|f| f.contains("objectives in force")),
            "la fila rota objetivo no cuenta como objetivo en vigor: {flags:?}"
        );
    }

    #[test]
    fn medida_proyecto_no_cuenta_las_filas_ticket() {
        let mut texto = String::from(
            "# Foco sintetico\n\n**Level:** project\n**State:** active\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-1 | objective | project | objetivo sintetico | 2026-01-01 | — |  | in force |\n",
        );
        for n in 2..=71 {
            texto.push_str(&format!(
                "| D-{n} | nuance | project | regla de ticket sintetica {n} | 2026-01-02 | — | ticket | in force |\n"
            ));
        }
        assert_eq!(
            medida_tamano(&texto, false).0,
            8,
            "78 líneas de ancla menos las 70 filas ticket"
        );
        let flags = revisar_con_epica(&texto, 60, 12000, false);
        assert!(
            !flags.iter().any(|f| f.contains("anchor is")),
            "sobre 60 solo por filas ticket no hay aviso de tamaño: {flags:?}"
        );
    }

    #[test]
    fn medida_epica_solo_cuenta_objetivo_y_filas_vigentes() {
        let mut texto = String::from(
            "# Epica sintetica\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> objetivo sintetico de la epica\n\n## Plan\n\n",
        );
        for i in 1..=200 {
            texto.push_str(&format!("Linea de plan sintetica {i} con texto\n"));
        }
        texto.push_str(
            "\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-1 | objective | epic | objetivo sintetico de la epica | 2026-01-01 | — |  | in force |\n",
        );
        for n in 2..=8 {
            texto.push_str(&format!(
                "| D-{n} | nuance | epic | regla vigente sintetica {n} | 2026-01-02 | — |  | in force |\n"
            ));
        }
        texto.push_str(
            "| D-9 | nuance | epic | regla sustituida sintetica | 2026-01-02 | — |  | superseded by D-2 |\n| D-10 | nuance | epic | regla de ticket sintetica | 2026-01-02 | — | ticket | in force |\n",
        );
        assert_eq!(
            medida_tamano(&texto, true).0,
            9,
            "la línea del objetivo más las 8 filas vigentes no ticket"
        );
        assert!(
            medida_tamano(&texto, false).0 > 60,
            "como proyecto sí pasaría de 60: el plan contaría"
        );
        let flags = revisar_con_epica(&texto, 60, 12000, true);
        assert!(
            !flags.iter().any(|f| f.contains("anchor is")),
            "200 líneas de plan y 8 reglas no marcan tamaño en una épica: {flags:?}"
        );
    }
}
