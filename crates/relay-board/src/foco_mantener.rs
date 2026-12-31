//! Keeping the focus anchor: archive moved directives, hand out numbers.
//!
//! Ports the pure half of `scripts/board/focus_mantener.py`: moving
//! `executed`/`superseded` rows under `## Archived` and the next free
//! `SIM-<n>`/`MIG-<n>` counters. IO stays in the CLI layer.
#![forbid(unsafe_code)]

use std::collections::HashSet;

/// Move executed/superseded directive rows to `## Archived`.
///
/// Returns `(nuevo_texto, movidas)`. Rows whose status starts with
/// `executed` or `superseded by` leave the anchor; the `## Archived`
/// section is created when missing.
pub fn archivar_texto(texto: &str, _hoy: &str) -> (String, usize) {
    let mut ancla: Vec<&str> = Vec::new();
    let mut movidas: Vec<&str> = Vec::new();
    let mut resto: Vec<&str> = Vec::new();
    let mut en_archivo = false;
    for linea in texto.lines() {
        if linea.trim().starts_with("##") {
            let titulo = linea.trim().trim_start_matches('#').trim().to_lowercase();
            en_archivo = titulo.starts_with("archived");
        }
        if en_archivo {
            resto.push(linea);
            continue;
        }
        let t = linea.trim();
        if t.starts_with('|') && !t.contains("---") {
            let celdas: Vec<&str> = t.split('|').collect();
            let ultima = celdas.iter().rev().find(|c| !c.trim().is_empty());
            let estado = ultima.map(|c| c.trim().to_lowercase()).unwrap_or_default();
            if estado.starts_with("executed") || estado.starts_with("superseded by") {
                movidas.push(linea);
                continue;
            }
        }
        ancla.push(linea);
    }
    if movidas.is_empty() {
        return (texto.to_string(), 0);
    }
    let mut salida = ancla.join("\n");
    if !salida.ends_with('\n') {
        salida.push('\n');
    }
    salida.push_str("\n## Archived\n\n");
    salida.push_str(&movidas.join("\n"));
    salida.push('\n');
    for linea in resto {
        if !salida.ends_with('\n') {
            salida.push('\n');
        }
        salida.push_str(linea);
        salida.push('\n');
    }
    (salida, movidas.len())
}

/// The pure numeric id of a row id (`D-51` -> `Some(51)`); an id without
/// a number (`D-PO1`, `D-3b`) has none.
fn numero_de_id(id: &str) -> Option<u32> {
    let resto = id.trim().strip_prefix("D-")?;
    if resto.is_empty() || !resto.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    resto.parse().ok()
}

/// The largest numeric row id in the whole text, archived rows included
/// (only row ids count, never numbers in prose or other cells); `0`
/// when no row carries a number.
#[must_use]
pub fn mayor_numero(texto: &str) -> u32 {
    let lineas: Vec<&str> = texto.lines().collect();
    crate::ancla_check::directivas(&lineas)
        .iter()
        .filter_map(|d| numero_de_id(&d.id))
        .max()
        .unwrap_or(0)
}

/// The `N` of the `**Reviewed:** AAAA-MM-DD (D-N)` header, or `0` when
/// the line is missing or names no number.
#[must_use]
pub fn numero_revisado(texto: &str) -> u32 {
    let Some(valor) = crate::focus::header(texto, "Reviewed") else {
        return 0;
    };
    if let Some(resto) = valor.split("(D-").nth(1) {
        let digitos: String = resto.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digitos.parse() {
            return n;
        }
    }
    let mut resto = valor.as_str();
    while let Some(i) = resto.find("D-") {
        let cola = &resto[i + 2..];
        let digitos: String = cola.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digitos.is_empty() {
            if let Ok(n) = digitos.parse() {
                return n;
            }
        }
        resto = cola;
    }
    0
}

/// In-force rows whose numeric id is newer than the `**Reviewed:**`
/// mark (`N` is `0` without the line). Archived rows never sum, and
/// ids without a number never sum either.
#[must_use]
pub fn reglas_sin_revisar(texto: &str) -> usize {
    let revisado = numero_revisado(texto);
    let ancla = crate::ancla::lineas_ancla(texto);
    crate::ancla_check::directivas(&ancla)
        .iter()
        .filter(|d| d.estado.trim() == "in force")
        .filter_map(|d| numero_de_id(&d.id))
        .filter(|n| *n > revisado)
        .count()
}

