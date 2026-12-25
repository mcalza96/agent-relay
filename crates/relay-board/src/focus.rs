//! Focus files: anchors and checks as pure text transforms.
//!
//! Ports the pure half of `scripts/board/focus.py`: `anchor_lines`,
//! `anchor_text`, `tickets_header` and the per-file
//! `check` (`clase_ticket` lives in `relay_engine_entrega::merge_encolar`). IO stays in the CLI layer;
//! `pm_lines`/`focus_dir` resolution too (needs the `roles` registry).
//! No `std::env`, no clock.
#![forbid(unsafe_code)]

use std::collections::HashMap;

/// End of the anchor: everything from here on is history (`## Archived`/`## Log`).
pub fn es_fin_ancla(linea: &str) -> bool {
    let t = linea.trim();
    if !t.starts_with("##") {
        return false;
    }
    let titulo = t.trim_start_matches('#').trim().to_lowercase();
    titulo == "archived" || titulo == "log"
}

/// Anchor lines: everything above `## Archived` (or legacy `## Log`).
pub fn anchor_lines(texto: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for linea in texto.lines() {
        if es_fin_ancla(linea) {
            break;
        }
        out.push(linea);
    }
    out
}

/// `<!-- path -->\n` plus the anchor lines, right-trimmed (`anchor_text`).
pub fn anchor_text(ruta: &str, texto: &str) -> String {
    format!(
        "<!-- {ruta} -->\n{}",
        anchor_lines(texto).join("\n").trim_end()
    )
}

/// `**Name:** value` header, or `None`.
pub fn header(texto: &str, nombre: &str) -> Option<String> {
    for linea in texto.lines() {
        let t = linea.trim();
        let pref = format!("**{nombre}:**");
        if let Some(resto) = t.strip_prefix(&pref) {
            return Some(resto.trim().to_string());
        }
    }
    None
}

/// Tickets of a `tickets: A, B, C` decision header, in order.
pub fn tickets_header(texto: &str) -> Vec<String> {
    for linea in texto.lines() {
        let t = linea.trim();
        for pref in ["tickets:", "Tickets:"] {
            if let Some(resto) = t.strip_prefix(pref) {
                return resto
                    .split(',')
                    .map(|s| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        }
    }
    Vec::new()
}

/// Kinds a directive row may declare.
pub const KINDS: [&str; 4] = ["objective", "constraint", "nuance", "decision"];

/// One row of an epic's `## Resultados` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoFila {
    pub id: String,
    pub resultado: String,
    pub estado: String,
    pub evidencia: String,
    /// 1-based line number inside the file text.
    pub linea: usize,
}

/// States a `## Resultados` row may declare.
pub const ESTADOS_RESULTADO: [&str; 3] = ["no cumple", "cumple", "retirado"];

/// `Estado` cell, normalized for comparison: lowercase, single spaces.
pub fn estado_resultado_normalizado(estado: &str) -> String {
    estado
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether an `Evidencia` cell says nothing: empty, or the placeholder
/// dash the model table starts with (`—` in `epic-distribucion/EPIC.md`).
pub fn evidencia_vacia(evidencia: &str) -> bool {
    matches!(evidencia.trim(), "" | "—" | "–" | "-")
}

/// Whether a row is `retirado` (discarded by the owner): the one
/// place the state rule lives, so readers do not repeat it. A
/// withdrawn row no longer counts as missing or pending.
#[must_use]
pub fn es_retirado(estado: &str) -> bool {
    estado_resultado_normalizado(estado) == "retirado"
}

/// Whether `fila` is `retirado`.
#[must_use]
pub fn fila_retirada(fila: &ResultadoFila) -> bool {
    es_retirado(&fila.estado)
}

fn escapar_celda(texto: &str) -> String {
    texto.replace('|', "\\|")
}

/// Rows of the `## Resultados` section, or `None` when the file has no
/// such section. An unescaped `|` inside a cell does not break the row:
/// cells past the fourth rejoin into `Evidencia` with `|`, and `\|`
/// (the escaped form the writer emits) reads back as a plain `|`.
pub fn resultados_de(texto: &str) -> Option<Vec<ResultadoFila>> {
    let mut filas = Vec::new();
    let mut en_seccion = false;
    let mut vista_cabecera = false;
    let mut hay_seccion = false;
    for (i, linea) in texto.lines().enumerate() {
        let t = linea.trim();
        if t.starts_with("## ") || t == "##" {
            let titulo = t.trim_start_matches('#').trim().to_lowercase();
            if titulo == "resultados" || titulo.starts_with("resultados ") {
                en_seccion = true;
                hay_seccion = true;
                vista_cabecera = false;
                continue;
            }
            if en_seccion {
                break;
            }
            continue;
        }
        if !en_seccion {
            continue;
        }
        let Some(celdas) = relay_core::status_table::cells(t) else {
            continue;
        };
        if celdas.len() >= 4
            && celdas[0].eq_ignore_ascii_case("id")
            && celdas[1].eq_ignore_ascii_case("resultado")
            && celdas[2].eq_ignore_ascii_case("estado")
            && celdas[3].eq_ignore_ascii_case("evidencia")
        {
            vista_cabecera = true;
            continue;
        }
        if !vista_cabecera || celdas.len() < 4 {
            continue;
        }
        if celdas.iter().all(|c| {
            let c = c.trim();
            !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':')
        }) {
            continue;
        }
        let id = celdas[0].trim().to_string();
        if id.is_empty() || id.eq_ignore_ascii_case("id") {
            continue;
        }
        filas.push(ResultadoFila {
            id,
            resultado: celdas[1].trim().to_string(),
            estado: celdas[2].trim().to_string(),
            evidencia: celdas[3..].join("|").trim().to_string(),
            linea: i + 1,
        });
    }
    hay_seccion.then_some(filas)
}

/// The row `id` names, exact first and case-insensitive after (ids are
/// codes; `marcar_resultado` resolves the same way).
fn buscar_resultado<'a>(filas: &'a [ResultadoFila], id: &str) -> Option<&'a ResultadoFila> {
    filas
        .iter()
        .find(|f| f.id == id)
        .or_else(|| filas.iter().find(|f| f.id.eq_ignore_ascii_case(id)))
}

