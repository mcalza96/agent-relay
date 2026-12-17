use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::origen::merge_locked;
use super::puerta::{dir_git, git, unset, verify_inner, Verdict, EXPECTED_BRANCH};
use super::rutas::skill_dir;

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
    match relay_dist::firma::atender(&serde_json::json!({
        "op": "skill.publish_binary", "skill": skill,
    })) {
        Ok(answer) => {
            let notice = relay_core::json::texto(&answer, "notice").trim();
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
    path.ancestors().find_map(|a| std::fs::canonicalize(a).ok())
}

/// Repoints `entry` to `<skill>/bin/relay` when it is a link into the skill
/// that names anything else (an update deleted the script it named and left
/// the entry dangling). Atomic: a sibling link renamed over it. A
/// missing entry, a link outside the skill or a regular file is left alone.
pub(crate) fn repoint_entry(skill: &Path, entry: &Path) -> Option<PathBuf> {
    let target = std::fs::read_link(entry).ok()?;
    let binary = skill.join("bin/relay");
    let skill_real = std::fs::canonicalize(skill).ok()?;
    if !binary.is_file() || std::fs::canonicalize(entry).ok() == std::fs::canonicalize(&binary).ok()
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
            eprintln!("skill_al_dia: {} -> {}", entry.display(), binary.display());
        }
    }
}

/// Advance to the already-fetched ref (or green sha); roll back on failure.
pub(crate) fn advance_skill(
    skill: &str,
    remoto: &str,
    destino: Option<&str>,
) -> Result<String, String> {
    let viejo = git(skill, &["rev-parse", "HEAD"])?;
    git(skill, &["merge", "--ff-only", destino.unwrap_or(remoto)])?;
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
        "ppid": relay_core::proceso::padre(),
    });
    if let Some((cpu, rss)) = self_usage() {
        row["cpu_ms"] = cpu.into();
        row["rss_max_mb"] = rss.into();
        if let Some(d) = row.get("duracion_ms").and_then(|v| v.as_f64()) {
            row["espera_ms"] = (((d - cpu).max(0.0) * 1000.0).round() / 1000.0).into();
        }
    }
    let path = crate::costo_fondo::ruta(Path::new(root));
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
    let propio = relay_core::proceso::uso_propio();
    let hijos = relay_core::proceso::uso_hijos();
    let cpu = propio.cpu_ms + hijos.cpu_ms;
    let rss = propio
        .rss_mb
        .unwrap_or(0.0)
        .max(hijos.rss_mb.unwrap_or(0.0));
    let cpu_ms: f64 = ((cpu * 1000.0).round()) / 1000.0;
    let mb: f64 = (rss * 1000.0).round() / 1000.0;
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

/// Keep the cost log bounded.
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

/// Background flag: `relay skill_al_dia --fondo <buzon>`.
const BACKGROUND_FLAG: &str = "--fondo";

/// Passes of one background run: the running advance takes the latest main
/// instead of queueing a second build behind it.
const BACKGROUND_PASSES: usize = 5;

/// Busy line when another advance already runs: no second build queues up.
const BUSY_LINE: &str = "instalación en curso: otro avance en marcha";

/// Scheduled line right after the detached spawn: the queue row already closed.
const SCHEDULED_LINE: &str = "avance de la skill en fondo";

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
    advance_once(
        &skill,
        mailbox,
        root.as_deref(),
        force,
        consumer,
        started_ms,
    )
}

/// One fetch plus gate without taking the clone lock: the caller holds it
/// (blocking `synchronize` above or the background loop below).
fn advance_once(
    skill: &str,
    mailbox: Option<&str>,
    root: Option<&str>,
    force: bool,
    consumer: bool,
    started_ms: Option<f64>,
) -> Verdict {
    if let Err(detail) = git(skill, &["fetch", "origin", EXPECTED_BRANCH]) {
        let message = format!("skill sin sincronizar: fetch de origin/main falló ({detail})");
        if consumer {
            note_cost(root, started_ms, &message);
        }
        return Verdict {
            rejection: Some(message),
            cost: "al día".to_string(),
            row_set: false,
        };
    }
    let verdict = verify_inner(skill, mailbox, force);
    if consumer {
        note_cost(
            root,
            started_ms,
            verdict.rejection.as_deref().unwrap_or(&verdict.cost),
        );
    }
    verdict
}

