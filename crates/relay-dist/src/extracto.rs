//! Extracto para devs, generado desde la skill (SKILL-DEV-EXTRACTO).
//!
//! The dev prompt used to send every dev to the whole skill and its prompt
//! reference, and 151 of 260 dev sessions read both. The skill is written
//! for PO and PM; a dev uses a fraction of it. This module selects the
//! dev-only pieces from the skill files at generation time: one source (the
//! skill), no hand copy in the prompt code. The selector table is checked by
//! a test against the real skill, so a renamed heading breaks the build
//! instead of silently emptying the extract.

use std::collections::BTreeMap;
use std::path::Path;

/// The generated file, inside `.agent-relay/`.
pub const ARCHIVO: &str = "EXTRACTO-DEV.md";

/// Names the lock forbids in a dev prompt: the full skill is never named,
/// only the extract.
pub const VETADOS: [&str; 2] = ["SKILL.md", "references/"];

const SKILL: &str = "SKILL.md";

/// One source piece: a numbered rule of the skill, or a heading section.
enum Fuente {
    /// Numbered rule of `## The thirteen rules` in [`SKILL`].
    Regla(u32),
    /// Heading (matched by prefix) of a file relative to the skill root.
    Seccion(&'static str, &'static str),
}

/// The five blocks the dev needs, in order, each with its sources. This is
/// the whole hand-written part: the text comes from the skill.
const BLOQUES: [(&str, &[Fuente]); 5] = [
    (
        "Entrega",
        &[
            Fuente::Regla(8),
            Fuente::Seccion("references/file-mode.md", "Dev: commit y entrega"),
            Fuente::Seccion("references/traceability.md", "2. The logbook"),
        ],
    ),
    (
        "Evidencia literal",
        &[
            Fuente::Regla(1),
            Fuente::Seccion("references/evidence.md", "Report format (the dev)"),
        ],
    ),
    (
        "Prohibido",
        &[
            Fuente::Seccion("references/evidence.md", "Evidencia visual"),
            Fuente::Seccion("references/gates.md", "Forbidden tests"),
        ],
    ),
    ("Antes de tocar código (regla 13)", &[Fuente::Regla(13)]),
    (
        "Tests rápidos",
        &[
            Fuente::Regla(6),
            Fuente::Seccion(
                "references/test-speed.md",
                "Protocol: unit and integration tests",
            ),
            Fuente::Seccion("references/test-speed.md", "Run once, then filter"),
            Fuente::Seccion("references/test-speed.md", "Don't repeat, don't poll"),
        ],
    ),
];

/// The forbidden name `texto` mentions, if any.
#[must_use]
pub fn nombre_vetado(texto: &str) -> Option<&'static str> {
    VETADOS.into_iter().find(|vetado| texto.contains(vetado))
}

/// The dev extract: five blocks of skill text, with the pointers to the
/// full skill removed. Fails naming the missing source; the launcher treats
/// that as "no extract" and never blocks a launch on it.
pub fn dev(skill: &Path) -> Result<String, String> {
    let mut leidos: BTreeMap<&'static str, String> = BTreeMap::new();
    let mut salida = String::from(
        "# Extracto para devs\n\n\
         > Generado por `relay generar` desde la skill. No editar a mano.\n",
    );
    for (titulo, fuentes) in BLOQUES {
        let mut cuerpos = Vec::new();
        for fuente in fuentes {
            let cuerpo = resolver(skill, &mut leidos, fuente)?;
            let limpio = limpiar(&cuerpo);
            if limpio.trim().is_empty() {
                continue;
            }
            match fuente {
                Fuente::Regla(_) => cuerpos.push(limpio),
                Fuente::Seccion(_, titulo) => cuerpos.push(format!("### {titulo}\n\n{limpio}")),
            }
        }
        salida.push_str(&format!("\n## {titulo}\n\n{}\n", cuerpos.join("\n\n")));
    }
    Ok(salida)
}

fn leer<'a>(
    skill: &Path,
    leidos: &'a mut BTreeMap<&'static str, String>,
    archivo: &'static str,
) -> Result<&'a str, String> {
    if !leidos.contains_key(archivo) {
        let texto = std::fs::read_to_string(skill.join(archivo))
            .map_err(|e| format!("extracto dev: no se lee {archivo}: {e}"))?;
        leidos.insert(archivo, texto);
    }
    Ok(leidos.get(archivo).map(String::as_str).unwrap_or_default())
}

