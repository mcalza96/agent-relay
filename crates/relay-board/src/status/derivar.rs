//! The single state computation, from receipts and `origin/main`.
#![forbid(unsafe_code)]

use super::{estado_de, motivo_base};

/// One delivery receipt as the derivator sees it.
#[derive(Debug, Clone, Default)]
pub struct Entrega {
    /// The receipt's commit is an ancestor of `origin/main`.
    pub en_main: bool,
    /// The receipt registers an open PR.
    pub tiene_pr: bool,
    /// The review verdict (`devuelve`, `ok`, …), if any.
    pub revision_veredicto: Option<String>,
    /// The commit the review ruled on, if any.
    pub revision_commit: Option<String>,
    /// The delivered commit, if any.
    pub commit: Option<String>,
}

/// The `returned` derivation of one receipt (`deriva_returned`).
#[must_use]
pub fn deriva_returned(entrega: &Entrega) -> bool {
    if entrega.en_main {
        return false;
    }
    let vigente = entrega
        .revision_commit
        .as_deref()
        .zip(entrega.commit.as_deref())
        .is_some_and(|(rev, commit)| !commit.is_empty() && rev == commit);
    entrega.revision_veredicto.as_deref() == Some("devuelve") && vigente
}

/// A launch record as the derivator sees it.
#[derive(Debug, Clone, Default)]
pub struct Lanzamiento {
    pub ticket: String,
    pub ts: String,
}

/// The `AAAA-MM-DD` head of a launch `ts`, if any (`_fecha_iso`).
#[must_use]
pub fn fecha_iso(ts: &str) -> Option<String> {
    // `re.match(r"(\d{4}-\d{2}-\d{2})(?!\d)", valor.strip())`.
    let ts = ts.trim();
    let fecha = ts.get(..10)?;
    if fecha.len() == 10
        && fecha.as_bytes()[4] == b'-'
        && fecha.as_bytes()[7] == b'-'
        && fecha[..4].chars().all(|c| c.is_ascii_digit())
        && fecha[5..7].chars().all(|c| c.is_ascii_digit())
        && fecha[8..10].chars().all(|c| c.is_ascii_digit())
        && ts.as_bytes().get(10).is_none_or(|c| !c.is_ascii_digit())
    {
        Some(fecha.to_string())
    } else {
        None
    }
}

/// A launch after the `returned AAAA-MM-DD` mark of the cell.
#[must_use]
pub fn pedido_posterior(celda: &str, ticket: &str, lanzamientos: &[Lanzamiento]) -> bool {
    let Some(fecha_marca) = marca_returned_fecha(celda) else {
        return false;
    };
    lanzamientos.iter().any(|e| {
        e.ticket == ticket
            && fecha_iso(&e.ts).is_some_and(|fecha| fecha.as_str() > fecha_marca.as_str())
    })
}

/// The date of a `returned AAAA-MM-DD` cell mark (`FECHA_MARCA_RE`).
#[must_use]
fn es_palabra(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

pub fn marca_returned_fecha(celda: &str) -> Option<String> {
    // `re.compile(r"\breturned\s+(\d{4}-\d{2}-\d{2})(?!\d)")`: the
    // pattern is case-sensitive, unlike the exception citations.
    let chars: Vec<char> = celda.chars().collect();
    let mut i = 0;
    while i + 8 < chars.len() {
        if chars[i..].starts_with(&['r', 'e', 't', 'u', 'r', 'n', 'e', 'd'])
            && (i == 0 || !es_palabra(chars[i - 1]))
        {
            let mut j = i + 8;
            while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                j += 1;
            }
            let fecha: String = chars[j..].iter().collect();
            if let Some(corte) = fecha.get(..10) {
                if corte.len() == 10
                    && corte.as_bytes()[4] == b'-'
                    && corte.as_bytes()[7] == b'-'
                    && corte
                        .chars()
                        .enumerate()
                        .all(|(n, c)| n == 4 || n == 7 || c.is_ascii_digit())
                    && fecha.chars().nth(10).is_none_or(|c| !c.is_ascii_digit())
                {
                    return Some(corte.to_string());
                }
            }
        }
        i += 1;
    }
    None
}

/// Facts the derivator needs; IO (receipts, git, forge) stays in the bridge.
#[derive(Debug, Clone, Default)]
pub struct Hechos {
    /// Full current cell text (the written state parses out of it).
    pub celda: String,
    /// Deliveries of the ticket, oldest first.
    pub entregas: Vec<Entrega>,
    /// Whether a live launch of the ticket exists.
    pub hay_vivos: bool,
    /// Launch records for the `returned` expiry check.
    pub lanzamientos: Vec<Lanzamiento>,
    /// Declared `## Partes` count.
    pub n_declaradas: usize,
    /// `cierra_trailer.cerrado`; `None` means not gathered yet.
    pub trailer_cerrado: Option<bool>,
    /// `cierre_pr.cerrado`; `None` means not gathered yet.
    pub pr_cerrado: Option<bool>,
    /// `cierre_pr.razon` (e.g. `PR mergeada #42`); used only when a merged
    /// PR closes the row, so the report line keeps the PR number.
    pub pr_motivo: Option<String>,
}

/// What the derivator answers: a state, or the facts it still needs.
#[derive(Debug, PartialEq, Eq)]
pub struct Derivado {
    /// The written state (`estado_de`), if the cell parses.
    pub escrito: Option<String>,
    /// The derived state; `None` while `falta_cierre` asks for more facts.
    pub derivado: Option<String>,
    /// Reason template of the derived state, if any.
    pub motivo: Option<String>,
    /// The bridge must gather the trailer/recorded-close facts and ask again.
    pub falta_cierre: bool,
}

