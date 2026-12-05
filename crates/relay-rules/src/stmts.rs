//! Statement starts of a masked logical line, without a parser.
//!
//! Splits top-level `;` and one inline suite after a compound `def`/`class`
//! or block header. Used by the scope analysis; the tokenizer itself only
//! needs the header probe for its syntax check.

use crate::token::{es_id_inicio, LineaLogica};

/// A scope an opener starts: `def` (function) or `class`.
#[derive(Debug, Clone)]
pub struct Apertura {
    /// True for `class`, false for `def`.
    pub es_clase: bool,
    /// The scope name.
    pub nombre: String,
}

/// Statement starts of one logical line: `(physical line, opener)`.
///
/// Splits top-level `;` and one inline suite after a compound header.
/// Openers carry their scope; the header itself never counts as a statement
/// (it opens the scope), while other block headers count plus their suite.
pub fn sentencias_de(linea: &LineaLogica) -> Vec<(usize, Option<Apertura>)> {
    let mut out = vec![];
    let texto = linea.texto.trim();
    if texto.is_empty() || texto.starts_with('@') {
        return out;
    }
    // Segmentos por `;` de nivel 0.
    let segmentos = partir_puntoycoma(&linea.texto);
    let mut primera = true;
    for seg in &segmentos {
        let rec = seg.trim();
        if rec.is_empty() {
            continue;
        }
        if primera {
            primera = false;
            match ambito_que_abre(rec) {
                Some(apertura) => {
                    out.push((linea.inicio, Some(apertura)));
                    // Suite en la misma línea tras los dos puntos.
                    if let Some(cola) = cola_suite(rec) {
                        if !cola.trim().is_empty() {
                            for sub in partir_puntoycoma(&cola) {
                                if !sub.trim().is_empty() {
                                    out.push((linea.inicio, None));
                                }
                            }
                        }
                    }
                }
                None => {
                    out.push((linea.inicio, None));
                    // Inline suite after a block header (`if x: y`): the
                    // header counts (If/With/...) plus each suite statement.
                    if let Some(cola) = cola_suite(rec) {
                        if !cola.trim().is_empty() {
                            for sub in partir_puntoycoma(&cola) {
                                if !sub.trim().is_empty() {
                                    out.push((linea.inicio, None));
                                }
                            }
                        }
                    }
                }
            }
        } else {
            out.push((linea.inicio, None));
        }
    }
    out
}

/// The scope a header opens (`def`/`class` with a valid name), if any.
pub(crate) fn ambito_que_abre(segmento: &str) -> Option<Apertura> {
    let palabras: Vec<&str> = segmento.split_whitespace().collect();
    let (es_clase, resto) = match palabras.as_slice() {
        ["async", "def", nombre, ..] => (false, *nombre),
        ["def", nombre, ..] => (false, *nombre),
        ["class", nombre, ..] => (true, *nombre),
        _ => return None,
    };
    let nombre = resto.split('(').next().unwrap_or("").trim();
    let nombre = nombre.trim_end_matches(':').trim();
    if nombre.is_empty() || !nombre.chars().next().is_some_and(es_id_inicio) {
        return None;
    }
    Some(Apertura {
        es_clase,
        nombre: nombre.to_string(),
    })
}

/// Whether this segment starts a `def`/`class` header (valid or not).
pub fn es_cabeza_ambito(segmento: &str) -> bool {
    let palabras: Vec<&str> = segmento.split_whitespace().collect();
    matches!(
        palabras.as_slice(),
        ["async", "def", ..] | ["def", ..] | ["class", ..]
    )
}
/// Compound headers (`if`/`for`/...) open an inline suite after their colon.
fn es_cabecera(segmento: &str) -> bool {
    let primera = segmento
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_end_matches(':');
    matches!(
        primera,
        "if" | "elif"
            | "else"
            | "for"
            | "while"
            | "with"
            | "try"
            | "except"
            | "finally"
            | "match"
            | "case"
    )
}

/// Text after the header colon of an inline suite, if any.
fn cola_suite(segmento: &str) -> Option<String> {
    // Recorre enmascarado: el primer `:` a honda 0 abre la suite.
    // (`lambda:` no abre: la línea no empieza por palabra compuesta.)
    let mut honda = 0i32;
    for (i, c) in segmento.char_indices() {
        match c {
            '(' | '[' | '{' => honda += 1,
            ')' | ']' | '}' => honda -= 1,
            ':' if honda == 0 => {
                let cabeza = segmento[..i].trim();
                let primera = cabeza.split_whitespace().next().unwrap_or("");
                let abre = es_cabecera(segmento)
                    || primera == "def"
                    || primera == "class"
                    || (primera == "async" && cabeza.split_whitespace().nth(1) == Some("def"));
                if abre {
                    return Some(segmento[i + 1..].to_string());
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

/// Whether the first segment opens a block whose suite starts on the next line.
pub fn abre_bloque(texto_logica: &str) -> bool {
    let primero = partir_puntoycoma(texto_logica)
        .into_iter()
        .next()
        .unwrap_or_default();
    let primero = primero.trim();
    if primero.is_empty() {
        return false;
    }
    match cola_suite(primero) {
        Some(cola) => cola.trim().is_empty(),
        None => false,
    }
}

/// Whether the first segment of a logical line carries an inline suite.
pub fn tiene_suite(texto_logica: &str) -> bool {
    let primero = partir_puntoycoma(texto_logica)
        .into_iter()
        .next()
        .unwrap_or_default();
    cola_suite(primero.trim()).is_some_and(|c| !c.trim().is_empty())
}

/// Split on top-level `;` (masked text: strings already blanked).
pub(crate) fn partir_puntoycoma(texto: &str) -> Vec<String> {
    let mut partes = vec![];
    let mut honda = 0i32;
    let mut actual = String::new();
    for c in texto.chars() {
        match c {
            '(' | '[' | '{' => {
                honda += 1;
                actual.push(c);
            }
            ')' | ']' | '}' => {
                honda -= 1;
                actual.push(c);
            }
            ';' if honda == 0 => {
                partes.push(std::mem::take(&mut actual));
            }
            _ => actual.push(c),
        }
    }
    partes.push(actual);
    partes
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::token::tokenizar;

    fn cuenta(texto: &str) -> usize {
        let f = tokenizar(texto);
        assert!(!f.error_sintaxis);
        assert_eq!(f.logicas.len(), 1);
        sentencias_de(&f.logicas[0])
            .iter()
            .filter(|(_, abre)| abre.is_none())
            .count()
    }

    #[test]
    fn try_else_finally_abren_bloque() {
        assert!(abre_bloque("try:"));
        assert!(abre_bloque("else:"));
        assert!(abre_bloque("finally:"));
        assert!(abre_bloque("except Exception:"));
        assert!(!abre_bloque("import resource"));
    }

    #[test]
    fn suite_en_linea_cuenta_cabecera_mas_cuerpo() {
        // `if x: y` son dos sentencias (If + cuerpo), como `ast`.
        assert_eq!(cuenta("if x: y\n"), 2);
        assert_eq!(cuenta("if x: return None\n"), 2);
        assert_eq!(cuenta("a = 1; b = 2\n"), 2);
    }
}