fn resolver(
    skill: &Path,
    leidos: &mut BTreeMap<&'static str, String>,
    fuente: &Fuente,
) -> Result<String, String> {
    match fuente {
        Fuente::Regla(n) => {
            let texto = leer(skill, leidos, SKILL)?;
            let reglas = seccion(texto, "The thirteen rules")
                .ok_or_else(|| format!("extracto dev: falta «The thirteen rules» en {SKILL}"))?;
            item(&reglas, *n).ok_or_else(|| format!("extracto dev: falta la regla {n} en {SKILL}"))
        }
        Fuente::Seccion(archivo, titulo) => {
            let texto = leer(skill, leidos, archivo)?;
            seccion(texto, titulo)
                .ok_or_else(|| format!("extracto dev: falta «{titulo}» en {archivo}"))
        }
    }
}

/// Body of the first heading whose text equals or starts with `titulo`,
/// up to the next heading of any level.
fn seccion(texto: &str, titulo: &str) -> Option<String> {
    let mut cuerpo: Option<Vec<&str>> = None;
    for linea in texto.lines() {
        let recortada = linea.trim();
        if let Some(resto) = recortada.strip_prefix('#') {
            if cuerpo.is_some() {
                break;
            }
            if resto.trim_start_matches('#').trim().starts_with(titulo) {
                cuerpo = Some(Vec::new());
            }
        } else if let Some(lineas) = cuerpo.as_mut() {
            lineas.push(linea);
        }
    }
    cuerpo.map(|lineas| lineas.join("\n").trim().to_string())
}

/// Numbered item `n` of a section body (`1. **...**`), without the number.
fn item(cuerpo: &str, n: u32) -> Option<String> {
    let mut lineas: Option<Vec<&str>> = None;
    for linea in cuerpo.lines() {
        if let Some((numero, resto)) = numero_de_item(linea) {
            if lineas.is_some() {
                break;
            }
            if numero == n {
                lineas = Some(vec![resto]);
            }
        } else if let Some(actual) = lineas.as_mut() {
            actual.push(linea);
        }
    }
    lineas.map(|lineas| lineas.join("\n").trim().to_string())
}

fn numero_de_item(linea: &str) -> Option<(u32, &str)> {
    let (numero, resto) = linea.split_once(". ")?;
    if numero.is_empty() || !numero.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((numero.parse().ok()?, resto))
}

/// Drops every sentence that points at the full skill, keeping code
/// fences untouched.
fn limpiar(texto: &str) -> String {
    normalizar(&sin_punteros(texto))
}

/// Drops the sentences that name the full skill, keeping code fences
/// literal and preserving the line breaks of what it drops. It is the one
/// rule behind the extract and behind the launch prompt: with the extract in
/// place, a prompt no longer sends the dev to the whole skill.
pub fn sin_punteros(texto: &str) -> String {
    let mut salida = String::new();
    let mut prosa = String::new();
    let mut en_codigo = false;
    for linea in texto.lines() {
        if linea.trim_start().starts_with("```") {
            if !en_codigo {
                salida.push_str(&quitar_punteros(&prosa));
                prosa.clear();
            }
            en_codigo = !en_codigo;
            salida.push_str(linea);
            salida.push('\n');
        } else if en_codigo {
            salida.push_str(linea);
            salida.push('\n');
        } else {
            prosa.push_str(linea);
            prosa.push('\n');
        }
    }
    salida.push_str(&quitar_punteros(&prosa));
    salida
}

/// Keeps the chunks (sentence plus its trailing whitespace) that do not
/// name the full skill; a dropped chunk keeps its line break so the next
/// sentence or list item does not merge into the previous line.
fn quitar_punteros(texto: &str) -> String {
    let mut salida = String::new();
    let mut resto = texto;
    while !resto.is_empty() {
        let corte = corte_de_oracion(resto);
        let (trozo, siguiente) = resto.split_at(corte);
        if trozo.contains(VETADOS[0]) || trozo.contains(VETADOS[1]) {
            let sin_blancos = trozo.trim_end_matches(char::is_whitespace);
            let blancos = &trozo[sin_blancos.len()..];
            if let Some(pos) = blancos.find('\n') {
                salida.push_str(&blancos[pos..]);
            }
        } else {
            salida.push_str(trozo);
        }
        resto = siguiente;
    }
    salida
}

