//! Freshness of the installed skill (RUST-56): compare, decide, announce.
//!
//! A process reading the skill while it installs sees the old tree complete
//! or the new one complete, never a mix: the staged tree publishes through
//! `<skill>.nuevo` with one rename ([`snapshot::publicar`]). The gate
//! children keep running on their snapshot either way.
//!
//! Decisions live here; the Python bridge gathers the git state and performs
//! the effects (fetch, merge, mailbox sends). Building, signing and
//! publishing the binary run here too (`skill.publish_binary`); freshness
//! is what the installed binary declares (`--build-head`), never a file.
//! User-facing strings stay in Spanish, like the Python
//! they replace (PLAN 6.0: daily operation runs in Spanish, the public
//! surface in English); the signing flow added in RUST-FIRMA-ESTABLE speaks
//! English.

use serde_json::{json, Value};

/// Remote ref the installed skill follows.
pub const REMOTE_REF: &str = "refs/remotes/origin/main";

/// Branch the installed skill is expected to sit on.
pub const EXPECTED_BRANCH: &str = "main";

/// Git state gathered by the bridge (one `rev-parse` batch, no decisions).
#[derive(Debug, Clone, Default)]
pub struct Foto {
    /// Current `HEAD` of the installed skill.
    pub head: String,
    /// `refs/remotes/origin/main` after the last fetch.
    pub remoto: String,
    /// Abbreviated current branch (`HEAD` when detached).
    pub rama: String,
    /// `git status --porcelain` came back empty.
    pub limpio: bool,
    /// `rev-list --count head..remoto`.
    pub atras: u64,
    /// `rev-list --count remoto..head`.
    pub adelante: u64,
    /// Local `main`, when it resolves (the invoker may sit on a dev branch).
    pub esperado: Option<String>,
}

/// Why the skill cannot advance (same words as the Python it replaces).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Causa {
    /// Uncommitted or untracked changes in the installed skill.
    CambiosLocales,
    /// The checkout sits on another branch.
    OtraRama(String),
    /// Local and remote histories diverged.
    Divergencia,
    /// The advance itself failed (merge, compile or publish detail).
    NoAvanza(String),
}

impl Causa {
    /// Short cause for the cost row (`bloqueado: <causa>`).
    #[must_use]
    pub fn corta(&self) -> String {
        match self {
            Causa::CambiosLocales => "cambios locales".to_string(),
            Causa::OtraRama(rama) => format!("otra rama {rama}"),
            Causa::Divergencia => "divergencia".to_string(),
            Causa::NoAvanza(detalle) => format!("no se pudo avanzar: {detalle}"),
        }
    }

    /// Full rejection line the bridge prints and mails to the PO.
    #[must_use]
    pub fn mensaje(&self, atras: u64) -> String {
        format!(
            "[bloqueo] skill atrasada en {atras} commits y no se puede avanzar: {}",
            self.corta()
        )
    }
}

/// What the bridge must do with the installed skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to do; `recompilar` flags a stale binary on a fresh head.
    AlDia {
        /// The head the binary declares differs from `HEAD` (or it
        /// declares none): recompile in place.
        recompilar: bool,
    },
    /// Advance to the destination the bridge resolves.
    Avanzar,
    /// Reject with a message; the bridge warns the PO once per sha.
    Rechazo(Causa),
    /// Binary mode or an uncomparable checkout: proceed silently.
    Silencio,
}

/// Classifies the gathered state (mirrors `skill_sync.verificar`).
///
/// `marca` is the head the installed binary declares (`--build-head`,
/// `None` for an old binary or after a manual pull): a mismatch on an
/// otherwise current checkout recompiles in place instead of rejecting.
#[must_use]
pub fn decidir(foto: &Foto, marca: Option<&str>) -> Decision {
    if foto.atras == 0 {
        return Decision::AlDia {
            recompilar: marca != Some(foto.head.as_str()),
        };
    }
    if foto.rama != EXPECTED_BRANCH && foto.esperado.as_deref() == Some(foto.remoto.as_str()) {
        return Decision::AlDia { recompilar: false };
    }
    if foto.rama != EXPECTED_BRANCH {
        let rama = if foto.rama == "HEAD" {
            "detached HEAD".to_string()
        } else {
            foto.rama.clone()
        };
        return Decision::Rechazo(Causa::OtraRama(rama));
    }
    if !foto.limpio {
        return Decision::Rechazo(Causa::CambiosLocales);
    }
    if foto.adelante > 0 {
        return Decision::Rechazo(Causa::Divergencia);
    }
    Decision::Avanzar
}

