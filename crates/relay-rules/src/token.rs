//! Minimal Python tokenizer for the presign checks (no external parser).
//!
//! Covers the subset `prefirma.py` needs: import aliases (`_alias_modulos`),
//! statements per physical line per scope (`_sentencias_por_linea`) and
//! docstring spans (`_lineas_doc`). Strings (with prefixes, escapes and
//! triples), comments, backslash and bracket continuations, and
//! indent/dedent for `def`/`class` scopes. Anything it cannot tokenize
//! (unterminated string, unbalanced brackets, anonymous `def`) sets
//! `error_sintaxis`, and the caller falls back to comment counting exactly
//! like the `except SyntaxError` arm in Python.

use crate::stmts::{ambito_que_abre, es_cabeza_ambito, partir_puntoycoma};

/// One logical line: physical span plus code-masked text.
///
/// `mascara` keeps one char per source char: the char itself for code, a
/// space for string/comment content, so columns still line up.
#[derive(Debug, Clone)]
pub struct LineaLogica {
    /// First physical line (1-based).
    pub inicio: usize,
    /// Last physical line (1-based).
    pub fin: usize,
    /// Masked text (strings/comments blanked, continuations joined).
    pub texto: String,
}

/// A string token span, for docstring detection.
#[derive(Debug, Clone)]
pub struct Cadena {
    /// Physical start line (1-based).
    pub inicio: usize,
    /// Physical end line (1-based).
    pub fin: usize,
    /// Column where the literal starts (after indent).
    pub columna: usize,
    /// `f"..."` strings never count as docstrings.
    pub es_f: bool,
    /// Logical line index this string starts on.
    pub logica: usize,
}

/// Tokenizer output for one source file.
#[derive(Debug, Clone)]
pub struct Fuente {
    /// Logical lines in order.
    pub logicas: Vec<LineaLogica>,
    /// Physical lines holding a `#` comment outside strings.
    pub comentarios: Vec<usize>,
    /// String spans in order.
    pub cadenas: Vec<Cadena>,
    /// True when the source is not parseable (caller falls back).
    pub error_sintaxis: bool,
}

pub(crate) fn es_id_inicio(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || (!c.is_ascii() && c.is_alphabetic())
}

fn es_id(c: char) -> bool {
    es_id_inicio(c) || c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric())
}