/// Background log of the detached advance, next to the other gate logs.
fn background_log(root: &Path) -> Option<PathBuf> {
    let dir = relay_config::rutas::sesiones_de(&relay_config::gestion_de(root)).ok()?;
    Some(dir.join("skill-fondo.log"))
}

/// Post-merge skill advance without blocking the queue row
/// (MERGE-CIERRA-ANTES-DE-SKILL): single-flight through the clone lock,
/// then a detached `relay skill_al_dia --fondo <root>` through
/// `relay_core::proceso::soltar`. Best-effort like the old in-process call:
/// a held skill leaves the merge intact and the row already closed `ok`.
/// Under the suite nothing spawns. The build itself still serializes on the
/// `relay-bin-build.lock` path of `firma::publish_in` (SKILL-INSTALA-SIN-COLA):
/// no second build mechanism is created here.
pub fn schedule_detached_advance(root: &Path) -> String {
    let Ok(skill) = skill_dir() else {
        return "skill al día".to_string();
    };
    schedule_detached_advance_in(&skill, root)
}

/// [`schedule_detached_advance`] with the skill dir injected (tests).
pub(crate) fn schedule_detached_advance_in(skill: &str, root: &Path) -> String {
    if try_lock(skill).is_none() {
        return BUSY_LINE.to_string();
    }
    if relay_core::entorno::en_suite() {
        return SCHEDULED_LINE.to_string();
    }
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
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

/// Background advance of the installed skill (`--fondo`): single-flight
/// through the clone lock, then fetch plus gate until the skill stops
/// moving, so a merge landing mid-build is taken by this same run and no
/// second build queues up. One line out, one `tarea=skill` row, exit 0
/// either way: the settle passes only confirm the checkout stopped moving,
/// so the row below records the decisive line and a merge still yields a
/// single row, like the old in-process advance.
fn run_background(root: &str) -> i32 {
    let Ok(skill) = skill_dir() else {
        println!("skill al día");
        return 0;
    };
    run_background_in(&skill, root)
}

/// [`run_background`] with the skill dir injected (tests).
fn run_background_in(skill: &str, root: &str) -> i32 {
    let Some(_held) = try_lock(skill) else {
        println!("{BUSY_LINE}");
        return 0;
    };
    let started = now_ms();
    let mut line = "skill al día".to_string();
    for i in 0..BACKGROUND_PASSES {
        let before = git(skill, &["rev-parse", "HEAD"]).ok();
        // No per-pass row: one run notes one row (see below).
        let verdict = advance_once(skill, Some(root), Some(root), false, false, started);
        super::plugin_claude::install_for_mailbox(root);
        let after = git(skill, &["rev-parse", "HEAD"]).ok();
        if i == 0 || before != after {
            line = verdict_line(verdict);
        }
        if before == after {
            break;
        }
    }
    note_cost(Some(root), started, &line);
    println!("{line}");
    0
}

/// Milliseconds since the epoch, for the cost row clock.
fn now_ms() -> Option<f64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .ok()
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
    const USO: &str = "usage: relay skill_al_dia [buzon] [--forzar] [--fondo]";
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
    // id answers the exact usage (exit 2) and the cost row is never
    // written under an unchecked path.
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
    let verdict = synchronize(None, Some(&root), force, true, now_ms());
    // Installer side: fuse the buzon-relay plugin settings into the owning
    // project, adding the relay argv when missing. The startup check
    // (puerta) already repaired a broken argv.
    super::plugin_claude::install_for_mailbox(&root);
    println!("{}", verdict_line(verdict));
    0
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn commit(repo: &str, ruta: &str) -> String {
        let archivo = Path::new(repo).join(ruta);
        std::fs::create_dir_all(archivo.parent().unwrap()).unwrap();
        std::fs::write(&archivo, ruta).unwrap();
        git(repo, &["add", "-A"]).unwrap();
        git(
            repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                ruta,
            ],
        )
        .unwrap();
        git(repo, &["rev-parse", "HEAD"]).unwrap()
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
    fn skill_behind_origin() -> (tempfile::TempDir, String, String, String) {
        let base = tempfile::tempdir().unwrap();
        let origin = base.path().join("origin").to_string_lossy().into_owned();
        let seed = base.path().join("seed").to_string_lossy().into_owned();
        let skill = base.path().join("skill").to_string_lossy().into_owned();
        let inbox = base.path().join("inbox").to_string_lossy().into_owned();
        let root = base.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(&inbox).unwrap();
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(&seed).unwrap();
        git(&origin, &["init", "-q", "--bare", "-b", "main"]).unwrap();
        git(&seed, &["init", "-q", "-b", "main"]).unwrap();
        let _ = commit(&seed, "f1.txt");
        git(
            &seed,
            &[
                "remote",
                "add",
                "origin",
                &relay_core::fs::url_git_local(Path::new(&origin)),
            ],
        )
        .unwrap();
        git(&seed, &["push", "-q", "origin", "main"]).unwrap();
        git(
            &root,
            &[
                "clone",
                "-q",
                &relay_core::fs::url_git_local(Path::new(&origin)),
                &relay_core::fs::ruta_externa(Path::new(&skill)),
            ],
        )
        .unwrap();
        let _ = commit(&seed, "f2.txt");
        git(&seed, &["push", "-q", "origin", "main"]).unwrap();
        let _ = commit(&seed, "f3.txt");
        git(&seed, &["push", "-q", "origin", "main"]).unwrap();
        (base, skill, inbox, seed)
    }

    /// Isolated skill env: an empty machine registry (no real projects, no
    /// self-hosted mode, no merge locks) and no real processes under the
    /// suite. Everything is restored afterwards. Platform-neutral: it only
    /// touches env vars and a tempdir, so its callers run on every target.
    fn with_isolated_skill_env(f: impl FnOnce()) {
        let prev_dir = std::env::var_os("AGENT_RELAY_DIR");
        let prev_self = std::env::var_os("SCRUM_SELF_HOSTED");
        let prev_suite = std::env::var(relay_core::entorno::SUITE).ok();
        let sandbox = tempfile::tempdir().unwrap();
        std::env::set_var("AGENT_RELAY_DIR", sandbox.path());
        std::env::remove_var("SCRUM_SELF_HOSTED");
        std::env::set_var(relay_core::entorno::SUITE, "1");
        f();
        match prev_dir {
            Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
            None => std::env::remove_var("AGENT_RELAY_DIR"),
        }
        match prev_self {
            Some(v) => std::env::set_var("SCRUM_SELF_HOSTED", v),
            None => std::env::remove_var("SCRUM_SELF_HOSTED"),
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
        let (_base, skill, inbox, seed) = skill_behind_origin();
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

    /// While one background advance holds the clone lock, a second one
    /// exits at once instead of queueing another build.
    #[test]
    fn fondo_omite_si_otro_avance_corre() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join("skill").to_string_lossy().into_owned();
        let inbox = dir.path().join("inbox").to_string_lossy().into_owned();
        std::fs::create_dir_all(Path::new(&skill).join(".git")).unwrap();
        std::fs::create_dir_all(&inbox).unwrap();
        let _held = try_lock(&skill).expect("the test holds the clone lock");
        assert_eq!(
            run_background_in(&skill, &inbox),
            0,
            "a second advance exits without work"
        );
    }

    /// The scheduler skips the spawn while another advance runs: one skill
    /// advance at a time, no repeated builds queue up.
    #[test]
    fn programar_omite_si_otro_avance_corre() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join("skill").to_string_lossy().into_owned();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(Path::new(&skill).join(".git")).unwrap();
        let _held = try_lock(&skill).expect("the test holds the clone lock");
        assert_eq!(
            schedule_detached_advance_in(&skill, &inbox),
            "instalación en curso: otro avance en marcha"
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
        // fetch or cost row: no network, no directories.
        for argv in [args(&["--no-existe"]), args(&["G-1"]), args(&["--fondo"])] {
            assert_eq!(run(&argv), 2);
        }
        assert!(
            !std::path::Path::new("--no-existe").exists() && !std::path::Path::new("G-1").exists(),
            "a flag or an id as [buzon] must not create directories"
        );
    }
}
