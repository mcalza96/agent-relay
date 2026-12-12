//! A reminder whose fact already resolved is never sent (RUST-31).
//!
//! `referencia_de` is the only query: it takes the reference the message
//! already carries and returns it. Evidence comes from injected provider
//! outputs (PR state, ancestor check, ticket state), so this module stays
//! pure: the `notice` handler reads the network and the disk.

use std::collections::HashMap;

/// Evidence that the fact already resolved, or `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidencia(pub String);

/// A structured PR reference found in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Referencia {
    /// `[pr:repo#num@sha]` or `repo#num`, with optional sha.
    Pr {
        repo: String,
        num: u64,
        sha: Option<String>,
    },
    /// `sha|head|commit <sha>`.
    Sha { sha: String },
    /// `XX-123` ticket.
    Ticket { ticket: String },
}

/// The first consultable reference in the text, or `None` (fail-open).
#[must_use]
pub fn referencia_de(texto: Option<&str>) -> Option<Referencia> {
    let texto = texto.unwrap_or("");
    if texto.is_empty() {
        return None;
    }
    if let Some(inicio) = texto.find("[pr:") {
        let resto = &texto[inicio + 4..];
        if let Some(fin) = resto.find(']') {
            let dentro = &resto[..fin];
            let (repo_num, sha) = match dentro.rsplit_once('@') {
                Some((izq, sha)) if es_sha(sha) => (izq, Some(sha.to_string())),
                _ => (dentro, None),
            };
            if let Some((repo, num)) = repo_num.rsplit_once('#') {
                if !repo.is_empty() {
                    if let Ok(num) = num.parse::<u64>() {
                        if num > 0 {
                            return Some(Referencia::Pr {
                                repo: repo.to_string(),
                                num,
                                sha,
                            });
                        }
                    }
                }
            }
        }
    }
    if let Some(corta) = referencia_corta(texto) {
        return Some(corta);
    }
    if let Some(sha) = sha_etiquetado(texto) {
        return Some(Referencia::Sha { sha });
    }
    ticket(texto).map(|ticket| Referencia::Ticket { ticket })
}

fn es_sha(valor: &str) -> bool {
    (7..=40).contains(&valor.len()) && valor.bytes().all(|b| b.is_ascii_hexdigit())
}

fn referencia_corta(texto: &str) -> Option<Referencia> {
    for (i, _) in texto.char_indices() {
        let resto = &texto[i..];
        let repo: String = resto
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.' || *c == '-')
            .collect();
        if repo.is_empty() || !resto[repo.len()..].starts_with('#') {
            continue;
        }
        let num: String = resto[repo.len() + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(num) = num.parse::<u64>() {
            if num > 0 && !repo.is_empty() {
                let antes = texto[..i].chars().next_back();
                if antes.is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-') {
                    return Some(Referencia::Pr {
                        repo,
                        num,
                        sha: None,
                    });
                }
            }
        }
    }
    None
}

fn sha_etiquetado(texto: &str) -> Option<String> {
    for palabra in ["sha ", "head ", "commit "] {
        let mut resto = texto;
        while let Some(pos) = minusculas(resto).find(palabra) {
            let desde = pos + palabra.len();
            let sha: String = resto[desde..]
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            if es_sha(&sha) {
                return Some(sha);
            }
            resto = &resto[desde.max(1)..];
        }
    }
    None
}

fn minusculas(texto: &str) -> String {
    texto.to_lowercase()
}

fn ticket(texto: &str) -> Option<String> {
    let mut resto = texto;
    while let Some(pos) = resto.find('-') {
        let izq: String = resto[..pos]
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let der: String = resto[pos + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if izq.len() >= 2
            && izq
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && izq.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && !der.is_empty()
        {
            return Some(format!("{izq}-{der}"));
        }
        resto = &resto[pos + 1..];
    }
    None
}

/// PR evidence: merged/closed wins; an open PR only closes on an sha in main.
#[must_use]
pub fn evidencia_pr(repo: &str, num: u64, sha: Option<&str>, estado_pr: &str) -> Option<Evidencia> {
    match estado_pr {
        "merged" | "closed" => Some(Evidencia(format!("PR {repo}#{num} {estado_pr}"))),
        _ => sha.and_then(|s| {
            if s.is_empty() {
                None
            } else {
                Some(Evidencia(format!("sha {s} en origin/main de {repo}")))
            }
        }),
    }
}

/// Ticket evidence from the STATUS row state.
#[must_use]
pub fn evidencia_ticket(ticket: &str, estado: &str) -> Option<Evidencia> {
    match estado {
        "closed" | "dropped" => Some(Evidencia(format!("ticket {ticket} {estado}"))),
        _ => None,
    }
}

/// Structured in-progress key: only a structured reference counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaveCurso {
    pub repo: String,
    pub num: u64,
    pub sha: Option<String>,
}

