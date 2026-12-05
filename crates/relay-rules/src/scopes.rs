//! Scope tree over the [`tokenizar`](crate::token::tokenizar) output.
//!
//! Ports `_sentencias_por_linea` and `_lineas_doc`: statement counts per
//! physical line per scope (module and class scopes keep their own lines,
//! functions merge nested scopes) and docstring-or-comment line counts.
//! `None`/fallback on anything unparseable, like the `except SyntaxError`
//! arms in Python.

use std::collections::{BTreeMap, BTreeSet};

use crate::stmts::{abre_bloque, es_cabeza_ambito, sentencias_de, tiene_suite};
use crate::token::{tokenizar, Cadena};

/// `(scope -> max statements on one physical line)`, with Python scoping.
///
/// Returns the map and whether the source parsed. Every scope appears
/// (empty scopes count 0); same-name scopes overwrite in source order, like
/// the `ast.walk` loop in Python.
pub fn sentencias_por_linea(fuente: &str) -> (BTreeMap<String, usize>, bool) {
    let Some(analisis) = analizar(fuente) else {
        return (BTreeMap::new(), false);
    };
    let mut mapa = BTreeMap::new();
    for (i, ambito) in analisis.ambitos.iter().enumerate() {
        let mut conteo = ambito.propias.clone();
        if !ambito.es_clase && i != 0 {
            for (j, otro) in analisis.ambitos.iter().enumerate() {
                if es_descendiente(j, i, &analisis.padres) {
                    for (linea, n) in &otro.propias {
                        *conteo.entry(*linea).or_insert(0) += n;
                    }
                }
            }
        }
        mapa.insert(
            ambito.nombre.clone(),
            conteo.values().copied().max().unwrap_or(0),
        );
    }
    (mapa, true)
}

/// Docstring-or-comment lines (`_lineas_doc`), raw-line `#` check included.
///
/// Only the first statement of a scope counts as a docstring, and only when
/// it is a lone non-f-string; every other `#` line counts once. On syntax
/// error, only `#` lines count (the `except SyntaxError` arm).
pub fn lineas_doc(fuente: &str) -> usize {
    let mut cubiertas = BTreeSet::new();
    if let Some(analisis) = analizar(fuente) {
        for ambito in &analisis.ambitos {
            if !matches!(ambito.primera, Some((_, true))) {
                continue;
            }
            let Some((idx, _)) = ambito.primera else {
                continue;
            };
            for c in &analisis.cadenas {
                if c.logica == idx && !c.es_f {
                    for l in c.inicio..=c.fin {
                        cubiertas.insert(l);
                    }
                }
            }
        }
    } else {
        return fuente
            .lines()
            .filter(|l| l.trim_start().starts_with('#'))
            .count();
    }
    let mut total = cubiertas.len();
    for (i, l) in fuente.lines().enumerate() {
        let n = i + 1;
        if !cubiertas.contains(&n) {
            let sin_retorno = l.strip_suffix('\r').unwrap_or(l);
            if sin_retorno.trim_start().starts_with('#') {
                total += 1;
            }
        }
    }
    total
}

/// One scope of the analysis.
struct Ambito {
    nombre: String,
    es_clase: bool,
    propias: BTreeMap<usize, usize>,
    /// `(logic index, is-docstring)` of the first statement, when any.
    primera: Option<(usize, bool)>,
}

/// Full scope tree of one source file, or `None` on syntax error.
struct Analisis {
    ambitos: Vec<Ambito>,
    padres: Vec<Option<usize>>,
    cadenas: Vec<Cadena>,
}

