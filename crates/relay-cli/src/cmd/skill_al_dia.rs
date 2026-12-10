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
pub(crate) const EXPECTED_BRANCH: &str = "main";
/// Mail sender (`skill_sync.REMITENTE`).
pub(crate) const SENDER: &str = "relay";
/// Stuck-skill warning, same text as the Python gate.
pub(crate) const STUCK_TEMPLATE: &str =
    "[bloqueo] skill atrasada en {behind} commits y no se puede avanzar: {detail}";
/// Clone lock, taken inside `.merge.lock` (innermost of the two).
pub(crate) const CLONE_LOCK: &str = "skill_al_dia.lock";
/// PO warning mark: one notice per sha.
pub(crate) const BLOCK_MARK: &str = ".skill-al-dia-bloqueo";
/// HEAD the binary was published from (lives in the git dir, never in status).
pub(crate) const BINARY_MARK: &str = "relay-bin-head";
/// Lock wait bound for the blocking consumer (`_corre` timeout in Python).
pub(crate) const LOCK_WAIT_SECS: u64 = 120;
/// Suite marker: no real processes under the suite.
pub(crate) const SUITE_ENV: &str = "SCRUM_TEST_REPO";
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

pub(crate) fn real(ruta: &Path) -> PathBuf {
    std::fs::canonicalize(ruta).unwrap_or_else(|_| ruta.to_path_buf())
}

/// Home of the projects registry (`AGENT_RELAY_DIR`, else `~/.agent-relay`):
/// the same resolution `status::repo_de` uses.
pub(crate) fn casa() -> PathBuf {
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
pub(crate) fn merge_locked() -> bool {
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
pub(crate) struct Verdict {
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
pub(crate) fn held(rejection: Option<String>, cost: &str) -> Verdict {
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
pub(crate) fn snapshot(skill: &str) -> Result<Snapshot, String> {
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
pub(crate) fn skill_dir() -> Result<String, String> {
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

/// Puerta de capa 2 compartida con `main.rs` (partida en R3).
pub(crate) use crate::skill_al_dia_puerta::{synchronize, verify};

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
        .or_else(crate::skill_al_dia_avisos::mailbox_root_str)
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
}
