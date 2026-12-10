//! The installed skill stays fresh (native `skill_al_dia`, PY-CUT-SWEEP-R2).
//!
//! Ports `scripts/sweep/skill_sync.py` whole: the per-command skill gate
//! (`verify`, no network), the check-clock consumer (`synchronize`, fetch
//! plus gate) and the `skill_al_dia` command. Decisions reuse
//! [`relay_dist::skill`] (`decidir`, `destino`, `mds`, `texto`,
//! `binario_viejo`); the publish reuses `firma::atender`; notices go
//! through the native mailbox writer. The `--forzar` checkout advance below
//! stays as it was (CHECKOUT-TRAS-MERGE-MANO). The gate-process snapshot
//! (`instantanea`) had no Python caller left and already lives in
//! `relay_dist::snapshot`, so it is not ported.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use relay_core::entorno::{Entorno, Sistema};
use relay_dist::checkout::{advance, Outcome};
use relay_git::{Git, GitCli};

/// Queue dir holding `.merge.lock` (`scripts/core/paths.py QUEUE_DIRNAME`).
const DIR_COLA: &str = ".lanzar";
/// Merge lock the sweep holds while merging (`skill_sync._merge_en_curso`).
const CANDADO_MERGE: &str = ".merge.lock";
/// Short ref the skill follows (`core/main.py REMOTO`).
const REMOTE: &str = "origin/main";
/// Expected local branch (`core/main.py NOMBRE`).
const EXPECTED_BRANCH: &str = "main";
/// Mail sender (`skill_sync.REMITENTE`).
const SENDER: &str = "relay";
/// Stuck-skill warning, same text as the Python gate.
const STUCK_TEMPLATE: &str =
    "[bloqueo] skill atrasada en {behind} commits y no se puede avanzar: {detail}";
/// Clone lock, taken inside `.merge.lock` (innermost of the two).
const CLONE_LOCK: &str = "skill_al_dia.lock";
/// PO warning mark: one notice per sha.
const BLOCK_MARK: &str = ".skill-al-dia-bloqueo";
/// HEAD the binary was published from (lives in the git dir, never in status).
const BINARY_MARK: &str = "relay-bin-head";
/// Lock wait bound for the blocking consumer (`_corre` timeout in Python).
const LOCK_WAIT_SECS: u64 = 120;
/// Suite marker: no real processes under the suite.
const SUITE_ENV: &str = "SCRUM_TEST_REPO";
/// Installed skill dir override (`paths.skill_dir`).
const SKILL_ENV: &str = "SCRUM_SKILL";
/// Default installed skill dir.
const SKILL_DEFAULT: &str = ".agents/skills/scrum-kanban-agents";

/// The gestion owning `buzon`: `<gestion>/inbox` → `gestion`, else itself
/// (mirrors `skill_sync._checkout_principal`).
fn gestion_de_buzon(buzon: &Path) -> PathBuf {
    if buzon.file_name().is_some_and(|n| n == "inbox") {
        buzon
            .parent()
            .map_or_else(|| buzon.to_path_buf(), Path::to_path_buf)
    } else {
        buzon.to_path_buf()
    }
}

fn real(ruta: &Path) -> PathBuf {
    std::fs::canonicalize(ruta).unwrap_or_else(|_| ruta.to_path_buf())
}

/// Home of the projects registry (`AGENT_RELAY_DIR`, else `~/.agent-relay`):
/// the same resolution `status::repo_de` uses.
fn casa() -> PathBuf {
    Sistema
        .var("AGENT_RELAY_DIR")
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || {
                let home = Sistema.var("HOME").unwrap_or_default();
                Path::new(&home).join(".agent-relay")
            },
            PathBuf::from,
        )
}

/// Main checkout owning `buzon` through the projects registry, if registered.
fn checkout_principal(buzon: &Path, registro: &relay_config::Registro) -> Option<PathBuf> {
    let gestion = real(&gestion_de_buzon(buzon));
    registro.lista().into_iter().find_map(|e| {
        let g = real(Path::new(&e.gestion));
        (g == gestion && !e.repo.is_empty()).then(|| PathBuf::from(&e.repo))
    })
}