fn analizar(fuente: &str) -> Option<Analisis> {
    let f = tokenizar(fuente);
    if f.error_sintaxis {
        return None;
    }
    let mut ambitos = vec![Ambito {
        nombre: "<modulo>".to_string(),
        es_clase: false,
        propias: BTreeMap::new(),
        primera: None,
    }];
    let mut padres: Vec<Option<usize>> = vec![None];
    let mut pilas: Vec<(usize, usize)> = vec![(0, 0)]; // (indent, scope)
                                                       // (indent, scope, needs-body): headers awaiting their indented block.
    let mut pendientes: Vec<(usize, usize, bool)> = vec![];
    // Indent of the last block-opening line (`if x:`, `def f:`...): the next
    // non-decorator line must go deeper, or the header never got its body.
    let mut espera_cuerpo: Option<usize> = None;
    let mut era_decorador = false;

    for (idx, logica) in f.logicas.iter().enumerate() {
        let sangria = sangria_de(fuente, logica.inicio);
        let texto = logica.texto.trim();
        let es_decorador = texto.starts_with('@');
        if !es_decorador {
            if era_decorador
                && !es_cabeza_ambito(texto.split(';').next().unwrap_or("").trim())
                && !texto.starts_with('@')
            {
                return None;
            }
            // A shallower-or-equal line means the open header got no body.
            if let Some(w) = espera_cuerpo {
                if sangria <= w {
                    return None;
                }
            }
            pendientes.retain(|(w, _, _)| *w < sangria);
        }
        era_decorador = es_decorador;
        if es_decorador {
            continue;
        }
        while pilas.last().is_some_and(|(w, _)| *w > sangria) {
            pilas.pop();
        }
        // Pending `def`/`class` headers open their scopes on deeper lines.
        let abren: Vec<usize> = pendientes
            .iter()
            .filter(|(w, _, _)| *w < sangria)
            .map(|(_, s, _)| *s)
            .collect();
        let cima = pilas.last().map(|(w, _)| *w).unwrap_or(0);
        if sangria > cima {
            if !abren.is_empty() {
                for s in &abren {
                    pilas.push((sangria, *s));
                }
            } else if espera_cuerpo == Some(cima) {
                // `if`/`for`/plain block: deeper lines join the open scope.
                let ambito_abierto = pilas.last().map(|(_, s)| *s).unwrap_or(0);
                pilas.push((sangria, ambito_abierto));
            } else {
                return None;
            }
        } else if !pilas.iter().any(|(w, _)| *w == sangria) {
            return None;
        }
        pendientes.retain(|(w, _, _)| *w >= sangria);
        // This line opens a block when its header colon carries no suite.
        espera_cuerpo = abre_bloque(texto).then_some(sangria);
        let actual = pilas.last().map(|(_, s)| *s).unwrap_or(0);
        // First logical line of a scope decides its docstring, even when it
        // carries no statements (a lone string masks blank).
        if ambitos[actual].primera.is_none() {
            let cadenas_aqui: Vec<&Cadena> = f.cadenas.iter().filter(|c| c.logica == idx).collect();
            let solo_cadena = logica.texto.trim().is_empty() && !cadenas_aqui.is_empty();
            let es_doc = solo_cadena && cadenas_aqui.iter().all(|c| !c.es_f);
            ambitos[actual].primera = Some((idx, es_doc));
        }
        let mut ambito = actual;
        for (linea, abre) in sentencias_de(logica) {
            if let Some(apertura) = abre {
                let hijo = ambitos.len();
                ambitos.push(Ambito {
                    nombre: apertura.nombre,
                    es_clase: apertura.es_clase,
                    propias: BTreeMap::new(),
                    primera: None,
                });
                padres.push(Some(ambito));
                ambito = hijo;
                let en_linea = tiene_suite(&logica.texto);
                pendientes.push((sangria, hijo, !en_linea));
            } else {
                *ambitos[ambito].propias.entry(linea).or_insert(0) += 1;
                if ambitos[ambito].primera.is_none() {
                    let cadenas_aqui: Vec<&Cadena> =
                        f.cadenas.iter().filter(|c| c.logica == idx).collect();
                    let solo_cadena = logica.texto.trim().is_empty() && !cadenas_aqui.is_empty();
                    let es_doc = solo_cadena && cadenas_aqui.iter().all(|c| !c.es_f);
                    ambitos[ambito].primera = Some((idx, es_doc));
                }
            }
        }
    }
    if pendientes.iter().any(|(_, _, cuerpo)| *cuerpo) {
        return None;
    }
    if espera_cuerpo.is_some() || era_decorador {
        return None;
    }
    Some(Analisis {
        ambitos,
        padres,
        cadenas: f.cadenas,
    })
}

fn es_descendiente(hijo: usize, ambito: usize, padres: &[Option<usize>]) -> bool {
    let mut actual = padres.get(hijo).copied().flatten();
    while let Some(p) = actual {
        if p == ambito {
            return true;
        }
        actual = padres.get(p).copied().flatten();
    }
    false
}

fn sangria_de(fuente: &str, linea_uno: usize) -> usize {
    let linea = fuente.lines().nth(linea_uno - 1).unwrap_or("");
    let recortada = linea.trim_start_matches([' ', '\t', '\x0c']);
    let mut ancho = 0;
    for c in linea[..linea.len() - recortada.len()].chars() {
        ancho += if c == '\t' { 8 - ancho % 8 } else { 1 };
    }
    ancho
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn compacta_dos_en_una() {
        let (mapa, ok) = sentencias_por_linea("def f():\n    x = 1; y = 2\n    return x\n");
        assert!(ok);
        assert_eq!(mapa.get("f").copied(), Some(2));
        assert_eq!(mapa.get("<modulo>").copied(), Some(0));
    }

    #[test]
    fn modulo_cuenta_lo_propio() {
        let (mapa, ok) = sentencias_por_linea("x = 1\ny = 2\n");
        assert!(ok);
        assert_eq!(mapa.get("<modulo>").copied(), Some(1));
    }

    #[test]
    fn docstring_cuenta() {
        let fuente = "\"\"\"Modulo.\"\"\"\n\n\ndef f():\n    \"\"\"Hace.\"\"\"\n    return 1\n";
        assert_eq!(lineas_doc(fuente), 2);
    }

    #[test]
    fn error_sintaxis_cuenta_comentarios() {
        assert_eq!(lineas_doc("def :\n# nota\n"), 1);
        let (mapa, ok) = sentencias_por_linea("def :\n");
        assert!(!ok);
        assert!(mapa.is_empty());
    }

    #[test]
    fn try_sin_condicion_no_rompe_el_analisis() {
        // Q896: `try:` + cuerpo indentado debe analizarse (antes volvía
        // `ok=false` y la compactación se saltaba el archivo).
        let fuente = "try:\n    import resource\n";
        let (mapa, ok) = sentencias_por_linea(fuente);
        assert!(ok);
        assert_eq!(mapa.get("<modulo>").copied(), Some(1));
    }

    #[test]
    fn compactacion_q896_if_en_linea_y_puntoycoma() {
        // Q896: `if p: ...` en línea cuenta 2 y `a; b; return` cuenta 3.
        let vieja = "def _reintentar():\n    if x: return None\n    return 1\n";
        let nueva = "def _reintentar():\n    if x: return None\n    a; b; return c\n";
        let (mv, okv) = sentencias_por_linea(vieja);
        let (mn, okn) = sentencias_por_linea(nueva);
        assert!(okv && okn);
        assert_eq!(mv.get("_reintentar").copied(), Some(2));
        assert_eq!(mn.get("_reintentar").copied(), Some(3));
    }
}
