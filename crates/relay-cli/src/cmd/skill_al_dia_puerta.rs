//! Puerta y sincronizacion de la skill instalada (PY-CUT-SWEEP-R3).
//!
//! Partido de `skill_al_dia.rs` (tope 400/archivo): decidir el destino,
//! verificar la puerta de capa 2 y avanzar la skill con fetch mas gate.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::skill_al_dia::{
    casa, git, held, merge_locked, real, skill_dir, snapshot, unset, Snapshot, Verdict, CLONE_LOCK,
    EXPECTED_BRANCH, LOCK_WAIT_SECS, STUCK_TEMPLATE,
};
use crate::skill_al_dia_avisos::{announce_updated, gestion_of, warn_blocked};
use crate::skill_al_dia_publicar::{advance_skill, binary_mark, note_cost, recompile};

/// `<git-dir>/skill_al_dia.lock`; `None` when the git dir won't resolve.
fn lock_path(skill: &str) -> Option<PathBuf> {
    let gitdir = git(skill, &["rev-parse", "--git-dir"]).ok()?;
    if gitdir.is_empty() {
        return None;
    }
    let dir = Path::new(&gitdir);
    let abs = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        Path::new(skill).join(dir)
    };
    Some(abs.join(CLONE_LOCK))
}

/// Non-blocking clone lock; `Some` means the caller holds it.
fn try_lock(skill: &str) -> Option<std::fs::File> {
    let path = lock_path(skill)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

/// Blocking clone lock, bounded like the Python fetch timeout.
fn take_lock(skill: &str) -> Option<std::fs::File> {
    let deadline = SystemTime::now() + std::time::Duration::from_secs(LOCK_WAIT_SECS);
    loop {
        if let Some(held) = try_lock(skill) {
            return Some(held);
        }
        lock_path(skill)?;
        if SystemTime::now() > deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Registered repo authorizing self-hosted mode or sharing the skill remote.
fn source_project(skill: &str) -> Option<String> {
    let registro = relay_config::leer_registro(&casa().join("proyectos.toml")).ok()?;
    let repos: Vec<String> = registro.lista().iter().map(|e| e.repo.clone()).collect();
    let hosted = std::env::var("SCRUM_SELF_HOSTED").unwrap_or_default();
    for repo in &repos {
        if self_hosted(repo, &hosted) {
            return Some(repo.clone());
        }
    }
    let url = git(skill, &["config", "--get", "remote.origin.url"]).ok()?;
    if url.is_empty() {
        return None;
    }
    repos.into_iter().find(|repo| {
        git(repo, &["config", "--get", "remote.origin.url"])
            .map(|u| u == url)
            .unwrap_or(false)
    })
}

/// Only the launcher local configuration authorizes self-hosted mode.
fn self_hosted(project: &str, raw: &str) -> bool {
    let expected = real(Path::new(project)).to_string_lossy().into_owned();
    raw.split(':').any(|part| {
        let token = part.trim().trim_matches(|c| c == '"' || c == '\'');
        if token.is_empty()
            || matches!(
                token.to_lowercase().as_str(),
                "true" | "false" | "1" | "0" | "si" | "sí" | "no"
            )
        {
            return false;
        }
        let expanded = if let Some(rest) = token.strip_prefix("~/") {
            Path::new(&std::env::var("HOME").unwrap_or_default()).join(rest)
        } else {
            PathBuf::from(token)
        };
        real(&expanded).to_string_lossy() == expected
    })
}

/// Rows of the project in `gates.jsonl`, each tagged with its gestion like
/// `gate.runner._filas_gate` (the only other reader).
fn gate_rows(project: &str) -> Vec<serde_json::Value> {
    let name = Path::new(project)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let gestion = gestion_of(Path::new(project));
    let path = gestion.join(".sesiones/gates.jsonl");
    std::fs::read_to_string(&path)
        .map(|text| {
            text.lines()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .filter(|f| f.get("proyecto").and_then(|p| p.as_str()) == Some(name))
                .map(|mut f| {
                    if let Some(obj) = f.as_object_mut() {
                        obj.insert(
                            "gestion".to_string(),
                            serde_json::Value::String(gestion.to_string_lossy().into_owned()),
                        );
                    }
                    f
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `(sha to advance to, held sha or None, hold notice)`. P1 without a readable book.
fn destination(skill: &str, foto: &Snapshot, force: bool) -> (String, Option<String>, String) {
    let mut chain: Vec<String> = Vec::new();
    let mut rows: Vec<serde_json::Value> = Vec::new();
    if !force {
        if let Some(project) = source_project(skill) {
            chain = git(
                skill,
                &[
                    "rev-list",
                    "--first-parent",
                    &format!("{}..{}", foto.head, foto.remote),
                ],
            )
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default();
            if !chain.is_empty() {
                rows = gate_rows(&project);
            }
        }
    }
    let answer = relay_dist::skill::atender(&serde_json::json!({
        "op": "skill.destino",
        "head": foto.head,
        "remoto": foto.remote,
        "forzar": force,
        "cadena": chain,
        "filas": rows,
    }))
    .unwrap_or(serde_json::Value::Null);
    (
        answer
            .get("destino")
            .and_then(|d| d.as_str())
            .unwrap_or("")
            .to_string(),
        answer
            .get("retenida")
            .and_then(|r| r.as_str())
            .map(str::to_string),
        answer
            .get("mensaje")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string(),
    )
}

/// Gate body; `held` means the caller owns the clone lock already.
fn verify_inner(skill: &str, mailbox: Option<&str>, force: bool) -> Verdict {
    let foto = match snapshot(skill) {
        Ok(f) => f,
        Err(_) => {
            return unset();
        }
    };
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

/// Single advance point of the installed skill: fetch + gate.
pub fn synchronize(
    skill: Option<&str>,
    mailbox: Option<&str>,
    force: bool,
    consumer: bool,
    started_ms: Option<f64>,
) -> Verdict {
    let skill = match skill.map(str::to_string).or_else(|| skill_dir().ok()) {
        Some(s) => s,
        None => {
            return unset();
        }
    };
    let root = if consumer {
        mailbox.map(str::to_string)
    } else {
        None
    };
    if consumer && merge_locked() {
        let verdict = unset();
        note_cost(root.as_deref(), started_ms, "omitido: merge en curso");
        return verdict;
    }
    // The lock is already held: the gate below must not take it again.
    let _held = take_lock(&skill);
    if let Err(detail) = git(&skill, &["fetch", "origin", EXPECTED_BRANCH]) {
        let message = format!("skill sin sincronizar: fetch de origin/main falló ({detail})");
        note_cost(root.as_deref(), started_ms, &message);
        return Verdict {
            rejection: Some(message),
            cost: "al día".to_string(),
            row_set: false,
        };
    }
    let verdict = verify_inner(&skill, mailbox, force);
    if consumer {
        note_cost(
            root.as_deref(),
            started_ms,
            verdict.rejection.as_deref().unwrap_or(&verdict.cost),
        );
    }
    verdict
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn self_hosted_matches_resolved_paths() {
        let dir = std::env::temp_dir();
        let raw = dir.to_string_lossy().into_owned();
        assert!(self_hosted(&raw, &raw));
        assert!(!self_hosted(&raw, ""));
        assert!(!self_hosted(&raw, "true"));
    }
}
