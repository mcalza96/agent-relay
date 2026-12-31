//! Install surface of the daemon: log cap, plist preview and registry decode.
//!
//! Printing and reading only. The real install (`relay motor instalar`
//! without `--seco`) writes one plist per machine; the dev never runs it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use relay_config::leer_registro;

/// Label of the motor job.
pub const MOTOR_LABEL: &str = "cl.jitdata.relay.motor";

/// Label of the retired Python job.
pub const LEGACY_LABEL: &str = "cl.jitdata.relay.fondo";

/// Motor state inside `<gestion>/.sesiones/`.
pub const DIR_ESTADO: &str = "motor";

/// Cap of the daemon log, in lines.
pub const TOPE_LOG: usize = 2000;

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

/// One service the same way on every platform: label, command, env and
/// log. launchd renders it as a plist (the log is launchd's business
/// there and stays out of the plist, byte for byte); the Windows Task
/// Scheduler renders it as a task definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceSpec {
    /// Service/task name (`MOTOR_LABEL` for the motor).
    pub label: String,
    /// Program and arguments (`[binary, "motor"]` for the motor).
    pub command: Vec<String>,
    /// Environment handed to the command, in order.
    pub env: Vec<(String, String)>,
    /// File the command's output is appended to (Windows task only;
    /// `None` leaves the task's output nowhere).
    pub log: Option<PathBuf>,
}

/// The motor as a [`ServiceSpec`]: one daemon for the whole machine,
/// reading the registry at `casa`. `self_hosted` carries
/// `AGENT_RELAY_SELF_HOSTED` to the launcher the motor runs: without it a
/// self-hosted project fails the canonical-entries check.
#[must_use]
pub fn motor_spec(binary: &str, casa: &str, path_gate: &str, self_hosted: &str) -> ServiceSpec {
    let mut env = vec![
        ("AGENT_RELAY_CASA".to_string(), casa.to_string()),
        ("PATH".to_string(), path_gate.to_string()),
    ];
    if !self_hosted.is_empty() {
        env.push((
            "AGENT_RELAY_SELF_HOSTED".to_string(),
            self_hosted.to_string(),
        ));
    }
    ServiceSpec {
        label: MOTOR_LABEL.to_string(),
        command: vec![binary.to_string(), "motor".to_string()],
        env,
        log: Some(PathBuf::from(casa).join("motor.log")),
    }
}

/// Names the installed motor file may carry the self-hosted value under,
/// new name first: the migration reads either, but writes only the new
/// one. This is migration of the generated file, not an alias: no reader
/// (the launcher's `auto_hospedado`, say) accepts the old name.
const SELF_HOSTED_NOMBRES: [&str; 2] = ["AGENT_RELAY_SELF_HOSTED", "SCRUM_SELF_HOSTED"];

/// The self-hosted value an already-installed motor file (plist or
/// systemd unit text) carries, under the new name if present, else the
/// old one; `None` when the text carries neither.
#[must_use]
pub fn valor_self_hosted(texto: &str) -> Option<String> {
    SELF_HOSTED_NOMBRES
        .iter()
        .find_map(|nombre| valor_en_plist(texto, nombre).or_else(|| valor_en_unit(texto, nombre)))
}

/// The value the install must write for `AGENT_RELAY_SELF_HOSTED`: the
/// environment's when it carries one, else the value the already-installed
/// motor plist/unit holds (under either name), else empty. An install on a
/// machine that only has the old name — in the generated file and the
/// shell alike — must not rewrite that file without the key: the motor
/// would lose the self-hosted project it serves. The rewritten file always
/// carries the new name ([`motor_spec`]).
#[must_use]
pub fn self_hosted_para_instalar(home: &Path, desde_entorno: Option<&str>) -> String {
    if let Some(valor) = desde_entorno.filter(|v| !v.is_empty()) {
        return valor.to_string();
    }
    let instalados = [
        agents_dir(home).join(format!("{MOTOR_LABEL}.plist")),
        home.join(".config")
            .join("systemd")
            .join("user")
            .join("relay-motor.service"),
    ];
    for ruta in instalados {
        if let Ok(texto) = std::fs::read_to_string(&ruta) {
            if let Some(valor) = valor_self_hosted(&texto) {
                return valor;
            }
        }
    }
    String::new()
}

/// `<key>`nombre`</key>` followed by its `<string>`value`</string>` in a plist.
fn valor_en_plist(texto: &str, nombre: &str) -> Option<String> {
    let resto = texto.split(&format!("<key>{nombre}</key>")).nth(1)?;
    let ini = resto.find("<string>")? + "<string>".len();
    let fin = resto[ini..].find("</string>")? + ini;
    let valor = resto[ini..fin]
        .trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    (!valor.is_empty()).then_some(valor)
}

/// `Environment="NOMBRE=valor"` assignments in a systemd unit, undoing
/// [`systemd_quote`]'s escapes.
fn valor_en_unit(texto: &str, nombre: &str) -> Option<String> {
    for linea in texto.lines() {
        let Some(resto) = linea.trim().strip_prefix("Environment=") else {
            continue;
        };
        for asignacion in asignaciones_env(resto) {
            if let Some((clave, valor)) = asignacion.split_once('=') {
                if clave == nombre && !valor.is_empty() {
                    return Some(valor.to_string());
                }
            }
        }
    }
    None
}