fn decidido(escrito: Option<String>, derivado: &str) -> Derivado {
    Derivado {
        motivo: motivo_base(derivado).map(str::to_string),
        derivado: Some(derivado.to_string()),
        escrito,
        falta_cierre: false,
    }
}

/// The single state computation, from receipts and `origin/main`.
#[must_use]
pub fn derivar(ticket: &str, hechos: &Hechos) -> Derivado {
    let escrito = estado_de(&hechos.celda);
    if let Some(estado) = escrito.as_deref() {
        if estado == "deferred" || estado == "dropped" {
            let estado = estado.to_string();
            return Derivado {
                motivo: Some("decisión a mano".to_string()),
                derivado: Some(estado),
                escrito,
                falta_cierre: false,
            };
        }
    }
    if escrito.as_deref() == Some("returned")
        && !hechos.entregas.iter().any(|e| e.en_main)
        && !pedido_posterior(&hechos.celda, ticket, &hechos.lanzamientos)
    {
        return decidido(escrito, "returned");
    }
    if hechos.hay_vivos {
        return decidido(escrito, "in progress");
    }
    if let Some(vigente) = hechos.entregas.last() {
        if deriva_returned(vigente) {
            return decidido(escrito, "returned");
        }
        if !vigente.en_main && !vigente.tiene_pr {
            return decidido(escrito, "in progress");
        }
        if !vigente.en_main && vigente.tiene_pr {
            return decidido(escrito, "reported");
        }
        if vigente.en_main && hechos.entregas.len() >= hechos.n_declaradas.max(1) {
            return decidido(escrito, "closed");
        }
    }
    match (hechos.trailer_cerrado, hechos.pr_cerrado) {
        (Some(true), _) | (_, Some(true)) => {
            // A merged-PR close keeps its number: the caller gathers it
            // (`cierre_pr.razon`) and the derivator reports it verbatim.
            if hechos.pr_cerrado == Some(true) {
                if let Some(motivo) = hechos.pr_motivo.as_deref() {
                    return Derivado {
                        motivo: Some(motivo.to_string()),
                        derivado: Some("closed".to_string()),
                        escrito,
                        falta_cierre: false,
                    };
                }
            }
            decidido(escrito, "closed")
        }
        (Some(false), Some(false)) => {
            // Migration grace: with no receipt and no live launch, a written
            // `closed` or `reported` stands (its receipts may be archived).
            if hechos.entregas.is_empty()
                && !hechos.hay_vivos
                && matches!(escrito.as_deref(), Some("closed" | "reported"))
            {
                let estado = escrito.clone().unwrap_or_default();
                return decidido(escrito, &estado);
            }
            decidido(escrito, "pending")
        }
        // The forge and trailer facts need gathering; the bridge asks again.
        _ => Derivado {
            escrito,
            derivado: None,
            motivo: None,
            falta_cierre: true,
        },
    }
}

/// The next declared part, whether the previous one is in main, and its deps.
#[must_use]
pub fn siguiente_parte(
    declaradas: &[(String, Vec<String>)],
    n_entregas: usize,
    anterior_en_main: bool,
) -> (Option<String>, bool, Vec<String>) {
    if declaradas.is_empty() || n_entregas >= declaradas.len() {
        return (None, true, Vec::new());
    }
    let (nombre, deps) = &declaradas[n_entregas];
    (Some(nombre.clone()), anterior_en_main, deps.clone())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod pruebas {
    use super::*;

    fn cerrada_por_pr(motivo: &str, n_declaradas: usize) -> Hechos {
        Hechos {
            celda: "pending".to_string(),
            n_declaradas,
            trailer_cerrado: Some(false),
            pr_cerrado: Some(true),
            pr_motivo: Some(motivo.to_string()),
            ..Hechos::default()
        }
    }

    #[test]
    fn merged_pr_closes_without_trailer_or_receipt() {
        // Python: test_pr_mergeada_cierra_sin_trailer_ni_recibo (no receipts,
        // no trailer, PR #42 merged into main closes with its number).
        let r = derivar("MOTOR-X", &cerrada_por_pr("PR mergeada #42", 0));
        assert!(!r.falta_cierre);
        assert_eq!(r.derivado.as_deref(), Some("closed"));
        assert_eq!(r.motivo.as_deref(), Some("PR mergeada #42"));
    }

    #[test]
    fn merged_pr_closes_final_mark_with_declared_parts() {
        // Python: test_partes_declaradas_cierra_con_marca_final (two declared
        // parts, no deliveries yet, the final-mark PR #62 still closes).
        let r = derivar("MOTOR-X", &cerrada_por_pr("PR mergeada #62", 2));
        assert!(!r.falta_cierre);
        assert_eq!(r.derivado.as_deref(), Some("closed"));
        assert_eq!(r.motivo.as_deref(), Some("PR mergeada #62"));
        // Same facts without the merged PR: the row stays pending.
        let espera = Hechos {
            pr_cerrado: Some(false),
            pr_motivo: None,
            ..cerrada_por_pr("PR mergeada #62", 2)
        };
        let r = derivar("MOTOR-X", &espera);
        assert!(!r.falta_cierre);
        assert_eq!(r.derivado.as_deref(), Some("pending"));
    }
}