/// `texto` with the `**Reviewed:** {hoy} (D-{mayor})` header written:
/// the existing line is replaced (duplicates drop, so one line stays),
/// or the mark is inserted after `**State:**` (else `**Level:**`, else
/// the first heading, else at the top). Line endings and the rest of
/// the file stay byte for byte.
#[must_use]
pub fn marcar_revisado(texto: &str, hoy: &str) -> String {
    let marca = format!("**Reviewed:** {hoy} (D-{})", mayor_numero(texto));
    let cr_defecto = if texto.contains("\r\n") { "\r" } else { "" };
    let mut salida: Vec<String> = Vec::new();
    let mut puesta = false;
    for linea in texto.split('\n') {
        let sin_cr = linea.strip_suffix('\r').unwrap_or(linea);
        if sin_cr.trim_start().starts_with("**Reviewed:**") {
            if !puesta {
                let cr = if linea.ends_with('\r') {
                    "\r"
                } else {
                    cr_defecto
                };
                salida.push(format!("{marca}{cr}"));
                puesta = true;
            }
            continue;
        }
        salida.push(linea.to_string());
    }
    if !puesta {
        let limite = salida
            .iter()
            .position(|l| l.trim_start().starts_with("## "))
            .unwrap_or(salida.len());
        let tras = |prefijo: &str| {
            salida[..limite]
                .iter()
                .position(|l| l.trim_start().starts_with(prefijo))
                .map(|i| i + 1)
        };
        let idx = tras("**State:**")
            .or_else(|| tras("**Level:**"))
            .or_else(|| {
                salida[..limite]
                    .iter()
                    .position(|l| l.trim_start().starts_with('#'))
                    .map(|i| i + 1)
            })
            .unwrap_or(0);
        salida.insert(idx, format!("{marca}{cr_defecto}"));
    }
    salida.join("\n")
}

/// Header of a directives table created by [`agregar_texto`]: the columns
/// of `templates/FOCUS.md`.
const ENCABEZADO_NUEVO: [&str; 8] = [
    "Id",
    "Kind",
    "Scope",
    "Human's words",
    "Date",
    "Supersedes",
    "When",
    "Status",
];
const SEPARADOR_NUEVO: &str = "|---|---|---|---|---|---|---|---|";

/// A rule to add with [`agregar_texto`]: the id number and the date come
/// from the caller, so files and clock stay in the CLI layer.
#[derive(Debug, Clone)]
pub struct NuevaRegla<'a> {
    /// Number of the new id (the `D-<n>` is made from it).
    pub numero: u32,
    /// `constraint`, `nuance` or `decision`.
    pub clase: &'a str,
    /// The human's words, untouched (newlines become spaces and `|` is
    /// escaped here).
    pub palabras: &'a str,
    /// Date cell (`YYYY-MM-DD`).
    pub fecha: &'a str,
    /// Scope cell, or `None` for the file's own level.
    pub alcance: Option<&'a str>,
    /// Ids this rule replaces (each leaves the anchor in the same edit).
    pub reemplaza: &'a [&'a str],
    /// Whether the `When` cell reads `ticket`.
    pub cuando_ticket: bool,
    /// The file's level (`project` or `epic`): the default scope.
    pub nivel: &'a str,
}

/// The result of [`agregar_texto`]: the new file text, the new id and the
/// ids archived under `## Archived` by the replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agregada {
    /// Full new text.
    pub texto: String,
    /// New directive id (`D-<n>`).
    pub id: String,
    /// Ids moved to `## Archived`, in `--reemplaza` order.
    pub archivados: Vec<String>,
}

fn sin_cr(linea: &str) -> &str {
    linea.strip_suffix('\r').unwrap_or(linea)
}

fn es_fila(linea: &str) -> bool {
    sin_cr(linea).trim_start().starts_with('|')
}

fn celdas_de(linea: &str) -> Vec<String> {
    crate::ancla_check::celdas(sin_cr(linea))
}

fn columna(encabezado: &[String], nombre: &str) -> Option<usize> {
    encabezado.iter().position(|c| c.trim() == nombre)
}

fn es_archived(linea: &str) -> bool {
    crate::ancla_check::titulo_seccion(sin_cr(linea)).is_some_and(|t| t.starts_with("archived"))
}

/// First directives table above the anchor end: a header row whose cells
/// name `Id`, `Kind`, `Human's words`, `Date` and `Status` exactly.
fn buscar_tabla(lineas: &[String], limite: usize) -> Option<(usize, Vec<String>)> {
    const NECESARIAS: [&str; 5] = ["Id", "Kind", "Human's words", "Date", "Status"];
    lineas[..limite].iter().enumerate().find_map(|(i, linea)| {
        if !es_fila(linea) {
            return None;
        }
        let cs = celdas_de(linea);
        NECESARIAS
            .iter()
            .all(|n| cs.iter().any(|c| c.trim() == *n))
            .then_some((i, cs))
    })
}

