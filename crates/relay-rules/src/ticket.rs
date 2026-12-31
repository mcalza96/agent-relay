//! The one reader of ticket fields: the dependencies a ticket declares
//! (`**Depende de:**`), the epic results it contributes to
//! (`**Aporta a:**`, same shape) and the mockup header (`**Maqueta:**`).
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

/// Epic-result ids declared in the body (`**Aporta a:** <id>, <id>`), in the
/// same format as [`deps_declaradas`]: comma-separated, packed on the
/// header line, first declaration wins. `Some(vec![])` is an explicit
/// «none» (`—`); `None` is no line.
#[must_use]
pub fn aporta_a_declarados(texto: &str) -> Option<Vec<String>> {
    for linea in texto.lines() {
        if let Some(valor) = campo_en(linea, "aporta a") {
            return Some(depende_lista(&valor));
        }
    }
    None
}

/// `nombre: valor` on the line or on one of its `·`-separated segments
/// (ticket headers pack `Épica/Fase/PM/Depende de` on a single line), or as
/// a bold field after prose on the same line (`OK dueño. **Depende de:** X`).
fn campo_en(linea: &str, nombre: &str) -> Option<String> {
    campo(linea, nombre)
        .or_else(|| linea.split('·').find_map(|s| campo(s, nombre)))
        .or_else(|| campo_en_negrita(linea, nombre))
}

/// `**nombre:** valor` anywhere on the line; a quoted one (after a backtick)
/// is prose about the field, never a declaration.
fn campo_en_negrita(linea: &str, nombre: &str) -> Option<String> {
    let mut trozos = linea.split("**");
    let mut antes = trozos.next()?;
    while let Some(trozo) = trozos.next() {
        let clave = trozo.trim().strip_suffix(':').unwrap_or("").trim();
        if !antes.ends_with('`') && clave.to_lowercase() == nombre {
            let valor = trozos.next()?.trim();
            return (!valor.is_empty()).then(|| valor.to_string());
        }
        antes = trozo;
    }
    None
}

/// `valor` without its parenthesized asides: a comma inside one (`T-1 (en
/// main, PR #12)`) separates no dependency.
fn sin_parentesis(valor: &str) -> String {
    let mut nivel = 0_u32;
    valor
        .chars()
        .filter(|c| match c {
            '(' => {
                nivel += 1;
                false
            }
            ')' => {
                nivel = nivel.saturating_sub(1);
                false
            }
            _ => nivel == 0,
        })
        .collect()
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
    sin_parentesis(valor)
        .split([',', ';'])
        .filter_map(|parte| parte.split_whitespace().next())
        .map(|parte| parte.trim_matches(['*', '·', '`', '.']).to_string())
        .filter(|parte| !parte.is_empty())
        .collect()
}

/// The `**Maqueta:**` header marker: the single reader lives in
/// [`maqueta_declarada`].
const MAQUETA_MARCA: &str = "**Maqueta:**";

/// What a ticket's `**Maqueta:**` header declares: no marker at all, a
/// readable route, or a marker whose value is empty or illegible. The
/// launch gate must refuse the third case instead of treating it as absent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaquetaDeclarada {
    /// No `**Maqueta:**` marker before the first `##`.
    Ausente,
    /// The declared mockup route, relative to the gestion.
    Ruta(String),
    /// A marker whose value is empty or illegible.
    Ilegible,
}