/// Tokenize `fuente` (physical lines, `\r` tolerated).
pub fn tokenizar(fuente: &str) -> Fuente {
    let mut out = Fuente {
        logicas: vec![],
        comentarios: vec![],
        cadenas: vec![],
        error_sintaxis: false,
    };
    // Active string: (quote char, triple, raw, f-string, start line, start col, logic idx).
    let mut cadena: Option<(char, bool, bool, bool, usize, usize, usize)> = None;
    let mut honda: i32 = 0;
    let mut actual_texto = String::new();
    let mut actual_inicio = 1usize;
    let mut logica_idx = 0usize;
    let mut continua = false;
    // Whether the accumulating logical line holds a string: an all-string
    // line masks blank but is still a statement (a docstring, maybe).
    let mut logica_tiene_cadena = false;

    let lineas: Vec<&str> = fuente.split('\n').collect();
    for (numero, cruda) in lineas.iter().enumerate() {
        let n = numero + 1;
        let linea = cruda.strip_suffix('\r').unwrap_or(cruda);
        let mut mascara = String::with_capacity(linea.len());
        let chars: Vec<char> = linea.chars().collect();
        let mut i = 0;
        let cadena_activa_antes = cadena.is_some();
        let mut cerro_cadena = false;
        while i < chars.len() {
            let c = chars[i];
            if let Some((comilla, triple, raw, _f, ini, col, _log)) = cadena {
                if !raw && c == '\\' {
                    mascara.push(' ');
                    mascara.push(' ');
                    i += 2;
                    continue;
                }
                if c == comilla
                    && (!triple
                        || (i + 2 < chars.len()
                            && chars[i + 1] == comilla
                            && chars[i + 2] == comilla))
                {
                    let fin_col = if triple { i + 3 } else { i + 1 };
                    for _ in i..fin_col.min(chars.len()) {
                        mascara.push(' ');
                    }
                    i = fin_col;
                    let es_f = cadena.map(|(_, _, _, f, _, _, _)| f).unwrap_or(false);
                    out.cadenas.push(Cadena {
                        inicio: ini,
                        fin: n,
                        columna: col,
                        es_f,
                        logica: _log,
                    });
                    cadena = None;
                    cerro_cadena = true;
                    continue;
                }
                mascara.push(' ');
                i += 1;
                continue;
            }
            // A comment inside brackets is still a comment (Python `tokenize`).
            if c == '#' {
                if actual_texto.trim().is_empty() && !continua {
                    // La línea entera es comentario: no abre línea lógica.
                }
                out.comentarios.push(n);
                for _ in i..chars.len() {
                    mascara.push(' ');
                }
                break;
            }
            if c == '"' || c == '\'' {
                let triple = i + 2 < chars.len() && chars[i + 1] == c && chars[i + 2] == c;
                // String prefix (`r`/`b`/`u`/`f` combos) glued to the quote,
                // not the tail of a longer identifier.
                let previo: String = chars[..i].iter().collect();
                let recortado = previo.trim_end();
                let mut letras = String::new();
                for ch in recortado.chars().rev() {
                    if ch.is_ascii_alphabetic() {
                        letras.push(ch);
                    } else {
                        break;
                    }
                }
                let letras: String = letras.chars().rev().collect();
                let pegado_a_id = recortado.len() > letras.len()
                    && recortado[..recortado.len() - letras.len()]
                        .chars()
                        .last()
                        .is_some_and(es_id);
                let pref = if !pegado_a_id && letras.len() <= 2 {
                    letras.to_lowercase()
                } else {
                    String::new()
                };
                let raw = pref.contains('r');
                let es_f = pref.contains('f');
                cadena = Some((c, triple, raw, es_f, n, i, logica_idx));
                let ancho = if triple { 3 } else { 1 };
                for _ in 0..ancho {
                    mascara.push(' ');
                }
                i += ancho;
                logica_tiene_cadena = true;
                continue;
            }
            match c {
                '(' | '[' | '{' => {
                    honda += 1;
                    mascara.push(c);
                }
                ')' | ']' | '}' => {
                    honda -= 1;
                    if honda < 0 {
                        out.error_sintaxis = true;
                        honda = 0;
                    }
                    mascara.push(c);
                }
                '\\' if i + 1 == chars.len() && honda == 0 && cadena.is_none() => {
                    mascara.push(' ');
                    continua = true;
                }
                _ => {
                    mascara.push(c);
                }
            }
            i += 1;
        }
        // Une la continuación: sin salto lógico.
        if cadena_activa_antes || cerro_cadena || cadena.is_some() {
            logica_tiene_cadena = true;
        }
        if continua && cadena.is_none() {
            actual_texto.push_str(&mascara);
            actual_texto.push(' ');
            continua = false;
            // `actual_inicio` se mantiene: la lógica cruza líneas.
            let _ = ();
        } else if cadena.is_some() || honda > 0 {
            actual_texto.push_str(&mascara);
            actual_texto.push(' ');
        } else {
            actual_texto.push_str(&mascara);
            if !actual_texto.trim().is_empty() || logica_tiene_cadena {
                out.logicas.push(LineaLogica {
                    inicio: actual_inicio,
                    fin: n,
                    texto: actual_texto.clone(),
                });
                logica_idx += 1;
            }
            actual_texto.clear();
            logica_tiene_cadena = false;
            actual_inicio = n + 1;
        }
    }
    if cadena.is_some() || honda != 0 {
        out.error_sintaxis = true;
    }
    // `def`/`class` without a valid name is a syntax error in Python.
    if !out.error_sintaxis {
        for logica in &out.logicas {
            let primero = partir_puntoycoma(&logica.texto)
                .into_iter()
                .next()
                .unwrap_or_default();
            let primero = primero.trim();
            if es_cabeza_ambito(primero) && ambito_que_abre(primero).is_none() {
                out.error_sintaxis = true;
                break;
            }
        }
    }
    if !out.error_sintaxis && (!actual_texto.trim().is_empty() || logica_tiene_cadena) {
        out.logicas.push(LineaLogica {
            inicio: actual_inicio,
            fin: lineas.len(),
            texto: actual_texto.clone(),
        });
    }
    out
}