/// True when any registered gestion holds its merge lock
/// (mirrors `skill_sync._merge_en_curso`): the advance waits for the merge.
fn merge_en_curso(registro: &relay_config::Registro) -> bool {
    registro.lista().into_iter().any(|e| {
        let ruta = Path::new(&e.gestion).join(DIR_COLA).join(CANDADO_MERGE);
        let Ok(archivo) = std::fs::File::open(&ruta) else {
            return false;
        };
        archivo.try_lock().is_err()
    })
}

/// True when any registered gestion holds its merge lock: the consumer
/// waits for the merge (registry read is best-effort like Python).
fn merge_locked() -> bool {
    let Ok(registro) = relay_config::leer_registro(&casa().join("proyectos.toml")) else {
        return false;
    };
    merge_en_curso(&registro)
}

/// Advances the owning checkout, returning the line to print.
///
/// `None` means nothing to report (no registered checkout or a merge in
/// course): the delegation below runs unchanged. A refusal (dirty, another
/// branch, diverged, offline) is a notice line, never an error: the sync
/// must not block on it.
fn linea_avance(buzon: &Path, casa: &Path) -> Option<String> {
    let registro = relay_config::leer_registro(&casa.join("proyectos.toml")).ok()?;
    if merge_en_curso(&registro) {
        return None;
    }
    let repo = checkout_principal(buzon, &registro)?;
    match advance(&relay_git::GitCli, &repo) {
        Ok(Outcome::Current) => Some("checkout principal al día".to_string()),
        Ok(Outcome::Advanced(cabeza)) => Some(format!(
            "checkout principal avanzó a {}",
            cabeza.get(..12).unwrap_or(&cabeza)
        )),
        Err(aviso) => Some(aviso),
    }
}

/// `skill_al_dia` pre-step: with `--forzar`, advance the owning checkout in
/// Rust before the sync below runs. Prints at most one line; best-effort,
/// never fails.
pub fn avanzar_si_forzar(args: &[String]) {
    if !args.iter().any(|a| a == "--forzar") {
        return;
    }
    let Some(buzon) = args.iter().find(|a| !a.starts_with('-')) else {
        return;
    };
    if let Some(linea) = linea_avance(Path::new(buzon), &casa()) {
        println!("{linea}");
    }
}

