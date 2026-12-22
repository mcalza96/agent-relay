//! `relay motor instalar` runner (RUST-53A2).
//!
//! `--seco` prints the plan from
//! [`relay_engine_base::instalacion::install_plan`]; the real path installs
//! the [`ServiceSpec`](relay_engine_base::instalacion::ServiceSpec) through
//! the one platform function
//! (`instalacion::install_service`) and never names launchd or the Task
//! Scheduler itself. The dev never runs the real path.

use relay_engine_base::instalacion::ServiceSpec;
#[cfg(not(target_os = "linux"))]
use relay_engine_base::instalacion::{describe, InstallAction};

/// Prints the plan: one action line each, with the motor plist text after
/// its `write` line. Linux prints its unit instead ([`print_unit`]).
#[cfg(not(target_os = "linux"))]
pub fn print_plan(plan: &[InstallAction]) {
    for action in plan {
        println!("{}", describe(action));
        if let InstallAction::WriteMotor { text, .. } = action {
            print!("{text}");
        }
    }
}

/// Linux `--seco`: the unit path and text, nothing written.
#[cfg(target_os = "linux")]
pub fn print_unit(home: &std::path::Path, spec: &ServiceSpec) {
    use relay_engine_base::instalacion::{systemd_unit_from_spec, systemd_unit_path};
    println!("write {}", systemd_unit_path(home, spec).display());
    print!("{}", systemd_unit_from_spec(spec));
}

/// Installs `spec`; with `remove_legacy` the retired job comes out too.
/// Returns the process exit code.
pub fn execute(spec: &ServiceSpec, remove_legacy: bool) -> i32 {
    if let Err(e) = relay_engine_base::instalacion::install_service(spec) {
        eprintln!("relay motor instalar: {e}");
        return 1;
    }
    println!("installed {}", spec.label);
    if remove_legacy {
        let legacy = relay_engine_base::instalacion::legacy_spec();
        if let Err(e) = relay_engine_base::instalacion::uninstall_service(&legacy) {
            eprintln!("relay motor instalar: cannot remove {} ({e})", legacy.label);
            return 1;
        }
        println!("removed {}", legacy.label);
    }
    0
}

/// Uninstalls `spec`. Returns the process exit code.
pub fn execute_uninstall(spec: &ServiceSpec) -> i32 {
    match relay_engine_base::instalacion::uninstall_service(spec) {
        Ok(()) => {
            println!("removed {}", spec.label);
            0
        }
        Err(e) => {
            eprintln!("relay motor desinstalar: {e}");
            1
        }
    }
}