/// Literal `- <id>: <texto>` lines for a dev encargo: the id and the
/// result text exactly as [`resultados_de`] read them (never summarized
/// or cut), and a named not-found line for an id the section does not
/// carry — a missing id never stops the launch. A `retirado` row
/// contributes only its id, that it is retirado, its motive and the
/// instruction not to implement it; its result text never travels.
#[must_use]
pub fn lineas_resultado_encargo(filas: &[ResultadoFila], ids: &[String]) -> Vec<String> {
    ids.iter()
        .map(|id| match buscar_resultado(filas, id) {
            Some(fila) if fila_retirada(fila) => format!(
                "- {}: retirado en la `## Resultados` de la épica (motivo: {}); no lo implementes",
                fila.id,
                fila.evidencia.trim()
            ),
            Some(fila) => format!("- {}: {}", fila.id, fila.resultado),
            None => format!("- {id}: no encontrado en la `## Resultados` de la épica"),
        })
        .collect()
}

/// Warnings for `status alta` (never a refusal): the epic has results
/// and the ticket names none, names one that does not exist, names
/// one that already `cumple`, or names one that is `retirado`. Empty
/// when the epic has no rows, when every row is `retirado` and the
/// ticket names none, or when every named id exists and is still
/// in force without `cumple`.
#[must_use]
pub fn avisos_resultados(filas: &[ResultadoFila], declarados: Option<&[String]>) -> Vec<String> {
    if filas.is_empty() {
        return Vec::new();
    }
    let Some(ids) = declarados.filter(|ids| !ids.is_empty()) else {
        // Nothing pending to name: every result was withdrawn.
        if filas.iter().all(fila_retirada) {
            return Vec::new();
        }
        return vec![
            "la épica tiene resultados y el ticket no nombra ninguno (`**Aporta a:**`)".to_string(),
        ];
    };
    let mut avisos = Vec::new();
    for id in ids {
        match buscar_resultado(filas, id) {
            None => avisos.push(format!("{id} no existe en la `## Resultados` de la épica")),
            Some(fila) if fila_retirada(fila) => {
                avisos.push(format!(
                    "{id} está retirado en la `## Resultados` de la épica"
                ));
            }
            Some(fila) if estado_resultado_normalizado(&fila.estado) == "cumple" => {
                avisos.push(format!("{id} ya cumple en la `## Resultados` de la épica"));
            }
            Some(_) => {}
        }
    }
    avisos
}

