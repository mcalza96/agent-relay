//! Install surface of the daemon (RUST-50): instant format, log cap,
//! plist preview and registry decode.
//!
//! Printing and reading only. The real install (`relay motor instalar`
//! without `--seco`) writes one plist per machine; the dev never runs it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use relay_config::leer_registro;

/// Label of the motor job (RUST-50).
pub const MOTOR_LABEL: &str = "cl.jitdata.relay.motor";

/// Label of the retired Python job (RUST-53A2).
pub const LEGACY_LABEL: &str = "cl.jitdata.relay.fondo";

/// Motor state inside `<gestion>/.sesiones/`.
pub const DIR_ESTADO: &str = "motor";

/// Cap of the daemon log, in lines.
pub const TOPE_LOG: usize = 2000;

/// Days to civil date (Howard Hinnant, reverse of the wall clock).
fn civil_desde_dias(dias: i64) -> (i64, u32, u32) {
    let z = dias + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Epoch seconds to `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn instante_de(ahora: f64) -> String {
    let secs = ahora as i64;
    let (y, m, d) = civil_desde_dias(secs.div_euclid(86400));
    let resto = secs.rem_euclid(86400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        resto / 3600,
        resto % 3600 / 60,
        resto % 60
    )
}

/// Trims a log to its last `tope` lines, best-effort.
pub fn recortar_log(camino: &Path, tope: usize) {
    let Ok(texto) = std::fs::read_to_string(camino) else {
        return;
    };
    let lineas: Vec<&str> = texto.lines().collect();
    if lineas.len() > tope {
        let _ = std::fs::write(camino, lineas[lineas.len() - tope..].join("\n") + "\n");
    }
}

/// The single per-machine plist: every registered project is served by one
/// daemon reading the same registry. Printing only; never writes.
/// `self_hosted` carries `SCRUM_SELF_HOSTED` to the launcher the motor runs:
/// without it a self-hosted project fails the canonical-entries check.
#[must_use]
pub fn plist(binario: &str, casa: &str, path_gate: &str, self_hosted: &str) -> String {
    let label = MOTOR_LABEL;
    let auto = if self_hosted.is_empty() {
        String::new()
    } else {
        format!("\t\t<key>SCRUM_SELF_HOSTED</key>\n\t\t<string>{self_hosted}</string>\n")
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{label}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{binario}</string>
		<string>motor</string>
	</array>
	<key>EnvironmentVariables</key>
	<dict>
		<key>AGENT_RELAY_DIR</key>
		<string>{casa}</string>
		<key>PATH</key>
		<string>{path_gate}</string>
{auto}	</dict>
	<key>KeepAlive</key>
	<true/>
	<key>RunAtLoad</key>
	<true/>
</dict>
</plist>
"#
    )
}

/// Registry decoded for the `--seco` preview.
#[must_use]
pub fn proyectos_de(casa: &Path) -> Vec<HashMap<String, String>> {
    leer_registro(&casa.join("proyectos.toml"))
        .map(|r| {
            r.lista()
                .into_iter()
                .map(|e| {
                    HashMap::from([
                        ("repo".to_string(), e.repo.clone()),
                        ("gestion".to_string(), e.gestion.clone()),
                    ])
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Directory of the per-machine plists.
#[must_use]
pub fn agents_dir(home: &Path) -> PathBuf {
    home.join("Library").join("LaunchAgents")
}

/// One install step: `--seco` prints it, the real path runs it.
pub enum InstallAction {
    /// Writes the motor plist.
    WriteMotor {
        /// Destination plist.
        dest: PathBuf,
        /// Plist text.
        text: String,
    },
    /// Loads the motor plist with launchd.
    LoadMotor {
        /// Installed plist.
        dest: PathBuf,
    },
    /// Unloads the legacy Python plist with launchd (best-effort).
    UnloadLegacy {
        /// Installed plist.
        dest: PathBuf,
    },
    /// Removes the legacy Python plist.
    RemoveLegacy {
        /// Installed plist.
        dest: PathBuf,
    },
}

/// Full install plan (RUST-53A2): the motor plist goes in, and with
/// `remove_legacy` the Python job goes out. Pure: tests snapshot it.
#[must_use]
pub fn install_plan(
    home: &Path,
    binary: &str,
    casa: &str,
    path_gate: &str,
    self_hosted: &str,
    remove_legacy: bool,
) -> Vec<InstallAction> {
    let agents = agents_dir(home);
    let motor = agents.join(format!("{MOTOR_LABEL}.plist"));
    let mut plan = vec![
        InstallAction::WriteMotor {
            dest: motor.clone(),
            text: plist(binary, casa, path_gate, self_hosted),
        },
        InstallAction::LoadMotor { dest: motor },
    ];
    if remove_legacy {
        let legacy = agents.join(format!("{LEGACY_LABEL}.plist"));
        plan.push(InstallAction::UnloadLegacy {
            dest: legacy.clone(),
        });
        plan.push(InstallAction::RemoveLegacy { dest: legacy });
    }
    plan
}

/// One-line preview of each action for `--seco`.
#[must_use]
pub fn describe(action: &InstallAction) -> String {
    match action {
        InstallAction::WriteMotor { dest, .. } => format!("write {}", dest.display()),
        InstallAction::LoadMotor { dest } => format!("load -w {}", dest.display()),
        InstallAction::UnloadLegacy { dest } => format!("unload -w {}", dest.display()),
        InstallAction::RemoveLegacy { dest } => format!("remove {}", dest.display()),
    }
}
