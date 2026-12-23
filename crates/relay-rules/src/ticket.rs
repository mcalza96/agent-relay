//! The one reader of ticket fields: the dependencies a ticket declares.
//!
//! Input is the raw markdown; I/O (reading the file, STATUS rows) stays
//! caller-side.

/// Dependencies declared in the body (`**Depende de:**`,
/// `**Depends on:**` or `**Deps:**`), first declaration wins.
/// `Some(vec![])` is an explicit «none» (`—`); `None` is no line.
#[must_use]
pub fn deps_declaradas(texto: &str) -> Option<Vec<String>> {
    for linea in texto.lines() {
        for nombre in ["depende de", "depends on", "deps"] {
            if let Some(valor) = campo_en(linea, nombre) {
                return Some(depende_lista(&valor));
            }
        }
    }
    None
}

/// `nombre: valor` on the line or on one of its `·`-separated segments
/// (ticket headers pack `Épica/Fase/PM/Depende de` on a single line).
fn campo_en(linea: &str, nombre: &str) -> Option<String> {
    campo(linea, nombre).or_else(|| linea.split('·').find_map(|s| campo(s, nombre)))
}

/// Comma-separated ticket list; an em-dash (or «ninguno»/«nada»/«none»)
/// means none. The segment ends at the next bold field or packed `·`
/// field, and only the leading id of each item counts (trailing prose
/// such as «en main» is not a dependency).
fn depende_lista(valor: &str) -> Vec<String> {
    let valor = valor.trim();
    let valor = valor.split("**").next().unwrap_or("").trim();
    let valor = valor.split('·').next().unwrap_or("").trim();
    let primero = valor.split_whitespace().next().unwrap_or("");
    if valor.starts_with('—')
        || valor.starts_with('-')
        || ["ninguno", "nada", "none"]
            .iter()
            .any(|n| primero.eq_ignore_ascii_case(n))
    {
        return vec![];
    }
    valor
        .split([',', ';'])
        .filter_map(|parte| parte.split_whitespace().next())
        .map(|parte| parte.trim_matches(['*', '·', '`']).to_string())
        .filter(|parte| !parte.is_empty())
        .collect()
}

fn campo(linea: &str, nombre: &str) -> Option<String> {
    let recortada = linea.trim();
    let sin_marcas = recortada.trim_start_matches('*').trim_start();
    let (clave, valor) = sin_marcas.split_once(':')?;
    if clave.trim().trim_matches('*').trim().to_lowercase() != nombre {
        return None;
    }
    let valor = valor.trim().trim_matches('*').trim();
    if valor.is_empty() {
        None
    } else {
        Some(valor.to_string())
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn deps_declaradas_reads_every_header_shape() {
        for (texto, esperado) in [
            (
                "# T-1\n\n**Depends on:** RUST-10, RUST-11\n",
                vec!["RUST-10", "RUST-11"],
            ),
            ("# T-1\n\n**Deps:** RUST-10\n", vec!["RUST-10"]),
            (
                "**Depends on:** RUST-10 en main, RUST-11\n",
                vec!["RUST-10", "RUST-11"],
            ),
            (
                "# RUST-20-LOG · registro\n\nclase: mejora\n\n**Depende de:** RUST-10, RUST-11\n",
                vec!["RUST-10", "RUST-11"],
            ),
            // Real headers: every field packed on one line.
            (
                "**Épica:** epic-rust · **Fase:** F2 · **PM:** lo asigna el PO · \
                 **Depende de:** RUST-11-CORE-TABLA, RUST-12-CONFIG\n",
                vec!["RUST-11-CORE-TABLA", "RUST-12-CONFIG"],
            ),
            (
                "**Épica:** epic-rust · **Fase:** F4 · **PM:** lo asigna el PO · \
                 **Depende de:** — (RUST-40 dropped, M-251; este ticket absorbe su libro)\n",
                vec![],
            ),
            ("# T-1\n\n**Depends on:** —\n", vec![]),
        ] {
            let esperado: Vec<String> = esperado.iter().map(|s| s.to_string()).collect();
            assert_eq!(deps_declaradas(texto), Some(esperado), "{texto}");
        }
        assert_eq!(deps_declaradas("# T-1\n\nsin línea\n"), None);
    }
}