/// Layer-3 notice listing the `.md` files a version bump touches.
///
/// Empty without `.md` changes: a text-less advance wakes nobody.
#[must_use]
pub fn texto_actualizada(sha: &str, mds: &[String]) -> String {
    let resto: Vec<&str> = mds
        .iter()
        .map(String::as_str)
        .filter(|m| *m != "SKILL.md")
        .collect();
    if !resto.is_empty() {
        return format!(
            "[aviso] skill actualizada a {sha}: relee SKILL.md y {}",
            resto.join(", ")
        );
    }
    if mds.iter().any(|m| m == "SKILL.md") {
        return format!("[aviso] skill actualizada a {sha}: relee SKILL.md");
    }
    String::new()
}

/// `.md` files changed between two versions, ordered and deduplicated.
#[must_use]
pub fn md_cambiados(diff: &str) -> Vec<String> {
    let mut vistos = std::collections::BTreeSet::new();
    for linea in diff.lines() {
        let nombre = linea.trim();
        if !nombre.is_empty() && nombre.ends_with(".md") {
            vistos.insert(nombre.to_string());
        }
    }
    vistos.into_iter().collect()
}

/// Whether the gate book carries a `mergear` verdict for `sha` (P2).
///
/// The `mergear-total ... ok` row over the same (ticket, pr) lets a head
/// with inherited reds through; a bare `mergear ... ok` row is the verdict
/// on books without a total row. A direct merge with no row never counts.
#[must_use]
pub fn merge_ok(filas: &[Value], sha: &str) -> bool {
    let propias: Vec<&Value> = filas
        .iter()
        .filter(|f| {
            f.get("sha").and_then(Value::as_str) == Some(sha)
                && f.get("etapa").and_then(Value::as_str) == Some("mergear")
        })
        .collect();
    if propias.is_empty() {
        return false;
    }
    if propias
        .iter()
        .any(|f| f.get("resultado").and_then(Value::as_str) == Some("ok"))
    {
        return true;
    }
    let totales: std::collections::HashSet<(String, String)> = filas
        .iter()
        .filter(|f| {
            f.get("etapa").and_then(Value::as_str) == Some("mergear-total")
                && f.get("resultado").and_then(Value::as_str) == Some("ok")
                && (f.get("ticket").is_some() || f.get("pr").is_some())
        })
        .map(|f| {
            (
                f.get("ticket").map(|v| v.to_string()).unwrap_or_default(),
                f.get("pr").map(|v| v.to_string()).unwrap_or_default(),
            )
        })
        .collect();
    propias.iter().any(|f| {
        totales.contains(&(
            f.get("ticket").map(|v| v.to_string()).unwrap_or_default(),
            f.get("pr").map(|v| v.to_string()).unwrap_or_default(),
        ))
    })
}

/// Where the skill advances (P2): the newest first-parent tree with a green
/// `mergear` verdict, `refs/remotes/origin/main` under `--forzar` or without
/// a source project. `retenida` carries the held sha when main runs ahead.
#[must_use]
pub fn destino(
    head: &str,
    remoto: &str,
    forzar: bool,
    cadena: &[String],
    filas: &[Value],
) -> (String, Option<String>) {
    if forzar || cadena.is_empty() {
        return (remoto.to_string(), None);
    }
    for sha in cadena {
        if merge_ok(filas, sha) {
            let retenida = if sha == remoto {
                None
            } else {
                Some(sha.clone())
            };
            return (sha.clone(), retenida);
        }
    }
    (head.to_string(), Some(head.to_string()))
}