/// Local skill state against the fetched remote (`skill_sync.estado`).
struct Snapshot {
    head: String,
    remote: String,
    branch: String,
    clean: bool,
    behind: u64,
    ahead: u64,
    expected: Option<String>,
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
fn unset() -> Verdict {
    Verdict {
        rejection: None,
        cost: "al día".to_string(),
        row_set: false,
    }
}

/// Run `git -C skill …`; the trimmed stdout or the first stderr line.
fn git(skill: &str, args: &[&str]) -> Result<String, String> {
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

/// Folder of the installed skill (the one stubs load at runtime).
fn skill_dir() -> Result<String, String> {
    let env = std::env::var(SKILL_ENV).unwrap_or_default();
    if !env.trim().is_empty() {
        return Ok(env);
    }
    let home = std::env::var("HOME").map_err(|_| "sin HOME para la skill instalada".to_string())?;
    Ok(Path::new(&home)
        .join(SKILL_DEFAULT)
        .to_string_lossy()
        .into_owned())
}

/// Gestion of `path`: `SCRUM_GESTION`/`GESTION`, the dev-worktree marker,
/// `.scrum.toml`, else the path itself (`config.raiz_gestion` order).
fn gestion_of(path: &Path) -> PathBuf {
    for name in ["SCRUM_GESTION", "GESTION"] {
        if let Ok(raw) = std::env::var(name) {
            if !raw.trim().is_empty() {
                return PathBuf::from(raw.trim());
            }
        }
    }
    if let Ok(Some(meta)) = relay_request::lineas_sync::metadata(path) {
        if let Some(gestion) = meta.get("gestion").and_then(|g| g.as_str()) {
            if !gestion.is_empty() {
                return PathBuf::from(gestion);
            }
        }
    }
    let real_path = real(path);
    let mut dir = if real_path.is_file() {
        real_path.parent().map(Path::to_path_buf)
    } else {
        Some(real_path.clone())
    };
    while let Some(current) = dir {
        let declared = current.join(".scrum.toml").is_file().then(|| {
            std::fs::read_to_string(current.join(".scrum.toml"))
                .ok()
                .and_then(|t| {
                    t.lines().find_map(|l| {
                        l.split_once('=').and_then(|(k, v)| {
                            (k.trim() == "gestion").then(|| {
                                v.trim().trim_matches(|c| c == '"' || c == '\'').to_string()
                            })
                        })
                    })
                })
        });
        if let Some(Some(gestion)) = declared {
            if !gestion.is_empty() && gestion != "." && gestion != "./" {
                let resolved = Path::new(&gestion);
                return if resolved.is_absolute() {
                    resolved.to_path_buf()
                } else {
                    current.join(resolved)
                };
            }
        }
        dir = current.parent().map(Path::to_path_buf);
    }
    real_path
}

/// Inbox folder of the running project, or `None` when unresolvable.
fn mailbox_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let inbox = gestion_of(&cwd).join("inbox");
    inbox.is_dir().then_some(inbox)
}

fn mailbox_root_str() -> Option<String> {
    mailbox_root().map(|p| p.to_string_lossy().into_owned())
}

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

/// Mailbox notice through the native writer; returns the message id.
fn send(raiz: &str, to: &str, texto: &str) -> Option<String> {
    let base = Path::new(raiz);
    let cfg = relay_engine::wakeup_config::leer_para(Some(base)).ok()?;
    let managed = relay_engine::wakeup_config::es_pm(to, &cfg);
    let resolved = relay_core::inbox::resolve_inbox(base);
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: resolved.clone(),
        relay: std::env::current_exe().ok(),
    };
    relay_avisos::envio::enviar(
        &resolved,
        &relay_avisos::envio::Envio {
            clase: if managed { "resultado" } else { "decision" },
            remitente: SENDER,
            texto,
            ticket: None,
            pr: None,
            pm: managed.then_some(to),
            objeto: None,
            head: None,
            hecho: None,
        },
        &entorno,
    )
    .ok()
    .flatten()
}

/// Warn the PO once per sha (no noisy retry on every pass).
fn warn_blocked(raiz: Option<&str>, mensaje: &str, sha: Option<&str>) {
    let Some(root) = raiz
        .map(str::to_string)
        .or_else(mailbox_root_str)
        .filter(|r| !r.is_empty())
    else {
        return;
    };
    if let Some(sha) = sha {
        if already_warned(&root, sha) {
            return;
        }
    }
    let base = Path::new(&root);
    let po =
        relay_engine::avisos_real::buzon_de_rol(base, "po").unwrap_or_else(|| "PO".to_string());
    let _ = send(&root, &po, mensaje);
    if let Some(sha) = sha {
        mark_warned(&root, sha);
    }
}

fn already_warned(raiz: &str, sha: &str) -> bool {
    std::fs::read_to_string(Path::new(raiz).join(BLOCK_MARK))
        .map(|s| s.trim() == sha)
        .unwrap_or(false)
}

fn mark_warned(raiz: &str, sha: &str) {
    let _ = std::fs::write(Path::new(raiz).join(BLOCK_MARK), sha);
}

/// Previous unread skill notices stand replaced, one mailbox at a time.
fn replace_previous(raiz: &str, buzon: &str, mid: Option<&str>) {
    let Some(mid) = mid else {
        return;
    };
    let resolved = relay_core::inbox::resolve_inbox(Path::new(raiz));
    let Ok(mailbox) = relay_notify::mailbox::Mailbox::new(&resolved, buzon) else {
        return;
    };
    let Ok(messages) = mailbox.messages() else {
        return;
    };
    let now = crate::inbox::bridge_now();
    for anterior in messages
        .iter()
        .filter(|m| m.unread() && m.id != mid && m.text.starts_with("[aviso] skill actualizada"))
    {
        let mut map = serde_json::Map::new();
        map.insert(
            "buzon".to_string(),
            serde_json::Value::String(buzon.to_string()),
        );
        map.insert(
            "mid".to_string(),
            serde_json::Value::String(anterior.id.clone()),
        );
        relay_avisos::envio::reemplazar(&resolved, &map, mid, &now);
    }
}

