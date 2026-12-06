//! `relay motor instalar` runner (RUST-53A2).
//!
//! The plan comes from [`relay_engine::instalacion::install_plan`]; `--seco`
//! prints it, the real path runs it. The dev never runs the real path:
//! it writes the per-machine plist and shells out to `launchctl`.

use relay_engine::instalacion::{describe, InstallAction};

/// Prints the plan: one action line each, with the motor plist text after
/// its `write` line.
pub fn print_plan(plan: &[InstallAction]) {
    for action in plan {
        println!("{}", describe(action));
        if let InstallAction::WriteMotor { text, .. } = action {
            print!("{text}");
        }
    }
}

/// Runs the plan; returns the process exit code.
pub fn execute(plan: &[InstallAction]) -> i32 {
    for action in plan {
        match action {
            InstallAction::WriteMotor { dest, text } => {
                if std::fs::create_dir_all(dest.parent().unwrap_or(std::path::Path::new(".")))
                    .and_then(|_| std::fs::write(dest, text))
                    .is_err()
                {
                    eprintln!("relay motor instalar: cannot write {}", dest.display());
                    return 1;
                }
                println!("{}", dest.display());
            }
            InstallAction::LoadMotor { dest } => {
                let loaded = std::process::Command::new("launchctl")
                    .args(["load", "-w", &dest.to_string_lossy()])
                    .status()
                    .is_ok_and(|status| status.success());
                if !loaded {
                    eprintln!("relay motor instalar: cannot load {}", dest.display());
                    return 1;
                }
            }
            InstallAction::UnloadLegacy { dest } => {
                // Best-effort: the job may not be loaded.
                let _ = std::process::Command::new("launchctl")
                    .args(["unload", "-w", &dest.to_string_lossy()])
                    .status();
            }
            InstallAction::RemoveLegacy { dest } => match std::fs::remove_file(dest) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    eprintln!(
                        "relay motor instalar: cannot remove {} ({e})",
                        dest.display()
                    );
                    return 1;
                }
            },
        }
    }
    0
}