/// Splits one `Environment=` value into its assignments: quoted words
/// (without the quotes, escapes undone), split on unquoted whitespace.
fn asignaciones_env(resto: &str) -> Vec<String> {
    let mut palabras = Vec::new();
    let mut actual = String::new();
    let mut dentro = false;
    let mut escapado = false;
    for c in resto.chars() {
        if escapado {
            actual.push(c);
            escapado = false;
        } else if c == '\\' && dentro {
            escapado = true;
        } else if c == '"' {
            dentro = !dentro;
        } else if c.is_whitespace() && !dentro {
            if !actual.is_empty() {
                palabras.push(std::mem::take(&mut actual));
            }
        } else {
            actual.push(c);
        }
    }
    if escapado {
        actual.push('\\');
    }
    if !actual.is_empty() {
        palabras.push(actual);
    }
    palabras.iter().map(|p| p.replace("%%", "%")).collect()
}

/// The retired Python job as a spec (label only: uninstalling needs
/// nothing else).
#[must_use]
pub fn legacy_spec() -> ServiceSpec {
    ServiceSpec {
        label: LEGACY_LABEL.to_string(),
        command: Vec::new(),
        env: Vec::new(),
        log: None,
    }
}

/// The launchd rendering of a spec. For [`motor_spec`] this is byte for
/// byte the plist the installer has always written (golden test in
/// `child_runner`): label, program arguments, environment, KeepAlive,
/// RunAtLoad, plus `AbandonProcessGroup` so a motor restart does not
/// take the processes the motor spawned (devs and their watchers) with
/// it — the launchd twin of systemd's `KillMode=process`.
#[must_use]
pub fn plist_from_spec(spec: &ServiceSpec) -> String {
    let args: String = spec
        .command
        .iter()
        .map(|a| format!("\t\t<string>{a}</string>\n"))
        .collect();
    let env: String = spec
        .env
        .iter()
        .map(|(k, v)| format!("\t\t<key>{k}</key>\n\t\t<string>{v}</string>\n"))
        .collect();
    let label = &spec.label;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{label}</string>
	<key>ProgramArguments</key>
	<array>
{args}	</array>
	<key>EnvironmentVariables</key>
	<dict>
{env}	</dict>
	<key>KeepAlive</key>
	<true/>
	<key>RunAtLoad</key>
	<true/>
	<key>AbandonProcessGroup</key>
	<true/>
</dict>
</plist>
"#
    )
}

/// Quotes one word of an `ExecStart=`/`Environment=` line for systemd:
/// double quotes, with `\\`, `"` escaped and `%` doubled (specifiers).
fn systemd_quote(word: &str) -> String {
    let mut out = String::with_capacity(word.len() + 2);
    out.push('"');
    for c in word.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The systemd `--user` rendering of a spec: same label, command, env and
/// log as launchd and the Task Scheduler. Restarts always (launchd's
/// KeepAlive) and starts at login (`default.target`, launchd's RunAtLoad).
/// `KillMode=process` (REINICIO-MOTOR-NO-MATA-DEVS): systemd's default
/// `control-group` would kill every dev and watcher the motor spawned
/// when the service restarts; `process` stops only the motor itself.
#[must_use]
pub fn systemd_unit_from_spec(spec: &ServiceSpec) -> String {
    let exec: Vec<String> = spec.command.iter().map(|a| systemd_quote(a)).collect();
    let env: String = spec
        .env
        .iter()
        .map(|(k, v)| format!("Environment={}\n", systemd_quote(&format!("{k}={v}"))))
        .collect();
    let log = spec.log.as_ref().map_or_else(String::new, |l| {
        let l = relay_core::fs::ruta_externa(l);
        format!("StandardOutput=append:{l}\nStandardError=append:{l}\n")
    });
    let label = &spec.label;
    let exec = exec.join(" ");
    format!(
        "[Unit]\nDescription={label}\n\n[Service]\nExecStart={exec}\n{env}{log}Restart=always\nKillMode=process\n\n[Install]\nWantedBy=default.target\n"
    )
}

/// The unit file name of `spec`: `relay-motor.service` for the motor.
#[must_use]
pub fn systemd_unit_name(spec: &ServiceSpec) -> String {
    if spec.label == MOTOR_LABEL {
        "relay-motor.service".to_string()
    } else {
        format!("{}.service", spec.label)
    }
}

/// Where the user unit of `spec` lives: `~/.config/systemd/user/`.
#[must_use]
pub fn systemd_unit_path(home: &Path, spec: &ServiceSpec) -> PathBuf {
    home.join(".config")
        .join("systemd")
        .join("user")
        .join(systemd_unit_name(spec))
}

/// The single per-machine plist: every registered project is served by one
/// daemon reading the same registry. Printing only; never writes.
/// `self_hosted` carries `AGENT_RELAY_SELF_HOSTED` to the launcher the motor runs:
/// without it a self-hosted project fails the canonical-entries check.
#[must_use]
pub fn plist(binario: &str, casa: &str, path_gate: &str, self_hosted: &str) -> String {
    plist_from_spec(&motor_spec(binario, casa, path_gate, self_hosted))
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
    /// Unloads the retired job's plist with launchd (best-effort).
    UnloadLegacy {
        /// Installed plist.
        dest: PathBuf,
    },
    /// Removes the retired job's plist.
    RemoveLegacy {
        /// Installed plist.
        dest: PathBuf,
    },
}

/// Full install plan: the motor plist goes in, and with
/// `remove_legacy` the retired job goes out. Pure: tests snapshot it.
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

/// Installs `spec` as a service: launchd on macOS (the plist, then
/// `launchctl load -w`), a systemd `--user` unit on Linux, a Task Scheduler task on Windows. The one
/// function both `relay motor install` and the legacy sweep go through;
/// no other code names the platform's service machinery.
pub fn install_service(spec: &ServiceSpec) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        install_service_macos(spec)
    }
    #[cfg(target_os = "linux")]
    {
        install_service_linux(spec)
    }
    #[cfg(windows)]
    {
        install_service_windows(spec)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = spec;
        Err("service install is not supported on this platform".to_string())
    }
}

