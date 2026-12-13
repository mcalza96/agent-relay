use std::path::Path;

use super::avisos::{announce_updated, warn_blocked};
use super::origen::destination;
use super::rutas::skill_dir;
use super::sincronizar::{advance_skill, binary_mark, recompile, try_lock};
use relay_git::{Git, GitCli};

/// Short ref the skill follows (`core/main.py REMOTO`).
const REMOTE: &str = "origin/main";

/// Expected local branch (`core/main.py NOMBRE`).
pub(crate) const EXPECTED_BRANCH: &str = "main";

/// Stuck-skill warning, same text as the Python gate.
const STUCK_TEMPLATE: &str =
    "[bloqueo] skill atrasada en {behind} commits y no se puede avanzar: {detail}";

/// Local skill state against the fetched remote (`skill_sync.estado`).
pub(crate) struct Snapshot {
    pub(crate) head: String,
    pub(crate) remote: String,
    pub(crate) branch: String,
    pub(crate) clean: bool,
    pub(crate) behind: u64,
    pub(crate) ahead: u64,
    pub(crate) expected: Option<String>,
}

/// Gate rejection with its cost row label.
pub struct Verdict {
    /// Rejection message, or `None` when the action may proceed.
    pub rejection: Option<String>,
    /// Cost row label (`al día`, `avanzó …`, `bloqueado: …`, …).
    pub cost: String,
    /// Whether the cost row was recorded (`salida["resultado"]` in Python):
    /// only then does the command print `cost`; otherwise it falls back to
    /// `skill al día` like `main()` (`rechazo or salida.get(...) or ...`).
    pub row_set: bool,
}

/// A verdict with its cost row recorded.
fn held(rejection: Option<String>, cost: &str) -> Verdict {
    Verdict {
        rejection,
        cost: cost.to_string(),
        row_set: true,
    }
}

/// A verdict with no row (the command prints `skill al día` without rejection).
pub(crate) fn unset() -> Verdict {
    Verdict {
        rejection: None,
        cost: "al día".to_string(),
        row_set: false,
    }
}

/// Run `git -C skill …`; the trimmed stdout or the first stderr line.
pub(crate) fn git(skill: &str, args: &[&str]) -> Result<String, String> {
    GitCli
        .correr(Path::new(skill), args)
        .map(|s| s.trim().to_string())
        .map_err(|e| {
            e.to_string()
                .lines()
                .next()
                .unwrap_or("falló")
                .trim()
                .to_string()
        })
}