/// Reads the `**Maqueta:**` value in `texto` (before the first `##`).
/// The value ends at the next field separator (`·` or the next
/// `**field**` marker); only backticks wrapping that value count, and
/// an unbalanced backtick inside it makes it illegible.
///
/// Scope differs from [`deps_declaradas`] on purpose: the mockup is a
/// header field (read up to the first `##`), the dependencies are read
/// from the whole body. A quoted mention of the marker is prose for
/// [`deps_declaradas`], but here the literal marker is found and its
/// trailing backtick makes the value illegible.
#[must_use]
pub fn maqueta_declarada(texto: &str) -> MaquetaDeclarada {
    for linea in texto.lines() {
        if linea.trim().starts_with("##") {
            break;
        }
        let Some(i) = linea.find(MAQUETA_MARCA) else {
            continue;
        };
        let resto = &linea[i + MAQUETA_MARCA.len()..];
        let mut fin = resto.len();
        if let Some(pos) = resto.find('·') {
            fin = fin.min(pos);
        }
        if let Some(pos) = resto.find("**") {
            fin = fin.min(pos);
        }
        let valor = resto[..fin].trim();
        if valor.is_empty() || valor.matches('`').count() % 2 == 1 {
            return MaquetaDeclarada::Ilegible;
        }
        if let Some(tras_apertura) = valor.strip_prefix('`') {
            let Some(cierre) = tras_apertura.find('`') else {
                return MaquetaDeclarada::Ilegible;
            };
            let despues = &tras_apertura[cierre + 1..];
            let ruta = tras_apertura[..cierre].trim();
            if ruta.is_empty() || (!despues.is_empty() && !despues.starts_with(char::is_whitespace))
            {
                return MaquetaDeclarada::Ilegible;
            }
            return MaquetaDeclarada::Ruta(ruta.to_string());
        }
        let ruta = valor.split_whitespace().next().unwrap_or("");
        if ruta.is_empty() || ruta.contains('`') {
            return MaquetaDeclarada::Ilegible;
        }
        return MaquetaDeclarada::Ruta(ruta.to_string());
    }
    MaquetaDeclarada::Ausente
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
            // A comma inside an aside names no dependency.
            (
                "**PM:** PM-rust · **Depende de:** RUST-10 (en main `110f`, PR #1612), RUST-11\n",
                vec!["RUST-10", "RUST-11"],
            ),
            // The field after prose on its line.
            (
                "**Épica:** x · OK dueño 2026-12-22. **Depende de:** RUST-10 (misma función).\n",
                vec!["RUST-10"],
            ),
        ] {
            let esperado: Vec<String> = esperado.iter().map(|s| s.to_string()).collect();
            assert_eq!(deps_declaradas(texto), Some(esperado), "{texto}");
        }
        assert_eq!(deps_declaradas("# T-1\n\nsin línea\n"), None);
        assert_eq!(
            deps_declaradas("no ve `**Depends on:**` ni `**Deps:**`\n"),
            None
        );
    }

    #[test]
    fn aporta_a_declarados_reads_the_header_like_deps() {
        for (texto, esperado) in [
            ("# T-1\n\n**Aporta a:** SINT-R2\n", vec!["SINT-R2"]),
            (
                "# T-1\n\n**Aporta a:** SINT-R2, SINT-R3\n",
                vec!["SINT-R2", "SINT-R3"],
            ),
            // Packed on the shared header line, before or after the deps.
            (
                "**Épica:** epic-x · **Aporta a:** SINT-R2 · **Depende de:** T-0\n",
                vec!["SINT-R2"],
            ),
            (
                "**Épica:** epic-x · **Depende de:** T-0 · **Aporta a:** SINT-R2, SINT-R3\n",
                vec!["SINT-R2", "SINT-R3"],
            ),
            ("# T-1\n\n**Aporta a:** —\n", vec![]),
        ] {
            let esperado: Vec<String> = esperado.iter().map(|s| s.to_string()).collect();
            assert_eq!(aporta_a_declarados(texto), Some(esperado), "{texto}");
        }
        assert_eq!(aporta_a_declarados("# T-1\n\nsin línea\n"), None);
        assert_eq!(
            aporta_a_declarados("no ve `**Aporta a:**` en prosa\n"),
            None
        );
    }

    #[test]
    fn maqueta_declarada_reads_the_header_shapes() {
        use MaquetaDeclarada::{Ausente, Ilegible, Ruta};
        for (texto, esperado) in [
            (
                "**Maqueta:** maquetas/ejemplo.html\n",
                Ruta("maquetas/ejemplo.html".to_string()),
            ),
            (
                "**Maqueta:** `maquetas/ejemplo.html`\n",
                Ruta("maquetas/ejemplo.html".to_string()),
            ),
            (
                "**Maqueta:** maquetas/ejemplo.html · **Prioridad:** `alta`\n",
                Ruta("maquetas/ejemplo.html".to_string()),
            ),
            ("# T-1\n\nsin línea\n", Ausente),
            ("**Maqueta:**\n", Ilegible),
            ("**Maqueta:** maquetas/ejemplo.html `\n", Ilegible),
            // Header only: after the first `##` the marker is not read.
            (
                "# T-1\n\n## Parte\n\n**Maqueta:** maquetas/ejemplo.html\n",
                Ausente,
            ),
            // A quoted mention is found literally (unlike deps, which
            // ignore quoted fields) and its closing backtick makes it
            // illegible.
            ("prosa `**Maqueta:** maquetas/ejemplo.html` fin\n", Ilegible),
        ] {
            assert_eq!(maqueta_declarada(texto), esperado, "{texto}");
        }
    }

    #[test]
    fn maqueta_y_deps_difieren_en_alcance() {
        // CON-1 witness: deps scan the whole body, maqueta stops at the
        // first `##`. Same text, both readings are the documented scope
        // of each field; unifying the scope is a PO decision (STOP).
        let texto =
            "# T-1\n\n## Parte\n\n**Depende de:** T-0\n\n**Maqueta:** maquetas/ejemplo.html\n";
        assert_eq!(deps_declaradas(texto), Some(vec!["T-0".to_string()]));
        assert_eq!(maqueta_declarada(texto), MaquetaDeclarada::Ausente);
    }
}