/// Removes `spec`'s service: launchd unloads and forgets the plist on
/// macOS, systemd disables and removes the unit on Linux (an unload failure is best-effort, like the old legacy sweep),
/// Task Scheduler deletes the task on Windows.
pub fn uninstall_service(spec: &ServiceSpec) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        uninstall_service_macos(spec)
    }
    #[cfg(target_os = "linux")]
    {
        uninstall_service_linux(spec)
    }
    #[cfg(windows)]
    {
        uninstall_service_windows(spec)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = spec;
        Err("service uninstall is not supported on this platform".to_string())
    }
}

/// What the service machinery says about one installed service: the
/// service file is written (`instalado`) and the platform holds the
/// service (`encendido`: a loaded launchd label, an active systemd
/// unit, a running Task Scheduler task — created is not running).
/// The one status reading `relay motor` already makes at install
/// time, exposed read-only so `relay setup --check` never grows a
/// second one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EstadoServicio {
    pub instalado: bool,
    pub encendido: bool,
}

/// Reads [`EstadoServicio`] of `spec` through the same platform probes
/// the install path uses to prove a load (`etiqueta_cargada`,
/// `systemctl is-active`, `service_exists_windows` for existence and
/// `service_running_windows` for running) plus the service file
/// each platform writes. Read-only: nothing is loaded, started or
/// written.
#[must_use]
pub fn estado_servicio(spec: &ServiceSpec) -> EstadoServicio {
    #[cfg(target_os = "macos")]
    {
        let instalado = servicio_home()
            .map(|home| plist_path(&home, spec).is_file())
            .unwrap_or(false);
        EstadoServicio {
            instalado,
            encendido: etiqueta_cargada(&spec.label),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let instalado = servicio_home()
            .map(|home| systemd_unit_path(&home, spec).is_file())
            .unwrap_or(false);
        let encendido = systemctl(&["is-active", "--quiet", &systemd_unit_name(spec)])
            .is_ok_and(|estado| estado.success());
        EstadoServicio {
            instalado,
            encendido,
        }
    }
    #[cfg(windows)]
    {
        let existe = service_exists_windows(&spec.label);
        EstadoServicio {
            instalado: existe,
            encendido: existe && service_running_windows(&spec.label),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = spec;
        EstadoServicio {
            instalado: false,
            encendido: false,
        }
    }
}

/// Whether this Linux machine has no reachable systemd user session
/// (some WSL and container setups): `systemctl --user` cannot connect
/// to the user manager there, so installing the motor service through
/// it can only fail the same way again. Read-only probe
/// (`show-environment` over a captured, discarded output — `--check`
/// prints nothing but its rows); `false` off Linux, where the notion
/// does not apply. A missing `systemctl` also counts as no session.
#[must_use]
pub fn sin_sesion_systemd_usuario() -> bool {
    #[cfg(target_os = "linux")]
    {
        match std::process::Command::new("systemctl")
            .arg("--user")
            .arg("show-environment")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            Ok(estado) => !estado.success(),
            Err(_) => true,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// The plist path of `spec` under `home`'s LaunchAgents.
#[cfg(target_os = "macos")]
fn plist_path(home: &Path, spec: &ServiceSpec) -> PathBuf {
    agents_dir(home).join(format!("{}.plist", spec.label))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn servicio_home() -> Result<PathBuf, String> {
    relay_core::entorno::casa().ok_or_else(|| "no home directory".to_string())
}

/// The only `launchctl` in the workspace: load the freshly written plist.
#[cfg(target_os = "macos")]
fn launchctl(args: &[String]) -> Result<std::process::ExitStatus, String> {
    std::process::Command::new("launchctl")
        .args(args)
        .status()
        .map_err(|e| format!("cannot run launchctl ({e})"))
}

/// Top (bound) for waiting out an unload: polling `launchctl list` until
/// the label leaves. A reload that runs past it fails loudly instead of
/// loading over a still-live job (which is how the old job kept running
/// with the old environment).
#[cfg(target_os = "macos")]
const ESPERA_DESCARGA: std::time::Duration = std::time::Duration::from_secs(5);

/// True when launchd holds `label` (`launchctl list <label>` succeeds).
/// The child's output is discarded: `list` prints the job's whole
/// plist, and callers that only probe (the `--check` reading, the
/// unload wait) must not leak it -- `--json` prints nothing but its
/// JSON. `load`/`unload` keep going through [`launchctl`], which
/// inherits the terminal so their own output still shows. A launchctl
/// that cannot even run counts as not loaded here; the load that
/// follows surfaces that failure on its own.
#[cfg(target_os = "macos")]
fn etiqueta_cargada(label: &str) -> bool {
    std::process::Command::new("launchctl")
        .args(["list", label])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|estado| estado.success())
}

/// Waits, with a top, for `label` to leave launchd after an unload.
#[cfg(target_os = "macos")]
fn esperar_descargado(label: &str) -> Result<(), String> {
    let inicio = std::time::Instant::now();
    while etiqueta_cargada(label) {
        if inicio.elapsed() >= ESPERA_DESCARGA {
            return Err(format!(
                "launchctl unload did not remove {label} within {}s",
                ESPERA_DESCARGA.as_secs()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn install_service_macos(spec: &ServiceSpec) -> Result<(), String> {
    let home = servicio_home()?;
    let dest = plist_path(&home, spec);
    if let Some(padre) = dest.parent() {
        std::fs::create_dir_all(padre)
            .map_err(|e| format!("cannot create {} ({e})", padre.display()))?;
    }
    // Reload, do not just load: a label launchd already holds makes
    // `load` fail (or no-op) and the old job keeps running with the old
    // environment. Unload it first and wait for the label to disappear,
    // with a top, before writing and loading the new plist.
    if etiqueta_cargada(&spec.label) {
        launchctl(&[
            "unload".to_string(),
            "-w".to_string(),
            dest.to_string_lossy().into_owned(),
        ])?;
        esperar_descargado(&spec.label)?;
    }
    std::fs::write(&dest, plist_from_spec(spec))
        .map_err(|e| format!("cannot write {} ({e})", dest.display()))?;
    let estado = launchctl(&[
        "load".to_string(),
        "-w".to_string(),
        dest.to_string_lossy().into_owned(),
    ])?;
    if !estado.success() {
        return Err(format!("launchctl load failed for {}", dest.display()));
    }
    // `launchctl load` can exit 0 without loading anything: the proof is
    // the label actually being held, not the exit status.
    if !etiqueta_cargada(&spec.label) {
        return Err(format!("launchctl load did not load {}", spec.label));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn uninstall_service_macos(spec: &ServiceSpec) -> Result<(), String> {
    let home = servicio_home()?;
    let dest = plist_path(&home, spec);
    // Best-effort: the job may not be loaded.
    let _ = launchctl(&[
        "unload".to_string(),
        "-w".to_string(),
        dest.to_string_lossy().into_owned(),
    ]);
    match std::fs::remove_file(&dest) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {} ({e})", dest.display())),
    }
}

/// The only `systemctl` in the workspace.
#[cfg(target_os = "linux")]
fn systemctl(args: &[&str]) -> Result<std::process::ExitStatus, String> {
    std::process::Command::new("systemctl")
        .arg("--user")
        .args(args)
        .status()
        .map_err(|e| format!("cannot run systemctl ({e})"))
}

#[cfg(target_os = "linux")]
fn install_service_linux(spec: &ServiceSpec) -> Result<(), String> {
    let home = servicio_home()?;
    let dest = systemd_unit_path(&home, spec);
    if let Some(padre) = dest.parent() {
        std::fs::create_dir_all(padre)
            .map_err(|e| format!("cannot create {} ({e})", padre.display()))?;
    }
    std::fs::write(&dest, systemd_unit_from_spec(spec))
        .map_err(|e| format!("cannot write {} ({e})", dest.display()))?;
    let nombre = systemd_unit_name(spec);
    if !systemctl(&["daemon-reload"])?.success() {
        return Err("systemctl --user daemon-reload failed".to_string());
    }
    if !systemctl(&["enable", &nombre])?.success() {
        return Err(format!("systemctl --user enable {nombre} failed"));
    }
    // Reload, do not just start: `enable --now` leaves an already-running
    // unit on its old definition and environment, same hole as launchd.
    // `restart` stops and starts it (and starts it when it was down), so
    // the motor that comes up is always the one just written.
    if !systemctl(&["restart", &nombre])?.success() {
        return Err(format!("systemctl --user restart {nombre} failed"));
    }
    if !systemctl(&["is-active", "--quiet", &nombre])?.success() {
        return Err(format!(
            "systemctl --user is-active {nombre} failed: unit is not active"
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn uninstall_service_linux(spec: &ServiceSpec) -> Result<(), String> {
    let home = servicio_home()?;
    let dest = systemd_unit_path(&home, spec);
    // Best-effort: the unit may not be enabled.
    let _ = systemctl(&["disable", "--now", &systemd_unit_name(spec)]);
    match std::fs::remove_file(&dest) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot remove {} ({e})", dest.display())),
    }
    let _ = systemctl(&["daemon-reload"]);
    Ok(())
}

/// XML-escapes one text node for the task definition.
#[cfg(any(windows, test))]
fn xml_escape(texto: &str) -> String {
    texto
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The Task Scheduler definition of `spec`: a logon trigger (the machine
/// comes up with the motor), restart-on-failure (a crash revives the
/// motor without a logon — the piece plain `schtasks /SC ONLOGON`
/// cannot ask for, which is why the definition goes through `/XML`
/// instead of the trigger shortcut), unlimited runtime, and the command
/// wrapped so the spec's env and log survive: Task Scheduler actions
/// carry no environment block. A `"` or newline in any piece cannot be
/// quoted safely for `cmd`, so it is rejected instead of mangled.
#[cfg(any(windows, test))]
fn task_xml(spec: &ServiceSpec) -> Result<String, String> {
    if spec.command.is_empty() {
        return Err("service spec has no command".to_string());
    }
    let mut piezas: Vec<&str> = spec.command.iter().map(String::as_str).collect();
    piezas.extend(spec.env.iter().flat_map(|(k, v)| [k.as_str(), v.as_str()]));
    let log_txt = spec.log.as_ref().map(|l| l.to_string_lossy().into_owned());
    if let Some(log) = &log_txt {
        piezas.push(log);
    }
    if let Some(mala) = piezas
        .iter()
        .find(|p| p.contains('"') || p.contains('\n') || p.contains('\r'))
    {
        return Err(format!(
            "service spec piece cannot be quoted for the task: {mala:?}"
        ));
    }
    let mut linea = String::new();
    for (clave, valor) in &spec.env {
        linea.push_str(&format!("set \"{clave}={valor}\"&& "));
    }
    linea.push_str(
        &spec
            .command
            .iter()
            .map(|a| format!("\"{a}\""))
            .collect::<Vec<_>>()
            .join(" "),
    );
    if let Some(log) = &spec.log {
        linea.push_str(&format!(" >> \"{}\" 2>&1", log.display()));
    }
    // Without `/C` cmd ignores the line and opens an idle interactive
    // interpreter, so the task never runs its command. With `/S`, cmd
    // strips only the first and last quote of `/C "<linea>"`.
    let argumentos = xml_escape(&format!("/D /S /C \"{linea}\""));
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>3</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>cmd.exe</Command>
      <Arguments>{argumentos}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    ))
}

/// Encode `text` as UTF-16LE with a BOM: the only encoding Task
/// Scheduler accepts for `/XML` files. UTF-8 is rejected with
/// `unable to switch the encoding`, so the bytes must match the
/// `encoding="UTF-16"` declaration in `task_xml`.
#[cfg(any(windows, test))]
fn utf16le_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// Arguments to start the task right after creating it: on demand is
/// allowed by the definition (`AllowStartOnDemand`), and
/// `MultipleInstancesPolicy` `IgnoreNew` keeps a reinstall from
/// doubling a motor that is already up.
#[cfg(any(windows, test))]
fn schtasks_arrancar_args(label: &str) -> Vec<String> {
    vec!["/Run".to_string(), "/TN".to_string(), label.to_string()]
}

/// Arguments to stop a running instance before recreating it, so the
/// reinstall leaves the motor just written running — never the old
/// one beside (or instead of) it.
#[cfg(any(windows, test))]
fn schtasks_detener_args(label: &str) -> Vec<String> {
    vec!["/End".to_string(), "/TN".to_string(), label.to_string()]
}

/// `schtasks` failure text: what it printed, on either stream.
#[cfg(any(windows, test))]
fn texto_salida_schtasks(stdout: &[u8], stderr: &[u8]) -> String {
    let stdout = String::from_utf8_lossy(stdout);
    let stderr = String::from_utf8_lossy(stderr);
    let stdout = stdout.trim();
    let stderr = stderr.trim();
    match (stdout.is_empty(), stderr.is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout.to_string(),
        (true, false) => stderr.to_string(),
        (false, false) => format!("{stdout}; {stderr}"),
    }
}

/// `TASK_STATE_RUNNING` of the Task Scheduler state enum, as the
/// number PowerShell prints for `[int](Get-ScheduledTask …).State`.
/// A number, never the localized word (`Running`, `En ejecución`, …)
/// `schtasks /Query` prints: the reading cannot depend on the
/// language of the Windows installation.
#[cfg(any(windows, test))]
const CODIGO_ESTADO_CORRIENDO: i64 = 4;

/// Arguments of the one PowerShell probe that reads the task state
/// as that number. A label is a name, not code: single quotes are
/// doubled, PowerShell's escape inside a single-quoted string.
#[cfg(any(windows, test))]
fn powershell_estado_args(label: &str) -> Vec<String> {
    let escapada = label.replace('\'', "''");
    vec![
        "-NoProfile".to_string(),
        "-NonInteractive".to_string(),
        "-Command".to_string(),
        format!(
            "[int](Get-ScheduledTask -TaskName '{escapada}' -TaskPath '\\' \
             -ErrorAction SilentlyContinue).State"
        ),
    ]
}

/// Whether a state probe output says the task is running. The bytes
/// may arrive UTF-16LE (NUL between ASCII digits) when PowerShell's
/// output is redirected, so NULs go first; anything that is not the
/// running code — a word in any language, an empty answer, another
/// state — reads as not running.
#[cfg(any(windows, test))]
fn corriendo_con_salida_estado(salida: &[u8]) -> bool {
    let texto = String::from_utf8_lossy(salida);
    let limpio: String = texto.chars().filter(|c| *c != '\0').collect();
    limpio.trim().parse::<i64>() == Ok(CODIGO_ESTADO_CORRIENDO)
}

#[cfg(windows)]
fn schtasks(args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new("schtasks")
        .args(args)
        .output()
        .map_err(|e| format!("cannot run schtasks ({e})"))
}

/// Top (bound) for waiting out a stop before recreating the task:
/// starting over a still-dying instance would be ignored as a
/// second instance and leave nothing running once the old one ends.
#[cfg(windows)]
const ESPERA_DETENER: std::time::Duration = std::time::Duration::from_secs(5);

/// Waits, with a top, for `label` to leave the running state.
#[cfg(windows)]
fn esperar_tarea_detenida(label: &str) -> Result<(), String> {
    let inicio = std::time::Instant::now();
    while service_running_windows(label) {
        if inicio.elapsed() >= ESPERA_DETENER {
            return Err(format!(
                "schtasks /End did not stop {label} within {}s",
                ESPERA_DETENER.as_secs()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(windows)]
fn install_service_windows(spec: &ServiceSpec) -> Result<(), String> {
    // Stop a running instance first (best-effort: `/End` fails when
    // the task exists but is not running) and wait it out, so a
    // reinstall leaves exactly one motor — the one just written —
    // instead of the old definition still running over the new task.
    if service_exists_windows(&spec.label) {
        let detener = schtasks_detener_args(&spec.label);
        let refs: Vec<&str> = detener.iter().map(String::as_str).collect();
        let _ = schtasks(&refs);
        esperar_tarea_detenida(&spec.label)?;
    }
    let xml = utf16le_with_bom(&task_xml(spec)?);
    let ruta = std::env::temp_dir().join(format!("relay-service-{}.xml", std::process::id()));
    std::fs::write(&ruta, xml).map_err(|e| format!("cannot write {} ({e})", ruta.display()))?;
    let salida = schtasks(&[
        "/Create",
        "/TN",
        &spec.label,
        "/F",
        "/XML",
        &ruta.to_string_lossy(),
    ]);
    let _ = std::fs::remove_file(&ruta);
    let salida = salida?;
    if !salida.status.success() {
        return Err(format!(
            "schtasks /Create failed for {}: {}",
            spec.label,
            String::from_utf8_lossy(&salida.stderr).trim()
        ));
    }
    // Start it right away: creating the task alone would leave the
    // motor dark until the next logon, saying nothing. A failed
    // start names what `schtasks` answered.
    let arrancar = schtasks_arrancar_args(&spec.label);
    let refs: Vec<&str> = arrancar.iter().map(String::as_str).collect();
    let salida = schtasks(&refs)?;
    if salida.status.success() {
        Ok(())
    } else {
        Err(format!(
            "schtasks /Run failed for {}: {}",
            spec.label,
            texto_salida_schtasks(&salida.stdout, &salida.stderr)
        ))
    }
}

#[cfg(windows)]
fn uninstall_service_windows(spec: &ServiceSpec) -> Result<(), String> {
    let salida = schtasks(&["/Delete", "/TN", &spec.label, "/F"])?;
    if salida.status.success() {
        Ok(())
    } else {
        Err(format!(
            "schtasks /Delete failed for {}: {}",
            spec.label,
            String::from_utf8_lossy(&salida.stderr).trim()
        ))
    }
}

/// Whether the task exists (the Windows round-trip test queries through
/// here instead of parsing `schtasks /Query` output).
#[cfg(windows)]
fn service_exists_windows(label: &str) -> bool {
    schtasks(&["/Query", "/TN", label]).is_ok_and(|salida| salida.status.success())
}

/// Whether the task is running — not merely created. `schtasks
/// /Query` prints that state as a localized word, so the reading goes
/// through PowerShell's numeric state instead (see
/// [`powershell_estado_args`]); a probe that cannot run, or that
/// finds no task, reads as not running.
#[cfg(windows)]
fn service_running_windows(label: &str) -> bool {
    let args = powershell_estado_args(label);
    let salida = std::process::Command::new("powershell.exe")
        .args(&args)
        .output();
    salida.is_ok_and(|salida| corriendo_con_salida_estado(&salida.stdout))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{
        corriendo_con_salida_estado, motor_spec, powershell_estado_args, schtasks_arrancar_args,
        schtasks_detener_args, self_hosted_para_instalar, systemd_unit_from_spec,
        systemd_unit_path, task_xml, texto_salida_schtasks, utf16le_with_bom, valor_self_hosted,
        ServiceSpec,
    };

    #[test]
    fn systemd_unit_of_the_motor_is_golden() {
        let spec = motor_spec(
            "/opt/relay bin/relay",
            "/home/po/.relay",
            "/usr/bin:/bin",
            "1",
        );
        let esperado = concat!(
            "[Unit]\n",
            "Description=cl.jitdata.relay.motor\n",
            "\n",
            "[Service]\n",
            "ExecStart=\"/opt/relay bin/relay\" \"motor\"\n",
            "Environment=\"AGENT_RELAY_CASA=/home/po/.relay\"\n",
            "Environment=\"PATH=/usr/bin:/bin\"\n",
            "Environment=\"AGENT_RELAY_SELF_HOSTED=1\"\n",
            "StandardOutput=append:/home/po/.relay/motor.log\n",
            "StandardError=append:/home/po/.relay/motor.log\n",
            "Restart=always\n",
            "KillMode=process\n",
            "\n",
            "[Install]\n",
            "WantedBy=default.target\n",
        );
        assert_eq!(systemd_unit_from_spec(&spec), esperado);
        assert_eq!(
            systemd_unit_path(std::path::Path::new("/home/po"), &spec),
            std::path::PathBuf::from("/home/po/.config/systemd/user/relay-motor.service")
        );
    }

    /// NOMBRE-2-ENV round 1: without the new env var, the install keeps
    /// the value the installed unit already carries under the old name
    /// (written back under the new one by [`motor_spec`]); with the var,
    /// the environment wins over the file.
    #[test]
    fn resolver_conserva_el_valor_de_la_unit_vieja_y_el_entorno_manda() {
        let home = tempfile::tempdir().expect("tempdir");
        let unit = home.path().join(".config/systemd/user/relay-motor.service");
        std::fs::create_dir_all(unit.parent().expect("parent")).expect("mkdir");
        let vieja = systemd_unit_from_spec(&motor_spec(
            "/opt/relay/bin/relay",
            "/home/po/.relay",
            "/usr/bin:/bin",
            "/src/vieja",
        ))
        .replace("AGENT_RELAY_SELF_HOSTED", "SCRUM_SELF_HOSTED");
        assert_eq!(valor_self_hosted(&vieja).as_deref(), Some("/src/vieja"));
        std::fs::write(&unit, &vieja).expect("fixture");
        assert_eq!(self_hosted_para_instalar(home.path(), None), "/src/vieja");
        assert_eq!(
            self_hosted_para_instalar(home.path(), Some("/src/nueva")),
            "/src/nueva"
        );
        assert_eq!(valor_self_hosted("[Service]\nExecStart=\"relay\"\n"), None);
    }

    #[test]
    fn systemd_unit_escapes_percent_and_quotes() {
        let spec = ServiceSpec {
            label: "x".to_string(),
            command: vec!["a\"b".to_string(), "100%".to_string()],
            env: Vec::new(),
            log: None,
        };
        let unit = systemd_unit_from_spec(&spec);
        assert!(unit.contains("ExecStart=\"a\\\"b\" \"100%%\"\n"), "{unit}");
        assert!(!unit.contains("StandardOutput"), "{unit}");
    }

    #[test]
    fn task_xml_pide_reinicio_tras_caida_y_logon() {
        let spec = ServiceSpec {
            label: "cl.jitdata.relay.motor".to_string(),
            command: vec!["C:\\relay\\relay.exe".to_string(), "motor".to_string()],
            env: vec![
                ("AGENT_RELAY_DIR".to_string(), "C:\\relay".to_string()),
                ("PATH".to_string(), "C:\\Windows".to_string()),
            ],
            log: Some(std::path::PathBuf::from("C:\\relay\\motor.log")),
        };
        let xml = task_xml(&spec).expect("xml");
        assert!(xml.contains("<LogonTrigger>"), "{xml}");
        assert!(xml.contains("<RestartOnFailure>"), "{xml}");
        assert!(xml.contains("<Count>3</Count>"), "{xml}");
        assert!(
            xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"),
            "{xml}"
        );
        assert!(
            xml.contains("set &quot;AGENT_RELAY_DIR=C:\\relay&quot;"),
            "{xml}"
        );
        assert!(xml.contains("&gt;&gt;"), "{xml}");
    }

    #[test]
    fn task_xml_arguments_run_line_via_cmd_c_with_env_and_log() {
        let spec = ServiceSpec {
            label: "cl.jitdata.relay.motor".to_string(),
            command: vec!["C:\\relay\\relay.exe".to_string(), "motor".to_string()],
            env: vec![
                ("AGENT_RELAY_DIR".to_string(), "C:\\relay".to_string()),
                ("PATH".to_string(), "C:\\Windows".to_string()),
            ],
            log: Some(std::path::PathBuf::from("C:\\relay\\motor.log")),
        };
        let xml = task_xml(&spec).expect("xml");
        assert!(xml.contains("<Command>cmd.exe</Command>"), "{xml}");
        assert!(
            xml.contains(
                r#"<Arguments>/D /S /C &quot;set &quot;AGENT_RELAY_DIR=C:\relay&quot;&amp;&amp; set &quot;PATH=C:\Windows&quot;&amp;&amp; &quot;C:\relay\relay.exe&quot; &quot;motor&quot; &gt;&gt; &quot;C:\relay\motor.log&quot; 2&gt;&amp;1&quot;</Arguments>"#
            ),
            "{xml}"
        );
    }

    #[test]
    fn task_xml_is_utf16le_with_bom() {
        let spec = ServiceSpec {
            label: "cl.jitdata.relay.motor".to_string(),
            command: vec!["C:\\relay\\relay.exe".to_string(), "motor".to_string()],
            env: Vec::new(),
            log: None,
        };
        let xml = task_xml(&spec).expect("xml");
        assert!(
            xml.contains(r#"<?xml version="1.0" encoding="UTF-16"?>"#),
            "{xml}"
        );
        let bytes = utf16le_with_bom(&xml);
        assert_eq!(&bytes[..2], &[0xFF, 0xFE], "UTF-16LE BOM");
        assert_eq!(bytes.len() % 2, 0, "whole UTF-16 code units");
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        assert_eq!(String::from_utf16(&units).expect("utf16"), xml);
    }

    #[test]
    fn schtasks_run_and_end_command_text() {
        let etiqueta = "cl.jitdata.relay.motor";
        assert_eq!(
            schtasks_arrancar_args(etiqueta),
            vec!["/Run".to_string(), "/TN".to_string(), etiqueta.to_string()]
        );
        assert_eq!(
            schtasks_detener_args(etiqueta),
            vec!["/End".to_string(), "/TN".to_string(), etiqueta.to_string()]
        );
    }

    #[test]
    fn schtasks_failure_text_names_its_output() {
        assert_eq!(
            texto_salida_schtasks(b"attempted", b"  ERROR: denied\n"),
            "attempted; ERROR: denied"
        );
        assert_eq!(
            texto_salida_schtasks(b"", b"ERROR: denied"),
            "ERROR: denied"
        );
        assert_eq!(texto_salida_schtasks(b"attempted", b""), "attempted");
        assert_eq!(texto_salida_schtasks(b" ", b"\n"), "");
    }

    #[test]
    fn windows_state_reading_uses_numeric_code_not_localized_text() {
        let args = powershell_estado_args("cl.jitdata.relay.motor");
        assert_eq!(args[..3], ["-NoProfile", "-NonInteractive", "-Command"]);
        let script = &args[3];
        assert!(script.contains("[int](Get-ScheduledTask"), "{script}");
        assert!(
            script.contains("-TaskName 'cl.jitdata.relay.motor'"),
            "{script}"
        );
        assert!(!script.contains("Running"), "{script}");
        // A quote in a label is data, doubled — never code.
        let args = powershell_estado_args("a'b");
        assert!(args[3].contains("-TaskName 'a''b'"), "{}", args[3]);

        // The running code, as text or UTF-16LE bytes, and only it.
        assert!(corriendo_con_salida_estado(b"4"));
        assert!(corriendo_con_salida_estado(b"4\r\n"));
        assert!(corriendo_con_salida_estado(b"4\0"));
        assert!(!corriendo_con_salida_estado(b"3"));
        assert!(!corriendo_con_salida_estado(b"0"));
        assert!(!corriendo_con_salida_estado(b""));
        assert!(!corriendo_con_salida_estado("Running".as_bytes()));
        assert!(!corriendo_con_salida_estado("En ejecución".as_bytes()));
    }

    /// A long-running throwaway spec for the Windows round trip: each
    /// start appends its own PID to `pid_file` and then sleeps, so the
    /// test can count live instances by PID. The label is its own
    /// (unique per test and run) and is always deleted by the guard.
    #[cfg(windows)]
    fn spec_tarea_larga_windows(sufijo: &str) -> (ServiceSpec, std::path::PathBuf) {
        let pid = std::process::id();
        let label = format!("cl.jitdata.relay.motor.test{pid}{sufijo}");
        let pid_file = std::env::temp_dir().join(format!("relay-motor-test-{pid}{sufijo}.txt"));
        let _ = std::fs::remove_file(&pid_file);
        let script = format!(
            "[IO.File]::AppendAllText('{}', $PID.ToString() + [char]10); \
             Start-Sleep -Seconds 45",
            pid_file.display()
        );
        (
            ServiceSpec {
                label,
                command: vec![
                    "powershell.exe".to_string(),
                    "-NoProfile".to_string(),
                    "-Command".to_string(),
                    script,
                ],
                env: Vec::new(),
                log: None,
            },
            pid_file,
        )
    }

    /// Deletes the throwaway task (stopping it first) and its PID file
    /// on every exit path, panic included.
    #[cfg(windows)]
    struct LimpiezaTareaWindows {
        spec: ServiceSpec,
        pid_file: std::path::PathBuf,
    }

    #[cfg(windows)]
    impl Drop for LimpiezaTareaWindows {
        fn drop(&mut self) {
            let _ = std::process::Command::new("schtasks")
                .args(["/End", "/TN", &self.spec.label])
                .output();
            let _ = super::uninstall_service(&self.spec);
            let _ = std::fs::remove_file(&self.pid_file);
        }
    }

    #[cfg(windows)]
    fn esperar_hasta<F: FnMut() -> bool>(mut condicion: F, limite: std::time::Duration) -> bool {
        let inicio = std::time::Instant::now();
        loop {
            if condicion() {
                return true;
            }
            if inicio.elapsed() >= limite {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    #[cfg(windows)]
    fn pid_vivo(pid: u32) -> bool {
        let salida = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output();
        let Ok(salida) = salida else {
            return false;
        };
        let texto = String::from_utf8_lossy(&salida.stdout);
        let buscado = pid.to_string();
        texto.lines().any(|linea| {
            linea
                .split(',')
                .nth(1)
                .is_some_and(|campo| campo.trim().trim_matches('"') == buscado)
        })
    }

    #[cfg(windows)]
    fn pids_vivos(pid_file: &std::path::Path) -> Vec<u32> {
        let Ok(texto) = std::fs::read_to_string(pid_file) else {
            return Vec::new();
        };
        let mut vivos: Vec<u32> = texto
            .lines()
            .filter_map(|linea| linea.trim().parse::<u32>().ok())
            .filter(|pid| pid_vivo(*pid))
            .collect();
        vivos.sort_unstable();
        vivos.dedup();
        vivos
    }

    /// Windows round trip: install (the task starts), verify it is
    /// running, reinstall with it running (exactly one live instance
    /// stays), stop it (created reads installed, not running), delete.
    #[test]
    #[cfg(windows)]
    fn task_round_trips_create_query_delete() {
        use super::{estado_servicio, install_service, service_exists_windows, uninstall_service};
        let (spec, pid_file) = spec_tarea_larga_windows("a");
        let _limpieza = LimpiezaTareaWindows {
            spec: spec.clone(),
            pid_file: pid_file.clone(),
        };
        let _ = uninstall_service(&spec);
        install_service(&spec).expect("create and start the task");
        assert!(service_exists_windows(&spec.label), "the task queries back");
        assert!(
            esperar_hasta(
                || estado_servicio(&spec).encendido,
                std::time::Duration::from_secs(20),
            ),
            "the task is running right after install"
        );
        assert!(
            esperar_hasta(
                || pids_vivos(&pid_file).len() == 1,
                std::time::Duration::from_secs(20),
            ),
            "exactly one instance started: {:?}",
            pids_vivos(&pid_file)
        );

        install_service(&spec).expect("reinstall over the running task");
        assert!(
            esperar_hasta(
                || pids_vivos(&pid_file).len() == 1 && estado_servicio(&spec).encendido,
                std::time::Duration::from_secs(20),
            ),
            "reinstalling leaves exactly one running instance: {:?}",
            pids_vivos(&pid_file)
        );

        let _ = std::process::Command::new("schtasks")
            .args(["/End", "/TN", &spec.label])
            .output();
        assert!(
            esperar_hasta(
                || {
                    let estado = estado_servicio(&spec);
                    estado.instalado && !estado.encendido
                },
                std::time::Duration::from_secs(20),
            ),
            "a created-but-stopped task reads installed and not running"
        );

        uninstall_service(&spec).expect("delete the task");
        assert!(!service_exists_windows(&spec.label), "the task is gone");
        let estado = estado_servicio(&spec);
        assert!(!estado.instalado && !estado.encendido, "{estado:?}");
    }

    /// The reading behind `relay setup --check`'s motor row: a task
    /// that exists but is not running is installed and off, never
    /// conflated into running.
    #[test]
    #[cfg(windows)]
    fn task_created_but_not_running_reads_installed_and_off() {
        use super::{estado_servicio, install_service, uninstall_service};
        let (spec, pid_file) = spec_tarea_larga_windows("b");
        let _limpieza = LimpiezaTareaWindows {
            spec: spec.clone(),
            pid_file,
        };
        let _ = uninstall_service(&spec);
        install_service(&spec).expect("create and start the task");
        assert!(
            esperar_hasta(
                || estado_servicio(&spec).encendido,
                std::time::Duration::from_secs(20),
            ),
            "the task is running after install"
        );
        let _ = std::process::Command::new("schtasks")
            .args(["/End", "/TN", &spec.label])
            .output();
        assert!(
            esperar_hasta(
                || {
                    let estado = estado_servicio(&spec);
                    estado.instalado && !estado.encendido
                },
                std::time::Duration::from_secs(20),
            ),
            "after /End the task still exists but is not running"
        );
        let estado = estado_servicio(&spec);
        assert_eq!(
            (estado.instalado, estado.encendido),
            (true, false),
            "{estado:?}"
        );
    }
}
