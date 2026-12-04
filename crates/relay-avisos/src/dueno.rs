//! Owner routing: questions, obligations and the assistant (RUST-31).
//!
//! Pure predicates only: mailbox scans, clocks and sends live in the
//! `notice` bridge handler. Wire strings stay Spanish for parity with the
//! mailbox rows the Python bridge still reads.

/// Pending label of a message: only the prefix counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EtiquetaDueno {
    Decision,
    Bloqueo,
}

impl EtiquetaDueno {
    /// Readable label for lines and summaries.
    #[must_use]
    pub fn clase(&self) -> &'static str {
        match self {
            Self::Decision => "decisión",
            Self::Bloqueo => "bloqueo",
        }
    }
}

/// Initial label of the message, or `None` when it demands nothing.
#[must_use]
pub fn etiqueta_dueno(texto: &str) -> Option<EtiquetaDueno> {
    let recorte = texto.trim_start();
    let fin = recorte.find(']').unwrap_or(recorte.len());
    if !recorte.starts_with('[') || fin == 0 {
        return None;
    }
    let dentro = recorte[1..fin].to_lowercase();
    let dentro = dentro.replace('ñ', "n").replace('ó', "o");
    if dentro == "decision-dueno" {
        Some(EtiquetaDueno::Decision)
    } else if dentro == "bloqueo" {
        Some(EtiquetaDueno::Bloqueo)
    } else {
        None
    }
}

/// Readable pending class: `decision`, `bloqueo`, or `encargo`.
#[must_use]
pub fn clase_dueno(etiqueta: Option<EtiquetaDueno>) -> &'static str {
    etiqueta.map_or("encargo", |e| e.clase())
}

/// The only question predicate: a `?` outside code/quotes counts.
///
/// Code spans, quoted spans and the `??` of `git status` are masked first.
#[must_use]
pub fn es_pregunta(texto: Option<&str>) -> bool {
    let texto = texto.unwrap_or("");
    let sin_codigo = enmascarar(texto);
    let sin_git = sin_codigo.replace("??", " ");
    pregunta_fuera(&sin_git)
}

fn enmascarar(texto: &str) -> String {
    let mut fuera = String::with_capacity(texto.len());
    let bytes = texto.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if texto[i..].starts_with("```") {
            if let Some(fin) = texto[i + 3..].find("```") {
                fuera.push(' ');
                i += 3 + fin + 3;
                continue;
            }
            fuera.push(' ');
            break;
        }
        let resto = &texto[i..];
        let quote = resto.starts_with('`')
            || resto.starts_with('"')
            || resto.starts_with('\'')
            || resto.starts_with('“')
            || resto.starts_with('«');
        if quote {
            let cierre = resto.chars().next().unwrap_or('`');
            let fin_cierre = ['`', '"', '\'', '”', '»'];
            let wanted = match cierre {
                '`' => '`',
                '"' => '"',
                '\'' => '\'',
                '“' => '”',
                _ => '»',
            };
            if fin_cierre.contains(&wanted) {
                if let Some(pos) = resto[wanted.len_utf8()..].find(wanted) {
                    fuera.push(' ');
                    i += wanted.len_utf8() + pos + wanted.len_utf8();
                    continue;
                }
            }
        }
        let c = resto.chars().next().unwrap_or(' ');
        fuera.push(c);
        i += c.len_utf8();
    }
    fuera
}

fn pregunta_fuera(texto: &str) -> bool {
    if texto.contains('?') {
        return true;
    }
    texto.to_lowercase().contains("dime cual") || texto.to_lowercase().contains("dime cuál")
}

/// Label when the message demands an answer.
///
/// DECISION-ASISTENTE-CIERRA: the `[decisión-dueño]` the assistant writes to a
/// PM carries the decision already made; it never stays pending.
#[must_use]
pub fn exige(etiqueta: Option<EtiquetaDueno>, escribe_asistente: bool) -> Option<EtiquetaDueno> {
    match etiqueta {
        Some(EtiquetaDueno::Decision) if escribe_asistente => None,
        otra => otra,
    }
}