/// Managed mailboxes with activity: the skill notice audience.
fn notice_boxes(raiz: &str) -> Vec<String> {
    let base = Path::new(raiz);
    let Ok(cfg) = relay_engine::wakeup_config::leer_para(Some(base)) else {
        return Vec::new();
    };
    let registry: Vec<String> = relay_harness::sesiones::load(base)
        .unwrap_or_default()
        .keys()
        .cloned()
        .collect();
    relay_notify::mailbox::mailboxes(base)
        .unwrap_or_default()
        .into_iter()
        .filter(|b| {
            relay_engine::wakeup_config::gestionada(b, &cfg)
                && registry.iter().any(|r| r == b)
                && has_activity(raiz, b)
        })
        .collect()
}

/// A live order or own message in the last 24 h (WAKE-AGRUPADO).
fn has_activity(raiz: &str, buzon: &str) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let cutoff = now - 86400.0;
    let resolved = relay_core::inbox::resolve_inbox(Path::new(raiz));
    if let Ok(mailbox) = relay_notify::mailbox::Mailbox::new(&resolved, buzon) {
        if let Ok(messages) = mailbox.messages() {
            for m in messages {
                if epoch_of(&m.sent) >= cutoff {
                    return true;
                }
            }
        }
    }
    // A live launch record counts too (`vivo_para(..., cupo=False)`): a PM
    // mailbox only looks at its own orders.
    let base = Path::new(raiz);
    let is_pm = relay_engine::wakeup_config::leer_para(Some(base))
        .map(|cfg| relay_engine::wakeup_config::es_pm(buzon, &cfg))
        .unwrap_or(false);
    let gestion = crate::stale_worktrees::gestion_of(base);
    let receipts = crate::stale_worktrees::receipts(base);
    for entry in crate::stale_worktrees::launch_records(base) {
        if is_pm && entry.get("pm").and_then(|p| p.as_str()) != Some(buzon) {
            continue;
        }
        let receipt = entry
            .get("id")
            .and_then(|id| id.as_str())
            .and_then(|id| receipts.get(id));
        if crate::stale_worktrees::order_alive(&gestion, &entry, receipt) {
            return true;
        }
    }
    // Best-effort like Python: unreadable data is no activity.
    false
}

