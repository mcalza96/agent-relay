use std::path::{Path, PathBuf};

use super::avisos::{announce_updated, warn_blocked};
use super::origen::destination;
use super::rutas::skill_dir;
use super::sincronizar::{advance_skill, binary_head, recompile, try_lock};
use relay_git::{Git, GitCli};

/// Short ref the skill follows.
const REMOTE: &str = "origin/main";

/// Expected local branch.
pub(crate) const EXPECTED_BRANCH: &str = "main";

/// Stuck-skill warning.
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
    /// Whether the cost row was recorded: only then does the command print
    /// `cost`; otherwise it falls back to `skill al día`.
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

/// Git dir of the skill checkout without spawning git: `<skill>/.git` is
/// either the dir itself or the pointer file of a linked worktree. `None`
/// keeps the fail-open shape of a `rev-parse --git-dir` that resolves
/// nothing (the gate passes without comparing).
pub(crate) fn dir_git(skill: &str) -> Option<PathBuf> {
    let punto = Path::new(skill).join(".git");
    if punto.is_dir() {
        return Some(punto);
    }
    let texto = std::fs::read_to_string(&punto).ok()?;
    let relativa = texto.strip_prefix("gitdir:")?.trim();
    let ruta = PathBuf::from(relativa);
    let abs = if ruta.is_absolute() {
        ruta
    } else {
        Path::new(skill).join(ruta)
    };
    abs.is_dir().then_some(abs)
}

/// Current branch without spawning git, read from the checkout's `HEAD`:
/// `ref: refs/heads/<rama>` names it, a bare sha is detached (`HEAD`, like
/// `rev-parse --abbrev-ref`). Only the fast path uses it; the slow path
/// keeps asking git, whose answer governs the advance.
fn rama_de(gitdir: &Path) -> String {
    let texto = std::fs::read_to_string(gitdir.join("HEAD")).unwrap_or_default();
    texto
        .strip_prefix("ref: refs/heads/")
        .map(|r| r.trim().to_string())
        .unwrap_or_else(|| "HEAD".to_string())
}