/// `texto` with the `## Resultados` row `id` set to `estado` and
/// `evidencia`. Only that line changes; every other line is kept byte
/// for byte. A `|` in the evidence is written `\|` so it cannot break
/// the table. Rejects an unknown state, an empty evidence (a placeholder
/// dash included), a missing section/row, and a duplicated id.
pub fn marcar_resultado(
    texto: &str,
    id: &str,
    estado: &str,
    evidencia: &str,
) -> Result<String, String> {
    let estado = estado_resultado_normalizado(estado);
    if !ESTADOS_RESULTADO.contains(&estado.as_str()) {
        return Err(format!(
            "estado {estado:?} desconocido: expected cumple, no cumple or retirado"
        ));
    }
    let evidencia: String = evidencia
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let evidencia = evidencia.trim();
    if evidencia_vacia(evidencia) {
        return Err(format!(
            "{id}: sin evidencia: '{estado}' requires a non-empty --evidencia"
        ));
    }
    let Some(filas) = resultados_de(texto) else {
        return Err(format!("{id}: el archivo no tiene sección ## Resultados"));
    };
    let mut lineas: Vec<String> = texto.split('\n').map(str::to_string).collect();
    let mut encontradas: Vec<&ResultadoFila> = filas.iter().filter(|f| f.id == id).collect();
    if encontradas.is_empty() {
        // Ids are codes; a case-only difference still names the same row.
        encontradas = filas
            .iter()
            .filter(|f| f.id.eq_ignore_ascii_case(id))
            .collect();
    }
    match encontradas.len() {
        0 => Err(format!("{id}: no está en ## Resultados")),
        1 => {
            let fila = encontradas[0];
            let crlf = lineas[fila.linea - 1].ends_with('\r');
            let mut nueva = format!(
                "| {} | {} | {} | {} |",
                fila.id,
                escapar_celda(&fila.resultado),
                estado,
                escapar_celda(evidencia)
            );
            if crlf {
                nueva.push('\r');
            }
            lineas[fila.linea - 1] = nueva;
            Ok(lineas.join("\n"))
        }
        _ => Err(format!("{id}: id repetido en ## Resultados")),
    }
}