/// Contiguous table rows after a header: `(data rows, last row index)`.
fn filas_tabla(lineas: &[String], encabezado_idx: usize, limite: usize) -> (Vec<usize>, usize) {
    let mut datos = Vec::new();
    let mut ultima = encabezado_idx;
    let mut i = encabezado_idx + 1;
    while i < limite && es_fila(&lineas[i]) {
        ultima = i;
        if !crate::ancla_check::es_separador(&celdas_de(&lineas[i])) {
            datos.push(i);
        }
        i += 1;
    }
    (datos, ultima)
}

/// Byte positions of the unescaped `|` of a row line.
fn tubos_sin_escapar(linea: &str) -> Vec<usize> {
    let mut tubos = Vec::new();
    let mut chars = linea.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            if chars.peek().is_some_and(|(_, n)| *n == '|') {
                chars.next();
            }
        } else if c == '|' {
            tubos.push(i);
        }
    }
    tubos
}

/// `linea` with only its `Status` cell changed to `status`, keeping the
/// cell padding and the line ending (the words stay byte for byte).
fn fila_con_status(linea: &str, encabezado: &[String], status: &str) -> String {
    let Some(col) = columna(encabezado, "Status") else {
        return linea.to_string();
    };
    let tubos = tubos_sin_escapar(linea);
    if tubos.len() >= col + 2 {
        let (ini, fin) = (tubos[col] + 1, tubos[col + 1]);
        if ini <= fin && fin <= linea.len() {
            let celda = &linea[ini..fin];
            let nueva = if celda.trim().is_empty() {
                format!(" {status} ")
            } else {
                let antes = celda.len() - celda.trim_start().len();
                let despues = celda.len() - celda.trim_end().len();
                format!(
                    "{}{}{}",
                    &celda[..antes],
                    status,
                    &celda[celda.len() - despues..]
                )
            };
            return format!("{}{}{}", &linea[..ini], nueva, &linea[fin..]);
        }
    }
    let mut cs = celdas_de(linea);
    if col < cs.len() {
        cs[col] = status.to_string();
    }
    let mut fila = format!(
        "| {} |",
        cs.iter()
            .map(|c| crate::focus::escapar_celda(c))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    if linea.ends_with('\r') {
        fila.push('\r');
    }
    fila
}

/// Add one rule to a focus file text, as `marcar_resultado` does for a
/// `## Resultados` row: a pure transform over the text that receives the
/// new id number and the date. The new row goes after the last row of the
/// first directives table (created with the `templates/FOCUS.md` header,
/// before `## Archived` or at the end, when there is none); every replaced
/// row leaves the anchor in the same edit, marked `superseded by D-<n>`
/// and moved right under `## Archived` (created when missing). The rest
/// of the file, line endings included, stays byte for byte. Rejections
/// (empty or duplicated words, a row over the 1,500 chars `focus check`
/// flags, `--cuando` without a `When` column, replacing an objective, a
/// non-current, malformed or other-scope row) come back as `Err` and
/// nothing is written.
pub fn agregar_texto(texto: &str, nueva: &NuevaRegla<'_>) -> Result<Agregada, String> {
    let id = format!("D-{}", nueva.numero);
    let palabras = nueva
        .palabras
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ");
    if palabras.trim().is_empty() {
        return Err(
            "las palabras están vacías: --palabras requiere el texto de la regla".to_string(),
        );
    }
    let mut pedidos: Vec<String> = Vec::new();
    for bruto in nueva.reemplaza {
        let pedido = bruto.trim();
        if !pedido.is_empty() && !pedidos.iter().any(|p| p.eq_ignore_ascii_case(pedido)) {
            pedidos.push(pedido.to_string());
        }
    }
    let cr = if texto.contains("\r\n") { "\r" } else { "" };
    let mut lineas: Vec<String> = texto.split('\n').map(str::to_string).collect();
    let con_final = texto.ends_with('\n');
    if con_final {
        lineas.pop();
    }
    if texto.is_empty() {
        lineas.clear();
    }
    let limite = lineas
        .iter()
        .position(|l| crate::focus::es_fin_ancla(sin_cr(l)))
        .unwrap_or(lineas.len());
    let tabla = buscar_tabla(&lineas, limite);
    if nueva.cuando_ticket {
        if let Some((_, enc)) = &tabla {
            if columna(enc, "When").is_none() {
                return Err("la tabla no tiene columna When: --cuando ticket no cabe; \
                     elige una tabla con columna When"
                    .to_string());
            }
        }
    }
    let mut movidas: Vec<(usize, String, String)> = Vec::new();
    let mut archivados: Vec<String> = Vec::new();
    if !pedidos.is_empty() {
        let Some((enc_idx, encabezado)) = &tabla else {
            return Err(format!(
                "{}: no está en este archivo: el archivo no tiene tabla de directivas",
                pedidos[0]
            ));
        };
        let (datos, _) = filas_tabla(&lineas, *enc_idx, limite);
        let id_col = columna(encabezado, "Id").unwrap_or(0);
        let kind_col = columna(encabezado, "Kind");
        let status_col = columna(encabezado, "Status");
        let scope_col = columna(encabezado, "Scope");
        for pedido in &pedidos {
            let mut halladas: Vec<usize> = datos
                .iter()
                .copied()
                .filter(|&idx| {
                    celdas_de(&lineas[idx])
                        .get(id_col)
                        .is_some_and(|c| c.trim() == pedido)
                })
                .collect();
            if halladas.is_empty() {
                halladas = datos
                    .iter()
                    .copied()
                    .filter(|&idx| {
                        celdas_de(&lineas[idx])
                            .get(id_col)
                            .is_some_and(|c| c.trim().eq_ignore_ascii_case(pedido))
                    })
                    .collect();
            }
            match halladas.len() {
                0 => return Err(format!("{pedido}: no está en este archivo")),
                1 => {}
                _ => {
                    return Err(format!(
                        "{pedido}: la fila está repetida en este archivo; \
                         una fila repetida no se reemplaza"
                    ));
                }
            }
            let idx = halladas[0];
            let cs = celdas_de(&lineas[idx]);
            let canon = cs
                .get(id_col)
                .map_or_else(|| pedido.clone(), |c| c.trim().to_string());
            if cs.len() != encabezado.len() {
                return Err(format!(
                    "{canon}: la fila está mal escrita (tiene {} celdas y la tabla tiene {}); \
                     no se reemplaza",
                    cs.len(),
                    encabezado.len()
                ));
            }
            let estado = status_col.and_then(|c| cs.get(c)).map_or("", |s| s.trim());
            if !estado.eq_ignore_ascii_case("in force") {
                return Err(format!(
                    "{canon}: no está vigente (status {estado:?}); \
                     solo se reemplaza una regla vigente"
                ));
            }
            let clase = kind_col.and_then(|c| cs.get(c)).map_or("", |s| s.trim());
            if clase.eq_ignore_ascii_case("objective") {
                return Err(format!(
                    "{canon}: es un objetivo y no se reemplaza con agregar; \
                     el objetivo solo lo cambia el dueño"
                ));
            }
            if nueva.alcance.is_none() {
                if let Some(sc) = scope_col {
                    let ambito = cs.get(sc).map_or("", |s| s.trim());
                    if !ambito.is_empty()
                        && ambito != "—"
                        && ambito != "-"
                        && !ambito.eq_ignore_ascii_case(nueva.nivel)
                    {
                        return Err(format!(
                            "{canon}: es de otro alcance ({ambito}) y no pusiste --alcance; \
                             nombra el alcance de la regla nueva"
                        ));
                    }
                }
            }
            let fila = fila_con_status(&lineas[idx], encabezado, &format!("superseded by {id}"));
            archivados.push(canon.clone());
            movidas.push((idx, canon, fila));
        }
    }
    let reemplazadas: HashSet<String> = archivados.iter().map(|s| s.to_lowercase()).collect();
    {
        let mut encabezado: Option<Vec<String>> = None;
        for linea in &lineas[..limite] {
            if crate::ancla_check::titulo_seccion(sin_cr(linea)).is_some() {
                encabezado = None;
                continue;
            }
            if !es_fila(linea) {
                continue;
            }
            let cs = celdas_de(linea);
            if cs.iter().any(|c| c.trim() == "Id") && cs.iter().any(|c| c.trim() == "Human's words")
            {
                encabezado = Some(cs);
                continue;
            }
            if crate::ancla_check::es_separador(&cs) {
                continue;
            }
            let Some(enc) = &encabezado else { continue };
            let (Some(ic), Some(pal)) = (columna(enc, "Id"), columna(enc, "Human's words")) else {
                continue;
            };
            let Some(fila_id) = cs.get(ic) else { continue };
            if !crate::ancla_check::es_id(fila_id.trim()) {
                continue;
            }
            let estado = columna(enc, "Status")
                .and_then(|c| cs.get(c))
                .or_else(|| cs.last())
                .map_or("", |s| s.trim());
            if !estado.eq_ignore_ascii_case("in force") {
                continue;
            }
            if reemplazadas.contains(&fila_id.trim().to_lowercase()) {
                continue;
            }
            if cs.get(pal).map_or("", |s| s.trim()) == palabras.trim() {
                return Err(format!(
                    "las palabras ya están en vigor en {} de este archivo; \
                     no se duplica una regla vigente",
                    fila_id.trim()
                ));
            }
        }
    }
    let encabezado = tabla.as_ref().map_or_else(
        || ENCABEZADO_NUEVO.iter().map(|s| s.to_string()).collect(),
        |(_, e)| e.clone(),
    );
    let alcance = nueva
        .alcance
        .map(|a| crate::focus::escapar_celda(&a.replace("\r\n", " ").replace(['\r', '\n'], " ")))
        .unwrap_or_else(|| nueva.nivel.to_string());
    let supersede = if archivados.is_empty() {
        "—".to_string()
    } else {
        archivados.join(", ")
    };
    let cuando = if nueva.cuando_ticket { "ticket" } else { "—" };
    let palabras_esc = crate::focus::escapar_celda(&palabras);
    let celdas_nueva: Vec<String> = encabezado
        .iter()
        .map(|col| match col.trim() {
            "Id" => id.clone(),
            "Kind" => nueva.clase.to_string(),
            "Human's words" => palabras_esc.clone(),
            "Date" => nueva.fecha.to_string(),
            "Status" => "in force".to_string(),
            "Scope" => alcance.clone(),
            "Supersedes" => supersede.clone(),
            "When" => cuando.to_string(),
            _ => "—".to_string(),
        })
        .collect();
    let fila_nueva = format!("| {} |", celdas_nueva.join(" | "));
    if fila_nueva.len() > 1500 {
        return Err(format!(
            "la fila de {id} tiene {} caracteres (máx 1500): pártela en dos reglas; \
             nunca resumas las palabras",
            fila_nueva.len()
        ));
    }
    let es_arch_pos = lineas.iter().position(|l| es_archived(l));
    let insertar_en = match &tabla {
        Some((enc_idx, _)) => filas_tabla(&lineas, *enc_idx, limite).1 + 1,
        None => es_arch_pos.unwrap_or(lineas.len()),
    };
    let quitadas: HashSet<usize> = movidas.iter().map(|(i, _, _)| *i).collect();
    let mut cuerpo: Vec<String> = Vec::new();
    let mut pos_fila: Option<usize> = None;
    let mut pos_arch: Option<usize> = None;
    for (i, linea) in lineas.iter().enumerate() {
        if Some(i) == es_arch_pos {
            pos_arch = Some(cuerpo.len());
        }
        if i == insertar_en {
            pos_fila = Some(cuerpo.len());
        }
        if quitadas.contains(&i) {
            continue;
        }
        cuerpo.push(linea.clone());
    }
    let pos_fila = pos_fila.unwrap_or(cuerpo.len());
    let nuevas_lineas: Vec<String> = if tabla.is_some() {
        vec![format!("{fila_nueva}{cr}")]
    } else {
        let mut v = Vec::new();
        if pos_fila > 0 && !sin_cr(&cuerpo[pos_fila - 1]).trim().is_empty() {
            v.push(cr.to_string());
        }
        v.push(format!("| {} |{cr}", ENCABEZADO_NUEVO.join(" | ")));
        v.push(format!("{SEPARADOR_NUEVO}{cr}"));
        v.push(format!("{fila_nueva}{cr}"));
        v
    };
    let total_insertadas = nuevas_lineas.len();
    cuerpo.splice(pos_fila..pos_fila, nuevas_lineas);
    if let Some(pa) = pos_arch {
        if pa >= pos_fila {
            pos_arch = Some(pa + total_insertadas);
        }
    }
    if !movidas.is_empty() {
        let filas_movidas: Vec<String> = movidas.into_iter().map(|(_, _, f)| f).collect();
        match pos_arch {
            Some(pa) => {
                cuerpo.splice(pa + 1..pa + 1, filas_movidas);
            }
            None => {
                if cuerpo.last().is_some_and(|l| !sin_cr(l).trim().is_empty()) {
                    cuerpo.push(cr.to_string());
                }
                cuerpo.push(format!("## Archived{cr}"));
                cuerpo.extend(filas_movidas);
            }
        }
    }
    let mut texto_nuevo = cuerpo.join("\n");
    if con_final && !texto_nuevo.is_empty() {
        texto_nuevo.push('\n');
    }
    Ok(Agregada {
        texto: texto_nuevo,
        id,
        archivados,
    })
}

/// Next free `PREFIJO-<n>` over existing ids (`SIM-`, `MIG-` claims).
pub fn siguiente_numero(existentes: &[u32]) -> u32 {
    existentes.iter().max().map_or(1, |m| m + 1)
}

/// Numbers already taken for a prefix inside focus texts.
pub fn numeros_de(textos: &[&str], prefijo: &str) -> Vec<u32> {
    let mut nums = Vec::new();
    for texto in textos {
        let mut resto = *texto;
        while let Some(i) = resto.find(prefijo) {
            let despues = &resto[i + prefijo.len()..];
            // `D` claims `D-10` too: the id has a dash after the prefix.
            let despues = despues.strip_prefix('-').unwrap_or(despues);
            let fin = despues
                .char_indices()
                .take_while(|(_, c)| c.is_ascii_digit())
                .map(|(j, c)| j + c.len_utf8())
                .last()
                .unwrap_or(0);
            if fin > 0 {
                if let Ok(n) = despues[..fin].parse::<u32>() {
                    nums.push(n);
                }
                resto = &despues[fin..];
            } else {
                resto = despues;
            }
        }
    }
    nums.sort_unstable();
    nums.dedup();
    nums
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::{
        agregar_texto, marcar_revisado, mayor_numero, numero_revisado, numeros_de,
        reglas_sin_revisar, NuevaRegla,
    };

    fn regla<'a>(numero: u32, palabras: &'a str) -> NuevaRegla<'a> {
        NuevaRegla {
            numero,
            clase: "nuance",
            palabras,
            fecha: "2026-01-05",
            alcance: None,
            reemplaza: &[],
            cuando_ticket: false,
            nivel: "epic",
        }
    }

    const TABLA_SIN_WHEN: &str = "| Id | Kind | Scope | Human's words | Date | Status | Supersedes |\n|---|---|---|---|---|---|---|\n| D-3 | nuance | epic | primera regla sintética | 2026-01-01 | in force | — |\n| D-8 | constraint | epic | segunda regla sintética | 2026-01-02 | in force | — |\n";

    #[test]
    fn numeros_de_ve_el_guion_del_id() {
        assert_eq!(
            numeros_de(&["| D-9 | in force |", "| D-12 | executed |"], "D"),
            vec![9, 12]
        );
    }

    #[test]
    fn agrega_despues_de_la_ultima_fila_con_valores_por_columna() {
        let texto = format!("{TABLA_SIN_WHEN}\nTexto tras la tabla que no se toca.\n");
        let mut nueva = regla(9, "tercera regla sintética");
        nueva.clase = "decision";
        let agregada = agregar_texto(&texto, &nueva).unwrap();
        let fila =
            "| D-9 | decision | epic | tercera regla sintética | 2026-01-05 | in force | — |\n";
        assert_eq!(agregada.id, "D-9");
        assert_eq!(agregada.archivados, Vec::<String>::new());
        assert_eq!(
            agregada.texto,
            format!("{TABLA_SIN_WHEN}{fila}\nTexto tras la tabla que no se toca.\n"),
            "la fila va tras la última de la tabla y el resto no se toca"
        );
    }

    #[test]
    fn crea_tabla_con_el_encabezado_de_la_plantilla_antes_de_archived() {
        let texto = "# E\n\n## Archived\n\n| D-3 | nuance | epic | archivada sintética | 2025-12-01 | — | — | superseded by D-4 |\n";
        let agregada = agregar_texto(texto, &regla(5, "regla nueva sintética")).unwrap();
        let bloque = "| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-5 | nuance | epic | regla nueva sintética | 2026-01-05 | — | — | in force |\n## Archived";
        assert!(
            agregada.texto.contains(bloque),
            "la tabla creada va antes de ## Archived:\n{}",
            agregada.texto
        );
        assert_eq!(agregada.texto.matches("## Archived").count(), 1);

        let sin_archivo = "# E\n\nSin tabla todavía.\n";
        let al_final = agregar_texto(sin_archivo, &regla(6, "otra regla sintética")).unwrap();
        assert!(
            al_final.texto.ends_with(
                "| D-6 | nuance | epic | otra regla sintética | 2026-01-05 | — | — | in force |\n"
            ),
            "sin ## Archived la tabla va al final:\n{}",
            al_final.texto
        );
        assert!(
            al_final.texto.contains("Sin tabla todavía.\n\n| Id |"),
            "con una línea en blanco antes de la tabla:\n{}",
            al_final.texto
        );
    }

    #[test]
    fn reemplaza_mueve_solo_la_vieja_justo_bajo_archived() {
        let texto = "| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-3 | constraint | epic | regla que sale sintética | 2026-01-01 | — | — | in force |\n| D-4 | nuance | epic | regla que se queda sintética | 2026-01-02 | — | — | in force |\n| D-6 | nuance | epic | ya reemplazada sintética | 2026-01-03 | — | — | superseded by D-4 |\n\n## Archived\n\n| D-1 | nuance | epic | archivada sintética | 2025-12-01 | — | — | superseded by D-2 |\n";
        let mut nueva = regla(9, "regla nueva sintética");
        nueva.reemplaza = &["D-3"];
        let agregada = agregar_texto(texto, &nueva).unwrap();
        assert_eq!(agregada.archivados, vec!["D-3".to_string()]);
        let movida = "| D-3 | constraint | epic | regla que sale sintética | 2026-01-01 | — | — | superseded by D-9 |\n";
        assert!(
            agregada.texto.contains(&format!("## Archived\n{movida}")),
            "la vieja queda justo bajo ## Archived, con sus palabras intactas:\n{}",
            agregada.texto
        );
        assert_eq!(agregada.texto.matches("## Archived").count(), 1);
        let pos_arch = agregada.texto.find("## Archived").unwrap();
        assert!(
            agregada.texto[..pos_arch].contains("ya reemplazada sintética"),
            "la ya superseded que estaba arriba no se mueve:\n{}",
            agregada.texto
        );
        assert!(
            agregada.texto.contains(
                "| D-9 | nuance | epic | regla nueva sintética | 2026-01-05 | D-3 | — | in force |"
            ),
            "la fila nueva nombra lo que reemplaza:\n{}",
            agregada.texto
        );

        let sin_archivo = "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-3 | constraint | epic | regla que sale sintética | 2026-01-01 | — | in force |\n";
        let mut otra = regla(9, "regla nueva sintética");
        otra.reemplaza = &["D-3"];
        let creada = agregar_texto(sin_archivo, &otra).unwrap();
        assert!(
            creada.texto.contains("## Archived\n| D-3 | constraint | epic | regla que sale sintética | 2026-01-01 | — | superseded by D-9 |"),
            "si falta ## Archived se crea al final con la vieja:\n{}",
            creada.texto
        );
    }

    #[test]
    fn agrega_conserva_crlf_y_escapa_las_palabras_sin_tocarlas() {
        let texto = "# E\r\n\r\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\r\n|---|---|---|---|---|---|---|\r\n| D-3 | nuance | epic | base sintética | 2026-01-01 | — | in force |\r\n";
        let palabras = "uno | dos\ntres \"comillas sintéticas\"";
        let agregada = agregar_texto(texto, &regla(4, palabras)).unwrap();
        let fila = "| D-4 | nuance | epic | uno \\| dos tres \"comillas sintéticas\" | 2026-01-05 | — | in force |";
        assert_eq!(
            agregada.texto,
            format!("{texto}{fila}\r\n"),
            "el resto conserva sus finales \\r\\n byte por byte"
        );
        let linea = agregada.texto.lines().find(|l| l.contains("D-4")).unwrap();
        assert_eq!(
            crate::ancla_check::celdas(linea)[3],
            "uno | dos tres \"comillas sintéticas\"",
            "al leer la fila, las palabras salen completas"
        );
    }

    #[test]
    fn agregar_texto_rechaza_por_cada_motivo_sin_devolver_texto() {
        let base = "\
| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n\
|---|---|---|---|---|---|---|---|\n\
| D-3 | objective | epic | objetivo sintético | 2026-01-01 | — | — | in force |\n\
| D-4 | nuance | T-99 | regla de otro alcance sintética | 2026-01-01 | — | — | in force |\n\
| D-6 | nuance | epic | ya reemplazada sintética | 2026-01-01 | — | — | superseded by D-4 |\n\
| D-7 | nuance | epic | fila corta sintética |\n\
| D-8 | nuance | epic | regla vigente sintética | 2026-01-01 | — | — | in force |\n\
";
        let cortas = "x".repeat(1600);
        let casos: Vec<(NuevaRegla<'_>, &str)> = vec![
            (regla(9, "  \n "), "vacías"),
            (regla(9, "regla vigente sintética"), "ya están en vigor"),
            (regla(9, &cortas), "pártela en dos"),
        ];
        for (nueva, motivo) in casos {
            let error = agregar_texto(base, &nueva).unwrap_err();
            assert!(error.contains(motivo), "esperaba {motivo:?}: {error}");
        }
        let mut con_cuando = regla(9, "otra regla sintética");
        con_cuando.cuando_ticket = true;
        let error = agregar_texto(TABLA_SIN_WHEN, &con_cuando).unwrap_err();
        assert!(error.contains("columna When"), "{error}");
        for (reemplaza, motivo) in [
            ("D-3", "objetivo"),
            ("D-4", "otro alcance"),
            ("D-6", "no está vigente"),
            ("D-7", "mal escrita"),
            ("D-99", "no está en este archivo"),
        ] {
            let mut nueva = regla(9, "regla de reemplazo sintética");
            let pedidos = [reemplaza];
            nueva.reemplaza = &pedidos;
            let error = agregar_texto(base, &nueva).unwrap_err();
            assert!(
                error.contains(motivo),
                "esperaba {motivo:?} para {reemplaza}: {error}"
            );
        }
        let mut con_alcance = regla(9, "regla de reemplazo sintética");
        con_alcance.reemplaza = &["D-4"];
        con_alcance.alcance = Some("T-99");
        assert!(
            agregar_texto(base, &con_alcance).is_ok(),
            "con --alcance sí se reemplaza la de otro alcance"
        );
        // Las mismas palabras de la fila reemplazada no son duplicado.
        let mut misma = regla(9, "regla vigente sintética");
        misma.reemplaza = &["D-8"];
        assert!(agregar_texto(base, &misma).is_ok());
    }

    const CON_MARCAS: &str = "# Foco sintético\n\n**Level:** project\n**State:** active\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-3 | nuance | project | regla tres sintética | 2026-01-01 | — | in force |\n| D-10 | nuance | project | regla diez sintética | 2026-01-02 | — | in force |\n| D-PO1 | nuance | project | regla sin número sintética | 2026-01-03 | — | in force |\n\n## Archived\n\n| D-20 | nuance | project | archivada sintética | 2025-01-01 | — | superseded by D-10 |\n";

    #[test]
    fn marcar_revisado_inserta_tras_state_y_dos_veces_deja_una_sola_linea() {
        let marcado = marcar_revisado(CON_MARCAS, "2026-02-03");
        assert!(
            marcado.contains("**State:** active\n**Reviewed:** 2026-02-03 (D-20)\n"),
            "la marca va en la cabecera con el mayor id numérico del archivo:\n{marcado}"
        );
        assert_eq!(mayor_numero(CON_MARCAS), 20);
        let remarcado = marcar_revisado(&marcado, "2026-02-04");
        assert_eq!(remarcado.matches("**Reviewed:**").count(), 1);
        assert!(remarcado.contains("**Reviewed:** 2026-02-04 (D-20)"));
        assert!(!remarcado.contains("2026-02-03"));
        assert_eq!(numero_revisado(&remarcado), 20);
    }

    #[test]
    fn marcar_revisado_conserva_crlf_y_el_resto_byte_a_byte() {
        let texto = "# Foco sintético\r\n\r\n**Level:** project\r\n**State:** active\r\n**Reviewed:** 2026-01-01 (D-3)\r\n\r\n| D-3 | nuance | project | regla tres sintética | 2026-01-01 | — | in force |\r\n| D-4 | nuance | project | regla cuatro sintética | 2026-01-02 | — | in force |\r\n";
        let esperado = "# Foco sintético\r\n\r\n**Level:** project\r\n**State:** active\r\n**Reviewed:** 2026-02-03 (D-4)\r\n\r\n| D-3 | nuance | project | regla tres sintética | 2026-01-01 | — | in force |\r\n| D-4 | nuance | project | regla cuatro sintética | 2026-01-02 | — | in force |\r\n";
        assert_eq!(marcar_revisado(texto, "2026-02-03"), esperado);
        let sin_marca = texto.replace("**Reviewed:** 2026-01-01 (D-3)\r\n", "");
        let esperado_insertado = sin_marca.replace(
            "**State:** active\r\n",
            "**State:** active\r\n**Reviewed:** 2026-02-03 (D-4)\r\n",
        );
        assert_eq!(
            marcar_revisado(&sin_marca, "2026-02-03"),
            esperado_insertado,
            "al insertar, la línea nueva lleva el CRLF del archivo"
        );
    }

    #[test]
    fn reglas_sin_revisar_no_cuenta_archivadas_ni_ids_sin_numero() {
        let texto = "# Foco sintético\n\n**Level:** project\n**State:** active\n**Reviewed:** 2026-01-01 (D-5)\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | objetivo sintético | 2026-01-01 | — | in force |\n| D-5 | nuance | project | ya revisada sintética | 2026-01-01 | — | in force |\n| D-6 | nuance | project | nueva seis sintética | 2026-01-02 | — | in force |\n| D-7 | nuance | project | nueva siete sintética | 2026-01-02 | — | in force |\n| D-8 | nuance | project | sustituida sintética | 2026-01-02 | — | superseded by D-6 |\n| D-PO9 | nuance | project | sin número sintética | 2026-01-02 | — | in force |\n| D-10b | nuance | project | número con letra sintética | 2026-01-02 | — | in force |\n\n## Archived\n\n| D-50 | nuance | project | archivada sintética | 2025-01-01 | — | in force |\n";
        assert_eq!(numero_revisado(texto), 5);
        assert_eq!(
            reglas_sin_revisar(texto),
            2,
            "solo D-6 y D-7 son vigentes, numéricas y posteriores a la marca"
        );
        let sin_marca = texto.replace("**Reviewed:** 2026-01-01 (D-5)\n", "");
        assert_eq!(numero_revisado(&sin_marca), 0, "sin línea, N es 0");
        assert_eq!(
            numero_revisado("**Reviewed:** sin número\n"),
            0,
            "una marca sin número tampoco fija ningún N"
        );
        assert_eq!(
            reglas_sin_revisar(&sin_marca),
            4,
            "D-1, D-5, D-6 y D-7 suman sin marca; la archivada no"
        );
    }
}