/// Extracts the in-progress key; a bare number or prose ticket never counts.
#[must_use]
pub fn clave_en_curso(referencia: Option<&Referencia>) -> Option<ClaveCurso> {
    match referencia {
        Some(Referencia::Pr { repo, num, sha }) => Some(ClaveCurso {
            repo: repo.clone(),
            num: *num,
            sha: sha.clone(),
        }),
        _ => None,
    }
}

/// In-progress evidence over caller-provided facts.
///
/// `posteriores` are `(mailbox, id, text)` of `[encargo]` rows after `desde`;
/// `mids_en_curso` are index keys `(mid, mailbox)` pointing at one;
/// `devoluciones` are `(pid, pm, viva)` of returned receipts on this sha.
#[must_use]
pub fn hecho_en_curso(
    referencia: Option<&Referencia>,
    posteriores: &[(String, String, String)],
    mids_en_curso: &[(String, String)],
    devoluciones: &[(String, String, bool)],
) -> Option<Evidencia> {
    let clave = clave_en_curso(referencia)?;
    let objeto = format!("{}#{}", clave.repo, clave.num);
    let head = clave.sha.clone().unwrap_or_default();
    for (buzon, id, _) in posteriores {
        if mids_en_curso.iter().any(|(mid, b)| mid == id && b == buzon) {
            return Some(Evidencia(format!(
                "compromiso en curso {buzon} {id} para {objeto}@{head}"
            )));
        }
    }
    if !head.is_empty() {
        let marca = format!("[pr:{objeto}@{head}]");
        for (buzon, id, texto) in posteriores {
            if texto.contains(&marca) {
                return Some(Evidencia(format!(
                    "compromiso en curso {buzon} {id} con {marca}"
                )));
            }
        }
    }
    for (pid, pm, viva) in devoluciones {
        if *viva {
            return Some(Evidencia(format!(
                "devolución vigente {pid} de {pm} en {objeto}@{head}"
            )));
        }
    }
    None
}

/// One reminder input row.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Par {
    pub buzon: String,
    pub id: String,
    pub texto: String,
}

/// `(vigentes, resueltos)` over reminder rows.
///
/// `consultar` maps a reference to its resolution evidence; `en_curso`
/// maps it to in-progress evidence. Both fail-open to `None` on doubt.
pub fn revisar<F, G>(pares: &[Par], consultar: F, en_curso: G) -> (Vec<Par>, Vec<(Par, Evidencia)>)
where
    F: Fn(Option<&Referencia>) -> Option<Evidencia>,
    G: Fn(Option<&Referencia>) -> Option<Evidencia>,
{
    let mut vigentes = Vec::new();
    let mut resueltos = Vec::new();
    for par in pares {
        let referencia = referencia_de(Some(&par.texto));
        let evidencia = consultar(referencia.as_ref()).or_else(|| en_curso(referencia.as_ref()));
        match evidencia {
            Some(evidencia) => resueltos.push((par.clone(), evidencia)),
            None => vigentes.push(par.clone()),
        }
    }
    (vigentes, resueltos)
}

/// Memo of PR states within one pass: a single query per PR.
pub type MemoPr = HashMap<(String, u64), String>;

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn referencia_primera_consultable() {
        assert_eq!(
            referencia_de(Some("[pr:owner/repo#12@abc1234] listo")),
            Some(Referencia::Pr {
                repo: "owner/repo".to_string(),
                num: 12,
                sha: Some("abc1234".to_string()),
            })
        );
        assert_eq!(
            referencia_de(Some("mira repo#7 por favor")),
            Some(Referencia::Pr {
                repo: "repo".to_string(),
                num: 7,
                sha: None,
            })
        );
        assert_eq!(referencia_de(Some("sin referencia")), None);
        assert_eq!(referencia_de(None), None);
    }

    #[test]
    fn revisar_separa_vigentes() {
        let pares = vec![
            Par {
                buzon: "PM-x".to_string(),
                id: "M-1".to_string(),
                texto: "mira repo#7".to_string(),
            },
            Par {
                buzon: "PM-x".to_string(),
                id: "M-2".to_string(),
                texto: "hola".to_string(),
            },
        ];
        let (vigentes, resueltos) = revisar(
            &pares,
            |referencia| referencia.map(|_| Evidencia("PR repo#7 merged".to_string())),
            |_| None,
        );
        assert_eq!(vigentes.len(), 1);
        assert_eq!(resueltos.len(), 1);
    }

    #[test]
    fn curso_solo_clave_estructurada() {
        assert_eq!(clave_en_curso(None), None);
        assert_eq!(clave_en_curso(referencia_de(Some("hola")).as_ref()), None);
    }
}