/// Hold notice: main runs ahead without a gate verdict.
#[must_use]
pub fn mensaje_retenida(retenida: &str, remoto: &str) -> String {
    format!(
        "skill retenida en {}: main {} sin veredicto de `mergear`; \
         `relay skill_al_dia --forzar` o el próximo `mergear` la instalan",
        &retenida[..retenida.len().min(12)],
        &remoto[..remoto.len().min(12)],
    )
}

/// A stale binary on a fresh head warns the PO once per head.
#[must_use]
pub fn mensaje_binario_viejo(detalle: &str) -> String {
    let primera = detalle.lines().next().unwrap_or("falló");
    let primera = if primera.trim().is_empty() {
        "falló"
    } else {
        primera.trim()
    };
    format!("binario de la skill viejo: {primera}")
}

/// Reads an optional string field from a bridge payload.
pub(crate) fn texto_de(carga: &Value, clave: &str) -> String {
    carga
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Reads the gathered [`Foto`] from a bridge payload.
fn foto_de(carga: &Value) -> Foto {
    let numero = |clave: &str| carga.get(clave).and_then(Value::as_u64).unwrap_or(0);
    Foto {
        head: texto_de(carga, "head"),
        remoto: texto_de(carga, "remoto"),
        rama: texto_de(carga, "rama"),
        limpio: carga.get("limpio").and_then(Value::as_bool).unwrap_or(true),
        atras: numero("atras"),
        adelante: numero("adelante"),
        esperado: carga
            .get("esperado")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

/// Serves one `skill.*` bridge call; `Err` is a usage error for the log.
pub fn atender(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "skill: la carga trae {\"op\": …}".to_string())?;
    match op {
        "skill.decidir" => {
            let foto = foto_de(payload.get("foto").unwrap_or(&Value::Null));
            let marca = payload
                .get("marca")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty());
            let decision = decidir(&foto, marca);
            Ok(match decision {
                Decision::AlDia { recompilar } => {
                    json!({"decision": "al_dia", "recompilar": recompilar})
                }
                Decision::Avanzar => json!({"decision": "avanzar"}),
                Decision::Rechazo(causa) => json!({
                    "decision": "rechazo",
                    "causa": causa.corta(),
                    "mensaje": causa.mensaje(foto.atras),
                }),
                Decision::Silencio => json!({"decision": "silencio"}),
            })
        }
        "skill.destino" => {
            let cadena: Vec<String> = payload
                .get("cadena")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let filas: Vec<Value> = payload
                .get("filas")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let (destino, retenida) = destino(
                &texto_de(payload, "head"),
                &texto_de(payload, "remoto"),
                payload
                    .get("forzar")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                &cadena,
                &filas,
            );
            Ok(json!({
                "destino": destino,
                "retenida": retenida,
                "mensaje": retenida.as_deref().map(|r| mensaje_retenida(r, &texto_de(payload, "remoto"))).unwrap_or_default(),
            }))
        }
        "skill.texto" => {
            let mds: Vec<String> = payload
                .get("mds")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({"texto": texto_actualizada(&texto_de(payload, "sha"), &mds)}))
        }
        "skill.mds" => Ok(json!({"mds": md_cambiados(&texto_de(payload, "diff"))})),
        "skill.binario_viejo" => {
            Ok(json!({"mensaje": mensaje_binario_viejo(&texto_de(payload, "detalle"))}))
        }
        "skill.cambio_ajeno" => {
            let cargados: std::collections::HashSet<String> = payload
                .get("cargados")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let tocados: std::collections::HashSet<String> = payload
                .get("diff")
                .and_then(Value::as_str)
                .map(|d| d.lines().map(str::to_string).collect())
                .unwrap_or_default();
            let ok = payload.get("ok").and_then(Value::as_bool).unwrap_or(false);
            Ok(json!({"ajeno": ok && cargados.intersection(&tocados).next().is_none()}))
        }
        "skill.snapshot" | "skill.publicar" => super::snapshot::atender(payload),
        "skill.publish_binary" => super::firma::atender(payload),
        "skill.vigentes" => super::entradas::atender(payload),
        _ => Err(format!("skill: op desconocida ({op})")),
    }
}
