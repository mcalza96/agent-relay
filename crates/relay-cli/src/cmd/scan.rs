//! `relay scan decidir` (ESCANEO-ACOTADO): the nucleus verdict every
//! harness pre-tool hook calls before a shell command.
//!
//! * `decidir --comando CMD [--worktree DIR] [--home DIR]` asks
//!   [`relay_core::unbounded_scan::scan_reason`]: a recursive walk (`find`,
//!   `grep -r`, `rg`, `du`, `ls -R`, `tree`, `fd`) rooted outside the dev
//!   worktree prints the `bloqueado:` line naming the bounded root
//!   (`~/.cargo/registry`, `<worktree>/node_modules`, or the worktree);
//!   anything else prints nothing.
//!
//! Fail-open by design, like `relay lectura decidir`: a missing command,
//! bad usage, or an unresolvable worktree prints nothing and exits 0, so
//! the guard never blocks a shell command over infrastructure. The hook
//! blocks only on a `bloqueado:` line on stdout.

use std::path::PathBuf;

use crate::args::tomar_o_igual as valor;

/// `relay scan decidir ...`: always 0 (fail-open, see above).
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("decidir") => decidir(&args[1..]),
        _ => 0,
    }
}

/// Home for the verdict: `--home` wins, else the portable resolution
/// (`HOME`, `USERPROFILE`, `HOMEDRIVE`/`HOMEPATH`), else empty (home
/// spellings still block on their spelling alone).
fn home(args: &[String]) -> String {
    if let Some(flag) = valor(args, "--home") {
        if !flag.trim().is_empty() {
            return flag;
        }
    }
    if let Some(dir) = relay_core::fs::home_dir() {
        let home = dir.to_string_lossy().into_owned();
        if !home.trim().is_empty() {
            return home;
        }
    }
    relay_core::entorno::casa()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn decidir(args: &[String]) -> i32 {
    let command = valor(args, "--comando").unwrap_or_default();
    if command.trim().is_empty() {
        return 0;
    }
    let worktree = valor(args, "--worktree")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let home = home(args);
    if let Some(reason) =
        relay_core::unbounded_scan::scan_reason(&command, &worktree.to_string_lossy(), &home)
    {
        println!("{reason}");
    }
    0
}