/// End of the first sentence chunk: after a `.`, `!` or `?` and the
/// whitespace that follows it, or at a blank line (a sentence never crosses
/// a paragraph). Abbreviations do not cut, and neither does the dot of a
/// name (`SKILL.md`, `v1.2`) unless the line ends there or a new sentence
/// starts in caps.
fn corte_de_oracion(texto: &str) -> usize {
    let parrafo = fin_de_parrafo(texto);
    let bytes = texto.as_bytes();
    for i in 0..parrafo {
        if !matches!(bytes[i], b'.' | b'!' | b'?') {
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j == i + 1 || abrevia(&texto[..i]) {
            continue;
        }
        let salto = texto[i + 1..j].contains('\n');
        let siguiente = texto[j..].chars().next();
        if bytes[i] == b'.' && !salto && !siguiente.is_none_or(char::is_uppercase) {
            continue;
        }
        return j;
    }
    parrafo
}

/// End of the first paragraph: after a blank line, or the end of the text.
fn fin_de_parrafo(texto: &str) -> usize {
    let mut inicio = 0;
    for linea in texto.split_inclusive('\n') {
        let fin = inicio + linea.len();
        if inicio > 0 && linea.trim().is_empty() {
            return fin;
        }
        inicio = fin;
    }
    texto.len()
}

fn abrevia(antes: &str) -> bool {
    let palabra = antes
        .rsplit([' ', '\n', '\t', '('])
        .next()
        .unwrap_or_default();
    matches!(
        palabra,
        "e.g" | "i.e" | "etc" | "p" | "ej" | "vs" | "ca" | "n"
    )
}

/// Trims line ends, drops lines that became empty (or a bare bullet), and
/// collapses blank runs.
fn normalizar(texto: &str) -> String {
    let mut lineas: Vec<&str> = Vec::new();
    let mut blancos = 0;
    for linea in texto.lines() {
        let recortada = linea.trim_end();
        let vacia = recortada.trim().is_empty() || matches!(recortada.trim(), "-" | "*");
        if vacia {
            blancos += 1;
            continue;
        }
        if blancos > 0 && !lineas.is_empty() {
            lineas.push("");
        }
        blancos = 0;
        lineas.push(recortada);
    }
    lineas.join("\n").trim().to_string()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// A section ends at the next heading, at any level.
    #[test]
    fn seccion_corta_en_el_siguiente_encabezado() {
        let texto = "## A\nuno\n## B\ndos\n";
        assert_eq!(seccion(texto, "A").as_deref(), Some("uno"));
        assert_eq!(seccion(texto, "B").as_deref(), Some("dos"));
        assert_eq!(seccion(texto, "C"), None);
    }

    /// The numbered item keeps its continuation lines and drops the number.
    #[test]
    fn item_toma_solo_su_regla() {
        let texto = "1. **uno**\n   sigue\n2. **dos**\n3. **tres**\n";
        assert_eq!(item(texto, 2).as_deref(), Some("**dos**"));
        assert_eq!(item(texto, 1).as_deref(), Some("**uno**\n   sigue"));
        assert_eq!(item(texto, 9), None);
    }

    /// A pointer sentence goes whole; a code fence stays literal.
    #[test]
    fn limpia_la_oracion_del_puntero_y_conserva_el_codigo() {
        let texto =
            "Una regla. Read `references/x.md`.\n```\nno se toca references/y.md\n```\nOtra.";
        let limpio = limpiar(texto);
        assert!(limpio.contains("Una regla."), "{limpio}");
        assert!(!limpio.contains("Read"), "{limpio}");
        assert!(
            limpio.contains("no se toca references/y.md"),
            "el fence es literal: {limpio}"
        );
    }

    /// A sentence broken over two lines is still dropped whole.
    #[test]
    fn limpia_una_oracion_que_sigue_en_la_linea_siguiente() {
        let texto = "Algo útil. Lo que vale es leer\n   más: `references/x.md`.\nFin.";
        let limpio = limpiar(texto);
        assert_eq!(limpio, "Algo útil.\nFin.");
    }

    /// A dropped list item keeps its line break: the next item never
    /// merges into the previous line.
    #[test]
    fn un_item_descartado_no_pega_el_siguiente_a_la_linea_anterior() {
        let texto = "- uno.\n- dos: `references/x.md`.\n- tres.\n";
        assert_eq!(sin_punteros(texto), "- uno.\n\n- tres.\n");
    }

    /// A pointer in its own paragraph does not take the prompt header with
    /// it: the dot of `SKILL.md` is not a sentence end.
    #[test]
    fn un_puntero_no_se_lleva_el_parrafo_anterior() {
        let texto = "TO: dev-T\n\nhaz T\n\nLee las reglas en /s/SKILL.md y /s/references/prompts.md antes de empezar.";
        let limpio = sin_punteros(texto);
        assert!(limpio.starts_with("TO: dev-T\n\nhaz T"), "{limpio:?}");
        assert_eq!(nombre_vetado(&limpio), None, "{limpio:?}");
    }
}