/// Local snapshot; `Err` when the skill cannot be compared.
fn snapshot(skill: &str) -> Result<Snapshot, String> {
    git(skill, &["rev-parse", "--git-dir"]).map_err(|_| format!("no es un clon git: {skill}"))?;
    let remote = git(skill, &["rev-parse", REMOTE])
        .map_err(|_| "sin fetch previo de origin/main".to_string())?;
    let head = git(skill, &["rev-parse", "HEAD"])?;
    let branch = git(skill, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let expected = git(skill, &["rev-parse", "refs/heads/main"]).ok();
    let clean = git(skill, &["status", "--porcelain"]).map(|s| s.is_empty())?;
    let behind: u64 = git(
        skill,
        &["rev-list", "--count", &format!("{head}..{remote}")],
    )?
    .parse()
    .unwrap_or(0);
    let ahead: u64 = git(
        skill,
        &["rev-list", "--count", &format!("{remote}..{head}")],
    )?
    .parse()
    .unwrap_or(0);
    Ok(Snapshot {
        head,
        remote,
        branch,
        clean,
        behind,
        ahead,
        expected,
    })
}

/// Gate body; `held` means the caller owns the clone lock already.
pub(crate) fn verify_inner(skill: &str, mailbox: Option<&str>, force: bool) -> Verdict {
    let foto = match snapshot(skill) {
        Ok(f) => f,
        Err(_) => {
            return unset();
        }
    };
    // BUZON-RELAY-NATIVO step 2: a stored relay argv naming a file that no
    // longer exists (the deleted scripts/relay.py) is fused back to the
    // native binary here, at startup, and said on stderr. Best-effort: it
    // never changes the verdict.
    if let Some(notice) = super::plugin_claude::repair_broken(skill, mailbox) {
        eprintln!("skill_al_dia: {notice}");
    }
    let mark = binary_mark(skill)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut foto_json = serde_json::json!({
        "head": foto.head, "remoto": foto.remote, "rama": foto.branch,
        "limpio": foto.clean, "atras": foto.behind, "adelante": foto.ahead,
    });
    if let Some(esperado) = foto.expected.clone() {
        foto_json["esperado"] = esperado.into();
    }
    let mut payload = serde_json::json!({"op": "skill.decidir", "foto": foto_json});
    if let Some(marca) = mark {
        payload["marca"] = marca.into();
    }
    let answer = relay_dist::skill::atender(&payload).unwrap_or(serde_json::Value::Null);
    match answer
        .get("decision")
        .and_then(|d| d.as_str())
        .unwrap_or("")
    {
        "al_dia" => {
            if answer
                .get("recompilar")
                .and_then(|r| r.as_bool())
                .unwrap_or(false)
            {
                if let Err(detail) = recompile(skill) {
                    let first = detail.lines().next().unwrap_or("falló");
                    let aviso = relay_dist::skill::atender(
                        &serde_json::json!({"op": "skill.binario_viejo", "detalle": first}),
                    )
                    .ok()
                    .and_then(|r| {
                        r.get("mensaje")
                            .and_then(|m| m.as_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| format!("binario de la skill viejo: {first}"));
                    warn_blocked(mailbox, &aviso, Some(&foto.head));
                }
            }
            held(None, "al día")
        }
        "silencio" => held(None, "al día"),
        "rechazo" => {
            let cause = answer.get("causa").and_then(|c| c.as_str()).unwrap_or("");
            let message = answer
                .get("mensaje")
                .and_then(|m| m.as_str())
                .map(str::to_string)
                .unwrap_or_default();
            warn_blocked(mailbox, &message, Some(&foto.remote));
            held(
                if message.is_empty() {
                    None
                } else {
                    Some(message)
                },
                &format!("bloqueado: {cause}"),
            )
        }
        _ => {
            let (destino, retenida, mensaje_retenida) = destination(skill, &foto, force);
            if let Some(held_sha) = retenida.as_deref() {
                warn_blocked(mailbox, &mensaje_retenida, Some(held_sha));
                if destino == foto.head {
                    return held(
                        None,
                        &format!("retenida {}", &held_sha[..held_sha.len().min(12)]),
                    );
                }
            }
            if destino == foto.head {
                return held(None, "al día");
            }
            match advance_skill(
                skill,
                &foto.remote,
                if destino.is_empty() {
                    None
                } else {
                    Some(destino.as_str())
                },
            ) {
                Ok(nuevo) => {
                    let cost = match retenida {
                        Some(h) => format!("retenida {}", &h[..h.len().min(12)]),
                        None => format!("avanzó {}", &nuevo[..nuevo.len().min(12)]),
                    };
                    announce_updated(mailbox, skill, &foto.head, &nuevo);
                    held(None, &cost)
                }
                Err(detail) => {
                    let first = detail.lines().next().unwrap_or("falló");
                    let message = STUCK_TEMPLATE
                        .replace("{behind}", &foto.behind.to_string())
                        .replace("{detail}", &format!("no se pudo avanzar: {first}"));
                    warn_blocked(mailbox, &message, Some(&foto.remote));
                    held(Some(message), "no se pudo avanzar")
                }
            }
        }
    }
}

/// Layer-2 gate (+ layer 3 and reconcile on update). `None` means go.
pub fn verify(skill: Option<&str>, mailbox: Option<&str>, force: bool) -> Verdict {
    let skill = match skill.map(str::to_string).or_else(|| skill_dir().ok()) {
        Some(s) => s,
        None => {
            return unset();
        }
    };
    // Another process is advancing it: go, like the Python gate.
    let _held = match try_lock(&skill) {
        Some(f) => f,
        None => {
            return unset();
        }
    };
    verify_inner(&skill, mailbox, force)
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn stuck_notice_keeps_spanish_spelling() {
        assert!(STUCK_TEMPLATE.contains("[bloqueo] skill atrasada en"));
    }
}
