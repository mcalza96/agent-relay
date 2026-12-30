use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::avisos::warn_blocked;
use super::origen::merge_locked;
use super::puerta::{dir_git, git, unset, verify_inner, Verdict, EXPECTED_BRANCH};
use super::rutas::{migrar_si_hace_falta, skill_dir};
use relay_dist::firma::Signature;

/// Clone lock, taken inside `.merge.lock` (innermost of the two).
const CLONE_LOCK: &str = "skill_al_dia.lock";

/// Lock wait bound for the blocking consumer.
const LOCK_WAIT_SECS: u64 = 120;

/// `<git-dir>/skill_al_dia.lock`, resolved from the filesystem (no git call);
/// `None` when the skill is not a checkout. Same file the gate held through
/// `rev-parse --git-dir` before.
fn lock_path(skill: &str) -> Option<PathBuf> {
    dir_git(skill).map(|gitdir| gitdir.join(CLONE_LOCK))
}

/// Non-blocking clone lock; `Some` means the caller holds it.
pub(crate) fn try_lock(skill: &str) -> Option<std::fs::File> {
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

/// Blocking clone lock, bounded.
pub(crate) fn take_lock(skill: &str) -> Option<std::fs::File> {
    take_lock_in(skill, std::time::Duration::from_secs(LOCK_WAIT_SECS))
}

/// [`take_lock`] with the wait bound injected (the background advance reads
/// it from [`FONDO_ESPERA_MS`], so tests expire it without waiting 120 s).
fn take_lock_in(skill: &str, espera: std::time::Duration) -> Option<std::fs::File> {
    let deadline = SystemTime::now() + espera;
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

/// Wait bound of the background advance, in ms when the env override is
/// set (tests), else the 120 s cap.
const FONDO_ESPERA_MS: &str = "AGENT_RELAY_FONDO_ESPERA_MS";

fn espera_fondo() -> std::time::Duration {
    std::env::var(FONDO_ESPERA_MS)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(std::time::Duration::from_millis)
        .unwrap_or_else(|| std::time::Duration::from_secs(LOCK_WAIT_SECS))
}

/// SHA of main the skill last fetched (`origin/main`), else its HEAD.
fn main_sha(skill: &str) -> Option<String> {
    git(skill, &["rev-parse", "origin/main"])
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| git(skill, &["rev-parse", "HEAD"]).ok())
}

/// One background-advance log line: local time plus the SHA of main it
/// refers to, so `skill-fondo.log` traces when each run happened and
/// against which main (including a run that its lock wait timed out).
fn linea_fondo(skill: &str, texto: &str) -> String {
    format!(
        "{} {} {texto}",
        relay_core::entorno::stamp_local(),
        main_sha(skill).as_deref().unwrap_or("sin-sha")
    )
}

/// HEAD the installed binary declares (`<skill>/bin/relay --build-head`);
/// `None` when it fails, prints nothing, or is an old binary without the
/// flag. The binary itself is the only freshness truth: no mark file can
/// advance without it changing.
pub(crate) fn binary_head(skill: &str) -> Option<String> {
    relay_dist::firma::build_head(Path::new(skill))
}

/// Publish the compiled, signed binary; roll back to `viejo` on failure.
///
/// In-process, so no bridge timeout can roll a slow compile back.
fn publish(skill: &str, viejo: &str) -> Result<String, String> {
    if relay_core::entorno::en_suite() {
        // SUITE-SIN-HIJOS: no real processes under the suite and nothing
        // written anywhere; a test that needs a fresh binary uses a double
        // whose `--build-head` prints the head.
        let head = git(skill, &["rev-parse", "HEAD"])?;
        return Ok(head);
    }
    let identity = relay_config::codesign_identity();
    match relay_dist::firma::publish(Path::new(skill), identity.as_deref()) {
        Ok(published) => match published.signature {
            Signature::Signed { identity } => {
                eprintln!(
                    "{}",
                    linea_fondo(skill, &format!("skill publish: signed as {identity}"))
                )
            }
            Signature::Skipped { reason } => {
                eprintln!(
                    "{}",
                    linea_fondo(skill, &format!("skill publish: {reason}"))
                )
            }
        },
        Err(e) => {
            let _ = git(skill, &["reset", "--hard", viejo]);
            return Err(e.to_string());
        }
    }
    let head = git(skill, &["rev-parse", "HEAD"])?;
    Ok(head)
}

/// Inputs of the `relay` binary: nothing outside these paths is compiled in
/// (no `build.rs`, no `include_str!` reaching out of `crates/`).
const ENTRADAS_BINARIO: &[&str] = &["crates", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml"];

/// The new `HEAD` when the installed binary was built
/// from `viejo` and `viejo..HEAD` touches none of its inputs, so the binary
/// is already the one this head would build. `None` means compile.
fn sin_cambio_de_binario(skill: &str, viejo: &str) -> Option<String> {
    if binary_head(skill).as_deref() != Some(viejo) {
        return None;
    }
    let head = git(skill, &["rev-parse", "HEAD"]).ok()?;
    let rango = format!("{viejo}..{head}");
    let mut args = vec!["diff", "--name-only", rango.as_str(), "--"];
    args.extend_from_slice(ENTRADAS_BINARIO);
    let tocados = git(skill, &args).ok()?;
    tocados.trim().is_empty().then_some(head)
}

/// `~/.local/bin/relay` when `HOME` is set.
fn entry_link() -> Option<PathBuf> {
    relay_core::entorno::casa().map(|h| h.join(".local/bin/relay"))
}

/// Canonical form of `path`, or of its deepest ancestor that exists (a
/// dangling link target still says which tree it pointed into).
fn real_or_ancestor(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find_map(|a| relay_core::fs::canonical(a).ok())
}

/// Repoints `entry` to `<skill>/bin/relay` when it is a link into the skill
/// that names anything else (an update deleted the script it named and left
/// the entry dangling). Atomic: a sibling link renamed over it. A
/// missing entry, a link outside the skill or a regular file is left alone.
pub(crate) fn repoint_entry(skill: &Path, entry: &Path) -> Option<PathBuf> {
    let target = std::fs::read_link(entry).ok()?;
    let binary = relay_core::fs::ruta_programa_instalado(skill);
    let skill_real = relay_core::fs::canonical(skill).ok()?;
    if !binary.is_file()
        || relay_core::fs::canonical(entry).ok() == relay_core::fs::canonical(&binary).ok()
    {
        return None;
    }
    let absolute = entry.parent()?.join(&target);
    if !real_or_ancestor(&absolute)?.starts_with(&skill_real) {
        return None;
    }
    let tmp = entry.with_extension("relay-tmp");
    let _ = std::fs::remove_file(&tmp);
    relay_core::fs::enlazar(&binary, &tmp).ok()?;
    std::fs::rename(&tmp, entry).ok()?;
    Some(binary)
}

/// After an install: keeps the PATH entry on the installed binary.
fn keep_entry(skill: &str) {
    if let Some(entry) = entry_link() {
        if let Some(binary) = repoint_entry(Path::new(skill), &entry) {
            eprintln!(
                "{}",
                linea_fondo(
                    skill,
                    &format!("skill_al_dia: {} -> {}", entry.display(), binary.display())
                )
            );
        }
    }
}

/// Advance to the already-fetched `destino`; roll back on failure.
pub(crate) fn advance_skill(skill: &str, destino: &str) -> Result<String, String> {
    let viejo = git(skill, &["rev-parse", "HEAD"])?;
    git(skill, &["merge", "--ff-only", destino])?;
    if let Some(head) = sin_cambio_de_binario(skill, &viejo) {
        keep_entry(skill);
        return Ok(head);
    }
    let head = publish(skill, &viejo).inspect_err(|_| {
        let _ = git(skill, &["reset", "--hard", &viejo]);
    })?;
    keep_entry(skill);
    Ok(head)
}

/// Recompile the binary of the current HEAD (manual-pull way out).
pub(crate) fn recompile(skill: &str) -> Result<String, String> {
    let viejo = git(skill, &["rev-parse", "HEAD"])?;
    publish(skill, &viejo)
}

/// Background flag: `relay skill_al_dia --fondo <buzon>`.
const BACKGROUND_FLAG: &str = "--fondo";

/// Passes of one background run: the running advance takes the latest main
/// instead of queueing a second build behind it.
const BACKGROUND_PASSES: usize = 5;

/// Busy line when the lock wait expires: another advance never finished.
const BUSY_LINE: &str = "instalación en curso: otro avance en marcha";

/// Scheduled line right after the detached spawn: the queue row already closed.
const SCHEDULED_LINE: &str = "avance de la skill en fondo";

/// Single advance point of the installed skill: fetch + gate.
pub fn synchronize(
    skill: Option<&str>,
    mailbox: Option<&str>,
    force: bool,
    consumer: bool,
) -> Verdict {
    migrar_si_hace_falta();
    let skill = match skill.map(str::to_string).or_else(|| skill_dir().ok()) {
        Some(s) => s,
        None => {
            return unset();
        }
    };
    if consumer && merge_locked() {
        return unset();
    }
    // The lock is already held: the gate below must not take it again.
    let _held = take_lock(&skill);
    advance_once(&skill, mailbox, force)
}

/// One fetch plus gate without taking the clone lock: the caller holds it
/// (blocking `synchronize` above or the background loop below).
fn advance_once(skill: &str, mailbox: Option<&str>, force: bool) -> Verdict {
    if let Err(detail) = git(skill, &["fetch", "origin", EXPECTED_BRANCH]) {
        let message = format!("skill sin sincronizar: fetch de origin/main falló ({detail})");
        return Verdict {
            rejection: Some(message),
            cost: "al día".to_string(),
            row_set: false,
        };
    }
    verify_inner(skill, mailbox, force)
}

/// Background log of the detached advance, next to the other gate logs.
fn background_log(root: &Path) -> Option<PathBuf> {
    let dir = relay_config::rutas::sesiones_de(&relay_config::gestion_de(root)).ok()?;
    Some(dir.join("skill-fondo.log"))
}

/// Post-merge skill advance without blocking the queue row
/// (MERGE-CIERRA-ANTES-DE-SKILL): always launches a detached
/// `relay skill_al_dia --fondo <root>` through
/// `relay_core::proceso::soltar`, without probing the clone lock first —
/// a momentary holder (a gate pass in another command) must not swallow
/// the advance. The detached run single-flights on the clone lock with a
/// bounded wait, and warns the supervisor if that bound expires.
/// Best-effort like the old in-process call: a held skill leaves the merge
/// intact and the row already closed `ok`. Under the suite nothing spawns.
/// The build itself still serializes on the `relay-bin-build.lock` path of
/// `firma::publish_in` (SKILL-INSTALA-SIN-COLA): no second build mechanism
/// is created here.
pub fn schedule_detached_advance(root: &Path) -> String {
    migrar_si_hace_falta();
    let Ok(skill) = skill_dir() else {
        return "skill al día".to_string();
    };
    schedule_detached_advance_in(&skill, root)
}

/// [`schedule_detached_advance`] with the skill dir injected (tests).
pub(crate) fn schedule_detached_advance_in(_skill: &str, root: &Path) -> String {
    if relay_core::entorno::en_suite() {
        return SCHEDULED_LINE.to_string();
    }
    let relay = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
    let mut cmd = std::process::Command::new(&relay);
    cmd.arg("skill_al_dia")
        .arg(BACKGROUND_FLAG)
        .arg(root)
        .stdin(std::process::Stdio::null());
    let nulo = || std::process::Stdio::null();
    match background_log(root).and_then(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    }) {
        Some(log) => {
            match log.try_clone() {
                Ok(salida) => {
                    cmd.stdout(salida);
                }
                Err(_) => {
                    cmd.stdout(nulo());
                }
            }
            cmd.stderr(log);
        }
        None => {
            cmd.stdout(nulo()).stderr(nulo());
        }
    }
    match relay_core::proceso::soltar(&mut cmd) {
        Ok(_) => SCHEDULED_LINE.to_string(),
        Err(e) => format!("skill sin programar: {e}"),
    }
}

/// Background advance of the installed skill (`--fondo`): waits for the
/// clone lock (bounded), then fetch plus gate until the skill stops
/// moving, so a merge landing mid-build is taken by this same run and no
/// second build queues up. One stamped line out; exit 0, except when the
/// lock wait expires: then it warns the supervisor and exits 1, so the
/// omission is never silent. The settle passes only confirm the checkout
/// stopped moving, so the decisive line stands, like the old in-process
/// advance.
fn run_background(root: &str) -> i32 {
    migrar_si_hace_falta();
    let Ok(skill) = skill_dir() else {
        println!(
            "{} sin-sha skill al día",
            relay_core::entorno::stamp_local()
        );
        return 0;
    };
    run_background_in(&skill, root)
}

/// [`run_background`] with the skill dir injected (tests).
fn run_background_in(skill: &str, root: &str) -> i32 {
    if lock_path(skill).is_none() {
        println!("{}", linea_fondo(skill, "skill al día"));
        return 0;
    }
    // Wait out a momentary holder instead of dropping the advance: with
    // the lock in hand the run below continues as always, and a skill
    // another advance already brought to main finishes «al día» without
    // compiling. Only a wait that truly expires warns and fails.
    let Some(_held) = take_lock_in(skill, espera_fondo()) else {
        let mensaje = "[bloqueo] avance de la skill en fondo vencido esperando el candado: otro avance no terminó y la skill puede quedar atrás de main".to_string();
        warn_blocked(Some(root), &mensaje, main_sha(skill).as_deref());
        println!(
            "{}",
            linea_fondo(skill, &format!("{BUSY_LINE}: espera vencida"))
        );
        return 1;
    };
    let mut line = "skill al día".to_string();
    for i in 0..BACKGROUND_PASSES {
        let before = git(skill, &["rev-parse", "HEAD"]).ok();
        let verdict = advance_once(skill, Some(root), false);
        super::plugin_claude::install_for_mailbox(root);
        let after = git(skill, &["rev-parse", "HEAD"]).ok();
        if i == 0 || before != after {
            line = verdict_line(verdict);
        }
        if before == after {
            break;
        }
    }
    if let Some(notice) = super::plugin_claude::update_installed() {
        line = format!("{line}; {notice}");
    }
    println!("{}", linea_fondo(skill, &line));
    0
}

/// The one line a verdict prints or returns: the rejection when there is
/// one, else the cost label when a row was recorded, else `skill al día`.
fn verdict_line(verdict: Verdict) -> String {
    if let Some(message) = verdict.rejection {
        message
    } else if verdict.row_set {
        verdict.cost
    } else {
        "skill al día".to_string()
    }
}

/// `skill_al_dia` outcome for the command: fetch plus gate, one line out.
pub fn run(args: &[String]) -> i32 {
    const USO: &str = "usage: relay skill_al_dia [<inbox>] [--forzar] [--fondo]";
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "Bring the installed skill to origin/main, then print one line.\n\
             \n\
             {USO}"
        );
        return 0;
    }
    if let Some(bad) = args
        .iter()
        .find(|a| a.starts_with('-') && *a != "--forzar" && *a != BACKGROUND_FLAG)
    {
        // An unknown flag is rejected, never taken as the mailbox path.
        eprintln!("skill_al_dia: opción desconocida {bad:?} (solo --forzar, --fondo)");
        return 2;
    }
    let force = args.iter().any(|a| a == "--forzar");
    let fondo = args.iter().any(|a| a == BACKGROUND_FLAG);
    if force {
        // Someone is waiting on this run: build at normal priority.
        relay_dist::firma::sin_nice();
    }
    let raiz = args
        .iter()
        .find(|a| *a != "--forzar" && *a != BACKGROUND_FLAG)
        .cloned()
        .or_else(|| {
            let inbox = relay_config::inbox_de(&std::env::current_dir().ok()?);
            inbox.is_dir().then(|| inbox.to_string_lossy().into_owned())
        })
        .filter(|r| !r.is_empty());
    let Some(root) = raiz else {
        eprintln!("skill_al_dia: falta la ruta del buzón");
        return 2;
    };
    // The mailbox root goes through the single chokepoint: a flag or an
    // id answers the exact usage (exit 2).
    let root = match relay_core::inbox::require_inbox_arg(Some(&root), USO) {
        Ok(resuelto) => resuelto.to_string_lossy().into_owned(),
        Err(texto) => {
            eprintln!("{texto}");
            return 2;
        }
    };
    if fondo {
        return run_background(&root);
    }
    let verdict = synchronize(None, Some(&root), force, true);
    // Installer side: fuse the buzon-relay plugin settings into the owning
    // project, adding the relay argv when missing. The startup check
    // (puerta) already repaired a broken argv.
    super::plugin_claude::install_for_mailbox(&root);
    let mut line = verdict_line(verdict);
    if let Some(notice) = super::plugin_claude::update_installed() {
        line = format!("{line}; {notice}");
    }
    println!("{line}");
    0
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn commit(repo: &str, ruta: &str) -> String {
        relay_core::testkit::repo::git::commit_file(Path::new(repo), ruta, ruta, ruta).unwrap()
    }

    /// Double binary at `<repo>/bin/relay` declaring `head` on
    /// `--build-head` (an old binary would fail or print nothing).
    #[cfg(unix)]
    fn doble_binario(repo: &str, head: &str) {
        use std::os::unix::fs::PermissionsExt;
        let bin = Path::new(repo).join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("relay");
        if !script.exists() {
            std::fs::write(&script, "#!/bin/sh\ncat \"$(dirname \"$0\")/head.txt\"\n").unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(bin.join("head.txt"), format!("{head}\n")).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_merge_without_rust_inputs_reuses_the_binary() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().to_str().unwrap();
        git(repo, &["init", "-q"]).unwrap();
        let base = commit(repo, "crates/a/src/lib.rs");
        doble_binario(repo, &base);
        let docs = commit(repo, "references/x.md");
        assert_eq!(sin_cambio_de_binario(repo, &base), Some(docs.clone()));
        doble_binario(repo, &docs);
        commit(repo, "crates/a/src/b.rs");
        assert_eq!(
            sin_cambio_de_binario(repo, &docs),
            None,
            "Rust changed: compile"
        );
        commit(repo, "Cargo.lock");
        assert_eq!(
            sin_cambio_de_binario(repo, &base),
            None,
            "declared head is not viejo: compile"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_binary_without_build_head_compiles() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().to_str().unwrap();
        git(repo, &["init", "-q"]).unwrap();
        let base = commit(repo, "references/x.md");
        // Old binary: no `--build-head` answer (empty, exit 0).
        doble_binario(repo, "");
        assert_eq!(binary_head(repo), None);
        assert_eq!(sin_cambio_de_binario(repo, &base), None);
    }

    #[cfg(unix)]
    #[test]
    fn publish_under_suite_writes_nothing_in_git() {
        fn archivos_git(ruta: &Path, base: &Path, salida: &mut Vec<String>) {
            for entrada in std::fs::read_dir(ruta).unwrap() {
                let entrada = entrada.unwrap();
                let path = entrada.path();
                if path.is_dir() {
                    archivos_git(&path, base, salida);
                } else {
                    salida.push(
                        path.strip_prefix(base)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().to_str().unwrap();
        git(repo, &["init", "-q"]).unwrap();
        let base = commit(repo, "references/x.md");
        let gitdir = Path::new(repo).join(".git");
        let mut antes = Vec::new();
        archivos_git(&gitdir, &gitdir, &mut antes);
        antes.sort();
        let previo = std::env::var(relay_core::entorno::SUITE).ok();
        std::env::set_var(relay_core::entorno::SUITE, "1");
        let publicado = publish(repo, &base);
        match previo {
            Some(valor) => std::env::set_var(relay_core::entorno::SUITE, valor),
            None => std::env::remove_var(relay_core::entorno::SUITE),
        }
        assert_eq!(publicado, Ok(base));
        assert!(
            !gitdir.join("relay-bin-head").exists(),
            "no binary mark under the suite"
        );
        let mut despues = Vec::new();
        archivos_git(&gitdir, &gitdir, &mut despues);
        despues.sort();
        assert_eq!(
            despues, antes,
            "publish under relay_core::entorno::SUITE writes nothing"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_dangling_entry_into_the_skill_is_repointed_to_the_binary() {
        let home = tempfile::tempdir().unwrap();
        let skill = home.path().join("skill");
        std::fs::create_dir_all(skill.join("bin")).unwrap();
        std::fs::write(skill.join("bin/relay"), "").unwrap();
        std::fs::create_dir_all(home.path().join("bin")).unwrap();
        let entry = home.path().join("bin/relay");
        std::os::unix::fs::symlink(skill.join("scripts/falta.py"), &entry).unwrap();
        assert_eq!(repoint_entry(&skill, &entry), Some(skill.join("bin/relay")));
        assert_eq!(std::fs::read_link(&entry).unwrap(), skill.join("bin/relay"));
        assert_eq!(repoint_entry(&skill, &entry), None, "already on the binary");
    }

    #[test]
    #[cfg(unix)]
    fn an_entry_outside_the_skill_is_left_alone() {
        let home = tempfile::tempdir().unwrap();
        let skill = home.path().join("skill");
        std::fs::create_dir_all(skill.join("bin")).unwrap();
        std::fs::write(skill.join("bin/relay"), "").unwrap();
        let other = home.path().join("other-relay");
        std::fs::write(&other, "").unwrap();
        let entry = home.path().join("relay");
        std::os::unix::fs::symlink(&other, &entry).unwrap();
        assert_eq!(repoint_entry(&skill, &entry), None);
        assert_eq!(std::fs::read_link(&entry).unwrap(), other);
        assert_eq!(repoint_entry(&skill, &home.path().join("missing")), None);
    }

    #[test]
    fn an_unknown_flag_is_rejected_not_taken_as_the_mailbox() {
        assert_eq!(run(&["/g/inbox".to_string(), "--forzar.".to_string()]), 2);
    }

    /// A temp skill checkout behind its origin by two commits, plus the
    /// seed holding the latest main and an inbox for the background run.
    #[cfg(unix)]
    fn skill_behind_origin() -> (relay_core::testkit::repo::Repo, String, String, String) {
        let repo = relay_core::testkit::repo::Repo::new().unwrap();
        let base = repo.base().to_path_buf();
        let origin = repo.origin().to_path_buf();
        let skill = base.join("skill").to_string_lossy().into_owned();
        let inbox = base.join("inbox").to_string_lossy().into_owned();
        std::fs::create_dir_all(&inbox).unwrap();
        let seed = repo.app().to_string_lossy().into_owned();
        let _ = commit(&seed, "f1.txt");
        repo.git(&["push", "-q", "origin", "main"]).unwrap();
        git(
            &base.to_string_lossy(),
            &[
                "clone",
                "-q",
                &relay_core::testkit::repo::url_git_local(&origin),
                &relay_core::fs::ruta_externa(Path::new(&skill)),
            ],
        )
        .unwrap();
        for f in ["f2.txt", "f3.txt"] {
            let _ = commit(&seed, f);
            repo.git(&["push", "-q", "origin", "main"]).unwrap();
        }
        (repo, skill, inbox, seed)
    }

    /// Isolated skill env: an empty machine registry (no real projects, no
    /// self-hosted mode, no merge locks) and no real processes under the
    /// suite. Everything is restored afterwards. Platform-neutral: it only
    /// touches env vars and a tempdir, so its callers run on every target.
    fn with_isolated_skill_env(f: impl FnOnce()) {
        let prev_dir = std::env::var_os("AGENT_RELAY_DIR");
        let prev_self = std::env::var_os("AGENT_RELAY_SELF_HOSTED");
        let prev_suite = std::env::var(relay_core::entorno::SUITE).ok();
        let sandbox = tempfile::tempdir().unwrap();
        std::env::set_var("AGENT_RELAY_DIR", sandbox.path());
        std::env::remove_var("AGENT_RELAY_SELF_HOSTED");
        std::env::set_var(relay_core::entorno::SUITE, "1");
        f();
        match prev_dir {
            Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
            None => std::env::remove_var("AGENT_RELAY_DIR"),
        }
        match prev_self {
            Some(v) => std::env::set_var("AGENT_RELAY_SELF_HOSTED", v),
            None => std::env::remove_var("AGENT_RELAY_SELF_HOSTED"),
        }
        match prev_suite {
            Some(v) => std::env::set_var(relay_core::entorno::SUITE, v),
            None => std::env::remove_var(relay_core::entorno::SUITE),
        }
    }

    /// The background run takes the latest main in one go: the loop keeps
    /// fetching while the checkout moves, so a merge landing mid-build is
    /// still picked up by this same run.
    #[cfg(unix)]
    #[test]
    fn fondo_avanza_al_ultimo_main() {
        let (_repo, skill, inbox, seed) = skill_behind_origin();
        let antes = git(&skill, &["rev-parse", "HEAD"]).unwrap();
        let remoto = git(&skill, &["rev-parse", "origin/main"]).unwrap();
        assert_eq!(antes, remoto, "the clone lands on the first push");
        let ultimo = git(&seed, &["rev-parse", "main"]).unwrap();
        assert_ne!(antes, ultimo, "the checkout starts behind");
        with_isolated_skill_env(|| {
            assert_eq!(run_background_in(&skill, &inbox), 0);
        });
        assert_eq!(
            git(&skill, &["rev-parse", "HEAD"]).unwrap(),
            ultimo,
            "the background run takes the latest main"
        );
    }

    /// Run `f` with the background lock wait bound injected in ms.
    fn con_plazo_fondo(ms: &str, f: impl FnOnce()) {
        let prev = std::env::var_os(FONDO_ESPERA_MS);
        std::env::set_var(FONDO_ESPERA_MS, ms);
        f();
        match prev {
            Some(v) => std::env::set_var(FONDO_ESPERA_MS, v),
            None => std::env::remove_var(FONDO_ESPERA_MS),
        }
    }

    /// A momentary lock holder (a gate pass in another command) must not
    /// swallow the advance: the background run waits, and when the lock is
    /// released it advances to the latest main.
    #[cfg(unix)]
    #[test]
    fn fondo_espera_el_candado_y_avanza_al_soltarse() {
        let (_repo, skill, inbox, seed) = skill_behind_origin();
        let ultimo = git(&seed, &["rev-parse", "main"]).unwrap();
        let held = try_lock(&skill).expect("the test holds the clone lock");
        let hilo = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            drop(held);
        });
        let mut codigo = -1;
        con_plazo_fondo("120000", || {
            with_isolated_skill_env(|| {
                codigo = run_background_in(&skill, &inbox);
            });
        });
        hilo.join().unwrap();
        assert_eq!(codigo, 0, "the waited advance finishes normally");
        assert_eq!(
            git(&skill, &["rev-parse", "HEAD"]).unwrap(),
            ultimo,
            "after the wait the background run installs the latest main"
        );
    }

    /// When the holder itself already installed the latest main while the
    /// background run waited, the run ends «al día» without compiling a
    /// second time: HEAD stays at that main and the exit is 0.
    #[cfg(unix)]
    #[test]
    fn fondo_ya_instalado_por_otro_avance_termina_al_dia() {
        let (_repo, skill, inbox, seed) = skill_behind_origin();
        let ultimo = git(&seed, &["rev-parse", "main"]).unwrap();
        let held = try_lock(&skill).expect("the test holds the clone lock");
        let skill_hilo = skill.clone();
        let hilo = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let _ = git(&skill_hilo, &["fetch", "origin", "main"]);
            let _ = git(&skill_hilo, &["merge", "--ff-only", "origin/main"]);
            drop(held);
        });
        let mut codigo = -1;
        con_plazo_fondo("120000", || {
            with_isolated_skill_env(|| {
                codigo = run_background_in(&skill, &inbox);
            });
        });
        hilo.join().unwrap();
        assert_eq!(codigo, 0, "an already-installed advance ends al día");
        assert_eq!(
            git(&skill, &["rev-parse", "HEAD"]).unwrap(),
            ultimo,
            "the waiting run leaves the installed main untouched"
        );
    }

    /// Wait bound expired (injected tiny bound): the supervisor gets a
    /// `[bloqueo]` warning in the PO box and the exit code is not 0.
    #[test]
    fn fondo_candado_vencido_avisa_y_sale_distinto_de_cero() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join("skill").to_string_lossy().into_owned();
        let inbox = dir.path().join("inbox");
        let inbox_str = inbox.to_string_lossy().into_owned();
        std::fs::create_dir_all(Path::new(&skill).join(".git")).unwrap();
        std::fs::create_dir_all(inbox.join(".relay")).unwrap();
        let _held = try_lock(&skill).expect("the test holds the clone lock");
        let mut codigo = 0;
        con_plazo_fondo("1", || {
            with_isolated_skill_env(|| {
                codigo = run_background_in(&skill, &inbox_str);
            });
        });
        assert_ne!(codigo, 0, "an expired wait must not report success");
        let po = std::fs::read_to_string(inbox.join("PO.md")).unwrap_or_default();
        assert!(po.contains("[bloqueo]"), "the supervisor is warned: {po}");
        assert!(po.contains("candado"), "the warning names the lock: {po}");
    }

    /// No git checkout (binary-only install): the background run ends
    /// «al día» at once, exit 0, with nothing in the PO box — there is no
    /// other advance to wait for.
    #[test]
    fn fondo_sin_checkout_termina_al_dia_sin_avisar() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join("skill");
        let skill_str = skill.to_string_lossy().into_owned();
        let inbox = dir.path().join("inbox");
        let inbox_str = inbox.to_string_lossy().into_owned();
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::create_dir_all(inbox.join(".relay")).unwrap();
        let mut codigo = -1;
        with_isolated_skill_env(|| {
            codigo = run_background_in(&skill_str, &inbox_str);
        });
        assert_eq!(codigo, 0, "a binary-only install ends al día");
        let po = std::fs::read_to_string(inbox.join("PO.md")).unwrap_or_default();
        assert!(
            !po.contains("[bloqueo]") && !po.contains("candado"),
            "no warning without a checkout: {po}"
        );
    }

    /// The scheduler always launches, even while the clone lock is held:
    /// a momentary holder must not swallow the post-merge advance.
    #[test]
    fn programar_con_candado_tomado_lanza_igual() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join("skill").to_string_lossy().into_owned();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(Path::new(&skill).join(".git")).unwrap();
        let _held = try_lock(&skill).expect("the test holds the clone lock");
        with_isolated_skill_env(|| {
            assert_eq!(
                schedule_detached_advance_in(&skill, &inbox),
                "avance de la skill en fondo"
            );
        });
    }

    /// Background log lines carry the local time and the SHA of main.
    #[cfg(unix)]
    #[test]
    fn linea_fondo_lleva_hora_y_sha_de_main() {
        let (_repo, skill, _inbox, seed) = skill_behind_origin();
        let ultimo = git(&seed, &["rev-parse", "main"]).unwrap();
        git(&skill, &["fetch", "origin", "main"]).unwrap();
        let linea = linea_fondo(&skill, "skill al día");
        let hora = linea.split_whitespace().next().unwrap_or("");
        assert!(
            hora.len() >= 19
                && hora.as_bytes()[4] == b'-'
                && hora.as_bytes()[7] == b'-'
                && hora.as_bytes()[10] == b'T'
                && hora.as_bytes()[13] == b':',
            "the line starts with a timestamp: {linea}"
        );
        assert!(
            linea.contains(&ultimo),
            "the line carries main's SHA: {linea}"
        );
        assert!(
            linea.ends_with("skill al día"),
            "the line keeps its text: {linea}"
        );
    }

    /// With the lock free the scheduler takes the single slot; under the
    /// suite the spawn itself is skipped.
    #[test]
    fn programar_sin_cerrojo_no_desova_bajo_suite() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join("skill").to_string_lossy().into_owned();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(Path::new(&skill).join(".git")).unwrap();
        with_isolated_skill_env(|| {
            assert_eq!(
                schedule_detached_advance_in(&skill, &inbox),
                "avance de la skill en fondo"
            );
        });
    }
}

#[cfg(test)]
mod positional_guard {
    use super::run;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn flag_or_id_as_buzon_answers_usage_and_creates_nothing() {
        // Rejected by the flag check or the inbox chokepoint, before any
        // fetch: no network, no directories.
        for argv in [args(&["--no-existe"]), args(&["G-1"]), args(&["--fondo"])] {
            assert_eq!(run(&argv), 2);
        }
        assert!(
            !std::path::Path::new("--no-existe").exists() && !std::path::Path::new("G-1").exists(),
            "a flag or an id as [buzon] must not create directories"
        );
    }
}