/// Epoch seconds of a mailbox timestamp (`%Y-%m-%dT%H:%M:%S` mostly).
fn epoch_of(sent: &str) -> f64 {
    let digits: String = sent.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 14 {
        let y = digits[0..4].parse::<i64>().unwrap_or(1970);
        let mo = digits[4..6].parse::<i64>().unwrap_or(1);
        let d = digits[6..8].parse::<i64>().unwrap_or(1);
        let h = digits[8..10].parse::<i64>().unwrap_or(0);
        let mi = digits[10..12].parse::<i64>().unwrap_or(0);
        let s = digits[12..14].parse::<i64>().unwrap_or(0);
        // Days since epoch via Howard Hinnant's civil calendar.
        let (mut y2, mut m2) = (y, mo);
        if m2 <= 2 {
            y2 -= 1;
            m2 += 12;
        }
        let era = y2.div_euclid(400);
        let yoe = y2 - era * 400;
        let doy = (153 * (m2 - 3) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146097 + doe - 719468;
        return (days * 86400 + h * 3600 + mi * 60 + s) as f64;
    }
    0.0
}

/// Tell every managed active session the skill moved.
fn announce_updated(raiz: Option<&str>, skill: &str, viejo: &str, nuevo: &str) {
    let Some(root) = raiz.map(str::to_string).or_else(mailbox_root_str) else {
        return;
    };
    let diff = match git(skill, &["diff", "--name-only", viejo, nuevo]) {
        Ok(d) => d,
        Err(_) => return,
    };
    let mds: Vec<String> =
        relay_dist::skill::atender(&serde_json::json!({"op": "skill.mds", "diff": diff}))
            .ok()
            .and_then(|r| r.get("mds").cloned())
            .and_then(|m| {
                m.as_array().map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default();
    if mds.is_empty() {
        return;
    }
    let texto = relay_dist::skill::atender(&serde_json::json!({
        "op": "skill.texto", "sha": nuevo, "mds": mds,
    }))
    .ok()
    .and_then(|r| r.get("texto").and_then(|t| t.as_str()).map(str::to_string))
    .unwrap_or_default();
    if texto.is_empty() {
        return;
    }
    for to in notice_boxes(&root) {
        if let Some(mid) = send(&root, &to, &texto) {
            replace_previous(&root, &to, Some(&mid));
        }
    }
}

/// Note the HEAD the binary was published from (best-effort, like the lock).
fn binary_mark(skill: &str) -> Option<PathBuf> {
    let dot = Path::new(skill).join(".git");
    if dot.is_dir() {
        return Some(dot.join(BINARY_MARK));
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let gitdir = text.strip_prefix("gitdir: ")?.trim();
    let dir = Path::new(gitdir);
    let abs = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        Path::new(skill).join(dir)
    };
    Some(abs.join(BINARY_MARK))
}

fn note_binary(skill: &str, sha: &str) {
    if let Some(path) = binary_mark(skill) {
        let _ = std::fs::write(path, sha);
    }
}

/// Publish the compiled, signed binary; roll back to `viejo` on failure.
///
/// In-process, so no bridge timeout can roll a slow compile back: the mark
/// only moves after a successful publish, like the Python rollback.
fn publish(skill: &str, viejo: &str) -> Result<String, String> {
    if std::env::var(SUITE_ENV).is_ok_and(|v| !v.trim().is_empty()) {
        // SUITE-SIN-HIJOS: no real processes under the suite; the mark still
        // moves so the freshness check sees this head as published.
        let head = git(skill, &["rev-parse", "HEAD"])?;
        note_binary(skill, &head);
        return Ok(head);
    }
    match relay_dist::firma::atender(&serde_json::json!({
        "op": "skill.publish_binary", "skill": skill,
    })) {
        Ok(answer) => {
            let notice = answer
                .get("notice")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .trim();
            if !notice.is_empty() {
                eprintln!("skill publish: {notice}");
            }
        }
        Err(e) => {
            let _ = git(skill, &["reset", "--hard", viejo]);
            return Err(e);
        }
    }
    let head = git(skill, &["rev-parse", "HEAD"])?;
    note_binary(skill, &head);
    Ok(head)
}

/// Advance to the already-fetched ref (or green sha); roll back on failure.
fn advance_skill(skill: &str, remoto: &str, destino: Option<&str>) -> Result<String, String> {
    let viejo = git(skill, &["rev-parse", "HEAD"])?;
    git(skill, &["merge", "--ff-only", destino.unwrap_or(remoto)])?;
    publish(skill, &viejo).inspect_err(|_| {
        let _ = git(skill, &["reset", "--hard", &viejo]);
    })
}

/// Recompile the binary of the current HEAD (manual-pull way out).
fn recompile(skill: &str) -> Result<String, String> {
    let viejo = git(skill, &["rev-parse", "HEAD"])?;
    publish(skill, &viejo)
}

/// One background cost row (`costo_fondo anotar "skill"`); best-effort.
fn note_cost(raiz: Option<&str>, started_ms: Option<f64>, resultado: &str) {
    let (Some(root), Some(t0)) = (raiz, started_ms) else {
        return;
    };
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(t0);
    let mut row = serde_json::json!({
        "tarea": "skill",
        "inicio_s": t0 / 1000.0,
        "duracion_ms": ((now_ms - t0) * 1000.0).round() / 1000.0,
        "resultado": resultado,
        "ppid": std::os::unix::process::parent_id(),
    });
    if let Some((cpu, rss)) = self_usage() {
        row["cpu_ms"] = cpu.into();
        row["rss_max_mb"] = rss.into();
        if let Some(d) = row.get("duracion_ms").and_then(|v| v.as_f64()) {
            row["espera_ms"] = (((d - cpu).max(0.0) * 1000.0).round() / 1000.0).into();
        }
    }
    let path = gestion_of(Path::new(root)).join(".sesiones/costo-fondo.jsonl");
    if std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).is_err() {
        return;
    }
    if resultado.starts_with("omitido") && merge_omitted(&path, &row) {
        return;
    }
    use std::io::Write as _;
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{row}");
    }
    trim_cost(&path);
}

fn self_usage() -> Option<(f64, f64)> {
    use nix::sys::resource::{getrusage, UsageWho};
    let ms =
        |tv: nix::sys::time::TimeVal| tv.tv_sec() as f64 * 1000.0 + tv.tv_usec() as f64 / 1000.0;
    let mut cpu = 0.0;
    let mut rss: i64 = 0;
    let mut ok = false;
    for who in [UsageWho::RUSAGE_SELF, UsageWho::RUSAGE_CHILDREN] {
        if let Ok(u) = getrusage(who) {
            ok = true;
            cpu += ms(u.user_time()) + ms(u.system_time());
            rss = rss.max(u.max_rss());
        }
    }
    if !ok {
        return None;
    }
    let mb = if cfg!(target_os = "macos") {
        (rss as f64 / (1024.0 * 1024.0) * 1000.0).round() / 1000.0
    } else {
        (rss as f64 / 1024.0 * 1000.0).round() / 1000.0
    };
    let cpu_ms: f64 = ((cpu * 1000.0).round()) / 1000.0;
    Some((cpu_ms, mb))
}

/// Fold a repeated omission into the last row of the same minute.
fn merge_omitted(path: &Path, row: &serde_json::Value) -> bool {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let Some(last) = lines.last().cloned() else {
        return false;
    };
    let Ok(mut prev) = serde_json::from_str::<serde_json::Value>(&last) else {
        return false;
    };
    let same_minute = |v: &serde_json::Value| {
        v.get("inicio_s").and_then(|x| x.as_f64()).unwrap_or(-1.0) as i64 / 60
    };
    let same = prev.get("tarea") == row.get("tarea")
        && prev.get("resultado") == row.get("resultado")
        && prev.get("ppid") == row.get("ppid")
        && prev.get("buzon") == row.get("buzon")
        && same_minute(&prev) == same_minute(row);
    if !same {
        return false;
    }
    let n = prev.get("n").and_then(|v| v.as_u64()).unwrap_or(1) + 1;
    prev["n"] = n.into();
    let sum = prev
        .get("duracion_ms")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        + row
            .get("duracion_ms")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
    prev["duracion_ms"] = (((sum * 1000.0).round()) / 1000.0).into();
    if let (Some(a), Some(b)) = (
        prev.get("cpu_ms").and_then(|v| v.as_f64()),
        row.get("cpu_ms").and_then(|v| v.as_f64()),
    ) {
        prev["cpu_ms"] = ((((a + b) * 1000.0).round()) / 1000.0).into();
    }
    if let (Some(a), Some(b)) = (
        prev.get("rss_max_mb").and_then(|v| v.as_f64()),
        row.get("rss_max_mb").and_then(|v| v.as_f64()),
    ) {
        prev["rss_max_mb"] = a.max(b).into();
    }
    lines.pop();
    lines.push(prev.to_string());
    if std::fs::write(path, lines.join("\n") + "\n").is_err() {
        return false;
    }
    trim_cost(path);
    true
}

/// Keep the cost log bounded (same tope as the Python writer).
fn trim_cost(path: &Path) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() > 2000 {
        let keep = lines[lines.len() - 2000..].join("\n") + "\n";
        let _ = std::fs::write(path, keep);
    }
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

/// `skill_al_dia` outcome for the command: fetch plus gate, one line out.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "Bring the installed skill to origin/main, then print one line.\n\
             \n\
             usage: relay skill_al_dia [buzon] [--forzar]"
        );
        return 0;
    }
    let force = args.iter().any(|a| a == "--forzar");
    let raiz = args
        .iter()
        .find(|a| *a != "--forzar")
        .cloned()
        .or_else(mailbox_root_str)
        .filter(|r| !r.is_empty());
    let Some(root) = raiz else {
        eprintln!("skill_al_dia: falta la ruta del buzón");
        return 2;
    };
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .ok();
    let verdict = synchronize(None, Some(&root), force, true, started);
    if let Some(message) = verdict.rejection {
        println!("{message}");
    } else if verdict.row_set {
        println!("{}", verdict.cost);
    } else {
        println!("skill al día");
    }
    0
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn git(repo: &Path, args: &[&str]) {
        std::fs::create_dir_all(repo).expect("mkdir");
        let salida = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git runs");
        assert!(
            salida.status.success(),
            "{}",
            String::from_utf8_lossy(&salida.stderr)
        );
    }

    fn cabeza(repo: &Path, rev: &str) -> String {
        relay_core::testkit::git::commit(repo, rev).expect("rev-parse")
    }

    /// Behind checkout, origin, seed, inbox and registry under one tempdir.
    /// Returns `(base, inbox, checkout, remote_head)`; the registry lives at
    /// `base/casa/proyectos.toml`.
    fn postura() -> (tempfile::TempDir, PathBuf, PathBuf, String) {
        let base = tempfile::tempdir().expect("tempdir");
        let origin = base.path().join("origin");
        let seed = base.path().join("seed");
        let checkout = base.path().join("checkout");
        let gestion = base.path().join("gestion");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        relay_core::testkit::git::init(&seed, "f.txt", "one\n").expect("init");
        git(
            &seed,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        );
        git(&seed, &["push", "-q", "origin", "main"]);
        git(
            base.path(),
            &[
                "clone",
                "-q",
                &origin.to_string_lossy(),
                &checkout.to_string_lossy(),
            ],
        );
        relay_core::testkit::git::cometer(&seed, "f.txt", "one\ntwo\n", "second").expect("cometer");
        git(&seed, &["push", "-q", "origin", "main"]);
        git(&checkout, &["fetch", "-q", "origin"]);
        let remoto = cabeza(&checkout, "origin/main");

        let casa = base.path().join("casa");
        std::fs::create_dir_all(&casa).expect("casa");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
                checkout.display(),
                gestion.display()
            ),
        )
        .expect("registro");
        (base, inbox, checkout, remoto)
    }

    #[test]
    fn buzon_dirige_a_la_gestion() {
        assert_eq!(gestion_de_buzon(Path::new("/g/inbox")), PathBuf::from("/g"));
        assert_eq!(gestion_de_buzon(Path::new("/g")), PathBuf::from("/g"));
    }

    /// `--forzar` behind the origin: the checkout ends at `origin/main`.
    #[test]
    fn forzar_lleva_el_checkout_a_origin_main() {
        let (_base, inbox, checkout, remoto) = postura();
        let casa = checkout.parent().expect("tmp").join("casa");
        assert_ne!(cabeza(&checkout, "HEAD"), remoto, "empieza atrasado");
        let linea = linea_avance(&inbox, &casa).expect("avanza");
        assert!(linea.contains("avanzó"), "{linea}");
        assert_eq!(cabeza(&checkout, "HEAD"), remoto);
    }

    #[test]
    fn stuck_notice_keeps_spanish_spelling() {
        assert!(STUCK_TEMPLATE.contains("[bloqueo] skill atrasada en"));
    }

    #[test]
    fn epoch_of_parses_mailbox_stamps() {
        assert!(epoch_of("2026-01-01T00:00:00") >= 1767225600.0);
        assert_eq!(epoch_of(""), 0.0);
        assert_eq!(epoch_of("unread"), 0.0);
    }

    #[test]
    fn merge_omitted_folds_same_minute() {
        let dir = std::env::temp_dir().join(format!("skill-cost-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("costo-fondo.jsonl");
        let row = serde_json::json!({
            "tarea": "skill", "inicio_s": 1700000000.0, "duracion_ms": 10.0,
            "resultado": "omitido: merge en curso", "ppid": 1,
        });
        assert!(!merge_omitted(&path, &row));
        std::fs::write(&path, row.to_string() + "\n").unwrap();
        assert!(merge_omitted(&path, &row));
        let folded: serde_json::Value =
            serde_json::from_str(std::fs::read_to_string(&path).unwrap().trim()).unwrap();
        assert_eq!(folded.get("n").and_then(|v| v.as_u64()), Some(2));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn self_hosted_matches_resolved_paths() {
        let dir = std::env::temp_dir();
        let raw = dir.to_string_lossy().into_owned();
        assert!(self_hosted(&raw, &raw));
        assert!(!self_hosted(&raw, ""));
        assert!(!self_hosted(&raw, "true"));
    }
}
