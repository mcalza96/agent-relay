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

/// Checkout root: `--repo` or the first ancestor with `scripts/cli/relay.py`.
fn repo_of(args: &[String]) -> Option<PathBuf> {
    let mut repo: Option<PathBuf> = None;
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--repo" {
            repo = args.next().map(PathBuf::from);
        }
    }
    repo.or_else(crate::enrutador::raiz_repo)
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

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| (*x).to_string()).collect()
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
    fn prompt_prints_the_writer_rule() {
        assert_eq!(run(&v(&["--prompt"])), 0);
    }

    #[test]
    fn write_then_check_roundtrips() {
        let dir = std::env::temp_dir().join(format!("relay-maquina-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let args = v(&["--repo", repo.to_str().unwrap()]);
        assert_eq!(run(&args), 0);
        let doc = std::fs::read_to_string(repo.join(relay_core::maquina::DOC_PATH)).unwrap();
        assert_eq!(Some(doc), relay_core::maquina::render_doc());
        let mut check = args.clone();
        check.push("--check".to_string());
        assert_eq!(run(&check), 0);
        std::fs::write(repo.join(relay_core::maquina::DOC_PATH), "tampered\n").unwrap();
        assert_eq!(run(&check), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_on_a_missing_file_fails() {
        let dir =
            std::env::temp_dir().join(format!("relay-maquina-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let args = v(&["--repo", dir.to_str().unwrap(), "--check"]);
        assert_eq!(run(&args), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