/// Local snapshot; `Err` when the skill cannot be compared.
///
/// A current skill costs two git calls: while `HEAD == origin/main` the
/// verdict is `al día` without reading anything else (`decidir` returns
/// before looking at branch, cleanliness or counts), so the worktree state
/// (`status`) and the two `rev-list --count` runs are skipped — a mailbox
/// command never pays for state it does not need. A moved ref resolves
/// fresh on the next run: nothing is cached between processes.
fn snapshot(skill: &str) -> Result<Snapshot, String> {
    let Some(gitdir) = dir_git(skill) else {
        return Err(format!("no es un clon git: {skill}"));
    };
    let remoto = git(skill, &["rev-parse", REMOTE])
        .map_err(|_| "sin fetch previo de origin/main".to_string())?;
    let head = git(skill, &["rev-parse", "HEAD"])?;
    if head == remoto {
        return Ok(Snapshot {
            head,
            remote: remoto,
            branch: rama_de(&gitdir),
            clean: true,
            behind: 0,
            ahead: 0,
            expected: None,
        });
    }
    let branch = git(skill, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let expected = git(skill, &["rev-parse", "refs/heads/main"]).ok();
    let clean = git(skill, &["status", "--porcelain"]).map(|s| s.is_empty())?;
    let behind = relay_git::contar_rango(&relay_git::GitCli, Path::new(skill), &head, &remoto)
        .map_err(|e| e.to_string())?;
    let ahead = relay_git::contar_rango(&relay_git::GitCli, Path::new(skill), &remoto, &head)
        .map_err(|e| e.to_string())?;
    Ok(Snapshot {
        head,
        remote: remoto,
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
    // A stored relay argv naming a file that no longer exists is fused back
    // to the native binary here, at startup, and said on stderr. Best-effort:
    // it never changes the verdict.
    if let Some(notice) = super::plugin_claude::repair_broken(skill, mailbox) {
        eprintln!("skill_al_dia: {notice}");
    }
    // `marca` is what the installed binary itself declares (`--build-head`);
    // absent (old binary, empty or failing) fails closed to recompiling.
    let mark = binary_head(skill);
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
    match relay_core::json::texto(&answer, "decision") {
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
            let cause = relay_core::json::texto(&answer, "causa");
            let message = relay_core::json::texto(&answer, "mensaje").to_string();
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
    // Inside a skill build (the cargo shim, a build script): the ancestor
    // publishing holds the build lock, so publishing here would deadlock.
    if std::env::var_os(relay_core::entorno::BUILD_HEAD).is_some() {
        return unset();
    }
    let skill = match skill.map(str::to_string).or_else(|| skill_dir().ok()) {
        Some(s) => s,
        None => {
            return unset();
        }
    };
    // Another process is advancing it: go.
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

    fn git_cli(repo: &std::path::Path, args: &[&str]) {
        let salida = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git corre");
        assert!(
            salida.status.success(),
            "{}",
            String::from_utf8_lossy(&salida.stderr)
        );
    }

    #[test]
    fn foto_al_dia_resuelve_sin_rama_ni_limpieza() {
        let base = tempfile::tempdir().unwrap();
        let repo = base.path().join("skill");
        let cabeza = relay_core::testkit::git::init(&repo, "f.txt", "uno\n").unwrap();
        git_cli(&repo, &["update-ref", "refs/remotes/origin/main", &cabeza]);
        let foto = snapshot(&repo.to_string_lossy()).unwrap();
        assert_eq!(foto.head, cabeza);
        assert_eq!(foto.remote, cabeza);
        assert_eq!((foto.behind, foto.ahead), (0, 0));
        assert_eq!(foto.branch, "main");
    }

    #[test]
    fn foto_ve_el_ref_nuevo_y_pide_estado_solo_atrasada() {
        let base = tempfile::tempdir().unwrap();
        let repo = base.path().join("skill");
        let primera = relay_core::testkit::git::init(&repo, "f.txt", "uno\n").unwrap();
        git_cli(&repo, &["update-ref", "refs/remotes/origin/main", &primera]);
        let segunda =
            relay_core::testkit::git::commit_file(&repo, "f.txt", "uno\ndos\n", "segundo").unwrap();
        assert_ne!(primera, segunda);
        // El ref se movió: la foto lo ve fresco, sin caché entre procesos.
        let foto = snapshot(&repo.to_string_lossy()).unwrap();
        assert_eq!((foto.head, foto.remote), (segunda, primera));
        assert_eq!((foto.behind, foto.ahead), (0, 1));
        assert!(foto.clean, "sin cambios sin commitear");
        std::fs::write(repo.join("sucia.txt"), "pendiente\n").unwrap();
        let foto = snapshot(&repo.to_string_lossy()).unwrap();
        assert!(!foto.clean, "atrasada y sucia: el estado sí se lee");
    }

    #[test]
    fn rama_de_un_detached_es_head_y_dir_git_falla_cerrado() {
        let base = tempfile::tempdir().unwrap();
        let repo = base.path().join("skill");
        let cabeza = relay_core::testkit::git::init(&repo, "f.txt", "uno\n").unwrap();
        git_cli(&repo, &["update-ref", "refs/remotes/origin/main", &cabeza]);
        relay_core::testkit::git::checkout(&repo, &cabeza).unwrap();
        assert_eq!(rama_de(&repo.join(".git")), "HEAD");
        let foto = snapshot(&repo.to_string_lossy()).unwrap();
        assert_eq!(foto.branch, "HEAD");
        assert_eq!((foto.behind, foto.ahead), (0, 0));
        assert!(dir_git("/no/existe/la/skill").is_none());
        assert!(snapshot("/no/existe/la/skill").is_err());
    }
}