/// Check one focus file text; returns flag lines (`check` per file).
///
/// Mirrors `board/focus.py::check` messages (English) so `relay focus check`
/// matches the Python snapshot: level/state shape, duplicate ids, kinds,
/// statuses, executed/superseded rows still in the anchor, row length and
/// zero-or-several objectives in force.
pub fn check_texto(nombre: &str, texto: &str) -> Vec<String> {
    let mut flags = Vec::new();
    // EPIC.md is the epic level by name: its header is prose, not the
    // project file's shape, so only a declared Level/State is validated.
    let es_epica = nombre.ends_with("EPIC.md");
    let estado = header(texto, "State").unwrap_or_default();
    let estado_ok = ["active", "paused"].contains(&estado.to_lowercase().as_str())
        || (estado.to_lowercase().starts_with("closed (") && estado.ends_with(')'));
    // Python reports missing/invalid state first.
    if header(texto, "State").is_none() {
        if !es_epica {
            flags.push(
                "no \"**State:**\" line (active, paused, or closed (YYYY-MM-DD))".to_string(),
            );
        }
    } else if !estado_ok {
        flags.push(format!(
            "state {estado:?}: expected active, paused, or closed (YYYY-MM-DD)"
        ));
    }
    let nivel = header(texto, "Level").unwrap_or_default();
    if nivel == "line" {
        flags.push(
            "level 'line': the line level is gone; its directives live in the epic's EPIC.md"
                .to_string(),
        );
    } else if nivel.is_empty() {
        if !es_epica {
            flags.push(
                "level None: expected a \"**Level:**\" line with project or epic".to_string(),
            );
        }
    } else if nivel != "project" && nivel != "epic" {
        flags.push(format!(
            "level {nivel:?}: expected a \"**Level:**\" line with project or epic"
        ));
    }
    // Directive rows in the anchor only (like `directives(anchor)`).
    let ancla = anchor_lines(texto);
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut en_fuerza: Vec<String> = Vec::new();
    let mut columna_when: Option<usize> = None;
    let mut encabezado: Option<usize> = None;
    let mut es_reglas = false;
    let mut en_resultados = false;
    for (i, linea) in ancla.iter().enumerate() {
        if let Some(titulo) = crate::ancla_check::titulo_seccion(linea) {
            columna_when = None;
            encabezado = None;
            es_reglas = false;
            en_resultados = titulo == "resultados" || titulo.starts_with("resultados ");
            continue;
        }
        let t = linea.trim();
        if !t.starts_with('|') {
            continue;
        }
        let celdas = crate::ancla_check::celdas(linea);
        if celdas.first().is_some_and(|c| c.eq_ignore_ascii_case("id")) {
            columna_when = celdas
                .iter()
                .position(|c| c.trim().eq_ignore_ascii_case("when"));
            encabezado = Some(celdas.len());
            es_reglas = crate::ancla_check::es_tabla_reglas(&celdas);
            continue;
        }
        if en_resultados || crate::ancla_check::es_separador(&celdas) || celdas.is_empty() {
            continue;
        }
        let linea_n = i + 1;
        if let Some(esperadas) = encabezado {
            if es_reglas {
                if celdas.len() != esperadas && crate::ancla_check::es_id(&celdas[0]) {
                    flags.push(format!(
                        "line {linea_n}: {} has {} cells, the table has {esperadas}",
                        celdas[0],
                        celdas.len()
                    ));
                    continue;
                }
            } else {
                continue;
            }
        }
        if celdas.len() < 2 {
            continue;
        }
        let id = celdas[0].trim();
        if id.is_empty() || !id.starts_with("D-") {
            continue;
        }
        if let Some(primera) = ids.get(id) {
            flags.push(format!(
                "line {linea_n}: {id} repeats (first at line {primera})"
            ));
        } else {
            ids.insert(id.to_string(), linea_n);
        }
        if let Some(idx) = columna_when {
            let cuando = celdas.get(idx).map_or("", |s| s.trim());
            if !crate::ancla_check::cuando_conocido(cuando) {
                flags.push(format!(
                    "line {linea_n}: {id} has When {cuando:?}, expected empty, —, - or ticket (treated as always)"
                ));
            }
        }
        let kind = celdas.get(1).map_or("", |s| s.trim()).to_lowercase();
        if !KINDS.contains(&kind.as_str()) {
            flags.push(format!(
                "line {linea_n}: {id} has kind {kind:?}, expected one of {}",
                ["constraint", "decision", "nuance", "objective"].join(", ")
            ));
        }
        let estado_fila = celdas.last().map_or("", |s| s.trim()).to_string();
        let estado_bajo = estado_fila.to_lowercase();
        let valido = estado_bajo == "in force"
            || estado_bajo.starts_with("superseded by d-")
            || estado_bajo.starts_with("suspended by d-")
            || (estado_bajo.starts_with("executed (") && estado_bajo.ends_with(')'));
        if !valido {
            flags.push(format!(
                "line {linea_n}: {id} has status {estado_fila:?}, expected in force, superseded or suspended by D-<n>, or executed (<report>)"
            ));
        }
        if estado_bajo.starts_with("executed") || estado_bajo.starts_with("superseded") {
            let verbo = estado_bajo.split_whitespace().next().unwrap_or("executed");
            flags.push(format!(
                "line {linea_n}: {id} is {verbo}: move it to ## Archived"
            ));
        }
        if linea.len() > 1500 {
            flags.push(format!(
                "line {linea_n}: {id} row is {} chars (max 1500): one directive per row",
                linea.len()
            ));
        }
        if kind == "objective" && estado_bajo == "in force" {
            en_fuerza.push(id.to_string());
        }
    }
    // `## Resultados` rows: repeated ids, unknown states, `cumple`
    // or `retirado` without evidence. Only when the section exists.
    if let Some(filas) = resultados_de(texto) {
        let mut vistos: HashMap<String, usize> = HashMap::new();
        for fila in &filas {
            if let Some(primera) = vistos.get(&fila.id) {
                flags.push(format!(
                    "line {}: {} repeats (id repetido, first at line {})",
                    fila.linea, fila.id, primera
                ));
            } else {
                vistos.insert(fila.id.clone(), fila.linea);
            }
            let estado_fila = estado_resultado_normalizado(&fila.estado);
            if !ESTADOS_RESULTADO.contains(&estado_fila.as_str()) {
                flags.push(format!(
                    "line {}: {} has unknown estado {:?} (estado desconocido, expected cumple, no cumple or retirado)",
                    fila.linea, fila.id, fila.estado
                ));
            } else if estado_fila == "cumple" && evidencia_vacia(&fila.evidencia) {
                flags.push(format!(
                    "line {}: {} is cumple without evidencia (cumple sin evidencia)",
                    fila.linea, fila.id
                ));
            } else if estado_fila == "retirado" && evidencia_vacia(&fila.evidencia) {
                flags.push(format!(
                    "line {}: {} is retirado without evidencia (retirado sin evidencia)",
                    fila.linea, fila.id
                ));
            }
        }
    }
    // The project file states exactly one objective. An epic's EPIC.md may
    // state none (its objective lives in prose); several always flag.
    let objetivo_mal = if es_epica {
        en_fuerza.len() > 1
    } else {
        en_fuerza.len() != 1
    };
    if objetivo_mal {
        let nombres = if en_fuerza.is_empty() {
            "none".to_string()
        } else {
            en_fuerza.join(", ")
        };
        flags.push(format!(
            "{} objectives in force ({nombres}): {} is expected",
            en_fuerza.len(),
            if es_epica {
                "at most one"
            } else {
                "exactly one"
            }
        ));
    }
    // Prefix with the file name like `check_dir` does (`{f}: {x}`); the CLI
    // adds the outer `FLAG `.
    flags
        .into_iter()
        .map(|f| format!("{nombre}: {f}"))
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::{avisos_resultados, check_texto, es_fin_ancla, lineas_resultado_encargo};

    const EPICA: &str = "# E\n\n**Level:** epic\n**State:** active\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | epic | x | 2026-12-09 | — | in force |\n";

    #[test]
    fn nivel_de_epica_vale_y_linea_no() {
        assert_eq!(check_texto("epic-x/EPIC.md", EPICA), Vec::<String>::new());
        let linea = EPICA.replace("**Level:** epic", "**Level:** line");
        assert!(
            check_texto("focus/lines/ui.md", &linea)
                .iter()
                .any(|f| f.contains("line level is gone")),
            "el nivel de línea ya no existe"
        );
        // A prose EPIC.md (no Level/State, no directive rows) is not flagged.
        assert_eq!(
            check_texto("epic-x/EPIC.md", "# E\n\nprosa\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn epica_admite_cero_o_un_objetivo_y_marca_dos() {
        // No objective row: an epic's objective may live in prose.
        let sin = EPICA.replace(
            "| D-1 | objective | epic | x | 2026-12-09 | — | in force |",
            "| D-1 | decision | epic | x | 2026-12-09 | — | in force |",
        );
        assert_eq!(check_texto("epic-x/EPIC.md", &sin), Vec::<String>::new());
        // Two objectives in force is a flag, in an epic too.
        let dos = EPICA.replace(
            "| D-1 | objective | epic | x | 2026-12-09 | — | in force |\n",
            "| D-1 | objective | epic | x | 2026-12-09 | — | in force |\n| D-2 | objective | epic | y | 2026-12-09 | — | in force |\n",
        );
        assert!(
            check_texto("epic-x/EPIC.md", &dos)
                .iter()
                .any(|f| f.contains("2 objectives in force")),
            "dos objetivos en la épica sí se marcan"
        );
    }

    #[test]
    fn fin_ancla_unica_cierra_archivo_y_bitacora() {
        for fin in [
            "## Archived",
            "## Log",
            "## archived",
            "  ## Log  ",
            "##LOG",
        ] {
            assert!(es_fin_ancla(fin), "{fin:?} cierra el ancla");
        }
        for dentro in ["## Estado", "# Archived", "## Archivo", "texto"] {
            assert!(!es_fin_ancla(dentro), "{dentro:?} sigue en el ancla");
        }
    }

    const RESULTADOS_SINTETICOS: &str = "# Épica sintética\n\n## Resultados\n\n\
        | Id | Resultado | Estado | Evidencia |\n\
        |---|---|---|---|\n\
        | SINT-R1 | Primera condición sintética con informe \\| adjunto | cumple | informe sintético |\n\
        | SINT-R2 | Segunda condición sintética | no cumple | — |\n";

    #[test]
    fn lineas_resultado_encargo_traen_el_texto_literal_y_el_no_encontrado() {
        let filas = super::resultados_de(RESULTADOS_SINTETICOS).expect("sección");
        let lineas =
            lineas_resultado_encargo(&filas, &["SINT-R1".to_string(), "SINT-R9".to_string()]);
        assert_eq!(
            lineas,
            [
                "- SINT-R1: Primera condición sintética con informe | adjunto",
                "- SINT-R9: no encontrado en la `## Resultados` de la épica",
            ],
            "el `|` escapado vuelve literal y el id ausente se nombra sin cortar el encargo"
        );
    }

    #[test]
    fn avisos_resultados_cubre_los_tres_casos_y_el_ok() {
        let filas = super::resultados_de(RESULTADOS_SINTETICOS).expect("sección");
        let sin_nombrar = avisos_resultados(&filas, None);
        assert_eq!(sin_nombrar.len(), 1, "{sin_nombrar:?}");
        assert!(
            sin_nombrar[0].contains("no nombra ninguno"),
            "{sin_nombrar:?}"
        );
        assert_eq!(
            avisos_resultados(&filas, Some(&[])).len(),
            1,
            "explícitamente ninguno avisa igual"
        );
        let inexistente = avisos_resultados(&filas, Some(&["SINT-R9".to_string()]));
        assert!(
            inexistente.iter().any(|a| a.contains("SINT-R9 no existe")),
            "{inexistente:?}"
        );
        let que_cumple = avisos_resultados(&filas, Some(&["SINT-R1".to_string()]));
        assert!(
            que_cumple.iter().any(|a| a.contains("SINT-R1 ya cumple")),
            "{que_cumple:?}"
        );
        assert!(
            avisos_resultados(&filas, Some(&["SINT-R2".to_string()])).is_empty(),
            "un id que existe y no cumple no avisa"
        );
        assert!(
            avisos_resultados(&[], None).is_empty(),
            "sin filas no hay aviso"
        );
    }

    const RESULTADOS_CON_RETIRADO: &str = "# Épica sintética\n\n## Resultados\n\n\
        | Id | Resultado | Estado | Evidencia |\n\
        |---|---|---|---|\n\
        | SINT-R1 | Primera condición sintética vigente | no cumple | — |\n\
        | SINT-R2 | Segunda condición sintética descartada | retirado | motivo sintético del descarte |\n";

    #[test]
    fn marcar_resultado_retirado_exige_motivo_y_solo_toca_esa_linea() {
        let antes = RESULTADOS_CON_RETIRADO.replace("retirado", "no cumple");
        let nuevo = super::marcar_resultado(
            RESULTADOS_CON_RETIRADO,
            "SINT-R2",
            "no cumple",
            "vuelve a estar vigente por motivo sintético",
        )
        .expect("con motivo vuelve a vigente");
        assert!(
            nuevo.contains("| SINT-R2 | Segunda condición sintética descartada | no cumple | vuelve a estar vigente por motivo sintético |"),
            "{nuevo}"
        );
        assert_eq!(
            nuevo.lines().count(),
            RESULTADOS_CON_RETIRADO.lines().count(),
            "no se agregan ni quitan líneas"
        );
        let rechazado = super::marcar_resultado(antes.as_str(), "SINT-R2", "retirado", "—");
        assert!(rechazado.is_err(), "sin motivo se rechaza: {rechazado:?}");
        let retirado = super::marcar_resultado(
            antes.as_str(),
            "SINT-R2",
            "retirado",
            "descartada por el dueño sintético",
        )
        .expect("con motivo se retira");
        assert!(
            retirado.contains("| SINT-R2 | Segunda condición sintética descartada | retirado | descartada por el dueño sintético |"),
            "{retirado}"
        );
        let desconocido =
            super::marcar_resultado(antes.as_str(), "SINT-R2", "a medias", "motivo sintético");
        let err = desconocido.expect_err("estado desconocido");
        assert!(
            err.contains("cumple") && err.contains("no cumple") && err.contains("retirado"),
            "el mensaje nombra los tres estados: {err}"
        );
    }

    #[test]
    fn lineas_resultado_encargo_nombra_el_retirado_sin_traer_su_texto() {
        let filas = super::resultados_de(RESULTADOS_CON_RETIRADO).expect("sección");
        let lineas =
            lineas_resultado_encargo(&filas, &["SINT-R1".to_string(), "SINT-R2".to_string()]);
        assert_eq!(
            lineas[0], "- SINT-R1: Primera condición sintética vigente",
            "el vigente viaja literal: {lineas:?}"
        );
        assert!(lineas[1].contains("SINT-R2"), "{lineas:?}");
        assert!(lineas[1].contains("retirado"), "{lineas:?}");
        assert!(
            lineas[1].contains("motivo sintético del descarte"),
            "el motivo viaja: {lineas:?}"
        );
        assert!(
            lineas[1].contains("no lo implementes"),
            "dice que no lo implemente: {lineas:?}"
        );
        assert!(
            !lineas[1].contains("Segunda condición sintética descartada"),
            "el texto del retirado no viaja: {lineas:?}"
        );
    }

    #[test]
    fn avisos_resultados_avisa_el_retirado_y_call_con_todos_retirados() {
        let filas = super::resultados_de(RESULTADOS_CON_RETIRADO).expect("sección");
        let aviso = avisos_resultados(&filas, Some(&["SINT-R2".to_string()]));
        assert!(
            aviso
                .iter()
                .any(|a| a.contains("SINT-R2") && a.contains("retirado")),
            "avisa el id retirado: {aviso:?}"
        );
        let solo = "# Épica sintética\n\n## Resultados\n\n\
            | Id | Resultado | Estado | Evidencia |\n\
            |---|---|---|---|\n\
            | SINT-R7 | Condición sintética descartada | retirado | motivo sintético |\n";
        let filas_solo = super::resultados_de(solo).expect("sección");
        assert!(
            avisos_resultados(&filas_solo, None).is_empty(),
            "con todos retirados no avisa que no nombra ninguno"
        );
        assert!(
            avisos_resultados(&filas_solo, Some(&[])).is_empty(),
            "explícitamente ninguno tampoco avisa"
        );
        assert!(
            avisos_resultados(&filas_solo, Some(&["SINT-R7".to_string()]))
                .iter()
                .any(|a| a.contains("SINT-R7") && a.contains("retirado")),
            "nombrar el retirado sí avisa aunque sea el único resultado"
        );
        assert!(
            super::es_retirado(" RETIRADO  ") && super::fila_retirada(&filas[1]),
            "la regla del estado normaliza mayúsculas y espacios"
        );
        assert!(
            !avisos_resultados(&filas, None).is_empty(),
            "con un vigente sin nombrar sí avisa"
        );
    }

    #[test]
    fn check_texto_acepta_retirado_y_marca_sin_motivo() {
        let texto = "# Épica sintética\n\n## Resultados\n\n\
            | Id | Resultado | Estado | Evidencia |\n\
            |---|---|---|---|\n\
            | SINT-R1 | Condición sintética retirada válida | retirado | motivo sintético |\n\
            | SINT-R2 | Condición sintética retirada sin motivo | retirado | — |\n";
        let flags = check_texto("epic-x/EPIC.md", texto);
        assert!(
            flags.iter().any(|f| f.contains("SINT-R2")
                && (f.contains("retirado sin evidencia")
                    || f.contains("retirado without evidencia"))),
            "marca la fila retirada sin motivo: {flags:?}"
        );
        assert!(
            !flags
                .iter()
                .any(|f| f.contains("SINT-R1")
                    && (f.contains("unknown") || f.contains("desconocido"))),
            "el retirado con motivo es un estado válido: {flags:?}"
        );
        assert!(
            !flags
                .iter()
                .any(|f| f.contains("SINT-R1") && f.contains("sin evidencia")),
            "con motivo no se marca: {flags:?}"
        );
    }

    #[test]
    fn check_texto_marca_when_desconocido_y_acepta_ticket_vacio_y_guion() {
        let texto = "# Foco sintético\n\n**Level:** project\n**State:** active\n\n\
            | Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n\
            |---|---|---|---|---|---|---|---|\n\
            | D-1 | objective | project | objetivo sintético | 2026-01-01 | — |  | in force |\n\
            | D-2 | constraint | project | regla de ticket sintética | 2026-01-02 | — | ticket | in force |\n\
            | D-3 | constraint | project | regla con guion sintética | 2026-01-03 | — | — | in force |\n\
            | D-4 | constraint | project | regla con When raro sintética | 2026-01-04 | — | manana | in force |\n";
        let flags = check_texto("focus/PROJECT.md", texto);
        assert!(
            flags
                .iter()
                .any(|f| f.contains("D-4") && f.contains("When") && f.contains("manana")),
            "el When desconocido se marca: {flags:?}"
        );
        for id in ["D-1", "D-2", "D-3"] {
            assert!(
                !flags.iter().any(|f| f.contains(id) && f.contains("When")),
                "{id} con When vacío, ticket o — no se marca: {flags:?}"
            );
        }
        assert!(
            !flags
                .iter()
                .any(|f| f.contains("superseded") && f.contains("D-4")),
            "sin filas archivadas que marcar: {flags:?}"
        );
    }

    #[test]
    fn check_texto_marca_fila_rota_una_sola_vez_y_acepta_pipe_y_guiones_en_texto() {
        let texto = "# Foco sintetico\n\n**Level:** project\n**State:** active\n\n\
            | Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n\
            |---|---|---|---|---|---|---|---|\n\
            | D-201 | objective | project | objetivo con \\| pipe sintetico | 2026-01-01 | — |  | in force |\n\
            | D-202 | constraint | project | regla con --- guiones sinteticos | 2026-01-02 | — | ticket | in force |\n\
            | D-203 | raro | project | texto roto sintetico |\n\
            | D-204 | objective | project | objetivo roto sintetico |\n";
        let flags = check_texto("focus/PROJECT.md", texto);
        for id in ["D-203", "D-204"] {
            let propias: Vec<&String> = flags.iter().filter(|f| f.contains(id)).collect();
            assert_eq!(
                propias.len(),
                1,
                "una sola advertencia para {id}: {flags:?}"
            );
            assert!(
                propias[0].contains("has 4 cells, the table has 8"),
                "el aviso nombra los conteos: {flags:?}"
            );
        }
        for id in ["D-201", "D-202"] {
            assert!(
                !flags.iter().any(|f| f.contains(id)),
                "{id} calza y no se marca (pipe escapado o --- en el texto): {flags:?}"
            );
        }
        assert!(
            !flags.iter().any(|f| f.contains("objectives in force")),
            "la rota objetivo no cuenta: {flags:?}"
        );
    }

    #[test]
    fn check_texto_no_marca_un_resultado_como_fila_rota() {
        let texto = "# Epica sintetica\n\n**Level:** epic\n**State:** active\n\n\
            | Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n\
            |---|---|---|---|---|---|---|\n\
            | D-201 | objective | epic | objetivo sintetico | 2026-01-01 | — | in force |\n\n\
            ## Resultados\n\n\
            | D-206 | Condicion sin cabecera | cumple | informe | parte | otra |\n\
            | Id | Resultado | Estado | Evidencia |\n\
            |---|---|---|---|\n\
            | D-205 | Condicion sintetica cumplida | cumple | informe sintetico |\n";
        let flags = check_texto("epic-x/EPIC.md", texto);
        assert!(
            !flags
                .iter()
                .any(|f| f.contains("D-205") || f.contains("D-206")),
            "los resultados D-205 y D-206 no son reglas ni filas rotas: {flags:?}"
        );
        assert_eq!(flags, Vec::<String>::new(), "sin marcas: {flags:?}");
    }
}
