//! `relay maquina`: generate the machine contract doc, natively.
//!
//! `relay maquina [--repo DIR]` renders `docs/MAQUINA.md` from
//! `relay-core::maquina` (the contract table: states, events, single writer).
//! `--check` only verifies the file is byte-identical (the gate regenerates
//! and compares), `--stdout` prints instead of writing, `--prompt` prints the
//! canonical machine section for dev prompts. No Python bridge: the table is
//! read from the compiled `maquina` module, never from a subprocess.

use std::path::PathBuf;

fn usage() -> i32 {
    eprintln!("usage: relay maquina [--repo DIR] [--check] [--stdout] [--prompt]");
    2
}

/// Checkout root: `--repo`, else `git rev-parse --show-toplevel` of the cwd.
/// It must not use `crate::enrutador::raiz_repo`: that helper locates
/// `scripts/cli/relay.py`, which is gone under RUST-94. Without a checkout
/// there is no root (`None`, and the caller errors exactly as before).
fn repo_of(args: &[String]) -> Option<PathBuf> {
    let mut repo: Option<PathBuf> = None;
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--repo" {
            repo = args.next().map(PathBuf::from);
        }
    }
    repo.or_else(git_toplevel)
}

/// `git rev-parse --show-toplevel` of the cwd; `None` outside a checkout.
fn git_toplevel() -> Option<PathBuf> {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Parsed flags of `relay maquina`.
struct Flags {
    check: bool,
    stdout: bool,
    prompt: bool,
}

/// Known flags of `relay maquina` (`--repo` takes a value).
fn flags(args: &[String]) -> Option<Flags> {
    let mut out = Flags {
        check: false,
        stdout: false,
        prompt: false,
    };
    let mut skip = false;
    for (i, arg) in args.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        match arg.as_str() {
            "--check" => out.check = true,
            "--stdout" => out.stdout = true,
            "--prompt" => out.prompt = true,
            "--repo" => {
                args.get(i + 1)?;
                skip = true;
            }
            _ => return None,
        }
    }
    if out.prompt && (out.check || out.stdout) {
        return None;
    }
    if out.check && out.stdout {
        return None;
    }
    Some(out)
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let Some(flags) = flags(args) else {
        return usage();
    };
    if flags.prompt {
        return match relay_core::maquina::prompt_section() {
            Some(section) => {
                println!("{section}");
                0
            }
            None => {
                eprintln!("maquina: error: could not build the contract section");
                1
            }
        };
    }
    let Some(doc) = relay_core::maquina::render_doc() else {
        eprintln!("maquina: error: could not render the contract table");
        return 1;
    };
    if flags.stdout {
        print!("{doc}");
        return 0;
    }
    let Some(root) = repo_of(args) else {
        eprintln!("maquina: error: no checkout in view (pass --repo DIR)");
        return 1;
    };
    let path = root.join(relay_core::maquina::DOC_PATH);
    if flags.check {
        return match std::fs::read_to_string(&path) {
            Ok(current) if current == doc => {
                println!("maquina: {} matches the table", path.display());
                0
            }
            Ok(_) => {
                eprintln!(
                    "maquina: error: {} differs from the table (run `relay maquina`)",
                    path.display()
                );
                1
            }
            Err(_) => {
                eprintln!(
                    "maquina: error: {} is missing (run `relay maquina`)",
                    path.display()
                );
                1
            }
        };
    }
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            eprintln!("maquina: error: could not create {}", parent.display());
            return 1;
        }
    }
    match std::fs::write(&path, &doc) {
        Ok(()) => {
            println!("maquina: wrote {} ({} bytes)", path.display(), doc.len());
            0
        }
        Err(e) => {
            eprintln!("maquina: error: could not write {}: {e}", path.display());
            1
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| (*x).to_string()).collect()
    }

    /// Throwaway checkout root, unique per test (unit tests share one process).
    fn checkout(name: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("relay-maquina-{name}-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn repo_args(dir: &std::path::Path, extra: &[&str]) -> Vec<String> {
        let mut args = vec!["--repo".to_string(), dir.to_string_lossy().into_owned()];
        args.extend(extra.iter().map(|x| (*x).to_string()));
        args
    }

    #[test]
    fn known_flags_parse_and_bad_combos_do_not() {
        assert!(flags(&v(&[])).is_some());
        assert!(flags(&v(&["--check"])).is_some());
        assert!(flags(&v(&["--repo", "/r"])).is_some());
        assert!(flags(&v(&["--prompt"])).is_some());
        assert!(flags(&v(&["--nope"])).is_none());
        assert!(flags(&v(&["extra"])).is_none());
        assert!(flags(&v(&["--repo"])).is_none());
        assert!(flags(&v(&["--prompt", "--check"])).is_none());
        assert!(flags(&v(&["--check", "--stdout"])).is_none());
    }

    #[test]
    fn repo_flag_wins_over_discovery() {
        assert_eq!(repo_of(&v(&["--repo", "/r"])), Some(PathBuf::from("/r")));
    }

    #[test]
    fn usage_is_exit_two() {
        assert_eq!(run(&v(&["--nope"])), 2);
        assert_eq!(run(&v(&["--repo"])), 2);
    }

    #[test]
    fn write_is_byte_identical_to_stdout_and_passes_check() {
        let dir = checkout("write");
        assert_eq!(run(&repo_args(&dir, &[])), 0, "write exits zero");
        let written = std::fs::read_to_string(dir.join(relay_core::maquina::DOC_PATH)).unwrap();
        // `--stdout` prints `render_doc` itself, so the written file must
        // equal it byte for byte.
        assert_eq!(Some(written.clone()), relay_core::maquina::render_doc());
        assert_eq!(run(&repo_args(&dir, &["--stdout"])), 0, "stdout exits zero");
        assert_eq!(run(&repo_args(&dir, &["--check"])), 0, "check exits zero");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_fails_on_a_hand_edited_file() {
        let dir = checkout("edited");
        assert_eq!(run(&repo_args(&dir, &[])), 0, "write exits zero");
        std::fs::write(
            dir.join(relay_core::maquina::DOC_PATH),
            "# edited by hand\n",
        )
        .unwrap();
        assert_eq!(
            run(&repo_args(&dir, &["--check"])),
            1,
            "check rejects a hand edit"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_on_a_missing_file_fails() {
        let dir = checkout("missing");
        assert_eq!(run(&repo_args(&dir, &["--check"])), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prompt_names_the_writer_rule() {
        let dir = checkout("prompt");
        assert_eq!(run(&repo_args(&dir, &["--prompt"])), 0, "prompt exits zero");
        let section = relay_core::maquina::prompt_section().unwrap();
        assert!(section.contains("relay-log"), "names the single writer");
        assert!(section.contains("eventos.db"), "names the event store");
        assert!(
            section.contains("crates/relay-core/src/maquina.rs"),
            "points at the table"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