/// Facts the caller resolves (roles, registry, merged PRs, closed tickets).
pub struct ContextoExigencia<'a> {
    /// The assistant mailbox, when resolvable.
    pub asistente: Option<&'a str>,
    /// Mailbox of the PO role.
    pub buzon_po: &'a str,
    /// Sender is a system sender.
    pub es_sistema: bool,
    /// Sender can answer (PO, PM line, assistant, or `dev-*`).
    pub responde: bool,
    /// Sender is a PM mailbox.
    pub remitente_es_pm: bool,
    /// Mailbox holding the message is a PM mailbox.
    pub buzon_es_pm: bool,
    /// The message cites a merged PR.
    pub cita_mergeada: bool,
    /// Closed ticket names mentioned in the text.
    pub cerrados_mencionados: bool,
}

/// OBLIGACION-ABIERTA: demands action until an observable output closes it.
#[must_use]
pub fn exigente(
    etiqueta: Option<EtiquetaDueno>,
    remitente: &str,
    texto: &str,
    ctx: &ContextoExigencia<'_>,
) -> bool {
    if ctx.es_sistema || ctx.cita_mergeada {
        return false;
    }
    match etiqueta {
        Some(EtiquetaDueno::Bloqueo) => {
            if !ctx.responde {
                return false;
            }
            if ctx.buzon_es_pm && ctx.remitente_es_pm && !es_pregunta(Some(texto)) {
                return false;
            }
            !ctx.cerrados_mencionados
        }
        Some(EtiquetaDueno::Decision) => ctx.remitente_es_pm && exige(etiqueta, false).is_some(),
        None => {
            let recorte = texto.trim_start().to_lowercase();
            let es_encargo = recorte.starts_with("[encargo]")
                || recorte.starts_with("[decisión]")
                || recorte.starts_with("[decision]");
            es_encargo
                && ctx.buzon_es_pm
                && ctx.asistente.is_some_and(|a| a == remitente)
                && es_pregunta(Some(texto))
        }
    }
}

/// Assistant instruction: carry every unread `[al-dueño]` to the owner now.
#[must_use]
pub fn instruccion(asistente: &str, pm: &str, noleidos: &[(String, String)]) -> Option<String> {
    if pm != asistente {
        return None;
    }
    let preguntas: Vec<String> = noleidos
        .iter()
        .filter(|(_, texto)| es_al_dueno(texto))
        .map(|(id, texto)| format!("{id}: {texto}"))
        .collect();
    if preguntas.is_empty() {
        return None;
    }
    Some(format!(
        "asistente: lleva esta pregunta al dueño ahora por el canal directo de tu harness \
         (notificación al teléfono), con el M-NNN y las opciones: {}",
        preguntas.join("; ")
    ))
}

/// Case-insensitive `[al-dueño]` mark.
#[must_use]
pub fn es_al_dueno(texto: &str) -> bool {
    let lower = texto.to_lowercase().replace('ñ', "n");
    lower.contains("[al-dueno]")
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn etiqueta_solo_el_prefijo() {
        assert_eq!(etiqueta_dueno("[bloqueo] x"), Some(EtiquetaDueno::Bloqueo));
        assert_eq!(
            etiqueta_dueno("[decisión-dueño] x"),
            Some(EtiquetaDueno::Decision)
        );
        assert_eq!(etiqueta_dueno("cita [bloqueo] x"), None);
        assert_eq!(clase_dueno(None), "encargo");
    }

    #[test]
    fn pregunta_fuera_de_codigo() {
        assert!(es_pregunta(Some("¿puedes firmarlo?")));
        assert!(!es_pregunta(Some("`git status ??` sin cambios")));
        assert!(!es_pregunta(Some("\"¿seguro?\" citado")));
        assert!(es_pregunta(Some("dime cuál eliges")));
    }

    #[test]
    fn decision_del_asistente_cierra() {
        assert_eq!(exige(Some(EtiquetaDueno::Decision), true), None);
        assert_eq!(
            exige(Some(EtiquetaDueno::Decision), false),
            Some(EtiquetaDueno::Decision)
        );
    }
}
