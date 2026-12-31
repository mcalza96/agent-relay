//! `relay setup [proyecto]`: guided composition of the commands a fresh
//! project needs, in order, without rewriting any of their logic:
//! `init` (management), the minimal config, `generar`, `install`
//! (entries and plugins), registering the project in the machine registry
//! the motor reads, `motor instalar`, the PO registration when the
//! caller is inside an agent session, and `verificar` last. It never
//! installs programs: requirements it cannot satisfy are named with
//! their fix before anything is touched, and the files the run changed
//! are listed. In an interactive terminal the run ends by asking
//! whether to commit exactly those files and push them — only a typed
//! «sí» does it, and the push is never forced. With `--yes` or without
//! a terminal it asks nothing and uploads nothing, listing the files
//! for the user to commit as before.

use crate::args::{posicional, tomar_o_igual};
use relay_core::entorno::{Entorno, Sistema};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

pub(crate) const USO: &str = "usage: relay setup [project] [--yes] [--gate CMD] \
     [--harness H] [--modelo M] [--gestion DIR] [--casa DIR] [--adapters-dir DIR] \
     [--check [--json]] [--probar [--json]] [--demo [--json]]";

const OPCIONES_CON_VALOR: [&str; 6] = [
    "--gate",
    "--harness",
    "--modelo",
    "--gestion",
    "--casa",
    "--adapters-dir",
];

/// Parsed setup arguments: the project (default `.`) plus the answers a
/// caller may give up front instead of being prompted for them.
struct Opciones {
    proyecto: String,
    yes: bool,
    check: bool,
    probar: bool,
    demo: bool,
    json: bool,
    gate: Option<String>,
    harness: Option<String>,
    modelo: Option<String>,
    modelo_declarado: bool,
    gestion: Option<String>,
    casa: Option<PathBuf>,
    adapters_dir: Option<PathBuf>,
}

/// Value of one `--flag` (`--flag value` or `--flag=value`); a present
/// but valueless flag is a usage error.
fn valor_opcion(args: &[String], flag: &str) -> Result<Option<String>, ()> {
    if args.iter().any(|a| a == flag) {
        return match tomar_o_igual(args, flag) {
            Some(v) if !v.starts_with('-') && !v.is_empty() => Ok(Some(v)),
            // `--modelo ""` declares "no model": `None` here, with
            // `modelo_declarado` set by `parsear` from the flag's presence.
            Some(v) if v.is_empty() && flag == "--modelo" => Ok(None),
            _ => Err(()),
        };
    }
    if args.iter().any(|a| {
        a.strip_prefix(&format!("{flag}="))
            .is_some_and(|v| v.is_empty())
    }) {
        return if flag == "--modelo" {
            Ok(None)
        } else {
            Err(())
        };
    }
    Ok(tomar_o_igual(args, flag).filter(|v| !v.is_empty()))
}

fn parsear(args: &[String]) -> Result<Opciones, ()> {
    for token in args {
        let es_conocida = OPCIONES_CON_VALOR
            .iter()
            .any(|f| token == f || token.starts_with(&format!("{f}=")));
        if token.starts_with('-')
            && token != "--yes"
            && token != "--check"
            && token != "--probar"
            && token != "--demo"
            && token != "--json"
            && !es_conocida
        {
            return Err(());
        }
    }
    // `--json` is the machine form of `--check`/`--probar`/`--demo`, never
    // of a mutating run. `--check`, `--probar` and `--demo` are separate
    // readings: `--probar` runs the check list itself first.
    let tiene_check = args.iter().any(|a| a == "--check");
    let tiene_probar = args.iter().any(|a| a == "--probar");
    let tiene_demo = args.iter().any(|a| a == "--demo");
    if args.iter().any(|a| a == "--json") && !tiene_check && !tiene_probar && !tiene_demo {
        return Err(());
    }
    if u8::from(tiene_check) + u8::from(tiene_probar) + u8::from(tiene_demo) > 1 {
        return Err(());
    }
    let mut opciones = Opciones {
        proyecto: posicional(args, &OPCIONES_CON_VALOR).unwrap_or_else(|| ".".to_string()),
        yes: args.iter().any(|a| a == "--yes"),
        check: tiene_check,
        probar: tiene_probar,
        demo: tiene_demo,
        json: args.iter().any(|a| a == "--json"),
        gate: valor_opcion(args, "--gate")?,
        harness: valor_opcion(args, "--harness")?,
        modelo: valor_opcion(args, "--modelo")?,
        modelo_declarado: false,
        gestion: valor_opcion(args, "--gestion")?,
        casa: valor_opcion(args, "--casa")?.map(PathBuf::from),
        adapters_dir: valor_opcion(args, "--adapters-dir")?.map(PathBuf::from),
    };
    // `--modelo ""` declares "no model" instead of leaving it open.
    opciones.modelo_declarado = opciones.modelo.is_some()
        || args
            .iter()
            .any(|a| a == "--modelo" || a.strip_prefix("--modelo=").is_some());
    Ok(opciones)
}

/// One missing requirement and how the user fixes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FaltaRequisito {
    pub nombre: &'static str,
    pub arreglo: String,
}

/// What the requirements probe found, before any decision is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EstadoGh {
    Ok,
    Ausente,
    SinSesion,
}

#[derive(Debug, Clone)]
struct LecturaRequisitos {
    hay_git: bool,
    es_repositorio: bool,
    gh: EstadoGh,
    harnesses_soportados: Vec<String>,
    harness_instalados: Vec<String>,
}

/// The missing requirements of `lectura`, each with its fix. Setup never
/// installs a program: every fix is a command or a download offered to
/// the user, never run for them.
fn requisitos_faltantes(lectura: &LecturaRequisitos) -> Vec<FaltaRequisito> {
    let mut faltas = Vec::new();
    if !lectura.hay_git {
        faltas.push(FaltaRequisito {
            nombre: "git",
            arreglo:
                "install git from https://git-scm.com/downloads (setup does not install programs)"
                    .to_string(),
        });
    }
    if !lectura.es_repositorio {
        faltas.push(FaltaRequisito {
            nombre: "a git repository",
            arreglo: "run `git init <project>` first, or clone the project and run setup inside it"
                .to_string(),
        });
    }
    match lectura.gh {
        EstadoGh::Ok => {}
        EstadoGh::Ausente => faltas.push(FaltaRequisito {
            nombre: "gh (GitHub CLI)",
            arreglo: "install gh from https://cli.github.com/ (setup does not install programs)"
                .to_string(),
        }),
        EstadoGh::SinSesion => faltas.push(FaltaRequisito {
            nombre: "gh with a session",
            arreglo: "run `gh auth login` (setup cannot log in for you)".to_string(),
        }),
    }
    if lectura.harness_instalados.is_empty() {
        let nombres = if lectura.harnesses_soportados.is_empty() {
            "a supported harness".to_string()
        } else {
            format!(
                "a supported harness ({})",
                lectura.harnesses_soportados.join(", ")
            )
        };
        faltas.push(FaltaRequisito {
            nombre: "a supported harness",
            arreglo: format!(
                "install {nombres} and put its executable on PATH (setup does not install programs)"
            ),
        });
    }
    faltas
}

/// Whether `programa` resolves on `PATH` (the `sistema` view of it),
/// through the forge's own executable probe — the one definition.
fn en_path(sistema: &impl Entorno, programa: &str) -> bool {
    use relay_dist::forge::Forge as _;
    let path = sistema.var("PATH").unwrap_or_default();
    relay_dist::forge_cli::ForgeCli::con_path(path).hay_gh(programa)
}

/// `gh auth status` over the real `gh`: present but logged out counts as
/// missing-with-session, never as fine.
fn estado_gh(sistema: &impl Entorno) -> EstadoGh {
    if !en_path(sistema, "gh") {
        return EstadoGh::Ausente;
    }
    match std::process::Command::new("gh")
        .args(["auth", "status"])
        .output()
    {
        Ok(salida) if salida.status.success() => EstadoGh::Ok,
        _ => EstadoGh::SinSesion,
    }
}

/// Whether `proyecto` answers inside a git work tree.
fn es_repositorio(proyecto: &Path) -> bool {
    let Ok(salida) = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(proyecto)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
    else {
        return false;
    };
    salida.status.success() && String::from_utf8_lossy(&salida.stdout).trim() == "true"
}

/// The machine dir the motor will use, resolved exactly as `motor`
/// resolves it: `--casa` when given, else `AGENT_RELAY_CASA` (else the
/// legacy alias `AGENT_RELAY_DIR`), else `~/.agent-relay`. Setup registers
/// the project in that same dir, so the motor installed right after
/// already sees it.
fn casa_maquina(opciones: &Opciones, sistema: &impl Entorno) -> PathBuf {
    if let Some(casa) = &opciones.casa {
        return casa.clone();
    }
    if let Some(dir) = relay_core::entorno::casa_de_entorno(sistema) {
        return dir;
    }
    PathBuf::from(sistema.var("HOME").unwrap_or_default()).join(".agent-relay")
}

/// Adapters checkout behind the harness check: `--adapters-dir`, else
/// the checkout this binary runs from, else the project's own.
fn dir_adapters(opciones: &Opciones, proyecto: &Path) -> PathBuf {
    if let Some(dir) = &opciones.adapters_dir {
        return dir.clone();
    }
    if let Some(raiz) = relay_core::raiz::raiz_repo() {
        let dir = raiz.join("adapters");
        if dir.is_dir() {
            return dir;
        }
    }
    proyecto.join("adapters")
}

/// Names of the supported harnesses with an executable on `PATH`.
fn harness_instalados(
    sistema: &impl Entorno,
    soportados: &[relay_engine_base::firmante::Adapter],
) -> Vec<String> {
    soportados
        .iter()
        .filter(|a| a.ejecutables.iter().any(|e| en_path(sistema, e)))
        .map(|a| a.nombre.clone())
        .collect()
}

/// The gate command a project layout already tells us, when it does.
fn gate_deducido(proyecto: &Path) -> Option<&'static str> {
    if proyecto.join("scripts/verificar-commit.sh").is_file() {
        return Some("sh scripts/verificar-commit.sh");
    }
    if proyecto.join("Cargo.toml").is_file() {
        return Some("cargo test");
    }
    if proyecto.join("package.json").is_file() {
        return Some("npm test");
    }
    if proyecto.join("go.mod").is_file() {
        return Some("go test ./...");
    }
    if ["pyproject.toml", "pytest.ini", "setup.cfg"]
        .iter()
        .any(|f| proyecto.join(f).is_file())
    {
        return Some("python3 -m pytest -q");
    }
    None
}

/// One row of `relay setup --check` and how the run may treat it: ready
/// needs nothing, pending names the exact fix, warning could not be
/// decided (and never changes the exit code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EstadoCheck {
    Ready,
    Pending,
    Warning,
}

impl EstadoCheck {
    fn nombre(self) -> &'static str {
        match self {
            EstadoCheck::Ready => "ready",
            EstadoCheck::Pending => "pending",
            EstadoCheck::Warning => "warning",
        }
    }
}

/// One `--check` row: stable id, state, what was observed, the exact
/// fix, who can do it (`agent` or `human`) and the pending rows that
/// block it. The JSON form carries the same fields under English keys.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FilaCheck {
    id: &'static str,
    estado: EstadoCheck,
    observado: String,
    arreglo: String,
    actor: &'static str,
    bloqueado_por: Vec<&'static str>,
}

fn fila(
    id: &'static str,
    estado: EstadoCheck,
    observado: String,
    arreglo: String,
    actor: &'static str,
) -> FilaCheck {
    FilaCheck {
        id,
        estado,
        observado,
        arreglo,
        actor,
        bloqueado_por: Vec::new(),
    }
}

fn fila_ready(id: &'static str, observado: String) -> FilaCheck {
    fila(
        id,
        EstadoCheck::Ready,
        observado,
        "no action needed".to_string(),
        "agent",
    )
}

/// What the GitHub-remote probe observed, before any verdict: the
/// `origin` URL as configured, and the `viewerPermission` `gh` reports
/// for it (or why it could not be asked).
#[derive(Debug, Clone, Default)]
struct LecturaRemoto {
    url: Option<String>,
    permiso: Option<String>,
    error_permiso: Option<String>,
}

/// Whether a `gh repo view` viewer permission can push branches.
fn permiso_para_subir(permiso: &str) -> bool {
    matches!(permiso, "WRITE" | "ADMIN" | "MAINTAIN")
}

/// The exact fix the `git-identity` row names when git has no usable
/// author/committer identity: both global `git config` commands, with
/// example values only — setup never invents or writes an identity.
fn arreglo_identidad_git() -> String {
    "set your git identity with your own values (examples): \
     `git config --global user.name \"Your Name\"` and \
     `git config --global user.email \"you@example.com\"`, \
     then re-run `relay setup --check`"
        .to_string()
}

/// Whether git resolves both identities in `proyecto`: `git var
/// GIT_AUTHOR_IDENT` and `git var GIT_COMMITTER_IDENT` both exit 0.
/// Decided on exit codes only, never on git's localized output
/// text, and the identity text is discarded here — global, local
/// and environment identities all count, and none is ever shown.
fn identidad_git_ok(proyecto: &Path) -> bool {
    ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"]
        .iter()
        .all(|var| correr_git(proyecto, &["var", var]).is_ok_and(|s| s.status.success()))
}

/// Reads `origin` and, for a github.com one, asks `gh` who we are
/// there. Read-only: `git config --get` and `gh repo view --json`.
fn remoto_leido(proyecto: &Path) -> LecturaRemoto {
    let mut lectura = LecturaRemoto::default();
    let Ok(salida) = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(proyecto)
        .args(["config", "--get", "remote.origin.url"])
        .output()
    else {
        return lectura;
    };
    if !salida.status.success() {
        return lectura;
    }
    let url = String::from_utf8_lossy(&salida.stdout).trim().to_string();
    if url.is_empty() {
        return lectura;
    }
    lectura.url = Some(url.clone());
    if relay_git::github::nombre_de_github(&url).is_none() {
        return lectura;
    }
    match std::process::Command::new("gh")
        .current_dir(proyecto)
        .args([
            "repo",
            "view",
            "--json",
            "viewerPermission",
            "--jq",
            ".viewerPermission",
        ])
        .output()
    {
        Ok(salida) if salida.status.success() => {
            lectura.permiso = Some(String::from_utf8_lossy(&salida.stdout).trim().to_string());
        }
        Ok(salida) => {
            let detalle = String::from_utf8_lossy(&salida.stderr);
            lectura.error_permiso = Some(
                detalle
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("`gh repo view` failed")
                    .trim()
                    .to_string(),
            );
        }
        Err(e) => lectura.error_permiso = Some(e.to_string()),
    }
    lectura
}

/// The config probe behind the `config` and `gate` rows: what
/// `leer_existente` already read, plus the deduced gate.
#[derive(Debug, Clone, Default)]
struct LecturaConfigCheck {
    existe: bool,
    error: Option<String>,
    /// The declared gate commands as a list (`gate = "x"` is one
    /// command; `gate = ["x", "y"]` is several shell phases): the row
    /// decides on the commands themselves, never on their text form.
    gate_comandos: Vec<String>,
    gate_deducido: Option<&'static str>,
    harness_dev: Option<String>,
    /// The project's own motor switch (`motor = true` in
    /// `proyecto.toml`): the `--check` motor row is pending without
    /// it even when the machine service is healthy.
    motor: Option<bool>,
}

/// Runs one git command in `proyecto`; `Err` names why it could not run
/// (spawn failure), so a broken git is never read as a clean tree.
fn correr_git(proyecto: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    correr_git_args(proyecto, &args)
}

/// [`correr_git`] for argument lists built at runtime (file lists).
fn correr_git_args(proyecto: &Path, args: &[String]) -> Result<std::process::Output, String> {
    relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(proyecto)
        .args(args)
        .output()
        .map_err(|e| e.to_string())
}

/// Verdict of the committed-config probe: every file `relay setup`
/// leaves versioned (the config, the generated tree and the canonical
/// entries the launcher demands — see [`archivos_versionados`])
/// tracked, in HEAD, clean and with that same content in
/// `origin/main` — or which ones are not, or the git error that kept
/// the probe from deciding (a warning, never a silent `ready`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum CommitConfig {
    Limpio,
    Faltan(Vec<String>),
    ErrorGit(String),
}

/// The remote main ref the launcher validates (`origin/main`): a file
/// committed only locally is not yet one a ticket can start from.
const ORIGEN_MAIN: &str = "refs/remotes/origin/main";

/// The versioned files the `config-committed` row guards, in `add`
/// order: the project config, every generated file, and then every
/// file the launcher demands committed (`relay_dist::canonicas::
/// archivos_exigidos` — the one list the launcher's own base check
/// decides from, so this row covers at least what the first ticket
/// will be refused for). Duplicates keep their first place.
pub(crate) fn archivos_versionados(adapters: &Path) -> Vec<String> {
    let mut rutas = vec![".agent-relay/proyecto.toml".to_string()];
    for nombre in relay_gate::arbol_generado::ARCHIVOS_GENERADOS {
        rutas.push(format!(".agent-relay/{nombre}"));
    }
    for rel in relay_dist::canonicas::archivos_exigidos(adapters) {
        if !rutas.contains(&rel) {
            rutas.push(rel);
        }
    }
    rutas
}

/// First non-empty line of a git command's stderr, for error messages.
fn primera_linea(salida: &std::process::Output) -> String {
    String::from_utf8_lossy(&salida.stderr)
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// Blob of `rel` at `ref` (`git rev-parse ref:rel`), trimmed; `None`
/// when the ref or the path in it cannot be read.
fn blob_en(proyecto: &Path, referencia: &str, rel: &str) -> Option<String> {
    let objetivo = format!("{referencia}:{rel}");
    let salida = correr_git(proyecto, &["rev-parse", &objetivo]).ok()?;
    salida
        .status
        .success()
        .then(|| String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

/// Probes each versioned file with `git ls-files` + `git status`, and
/// each file that passes with its blob in `origin/main` against HEAD:
/// committed-but-not-pushed is still `Faltan`, naming the file. An
/// untracked file (exit 1, pathspec) or pending changes are `Faltan`
/// naming the file; a git that cannot run or fails otherwise is
/// `ErrorGit` carrying its message.
fn verificar_commit_config(proyecto: &Path, archivos: &[String]) -> CommitConfig {
    let mut faltan: Vec<String> = Vec::new();
    let mut limpios: Vec<&String> = Vec::new();
    for rel in archivos {
        let rel_citado = relay_core::citar(rel);
        let listado = match correr_git(proyecto, &["ls-files", "--error-unmatch", "--", rel]) {
            Ok(s) => s,
            Err(e) => {
                return CommitConfig::ErrorGit(format!(
                    "`git ls-files --error-unmatch -- {rel_citado}` could not run: {e}"
                ));
            }
        };
        if !listado.status.success() {
            let detalle = primera_linea(&listado);
            // Exit 1 with a pathspec error is the plain untracked case;
            // anything else (128/fatal, …) is git failing to answer.
            if listado.status.code() != Some(1) || detalle.starts_with("fatal:") {
                return CommitConfig::ErrorGit(format!(
                    "`git ls-files --error-unmatch -- {rel_citado}` failed: {}",
                    if detalle.is_empty() {
                        listado.status.to_string()
                    } else {
                        detalle
                    }
                ));
            }
            faltan.push(format!("{rel} (not tracked by git)"));
            continue;
        }
        let estado = match correr_git(proyecto, &["status", "--porcelain", "--", rel]) {
            Ok(s) => s,
            Err(e) => {
                return CommitConfig::ErrorGit(format!(
                    "`git status --porcelain -- {rel_citado}` could not run: {e}"
                ));
            }
        };
        if !estado.status.success() {
            let detalle = primera_linea(&estado);
            return CommitConfig::ErrorGit(format!(
                "`git status --porcelain -- {rel_citado}` failed: {}",
                if detalle.is_empty() {
                    estado.status.to_string()
                } else {
                    detalle
                }
            ));
        }
        if !String::from_utf8_lossy(&estado.stdout).trim().is_empty() {
            faltan.push(format!("{rel} (has uncommitted changes)"));
        } else {
            limpios.push(rel);
        }
    }
    // The launcher validates origin/main, so a file only in local HEAD
    // does not count yet: its blob there must equal HEAD's. A missing
    // origin/main ref (never pushed or fetched) leaves every clean
    // file pending by name.
    if !limpios.is_empty() {
        let sha_main = format!("{ORIGEN_MAIN}^{{commit}}");
        let hay_origen_main = correr_git(proyecto, &["rev-parse", "--verify", &sha_main])
            .is_ok_and(|s| s.status.success());
        if hay_origen_main {
            for rel in limpios {
                let en_local = blob_en(proyecto, "HEAD", rel);
                let en_origen = blob_en(proyecto, &sha_main, rel);
                if en_local.is_none() || en_local != en_origen {
                    faltan.push(format!("{rel} (not in origin/main)"));
                }
            }
        } else {
            for rel in limpios {
                faltan.push(format!("{rel} (not in origin/main)"));
            }
        }
    }
    if faltan.is_empty() {
        CommitConfig::Limpio
    } else {
        CommitConfig::Faltan(faltan)
    }
}

/// What the machine probe observed for the `owner-channel` row: whether
/// the machine already has an active owner alarm channel (`canal.toml`
/// through `relay_config::alarma`, the owner of that reading), which
/// kind it is, and the last send / last error from the channel state —
/// read only, never a send and never the network. A channel file that
/// cannot be read is kept as `error` so the row warns instead of
/// calling the machine channel-less.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LecturaCanal {
    activa: bool,
    tipo: Option<String>,
    ultimo_envio: Option<String>,
    ultimo_error: Option<String>,
    error: Option<String>,
}

fn lectura_canal(casa: &Path) -> LecturaCanal {
    let estado = relay_config::alarma::leer_estado_en(casa);
    match relay_config::alarma::leer_en(casa) {
        Ok(cfg) => LecturaCanal {
            activa: cfg.activa(),
            tipo: cfg.canal,
            ultimo_envio: estado.ultimo_envio,
            ultimo_error: estado.ultimo_error,
            error: None,
        },
        Err(error) => LecturaCanal {
            activa: false,
            tipo: None,
            ultimo_envio: estado.ultimo_envio,
            ultimo_error: estado.ultimo_error,
            error: Some(error),
        },
    }
}

/// Whether the machine already has a channel, for the closing offer:
/// an active `canal.toml`, or a broken one (never offer to overwrite a
/// file nobody could read).
fn canal_ya_configurado(casa: &Path) -> bool {
    match relay_config::alarma::leer_en(casa) {
        Ok(cfg) => cfg.activa(),
        Err(_) => true,
    }
}

/// What the machine probe observed for the motor row: whether the
/// service is installed and running (the one status reading in
/// `relay_engine_base::instalacion::estado_servicio`, the same probes
/// `relay motor instalar` proves a load with) and the epoch of its
/// last pass (`<casa>/motor/ultimo.json`, written by every tick),
/// against the gathering instant.
#[derive(Debug, Clone, PartialEq)]
struct LecturaMotor {
    instalado: bool,
    encendido: bool,
    ultimo_paso_epoch: Option<f64>,
    ahora_epoch: f64,
}

/// Everything the machine rows observed, gathered read-only: free disk
/// where the worktrees live against the configured floor, the temp
/// directory the gates will use and whether it sits in memory, the
/// quotas with the machine's cores and RAM, and the motor reading.
/// `tmp_en_memoria` is `None` where the system cannot tell.
#[derive(Debug, Clone, PartialEq)]
struct LecturaMaquina {
    disco_libre_gb: f64,
    disco_min_gb: f64,
    ruta_disco: PathBuf,
    tmp_dir: PathBuf,
    tmp_en_memoria: Option<bool>,
    tmp_sugerido: PathBuf,
    config_maquina: PathBuf,
    devs: usize,
    pesados: usize,
    hilos_por_pesado: usize,
    nucleos: usize,
    ram_gb: Option<f64>,
    motor: LecturaMotor,
    canal: LecturaCanal,
    arreglo_motor: String,
    /// No systemd user session on this machine (`systemctl --user`
    /// cannot reach the user manager): the motor row names that lack
    /// and a way out that works there instead of the install command.
    sin_systemd_usuario: bool,
    arreglo_motor_sin_systemd: String,
}

/// A motor pass counts as recent within this age (epoch seconds): the
/// default cadence is 600 s, so three passes fit inside the window
/// even after a sleep.
const MOTOR_PASADA_RECIENTE_S: f64 = 1800.0;

/// Everything `--check` observed, gathered without writing anything:
/// the requirements reading, the remote, the config, the generated
/// tree (`arbol_generado::verificar`), the install check
/// (`dist::chequeo_install`, the `relay install --check` owner), the
/// committed-config probe, the machine registry, the resolved gestion
/// and the `verificar` evaluation for the PO row.
struct LecturaCheck {
    proyecto: PathBuf,
    requisitos: LecturaRequisitos,
    remoto: LecturaRemoto,
    config: LecturaConfigCheck,
    generado: Result<(), String>,
    install: Result<super::dist::ChequeoInstall, String>,
    config_commit: CommitConfig,
    /// The files `config_commit` probed ([`archivos_versionados`]):
    /// the `config-committed` fix adds exactly these.
    archivos_versionados: Vec<String>,
    registro: Result<Vec<(String, String)>, String>,
    registro_ruta: PathBuf,
    gestion: Result<PathBuf, String>,
    po: Result<(), String>,
    sesion_en_curso: bool,
    maquina: LecturaMaquina,
    /// Whether git resolves an author and a committer identity in
    /// this project (`git var GIT_AUTHOR_IDENT` and
    /// `git var GIT_COMMITTER_IDENT` both succeed). Only the verdict
    /// is kept: the identity text itself is discarded at the probe,
    /// so no row, text or `--json` output can ever show the name or
    /// the email it read.
    identidad_git: bool,
}

/// The `disk` row: free space where the worktrees live against the
/// configured floor. Below the floor the launcher does not start, so
/// the row is pending, never a warning.
fn fila_disco(m: &LecturaMaquina) -> FilaCheck {
    let observado = format!(
        "{:.1} GB free at {} (configured minimum {:.1} GB)",
        m.disco_libre_gb,
        m.ruta_disco.display(),
        m.disco_min_gb
    );
    if m.disco_libre_gb < m.disco_min_gb {
        fila(
            "disk",
            EstadoCheck::Pending,
            observado,
            format!(
                "free disk space at {} up to at least {:.1} GB: below the configured minimum the launcher does not start devs",
                m.ruta_disco.display(),
                m.disco_min_gb
            ),
            "human",
        )
    } else {
        fila_ready("disk", observado)
    }
}

/// The `temp-dir` row: the directory the gates will use (`[resources]
/// tmp_dir` of the machine config, else the system default). In
/// memory (tmpfs on Linux) it is a warning naming the exact line to
/// set in the machine's `config.toml`; where the system cannot tell,
/// the row says so and does not warn.
fn fila_tmp(m: &LecturaMaquina) -> FilaCheck {
    let dir = m.tmp_dir.display();
    match m.tmp_en_memoria {
        Some(true) => fila(
            "temp-dir",
            EstadoCheck::Warning,
            format!("{dir} is in memory (tmpfs): gate temp files compete with RAM"),
            format!(
                "create {} and set `tmp_dir = \"{}\"` under `[resources]` in {} (the machine config, never the project)",
                m.tmp_sugerido.display(),
                m.tmp_sugerido.display(),
                m.config_maquina.display()
            ),
            "human",
        ),
        Some(false) => fila_ready("temp-dir", format!("{dir} is on disk")),
        None => fila_ready(
            "temp-dir",
            format!("{dir}; whether it is in memory cannot be determined on this system"),
        ),
    }
}

/// The `quotas` row: devs, heavy jobs at once, cores and RAM. A
/// warning only when the heavy jobs by their threads exceed the
/// cores; the fix always points at the machine's `config.toml`.
fn fila_cupos(m: &LecturaMaquina) -> FilaCheck {
    let ram = match m.ram_gb {
        Some(gb) => format!("{gb:.1} GB RAM"),
        None => "RAM unknown".to_string(),
    };
    let observado = format!(
        "{} devs, {} heavy jobs at once, {} cores, {ram}",
        m.devs, m.pesados, m.nucleos
    );
    let hilos = m.pesados.saturating_mul(m.hilos_por_pesado);
    if hilos > m.nucleos {
        fila(
            "quotas",
            EstadoCheck::Warning,
            observado,
            format!(
                "lower `heavy_slots` in {}: {} heavy jobs x {} threads = {hilos} threads over {} cores",
                m.config_maquina.display(),
                m.pesados, m.hilos_por_pesado, m.nucleos
            ),
            "human",
        )
    } else {
        fila_ready("quotas", observado)
    }
}

/// The `owner-channel` row: the machine's owner alarm channel is
/// optional, so this row is never `pending` (a pending row fails the
/// installation, and `--check` must keep its exit code in all three
/// cases). Without a channel it is `ready` and says that activating one
/// is optional, with the exact commands; with a healthy channel it is
/// `ready`; with the last send failed it is `warning` with its fix.
fn fila_owner_channel(c: &LecturaCanal) -> FilaCheck {
    if let Some(error) = &c.error {
        return fila(
            "owner-channel",
            EstadoCheck::Warning,
            format!("owner alarm channel configuration could not be read: {error}"),
            "fix the channel configuration named by `relay canal estado` \
             (reconfigure it with `relay canal telegram` or \
             `relay canal comando -- <program> [args…]`, or remove it with \
             `relay canal quitar`), then re-run `relay setup --check`"
                .to_string(),
            "human",
        );
    }
    if !c.activa {
        return fila(
            "owner-channel",
            EstadoCheck::Ready,
            "no owner alarm channel configured; optional: activate it with \
             `relay canal telegram` or `relay canal comando -- <program> [args…]`"
                .to_string(),
            "optional: run `relay canal telegram` or \
             `relay canal comando -- <program> [args…]` to receive owner \
             alarms; the alarm text leaves this machine through the channel \
             you choose"
                .to_string(),
            "human",
        );
    }
    let tipo = c.tipo.as_deref().unwrap_or("unknown");
    if let Some(error) = &c.ultimo_error {
        return fila(
            "owner-channel",
            EstadoCheck::Warning,
            format!("owner alarm channel ({tipo}) is configured but the last send failed: {error}"),
            "check it with `relay canal estado`, fix or reconfigure it \
             (`relay canal telegram` or `relay canal comando -- <program> [args…]`), \
             then re-run `relay setup --check`"
                .to_string(),
            "human",
        );
    }
    let envio = c.ultimo_envio.as_deref().unwrap_or("no send recorded yet");
    fila_ready(
        "owner-channel",
        format!("owner alarm channel ({tipo}) is configured; last send: {envio}"),
    )
}

/// The way out on a machine with no systemd user session: the motor
/// loop itself, in the foreground in a terminal that stays open
/// (tmux/nohup), attends the registered projects while it runs —
/// unlike the service-install command, which needs the user manager
/// that is not there.
fn arreglo_motor_sin_sesion(casa: &Path, opciones: &Opciones) -> String {
    if opciones.casa.is_some() {
        format!(
            "run the motor loop in the foreground in a terminal that stays open \
             (for example under tmux or nohup): `relay motor run --casa {}`",
            relay_core::citar(&casa.display().to_string())
        )
    } else {
        "run the motor loop in the foreground in a terminal that stays open \
         (for example under tmux or nohup): `relay motor`"
            .to_string()
    }
}

/// The pending `motor` row for a healthy motor whose project is not
/// switched on (`motor != true`): names `proyecto.toml` and the
/// `motor = true` line, actor `agent`. `contexto` is how the healthy
/// motor is described in `observado` — the installed service on the
/// normal branch, the foreground loop without systemd — so the
/// no-systemd row never claims a service that cannot exist there.
fn fila_motor_sin_interruptor(
    motor_proyecto: Option<bool>,
    proyecto: &Path,
    contexto: &str,
) -> FilaCheck {
    let ruta = proyecto.join(".agent-relay/proyecto.toml");
    let (observado, arreglo) = match motor_proyecto {
        Some(false) => (
            format!(
                "{contexto}; `motor = false` in {} switches this project off in the motor",
                ruta.display()
            ),
            format!(
                "set `motor = true` in {} (replace `motor = false`), then re-run `relay setup --check`",
                ruta.display()
            ),
        ),
        _ => (
            format!(
                "{contexto}; `motor = true` is missing in {}: the motor will not attend this project",
                ruta.display()
            ),
            format!(
                "add `motor = true` to {}, then re-run `relay setup --check`",
                ruta.display()
            ),
        ),
    };
    fila("motor", EstadoCheck::Pending, observado, arreglo, "agent")
}

/// The `motor` row: service installed, running and with a recent
/// pass, and the project itself switched on (`motor = true` in its
/// `proyecto.toml`; without it the motor never attends the project,
/// however healthy the service is). A failing service is reported
/// first, with the exact command that fixes it (`relay motor
/// instalar`, the same command `relay setup` runs); only a healthy
/// service can fall to the project's missing switch, named with the
/// file and the line. With no systemd user session there is no
/// service to be healthy: a recent pass (the same threshold as the
/// normal row) with `motor = true` counts as ready — the foreground
/// loop in [`arreglo_motor_sin_sesion`] is the motor on such a
/// machine — and with a recent pass but `motor != true` it falls to
/// the same missing-switch breakdown as the normal row; anything
/// else stays pending naming that lack.
fn fila_motor(m: &LecturaMaquina, motor_proyecto: Option<bool>, proyecto: &Path) -> FilaCheck {
    let motor = &m.motor;
    if m.sin_systemd_usuario {
        if let Some(ts) = motor.ultimo_paso_epoch {
            if motor.ahora_epoch - ts <= MOTOR_PASADA_RECIENTE_S {
                if motor_proyecto == Some(true) {
                    let edad_min = ((motor.ahora_epoch - ts).max(0.0) / 60.0) as u64;
                    return fila_ready(
                        "motor",
                        format!(
                            "motor loop running in the foreground (no user systemd \
                             session on this machine); last pass {edad_min} min ago"
                        ),
                    );
                }
                return fila_motor_sin_interruptor(
                    motor_proyecto,
                    proyecto,
                    "motor loop running in the foreground (no user systemd \
                     session on this machine)",
                );
            }
        }
        return fila(
            "motor",
            EstadoCheck::Pending,
            "no user systemd session on this machine (sin systemd de usuario): \
             `systemctl --user` cannot reach the user manager, so the motor \
             service cannot be installed or run here"
                .to_string(),
            m.arreglo_motor_sin_systemd.clone(),
            "human",
        );
    }
    if !motor.instalado {
        return fila(
            "motor",
            EstadoCheck::Pending,
            "motor service is not installed".to_string(),
            m.arreglo_motor.clone(),
            "agent",
        );
    }
    if !motor.encendido {
        return fila(
            "motor",
            EstadoCheck::Pending,
            "motor service is installed but not running".to_string(),
            m.arreglo_motor.clone(),
            "agent",
        );
    }
    match motor.ultimo_paso_epoch {
        Some(ts) if motor.ahora_epoch - ts <= MOTOR_PASADA_RECIENTE_S => {
            if motor_proyecto != Some(true) {
                return fila_motor_sin_interruptor(
                    motor_proyecto,
                    proyecto,
                    "motor service installed and running",
                );
            }
            let edad_min = ((motor.ahora_epoch - ts).max(0.0) / 60.0) as u64;
            fila_ready(
                "motor",
                format!("motor service installed and running; last pass {edad_min} min ago"),
            )
        }
        Some(ts) => fila(
            "motor",
            EstadoCheck::Pending,
            format!(
                "motor service is running but its last pass is stale ({} min ago)",
                ((motor.ahora_epoch - ts).max(0.0) / 60.0) as u64
            ),
            m.arreglo_motor.clone(),
            "agent",
        ),
        None => fila(
            "motor",
            EstadoCheck::Pending,
            "motor service is running but no pass has been recorded".to_string(),
            m.arreglo_motor.clone(),
            "agent",
        ),
    }
}

/// Builds the ordered `--check` rows from one reading. The first four
/// rows reuse [`requisitos_faltantes`] verbatim (the same list serves
/// `relay setup`); a row whose dependency is pending becomes pending
/// itself, names the blocker and inherits its fix and actor.
fn filas_check(lectura: &LecturaCheck) -> Vec<FilaCheck> {
    let proyecto = lectura.proyecto.display().to_string();
    let proyecto_citado = relay_core::citar(&proyecto);
    let faltas = requisitos_faltantes(&lectura.requisitos);
    let falta = |nombre: &str| faltas.iter().find(|f| f.nombre == nombre);

    let mut filas: Vec<FilaCheck> = Vec::new();
    let mut deps: Vec<Vec<&'static str>> = Vec::new();
    let mut empujar = |fila: FilaCheck, depende: Vec<&'static str>| {
        filas.push(fila);
        deps.push(depende);
    };

    // git
    match falta("git") {
        Some(f) => empujar(
            fila(
                "git",
                EstadoCheck::Pending,
                "git not found on PATH".to_string(),
                f.arreglo.clone(),
                "human",
            ),
            vec![],
        ),
        None => empujar(fila_ready("git", "git found on PATH".to_string()), vec![]),
    }
    // git-repo
    match falta("a git repository") {
        Some(f) => empujar(
            fila(
                "git-repo",
                EstadoCheck::Pending,
                "project is not inside a git work tree".to_string(),
                f.arreglo.clone(),
                "agent",
            ),
            vec!["git"],
        ),
        None => empujar(
            fila_ready("git-repo", "project is inside a git work tree".to_string()),
            vec!["git"],
        ),
    }
    // git-identity (blocked by git-repo: without a work tree there is
    // no project identity to probe). The row never shows the name or
    // the email git resolved — only that both identities resolve.
    match lectura.identidad_git {
        true => empujar(
            fila_ready(
                "git-identity",
                "git author and committer identity are configured \
                 (the name and email are not shown)"
                    .to_string(),
            ),
            vec!["git-repo"],
        ),
        false => empujar(
            fila(
                "git-identity",
                EstadoCheck::Pending,
                "git identity is not configured for this project: \
                 `git var GIT_AUTHOR_IDENT` or `git var GIT_COMMITTER_IDENT` \
                 does not succeed (the name and email are not shown)"
                    .to_string(),
                arreglo_identidad_git(),
                "human",
            ),
            vec!["git-repo"],
        ),
    }
    // gh-session
    match faltas.iter().find(|f| f.nombre.starts_with("gh")) {
        Some(f) => {
            let observado = if f.nombre.contains("GitHub CLI") {
                "`gh` (GitHub CLI) not found on PATH".to_string()
            } else {
                "`gh auth status` failed (no GitHub session)".to_string()
            };
            empujar(
                fila(
                    "gh-session",
                    EstadoCheck::Pending,
                    observado,
                    f.arreglo.clone(),
                    "human",
                ),
                vec![],
            );
        }
        None => empujar(
            fila_ready("gh-session", "`gh auth status` succeeded".to_string()),
            vec![],
        ),
    }
    // harness
    match falta("a supported harness") {
        Some(f) => {
            let soportados = if lectura.requisitos.harnesses_soportados.is_empty() {
                "none declared".to_string()
            } else {
                lectura.requisitos.harnesses_soportados.join(", ")
            };
            empujar(
                fila(
                    "harness",
                    EstadoCheck::Pending,
                    format!(
                        "no supported harness executable found on PATH (supported: {soportados})"
                    ),
                    f.arreglo.clone(),
                    "human",
                ),
                vec![],
            );
        }
        None => empujar(
            fila_ready(
                "harness",
                format!(
                    "supported harness installed: {}",
                    lectura.requisitos.harness_instalados.join(", ")
                ),
            ),
            vec![],
        ),
    }
    // github-remote
    let remoto = &lectura.remoto;
    let fila_remoto = match (&remoto.url, remoto.url.as_deref().and_then(relay_git::github::nombre_de_github)) {
        (None, _) => fila(
            "github-remote",
            EstadoCheck::Pending,
            "no `origin` remote configured".to_string(),
            "create or select a GitHub repository, then run `git remote add origin \
             git@github.com:<owner>/<repo>.git` and push a branch (`git push -u origin HEAD`)"
                .to_string(),
            "human",
        ),
        (Some(url), None) => fila(
            "github-remote",
            EstadoCheck::Pending,
            format!("`origin` is `{url}`, which is not a github.com remote"),
            "point `origin` at a github.com repository: `git remote set-url origin \
             git@github.com:<owner>/<repo>.git`"
                .to_string(),
            "human",
        ),
        (Some(_), Some(nombre)) => match &remoto.permiso {
            Some(p) if permiso_para_subir(p) => fila_ready(
                "github-remote",
                format!(
                    "`origin` is github.com/{nombre} and viewerPermission is {p} (can push branches)"
                ),
            ),
            Some(p) if matches!(p.as_str(), "READ" | "TRIAGE") => fila(
                "github-remote",
                EstadoCheck::Pending,
                format!("`origin` is github.com/{nombre} but viewerPermission is {p} (cannot push branches)"),
                format!(
                    "ask a repository admin to grant push (WRITE) access on github.com/{nombre} to your `gh` account"
                ),
                "human",
            ),
            Some(p) => fila(
                "github-remote",
                EstadoCheck::Warning,
                format!("`origin` is github.com/{nombre} but viewerPermission reported `{p}`, which this check does not classify"),
                "run `gh repo view --json viewerPermission` in the project and confirm WRITE, ADMIN or MAINTAIN".to_string(),
                "human",
            ),
            None => fila(
                "github-remote",
                EstadoCheck::Warning,
                format!(
                    "`origin` is github.com/{nombre} but push permission could not be verified ({})",
                    remoto.error_permiso.as_deref().unwrap_or("`gh repo view` gave no answer")
                ),
                "verify push access with `gh repo view --json viewerPermission` (WRITE, ADMIN or MAINTAIN can push branches)".to_string(),
                "human",
            ),
        },
    };
    empujar(fila_remoto, vec!["git-repo", "gh-session"]);

    // config (exists, readable, minimal dev harness declared)
    let cfg = &lectura.config;
    let fila_config = if let Some(error) = &cfg.error {
        fila(
            "config",
            EstadoCheck::Pending,
            format!("cannot read .agent-relay/proyecto.toml: {error}"),
            format!("fix .agent-relay/proyecto.toml ({error}), then re-run `relay setup --check`"),
            "human",
        )
    } else if !cfg.existe {
        fila(
            "config",
            EstadoCheck::Pending,
            "no .agent-relay/proyecto.toml".to_string(),
            format!("run `relay setup {proyecto_citado}` to write the minimal config"),
            "agent",
        )
    } else if cfg.harness_dev.is_none() {
        let soportados = if lectura.requisitos.harnesses_soportados.is_empty() {
            "a supported harness".to_string()
        } else {
            lectura.requisitos.harnesses_soportados.join(", ")
        };
        fila(
            "config",
            EstadoCheck::Pending,
            "no dev harness declared in .agent-relay/proyecto.toml ([roles.dev] harness)".to_string(),
            format!(
                "declare the dev harness in .agent-relay/proyecto.toml: `harness = \"<supported harness>\"` under `[roles.dev]` (supported: {soportados})"
            ),
            "agent",
        )
    } else {
        fila_ready(
            "config",
            format!(
                ".agent-relay/proyecto.toml present; dev harness is `{}`",
                cfg.harness_dev.as_deref().unwrap_or_default()
            ),
        )
    };
    empujar(fila_config, vec![]);

    // gate (a real one: `true` proves nothing). Decided on the list
    // of declared commands: ready only when some command is neither
    // empty nor `true` — `["true"]` or `["true", "true"]` prove
    // nothing, `["true", "cargo test"]` does.
    let comandos_reales: Vec<&str> = cfg
        .gate_comandos
        .iter()
        .map(|c| c.trim())
        .filter(|c| !c.is_empty() && *c != "true")
        .collect();
    let fila_gate = match comandos_reales.first() {
        Some(_) => fila_ready("gate", format!("gate is `{}`", comandos_reales.join(", "))),
        None => {
            let observado = if cfg.gate_comandos.iter().any(|c| !c.trim().is_empty()) {
                "gate is `true`, which proves nothing (every declared command is `true` or empty)"
                    .to_string()
            } else {
                "no gate declared in .agent-relay/proyecto.toml".to_string()
            };
            let arreglo = match cfg.gate_deducido {
                Some(d) => format!(
                    "set `gate = \"{d}\"` in .agent-relay/proyecto.toml (deduced from this layout), then run `relay generar {proyecto_citado}` and re-run `relay setup --check`"
                ),
                None => format!(
                    "declare a real gate command: set `gate = \"<command>\"` in .agent-relay/proyecto.toml (not `true`), then run `relay generar {proyecto_citado}` and re-run `relay setup --check`"
                ),
            };
            fila("gate", EstadoCheck::Pending, observado, arreglo, "agent")
        }
    };
    empujar(fila_gate, vec!["config"]);

    // generated-files
    let fila_generados = match &lectura.generado {
        Ok(()) => fila_ready(
            "generated-files",
            ".agent-relay/README.md, ORG.md and FLUJO.md are current".to_string(),
        ),
        Err(motivo) => fila(
            "generated-files",
            EstadoCheck::Pending,
            format!("generated files are not current: {motivo}"),
            format!("run `relay generar {proyecto_citado}` and commit the generated files"),
            "agent",
        ),
    };
    empujar(fila_generados, vec!["config"]);

    // install-entries (entries + plugin, the `relay install --check` verdict)
    let fila_install = match &lectura.install {
        Err(error) => fila(
            "install-entries",
            EstadoCheck::Pending,
            format!("`relay install --check` could not run: {error}"),
            format!(
                "run `relay install {proyecto_citado} --check`, fix what it names, then re-run `relay setup --check`"
            ),
            "agent",
        ),
        Ok(chequeo) => {
            use super::dist::PluginEstado;
            let mut problemas: Vec<String> = chequeo.errores.clone();
            match &chequeo.plugin {
                PluginEstado::Problema(p) => problemas.push(format!("plugin buzon-relay: {p}")),
                PluginEstado::SinSkill => {
                    problemas.push("plugin buzon-relay: sin skill a la vista".to_string())
                }
                PluginEstado::Instalado | PluginEstado::Omitido(_) => {}
            }
            if problemas.is_empty() {
                let mut observado = match &chequeo.plugin {
                    PluginEstado::Instalado => {
                        "entries and buzon-relay plugin are current".to_string()
                    }
                    PluginEstado::Omitido(motivo) => {
                        format!("entries are current; buzon-relay plugin omitted ({motivo})")
                    }
                    PluginEstado::SinSkill | PluginEstado::Problema(_) => {
                        "entries are current".to_string()
                    }
                };
                if !chequeo.avisos.is_empty() {
                    observado.push_str(&format!("; warnings: {}", chequeo.avisos.join("; ")));
                }
                fila_ready("install-entries", observado)
            } else {
                fila(
                    "install-entries",
                    EstadoCheck::Pending,
                    format!("install check is not current: {}", problemas.join(", ")),
                    format!("run `relay install {proyecto_citado}`"),
                    "agent",
                )
            }
        }
    };
    empujar(fila_install, vec!["config"]);

    // config-committed (config + generated files; a git that fails
    // to answer is a warning carrying its error, never a clean row)
    let fila_commit = match &lectura.config_commit {
        CommitConfig::Limpio => fila_ready(
            "config-committed",
            "the config, the generated files and the canonical entries the launcher \
             demands are tracked, in HEAD and clean and in origin/main"
                .to_string(),
        ),
        CommitConfig::Faltan(faltan) => {
            // The fix must work as written: when everything pending is
            // already committed and only the push is missing, an
            // add/commit prefix fails with nothing to commit and the
            // push never runs — so then the fix is the push alone.
            let arreglo = if faltan.iter().all(|f| f.ends_with("(not in origin/main)")) {
                format!("in {proyecto}: `git push origin main`")
            } else {
                let archivos_citados: Vec<String> = lectura
                    .archivos_versionados
                    .iter()
                    .map(|f| relay_core::citar(f))
                    .collect();
                format!(
                    "in {proyecto}: `git add {} && git commit -m \"relay setup: commit \
                     project config\" && git push origin main`",
                    archivos_citados.join(" ")
                )
            };
            fila(
                "config-committed",
                EstadoCheck::Pending,
                format!("not committed cleanly: {}", faltan.join(", ")),
                arreglo,
                "agent",
            )
        }
        CommitConfig::ErrorGit(error) => fila(
            "config-committed",
            EstadoCheck::Warning,
            format!("git could not verify the committed config: {error}"),
            format!("fix git in {proyecto} ({error}), then re-run `relay setup --check`"),
            "human",
        ),
    };
    empujar(fila_commit, vec!["git-repo", "config"]);

    // project-registered (once, comparing resolved paths)
    let fila_registro = match &lectura.gestion {
        Err(error) => fila(
            "project-registered",
            EstadoCheck::Pending,
            format!("cannot resolve the management root: {error}"),
            format!(
                "fix the `gestion` declaration in .agent-relay/proyecto.toml ({error}), then re-run `relay setup --check`"
            ),
            "agent",
        ),
        Ok(gestion) => match &lectura.registro {
            Err(error) => fila(
                "project-registered",
                EstadoCheck::Warning,
                format!("cannot read {}: {error}", lectura.registro_ruta.display()),
                format!(
                    "fix {} ({error}), then re-run `relay setup --check`",
                    lectura.registro_ruta.display()
                ),
                "human",
            ),
            Ok(entradas) => {
                let coinciden: Vec<&(String, String)> = entradas
                    .iter()
                    .filter(|(repo, _)| relay_core::fs::misma_ruta(Path::new(repo), &lectura.proyecto))
                    .collect();
                match coinciden.len() {
                    0 => fila(
                        "project-registered",
                        EstadoCheck::Pending,
                        format!("project is not registered in {}", lectura.registro_ruta.display()),
                        format!(
                            "run `relay setup {proyecto_citado}` to register this project in {}",
                            lectura.registro_ruta.display()
                        ),
                        "agent",
                    ),
                    1 if relay_core::fs::misma_ruta(Path::new(&coinciden[0].1), gestion) => {
                        fila_ready(
                            "project-registered",
                            format!(
                                "registered once in {} with gestion {}",
                                lectura.registro_ruta.display(),
                                coinciden[0].1
                            ),
                        )
                    }
                    1 => fila(
                        "project-registered",
                        EstadoCheck::Pending,
                        format!(
                            "registered in {} with gestion {} but the config resolves {}",
                            lectura.registro_ruta.display(),
                            coinciden[0].1,
                            gestion.display()
                        ),
                        format!(
                            "fix the [[proyecto]] entry for this repo in {} so its gestion is {}",
                            lectura.registro_ruta.display(),
                            gestion.display()
                        ),
                        "agent",
                    ),
                    n => fila(
                        "project-registered",
                        EstadoCheck::Pending,
                        format!(
                            "project is registered {n} times in {} ({}): two spellings of one folder are still two entries unless the paths resolve to one",
                            lectura.registro_ruta.display(),
                            coinciden
                                .iter()
                                .map(|(repo, _)| repo.clone())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        format!(
                            "remove the duplicate [[proyecto]] entries for this repo from {}, keeping one",
                            lectura.registro_ruta.display()
                        ),
                        "agent",
                    ),
                }
            }
        },
    };
    empujar(fila_registro, vec!["config"]);

    // po-session (the `relay verificar` evaluation, silently): ready only
    // when verificar accepts, a supervisor (rol `po`) is actually
    // registered in the gestion — an empty registry passes verificar
    // leniently, but it is not a registered PO — and that registered
    // supervisor is the session identidad assigns the supervisor
    // mailbox to. Registered with no assignment (installs from before
    // the mailbox assignment existed) or with another session attending
    // the mailbox, the row stays pending naming the one fix command.
    let (supervisores_registrados, buzon_po, asignada) = match &lectura.gestion {
        Ok(gestion) => {
            let ids: Vec<String> = super::verificar::registrados(gestion)
                .iter()
                .filter(|f| {
                    f.rol
                        .as_deref()
                        .is_some_and(|r| r.eq_ignore_ascii_case("po"))
                })
                .filter_map(|f| f.sesion.clone())
                .collect();
            let buzon = relay_config::buzon_de_rol_en_gestion(&lectura.proyecto, gestion, "po")
                .unwrap_or_else(|| relay_config::po_de_en(&lectura.proyecto));
            let asignada = sesion_que_atiende(gestion, &buzon);
            (ids, buzon, asignada)
        }
        Err(_) => (Vec::new(), relay_config::po_de_en(&lectura.proyecto), None),
    };
    let supervisor_registrado = !supervisores_registrados.is_empty();
    let actor_po = if lectura.sesion_en_curso {
        "agent"
    } else {
        "human"
    };
    let fila_po = match &lectura.po {
        Ok(()) if supervisor_registrado => match &asignada {
            Some(asignada) if supervisores_registrados.contains(asignada) => fila_ready(
                "po-session",
                "`relay verificar` accepts the current session".to_string(),
            ),
            Some(otra) => fila(
                "po-session",
                EstadoCheck::Pending,
                format!(
                    "mailbox {buzon_po} is attended by session {otra}, not by the \
                     registered supervisor (po)"
                ),
                format!(
                    "run `{}` from the PO session, then re-run `relay setup --check`",
                    comando_reemplazo_po(otra, &lectura.proyecto)
                ),
                actor_po,
            ),
            None => fila(
                "po-session",
                EstadoCheck::Pending,
                format!(
                    "supervisor (po) is registered but mailbox {buzon_po} has no \
                     assigned session"
                ),
                "open the PO session in the project and register it (`relay registrar --rol po`), \
                 then re-run `relay setup --check`"
                    .to_string(),
                actor_po,
            ),
        },
        Ok(()) => fila(
            "po-session",
            EstadoCheck::Pending,
            "no supervisor (po) is registered in the gestion".to_string(),
            "open the PO session in the project and register it (`relay registrar --rol po`), \
             then re-run `relay setup --check`"
                .to_string(),
            actor_po,
        ),
        Err(mensaje) => {
            // A session-cause rejection is fixed by registering, but
            // plain `relay registrar --rol po` was just refused when
            // another session attends the mailbox: name the single
            // replacement command (with the project path, so it works
            // copied from any folder) instead.
            let arreglo = if super::verificar::es_causa_de_sesion(mensaje) {
                asignada.as_deref().map_or_else(
                    || primer_arreglo_verificar(mensaje),
                    |otra| {
                        format!(
                            "run `{}` from the PO session, then re-run `relay setup --check`",
                            comando_reemplazo_po(otra, &lectura.proyecto)
                        )
                    },
                )
            } else {
                primer_arreglo_verificar(mensaje)
            };
            fila(
                "po-session",
                EstadoCheck::Pending,
                format!("`relay verificar` rejected: {mensaje}"),
                arreglo,
                actor_po,
            )
        }
    };
    empujar(fila_po, vec!["generated-files"]);

    // Machine rows (disk, temp-dir, quotas, motor): independent of the
    // project rows — each marks only itself.
    let maquina = &lectura.maquina;
    empujar(fila_disco(maquina), vec![]);
    empujar(fila_tmp(maquina), vec![]);
    empujar(fila_cupos(maquina), vec![]);
    empujar(
        fila_motor(maquina, lectura.config.motor, &lectura.proyecto),
        vec![],
    );
    empujar(fila_owner_channel(&maquina.canal), vec![]);

    // A row blocked by a pending dependency is pending itself, names
    // the blocker and inherits its fix and actor. Dependencies always
    // point backwards, so one pass in order finalizes every blocker.
    for i in 0..filas.len() {
        let bloqueantes: Vec<&'static str> = deps[i]
            .iter()
            .copied()
            .filter(|dep| {
                filas
                    .iter()
                    .find(|f| f.id == *dep)
                    .is_some_and(|f| f.estado == EstadoCheck::Pending)
            })
            .collect();
        if bloqueantes.is_empty() {
            continue;
        }
        let Some(primero) = filas.iter().find(|f| f.id == bloqueantes[0]) else {
            continue;
        };
        let (arreglo_bloqueo, actor_bloqueo) = (primero.arreglo.clone(), primero.actor);
        let fila = &mut filas[i];
        let previo = std::mem::replace(
            &mut fila.observado,
            format!("blocked by `{}`", bloqueantes[0]),
        );
        if fila.estado != EstadoCheck::Ready {
            fila.observado = format!("blocked by `{}`; also: {previo}", bloqueantes[0]);
        }
        fila.estado = EstadoCheck::Pending;
        fila.arreglo = arreglo_bloqueo;
        fila.actor = actor_bloqueo;
        fila.bloqueado_por = bloqueantes;
    }
    filas
}

/// The first pending row, when any: its fix is the only next step the
/// text form prints.
fn primer_pendiente(filas: &[FilaCheck]) -> Option<&FilaCheck> {
    filas.iter().find(|f| f.estado == EstadoCheck::Pending)
}

/// `--check` exit code: 1 when any row is pending, 0 otherwise. A
/// warning never changes it.
fn codigo_check(filas: &[FilaCheck]) -> i32 {
    if primer_pendiente(filas).is_some() {
        1
    } else {
        0
    }
}

/// The text form: one line per row in order, and only the first
/// pending fix as the next step.
fn render_texto_check(proyecto: &Path, filas: &[FilaCheck]) -> String {
    render_texto_titulo(proyecto, filas, "relay setup --check")
}

/// [`render_texto_check`] under another command title (`--probar` prints
/// the same rows, check first and the three probes after them).
fn render_texto_titulo(proyecto: &Path, filas: &[FilaCheck], titulo: &str) -> String {
    let mut salida = format!("{titulo}: {}\n", proyecto.display());
    for fila in filas {
        if fila.estado == EstadoCheck::Ready {
            salida.push_str(&format!(
                "[ready] {}: {} (actor: {})\n",
                fila.id, fila.observado, fila.actor
            ));
        } else {
            salida.push_str(&format!(
                "[{}] {}: {}; fix: {}; actor: {}\n",
                fila.estado.nombre(),
                fila.id,
                fila.observado,
                fila.arreglo,
                fila.actor
            ));
        }
    }
    if let Some(primero) = primer_pendiente(filas) {
        salida.push_str(&format!("next step: {}\n", primero.arreglo));
    }
    salida
}

/// The JSON form: the same rows, same states, `next_step` naming only
/// the first pending fix (`null` when nothing is pending).
fn render_json_check(proyecto: &Path, filas: &[FilaCheck]) -> String {
    let checks: Vec<serde_json::Value> = filas
        .iter()
        .map(|f| {
            serde_json::json!({
                "id": f.id,
                "status": f.estado.nombre(),
                "observed": f.observado,
                "fix": f.arreglo,
                "actor": f.actor,
                "blocked_by": f.bloqueado_por,
            })
        })
        .collect();
    let next_step = primer_pendiente(filas).map(|f| f.arreglo.clone());
    serde_json::json!({
        "project": proyecto.display().to_string(),
        "checks": checks,
        "next_step": next_step,
    })
    .to_string()
}

/// Whether `ruta` sits on a tmpfs mount, from `montajes` text in
/// `/proc/mounts` shape (`source mountpoint fstype ...`): the longest
/// matching mountpoint wins. `None` when no mount covers `ruta`.
#[cfg(any(target_os = "linux", test))]
fn tmp_en_memoria_en(ruta: &Path, montajes: &str) -> Option<bool> {
    let mut mejor: Option<(usize, &str)> = None;
    for linea in montajes.lines() {
        let mut partes = linea.split_whitespace();
        let (Some(_fuente), Some(montaje), Some(fstype)) =
            (partes.next(), partes.next(), partes.next())
        else {
            continue;
        };
        let montaje = montaje.replace("\\040", " ");
        if ruta.starts_with(Path::new(&montaje))
            && mejor.is_none_or(|(largo, _)| montaje.len() >= largo)
        {
            mejor = Some((montaje.len(), fstype));
        }
    }
    mejor.map(|(_, fstype)| fstype == "tmpfs")
}

/// Whether `ruta` sits in memory: on Linux, the fstype of the mount
/// covering it in `/proc/mounts` (`tmpfs` or not); `None` when the
/// mount table cannot be read or the system has no such table.
#[cfg(target_os = "linux")]
fn tmp_en_memoria(ruta: &Path) -> Option<bool> {
    let montajes = std::fs::read_to_string("/proc/mounts").ok()?;
    let canonica = relay_core::fs::canonical(ruta).ok()?;
    tmp_en_memoria_en(&canonica, &montajes)
}

/// Off Linux there is no mount table this check trusts, so the
/// temp-dir row says it cannot tell instead of guessing.
#[cfg(not(target_os = "linux"))]
fn tmp_en_memoria(_ruta: &Path) -> Option<bool> {
    None
}

/// Gathers the machine reading without writing anything: free disk
/// at the received casa's worktrees folder (`espacio_libre_gb`
/// against `topes::disco_min_gb_en` of that same casa), the gates' temp directory
/// (the machine's `[resources] tmp_dir`, else the system default),
/// the quotas (`cupo_maquina`, `ranuras::limite_maquina`, the thread
/// cap `threads_for` computes, cores and RAM) and the motor status
/// (`instalacion::estado_servicio` plus its last-pass mark).
fn lectura_maquina(proyecto: &Path, casa: &Path, opciones: &Opciones) -> LecturaMaquina {
    // Free disk is measured at the received casa's worktrees folder
    // (`<casa>/worktrees/<repo>`, the `worktrees_root` shape with the
    // casa injected instead of the environment's): `worktrees_root`
    // resolves its own casa and would ignore `--casa`, comparing
    // another casa's volume against this casa's floor.
    // `fs::worktrees_dir` does not serve here: it spells the legacy
    // folder under a parent, not the new root.
    // The folder may not exist yet (first check on a fresh machine):
    // probe its nearest existing ancestor, same volume.
    let nombre = proyecto.file_name().unwrap_or_default();
    let mut ruta_disco = casa.join(relay_core::fs::WORKTREES_HOME).join(nombre);
    while !ruta_disco.exists() {
        if !ruta_disco.pop() {
            break;
        }
    }
    let tmp_dir = relay_config::tmp_dir_maquina_en(casa).unwrap_or_else(std::env::temp_dir);
    let tmp_en_memoria = tmp_en_memoria(&tmp_dir);
    let devs =
        relay_engine_base::cupo::cupo_maquina(Some(casa), relay_engine_base::cupo::Tipo::Dev);
    let nucleos = relay_core::dev_limits::machine_cores();
    let binario = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
    let spec = relay_engine_base::instalacion::motor_spec(
        &binario.to_string_lossy(),
        &casa.to_string_lossy(),
        &std::env::var("PATH").unwrap_or_default(),
        "",
    );
    let estado = relay_engine_base::instalacion::estado_servicio(&spec);
    let ultimo_paso_epoch = std::fs::read_to_string(
        casa.join(relay_engine_base::instalacion::DIR_ESTADO)
            .join("ultimo.json"),
    )
    .ok()
    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    .and_then(|v| v.get("ts")?.as_f64());
    let arreglo_motor = if opciones.casa.is_some() {
        format!(
            "run `relay motor instalar --casa {}`",
            relay_core::citar(&casa.display().to_string())
        )
    } else {
        "run `relay motor instalar`".to_string()
    };
    LecturaMaquina {
        disco_libre_gb: relay_core::fs::espacio_libre_gb(&ruta_disco),
        disco_min_gb: relay_config::topes::disco_min_gb_en(Some(casa)),
        ruta_disco,
        tmp_dir,
        tmp_en_memoria,
        tmp_sugerido: casa.join("tmp"),
        config_maquina: casa.join("config.toml"),
        devs,
        pesados: relay_gate::ranuras::limite_maquina(casa),
        hilos_por_pesado: relay_core::dev_limits::threads_for(nucleos, devs),
        nucleos,
        ram_gb: relay_core::carga::memory()
            .get("mem_total_mb")
            .and_then(serde_json::Value::as_f64)
            .map(|mb| mb / 1000.0),
        motor: LecturaMotor {
            instalado: estado.instalado,
            encendido: estado.encendido,
            ultimo_paso_epoch,
            ahora_epoch: relay_core::entorno::epoch_now(),
        },
        canal: lectura_canal(casa),
        arreglo_motor,
        sin_systemd_usuario: relay_engine_base::instalacion::sin_sesion_systemd_usuario(),
        arreglo_motor_sin_systemd: arreglo_motor_sin_sesion(casa, opciones),
    }
}

/// Gathers the `--check` reading without writing anything and builds
/// its rows. Nothing is installed, registered or prompted for: every
/// probe is a read (config, registry, git config and status,
/// `gh repo view`, `install` in check mode, `verificar`).
fn filas_de_check(
    opciones: &Opciones,
    proyecto: &Path,
    sistema: &impl Entorno,
    soportados: &[relay_engine_base::firmante::Adapter],
    requisitos: &LecturaRequisitos,
) -> Vec<FilaCheck> {
    let existente = leer_existente(proyecto);
    let config = match &existente {
        Ok(ex) => LecturaConfigCheck {
            existe: proyecto.join(".agent-relay/proyecto.toml").is_file(),
            error: None,
            gate_comandos: ex.gate_comandos.clone(),
            gate_deducido: gate_deducido(proyecto),
            harness_dev: ex.harness_dev.clone(),
            motor: ex.motor,
        },
        Err(error) => LecturaConfigCheck {
            existe: true,
            error: Some(error.clone()),
            gate_comandos: Vec::new(),
            gate_deducido: gate_deducido(proyecto),
            harness_dev: None,
            motor: None,
        },
    };
    let gestion = match &existente {
        Ok(ex) => resolver_gestion(proyecto, sistema, opciones.gestion.as_deref(), ex)
            .map(|(ruta, _)| ruta)
            .map_err(|e| e.to_string()),
        Err(error) => Err(error.clone()),
    };
    let casa = casa_maquina(opciones, sistema);
    let archivos_versionados = archivos_versionados(&dir_adapters(opciones, proyecto));
    let registro_ruta = casa.join("proyectos.toml");
    let registro = relay_config::leer_registro(&registro_ruta).map(|r| {
        r.proyecto
            .iter()
            .map(|e| (e.repo.clone(), e.gestion.clone()))
            .collect::<Vec<(String, String)>>()
    });
    let lectura = LecturaCheck {
        proyecto: proyecto.to_path_buf(),
        requisitos: requisitos.clone(),
        remoto: remoto_leido(proyecto),
        config,
        generado: relay_gate::arbol_generado::verificar(proyecto)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        install: super::dist::chequeo_install(
            proyecto,
            opciones.gestion.clone(),
            opciones.adapters_dir.clone(),
        ),
        config_commit: verificar_commit_config(proyecto, &archivos_versionados),
        archivos_versionados,
        registro: registro.map_err(|e| e.to_string()),
        registro_ruta,
        gestion,
        po: super::verificar::evaluar_silencioso(
            &[proyecto.to_string_lossy().into_owned()],
            sistema,
        ),
        sesion_en_curso: super::verificar::resolver_sesion(sistema, None, None, soportados)
            .is_some(),
        maquina: lectura_maquina(proyecto, &casa, opciones),
        identidad_git: identidad_git_ok(proyecto),
    };
    filas_check(&lectura)
}

/// Renders check rows (text or `--json`) under `titulo` and returns the
/// `--check` exit code for them.
fn imprimir_filas(opciones: &Opciones, proyecto: &Path, filas: &[FilaCheck], titulo: &str) -> i32 {
    if opciones.json {
        println!("{}", render_json_check(proyecto, filas));
    } else if titulo == "relay setup --check" {
        print!("{}", render_texto_check(proyecto, filas));
    } else {
        print!("{}", render_texto_titulo(proyecto, filas, titulo));
    }
    codigo_check(filas)
}

/// `relay setup --check`: the rows of [`filas_de_check`], nothing else.
fn ejecutar_check(
    opciones: &Opciones,
    proyecto: &Path,
    sistema: &impl Entorno,
    soportados: &[relay_engine_base::firmante::Adapter],
    requisitos: &LecturaRequisitos,
) -> i32 {
    let filas = filas_de_check(opciones, proyecto, sistema, soportados, requisitos);
    imprimir_filas(opciones, proyecto, &filas, "relay setup --check")
}

/// Default bound of the model probe: one minimal call must answer
/// inside it. `AGENT_RELAY_PROBAR_TIMEOUT_S` overrides it (doubles in
/// tests pin the bound instead of waiting the real one out).
const PROBAR_MODELO_LIMITE_S: f64 = 120.0;

/// A probe bound in seconds from `clave`: the override when it parses
/// to a finite number in `(0, 3600]`, else `defecto`. The finiteness and
/// the cap matter: `Duration::from_secs_f64` panics on an infinite or
/// enormous bound, so an absurd override falls back instead.
fn segundos_probe(sistema: &impl Entorno, clave: &str, defecto: f64) -> f64 {
    sistema
        .var(clave)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0 && *s <= 3600.0)
        .unwrap_or(defecto)
}

/// The model probe bound in force ([`segundos_probe`] over
/// `AGENT_RELAY_PROBAR_TIMEOUT_S`, default [`PROBAR_MODELO_LIMITE_S`]).
fn limite_modelo(sistema: &impl Entorno) -> f64 {
    segundos_probe(
        sistema,
        "AGENT_RELAY_PROBAR_TIMEOUT_S",
        PROBAR_MODELO_LIMITE_S,
    )
}

/// First non-empty line of `texto`, trimmed (the one line a pending
/// probe row may quote from a failed call).
fn primera_linea_texto(texto: &str) -> &str {
    texto
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no output")
        .trim()
}

/// Model probe: one minimal call through the declared dev harness'
/// adapter (`relay_harness::fabrica::lanzar_con` owns the name-to-
/// adapter map, so this code names no harness) with the declared dev
/// model, bounded by [`limite_modelo`]. Runs on the gate runner's
/// bounded execution (clean environment, hard timeout, whole tree
/// killed past the bound).
fn probar_modelo(
    proyecto: &Path,
    sistema: &impl Entorno,
    harness: &str,
    modelo: Option<&str>,
) -> FilaCheck {
    use relay_harness::lanzar_opencode::Arranque;
    let arreglo = format!(
        "run a minimal call with the declared dev harness `{harness}` and fix what it reports, \
         then re-run `relay setup {} --probar`",
        relay_core::citar(&proyecto.display().to_string())
    );
    let binario = relay_harness::fabrica::binario_de(harness);
    let skill = relay_core::fs::skill_dir();
    let adaptador = relay_harness::fabrica::lanzar_con(harness, &binario, &skill);
    let arranque = Arranque {
        binario: &binario,
        titulo: "relay setup --probar: model probe",
        buzon: "",
        modelo,
        herramientas: &[],
        ..Default::default()
    };
    let limite = limite_modelo(sistema);
    // One foreground call, never the (possibly background) launch argv:
    // a `--bg` spawn exits 0 at once with the session still alive, which
    // proves nothing about the model answering.
    let mut argv = match adaptador.comando_minimo(&arranque) {
        Ok(argv) => argv,
        Err(e) => {
            return fila(
                "model",
                EstadoCheck::Pending,
                format!("cannot build the minimal call for `{harness}`: {e}"),
                arreglo,
                "human",
            );
        }
    };
    argv.push("Reply with exactly: ok".to_string());
    // The child's environment is a real dev child's: `entorno_dev_para`
    // for this harness (its declared model key included, foreign keys
    // and credentials excluded; its values never printed). The gate
    // runner only passes its suite names from the base map, so the
    // rest travels in `extra`.
    let ruta_relay = relay_core::fs::ruta_programa_instalado(&skill);
    let hijo = relay_engine_base::lanzador::entorno_dev::entorno_dev_para(
        harness,
        Some(&ruta_relay),
        relay_engine::lanzador::real::dev_child_env(proyecto),
    );
    let mut entorno = std::collections::BTreeMap::new();
    let mut extra = std::collections::BTreeMap::new();
    for (nombre, valor) in hijo {
        if relay_gate::runner::ENTORNO_SUITE.contains(&nombre.as_str()) {
            entorno.insert(nombre, valor);
        } else {
            extra.insert(nombre, valor);
        }
    }
    let permitir: Vec<String> = entorno.keys().cloned().collect();
    // Forward the house under its canonical name: the child resolves
    // `AGENT_RELAY_CASA` first and the legacy alias after it, so a house
    // inherited only as `AGENT_RELAY_DIR` still reaches the child.
    if let Some(dir) = relay_core::entorno::casa_de_entorno(sistema) {
        extra.insert(
            relay_core::entorno::CASA_ENV.to_string(),
            dir.to_string_lossy().into_owned(),
        );
    }
    let sufijo_modelo = modelo
        .filter(|m| !m.trim().is_empty())
        .map_or_else(String::new, |m| format!(" (model `{m}`)"));
    match relay_gate::runner::correr(
        &argv,
        proyecto,
        &entorno,
        &permitir,
        &extra,
        &std::env::temp_dir(),
        Some(limite),
    ) {
        Err(e) => fila(
            "model",
            EstadoCheck::Pending,
            format!("minimal call with `{harness}` could not run: {e}"),
            arreglo,
            "human",
        ),
        Ok(corrida) if corrida.expiro => fila(
            "model",
            EstadoCheck::Pending,
            format!(
                "minimal call with `{harness}`{sufijo_modelo} did not answer within {limite}s (timed out)"
            ),
            arreglo,
            "human",
        ),
        Ok(corrida) if corrida.codigo == Some(0) && !corrida.salida.trim().is_empty() => {
            fila_ready(
                "model",
                format!(
                    "minimal call with `{harness}`{sufijo_modelo} answered within {limite}s"
                ),
            )
        }
        Ok(corrida) if corrida.codigo == Some(0) => fila(
            "model",
            EstadoCheck::Pending,
            format!(
                "minimal call with `{harness}`{sufijo_modelo} exited 0 without a model reply (empty output)"
            ),
            arreglo,
            "human",
        ),
        Ok(corrida) => fila(
            "model",
            EstadoCheck::Pending,
            format!(
                "minimal call with `{harness}`{sufijo_modelo} exited with {:?}: {}",
                corrida.codigo,
                primera_linea_texto(&corrida.salida)
            ),
            arreglo,
            "human",
        ),
    }
}

/// Writes a probe gate run's output to the gate-logs folder (the one
/// path [`relay_gate::delivery::ruta_log`] joins) and returns its path.
fn log_de_probar(gestion: &Path, tip: &str, salida: &str) -> PathBuf {
    let stem = relay_gate::delivery::log_stem(tip, &crate::salida::ahora_sello());
    let ruta = relay_gate::delivery::ruta_log(
        gestion,
        &format!("setup-probar-{stem}-{}.log", std::process::id()),
    );
    if let Some(padre) = ruta.parent() {
        let _ = std::fs::create_dir_all(padre);
    }
    let _ = std::fs::write(&ruta, salida);
    ruta
}

/// Tip the gate probe runs over: the local `main` branch when the
/// project has one, else the checkout's HEAD (a fresh setup's own
/// branch). Read-only (`git rev-parse`).
fn tip_de_probar(proyecto: &Path) -> Result<String, String> {
    let main = format!("refs/heads/{}^{{commit}}", relay_git::fusion::NOMBRE);
    for referencia in [main.as_str(), "HEAD^{commit}"] {
        if let Ok(salida) = correr_git(proyecto, &["rev-parse", "--verify", referencia]) {
            if salida.status.success() {
                let sha = String::from_utf8_lossy(&salida.stdout).trim().to_string();
                if !sha.is_empty() {
                    return Ok(sha);
                }
            }
        }
    }
    Err("no commit could be read (`main` or HEAD)".to_string())
}

/// Gate probe: the declared gate commands over a clean tree of the
/// main tip, through `relay-gate`'s own tree execution with a gate
/// slot held for the whole run ([`relay_gate::tree::run`] with
/// `gate = true`). The `[estado]` is the one `pasos_y_entorno`
/// resolved, exactly as `deliver` uses it, so a project declaring
/// dependencies or `[estado].instalar` is probed with them, not
/// against an empty state that could go false red or false green.
/// A red run leaves its output in the gate log named in the row.
/// `disco` is the host measurement in production ([`relay_gate::tree::Disco::Maquina`])
/// and injected in tests, so no test depends on the machine's free disk
/// (GATE-DISCO-AISLADO, as in `gate_ejecutar`).
fn probar_gate(
    proyecto: &Path,
    gestion: &Path,
    existente: &Existente,
    disco: relay_gate::tree::Disco,
) -> FilaCheck {
    let fases: Vec<String> = existente
        .gate_comandos
        .iter()
        .filter(|c| !c.trim().is_empty())
        .cloned()
        .collect();
    let arreglo = format!(
        "fix the project gate (`{}`), then re-run `relay setup {} --probar`",
        fases.join(", "),
        relay_core::citar(&proyecto.display().to_string())
    );
    if fases.is_empty() {
        return fila(
            "gate",
            EstadoCheck::Pending,
            "no gate declared in .agent-relay/proyecto.toml".to_string(),
            arreglo,
            "agent",
        );
    }
    let tip = match tip_de_probar(proyecto) {
        Ok(tip) => tip,
        Err(e) => {
            return fila(
                "gate",
                EstadoCheck::Pending,
                format!("cannot read the main tip for the clean tree: {e}"),
                arreglo,
                "agent",
            );
        }
    };
    let corto: String = tip.chars().take(12).collect();
    let cfg = match relay_config::proyecto::leer(proyecto) {
        Ok(cfg) => cfg,
        Err(e) => {
            return fila(
                "gate",
                EstadoCheck::Pending,
                format!("cannot read .agent-relay/proyecto.toml: {e}"),
                arreglo,
                "agent",
            );
        }
    };
    // The real gate's own preparation, shared with delivery: `extra`
    // from `GATE_BASE`/`GATE_HEAD` plus the project's declared env, the
    // steps with `{seleccion}` expanded over that range. Without it a
    // gate reading those would go red in false here.
    let preparado = match relay_gate::delivery::pasos_y_entorno(
        &relay_git::arbol::GitCli,
        proyecto,
        &tip,
        None,
        &cfg,
        fases.clone(),
        None,
    ) {
        Ok(preparado) => preparado,
        Err(e) => {
            return fila(
                "gate",
                EstadoCheck::Pending,
                format!("cannot prepare the gate run on a clean tree of {corto}: {e}"),
                arreglo,
                "agent",
            );
        }
    };
    let setup_gate = relay_gate::tree::Setup {
        tool: crate::raiz::raiz_repo().unwrap_or_else(|| proyecto.to_path_buf()),
        project: proyecto.to_path_buf(),
        gestion: gestion.to_path_buf(),
        tip: tip.clone(),
        phases: preparado.steps,
        junit: cfg.junit.clone(),
        known_failures: cfg.fallos_conocidos.clone(),
        extra: preparado.extra,
        state: preparado.state,
        timeout_s: cfg.topes.gate_tope_s,
        test_max_s: cfg.topes.pt_test_max_s,
        failures_max: cfg.topes.pt_fallos_max,
        clean_junit: false,
        disco,
    };
    match relay_gate::tree::run(&setup_gate, &relay_git::arbol::GitCli, true) {
        Err(e) => fila(
            "gate",
            EstadoCheck::Pending,
            format!("gate could not run on a clean tree of {corto}: {e}"),
            arreglo,
            "agent",
        ),
        Ok(ran) if ran.run.timed_out => {
            let log = log_de_probar(gestion, &tip, &ran.run.output);
            fila(
                "gate",
                EstadoCheck::Pending,
                format!(
                    "gate timed out on a clean tree of {corto}; log: {}",
                    log.display()
                ),
                arreglo,
                "agent",
            )
        }
        Ok(ran) if ran.run.code != 0 => {
            let log = log_de_probar(gestion, &tip, &ran.run.output);
            fila(
                "gate",
                EstadoCheck::Pending,
                format!(
                    "gate is red on a clean tree of {corto} (exit {}); log: {}",
                    ran.run.code,
                    log.display()
                ),
                arreglo,
                "agent",
            )
        }
        Ok(_) => fila_ready(
            "gate",
            format!(
                "gate `{}` passed on a clean tree of {corto}",
                fases.join(", ")
            ),
        ),
    }
}

/// Default wait for the plugin-wake notice probe: with a harness that
/// wakes through its own plugin no `aviso.despertado` is ever recorded
/// here, so the probe waits (briefly) for the message to be seen.
/// `AGENT_RELAY_PROBAR_AVISO_ESPERA_S` overrides it (tests pin it).
const PROBAR_AVISO_ESPERA_S: f64 = 30.0;

/// The notice-probe wait in force ([`segundos_probe`] over
/// `AGENT_RELAY_PROBAR_AVISO_ESPERA_S`, default [`PROBAR_AVISO_ESPERA_S`]).
fn espera_aviso_visto(sistema: &impl Entorno) -> std::time::Duration {
    std::time::Duration::from_secs_f64(segundos_probe(
        sistema,
        "AGENT_RELAY_PROBAR_AVISO_ESPERA_S",
        PROBAR_AVISO_ESPERA_S,
    ))
}

/// Polls message `id` of `buzon` for its `aviso.visto` fact until `tope`
/// runs out; `Some(actor)` when the addressee's session saw it.
fn esperar_aviso_visto(
    inbox: &Path,
    buzon: &str,
    id: &str,
    tope: std::time::Duration,
) -> Option<String> {
    let inicio = std::time::Instant::now();
    loop {
        let visto = relay_log::conectar(&relay_log::ruta_db(inbox))
            .ok()
            .and_then(|base| relay_log::aviso::hechos(&base, buzon, id).ok())
            .and_then(|hechos| {
                hechos
                    .into_iter()
                    .find(|h| h.tipo == relay_log::aviso::TIPO_VISTO)
                    .map(|h| h.actor)
            });
        if visto.is_some() {
            return visto;
        }
        let resto = tope.checked_sub(inicio.elapsed())?;
        std::thread::sleep(resto.min(std::time::Duration::from_millis(200)));
    }
}

/// Notice probe: the pause and the wake lock are checked before
/// anything is written, then one test message to the PO mailbox
/// through the normal mailbox writer and the normal wake (`relay
/// despertar`, in-process so `--json` stays clean). Ready only when
/// the wake recorded its delivery to the PO session
/// (`aviso.despertado` in `eventos.db`); the
/// message asks for no reply and carries no `[encargo]`, so it leaves
/// no obligation open. When the wake answers that the session wakes
/// through its own plugin's hook (no `aviso.despertado` is recorded for
/// those), the probe instead waits briefly for the `aviso.visto` fact
/// of that same message.
fn probar_aviso(proyecto: &Path, gestion: &Path, sistema: &impl Entorno) -> FilaCheck {
    let inbox = gestion.join("inbox");
    let buzon = relay_config::po_de_en(proyecto);
    let arreglo = format!(
        "open the PO session in the project and register it (`relay registrar --rol po`), \
         then re-run `relay setup {} --probar`",
        relay_core::citar(&proyecto.display().to_string())
    );
    let cuando = crate::salida::ahora_sello();
    let evento = format!(
        "setup-probar-{}-{}",
        relay_core::entorno::epoch_now() as u64,
        std::process::id()
    );
    // `[técnica]` is the label the mailbox writer accepts that wakes
    // without asking for work: no `[encargo]`, so no obligation opens.
    let texto = "[técnica] Setup probe: this test message only checks that notices reach \
                 your session. No reply is needed.";
    // Pause and lock first: a probe turned away here must leave the
    // mailbox exactly as it found it, not one more undelivered test
    // message per failed attempt.
    if super::despertar::pausa_niega(&inbox, gestion, &buzon) {
        return fila(
            "notice",
            EstadoCheck::Pending,
            format!("the PO mailbox `{buzon}` is paused (.pausa), so no test message was written"),
            arreglo,
            "human",
        );
    }
    let Some(_candado) = super::despertar::en_curso(&inbox, &buzon) else {
        return fila(
            "notice",
            EstadoCheck::Pending,
            format!(
                "another wake is already in course for `{buzon}`, so no test message was written"
            ),
            arreglo,
            "human",
        );
    };
    let envio = match relay_notify::mailbox::Mailbox::new(&inbox, &buzon).and_then(|b| {
        b.send(&relay_notify::mailbox::SendRequest {
            sender: "setup",
            text: texto,
            when: &cuando,
            ticket: "",
            event: Some(&evento),
        })
    }) {
        Ok(envio) => envio,
        Err(e) => {
            return fila(
                "notice",
                EstadoCheck::Pending,
                format!("could not write the test message to the PO mailbox `{buzon}`: {e}"),
                arreglo,
                "human",
            );
        }
    };
    let linea = super::despertar::despertar(&inbox, &buzon);
    let entregada = relay_log::conectar(&relay_log::ruta_db(&inbox))
        .ok()
        .and_then(|base| relay_log::aviso::hechos(&base, &buzon, &envio.id).ok())
        .and_then(|hechos| {
            hechos
                .into_iter()
                .find(|h| h.tipo == super::despertar::TIPO_DESPERTADO)
                .map(|h| h.actor)
        });
    match entregada {
        Some(actor) => fila_ready(
            "notice",
            format!(
                "test message {} delivered to the PO session ({actor})",
                envio.id
            ),
        ),
        None => {
            // Woken by its own plugin: the normal wake recorded nothing,
            // so ready means the session saw the message (`aviso.visto`)
            // within the wait. No harness is named here: the wake's own
            // answer is the only signal.
            if linea.contains("despierta por el hook de su harness") {
                let espera = espera_aviso_visto(sistema);
                let arreglo_plugin = format!(
                    "make sure the PO session is open, its plugin installed and no turn \
                     is in course, then re-run `relay setup {} --probar`",
                    relay_core::citar(&proyecto.display().to_string())
                );
                return match esperar_aviso_visto(&inbox, &buzon, &envio.id, espera) {
                    Some(actor) => fila_ready(
                        "notice",
                        format!("test message {} seen by the PO session ({actor})", envio.id),
                    ),
                    None => fila(
                        "notice",
                        EstadoCheck::Pending,
                        format!(
                            "test message {} was not seen by the PO session within {}s: {linea}",
                            envio.id,
                            espera.as_secs_f64()
                        ),
                        arreglo_plugin,
                        "human",
                    ),
                };
            }
            // A busy PO session is not a registration problem: the fix
            // names the wait instead of the registrar command.
            let arreglo = if linea.starts_with("busy:") {
                format!(
                    "wait for the current PO turn to finish, then re-run \
                     `relay setup {} --probar`",
                    relay_core::citar(&proyecto.display().to_string())
                )
            } else {
                arreglo
            };
            fila(
                "notice",
                EstadoCheck::Pending,
                format!(
                    "test message {} was not delivered to the PO session: {linea}",
                    envio.id
                ),
                arreglo,
                "human",
            )
        }
    }
}

/// `relay setup --probar`: the `--check` list first — any pending row
/// stops here, no probe spends time or tokens — then, in order, the
/// model, gate and notice probes, each in the `--check` row format.
/// Optional by construction: neither plain `setup` nor `--check`
/// reaches this code.
fn ejecutar_probar(
    opciones: &Opciones,
    proyecto: &Path,
    sistema: &impl Entorno,
    soportados: &[relay_engine_base::firmante::Adapter],
    requisitos: &LecturaRequisitos,
) -> i32 {
    let mut filas = filas_de_check(opciones, proyecto, sistema, soportados, requisitos);
    if primer_pendiente(&filas).is_some() {
        return imprimir_filas(opciones, proyecto, &filas, "relay setup --probar");
    }
    eprintln!(
        "relay setup --probar: this probe consumes tokens (one minimal call to the declared \
         dev model) and compilation time (the project gate on a clean tree)"
    );
    let existente = leer_existente(proyecto).unwrap_or_default();
    let fila_modelo = match existente.harness_dev.as_deref() {
        Some(harness) => probar_modelo(proyecto, sistema, harness, existente.modelo_dev.as_deref()),
        None => fila(
            "model",
            EstadoCheck::Pending,
            "no dev harness declared in .agent-relay/proyecto.toml ([roles.dev] harness)"
                .to_string(),
            "declare the dev harness in .agent-relay/proyecto.toml, then re-run \
             `relay setup --probar`"
                .to_string(),
            "agent",
        ),
    };
    filas.push(fila_modelo);
    match resolver_gestion(proyecto, sistema, opciones.gestion.as_deref(), &existente) {
        Ok((gestion, _)) => {
            filas.push(probar_gate(
                proyecto,
                &gestion,
                &existente,
                relay_gate::tree::Disco::Maquina,
            ));
            filas.push(probar_aviso(proyecto, &gestion, sistema));
        }
        Err(e) => {
            let arreglo = format!(
                "fix the `gestion` declaration in .agent-relay/proyecto.toml ({e}), \
                 then re-run `relay setup {} --probar`",
                relay_core::citar(&proyecto.display().to_string())
            );
            filas.push(fila(
                "gate",
                EstadoCheck::Pending,
                format!("cannot resolve the management root: {e}"),
                arreglo.clone(),
                "agent",
            ));
            filas.push(fila(
                "notice",
                EstadoCheck::Pending,
                format!("cannot resolve the management root: {e}"),
                arreglo,
                "agent",
            ));
        }
    }
    imprimir_filas(opciones, proyecto, &filas, "relay setup --probar")
}

// --demo: the example ticket that goes all the way to its PR link.

/// The demo ticket and its epic: the same example the Quick start used
/// to build by hand, so the guided run creates exactly what it describes.
const DEMO_TICKET: &str = "EXAMPLE-1";
const DEMO_EPIC: &str = "epic-ejemplo";
const DEMO_TITULO: &str = "create hello.txt with a single hello line";

/// How long `--demo` follows its order before giving up naming the last
/// state: a dev run plus its gate can take a while, but never forever.
/// `AGENT_RELAY_DEMO_TIMEOUT_S` overrides it (doubles in tests pin it).
const DEMO_LIMITE_S: f64 = 1800.0;
/// Pause between two readings of the demo order's advance
/// (`AGENT_RELAY_DEMO_ESPERA_S` overrides it, as the probes do).
const DEMO_ESPERA_S: f64 = 2.0;

/// One reading of the demo order's advance: its state, why it stopped
/// (when it did), and its PR when one is registered.
#[derive(Debug, Clone)]
struct AvanceDemo {
    estado: String,
    motivo: Option<String>,
    pr: Option<u64>,
    pr_url: Option<String>,
}

/// The demo run's final answer: the order followed and its last reading.
struct ResultadoDemo {
    pedido: Option<String>,
    avance: AvanceDemo,
}

/// A reading that already failed before any order existed.
fn avance_error(motivo: String) -> AvanceDemo {
    AvanceDemo {
        estado: "error".to_string(),
        motivo: Some(motivo),
        pr: None,
        pr_url: None,
    }
}

/// The stopping motive of a reading: the recorded one (a return's cause
/// or the receipt's `motivo`/`causa`/`cause`, else the `error` a blocked
/// order carries), else the state that stopped it.
fn motivo_demo(avance: &AvanceDemo) -> String {
    avance.motivo.clone().unwrap_or_else(|| {
        format!(
            "demo ticket {DEMO_TICKET} stopped in state {} with no recorded motive",
            avance.estado
        )
    })
}

/// Renders the demo result: text lines naming the outcome, or the
/// machine form (`--json`: final state, motive when it failed, PR link).
/// Exit 0 only with a PR registered.
fn resultado_demo(opciones: &Opciones, resultado: &ResultadoDemo) -> i32 {
    let avance = &resultado.avance;
    let ok = avance.pr.is_some();
    if opciones.json {
        println!(
            "{}",
            serde_json::json!({
                "ticket": DEMO_TICKET,
                "pedido": resultado.pedido,
                "estado": avance.estado,
                "motivo": if ok { None } else { Some(motivo_demo(avance)) },
                "pr": avance.pr,
                "pr_url": avance.pr_url,
            })
        );
    } else if ok {
        match &avance.pr_url {
            Some(url) => println!("relay setup --demo: {DEMO_TICKET} pull request: {url}"),
            None => println!(
                "relay setup --demo: {DEMO_TICKET} pull request #{} registered",
                avance.pr.unwrap_or_default()
            ),
        }
    } else {
        eprintln!("relay setup --demo: failed: {}", motivo_demo(avance));
    }
    if ok {
        0
    } else {
        1
    }
}

/// The demo's cost warning plus its «sí»: only a typed «sí» in an
/// interactive terminal (or `--yes`) starts it. Without a terminal and
/// without `--yes` nothing is asked and nothing starts.
fn confirmar_demo(opciones: &Opciones) -> Result<(), String> {
    if opciones.yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err(
            "demo no lanzada: abrirá una PR real y gasta cupo del modelo; pide el «sí» \
             a la persona en una terminal interactiva (`relay setup --demo`), o reejecuta \
             con `relay setup --demo --yes` solo tras ese sí"
                .to_string(),
        );
    }
    eprintln!(
        "relay setup --demo: esto abrirá una PR real y gasta cupo del modelo \
         (el dev de la demostración corre con el modelo declarado)."
    );
    if opciones.json {
        eprint!("relay setup --demo: ¿seguimos? (escribe «sí» para confirmar) ");
    } else {
        print!("relay setup --demo: ¿seguimos? (escribe «sí» para confirmar) ");
    }
    let _ = std::io::stdout().flush();
    let mut linea = String::new();
    let _ = std::io::stdin().read_line(&mut linea);
    if es_si(&linea) {
        Ok(())
    } else {
        Err("demo cancelada: solo un «sí» escrito (o `--yes --demo`) la inicia".to_string())
    }
}

/// The `owner/repo` slug of a GitHub remote URL (ssh or https spelling).
fn slug_de_url(url: &str) -> Option<String> {
    let limpio = url.trim();
    let limpio = limpio.strip_suffix(".git").unwrap_or(limpio);
    let resto = limpio
        .strip_prefix("git@github.com:")
        .or_else(|| limpio.strip_prefix("https://github.com/"))
        .or_else(|| limpio.strip_prefix("ssh://git@github.com/"))?;
    let resto = resto.trim_matches('/');
    (resto.contains('/') && !resto.chars().any(char::is_whitespace)).then(|| resto.to_string())
}

/// The slug of the project's `origin`, read with the git already used here.
fn slug_remoto(proyecto: &Path) -> Option<String> {
    let salida = correr_git(proyecto, &["remote", "get-url", "origin"]).ok()?;
    if !salida.status.success() {
        return None;
    }
    slug_de_url(&String::from_utf8_lossy(&salida.stdout))
}

/// One reading of the demo order: the projected state (the event store's
/// reader), the return motive when one was recorded, and the registered
/// PR with its link. No second reader: the projection, the receipt
/// (`receipt_base::show`), `ultimo_retorno` and `registered_pr_at` are
/// the owners' own readings.
fn avance_demo(inbox: &Path, pedido: &str, proyecto: &Path) -> AvanceDemo {
    // PR before the receipt: `PrAbierta` and the receipt commit in one
    // transaction, so a receipt read after seeing the PR already carries
    // `pr_repo`; the reverse order could pair the new PR number with the
    // old receipt and lose the link.
    let pr = relay_log::consultas::registered_pr_at(inbox, pedido)
        .ok()
        .and_then(|r| r.pr.map(|n| n.get()));
    let mut estado: Option<String> = None;
    let mut motivo: Option<String> = None;
    if let Some(base) = relay_engine_base::receipt_base::base(inbox) {
        if let Ok(pid) = relay_core::ids::PedidoId::nuevo(pedido) {
            if let Ok(Some(p)) = relay_log::proyeccion::leer(&base, &pid) {
                estado = Some(p.estado().nombre().to_string());
            }
        }
        if let Ok(Some((tipo, datos))) = relay_log::consultas::ultimo_retorno(&base, pedido) {
            if tipo == "Devuelto" {
                motivo = datos
                    .get("Devuelto")
                    .and_then(|d| d.get("motivo"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string);
            }
        }
    }
    // The receipt is read only after the projection and the return: the
    // terminal state, its event and the receipt row commit in one
    // transaction, so a projection already reading `Caido`/`Devuelto`
    // guarantees the receipt read below carries the motive that stopped
    // the order. Reading the receipt first could pair the new terminal
    // state with the previous row (no motive recorded yet) and stop the
    // demo motive-less.
    let recibo = relay_engine_base::receipt_base::show(inbox, pedido);
    let texto = |clave: &str| {
        recibo
            .as_ref()
            .and_then(|d| d.get(clave))
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
    };
    if estado.is_none() {
        estado = texto("status");
    }
    if motivo.is_none() {
        motivo = texto("motivo")
            .or_else(|| texto("causa"))
            .or_else(|| texto("cause"))
            .or_else(|| texto("error"));
    }
    let pr_url = pr.and_then(|n| {
        let slug = texto("pr_repo").or_else(|| slug_remoto(proyecto));
        slug.map(|s| format!("https://github.com/{s}/pull/{n}"))
    });
    AvanceDemo {
        estado: estado.unwrap_or_else(|| "encolado".to_string()),
        motivo,
        pr,
        pr_url,
    }
}

/// Whether a reading without a PR is one that stopped the demo: a
/// returned, fallen, discarded, parked or closed order (projected names
/// and their legacy receipt spellings), never a live advance.
fn demo_detiene(avance: &AvanceDemo) -> bool {
    avance.pr.is_none()
        && matches!(
            avance.estado.as_str(),
            "Devuelto"
                | "Caido"
                | "Descartado"
                | "Escalated"
                | "Detenido"
                | "Cerrado"
                | "superseded"
                | "sin_entrega"
                | "descartado"
                | "discarded"
                | "dropped"
                | "bloqueado"
                | "blocked"
                | "closed"
                | "cerrado"
                | "excepcion"
        )
}

/// Writes `contenido` at `ruta` only when it does not exist yet: a demo
/// file the user already edited is theirs, never overwritten.
fn asegurar_archivo_demo(ruta: &Path, contenido: &str) -> Result<(), String> {
    if ruta.is_file() {
        return Ok(());
    }
    if let Some(padre) = ruta.parent() {
        std::fs::create_dir_all(padre)
            .map_err(|e| format!("cannot create {}: {e}", padre.display()))?;
    }
    std::fs::write(ruta, contenido).map_err(|e| format!("cannot write {}: {e}", ruta.display()))
}

/// Creates the demo ticket, its prompt and its board row when absent —
/// each through its owner: the ticket and prompt files here, the row
/// with the board's own alta primitives. Returns the prompt path.
fn asegurar_demo(gestion: &Path, proyecto: &Path) -> Result<PathBuf, String> {
    let ticket_ruta = gestion
        .join(DEMO_EPIC)
        .join("tickets")
        .join(format!("{DEMO_TICKET}.md"));
    asegurar_archivo_demo(
        &ticket_ruta,
        &format!(
            "# {DEMO_TICKET} · {DEMO_TITULO}\n\n\
             Epic {DEMO_EPIC} · Lane **DEMO**\n\n\
             ## Why\n\n\
             The guided demonstration of `relay setup --demo`: one small ticket \
             that goes from the board to a pull request link.\n\n\
             ## Tasks\n\n\
             - Create `hello.txt` containing the single line `hello`.\n\
             - Stop there: do not sign or merge anything.\n\n\
             ## Report\n\n\
             Deliver with `relay dev_worktree entregar` as the launcher instructs.\n"
        ),
    )?;
    let prompt_ruta = gestion.join("prompts").join(format!("{DEMO_TICKET}.md"));
    asegurar_archivo_demo(
        &prompt_ruta,
        &format!(
            "TO: dev {DEMO_TICKET}\n\n\
             Implement the demo ticket at {}: create `hello.txt` containing \
             the single line `hello` and stop. Deliver it with \
             `relay dev_worktree entregar` as the launcher instructs; do not \
             open a PR, sign or merge by hand — the motor does that.\n",
            ticket_ruta.display()
        ),
    )?;
    if relay_board::filas::filas(gestion, Some(DEMO_TICKET), "STATUS.md").is_empty() {
        // The row through the board owner's own primitives (the same
        // `texto_fila_alta` + atomic write `status alta` composes),
        // never through the alta command itself: its stdout line would
        // corrupt this run's `--json` form.
        let pm = relay_config::po_de_en(proyecto);
        let pm = if pm.trim().is_empty() {
            "PO".to_string()
        } else {
            pm
        };
        relay_board::mando::validar_alta(DEMO_TICKET, DEMO_TITULO, &pm)
            .map_err(|e| format!("cannot create the {DEMO_TICKET} board row: {e}"))?;
        let ruta_status = gestion.join(DEMO_EPIC).join("STATUS.md");
        if !ruta_status.is_file() {
            let cabecera = format!(
                "# STATUS · {DEMO_EPIC}\n{}\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n",
                relay_board::escribir::GENERATED_HEADER
            );
            if let Some(padre) = ruta_status.parent() {
                std::fs::create_dir_all(padre)
                    .map_err(|e| format!("cannot create {}: {e}", padre.display()))?;
            }
            std::fs::write(&ruta_status, cabecera)
                .map_err(|e| format!("cannot write {}: {e}", ruta_status.display()))?;
        }
        let (actualizado, hoy) = crate::status::sellos();
        let rel = format!("{DEMO_EPIC}/tickets/{DEMO_TICKET}.md");
        let fila = relay_board::mando::texto_fila_alta(
            DEMO_TICKET,
            DEMO_TITULO,
            &pm,
            "—",
            &hoy,
            &actualizado,
            &rel,
        );
        let antes = std::fs::read_to_string(&ruta_status)
            .map_err(|e| format!("cannot read {}: {e}", ruta_status.display()))?;
        let mut lineas: Vec<String> = antes.split('\n').map(str::to_string).collect();
        if lineas.last().is_some_and(|l| l.is_empty()) {
            lineas.insert(lineas.len() - 1, fila);
        } else {
            lineas.push(fila);
        }
        let lineas = relay_board::escribir::with_generated_header(&lineas);
        relay_board::escribir::escribir_atomico(&ruta_status, &antes, &lineas)
            .map_err(|e| format!("cannot write the {DEMO_TICKET} board row: {e}"))?;
    }
    Ok(prompt_ruta)
}

/// `relay setup --demo`: confirm the real PR and the model spend, create
/// the example ticket with its row, enqueue it with the very function of
/// `relay inbox lanzar`, and show its advance until the PR link — or its
/// stopping motive. An already open demo is followed, never duplicated.
fn ejecutar_demo(opciones: &Opciones, proyecto: &Path, sistema: &impl Entorno) -> i32 {
    let error = |motivo: String| {
        resultado_demo(
            opciones,
            &ResultadoDemo {
                pedido: None,
                avance: avance_error(motivo),
            },
        )
    };
    if let Err(motivo) = confirmar_demo(opciones) {
        return error(motivo);
    }
    if opciones.yes {
        eprintln!(
            "relay setup --demo: esto abrirá una PR real y gasta cupo del modelo \
             (confirmado con --yes)."
        );
    }
    let existente = match leer_existente(proyecto) {
        Ok(e) => e,
        Err(motivo) => {
            return error(format!(
                "fix .agent-relay/proyecto.toml ({motivo}), then re-run `relay setup --demo`"
            ));
        }
    };
    let (gestion, _) =
        match resolver_gestion(proyecto, sistema, opciones.gestion.as_deref(), &existente) {
            Ok(par) => par,
            Err(motivo) => return error(motivo),
        };
    let inbox = gestion.join("inbox");
    if !inbox.is_dir() {
        return error(format!(
            "no inbox at {}; run `relay setup` first, then `relay setup --demo`",
            inbox.display()
        ));
    }
    let prompt_ruta = match asegurar_demo(&gestion, proyecto) {
        Ok(ruta) => ruta,
        Err(motivo) => return error(motivo),
    };
    // Enqueue with the function of `relay inbox lanzar` itself (the same
    // `Pedido`, `comprobar_previo`, `encolar` and launch event its `run`
    // composes), or follow the demo order already open.
    let puerto = relay_engine::lanzador::encolar::PuertoHarness::new(
        &inbox,
        relay_harness::sesion::Opencode::del_entorno(&Sistema),
    );
    let pedido = match relay_engine::lanzador::encolar::abierto_sin(
        &inbox,
        DEMO_TICKET,
        false,
        &puerto,
        None,
    ) {
        Some(id) => {
            eprintln!(
                "relay setup --demo: {DEMO_TICKET} ya está abierto en {id}; se sigue ese pedido"
            );
            id
        }
        None => {
            let prompt = prompt_ruta.to_string_lossy().into_owned();
            let proyecto_txt = proyecto.to_string_lossy().into_owned();
            let q = relay_engine::lanzador::encolar::Pedido {
                root: &inbox,
                ticket: DEMO_TICKET,
                prompt: &prompt,
                sender: None,
                retry: false,
                cause: None,
                retry_sha: None,
                project: Some(&proyecto_txt),
                harness: None,
                modelo: None,
                rework: None,
            };
            if let Err(e) = relay_engine::lanzador::encolar::comprobar_previo(&q) {
                return error(e);
            }
            match relay_engine::lanzador::encolar::encolar(&q, &puerto) {
                Ok(id) => {
                    let _ = crate::inbox_lanzar::evento_lanzar(&inbox, Some(&id));
                    id
                }
                Err(e) => return error(e),
            }
        }
    };
    if !opciones.json {
        println!("relay setup --demo: {pedido} encolado; sigo su avance hasta la PR");
    } else {
        eprintln!("relay setup --demo: {pedido} encolado; sigo su avance hasta la PR");
    }
    let limite = std::time::Duration::from_secs_f64(segundos_probe(
        sistema,
        "AGENT_RELAY_DEMO_TIMEOUT_S",
        DEMO_LIMITE_S,
    ));
    let espera = std::time::Duration::from_secs_f64(segundos_probe(
        sistema,
        "AGENT_RELAY_DEMO_ESPERA_S",
        DEMO_ESPERA_S,
    ));
    let inicio = std::time::Instant::now();
    let mut ultimo = String::new();
    loop {
        let avance = avance_demo(&inbox, &pedido, proyecto);
        if avance.estado != ultimo {
            let linea = match &avance.pr_url {
                Some(url) => format!(
                    "relay setup --demo: {} {} — PR: {}",
                    pedido, avance.estado, url
                ),
                None => format!("relay setup --demo: {} {}", pedido, avance.estado),
            };
            if opciones.json {
                eprintln!("{linea}");
            } else {
                println!("{linea}");
            }
            ultimo = avance.estado.clone();
        }
        if avance.pr.is_some() {
            return resultado_demo(
                opciones,
                &ResultadoDemo {
                    pedido: Some(pedido),
                    avance,
                },
            );
        }
        if demo_detiene(&avance) {
            return resultado_demo(
                opciones,
                &ResultadoDemo {
                    pedido: Some(pedido),
                    avance,
                },
            );
        }
        let resto = match limite.checked_sub(inicio.elapsed()) {
            Some(resto) if !resto.is_zero() => resto,
            _ => {
                let mut avance = avance;
                avance.motivo = Some(format!(
                    "timed out after {}s waiting for {DEMO_TICKET} (last state {})",
                    limite.as_secs(),
                    avance.estado
                ));
                return resultado_demo(
                    opciones,
                    &ResultadoDemo {
                        pedido: Some(pedido),
                        avance,
                    },
                );
            }
        };
        std::thread::sleep(espera.min(resto));
    }
}

/// Values an existing config already answers for, so setup neither asks
/// again nor overwrites them.
#[derive(Debug, Default)]
struct Existente {
    gate: Option<String>,
    /// The declared gate as a command list, for the `--check` row.
    gate_comandos: Vec<String>,
    harness_dev: Option<String>,
    modelo_dev: Option<String>,
    gestion: Option<String>,
    /// The declared motor switch, when the config declares one: a
    /// written `motor = false` is the user's choice and completion
    /// never touches it (setup only adds the key when absent).
    motor: Option<bool>,
}

/// Reads the project's config once; `Err` names a config that exists
/// but does not parse, which stops setup before anything is touched.
fn leer_existente(proyecto: &Path) -> Result<Existente, String> {
    let ruta = proyecto.join(".agent-relay/proyecto.toml");
    if !ruta.is_file() {
        return Ok(Existente::default());
    }
    let cfg = relay_config::proyecto::leer(proyecto)
        .map_err(|e| format!("cannot read {} ({e})", ruta.display()))?;
    let gate = cfg.gate.as_ref().and_then(|g| match g {
        relay_config::StrOLista::Texto(t) if !t.trim().is_empty() => Some(t.clone()),
        relay_config::StrOLista::Lista(l) if !l.is_empty() => {
            Some(serde_json::to_string(l).unwrap_or_default())
        }
        _ => None,
    });
    let gate_comandos = match &cfg.gate {
        Some(relay_config::StrOLista::Texto(t)) if !t.trim().is_empty() => vec![t.clone()],
        Some(relay_config::StrOLista::Lista(l)) => l.clone(),
        _ => Vec::new(),
    };
    let roles = cfg.roles_vigentes();
    Ok(Existente {
        gate,
        gate_comandos,
        harness_dev: roles
            .get("dev")
            .and_then(|r| r.harness.clone())
            .filter(|h| !h.trim().is_empty()),
        modelo_dev: roles
            .get("dev")
            .and_then(|r| r.modelo.clone())
            .filter(|m| !m.trim().is_empty()),
        gestion: cfg.gestion,
        motor: cfg.motor,
    })
}

/// Already-known answers (flag or existing config), before deduction,
/// `--yes` defaults or prompting decide the rest.
struct BaseRespuestas {
    gate: Option<String>,
    harness: Option<String>,
    /// A harness from a flag must name a supported adapter; one the
    /// config already declares is preserved as written.
    harness_a_validar: bool,
    modelo: Option<String>,
    modelo_declarado: bool,
}

/// The three answers setup needs: gate command, dev harness, dev model.
#[derive(Debug, PartialEq, Eq)]
struct Respuestas {
    gate: String,
    harness: String,
    modelo: Option<String>,
}

/// Asks only what cannot be deduced, with a default for each question.
/// `--yes` takes every default; a non-interactive run without `--yes`
/// fails naming what is missing instead of guessing silently. A single
/// installed harness is deduced, never asked.
#[allow(clippy::too_many_arguments)]
fn resolver_respuestas(
    base: &BaseRespuestas,
    defecto_gate: &str,
    instalados: &[String],
    preferido: Option<&str>,
    soportados: &[String],
    yes: bool,
    interactivo: bool,
    pedir: &mut dyn FnMut(&str) -> String,
) -> Result<Respuestas, Vec<String>> {
    let mut faltan: Vec<String> = Vec::new();

    let gate = match (&base.gate, yes, interactivo) {
        (Some(g), _, _) => g.clone(),
        (None, true, _) => defecto_gate.to_string(),
        (None, false, true) => {
            let respuesta = pedir(&format!("Gate command [{defecto_gate}]: "));
            let respuesta = respuesta.trim();
            if respuesta.is_empty() {
                defecto_gate.to_string()
            } else {
                respuesta.to_string()
            }
        }
        (None, false, false) => {
            faltan.push(format!(
                "the gate command (default: {defecto_gate}; pass --gate or re-run with --yes)"
            ));
            defecto_gate.to_string()
        }
    };

    let mut harness_preguntado = false;
    let harness = match (&base.harness, instalados, yes, interactivo) {
        (Some(h), _, _, _) => h.clone(),
        (None, [unico], _, _) => unico.clone(),
        (None, _, true, _) => preferido.unwrap_or_default().to_string(),
        (None, _, false, true) => {
            let defecto = preferido.unwrap_or_default();
            let opciones = if instalados.is_empty() {
                String::new()
            } else {
                format!(" ({})", instalados.join(", "))
            };
            harness_preguntado = true;
            let respuesta = pedir(&format!("Dev harness{opciones} [{defecto}]: "));
            let respuesta = respuesta.trim();
            if respuesta.is_empty() {
                defecto.to_string()
            } else {
                respuesta.to_string()
            }
        }
        (None, _, false, false) => {
            faltan.push(format!(
                "the dev harness (installed: {}; pass --harness or re-run with --yes)",
                if instalados.is_empty() {
                    "none".to_string()
                } else {
                    instalados.join(", ")
                }
            ));
            preferido.unwrap_or_default().to_string()
        }
    };
    if (base.harness_a_validar || harness_preguntado) && !soportados.iter().any(|s| s == &harness) {
        return Err(vec![format!(
            "unknown dev harness `{harness}`: supported harnesses are {}",
            soportados.join(", ")
        )]);
    }

    let modelo = match (&base.modelo, base.modelo_declarado, yes, interactivo) {
        (Some(m), _, _, _) => Some(m.clone()),
        (None, true, _, _) => None,
        (None, false, true, _) => None,
        (None, false, false, true) => {
            let respuesta = pedir("Dev model [none]: ");
            let respuesta = respuesta.trim();
            if respuesta.is_empty() {
                None
            } else {
                Some(respuesta.to_string())
            }
        }
        (None, false, false, false) => {
            faltan.push("the dev model (pass --modelo or re-run with --yes)".to_string());
            None
        }
    };

    if faltan.is_empty() {
        Ok(Respuestas {
            gate,
            harness,
            modelo,
        })
    } else {
        Err(faltan)
    }
}

/// The harness a prompt or `--yes` proposes: the running session's when
/// installed, else the first installed one.
fn preferido(
    sistema: &impl Entorno,
    instalados: &[String],
    soportados: &[relay_engine_base::firmante::Adapter],
) -> Option<String> {
    if let Some(h) = sistema
        .var("AGENT_RELAY_HARNESS")
        .filter(|h| instalados.iter().any(|i| i == h))
    {
        return Some(h);
    }
    for adapter in soportados {
        if instalados.contains(&adapter.nombre)
            && adapter
                .variables_sesion
                .iter()
                .any(|v| sistema.var(v).is_some_and(|x| !x.trim().is_empty()))
        {
            return Some(adapter.nombre.clone());
        }
    }
    instalados.first().cloned()
}

/// Lexically normalizes an absolute path (`.`/`..` resolved without
/// touching the disk), so two spellings of one folder compare equal.
fn normalizar_absoluta(ruta: &Path) -> PathBuf {
    use std::path::Component;
    let mut salida = PathBuf::new();
    for comp in ruta.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                salida.pop();
            }
            otro => salida.push(otro.as_os_str()),
        }
    }
    salida
}

/// The `gestion` value to declare for `destino`: relative to `proyecto`
/// when both share a root (the portable spelling), else absolute.
fn clave_relativa(proyecto: &Path, destino: &Path) -> String {
    let partes = |ruta: &Path| -> Vec<String> {
        normalizar_absoluta(ruta)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect()
    };
    let desde = partes(proyecto);
    let hasta = partes(destino);
    let comun = desde.iter().zip(&hasta).take_while(|(a, b)| a == b).count();
    let mut clave = String::new();
    for _ in comun..desde.len() {
        clave.push_str("../");
    }
    clave.push_str(&hasta[comun..].join("/"));
    if clave.is_empty() {
        ".".to_string()
    } else if let Some(sin_barra) = clave.strip_suffix('/') {
        sin_barra.to_string()
    } else {
        clave
    }
}

/// Flags whose value contradicts a key already declared in
/// `proyecto.toml`: setup never rewrites a declared line, so a
/// differing `--gate`/`--harness`/`--modelo` would otherwise be
/// silently dropped and the run would finish with a config the
/// caller did not ask for. One message per conflict, naming the
/// flag, both values, the file and the key to edit; an equal
/// value, or a key the config does not declare, is no conflict
/// (the flag then fills the missing key as today). `--modelo ""`
/// declares "no model" and contradicts a declared modelo the
/// same way.
fn opciones_en_conflicto(
    opciones: &Opciones,
    existente: &Existente,
    proyecto: &Path,
) -> Vec<String> {
    let ruta = proyecto.join(".agent-relay/proyecto.toml");
    let ruta = ruta.display();
    let mut conflictos = Vec::new();
    if let (Some(flag), Some(declarado)) = (&opciones.gate, &existente.gate) {
        let unico = existente.gate_comandos.len() == 1 && existente.gate_comandos[0] == *flag;
        if flag != declarado && !unico {
            conflictos.push(format!(
                "`--gate {flag}` conflicts with the gate already declared in {ruta} \
                 (`gate = \"{declarado}\"`): edit `gate` in {ruta} or drop `--gate`, \
                 then re-run `relay setup`"
            ));
        }
    }
    if let (Some(flag), Some(declarado)) = (&opciones.harness, &existente.harness_dev) {
        if flag != declarado {
            conflictos.push(format!(
                "`--harness {flag}` conflicts with the harness already declared in {ruta} \
                 (`[roles.dev] harness = \"{declarado}\"`): edit `harness` under \
                 `[roles.dev]` in {ruta} or drop `--harness`, then re-run `relay setup`"
            ));
        }
    }
    if opciones.modelo_declarado {
        if let Some(declarado) = &existente.modelo_dev {
            let flag = opciones.modelo.as_deref().unwrap_or("");
            if flag != declarado {
                conflictos.push(format!(
                    "`--modelo \"{flag}\"` conflicts with the model already declared in {ruta} \
                     (`[roles.dev] modelo = \"{declarado}\"`): edit `modelo` under \
                     `[roles.dev]` in {ruta} or drop `--modelo`, then re-run `relay setup`"
                ));
            }
        }
    }
    conflictos
}

/// Management root and the `gestion` config value to write for it, when
/// it still has to be declared: `--gestion`, the declared one (env or
/// config), else the `<project>-gestion` sibling by default. An explicit
/// `--gestion` the config does not declare yet is returned for writing,
/// so a later run without the flag resolves the same folder; one that
/// contradicts the declared gestion is rejected naming both, before
/// anything is touched.
fn resolver_gestion(
    proyecto: &Path,
    sistema: &impl Entorno,
    flag: Option<&str>,
    existente: &Existente,
) -> Result<(PathBuf, Option<String>), String> {
    let absoluta = |ruta: &Path| -> PathBuf {
        if ruta.is_absolute() {
            ruta.to_path_buf()
        } else {
            proyecto.join(ruta)
        }
    };
    if let Some(flag) = flag.filter(|f| !f.trim().is_empty()) {
        let destino = absoluta(Path::new(flag));
        if let Some(declarada) = existente.gestion.as_deref() {
            let recortada = declarada.trim();
            let declarada_ruta = if recortada.is_empty() || recortada == "." || recortada == "./" {
                proyecto.to_path_buf()
            } else {
                absoluta(Path::new(recortada))
            };
            if normalizar_absoluta(&declarada_ruta) != normalizar_absoluta(&destino) {
                return Err(format!(
                    "`--gestion {flag}` ({}) conflicts with the gestion already declared in \
                     .agent-relay/proyecto.toml (`gestion = \"{declarada}\"`, {}): remove one \
                     of the two declarations, then re-run `relay setup`",
                    destino.display(),
                    declarada_ruta.display()
                ));
            }
            return Ok((destino, None));
        }
        let clave = clave_relativa(proyecto, &destino);
        return Ok((destino, Some(clave)));
    }
    if let Some(env) = relay_config::gestion_de_entorno(sistema) {
        return Ok((absoluta(Path::new(&env)), None));
    }
    match existente.gestion.as_deref() {
        Some("" | "." | "./") => return Ok((proyecto.to_path_buf(), None)),
        Some(g) if !g.trim().is_empty() => return Ok((absoluta(Path::new(g)), None)),
        _ => {}
    }
    let nombre = proyecto
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_string());
    let hermano = format!("{nombre}-gestion");
    let padre = proyecto.parent().unwrap_or(proyecto);
    Ok((padre.join(&hermano), Some(format!("../{hermano}"))))
}

/// Whether the root keys of `texto` (before the first table) declare `clave`.
fn declara_raiz(texto: &str, clave: &str) -> bool {
    for linea in texto.lines() {
        let limpia = linea.split('#').next().unwrap_or("");
        let recortada = limpia.trim_start();
        if recortada.starts_with('[') {
            return false;
        }
        if let Some(resto) = recortada.strip_prefix(clave) {
            if resto.trim_start().starts_with('=') {
                return true;
            }
        }
    }
    false
}

/// Inserts `lineas` as root keys, before the first table header.
fn insertar_raiz(texto: &str, lineas: &[String]) -> String {
    if lineas.is_empty() {
        return texto.to_string();
    }
    let mut salida: Vec<&str> = Vec::new();
    let mut insertado = false;
    for linea in texto.lines() {
        if !insertado && linea.trim_start().starts_with('[') {
            for nueva in lineas {
                salida.push(nueva.as_str());
            }
            insertado = true;
        }
        salida.push(linea);
    }
    if !insertado {
        for nueva in lineas {
            salida.push(nueva.as_str());
        }
    }
    let mut resultado = salida.join("\n");
    resultado.push('\n');
    resultado
}

/// The one line setup prints for a config it just created declaring
/// `[revisores]`: on, spending model quota, and where they are turned
/// off. An existing config gets no such line (nothing is added either).
fn aviso_revisores_nuevos(config_era_nueva: bool) -> Option<&'static str> {
    config_era_nueva.then_some(
        "relay setup: reviewers on (2 lenses: inverso, comportamiento); each review \
         spends model quota — delete the [revisores] table in \
         .agent-relay/proyecto.toml to turn them off",
    )
}

/// Writes the minimal config when absent and completes only the keys
/// still missing when present: an existing line is never rewritten.
fn completar_config_minima(
    proyecto: &Path,
    respuestas: &Respuestas,
    gestion_clave: Option<&str>,
    existente: &Existente,
) -> Result<bool, String> {
    // The one TOML-string definition lives with `generar`.
    use super::generar::toml_texto;
    let dir = proyecto.join(".agent-relay");
    let ruta = dir.join("proyecto.toml");
    if !ruta.is_file() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let mut texto = String::from("# Created by `relay setup`; edit freely.\n");
        if let Some(gestion) = gestion_clave {
            texto.push_str(&format!("gestion = {}\n", toml_texto(gestion)));
        }
        texto.push_str(&format!("gate = {}\n", toml_texto(&respuestas.gate)));
        // A project setup creates is born attended: without
        // `motor = true` its pedidos would queue and nobody would
        // launch them (`motor_real::pasar_en` only passes projects
        // that declare it).
        texto.push_str("motor = true\n");
        texto.push_str(&format!(
            "\n[roles.dev]\nharness = {}\n",
            toml_texto(&respuestas.harness)
        ));
        if let Some(modelo) = &respuestas.modelo {
            texto.push_str(&format!("modelo = {}\n", toml_texto(modelo)));
            // With a model given for the dev, the reviewer declares the
            // same harness and model instead of falling back to the dev
            // harness with no model (`harness_modelo_revisor`).
            texto.push_str(&format!(
                "\n[roles.revisor]\nharness = {}\nmodelo = {}\n",
                toml_texto(&respuestas.harness),
                toml_texto(modelo)
            ));
        }
        // A fresh project is born with the two advisory reviewers on:
        // `decide` is not written, so it stays at its default `off`.
        texto.push_str(
            "\n# Cada revisión gasta cupo del modelo; borra esta tabla para apagar los revisores.\n\
             [revisores]\nn = 2\nlentes = [\"inverso\", \"comportamiento\"]\n",
        );
        relay_config::proyecto::desde_texto_tolerante(&texto, &ruta).map_err(|e| {
            format!(
                "generated {} does not parse ({e}); nothing was written — create it \
                 manually with `gestion`, `gate`, `motor = true`, a `[roles.dev]` \
                 harness/modelo and a `[revisores]` table",
                ruta.display()
            )
        })?;
        std::fs::write(&ruta, texto)
            .map_err(|e| format!("cannot write {}: {e}", ruta.display()))?;
        return Ok(true);
    }
    let texto = std::fs::read_to_string(&ruta)
        .map_err(|e| format!("cannot read {}: {e}", ruta.display()))?;
    let mut raices: Vec<String> = Vec::new();
    let gestion_declarada = existente
        .gestion
        .as_deref()
        .is_some_and(|g| !g.trim().is_empty());
    if let Some(gestion) = gestion_clave.filter(|_| !gestion_declarada) {
        raices.push(format!("gestion = {}", toml_texto(gestion)));
    }
    if existente.gate.is_none() {
        raices.push(format!("gate = {}", toml_texto(&respuestas.gate)));
    }
    // The motor switch joins only when undeclared: a written
    // `motor = false` (or an existing `motor = true`) is respected
    // and never duplicated or rewritten.
    if existente.motor.is_none() && !declara_raiz(&texto, "motor") {
        raices.push("motor = true".to_string());
    }
    // A missing answer whose key is there is a blank value (`gate = ""`):
    // a second line would not parse, and skipping it would end in "ready"
    // with the blank one in force.
    let vacias: Vec<&str> = raices
        .iter()
        .filter(|linea| {
            let clave = linea.split(" = ").next().unwrap_or("");
            declara_raiz(&texto, clave)
        })
        .map(String::as_str)
        .collect();
    if !vacias.is_empty() {
        return Err(format!(
            "{} declares a blank value; nothing was written — replace it with: {}",
            ruta.display(),
            vacias.join("; ")
        ));
    }
    let salida = insertar_raiz(&texto, &raices);

    let lineas: Vec<String> = salida.lines().map(str::to_string).collect();
    // A table header tolerates inner spacing (`[ roles.dev ]` is TOML)
    // and a trailing comment (`[roles.dev] # nota`): only the text before
    // `#` names the table.
    let cabecera = lineas.iter().position(|l| {
        let sin_comentario = l.split('#').next().unwrap_or("");
        sin_comentario.trim().replace([' ', '\t'], "") == "[roles.dev]"
    });
    let mut nuevas_rol: Vec<String> = Vec::new();
    if existente.harness_dev.is_none() {
        nuevas_rol.push(format!("harness = {}", toml_texto(&respuestas.harness)));
    }
    if existente.modelo_dev.is_none() {
        if let Some(modelo) = &respuestas.modelo {
            nuevas_rol.push(format!("modelo = {}", toml_texto(modelo)));
        }
    }
    let mut salida_lineas: Vec<String> = salida.lines().map(str::to_string).collect();
    let mut tabla_agregada = false;
    match cabecera {
        Some(ini) => {
            let punto = ini + 1;
            for nueva in nuevas_rol.iter().rev() {
                salida_lineas.insert(punto, nueva.clone());
            }
        }
        None if existente.harness_dev.is_none() && existente.modelo_dev.is_none() => {
            // No dev role declared in any shape: append the whole table.
            tabla_agregada = true;
            salida_lineas.push(String::new());
            salida_lineas.push("[roles.dev]".to_string());
            let mut bloque = vec![format!("harness = {}", toml_texto(&respuestas.harness))];
            if let Some(modelo) = &respuestas.modelo {
                bloque.push(format!("modelo = {}", toml_texto(modelo)));
            }
            salida_lineas.extend(bloque);
        }
        // Declared some other way (inline table, `[project]`): preserved,
        // but a still-missing key cannot be inserted without its header:
        // name it for manual addition and write nothing (not even raices).
        None if !nuevas_rol.is_empty() => {
            return Err(format!(
                "{} declares part of the dev role without a [roles.dev] header; \
                 nothing was written — add manually: {}",
                ruta.display(),
                nuevas_rol.join("; ")
            ));
        }
        None => {}
    }
    let mut resultado = salida_lineas.join("\n");
    resultado.push('\n');
    if resultado == texto {
        Ok(false)
    } else {
        // Validate the edited text with the config reader before writing:
        // a role declared some way this completion did not recognize can
        // turn the edit into a duplicate table, and a config that does not
        // parse must be completed by hand, never overwritten blind.
        relay_config::proyecto::desde_texto_tolerante(&resultado, &ruta).map_err(|e| {
            let mut claves: Vec<String> = raices.clone();
            if tabla_agregada {
                claves.push("[roles.dev]".to_string());
            }
            claves.extend(nuevas_rol.iter().cloned());
            format!(
                "edited {} does not parse ({e}); nothing was written — add manually: {}",
                ruta.display(),
                claves.join("; ")
            )
        })?;
        std::fs::write(&ruta, resultado)
            .map_err(|e| format!("cannot write {}: {e}", ruta.display()))?;
        Ok(true)
    }
}

/// Path of one porcelain line of [`estado_git`]: after the two status
/// columns and their space, past any `old -> ` rename prefix, and
/// before the `\0`-separated content fingerprint the snapshot adds.
fn ruta_de_linea(linea: &str) -> String {
    let sin_huella = linea.split('\0').next().unwrap_or(linea);
    let ruta = sin_huella.get(3..).unwrap_or(sin_huella);
    ruta.rsplit(" -> ").next().unwrap_or(ruta).to_string()
}

/// Content fingerprint of the worktree file at `ruta` (its git blob
/// hash), so a further edit to a file that was already dirty — whose
/// porcelain columns do not change, e.g. ` M README.md` staying
/// ` M README.md` — still changes its snapshot line. Empty when the
/// file cannot be hashed (deleted, quoted path, submodule).
fn huella_archivo(proyecto: &Path, ruta: &str) -> String {
    correr_git(proyecto, &["hash-object", "--", ruta])
        .ok()
        .filter(|s| s.status.success())
        .map(|s| String::from_utf8_lossy(&s.stdout).trim().to_string())
        .unwrap_or_default()
}

/// `git status --porcelain --untracked-files=all` lines of `proyecto`,
/// each followed by a `\0` and the file's content fingerprint (see
/// [`huella_archivo`]).
fn estado_git(proyecto: &Path) -> Vec<String> {
    let Ok(salida) = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(proyecto)
        .args(["status", "--porcelain", "--untracked-files=all"])
        .output()
    else {
        return Vec::new();
    };
    if !salida.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&salida.stdout)
        .lines()
        .map(|l| format!("{l}\u{0}{}", huella_archivo(proyecto, &ruta_de_linea(l))))
        .collect()
}

/// Splits what this run left into the files to commit and the ones it
/// must not touch: porcelain entries that were not already there when
/// setup started, minus — by path — every file that already had
/// changes before setup. A file dirty before setup (staged or not)
/// carries the person's own changes mixed with whatever setup wrote
/// into it, so it never enters the automatic commit (a bare
/// `git commit --only` would take the person's part along); it is
/// returned apart, named for the person to save themselves.
fn lista_para_commit(antes: &[String], despues: &[String]) -> (Vec<String>, Vec<String>) {
    let rutas_antes: Vec<String> = antes.iter().map(|l| ruta_de_linea(l)).collect();
    let (mut limpios, mut previos) = (Vec::new(), Vec::new());
    for linea in despues {
        if antes.contains(linea) {
            continue;
        }
        let ruta = ruta_de_linea(linea);
        let destino = if rutas_antes.contains(&ruta) {
            &mut previos
        } else {
            &mut limpios
        };
        if !destino.contains(&ruta) {
            destino.push(ruta);
        }
    }
    (limpios, previos)
}

/// Only an explicit written yes authorizes saving and uploading:
/// «sí» (or «si»/«yes»/«y»), trimmed and case-insensitive. An empty
/// Enter, «no» or anything else is «no».
fn es_si(respuesta: &str) -> bool {
    matches!(
        respuesta.trim().to_lowercase().as_str(),
        "sí" | "si" | "yes" | "y"
    )
}

/// The current branch name, or `None` when there is none (detached
/// HEAD, or unreadable): `git branch --show-current` prints nothing
/// for a detached HEAD, and `HEAD` is not a branch a push could name
/// (`origin/HEAD` does not exist as a push target).
fn rama_actual(proyecto: &Path) -> Option<String> {
    correr_git(proyecto, &["branch", "--show-current"])
        .ok()
        .filter(|s| s.status.success())
        .map(|s| String::from_utf8_lossy(&s.stdout).trim().to_string())
        .filter(|rama| !rama.is_empty())
}

/// The remote's default branch: the one `origin/HEAD` points at on
/// the remote itself (`git ls-remote --symref`), falling back to the
/// locally cached `refs/remotes/origin/HEAD` and only then to `main`.
fn rama_por_defecto_remoto(proyecto: &Path) -> String {
    if let Ok(s) = correr_git(proyecto, &["ls-remote", "--symref", "origin", "HEAD"]) {
        if s.status.success() {
            let texto = String::from_utf8_lossy(&s.stdout);
            for linea in texto.lines() {
                let Some(resto) = linea.trim().strip_prefix("ref:") else {
                    continue;
                };
                let referencia = resto.split_whitespace().next().unwrap_or("");
                if let Some(nombre) = referencia.strip_prefix("refs/heads/") {
                    return nombre.to_string();
                }
            }
        }
    }
    if let Ok(s) = correr_git(proyecto, &["symbolic-ref", "refs/remotes/origin/HEAD"]) {
        if s.status.success() {
            let texto = String::from_utf8_lossy(&s.stdout);
            let referencia = texto.trim();
            if let Some(nombre) = referencia.strip_prefix("refs/remotes/origin/") {
                return nombre.to_string();
            }
        }
    }
    "main".to_string()
}

/// The sequence that opens a pull request for the local commit after
/// a failed push (printed, never run here: opening the PR is out of
/// setup's reach). The pushed branch never reached the remote and
/// the current branch may be the protected default itself, so the
/// sequence creates a new branch from `HEAD`, pushes it without
/// forcing, and opens the PR of that branch against the remote's
/// default branch (never a hard-coded `main`).
fn comando_pr(proyecto: &Path) -> String {
    let sha = correr_git(proyecto, &["rev-parse", "HEAD"])
        .ok()
        .filter(|s| s.status.success())
        .map(|s| String::from_utf8_lossy(&s.stdout).trim().to_string())
        .unwrap_or_default();
    let nueva = if sha.len() >= 8 {
        format!("relay/setup-{}", &sha[..8])
    } else if sha.is_empty() {
        "relay/setup".to_string()
    } else {
        format!("relay/setup-{sha}")
    };
    let base = rama_por_defecto_remoto(proyecto);
    format!(
        "git checkout -b {nueva} HEAD\n  \
         git push -u origin {nueva}\n  \
         gh pr create --base {base} --head {nueva} \
         --title \"relay setup: commit project config\" \
         --body \"Commits the project configuration created by relay setup.\""
    )
}

/// What saving and uploading the setup files came to.
#[derive(Debug, PartialEq, Eq)]
enum ResultadoSubida {
    /// Committed and pushed; carries the commit sha.
    Subido(String),
    /// Committed locally, but the push failed (never forced);
    /// carries the commit sha and the first line of git's push
    /// error, which may be a rejection, a network failure or a
    /// missing remote — not always a rejection.
    RechazadoPush(String, String),
    /// The commit itself failed; carries the git reason.
    FalloCommit(String),
}

/// Commits exactly `archivos` (the files this run wrote) and pushes
/// the current branch to `origin`, never forcing. `git add -- <files>`
/// followed by `git commit --only -- <files>` stages only those paths
/// and commits only them, so other changes — staged or not — stay
/// exactly as they were.
fn guardar_y_subir(proyecto: &Path, archivos: &[String], rama: &str) -> ResultadoSubida {
    let mut args: Vec<String> = vec!["add".to_string(), "--".to_string()];
    args.extend(archivos.iter().cloned());
    match correr_git_args(proyecto, &args) {
        Ok(s) if s.status.success() => {}
        Ok(s) => {
            return ResultadoSubida::FalloCommit(format!(
                "`git add` failed: {}",
                primera_linea(&s)
            ));
        }
        Err(e) => return ResultadoSubida::FalloCommit(e),
    }
    let mut args: Vec<String> = vec![
        "commit".to_string(),
        "-m".to_string(),
        "relay setup: commit project config".to_string(),
        "--only".to_string(),
        "--".to_string(),
    ];
    args.extend(archivos.iter().cloned());
    match correr_git_args(proyecto, &args) {
        Ok(s) if s.status.success() => {}
        Ok(s) => {
            return ResultadoSubida::FalloCommit(format!(
                "`git commit` failed: {}",
                primera_linea(&s)
            ));
        }
        Err(e) => return ResultadoSubida::FalloCommit(e),
    }
    let sha = correr_git(proyecto, &["rev-parse", "HEAD"])
        .ok()
        .filter(|s| s.status.success())
        .map(|s| String::from_utf8_lossy(&s.stdout).trim().to_string())
        .unwrap_or_default();
    // Never `--force`: a protected branch or a missing permission
    // rejects here and the local commit simply stays put.
    match correr_git(proyecto, &["push", "origin", rama]) {
        Ok(s) if s.status.success() => ResultadoSubida::Subido(sha),
        Ok(s) => ResultadoSubida::RechazadoPush(sha, primera_linea(&s)),
        Err(e) => ResultadoSubida::RechazadoPush(sha, e),
    }
}

/// The closing offer of an interactive run: show the destination
/// branch and ask whether to save and upload the files this run
/// wrote. Without a terminal (or with `--yes`, which clears
/// `interactivo`) or with nothing to save it asks nothing and returns
/// `None`; only a typed «sí» commits and pushes. With no current
/// branch (detached HEAD) there is no destination to name: it asks
/// nothing, commits nothing, lists the files and says why. Without a
/// git identity (`identidad_ok` false, the `git-identity` row
/// pending) it likewise asks nothing and commits nothing: the commit
/// could only fail («Please tell me who you are»), so it names the
/// identity fix instead.
fn ofrecer_subida(
    proyecto: &Path,
    archivos: &[String],
    interactivo: bool,
    identidad_ok: bool,
    pedir: &mut dyn FnMut(&str) -> String,
) -> Option<ResultadoSubida> {
    if !interactivo || archivos.is_empty() {
        return None;
    }
    if !identidad_ok {
        println!("relay setup: files to commit:");
        for ruta in archivos {
            println!("  {ruta}");
        }
        println!(
            "relay setup: nothing is saved or uploaded because git identity \
             is missing; fix: {}",
            arreglo_identidad_git()
        );
        return None;
    }
    let Some(rama) = rama_actual(proyecto) else {
        println!("relay setup: files to commit:");
        for ruta in archivos {
            println!("  {ruta}");
        }
        println!(
            "relay setup: no current branch (detached HEAD or unreadable); \
             nothing was committed or uploaded — put these files on a \
             branch and commit and push them yourself."
        );
        return None;
    };
    println!(
        "relay setup: destination branch: origin/{rama} \
         (files above are the ones this run wrote)"
    );
    let respuesta = pedir(&format!(
        "Save and upload these files to origin/{rama}? Type «sí» to \
             confirm; anything else (including empty Enter) is no: "
    ));
    if !es_si(&respuesta) {
        println!(
            "relay setup: nothing is saved or uploaded; no commit \
             (the files are listed above)."
        );
        return None;
    }
    let resultado = guardar_y_subir(proyecto, archivos, &rama);
    match &resultado {
        ResultadoSubida::Subido(sha) => {
            println!("relay setup: committed ({sha}) and pushed to origin/{rama}");
        }
        ResultadoSubida::RechazadoPush(sha, motivo) => {
            let motivo = if motivo.is_empty() {
                "git gave no details".to_string()
            } else {
                motivo.clone()
            };
            println!(
                "relay setup: committed ({sha}), but pushing to origin/{rama} \
                 failed ({motivo}); the commit is saved locally and was not \
                 forced. To open a pull request, create a new branch from \
                 HEAD, push it, and run:\n  {}",
                comando_pr(proyecto)
            );
        }
        ResultadoSubida::FalloCommit(motivo) => {
            eprintln!(
                "relay setup: could not commit the setup files ({motivo}); nothing \
                 was pushed. Fix it, then commit the listed files yourself."
            );
        }
    }
    Some(resultado)
}

/// The closing offer of an interactive run, before the closing rows:
/// ask whether to configure the owner alarm channel now — Telegram, a
/// user command, or nothing (the default, on empty Enter too). It asks
/// nothing and applies nothing without an interactive terminal (which
/// is also what `--yes` guarantees) or when the machine already has a
/// channel (`ya_tiene`). Choosing telegram or comando calls the
/// `relay canal` functions through `aplicar` (which do their own
/// hidden token read); a failure or a cancellation there is reported
/// and swallowed — the caller discards this call, so the channel never
/// changes the result of `setup`.
fn ofrecer_canal(
    interactivo: bool,
    ya_tiene: bool,
    pedir: &mut dyn FnMut(&str) -> String,
    aplicar: &mut dyn FnMut(&[String]) -> i32,
) {
    if !interactivo || ya_tiene {
        return;
    }
    println!(
        "relay setup: owner alarm channel (optional): alarms reach you \
         outside the agent session through Telegram or a command of your \
         own; the alarm text leaves this machine through that channel."
    );
    println!("  1) telegram   2) comando <program> [args…]   Enter: nothing (default)");
    let respuesta = pedir("Configure the owner alarm channel? [1/2/Enter]: ");
    let recortada = respuesta.trim();
    let (primera, resto) = match recortada.split_once(char::is_whitespace) {
        Some((p, r)) => (p, r.trim()),
        None => (recortada, ""),
    };
    let codigo = match primera.to_ascii_lowercase().as_str() {
        "telegram" | "1" | "t" => aplicar(&["telegram".to_string()]),
        "comando" | "2" | "c" => {
            let linea = if resto.is_empty() {
                pedir("Command (program and args, without a shell): ")
            } else {
                resto.to_string()
            };
            let comando: Vec<String> = linea.split_whitespace().map(str::to_string).collect();
            if comando.is_empty() {
                println!(
                    "relay setup: no owner alarm channel configured (optional; \
                     configure it later with `relay canal telegram` or \
                     `relay canal comando -- <program> [args…]`)."
                );
                return;
            }
            // Splitting on spaces would break a quoted argument in silence.
            if linea.contains(['"', '\'']) {
                println!(
                    "relay setup: quotes need your shell; configure it with \
                     `relay canal comando -- <program> [args…]`. Nothing was configured."
                );
                return;
            }
            // The usage line shows `--`, so the user may type it too.
            let mut args = vec!["comando".to_string()];
            if comando.first().is_some_and(|primera| primera != "--") {
                args.push("--".to_string());
            }
            args.extend(comando);
            aplicar(&args)
        }
        _ => {
            println!(
                "relay setup: no owner alarm channel configured (optional; \
                 configure it later with `relay canal telegram` or \
                 `relay canal comando -- <program> [args…]`)."
            );
            return;
        }
    };
    if codigo != 0 {
        eprintln!(
            "relay setup: channel configuration did not finish (exit {codigo}); \
             setup continues unchanged. Configure it later with \
             `relay canal telegram` or `relay canal comando -- <program> [args…]`."
        );
    } else {
        println!(
            "relay setup: owner alarm channel configured; send a test with `relay canal probar`"
        );
    }
}

/// Failure of one composed step, naming the first fix to try.
fn paso_fallido(paso: &str, codigo: i32, primer_arreglo: &str) -> i32 {
    eprintln!("relay setup: step `{paso}` failed (exit {codigo}); first fix: {primer_arreglo}");
    1
}

/// The session identidad currently assigns `buzon` to in `gestion`'s
/// inbox registry: `None` when the mailbox has no usable assignment
/// (no entry, an empty or still-being-created one, or an unreadable
/// registry).
fn sesion_que_atiende(gestion: &Path, buzon: &str) -> Option<String> {
    relay_avisos::identidad::Registro::leer(&gestion.join("inbox"))
        .ok()
        .and_then(|registro| registro.entrada(buzon).cloned())
        .filter(|entrada| !entrada.id.is_empty() && !entrada.creando)
        .map(|entrada| entrada.id)
}

/// The one fix command that hands the supervisor mailbox from
/// `asignada` to whoever runs it: `--reemplazar` with the current
/// holder and the project path, so the command copied from any folder
/// completes the replacement there.
fn comando_reemplazo_po(asignada: &str, proyecto: &Path) -> String {
    format!(
        "relay registrar --rol po --reemplazar {asignada} {}",
        relay_core::citar(&proyecto.display().to_string())
    )
}

/// The replacement fix for a PO registration rejected because another
/// session attends the supervisor mailbox: `None` when nobody (or
/// `excluir` itself) attends it, so the caller keeps its generic fix.
fn arreglo_reemplazo_po(gestion: &Path, proyecto: &Path, excluir: Option<&str>) -> Option<String> {
    let buzon_po = relay_config::buzon_de_rol_en_gestion(proyecto, gestion, "po")?;
    let asignada =
        sesion_que_atiende(gestion, &buzon_po).filter(|id| Some(id.as_str()) != excluir)?;
    Some(format!(
        "run `{}` from your agent session",
        comando_reemplazo_po(&asignada, proyecto)
    ))
}

/// First fix when `verificar` rejects with `mensaje` (the exact text it
/// already printed): registration causes go back to `registrar`; any
/// other cause remits to the fix verificar itself named.
fn primer_arreglo_verificar(mensaje: &str) -> String {
    if super::verificar::es_causa_de_sesion(mensaje) {
        "run `relay registrar --rol po` from the project inside your agent session, \
         then re-run `relay verificar`"
            .to_string()
    } else {
        format!("fix what `relay verificar` named above ({mensaje}), then re-run `relay setup`")
    }
}

/// The PO registration: from inside an agent session it registers this
/// session; from a plain terminal it prints the exact command instead
/// of claiming a registration that never happened.
fn alta_po(
    proyecto: &Path,
    gestion: &Path,
    sistema: &impl Entorno,
    soportados: &[relay_engine_base::firmante::Adapter],
) -> Result<(), i32> {
    let Some((sesion, harness)) =
        super::verificar::resolver_sesion(sistema, None, None, soportados)
    else {
        println!(
            "relay setup: not inside an agent session; the PO was not registered. \
             From your agent session in {} run:\n  relay registrar --rol po",
            proyecto.display()
        );
        return Ok(());
    };
    let mut args: Vec<String> = vec!["--rol".to_string(), "po".to_string()];
    if let Some(harness) = harness {
        args.push("--harness".to_string());
        args.push(harness);
    }
    // The session resolved here travels explicitly: registrar resolves the
    // same chain, but from the adapters it loads itself, which need not be
    // the `--adapters-dir` list this setup run resolved from.
    args.push("--sesion".to_string());
    args.push(sesion.clone());
    args.push(proyecto.to_string_lossy().into_owned());
    match super::registrar::ejecutar(&args, sistema) {
        0 => {
            println!("relay setup: PO session {sesion} registered");
            Ok(())
        }
        codigo => {
            // When the mailbox is attended by another session, plain
            // `relay registrar --rol po` is the command just refused:
            // the one fix shown is its replacement (current holder +
            // project path), never the refused command again.
            let arreglo =
                arreglo_reemplazo_po(gestion, proyecto, Some(&sesion)).unwrap_or_else(|| {
                    "run `relay registrar --rol po` from the project inside your agent session"
                        .to_string()
                });
            Err(paso_fallido("registrar (PO)", codigo, &arreglo))
        }
    }
}

/// Runs the whole guided setup over `args`; `sistema` is injected for tests.
pub fn ejecutar(args: &[String], sistema: &impl Entorno) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return crate::salida::uso(USO);
    }
    let opciones = match parsear(args) {
        Ok(o) => o,
        Err(()) => return crate::salida::uso(USO),
    };
    let proyecto_crudo = PathBuf::from(&opciones.proyecto);
    let proyecto = if proyecto_crudo.is_absolute() {
        proyecto_crudo
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(&proyecto_crudo),
            Err(_) => {
                return crate::salida::falla("relay setup", "cannot find the current directory")
            }
        }
    };
    let proyecto = match relay_core::fs::canonical(&proyecto) {
        Ok(p) => p,
        Err(_) => {
            return paso_fallido(
                "open project",
                1,
                &format!(
                    "create or clone the project first (no directory at {})",
                    proyecto.display()
                ),
            );
        }
    };
    if !proyecto.is_dir() {
        return paso_fallido(
            "open project",
            1,
            &format!("{} is not a directory", proyecto.display()),
        );
    }

    let dir_adapters = dir_adapters(&opciones, &proyecto);
    let soportados = relay_engine_base::firmante::harnesses(&dir_adapters);
    let lectura = LecturaRequisitos {
        hay_git: en_path(sistema, "git"),
        es_repositorio: es_repositorio(&proyecto),
        gh: estado_gh(sistema),
        harnesses_soportados: soportados.iter().map(|a| a.nombre.clone()).collect(),
        harness_instalados: harness_instalados(sistema, &soportados),
    };
    // `--check` changes nothing: it renders the same requisitos list
    // (reused verbatim in `filas_check`) plus the remaining rows, and
    // stops here — no prompt, no write, no registration, no install.
    if opciones.check {
        return ejecutar_check(&opciones, &proyecto, sistema, &soportados, &lectura);
    }
    // `--probar` is its own reading (check list first, then the three
    // probes); it never falls into the mutating guided setup below.
    if opciones.probar {
        return ejecutar_probar(&opciones, &proyecto, sistema, &soportados, &lectura);
    }
    // `--demo` is its own reading too: it creates the example ticket and
    // follows it to its PR link (or its stopping motive). `--yes` alone
    // never reaches here, so it launches no demonstration.
    if opciones.demo {
        return ejecutar_demo(&opciones, &proyecto, sistema);
    }
    let faltas = requisitos_faltantes(&lectura);
    if !faltas.is_empty() {
        for falta in &faltas {
            eprintln!(
                "relay setup: missing requirement: {} — fix: {}",
                falta.nombre, falta.arreglo
            );
        }
        eprintln!("relay setup: first fix: {}", faltas[0].arreglo);
        return 1;
    }

    let existente = match leer_existente(&proyecto) {
        Ok(e) => e,
        Err(motivo) => {
            return paso_fallido(
                "read config",
                1,
                &format!("fix .agent-relay/proyecto.toml ({motivo})"),
            );
        }
    };
    let conflictos = opciones_en_conflicto(&opciones, &existente, &proyecto);
    if !conflictos.is_empty() {
        for conflicto in &conflictos {
            eprintln!("relay setup: {conflicto}");
        }
        return 1;
    }
    let base = BaseRespuestas {
        gate: opciones.gate.clone().or_else(|| existente.gate.clone()),
        harness: opciones
            .harness
            .clone()
            .or_else(|| existente.harness_dev.clone()),
        harness_a_validar: opciones.harness.is_some(),
        modelo: opciones
            .modelo
            .clone()
            .or_else(|| existente.modelo_dev.clone()),
        modelo_declarado: opciones.modelo_declarado || existente.modelo_dev.is_some(),
    };
    let gate_deducido_op = gate_deducido(&proyecto);
    let defecto_gate = gate_deducido_op.unwrap_or("true").to_string();
    let preferido = preferido(sistema, &lectura.harness_instalados, &soportados);
    let interactivo = !opciones.yes && std::io::stdin().is_terminal();
    let mut pedir = |pregunta: &str| -> String {
        print!("{pregunta}");
        let _ = std::io::stdout().flush();
        let mut linea = String::new();
        let _ = std::io::stdin().read_line(&mut linea);
        linea
    };
    let respuestas = match resolver_respuestas(
        &base,
        &defecto_gate,
        &lectura.harness_instalados,
        preferido.as_deref(),
        &lectura.harnesses_soportados,
        opciones.yes,
        interactivo,
        &mut pedir,
    ) {
        Ok(r) => r,
        Err(faltan) => {
            for falta in &faltan {
                eprintln!("relay setup: missing answer: {falta}");
            }
            eprintln!(
                "relay setup: first fix: answer the questions above, pass --gate/--harness/--modelo, or re-run with --yes"
            );
            return 1;
        }
    };

    // An undeduced `true` gate passes every run saying nothing: keep the
    // default, but say so on stderr now and again in the next step.
    let avisar_gate =
        base.gate.is_none() && gate_deducido_op.is_none() && respuestas.gate == "true";
    if avisar_gate {
        eprintln!(
            "relay setup: warning: no gate command could be deduced for this project \
             layout; defaulting to `true`, which proves nothing — declare a real gate \
             with --gate CMD or the `gate` key in .agent-relay/proyecto.toml"
        );
    }

    let (gestion, gestion_clave) =
        match resolver_gestion(&proyecto, sistema, opciones.gestion.as_deref(), &existente) {
            Ok(par) => par,
            Err(motivo) => return paso_fallido("resolve management", 1, &motivo),
        };
    let antes = estado_git(&proyecto);
    let config_era_nueva = !proyecto.join(".agent-relay/proyecto.toml").is_file();

    // Sin registro: setup registra el par más abajo contra la casa que
    // resuelve su propio `--casa`, no contra `AGENT_RELAY_DIR`.
    let codigo = super::init::ejecutar_desde_setup(&[gestion.to_string_lossy().into_owned()]);
    if codigo != 0 {
        return paso_fallido(
            "init",
            codigo,
            &format!(
                "re-run `relay init {}`",
                relay_core::citar(&gestion.display().to_string())
            ),
        );
    }
    if let Err(motivo) =
        completar_config_minima(&proyecto, &respuestas, gestion_clave.as_deref(), &existente)
    {
        return paso_fallido("write minimal config", 1, &motivo);
    }
    println!(
        "relay setup: management at {}; minimal config ready",
        gestion.display()
    );
    if let Some(aviso) = aviso_revisores_nuevos(config_era_nueva) {
        println!("{aviso}");
    }

    let codigo = super::generar::run(&[proyecto.to_string_lossy().into_owned()]);
    if codigo != 0 {
        return paso_fallido(
            "generar",
            codigo,
            &format!(
                "re-run `relay generar {}`",
                relay_core::citar(&proyecto.display().to_string())
            ),
        );
    }
    let mut install_args: Vec<String> = vec![proyecto.to_string_lossy().into_owned()];
    if let Some(dir) = &opciones.adapters_dir {
        install_args.push("--adapters-dir".to_string());
        install_args.push(dir.to_string_lossy().into_owned());
    }
    let codigo = super::dist::alias("install", &install_args);
    if codigo != 0 {
        return paso_fallido(
            "install",
            codigo,
            "resolve the entries install named above, then re-run `relay setup`",
        );
    }
    // Before installing the motor: the project must already be visible in
    // the machine registry (`proyectos.toml`) of the very casa that motor
    // will use, or its first pass sweeps zero projects.
    let casa = casa_maquina(&opciones, sistema);
    let registro = casa.join("proyectos.toml");
    match relay_config::registrar_proyecto(&registro, &proyecto, &gestion) {
        Ok(true) => {
            println!("relay setup: project registered in {}", registro.display());
        }
        Ok(false) => {
            println!(
                "relay setup: project already registered in {}",
                registro.display()
            );
        }
        Err(e) => {
            return paso_fallido(
                "register project",
                1,
                &format!(
                    "fix {} ({e}), then re-run `relay setup`",
                    registro.display()
                ),
            );
        }
    }
    let mut motor_args: Vec<String> = vec!["instalar".to_string()];
    if let Some(casa) = &opciones.casa {
        motor_args.push("--casa".to_string());
        motor_args.push(casa.to_string_lossy().into_owned());
    }
    let codigo = super::motor::run(&motor_args);
    if codigo != 0 {
        if relay_engine_base::instalacion::sin_sesion_systemd_usuario() {
            // No user systemd session here: repeating the install
            // command would fail the same way. Say so and name the
            // way out that works; the closing check rows below name
            // the motor row pending with that same fix.
            eprintln!(
                "relay setup: step `motor instalar` failed (exit {codigo}): no user \
                 systemd session on this machine (sin systemd de usuario); fix: {}",
                arreglo_motor_sin_sesion(&casa, &opciones)
            );
        } else {
            return paso_fallido(
                "motor instalar",
                codigo,
                "run `relay motor instalar` and fix what it names, then re-run `relay setup`",
            );
        }
    }
    if let Err(codigo) = alta_po(&proyecto, &gestion, sistema, &soportados) {
        return codigo;
    }

    let rechazo_verificar =
        match super::verificar::evaluar(&[proyecto.to_string_lossy().into_owned()], sistema) {
            Ok(()) => None,
            Err(mensaje) => {
                eprintln!("relay verificar: {mensaje}");
                Some(mensaje)
            }
        };
    let despues = estado_git(&proyecto);
    let (para_commit, con_previos) = lista_para_commit(&antes, &despues);
    if para_commit.is_empty() {
        println!("relay setup: files to commit: none (this run changed nothing; no commit made)");
    } else if interactivo {
        println!("relay setup: files to commit:");
        for ruta in &para_commit {
            println!("  {ruta}");
        }
    } else {
        println!("relay setup: files to commit (no commit made):");
        for ruta in &para_commit {
            println!("  {ruta}");
        }
    }
    if !con_previos.is_empty() {
        println!(
            "relay setup: files already changed before setup were not \
             included in the automatic commit; save them yourself:"
        );
        for ruta in &con_previos {
            println!("  {ruta}");
        }
    }
    // The closing offer (SETUP-OFRECE-SUBIR): only in an interactive
    // terminal, only a typed «sí» commits exactly these files and
    // pushes. With `--yes` or without a terminal `interactivo` is
    // false and nothing is asked or uploaded — the list above is all.
    let _subida = ofrecer_subida(
        &proyecto,
        &para_commit,
        interactivo,
        identidad_git_ok(&proyecto),
        &mut pedir,
    );
    // The owner-channel offer (SETUP-OFRECE-CANAL): before the closing
    // rows, only interactive, only when the machine has no channel yet,
    // and its result never changes this run's result. Telegram goes
    // through `relay canal`, which reads the token hidden itself.
    ofrecer_canal(
        interactivo,
        canal_ya_configurado(&casa),
        &mut pedir,
        &mut |args: &[String]| super::canal::run_en(args, Some(&casa)),
    );
    if let Some(mensaje) = &rechazo_verificar {
        return paso_fallido("verificar", 1, &primer_arreglo_verificar(mensaje));
    }
    // The closing verdict comes from the same `--check` rows: with
    // any row pending this run is not finished — it names every
    // pending row with its fix and exits non-zero, never `ready`.
    // Only a clean board (warnings allowed) earns the ready line.
    let filas_cierre = filas_de_check(&opciones, &proyecto, sistema, &soportados, &lectura);
    if let Some(primero) = primer_pendiente(&filas_cierre) {
        for fila in filas_cierre
            .iter()
            .filter(|f| f.estado == EstadoCheck::Pending)
        {
            eprintln!(
                "[pending] {}: {}; fix: {}; actor: {}",
                fila.id, fila.observado, fila.arreglo, fila.actor
            );
        }
        eprintln!("relay setup: first fix: {}", primero.arreglo);
        return 1;
    }
    let mut siguiente = "relay setup: ready. Next step: open your agent session in the \
         project and run `relay registrar --rol po` if setup did not register it above."
        .to_string();
    if avisar_gate {
        siguiente.push_str(
            " Declare a real gate command (--gate CMD or the `gate` key in \
             .agent-relay/proyecto.toml): the default `true` proves nothing.",
        );
    }
    println!("{siguiente}");
    0
}

/// CLI entry: the real environment.
pub fn run(args: &[String]) -> i32 {
    ejecutar(args, &Sistema)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn lectura_vacia() -> LecturaRequisitos {
        LecturaRequisitos {
            hay_git: false,
            es_repositorio: false,
            gh: EstadoGh::Ausente,
            harnesses_soportados: vec!["claude".to_string(), "opencode".to_string()],
            harness_instalados: Vec::new(),
        }
    }

    /// A complete fabricated reading: every row ready. Each test below
    /// breaks exactly one field and expects exactly its row to fall.
    fn lectura_check_completa(proyecto: &Path) -> LecturaCheck {
        // A real (temp) gestion carrying one registered `po` row: the
        // po-session row reads it from disk, so the fabricated gestion
        // must exist for the row to be ready.
        let gestion = proyecto.join("gestion-check");
        let sesiones = gestion.join(".sesiones");
        std::fs::create_dir_all(&sesiones).expect("sesiones dir");
        std::fs::write(
            sesiones.join("registro.jsonl"),
            serde_json::json!({"sesion": "ses-po-check", "rol": "po", "hash": "", "harness": "claude"})
                .to_string()
                + "\n",
        )
        .expect("registro");
        // The same supervisor, attending the PO mailbox in identidad:
        // registered-but-unassigned is a pending po-session row.
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox dir");
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            r#"{"PO": {"id": "ses-po-check", "harness": "claude"}}"#,
        )
        .expect("pm-sessions");
        LecturaCheck {
            proyecto: proyecto.to_path_buf(),
            requisitos: LecturaRequisitos {
                hay_git: true,
                es_repositorio: true,
                gh: EstadoGh::Ok,
                harnesses_soportados: vec!["opencode".to_string()],
                harness_instalados: vec!["opencode".to_string()],
            },
            remoto: LecturaRemoto {
                url: Some("git@github.com:example/app.git".to_string()),
                permiso: Some("WRITE".to_string()),
                error_permiso: None,
            },
            config: LecturaConfigCheck {
                existe: true,
                error: None,
                gate_comandos: vec!["cargo test".to_string()],
                gate_deducido: Some("cargo test"),
                harness_dev: Some("opencode".to_string()),
                motor: Some(true),
            },
            generado: Ok(()),
            install: Ok(super::super::dist::ChequeoInstall {
                errores: Vec::new(),
                avisos: Vec::new(),
                plugin: super::super::dist::PluginEstado::Omitido(
                    "dev checkout without bin/relay".to_string(),
                ),
            }),
            config_commit: CommitConfig::Limpio,
            archivos_versionados: archivos_versionados(proyecto),
            registro: Ok(vec![(
                proyecto.to_string_lossy().into_owned(),
                gestion.to_string_lossy().into_owned(),
            )]),
            registro_ruta: PathBuf::from("/tmp/casa/proyectos.toml"),
            gestion: Ok(gestion),
            po: Ok(()),
            sesion_en_curso: false,
            maquina: LecturaMaquina {
                disco_libre_gb: 100.0,
                disco_min_gb: 20.0,
                ruta_disco: PathBuf::from("/tmp/casa/worktrees/app"),
                tmp_dir: PathBuf::from("/var/tmp"),
                tmp_en_memoria: Some(false),
                tmp_sugerido: PathBuf::from("/tmp/casa/tmp"),
                config_maquina: PathBuf::from("/tmp/casa/config.toml"),
                devs: 3,
                pesados: 2,
                hilos_por_pesado: 2,
                nucleos: 8,
                ram_gb: Some(16.0),
                motor: LecturaMotor {
                    instalado: true,
                    encendido: true,
                    ultimo_paso_epoch: Some(1_700_000_000.0 - 60.0),
                    ahora_epoch: 1_700_000_000.0,
                },
                canal: LecturaCanal::default(),
                arreglo_motor: "run `relay motor instalar`".to_string(),
                sin_systemd_usuario: false,
                arreglo_motor_sin_systemd: "run the motor loop in the foreground: `relay motor`"
                    .to_string(),
            },
            identidad_git: true,
        }
    }

    fn por_id<'a>(filas: &'a [FilaCheck], id: &str) -> &'a FilaCheck {
        filas.iter().find(|f| f.id == id).expect("row exists")
    }

    #[test]
    fn check_proyecto_vacio_todas_las_filas_pending_en_orden_y_con_bloqueo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.requisitos = lectura_vacia();
        lectura.remoto = LecturaRemoto::default();
        lectura.config = LecturaConfigCheck::default();
        lectura.generado = Err("missing README.md".to_string());
        lectura.po = Err("no session detected".to_string());
        // A machine that also fails: little disk and no motor. The
        // temp-dir and quotas rows can only warn, never pend.
        lectura.maquina.disco_libre_gb = 1.0;
        lectura.maquina.tmp_en_memoria = Some(true);
        lectura.maquina.pesados = 9;
        lectura.maquina.motor.instalado = false;
        lectura.maquina.motor.encendido = false;
        let filas = filas_check(&lectura);
        let ids: Vec<&str> = filas.iter().map(|f| f.id).collect();
        assert_eq!(
            ids,
            [
                "git",
                "git-repo",
                "git-identity",
                "gh-session",
                "harness",
                "github-remote",
                "config",
                "gate",
                "generated-files",
                "install-entries",
                "config-committed",
                "project-registered",
                "po-session",
                "disk",
                "temp-dir",
                "quotas",
                "motor",
                "owner-channel",
            ]
        );
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "temp-dir" && f.id != "quotas" && f.id != "owner-channel")
                .all(|f| f.estado == EstadoCheck::Pending),
            "{filas:?}"
        );
        assert_eq!(
            por_id(&filas, "owner-channel").estado,
            EstadoCheck::Ready,
            "sin canal la fila es ready opcional, nunca pending: {filas:?}"
        );
        assert_eq!(por_id(&filas, "temp-dir").estado, EstadoCheck::Warning);
        assert_eq!(por_id(&filas, "quotas").estado, EstadoCheck::Warning);
        assert_eq!(codigo_check(&filas), 1);
        assert_eq!(por_id(&filas, "git-repo").bloqueado_por, ["git"]);
        assert!(por_id(&filas, "git-repo")
            .observado
            .contains("blocked by `git`"));
        assert_eq!(por_id(&filas, "git-identity").bloqueado_por, ["git-repo"]);
        assert!(por_id(&filas, "git-identity")
            .observado
            .contains("blocked by `git-repo`"));
        assert_eq!(
            por_id(&filas, "github-remote").bloqueado_por,
            ["git-repo", "gh-session"]
        );
        assert_eq!(por_id(&filas, "gate").bloqueado_por, ["config"]);
        assert_eq!(
            por_id(&filas, "po-session").bloqueado_por,
            ["generated-files"]
        );
        assert_eq!(primer_pendiente(&filas).expect("pending").id, "git");
        // Every row carries actor and an exact fix.
        assert!(
            filas
                .iter()
                .all(|f| !f.arreglo.is_empty() && !f.actor.is_empty()),
            "{filas:?}"
        );
        assert_eq!(por_id(&filas, "gh-session").actor, "human");
        assert!(
            por_id(&filas, "gh-session").arreglo.contains("gh"),
            "{filas:?}"
        );
    }

    #[test]
    fn check_proyecto_completo_todo_ready_y_sale_0() {
        let dir = tempfile::tempdir().expect("tempdir");
        let filas = filas_check(&lectura_check_completa(dir.path()));
        assert!(
            filas.iter().all(|f| f.estado == EstadoCheck::Ready),
            "{filas:?}"
        );
        assert_eq!(codigo_check(&filas), 0);
        assert!(primer_pendiente(&filas).is_none());
        let texto = render_texto_check(dir.path(), &filas);
        assert!(!texto.contains("next step:"), "{texto}");
        let json: serde_json::Value =
            serde_json::from_str(&render_json_check(dir.path(), &filas)).expect("json");
        assert_eq!(json["next_step"], serde_json::Value::Null);
        assert_eq!(
            json["checks"].as_array().expect("checks").len(),
            filas.len()
        );
    }

    /// SETUP-IDENTIDAD-GIT 2: without identity the row is pending,
    /// actor `human`, and its fix shows both `git config --global`
    /// commands with example values — and no other row falls.
    #[test]
    fn check_identidad_git_ausente_pendiente_human_muestra_los_dos_comandos() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.identidad_git = false;
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "git-identity");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert_eq!(fila.actor, "human", "{fila:?}");
        assert!(
            fila.bloqueado_por.is_empty(),
            "git-repo is ready, so nothing blocks it: {fila:?}"
        );
        assert!(
            fila.arreglo.contains("git config --global user.name"),
            "{fila:?}"
        );
        assert!(
            fila.arreglo.contains("git config --global user.email"),
            "{fila:?}"
        );
        assert!(
            fila.arreglo.contains("Your Name") && fila.arreglo.contains("you@example.com"),
            "example values are shown: {fila:?}"
        );
        assert_eq!(codigo_check(&filas), 1);
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "git-identity")
                .all(|f| f.estado == EstadoCheck::Ready),
            "only its row falls: {filas:?}"
        );
        // The fix the row names is the one the upload offer names.
        assert_eq!(fila.arreglo, arreglo_identidad_git());
    }

    /// SETUP-IDENTIDAD-GIT 4: with the identity row pending the
    /// closing offer never asks, never commits and names the fix.
    #[test]
    fn ofrecer_subida_sin_identidad_no_pregunta_no_commitea_y_nombra_el_arreglo() {
        let (_dir, repo, _bare) = repo_para_subida();
        std::fs::write(repo.join("de-setup.txt"), "config\n").expect("archivo de setup");
        let antes = git_ok(&repo, &["rev-parse", "HEAD"]);
        let archivos = vec!["de-setup.txt".to_string()];
        let resultado = ofrecer_subida(&repo, &archivos, true, false, &mut |_: &str| -> String {
            panic!("sin identidad no se pregunta «guardar y subir»")
        });
        assert_eq!(resultado, None);
        assert_eq!(git_ok(&repo, &["rev-parse", "HEAD"]), antes);
        assert!(
            git_ok(&repo, &["status", "--porcelain"]).contains("de-setup.txt"),
            "el archivo queda sin commitear"
        );
        let arreglo = arreglo_identidad_git();
        assert!(
            arreglo.contains("git config --global user.name")
                && arreglo.contains("git config --global user.email"),
            "el arreglo nombrado es el de la fila: {arreglo}"
        );
    }

    /// SETUP-OFRECE-CANAL 3: sin canal la fila `owner-channel` es
    /// `ready` y dice que es opcional con cómo activarlo; con canal
    /// sano, `ready`; con el último envío fallido (o la configuración
    /// ilegible), `warning` con su arreglo. Nunca `pending`: en los
    /// tres casos el código de `--check` no cambia.
    #[test]
    fn check_owner_channel_sin_canal_sano_y_fallido_nunca_pending_ni_cambia_el_codigo() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Sin canal (la lectura completa fabrica ninguno).
        let filas = filas_check(&lectura_check_completa(dir.path()));
        let fila = por_id(&filas, "owner-channel");
        assert_eq!(fila.estado, EstadoCheck::Ready, "{fila:?}");
        assert!(
            fila.observado.contains("optional") && fila.observado.contains("relay canal telegram"),
            "dice que es opcional y cómo activarlo: {fila:?}"
        );
        assert!(
            fila.arreglo.contains("relay canal comando"),
            "el arreglo nombra también el comando propio: {fila:?}"
        );
        assert_eq!(codigo_check(&filas), 0, "{filas:?}");
        // Canal sano.
        let mut sana = lectura_check_completa(dir.path());
        sana.maquina.canal = LecturaCanal {
            activa: true,
            tipo: Some("telegram".to_string()),
            ultimo_envio: Some("2026-12-25 10:00:00".to_string()),
            ultimo_error: None,
            error: None,
        };
        let filas = filas_check(&sana);
        let fila = por_id(&filas, "owner-channel");
        assert_eq!(fila.estado, EstadoCheck::Ready, "{fila:?}");
        assert!(fila.observado.contains("telegram"), "{fila:?}");
        assert_eq!(codigo_check(&filas), 0, "{filas:?}");
        // Último envío fallido: warning con su arreglo, nunca pending.
        sana.maquina.canal.ultimo_error =
            Some("telegram: upstream unavailable (synthetic)".to_string());
        let filas = filas_check(&sana);
        let fila = por_id(&filas, "owner-channel");
        assert_eq!(fila.estado, EstadoCheck::Warning, "{fila:?}");
        assert!(
            fila.observado.contains("last send failed")
                && fila.observado.contains("upstream unavailable"),
            "{fila:?}"
        );
        assert!(
            fila.arreglo.contains("relay canal estado"),
            "el arreglo mira el estado del canal: {fila:?}"
        );
        assert_eq!(codigo_check(&filas), 0, "{filas:?}");
        assert!(primer_pendiente(&filas).is_none(), "{filas:?}");
        // Recién configurado y todavía sin envíos: ready.
        sana.maquina.canal.ultimo_error = None;
        sana.maquina.canal.ultimo_envio = None;
        let filas = filas_check(&sana);
        let fila = por_id(&filas, "owner-channel");
        assert_eq!(fila.estado, EstadoCheck::Ready, "{fila:?}");
        assert!(fila.observado.contains("no send recorded yet"), "{fila:?}");
        assert_eq!(codigo_check(&filas), 0, "{filas:?}");
        // Configuración ilegible: warning, tampoco pending.
        sana.maquina.canal.error = Some("could not read canal.toml (synthetic)".to_string());
        let filas = filas_check(&sana);
        let fila = por_id(&filas, "owner-channel");
        assert_eq!(fila.estado, EstadoCheck::Warning, "{fila:?}");
        assert_eq!(codigo_check(&filas), 0, "{filas:?}");
    }

    /// SETUP-OFRECE-CANAL 1: elegir «nada» — y el Enter vacío, el
    /// defecto — no llama a `relay canal` ni crea `canal.toml`.
    #[test]
    fn ofrecer_canal_nada_por_defecto_no_aplica_ni_crea_canal_toml() {
        for respuesta in ["", "nada"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let casa = dir.path().to_path_buf();
            let respuesta = respuesta.to_string();
            ofrecer_canal(
                true,
                false,
                &mut |_: &str| respuesta.clone(),
                &mut |_args: &[String]| panic!("«nada» o Enter no aplica el canal"),
            );
            assert!(
                !casa.join("canal.toml").exists(),
                "sin elección no hay canal.toml ({respuesta:?})"
            );
        }
        // A quoted argument would be split wrong: nothing is applied.
        ofrecer_canal(
            true,
            false,
            &mut |_: &str| "comando notify --title \"two words\"".to_string(),
            &mut |_args: &[String]| panic!("a quoted command is not applied"),
        );
        // «comando» con la línea de comando vacía: tampoco aplica.
        let dir = tempfile::tempdir().expect("tempdir");
        let mut respuestas = ["comando".to_string(), "  ".to_string()].into_iter();
        ofrecer_canal(
            true,
            false,
            &mut |_: &str| respuestas.next().unwrap_or_default(),
            &mut |_args: &[String]| panic!("comando vacío no aplica el canal"),
        );
        assert!(
            !dir.path().join("canal.toml").exists(),
            "comando vacío no crea canal.toml"
        );
    }

    /// SETUP-OFRECE-CANAL 1+2: sin terminal interactivo (`--yes`
    /// incluido) no pregunta ni configura; y si la máquina ya tiene
    /// canal, tampoco ofrece.
    #[test]
    fn ofrecer_canal_sin_terminal_o_con_canal_no_pregunta_ni_aplica() {
        ofrecer_canal(
            false,
            false,
            &mut |_: &str| panic!("sin terminal no se pregunta por el canal"),
            &mut |_args: &[String]| panic!("sin terminal no se aplica el canal"),
        );
        ofrecer_canal(
            true,
            true,
            &mut |_: &str| panic!("con canal ya configurado no se ofrece"),
            &mut |_args: &[String]| panic!("con canal ya configurado no se aplica"),
        );
    }

    /// SETUP-OFRECE-CANAL 1: elegir «comando» llama a la función de
    /// `relay canal comando` sobre la casa dada y crea su `canal.toml`.
    #[test]
    fn ofrecer_canal_comando_crea_canal_toml_en_la_casa() {
        let dir = tempfile::tempdir().expect("tempdir");
        let casa = dir.path().to_path_buf();
        let mut respuestas = [
            "comando".to_string(),
            "prog-sintetico arg-sintetico".to_string(),
        ]
        .into_iter();
        ofrecer_canal(
            true,
            false,
            &mut |_: &str| respuestas.next().unwrap_or_default(),
            &mut |args: &[String]| super::super::canal::run_en(args, Some(&casa)),
        );
        let texto = std::fs::read_to_string(casa.join("canal.toml")).expect("canal.toml creado");
        assert!(
            texto.contains("prog-sintetico"),
            "el comando elegido quedó configurado: {texto}"
        );
    }

    #[test]
    fn a_typed_separator_is_never_taken_as_the_program() {
        for respuesta in ["comando -- prog arg", "2 prog arg"] {
            let dir = tempfile::tempdir().expect("tempdir");
            ofrecer_canal(
                true,
                false,
                &mut |_: &str| respuesta.to_string(),
                &mut |args: &[String]| super::super::canal::run_en(args, Some(dir.path())),
            );
            let config = relay_config::alarma::leer_en(dir.path()).expect("canal.toml");
            assert_eq!(config.comando, ["prog", "arg"], "{respuesta}");
        }
    }

    /// SETUP-OFRECE-CANAL 1: elegir Telegram llama a la función de
    /// `relay canal telegram` (su lectura oculta de la clave); un
    /// fallo o una cancelación (código distinto de cero) no tumba la
    /// llamada: `ofrecer_canal` vuelve con normalidad y el llamador
    /// descarta el resultado, así que `setup` no cambia.
    #[test]
    fn ofrecer_canal_telegram_llama_a_canal_y_si_falla_setup_sigue() {
        let mut vistos: Vec<Vec<String>> = Vec::new();
        ofrecer_canal(
            true,
            false,
            &mut |_: &str| "telegram".to_string(),
            &mut |args: &[String]| {
                vistos.push(args.to_vec());
                1
            },
        );
        assert_eq!(vistos, [vec!["telegram".to_string()]]);
    }

    /// SESION-PO-SE-DETECTA 3: verificar passes leniently on an empty
    /// registry, but `--check` must not call that a registered PO: with
    /// no `po` row in the gestion, po-session stays pending.
    #[test]
    fn check_sin_supervisor_registrado_deja_po_session_pendiente() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        let sin_po = tempfile::tempdir().expect("gestion sin po");
        std::fs::create_dir_all(sin_po.path().join(".sesiones")).expect("sesiones");
        std::fs::write(
            sin_po.path().join(".sesiones/registro.jsonl"),
            serde_json::json!({"sesion": "ses-dev", "rol": "dev", "hash": "", "harness": "claude"})
                .to_string()
                + "\n",
        )
        .expect("registro");
        lectura.gestion = Ok(sin_po.path().to_path_buf());
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "po-session");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("no supervisor"), "{fila:?}");
        assert!(
            fila.arreglo.contains("relay registrar --rol po"),
            "{fila:?}"
        );
        assert_eq!(codigo_check(&filas), 1);
    }

    /// SUPERVISOR-VIGENTE-UNICO 2: a `po` row registered in the gestion
    /// whose mailbox identidad has no session assigned to leaves
    /// po-session pending (with `relay registrar --rol po` as the fix);
    /// once the mailbox is assigned to that supervisor, the row lists
    /// ready.
    #[test]
    fn check_supervisor_registrado_sin_buzon_asignado_deja_po_session_pendiente() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        let gestion = tempfile::tempdir().expect("gestion con po sin asignar");
        std::fs::create_dir_all(gestion.path().join(".sesiones")).expect("sesiones");
        std::fs::write(
            gestion.path().join(".sesiones/registro.jsonl"),
            serde_json::json!({"sesion": "ses-po-check", "rol": "po", "hash": "", "harness": "claude"})
                .to_string()
                + "\n",
        )
        .expect("registro");
        lectura.gestion = Ok(gestion.path().to_path_buf());
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "po-session");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("no assigned session"), "{fila:?}");
        assert!(fila.observado.contains("PO"), "{fila:?}");
        assert!(
            fila.arreglo.contains("relay registrar --rol po"),
            "{fila:?}"
        );
        assert!(!fila.arreglo.contains("--reemplazar"), "{fila:?}");
        assert_eq!(codigo_check(&filas), 1);
        // After registering (the assignment `registrar` writes), ready.
        std::fs::create_dir_all(gestion.path().join("inbox")).expect("inbox");
        relay_avisos::identidad::asignar_buzon(
            &gestion.path().join("inbox"),
            "PO",
            "ses-po-check",
            None,
            "claude",
            None,
        )
        .expect("asigna el buzón");
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "po-session");
        assert_eq!(fila.estado, EstadoCheck::Ready, "{fila:?}");
    }

    /// SUPERVISOR-VIGENTE-UNICO 3: when another session attends the
    /// supervisor mailbox, the po-session fix is the single replacement
    /// command — `--reemplazar` with that session and the project path —
    /// both when verificar accepts a different registered supervisor
    /// and when it rejects this session for not being registered.
    #[test]
    fn check_buzon_con_otra_sesion_muestra_solo_el_reemplazo_con_la_ruta() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        let gestion = tempfile::tempdir().expect("gestion con otra sesión");
        std::fs::create_dir_all(gestion.path().join(".sesiones")).expect("sesiones");
        std::fs::write(
            gestion.path().join(".sesiones/registro.jsonl"),
            serde_json::json!({"sesion": "ses-po-check", "rol": "po", "hash": "", "harness": "claude"})
                .to_string()
                + "\n",
        )
        .expect("registro");
        std::fs::create_dir_all(gestion.path().join("inbox")).expect("inbox");
        relay_avisos::identidad::asignar_buzon(
            &gestion.path().join("inbox"),
            "PO",
            "ses-otra",
            None,
            "claude",
            None,
        )
        .expect("asigna el buzón a otra");
        lectura.gestion = Ok(gestion.path().to_path_buf());
        let esperado = format!(
            "run `relay registrar --rol po --reemplazar ses-otra {}` from the PO session, \
             then re-run `relay setup --check`",
            relay_core::citar(&dir.path().display().to_string())
        );
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "po-session");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("ses-otra"), "{fila:?}");
        assert_eq!(fila.arreglo, esperado, "{fila:?}");
        lectura.po = Err("sesión no registrada con esta versión de `.agent-relay/`".to_string());
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "po-session");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert_eq!(fila.arreglo, esperado, "{fila:?}");
    }

    #[test]
    fn check_gate_true_solo_marca_su_fila_y_propone_el_deducido() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.config.gate_comandos = vec!["true".to_string()];
        let filas = filas_check(&lectura);
        let gate = por_id(&filas, "gate");
        assert_eq!(gate.estado, EstadoCheck::Pending);
        assert!(gate.observado.contains("proves nothing"), "{gate:?}");
        assert!(gate.arreglo.contains("cargo test"), "{gate:?}");
        assert_eq!(codigo_check(&filas), 1);
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "gate")
                .all(|f| f.estado == EstadoCheck::Ready),
            "{filas:?}"
        );

        let mut sin_deducir = lectura_check_completa(dir.path());
        sin_deducir.config.gate_comandos = vec!["true".to_string()];
        sin_deducir.config.gate_deducido = None;
        let filas = filas_check(&sin_deducir);
        assert!(
            por_id(&filas, "gate")
                .arreglo
                .contains("declare a real gate"),
            "{filas:?}"
        );
    }

    /// The gate row decides on the command list, not on its text:
    /// every form whose commands are all `true` or empty is pending
    /// (`"true"`, `["true"]`, `["true", "true"]`, `["", "true"]`), and
    /// one real command anywhere (`["true", "cargo test"]`) is ready.
    #[test]
    fn check_gate_lista_todos_true_es_pending_y_uno_real_es_ready() {
        let dir = tempfile::tempdir().expect("tempdir");
        for comandos in [
            vec!["true".to_string()],
            vec!["true".to_string(), "true".to_string()],
            vec![String::new(), "true".to_string()],
            vec![" true ".to_string()],
            Vec::new(),
        ] {
            let mut lectura = lectura_check_completa(dir.path());
            lectura.config.gate_comandos = comandos.clone();
            let filas = filas_check(&lectura);
            assert_eq!(
                por_id(&filas, "gate").estado,
                EstadoCheck::Pending,
                "{comandos:?}: {filas:?}"
            );
            assert_eq!(codigo_check(&filas), 1, "{comandos:?}");
        }

        let mut lectura = lectura_check_completa(dir.path());
        lectura.config.gate_comandos = vec!["true".to_string(), "cargo test".to_string()];
        let filas = filas_check(&lectura);
        let gate = por_id(&filas, "gate");
        assert_eq!(gate.estado, EstadoCheck::Ready, "{gate:?}");
        assert!(gate.observado.contains("cargo test"), "{gate:?}");
        assert_eq!(codigo_check(&filas), 0);
    }

    #[test]
    fn check_remoto_ausente_y_config_sin_commit_marca_su_fila() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut sin_remoto = lectura_check_completa(dir.path());
        sin_remoto.remoto = LecturaRemoto::default();
        let filas = filas_check(&sin_remoto);
        assert_eq!(por_id(&filas, "github-remote").estado, EstadoCheck::Pending);
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "github-remote")
                .all(|f| f.estado == EstadoCheck::Ready),
            "{filas:?}"
        );

        let mut sin_commit = lectura_check_completa(dir.path());
        sin_commit.config_commit =
            CommitConfig::Faltan(vec![".agent-relay/ORG.md (not tracked by git)".to_string()]);
        let filas = filas_check(&sin_commit);
        let fila = por_id(&filas, "config-committed");
        assert_eq!(fila.estado, EstadoCheck::Pending);
        assert!(fila.observado.contains(".agent-relay/ORG.md"), "{fila:?}");
        assert!(
            fila.arreglo.contains("git add .agent-relay/proyecto.toml")
                && fila.arreglo.contains(".agent-relay/ORG.md")
                && fila.arreglo.contains("git push origin main"),
            "{fila:?}"
        );
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "config-committed")
                .all(|f| f.estado == EstadoCheck::Ready),
            "{filas:?}"
        );
    }

    /// A git that cannot answer the committed-config probe is a
    /// `warning` carrying its error — never `ready`, never a change
    /// of exit code.
    #[test]
    fn check_config_commit_error_git_es_warning_y_no_cambia_el_codigo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.config_commit = CommitConfig::ErrorGit(
            "`git status --porcelain -- .agent-relay/ORG.md` failed: fatal: not a git repository"
                .to_string(),
        );
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "config-committed");
        assert_eq!(fila.estado, EstadoCheck::Warning, "{fila:?}");
        assert!(
            fila.observado.contains("fatal: not a git repository"),
            "{fila:?}"
        );
        assert_eq!(codigo_check(&filas), 0);
        let texto = render_texto_check(dir.path(), &filas);
        assert!(texto.contains("[warning] config-committed:"), "{texto}");
        assert!(!texto.contains("next step:"), "{texto}");
    }

    /// The probe itself: outside a git repository `git ls-files`
    /// fails, and the verdict is `ErrorGit`, not a clean tree.
    #[test]
    fn verificar_commit_config_sin_repo_es_error_git() {
        let dir = tempfile::tempdir().expect("tempdir");
        let veredicto = verificar_commit_config(dir.path(), &archivos_versionados(dir.path()));
        assert!(
            matches!(veredicto, CommitConfig::ErrorGit(_)),
            "{veredicto:?}"
        );
    }

    #[test]
    fn check_permiso_no_verificable_es_warning_y_no_cambia_el_codigo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.remoto.permiso = None;
        lectura.remoto.error_permiso = Some("network unreachable".to_string());
        let filas = filas_check(&lectura);
        assert_eq!(por_id(&filas, "github-remote").estado, EstadoCheck::Warning);
        assert_eq!(codigo_check(&filas), 0);
        let texto = render_texto_check(dir.path(), &filas);
        assert!(texto.contains("[warning] github-remote:"), "{texto}");
        assert!(!texto.contains("next step:"), "{texto}");
    }

    /// Point 1 (disk): below the configured floor only the disk row
    /// falls, pending, and the exit code follows it.
    #[test]
    fn check_disco_bajo_solo_marca_su_fila() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.maquina.disco_libre_gb = 5.0;
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "disk");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("5.0 GB free"), "{fila:?}");
        assert!(fila.observado.contains("20.0 GB"), "{fila:?}");
        assert!(fila.arreglo.contains("launcher does not start"), "{fila:?}");
        assert_eq!(codigo_check(&filas), 1);
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "disk")
                .all(|f| f.estado == EstadoCheck::Ready),
            "{filas:?}"
        );
    }

    /// Point 2 (temp-dir): in memory is a warning naming the machine
    /// config line (never the project) and never changes the exit
    /// code; where it cannot be told, the row says so and stays ready.
    #[test]
    fn check_tmp_en_memoria_es_warning_y_desconocido_no_advierte() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.maquina.tmp_en_memoria = Some(true);
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "temp-dir");
        assert_eq!(fila.estado, EstadoCheck::Warning, "{fila:?}");
        assert!(fila.observado.contains("in memory (tmpfs)"), "{fila:?}");
        assert!(
            fila.arreglo.contains("tmp_dir = \"/tmp/casa/tmp\"")
                && fila.arreglo.contains("[resources]")
                && fila.arreglo.contains("/tmp/casa/config.toml")
                && !fila.arreglo.contains("proyecto.toml"),
            "{fila:?}"
        );
        assert_eq!(codigo_check(&filas), 0);
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "temp-dir")
                .all(|f| f.estado == EstadoCheck::Ready),
            "{filas:?}"
        );

        let mut lectura = lectura_check_completa(dir.path());
        lectura.maquina.tmp_en_memoria = None;
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "temp-dir");
        assert_eq!(fila.estado, EstadoCheck::Ready, "{fila:?}");
        assert!(fila.observado.contains("cannot be determined"), "{fila:?}");
    }

    /// The mounts parser behind the Linux temp-dir probe: the longest
    /// covering mountpoint decides (`tmpfs` or not).
    #[test]
    fn tmp_en_memoria_en_lee_el_montaje_mas_especifico() {
        let montajes = "sysfs /sys sysfs rw 0 0\n\
                        //server/share /mnt/disk nfs rw 0 0\n\
                        tmpfs /mnt/disk/scratch tmpfs rw 0 0\n";
        assert_eq!(
            tmp_en_memoria_en(Path::new("/mnt/disk/scratch/a/b"), montajes),
            Some(true)
        );
        assert_eq!(
            tmp_en_memoria_en(Path::new("/mnt/disk/otro"), montajes),
            Some(false)
        );
        assert_eq!(tmp_en_memoria_en(Path::new("/otra/ruta"), montajes), None);
    }

    /// Point 3 (quotas): the row shows devs, heavy jobs, cores and RAM;
    /// a warning only when heavy jobs by their threads exceed the
    /// cores, pointing at the machine config.
    #[test]
    fn check_cupos_hilos_sobre_nucleos_es_warning() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.maquina.pesados = 5;
        lectura.maquina.hilos_por_pesado = 4;
        lectura.maquina.nucleos = 8;
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "quotas");
        assert_eq!(fila.estado, EstadoCheck::Warning, "{fila:?}");
        assert!(
            fila.observado.contains("3 devs")
                && fila.observado.contains("5 heavy jobs")
                && fila.observado.contains("8 cores")
                && fila.observado.contains("16.0 GB RAM"),
            "{fila:?}"
        );
        assert!(
            fila.arreglo.contains("heavy_slots") && fila.arreglo.contains("/tmp/casa/config.toml"),
            "{fila:?}"
        );
        assert_eq!(codigo_check(&filas), 0);
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "quotas")
                .all(|f| f.estado == EstadoCheck::Ready),
            "{filas:?}"
        );

        // Exactly at the cores is not over them: ready.
        let mut lectura = lectura_check_completa(dir.path());
        lectura.maquina.pesados = 4;
        lectura.maquina.hilos_por_pesado = 2;
        let filas = filas_check(&lectura);
        assert_eq!(por_id(&filas, "quotas").estado, EstadoCheck::Ready);
    }

    /// Point 4 (motor): not installed, installed but not running, and
    /// running with a stale (or missing) last pass are all pending
    /// with the install command; a recent pass is ready.
    #[test]
    fn check_motor_apagado_o_sin_pasada_reciente_es_pending() {
        let dir = tempfile::tempdir().expect("tempdir");

        let mut sin_instalar = lectura_check_completa(dir.path());
        sin_instalar.maquina.motor.instalado = false;
        sin_instalar.maquina.motor.encendido = false;
        sin_instalar.maquina.motor.ultimo_paso_epoch = None;
        let filas = filas_check(&sin_instalar);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("not installed"), "{fila:?}");
        assert!(fila.arreglo.contains("relay motor instalar"), "{fila:?}");
        assert_eq!(codigo_check(&filas), 1);
        assert!(
            filas
                .iter()
                .filter(|f| f.id != "motor")
                .all(|f| f.estado == EstadoCheck::Ready),
            "{filas:?}"
        );

        let mut apagado = lectura_check_completa(dir.path());
        apagado.maquina.motor.encendido = false;
        let filas = filas_check(&apagado);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("not running"), "{fila:?}");
        assert!(fila.arreglo.contains("relay motor instalar"), "{fila:?}");

        let mut pasada_vieja = lectura_check_completa(dir.path());
        pasada_vieja.maquina.motor.ultimo_paso_epoch = Some(1_700_000_000.0 - 7200.0);
        let filas = filas_check(&pasada_vieja);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("last pass is stale"), "{fila:?}");
        assert!(fila.arreglo.contains("relay motor instalar"), "{fila:?}");

        let mut sin_pasada = lectura_check_completa(dir.path());
        sin_pasada.maquina.motor.ultimo_paso_epoch = None;
        let filas = filas_check(&sin_pasada);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(
            fila.observado.contains("no pass has been recorded"),
            "{fila:?}"
        );
    }

    /// SETUP-LISTA-COMPLETA 3: with no systemd user session the motor
    /// row says so in those words and its fix names the foreground
    /// loop instead of repeating the install command that cannot work.
    #[test]
    fn check_motor_sin_systemd_usuario_lo_dice_y_no_repite_instalar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.maquina.sin_systemd_usuario = true;
        lectura.maquina.motor.instalado = false;
        lectura.maquina.motor.encendido = false;
        // No pass recorded yet: the foreground loop the fix names
        // has not run, so the row stays pending.
        lectura.maquina.motor.ultimo_paso_epoch = None;
        lectura.maquina.arreglo_motor_sin_systemd =
            "run the motor loop in the foreground in a terminal that stays open \
             (for example under tmux or nohup): `relay motor`"
                .to_string();
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(
            fila.observado.contains("no user systemd")
                && fila.observado.contains("sin systemd de usuario"),
            "{fila:?}"
        );
        assert!(!fila.arreglo.contains("instalar"), "{fila:?}");
        assert!(fila.arreglo.contains("`relay motor`"), "{fila:?}");
        assert_eq!(codigo_check(&filas), 1);

        // Ronda 1: with a recent pass (the fixture's, 60 s ago —
        // inside the normal row's threshold) and `motor = true` in
        // the project, the same no-systemd machine is ready: the
        // foreground loop is running, service or not.
        let mut con_pasada = lectura_check_completa(dir.path());
        con_pasada.maquina.sin_systemd_usuario = true;
        con_pasada.maquina.motor.instalado = false;
        con_pasada.maquina.motor.encendido = false;
        let filas = filas_check(&con_pasada);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Ready, "{fila:?}");
        assert!(
            fila.observado.contains("foreground") && fila.observado.contains("last pass"),
            "{fila:?}"
        );
        assert_eq!(codigo_check(&filas), 0);
    }

    /// Ronda 4: no systemd user session, recent pass (the fixture's,
    /// 60 s ago) but `motor = false` in the project: the loop is
    /// already running, so the fix must name the missing switch —
    /// same breakdown as the normal row — not the foreground loop,
    /// and `observado` must not claim an installed service.
    #[test]
    fn check_motor_sin_systemd_pasada_reciente_y_motor_false_es_pending_sin_interruptor() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.maquina.sin_systemd_usuario = true;
        lectura.maquina.motor.instalado = false;
        lectura.maquina.motor.encendido = false;
        lectura.config.motor = Some(false);
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert_eq!(fila.actor, "agent", "{fila:?}");
        assert!(fila.observado.contains("foreground"), "{fila:?}");
        assert!(
            fila.observado.contains(".agent-relay/proyecto.toml"),
            "{fila:?}"
        );
        assert!(fila.observado.contains("motor = false"), "{fila:?}");
        assert!(
            !fila.observado.contains("service installed")
                && !fila.observado.contains("installed and running"),
            "{fila:?}"
        );
        assert!(
            fila.arreglo.contains(".agent-relay/proyecto.toml"),
            "{fila:?}"
        );
        assert!(fila.arreglo.contains("motor = true"), "{fila:?}");
        assert!(
            !fila.arreglo.contains("`relay motor`") && !fila.arreglo.contains("instalar"),
            "{fila:?}"
        );
        assert_eq!(codigo_check(&filas), 1);
    }

    /// Ronda 4: same as above with the `motor` key absent (`None`).
    #[test]
    fn check_motor_sin_systemd_pasada_reciente_y_sin_clave_motor_es_pending_sin_interruptor() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lectura = lectura_check_completa(dir.path());
        lectura.maquina.sin_systemd_usuario = true;
        lectura.maquina.motor.instalado = false;
        lectura.maquina.motor.encendido = false;
        lectura.config.motor = None;
        let filas = filas_check(&lectura);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert_eq!(fila.actor, "agent", "{fila:?}");
        assert!(fila.observado.contains("foreground"), "{fila:?}");
        assert!(
            fila.observado.contains(".agent-relay/proyecto.toml"),
            "{fila:?}"
        );
        assert!(
            fila.observado.contains("`motor = true` is missing"),
            "{fila:?}"
        );
        assert!(
            !fila.observado.contains("service installed")
                && !fila.observado.contains("installed and running"),
            "{fila:?}"
        );
        assert!(
            fila.arreglo.contains(".agent-relay/proyecto.toml"),
            "{fila:?}"
        );
        assert!(fila.arreglo.contains("motor = true"), "{fila:?}");
        assert!(
            !fila.arreglo.contains("`relay motor`") && !fila.arreglo.contains("instalar"),
            "{fila:?}"
        );
        assert_eq!(codigo_check(&filas), 1);
    }

    /// SETUP-ENCIENDE-MOTOR point 2: with a healthy service the
    /// `motor` row is still pending when the project does not
    /// declare `motor = true` (absent or `false`), naming the file
    /// and the line; a failing service is reported first.
    #[test]
    fn check_motor_sano_pero_proyecto_sin_motor_true_es_pending() {
        let dir = tempfile::tempdir().expect("tempdir");

        let mut sin_clave = lectura_check_completa(dir.path());
        sin_clave.config.motor = None;
        let filas = filas_check(&sin_clave);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(
            fila.observado.contains(".agent-relay/proyecto.toml"),
            "{fila:?}"
        );
        assert!(fila.observado.contains("motor = true"), "{fila:?}");
        assert!(
            fila.arreglo.contains(".agent-relay/proyecto.toml"),
            "{fila:?}"
        );
        assert!(fila.arreglo.contains("motor = true"), "{fila:?}");
        assert_eq!(codigo_check(&filas), 1);

        let mut apagado_en_el_proyecto = lectura_check_completa(dir.path());
        apagado_en_el_proyecto.config.motor = Some(false);
        let filas = filas_check(&apagado_en_el_proyecto);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("motor = false"), "{fila:?}");
        assert!(fila.arreglo.contains("motor = true"), "{fila:?}");
        assert!(
            fila.arreglo.contains(".agent-relay/proyecto.toml"),
            "{fila:?}"
        );

        // The service also fails: the service is reported first,
        // with its existing fix, not the project's switch.
        let mut servicio_y_proyecto = lectura_check_completa(dir.path());
        servicio_y_proyecto.config.motor = None;
        servicio_y_proyecto.maquina.motor.instalado = false;
        servicio_y_proyecto.maquina.motor.encendido = false;
        let filas = filas_check(&servicio_y_proyecto);
        let fila = por_id(&filas, "motor");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("not installed"), "{fila:?}");
        assert!(fila.arreglo.contains("relay motor instalar"), "{fila:?}");
    }

    #[test]
    fn check_json_y_texto_muestran_las_mismas_filas() {
        let dir = tempfile::tempdir().expect("tempdir");
        for lectura in [
            lectura_check_completa(dir.path()),
            LecturaCheck {
                requisitos: lectura_vacia(),
                remoto: LecturaRemoto::default(),
                config: LecturaConfigCheck::default(),
                generado: Err("missing".to_string()),
                po: Err("no session detected".to_string()),
                ..lectura_check_completa(dir.path())
            },
        ] {
            let filas = filas_check(&lectura);
            let json: serde_json::Value =
                serde_json::from_str(&render_json_check(dir.path(), &filas)).expect("json");
            let del_json: Vec<(&str, &str)> = json["checks"]
                .as_array()
                .expect("checks")
                .iter()
                .map(|c| {
                    (
                        c["id"].as_str().expect("id"),
                        c["status"].as_str().expect("status"),
                    )
                })
                .collect();
            let texto = render_texto_check(dir.path(), &filas);
            let del_texto: Vec<(String, String)> = texto
                .lines()
                .filter_map(|l| {
                    let resto = l.strip_prefix('[')?;
                    let (estado, resto) = resto.split_once(']')?;
                    let (id, _) = resto.trim().split_once(':')?;
                    Some((id.to_string(), estado.to_string()))
                })
                .collect();
            let del_texto_ref: Vec<(&str, &str)> = del_texto
                .iter()
                .map(|(a, b)| (a.as_str(), b.as_str()))
                .collect();
            assert_eq!(del_json, del_texto_ref, "{texto}");
            // Only the first pending fix is named as next step.
            assert!(texto.matches("next step:").count() <= 1, "{texto}");
            if let Some(primero) = primer_pendiente(&filas) {
                assert!(
                    texto.ends_with(&format!("next step: {}\n", primero.arreglo)),
                    "{texto}"
                );
                assert_eq!(
                    json["next_step"].as_str().expect("next_step"),
                    primero.arreglo
                );
            }
        }
        // `--json` without `--check` is a usage error, never a mutating run.
        assert!(parsear(&["--json".to_string()]).is_err());
        let ok = parsear(&["--check".to_string(), "--json".to_string()]).expect("check json");
        assert!(ok.check && ok.json);
        // `--probar` takes `--json` on its own; `--check` + `--probar` is
        // a usage error (`--probar` runs the check list itself first).
        let ok_probar =
            parsear(&["--probar".to_string(), "--json".to_string()]).expect("probar json");
        assert!(ok_probar.probar && ok_probar.json && !ok_probar.check);
        assert!(parsear(&["--probar".to_string()]).expect("probar").probar);
        assert!(parsear(&["--check".to_string(), "--probar".to_string()]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn check_registro_por_enlace_simb_uno_cuenta_una_vez_dos_es_pending() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("app");
        std::fs::create_dir_all(&real).expect("mkdir app");
        let enlace = dir.path().join("enlace-app");
        std::os::unix::fs::symlink(&real, &enlace).expect("symlink");
        let gestion = dir.path().join("app-gestion");
        let mut una_vez = lectura_check_completa(&real);
        una_vez.gestion = Ok(gestion.clone());
        una_vez.registro = Ok(vec![(
            enlace.to_string_lossy().into_owned(),
            gestion.to_string_lossy().into_owned(),
        )]);
        let filas = filas_check(&una_vez);
        assert_eq!(
            por_id(&filas, "project-registered").estado,
            EstadoCheck::Ready,
            "{filas:?}"
        );

        let mut dos_veces = lectura_check_completa(&real);
        dos_veces.gestion = Ok(gestion.clone());
        dos_veces.registro = Ok(vec![
            (
                enlace.to_string_lossy().into_owned(),
                gestion.to_string_lossy().into_owned(),
            ),
            (
                real.to_string_lossy().into_owned(),
                gestion.to_string_lossy().into_owned(),
            ),
        ]);
        let filas = filas_check(&dos_veces);
        let fila = por_id(&filas, "project-registered");
        assert_eq!(fila.estado, EstadoCheck::Pending, "{fila:?}");
        assert!(fila.observado.contains("registered 2 times"), "{fila:?}");
    }

    #[test]
    fn requisitos_ausentes_nombran_un_arreglo_por_falta() {
        let faltas = requisitos_faltantes(&lectura_vacia());
        let texto = faltas
            .iter()
            .map(|f| format!("{}: {}", f.nombre, f.arreglo))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(texto.contains("git"), "{texto}");
        assert!(texto.contains("git-scm.com"), "{texto}");
        assert!(
            texto.contains("gh auth login") || texto.contains("cli.github.com"),
            "{texto}"
        );
        assert!(texto.contains("supported harness"), "{texto}");
        let sin_sesion = requisitos_faltantes(&LecturaRequisitos {
            gh: EstadoGh::SinSesion,
            hay_git: true,
            es_repositorio: true,
            harness_instalados: vec!["opencode".to_string()],
            ..lectura_vacia()
        });
        assert_eq!(sin_sesion.len(), 1, "{sin_sesion:?}");
        assert!(
            sin_sesion[0].arreglo.contains("gh auth login"),
            "{sin_sesion:?}"
        );
        assert!(requisitos_faltantes(&LecturaRequisitos {
            hay_git: true,
            es_repositorio: true,
            gh: EstadoGh::Ok,
            harness_instalados: vec!["opencode".to_string()],
            ..lectura_vacia()
        })
        .is_empty());
    }

    fn base_vacia() -> BaseRespuestas {
        BaseRespuestas {
            gate: None,
            harness: None,
            harness_a_validar: false,
            modelo: None,
            modelo_declarado: false,
        }
    }

    #[test]
    fn sin_terminal_y_sin_yes_faltan_las_respuestas_no_deducibles() {
        let mut pedir = |_: &str| -> String { String::new() };
        let r = resolver_respuestas(
            &base_vacia(),
            "true",
            &["opencode".to_string()],
            Some("opencode"),
            &["opencode".to_string()],
            false,
            false,
            &mut pedir,
        );
        let faltan = r.expect_err("sin terminal deben faltar");
        // El harness unico se deduce: faltan gate y modelo, no harness.
        assert_eq!(faltan.len(), 2, "{faltan:?}");
        assert!(faltan.iter().any(|f| f.contains("gate")), "{faltan:?}");
        assert!(faltan.iter().any(|f| f.contains("model")), "{faltan:?}");
    }

    #[test]
    fn con_yes_valen_los_defectos() {
        let mut pedir = |_: &str| panic!("con --yes no se pregunta");
        let r = resolver_respuestas(
            &base_vacia(),
            "cargo test",
            &["claude".to_string(), "opencode".to_string()],
            Some("opencode"),
            &["claude".to_string(), "opencode".to_string()],
            true,
            false,
            &mut pedir,
        )
        .expect("yes resuelve");
        assert_eq!(r.gate, "cargo test");
        assert_eq!(r.harness, "opencode");
        assert_eq!(r.modelo, None);
    }

    #[test]
    fn interactivo_acepta_el_defecto_con_vacio_y_la_respuesta_escrita() {
        let mut respuestas =
            vec!["".to_string(), "".to_string(), "mi-modelo".to_string()].into_iter();
        let mut pedir = |_: &str| respuestas.next().unwrap_or_default();
        let r = resolver_respuestas(
            &base_vacia(),
            "true",
            &["claude".to_string(), "opencode".to_string()],
            Some("claude"),
            &["claude".to_string(), "opencode".to_string()],
            false,
            true,
            &mut pedir,
        )
        .expect("interactivo resuelve");
        assert_eq!(r.gate, "true");
        assert_eq!(r.harness, "claude");
        assert_eq!(r.modelo.as_deref(), Some("mi-modelo"));
    }

    #[test]
    fn interactivo_rechaza_un_harness_no_soportado() {
        let mut respuestas = vec!["".to_string(), "inventado".to_string()].into_iter();
        let mut pedir = |_: &str| respuestas.next().unwrap_or_default();
        let r = resolver_respuestas(
            &base_vacia(),
            "true",
            &["claude".to_string(), "opencode".to_string()],
            Some("claude"),
            &["claude".to_string(), "opencode".to_string()],
            false,
            true,
            &mut pedir,
        );
        let faltan = r.expect_err("harness inventado debe fallar");
        assert!(
            faltan.iter().any(|f| f.contains("unknown dev harness")),
            "{faltan:?}"
        );
    }

    #[test]
    fn gate_deducido_sale_del_layout() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(gate_deducido(dir.path()), None);
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\n").expect("cargo");
        assert_eq!(gate_deducido(dir.path()), Some("cargo test"));
    }

    #[test]
    fn config_nueva_minima_y_existente_intacta() {
        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        let respuestas = Respuestas {
            gate: "cargo test".to_string(),
            harness: "opencode".to_string(),
            modelo: Some("m1".to_string()),
        };
        completar_config_minima(
            proyecto,
            &respuestas,
            Some("../app-gestion"),
            &Existente::default(),
        )
        .expect("crea");
        let texto =
            std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("lee");
        assert!(texto.contains("gestion = \"../app-gestion\""), "{texto}");
        assert!(texto.contains("gate = \"cargo test\""), "{texto}");
        assert!(texto.contains("motor = true"), "{texto}");
        assert_eq!(
            relay_config::proyecto::leer(proyecto)
                .expect("la config nueva se lee")
                .motor,
            Some(true),
            "{texto}"
        );
        assert!(texto.contains("[roles.dev]"), "{texto}");
        assert!(texto.contains("harness = \"opencode\""), "{texto}");
        assert!(texto.contains("modelo = \"m1\""), "{texto}");

        let conservada = "skill_min = \"0.10.0\"\ngestion = \"/tmp/otra\"\ngate = \"make check\"\n\
            motor = true\n\n[roles.dev]\nharness = \"claude\"\nmodelo = \"m2\"\n";
        std::fs::write(proyecto.join(".agent-relay/proyecto.toml"), conservada).expect("escribe");
        let existente = Existente {
            gate: Some("make check".to_string()),
            gate_comandos: vec!["make check".to_string()],
            harness_dev: Some("claude".to_string()),
            modelo_dev: Some("m2".to_string()),
            gestion: Some("/tmp/otra".to_string()),
            motor: Some(true),
        };
        let otra = Respuestas {
            gate: "cargo test".to_string(),
            harness: "opencode".to_string(),
            modelo: Some("m1".to_string()),
        };
        completar_config_minima(proyecto, &otra, None, &existente).expect("conserva");
        let texto =
            std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("relee");
        assert_eq!(texto, conservada);
        // Y una segunda pasada sobre la config nueva tampoco la toca.
        let existente2 = leer_existente(proyecto).expect("lee2");
        completar_config_minima(proyecto, &respuestas, Some("../app-gestion"), &existente2)
            .expect("idempotente");
        let texto2 =
            std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("relee2");
        assert_eq!(texto2, conservada);
    }

    /// SETUP-REVISORES points 1-2: a fresh config declares `[revisores]`
    /// with `n = 2` and the two lenses, writes no `decide` (it reads back
    /// as the default `off`), and the comment next to the table says each
    /// review spends model quota and deleting the table turns them off.
    #[test]
    fn config_nueva_declara_dos_revisores_que_solo_opinan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        completar_config_minima(
            proyecto,
            &Respuestas {
                gate: "cargo test".to_string(),
                harness: "opencode".to_string(),
                modelo: None,
            },
            None,
            &Existente::default(),
        )
        .expect("crea");
        let texto =
            std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("lee");
        let comentario =
            "# Cada revisión gasta cupo del modelo; borra esta tabla para apagar los revisores.";
        assert!(texto.contains(comentario), "{texto}");
        assert!(
            texto.find(comentario).expect("comentario") < texto.find("[revisores]").expect("tabla"),
            "{texto}"
        );
        assert!(!texto.contains("decide ="), "{texto}");
        let cfg = relay_config::proyecto::leer(proyecto).expect("la config nueva se lee");
        let rev = cfg.revisores.expect("[revisores] declared");
        assert_eq!(rev.n, 2, "{texto}");
        let dos = vec!["inverso".to_string(), "comportamiento".to_string()];
        assert_eq!(rev.lentes, dos);
        assert_eq!(rev.vigentes(), dos);
        assert_eq!(rev.decide, relay_config::proyecto::Decide::Off);
        assert!(rev.decide.is_off(), "{texto}");
    }

    /// SETUP-REVISORES point 3: with a model given for the dev, the fresh
    /// config declares `[roles.revisor]` with the same harness and model;
    /// without a model there is no `[roles.revisor]`, so the reviewer
    /// falls back to the dev harness and no model.
    #[test]
    fn config_nueva_con_modelo_declara_revisor_como_el_dev_y_sin_modelo_no() {
        let con_modelo = |modelo: Option<&str>| {
            let dir = tempfile::tempdir().expect("tempdir");
            let proyecto = dir.path().to_path_buf();
            completar_config_minima(
                &proyecto,
                &Respuestas {
                    gate: "cargo test".to_string(),
                    harness: "opencode".to_string(),
                    modelo: modelo.map(str::to_string),
                },
                None,
                &Existente::default(),
            )
            .expect("crea");
            let texto =
                std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("lee");
            let cfg = relay_config::proyecto::leer(&proyecto).expect("se lee");
            (dir, texto, cfg)
        };

        let (_dir, texto, cfg) = con_modelo(Some("m1"));
        assert!(texto.contains("[roles.revisor]"), "{texto}");
        let roles = cfg.roles_vigentes();
        assert_eq!(
            relay_config::roles::harness(&roles, "revisor"),
            relay_config::roles::harness(&roles, "dev"),
            "{texto}"
        );
        assert_eq!(
            relay_config::roles::modelo(&roles, "revisor"),
            relay_config::roles::modelo(&roles, "dev"),
            "{texto}"
        );
        assert_eq!(
            relay_config::roles::harness(&roles, "revisor"),
            Some("opencode")
        );
        assert_eq!(relay_config::roles::modelo(&roles, "revisor"), Some("m1"));

        let (_dir, texto, cfg) = con_modelo(None);
        assert!(!texto.contains("[roles.revisor]"), "{texto}");
        let roles = cfg.roles_vigentes();
        assert_eq!(
            relay_config::roles::harness(&roles, "revisor"),
            None,
            "{texto}"
        );
        assert_eq!(
            relay_config::roles::modelo(&roles, "revisor"),
            None,
            "{texto}"
        );
        assert_eq!(
            relay_config::roles::harness(&roles, "dev"),
            Some("opencode"),
            "{texto}"
        );
        assert_eq!(relay_config::roles::modelo(&roles, "dev"), None, "{texto}");
    }

    /// SETUP-REVISORES points 4-5: only a config setup just created gets
    /// the one-line reviewers notice; an existing config without
    /// `[revisores]` stays byte for byte, with no table added.
    #[test]
    fn aviso_de_revisores_solo_en_config_nueva_y_existente_queda_intacta() {
        let aviso = aviso_revisores_nuevos(true).expect("una config nueva avisa");
        assert!(aviso.contains("reviewers on"), "{aviso}");
        assert!(aviso.contains("spends model quota"), "{aviso}");
        assert!(aviso.contains("[revisores]"), "{aviso}");
        assert_eq!(aviso_revisores_nuevos(false), None);

        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        let ruta = proyecto.join(".agent-relay/proyecto.toml");
        std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("mkdir");
        let conservada = "skill_min = \"0.10.0\"\ngestion = \"/tmp/otra\"\ngate = \"make check\"\n\
            motor = true\n\n[roles.dev]\nharness = \"claude\"\nmodelo = \"m2\"\n";
        std::fs::write(&ruta, conservada).expect("escribe");
        let existente = leer_existente(proyecto).expect("lee");
        completar_config_minima(
            proyecto,
            &Respuestas {
                gate: "cargo test".to_string(),
                harness: "opencode".to_string(),
                modelo: Some("m1".to_string()),
            },
            None,
            &existente,
        )
        .expect("conserva");
        let texto = std::fs::read_to_string(&ruta).expect("relee");
        assert_eq!(texto, conservada);
        assert!(!texto.contains("[revisores]"), "{texto}");
    }

    /// SETUP-ENCIENDE-MOTOR point 1: a fresh config is born with
    /// `motor = true`; in an existing file an undeclared `motor` is
    /// added as a root key leaving every other line as it was; a
    /// written `motor = false` is respected untouched, and a
    /// written `motor = true` is not duplicated.
    #[test]
    fn config_existente_agrega_motor_solo_si_falta_y_respeta_false() {
        // A brand-new project: the created config already declares it.
        let dir_nuevo = tempfile::tempdir().expect("tempdir");
        completar_config_minima(
            dir_nuevo.path(),
            &Respuestas {
                gate: "cargo test".to_string(),
                harness: "opencode".to_string(),
                modelo: None,
            },
            None,
            &Existente::default(),
        )
        .expect("crea la config nueva");
        assert_eq!(
            relay_config::proyecto::leer(dir_nuevo.path())
                .expect("se lee la nueva")
                .motor,
            Some(true)
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        let ruta = proyecto.join(".agent-relay/proyecto.toml");
        std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("mkdir");
        let respuestas = Respuestas {
            gate: "make check".to_string(),
            harness: "claude".to_string(),
            modelo: None,
        };
        let completa = |texto: &str, esperado: &str| {
            std::fs::write(&ruta, texto).expect("escribe");
            let existente = leer_existente(proyecto).expect("lee");
            completar_config_minima(proyecto, &respuestas, None, &existente).expect("completa");
            let resultado = std::fs::read_to_string(&ruta).expect("relee");
            assert_eq!(resultado, esperado);
            resultado
        };

        let sin_clave = "gate = \"make check\"\n\n[roles.dev]\nharness = \"claude\"\n";
        let resultado = completa(
            sin_clave,
            "gate = \"make check\"\n\nmotor = true\n[roles.dev]\nharness = \"claude\"\n",
        );
        // Every other line stays exactly as it was, in order.
        let sin_motor: Vec<&str> = resultado.lines().filter(|l| *l != "motor = true").collect();
        assert_eq!(
            sin_motor,
            sin_clave.lines().collect::<Vec<_>>(),
            "{resultado}"
        );
        assert_eq!(
            relay_config::proyecto::leer(proyecto)
                .expect("se lee")
                .motor,
            Some(true)
        );

        let con_false =
            "gate = \"make check\"\nmotor = false\n\n[roles.dev]\nharness = \"claude\"\n";
        assert_eq!(completa(con_false, con_false), con_false);

        let con_true = "gate = \"make check\"\nmotor = true\n\n[roles.dev]\nharness = \"claude\"\n";
        let resultado = completa(con_true, con_true);
        assert_eq!(resultado.matches("motor = true").count(), 1, "{resultado}");
    }

    struct Vars(std::collections::HashMap<String, String>);

    impl Entorno for Vars {
        fn var(&self, nombre: &str) -> Option<String> {
            self.0.get(nombre).cloned()
        }
    }

    fn vars_sin_env() -> Vars {
        Vars(std::collections::HashMap::new())
    }

    #[test]
    fn arreglo_motor_sin_sesion_con_casa_es_arranque_para_el_motor() {
        let casa = Path::new("/tmp/casa-ejemplo");
        let con_casa =
            parsear(&["--casa".to_string(), "/tmp/casa-ejemplo".to_string()]).expect("flag casa");
        let texto = arreglo_motor_sin_sesion(casa, &con_casa);
        let comando = texto.split('`').nth(1).expect("comando entre backticks");
        let args: Vec<&str> = comando.split_whitespace().collect();
        assert_eq!(args[0], "relay", "{comando}");
        assert_eq!(args[1], "motor", "{comando}");
        assert_eq!(
            crate::motor::destino(args.get(2).copied()),
            crate::motor::Destino::Correr,
            "{comando}"
        );
        assert_eq!(comando, "relay motor run --casa /tmp/casa-ejemplo");
    }

    #[test]
    fn arreglo_motor_sin_sesion_sin_casa_sigue_diciendo_relay_motor() {
        let sin_casa = parsear(&[]).expect("sin flag");
        let texto = arreglo_motor_sin_sesion(Path::new("/tmp/casa-ejemplo"), &sin_casa);
        assert_eq!(
            texto,
            "run the motor loop in the foreground in a terminal that stays open \
             (for example under tmux or nohup): `relay motor`"
        );
        let comando = texto.split('`').nth(1).expect("comando entre backticks");
        let args: Vec<&str> = comando.split_whitespace().collect();
        assert_eq!(
            crate::motor::destino(args.get(2).copied()),
            crate::motor::Destino::Correr,
            "{comando}"
        );
    }

    /// Shell-like split of a suggested command: single quotes group,
    /// a backslash outside them escapes the next char.
    fn tokens_shell(comando: &str) -> Vec<String> {
        let mut tokens: Vec<String> = Vec::new();
        let mut actual = String::new();
        let mut en_comillas = false;
        let mut escapado = false;
        let mut hay_token = false;
        for c in comando.chars() {
            if escapado {
                actual.push(c);
                escapado = false;
                hay_token = true;
                continue;
            }
            if en_comillas {
                if c == '\'' {
                    en_comillas = false;
                } else {
                    actual.push(c);
                }
                hay_token = true;
                continue;
            }
            match c {
                '\\' => escapado = true,
                '\'' => {
                    en_comillas = true;
                    hay_token = true;
                }
                c if c.is_whitespace() => {
                    if hay_token {
                        tokens.push(std::mem::take(&mut actual));
                        hay_token = false;
                    }
                }
                _ => {
                    actual.push(c);
                    hay_token = true;
                }
            }
        }
        if hay_token {
            tokens.push(actual);
        }
        tokens
    }

    fn comandos_entre_backticks(texto: &str) -> Vec<&str> {
        texto.split('`').skip(1).step_by(2).collect()
    }

    #[test]
    fn comandos_sugeridos_citan_la_ruta_con_espacio_y_apostrofo() {
        let sintetico = "/tmp/proyecto de D'Paolo/app viaje";
        let dir = tempfile::tempdir().expect("tempdir");
        let base = |dir: &Path| {
            let mut lectura = lectura_check_completa(dir);
            lectura.proyecto = PathBuf::from(sintetico);
            lectura
        };
        let assert_token = |fila: &FilaCheck, buscado: &str| {
            let comandos = comandos_entre_backticks(&fila.arreglo);
            assert!(
                comandos
                    .iter()
                    .any(|comando| { tokens_shell(comando).iter().any(|t| t == buscado) }),
                "ningun comando entre backticks contiene {buscado:?} como token: {:?} en {:?}",
                comandos,
                fila.arreglo
            );
        };

        // config ausente: `relay setup <proyecto>`
        let mut lectura = base(dir.path());
        lectura.config = LecturaConfigCheck::default();
        let filas = filas_check(&lectura);
        assert_token(por_id(&filas, "config"), sintetico);

        // generados desactualizados: `relay generar <proyecto>`
        let mut lectura = base(dir.path());
        lectura.generado = Err("missing README.md".to_string());
        let filas = filas_check(&lectura);
        assert_token(por_id(&filas, "generated-files"), sintetico);

        // install que no pudo correr: `relay install <proyecto> --check`
        let mut lectura = base(dir.path());
        lectura.install = Err("sin skill".to_string());
        let filas = filas_check(&lectura);
        assert_token(por_id(&filas, "install-entries"), sintetico);

        // proyecto sin registrar: `relay setup <proyecto>`
        let mut lectura = base(dir.path());
        lectura.registro = Ok(Vec::new());
        let filas = filas_check(&lectura);
        assert_token(por_id(&filas, "project-registered"), sintetico);

        // sin commitear: `git add <cada archivo>` cita cada ruta
        let mut lectura = base(dir.path());
        lectura.archivos_versionados = vec!["archivo de prueba.txt".to_string()];
        lectura.config_commit = CommitConfig::Faltan(vec![
            "archivo de prueba.txt (not tracked by git)".to_string(),
        ]);
        let filas = filas_check(&lectura);
        assert_token(por_id(&filas, "config-committed"), "archivo de prueba.txt");

        // Fuera de un comando la ruta queda sin citar.
        let fila = por_id(&filas, "config-committed");
        assert!(
            fila.arreglo.starts_with(&format!("in {sintetico}:")),
            "fuera del comando la ruta va tal cual: {:?}",
            fila.arreglo
        );

        // En una ruta simple el texto no cambia.
        let mut lectura = base(dir.path());
        lectura.proyecto = PathBuf::from("/tmp/proyecto-simple");
        lectura.config = LecturaConfigCheck::default();
        let filas = filas_check(&lectura);
        assert!(
            por_id(&filas, "config")
                .arreglo
                .contains("`relay setup /tmp/proyecto-simple`"),
            "{:?}",
            por_id(&filas, "config").arreglo
        );
    }

    #[test]
    fn casa_maquina_usa_flag_env_o_home_en_ese_orden() {
        let mut tabla = std::collections::HashMap::new();
        tabla.insert("AGENT_RELAY_DIR".to_string(), "/tmp/env-casa".to_string());
        tabla.insert("HOME".to_string(), "/tmp/home".to_string());
        let vars = Vars(tabla);
        let con_flag =
            parsear(&["--casa".to_string(), "/tmp/flag-casa".to_string()]).expect("flag casa");
        assert_eq!(
            casa_maquina(&con_flag, &vars),
            PathBuf::from("/tmp/flag-casa")
        );
        let sin_flag = parsear(&[]).expect("sin flag");
        assert_eq!(
            casa_maquina(&sin_flag, &vars),
            PathBuf::from("/tmp/env-casa"),
            "con solo el alias legacy, la casa es la de siempre"
        );
        let mut ambas = std::collections::HashMap::new();
        ambas.insert(
            "AGENT_RELAY_CASA".to_string(),
            "/tmp/casa-canonica".to_string(),
        );
        ambas.insert("AGENT_RELAY_DIR".to_string(), "/tmp/env-casa".to_string());
        ambas.insert("HOME".to_string(), "/tmp/home".to_string());
        assert_eq!(
            casa_maquina(&sin_flag, &Vars(ambas)),
            PathBuf::from("/tmp/casa-canonica"),
            "con ambas variables manda AGENT_RELAY_CASA"
        );
        let mut solo_home = std::collections::HashMap::new();
        solo_home.insert("HOME".to_string(), "/tmp/home".to_string());
        assert_eq!(
            casa_maquina(&sin_flag, &Vars(solo_home)),
            PathBuf::from("/tmp/home").join(".agent-relay")
        );
        assert_eq!(
            casa_maquina(&sin_flag, &vars_sin_env()),
            PathBuf::from(".agent-relay")
        );
    }

    #[test]
    fn limites_probe_rechazan_infinitos_enormes_y_no_positivos() {
        let con = |valor: &str| {
            let mut tabla = std::collections::HashMap::new();
            tabla.insert(
                "AGENT_RELAY_PROBAR_TIMEOUT_S".to_string(),
                valor.to_string(),
            );
            Vars(tabla)
        };
        // An infinite or enormous bound would panic
        // `Duration::from_secs_f64` downstream: the default rules.
        for absurdo in ["inf", "1e300", "3601", "0", "-5", "abc"] {
            assert_eq!(
                limite_modelo(&con(absurdo)),
                PROBAR_MODELO_LIMITE_S,
                "{absurdo}"
            );
        }
        assert_eq!(limite_modelo(&con("3600")), 3600.0);
        assert_eq!(limite_modelo(&con("0.5")), 0.5);
        // The notice wait reads its own override with the same guard.
        let mut tabla = std::collections::HashMap::new();
        tabla.insert(
            "AGENT_RELAY_PROBAR_AVISO_ESPERA_S".to_string(),
            "inf".to_string(),
        );
        assert_eq!(
            espera_aviso_visto(&Vars(tabla)),
            std::time::Duration::from_secs_f64(PROBAR_AVISO_ESPERA_S)
        );
    }

    #[test]
    fn gestion_flag_sin_declarar_devuelve_la_clave_a_escribir() {
        let proyecto = Path::new("/tmp/raiz/app");
        let (destino, clave) = resolver_gestion(
            proyecto,
            &vars_sin_env(),
            Some("../mi-gestion"),
            &Existente::default(),
        )
        .expect("sin declarada no hay conflicto");
        assert_eq!(destino, Path::new("/tmp/raiz/app/../mi-gestion"));
        assert_eq!(clave.as_deref(), Some("../mi-gestion"));
    }

    /// PUE-5: a blank `AGENT_RELAY_GESTION` does not hide `GESTION`, so
    /// setup registers the same gestion every other command resolves.
    #[test]
    fn a_blank_gestion_variable_does_not_hide_the_other() {
        let env = Vars(std::collections::HashMap::from([
            ("AGENT_RELAY_GESTION".to_string(), " ".to_string()),
            ("GESTION".to_string(), "/tmp/raiz/corta".to_string()),
        ]));
        let existente = Existente {
            gestion: Some("/tmp/raiz/declarada".to_string()),
            ..Existente::default()
        };
        let (destino, clave) = resolver_gestion(Path::new("/tmp/raiz/app"), &env, None, &existente)
            .expect("no conflict");
        assert_eq!(destino, Path::new("/tmp/raiz/corta"));
        assert_eq!(clave, None);
    }

    #[test]
    fn gestion_flag_en_conflicto_nombra_ambas_y_rechaza() {
        let proyecto = Path::new("/tmp/raiz/app");
        let existente = Existente {
            gestion: Some("/tmp/raiz/otra".to_string()),
            ..Existente::default()
        };
        let motivo = resolver_gestion(
            proyecto,
            &vars_sin_env(),
            Some("/tmp/raiz/nueva"),
            &existente,
        )
        .expect_err("declarada otra gestion debe rechazar");
        assert!(motivo.contains("/tmp/raiz/nueva"), "{motivo}");
        assert!(motivo.contains("/tmp/raiz/otra"), "{motivo}");
    }

    #[test]
    fn gestion_flag_igual_a_la_declarada_no_reescribe() {
        let proyecto = Path::new("/tmp/raiz/app");
        let existente = Existente {
            gestion: Some("../mi-gestion".to_string()),
            ..Existente::default()
        };
        let (destino, clave) = resolver_gestion(
            proyecto,
            &vars_sin_env(),
            Some("/tmp/raiz/mi-gestion"),
            &existente,
        )
        .expect("la misma carpeta declarada no conflicta");
        assert_eq!(destino, Path::new("/tmp/raiz/mi-gestion"));
        assert_eq!(clave, None);
    }

    #[test]
    fn opcion_en_conflicto_harness_distinto_no_toca_el_archivo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("mkdir");
        let ruta = proyecto.join(".agent-relay/proyecto.toml");
        let original =
            "gate = \"make check-uno\"\n\n[roles.dev]\nharness = \"harness-alfa\"\nmodelo = \"modelo-uno\"\n";
        std::fs::write(&ruta, original).expect("escribe");
        let existente = leer_existente(proyecto).expect("lee");
        let opciones =
            parsear(&["--harness".to_string(), "harness-beta".to_string()]).expect("flag");
        let conflictos = opciones_en_conflicto(&opciones, &existente, proyecto);
        assert_eq!(conflictos.len(), 1, "{conflictos:?}");
        let motivo = &conflictos[0];
        assert!(motivo.contains("--harness"), "{motivo}");
        assert!(motivo.contains("harness-beta"), "{motivo}");
        assert!(motivo.contains("harness-alfa"), "{motivo}");
        assert!(motivo.contains("proyecto.toml"), "{motivo}");
        assert!(motivo.contains("[roles.dev]"), "{motivo}");
        assert_eq!(
            std::fs::read_to_string(&ruta).expect("relee"),
            original,
            "nada se escribio"
        );
    }

    #[test]
    fn opcion_en_conflicto_modelo_y_gate_distintos() {
        let proyecto = Path::new("/tmp/raiz/app");
        let existente = Existente {
            gate: Some("make check-uno".to_string()),
            gate_comandos: vec!["make check-uno".to_string()],
            harness_dev: Some("harness-alfa".to_string()),
            modelo_dev: Some("modelo-uno".to_string()),
            gestion: None,
            motor: None,
        };
        let opciones = parsear(&["--modelo".to_string(), "modelo-dos".to_string()]).expect("flag");
        let conflictos = opciones_en_conflicto(&opciones, &existente, proyecto);
        assert_eq!(conflictos.len(), 1, "{conflictos:?}");
        let motivo = &conflictos[0];
        assert!(motivo.contains("--modelo"), "{motivo}");
        assert!(motivo.contains("modelo-dos"), "{motivo}");
        assert!(motivo.contains("modelo-uno"), "{motivo}");
        assert!(motivo.contains("proyecto.toml"), "{motivo}");
        assert!(motivo.contains("[roles.dev]"), "{motivo}");

        let opciones =
            parsear(&["--gate".to_string(), "make check-dos".to_string()]).expect("flag");
        let conflictos = opciones_en_conflicto(&opciones, &existente, proyecto);
        assert_eq!(conflictos.len(), 1, "{conflictos:?}");
        let motivo = &conflictos[0];
        assert!(motivo.contains("--gate"), "{motivo}");
        assert!(motivo.contains("make check-dos"), "{motivo}");
        assert!(motivo.contains("make check-uno"), "{motivo}");
        assert!(motivo.contains("proyecto.toml"), "{motivo}");
        assert!(motivo.contains("`gate`"), "{motivo}");

        // `--modelo ""` declara sin modelo: contradice un modelo declarado.
        let opciones = parsear(&["--modelo".to_string(), "".to_string()]).expect("flag");
        let conflictos = opciones_en_conflicto(&opciones, &existente, proyecto);
        assert_eq!(conflictos.len(), 1, "{conflictos:?}");
        assert!(conflictos[0].contains("modelo-uno"), "{}", conflictos[0]);
    }

    #[test]
    fn opcion_en_conflicto_varios_se_nombran_juntos() {
        let proyecto = Path::new("/tmp/raiz/app");
        let existente = Existente {
            gate: Some("make check-uno".to_string()),
            gate_comandos: vec!["make check-uno".to_string()],
            harness_dev: Some("harness-alfa".to_string()),
            modelo_dev: Some("modelo-uno".to_string()),
            gestion: None,
            motor: None,
        };
        let opciones = parsear(&[
            "--harness".to_string(),
            "harness-beta".to_string(),
            "--modelo".to_string(),
            "modelo-dos".to_string(),
            "--gate".to_string(),
            "make check-dos".to_string(),
        ])
        .expect("flags");
        let conflictos = opciones_en_conflicto(&opciones, &existente, proyecto);
        assert_eq!(conflictos.len(), 3, "{conflictos:?}");
        let todos = conflictos.join("\n");
        for nombrado in [
            "--harness",
            "harness-beta",
            "harness-alfa",
            "--modelo",
            "modelo-dos",
            "modelo-uno",
            "--gate",
            "make check-dos",
            "make check-uno",
        ] {
            assert!(todos.contains(nombrado), "{todos}");
        }
    }

    #[test]
    fn opcion_en_conflicto_igual_o_ausente_no_conflicta() {
        let proyecto = Path::new("/tmp/raiz/app");
        let existente = Existente {
            gate: Some("make check-uno".to_string()),
            gate_comandos: vec!["make check-uno".to_string()],
            harness_dev: Some("harness-alfa".to_string()),
            modelo_dev: Some("modelo-uno".to_string()),
            gestion: None,
            motor: None,
        };
        let iguales = parsear(&[
            "--gate".to_string(),
            "make check-uno".to_string(),
            "--harness".to_string(),
            "harness-alfa".to_string(),
            "--modelo".to_string(),
            "modelo-uno".to_string(),
        ])
        .expect("flags iguales");
        assert!(
            opciones_en_conflicto(&iguales, &existente, proyecto).is_empty(),
            "un valor igual al declarado no conflicta"
        );
        // Una gate declarada como lista de un comando es ese comando.
        let en_lista = Existente {
            gate: Some("[\"make check-uno\"]".to_string()),
            gate_comandos: vec!["make check-uno".to_string()],
            ..Existente::default()
        };
        let flag_gate =
            parsear(&["--gate".to_string(), "make check-uno".to_string()]).expect("flag");
        assert!(
            opciones_en_conflicto(&flag_gate, &en_lista, proyecto).is_empty(),
            "la lista de un comando es el mismo valor"
        );
        // Sin clave declarada, el flag rellena como hoy.
        let flags = parsear(&[
            "--gate".to_string(),
            "make check-dos".to_string(),
            "--harness".to_string(),
            "harness-beta".to_string(),
            "--modelo".to_string(),
            "modelo-dos".to_string(),
        ])
        .expect("flags");
        assert!(
            opciones_en_conflicto(&flags, &Existente::default(), proyecto).is_empty(),
            "sin clave declarada no hay conflicto"
        );
        let sin_modelo = parsear(&["--modelo".to_string(), "".to_string()]).expect("flag");
        assert!(
            opciones_en_conflicto(&sin_modelo, &Existente::default(), proyecto).is_empty(),
            "`--modelo \"\"` sin modelo declarado no conflicta"
        );
    }

    #[test]
    fn cabecera_con_comentario_no_duplica_la_tabla_del_rol() {
        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("mkdir");
        let original =
            "gate = \"make check\"\n\n[roles.dev] # nota del equipo\nharness = \"claude\"\n";
        std::fs::write(proyecto.join(".agent-relay/proyecto.toml"), original).expect("escribe");
        let existente = Existente {
            gate: Some("make check".to_string()),
            gate_comandos: vec!["make check".to_string()],
            harness_dev: Some("claude".to_string()),
            modelo_dev: None,
            gestion: None,
            motor: None,
        };
        let respuestas = Respuestas {
            gate: "make check".to_string(),
            harness: "claude".to_string(),
            modelo: Some("m1".to_string()),
        };
        completar_config_minima(proyecto, &respuestas, None, &existente)
            .expect("completa bajo la cabecera comentada");
        let texto =
            std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("relee");
        assert_eq!(texto.matches("[roles.dev]").count(), 1, "{texto}");
        assert!(texto.contains("# nota del equipo"), "{texto}");
        assert!(texto.contains("modelo = \"m1\""), "{texto}");
        relay_config::proyecto::leer(proyecto).expect("la config resultante se lee");
    }

    #[test]
    fn resultado_invalido_no_se_escribe_y_nombra_la_clave_a_mano() {
        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("mkdir");
        // El rol existe como tabla inline vacia: anexar `[roles.dev]`
        // duplicaria la tabla y dejaria el TOML invalido.
        let original = "roles = { dev = {} }\ngate = \"make check\"\n";
        std::fs::write(proyecto.join(".agent-relay/proyecto.toml"), original).expect("escribe");
        let existente = leer_existente(proyecto).expect("lee");
        let respuestas = Respuestas {
            gate: "cargo test".to_string(),
            harness: "opencode".to_string(),
            modelo: Some("m1".to_string()),
        };
        let motivo = completar_config_minima(proyecto, &respuestas, None, &existente)
            .expect_err("el resultado duplicaria la tabla");
        assert!(motivo.contains("add manually"), "{motivo}");
        assert!(motivo.contains("harness"), "{motivo}");
        let texto =
            std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("relee");
        assert_eq!(texto, original, "nada se escribio");
    }

    #[test]
    fn modelo_vacio_declara_sin_modelo_y_no_escribe_la_clave() {
        let v = |xs: &[&str]| xs.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        for args in [v(&["--modelo", ""]), v(&["--modelo="])] {
            let opciones = parsear(&args).expect("modelo vacio declara sin modelo");
            assert_eq!(opciones.modelo, None, "{args:?}");
            assert!(opciones.modelo_declarado, "{args:?}");
            let dir = tempfile::tempdir().expect("tempdir");
            let proyecto = dir.path();
            completar_config_minima(
                proyecto,
                &Respuestas {
                    gate: "cargo test".to_string(),
                    harness: "opencode".to_string(),
                    modelo: opciones.modelo.clone(),
                },
                None,
                &Existente::default(),
            )
            .expect("crea sin modelo");
            let texto =
                std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("lee");
            assert!(!texto.contains("modelo ="), "{texto}");
        }
        for args in [
            v(&["--gate", ""]),
            v(&["--harness", ""]),
            v(&["--gestion", ""]),
            v(&["--casa", ""]),
            v(&["--adapters-dir", ""]),
            v(&["--gate="]),
        ] {
            assert!(
                parsear(&args).is_err(),
                "vacio debe ser error de uso: {args:?}"
            );
        }
    }

    #[test]
    fn a_blank_root_value_is_named_and_nothing_is_written() {
        for (original, nombra) in [
            (
                "gate = \"\"\n\n[roles.dev]\nharness = \"opencode\"\n",
                "gate = \"cargo test\"",
            ),
            (
                "gestion = \"  \"\ngate = \"make\"\n",
                "gestion = \"../app-gestion\"",
            ),
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let proyecto = dir.path();
            let ruta = proyecto.join(".agent-relay/proyecto.toml");
            std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("mkdir");
            std::fs::write(&ruta, original).expect("write");
            let existente = leer_existente(proyecto).expect("reads");
            let respuestas = Respuestas {
                gate: "cargo test".to_string(),
                harness: "opencode".to_string(),
                modelo: None,
            };
            let gestion = nombra.starts_with("gestion").then_some("../app-gestion");
            let motivo = completar_config_minima(proyecto, &respuestas, gestion, &existente)
                .expect_err("a blank value is not an answer");
            assert!(motivo.contains(nombra), "{motivo}");
            assert_eq!(std::fs::read_to_string(&ruta).expect("reads"), original);
        }
    }

    #[test]
    fn inline_con_solo_modelo_errora_por_harness_sin_escribir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("mkdir");
        let original = "roles = { dev = { modelo = \"m\" } }\ngate = \"make check\"\n";
        std::fs::write(proyecto.join(".agent-relay/proyecto.toml"), original).expect("escribe");
        let existente = leer_existente(proyecto).expect("lee");
        assert_eq!(existente.harness_dev, None);
        assert_eq!(existente.modelo_dev.as_deref(), Some("m"));
        let respuestas = Respuestas {
            gate: "cargo test".to_string(),
            harness: "opencode".to_string(),
            modelo: Some("m1".to_string()),
        };
        let motivo = completar_config_minima(proyecto, &respuestas, None, &existente)
            .expect_err("sin cabecera la clave que falta no se puede insertar");
        assert!(motivo.contains("harness"), "{motivo}");
        assert!(motivo.contains("add manually"), "{motivo}");
        let texto =
            std::fs::read_to_string(proyecto.join(".agent-relay/proyecto.toml")).expect("relee");
        assert_eq!(texto, original, "nada se escribio");
    }

    #[test]
    fn primer_arreglo_verificar_segun_la_causa() {
        let registro = primer_arreglo_verificar(
            "sesión no registrada con esta versión de `.agent-relay/`: regístrate",
        );
        assert!(registro.contains("relay registrar --rol po"), "{registro}");
        let sin_sesion =
            primer_arreglo_verificar("no session detected (declare AGENT_RELAY_SESION)");
        assert!(
            sin_sesion.contains("relay registrar --rol po"),
            "{sin_sesion}"
        );
        let skill = "skill 0.0.0 is older than skill_min 99.0.0: update with `relay update`";
        let otro = primer_arreglo_verificar(skill);
        assert!(otro.contains("named above"), "{otro}");
        assert!(otro.contains(skill), "{otro}");
        assert!(!otro.starts_with("run `relay registrar"), "{otro}");
    }

    #[test]
    fn lista_para_commit_solo_trae_lo_nuevo_de_esta_corrida() {
        let antes = vec!["?? previo.txt".to_string()];
        let despues = vec![
            "?? previo.txt".to_string(),
            "?? .agent-relay/proyecto.toml".to_string(),
            " M AGENTS.md".to_string(),
        ];
        assert_eq!(
            lista_para_commit(&antes, &despues),
            (
                vec![
                    ".agent-relay/proyecto.toml".to_string(),
                    "AGENTS.md".to_string()
                ],
                Vec::new()
            )
        );
        // A file already changed before setup («M  README.md» staged by
        // the person, edited further by setup to «MM README.md») is not
        // a clean file of this run: it is named apart, never committed
        // automatically.
        let antes = vec!["M  README.md".to_string()];
        let despues = vec![
            "MM README.md".to_string(),
            "?? .agent-relay/proyecto.toml".to_string(),
        ];
        assert_eq!(
            lista_para_commit(&antes, &despues),
            (
                vec![".agent-relay/proyecto.toml".to_string()],
                vec!["README.md".to_string()]
            )
        );
    }

    #[test]
    fn probar_gate_corre_el_instalar_de_estado() {
        // La prueba del gate usa el `state` de `pasos_y_entorno` (como
        // `deliver`): con `[estado].instalar` declarado y la clave del
        // checkout distinta de la del árbol, el instalar corre antes
        // de la fase y la fase que lo exige pasa. Con el estado vacío
        // la fase iría en rojo falso.
        let config = "gate = [\"test -f instalado.txt\"]\n\
                      [estado]\nclave = [\"lock.txt\"]\n\
                      instalar = \"printf x > instalado.txt\"\n";
        let repo = relay_core::testkit::repo::Repo::with(
            relay_core::testkit::repo::Builder::new()
                .config(config)
                .file("lock.txt", "committed\n"),
        )
        .expect("repo");
        let proyecto = repo.app().to_path_buf();
        // La clave del checkout difiere de la del árbol probado.
        std::fs::write(proyecto.join("lock.txt"), "checkout\n").expect("lock checkout");
        let gestion = repo.base().join("gestion");
        std::fs::create_dir_all(&gestion).expect("gestion");
        let existente = Existente {
            gate_comandos: vec!["test -f instalado.txt".to_string()],
            ..Existente::default()
        };
        // Injected: the unit test never reads the host disk (it went red
        // on the gate machine at 18.2 GB free < the 20 GB floor).
        let fila = probar_gate(
            &proyecto,
            &gestion,
            &existente,
            relay_gate::tree::Disco::Fija {
                libre_gb: f64::INFINITY,
                min_gb: 0.0,
            },
        );
        assert!(
            matches!(fila.estado, EstadoCheck::Ready),
            "el instalar de [estado] debió correr antes de la fase: {}",
            fila.observado
        );
    }

    #[test]
    fn probar_aviso_en_pausa_o_con_candado_no_escribe_el_mensaje() {
        // La pausa y el candado se comprueban antes de escribir: un
        // intento rechazado ahí no deja otro mensaje en el buzón.
        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path().join("app");
        let gestion = dir.path().join("gestion");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        // Un buzón PO del proyecto distinto del ancla de la gestión:
        // la pausa deniega a cualquiera salvo su dueño y al PO ancla.
        std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("config");
        std::fs::write(
            proyecto.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PM-dueno\"\n",
        )
        .expect("config po");
        let buzon = relay_config::po_de_en(&proyecto);
        assert_eq!(buzon, "PM-dueno");
        let en_el_buzon = |inbox: &Path| -> Vec<String> {
            let mut nombres: Vec<String> = std::fs::read_dir(inbox)
                .expect("inbox")
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".md"))
                .collect();
            nombres.sort();
            nombres
        };
        let antes = en_el_buzon(&inbox);
        std::fs::write(inbox.join(".pausa"), "").expect("pausa");
        let fila_pausa = probar_aviso(&proyecto, &gestion, &vars_sin_env());
        assert!(matches!(fila_pausa.estado, EstadoCheck::Pending));
        assert!(
            fila_pausa.observado.contains("paused")
                && fila_pausa.observado.contains("no test message was written"),
            "{}",
            fila_pausa.observado
        );
        assert_eq!(en_el_buzon(&inbox), antes, "la pausa no escribe el mensaje");

        std::fs::remove_file(inbox.join(".pausa")).expect("quita pausa");
        let _candado = super::super::despertar::en_curso(&inbox, &buzon).expect("candado");
        let fila_candado = probar_aviso(&proyecto, &gestion, &vars_sin_env());
        assert!(matches!(fila_candado.estado, EstadoCheck::Pending));
        assert!(
            fila_candado.observado.contains("already in course")
                && fila_candado
                    .observado
                    .contains("no test message was written"),
            "{}",
            fila_candado.observado
        );
        assert_eq!(
            en_el_buzon(&inbox),
            antes,
            "el candado no escribe el mensaje"
        );
    }

    /// SETUP-OFRECE-SUBIR fixture: a testkit repo on `main` with a
    /// local bare `origin` and one seed commit already pushed, plus
    /// local identity (the shared `testkit::repo` primitive, never a
    /// repo built by hand here).
    fn repo_para_subida() -> (relay_core::testkit::repo::Repo, PathBuf, PathBuf) {
        let fixture = relay_core::testkit::repo::Repo::new().expect("testkit repo");
        let repo = fixture.app().to_path_buf();
        let bare = fixture.origin().to_path_buf();
        (fixture, repo, bare)
    }

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let salida = correr_git(dir, args).expect("git runs");
        assert!(
            salida.status.success(),
            "git {:?} in {}: {}",
            args,
            dir.display(),
            String::from_utf8_lossy(&salida.stderr)
        );
        String::from_utf8_lossy(&salida.stdout).into_owned()
    }

    #[test]
    fn es_si_solo_acepta_un_si_escrito() {
        assert!(es_si("sí\n"));
        assert!(es_si("si"));
        assert!(es_si("  SÍ  "));
        assert!(es_si("yes"));
        assert!(!es_si("\n"), "el Enter vacío es no");
        assert!(!es_si(""));
        assert!(!es_si("no"));
        assert!(!es_si("s"));
        assert!(!es_si("sí, seguro"));
    }

    #[test]
    fn sin_terminal_no_se_pregunta_ni_se_sube() {
        let (_dir, repo, _bare) = repo_para_subida();
        std::fs::write(repo.join("de-setup.txt"), "config\n").expect("archivo de setup");
        let antes = git_ok(&repo, &["rev-parse", "HEAD"]);
        let archivos = vec!["de-setup.txt".to_string()];
        let resultado = ofrecer_subida(&repo, &archivos, false, true, &mut |_: &str| -> String {
            panic!("sin terminal (o con --yes) no se pregunta")
        });
        assert_eq!(resultado, None);
        assert_eq!(git_ok(&repo, &["rev-parse", "HEAD"]), antes);
        assert!(
            git_ok(&repo, &["status", "--porcelain"]).contains("de-setup.txt"),
            "el archivo queda sin commitear, como hoy"
        );
    }

    #[test]
    fn solo_un_si_escrito_guarda_y_sube_a_origin() {
        let (_dir, repo, bare) = repo_para_subida();
        std::fs::write(repo.join("de-setup.txt"), "config\n").expect("archivo de setup");
        let archivos = vec!["de-setup.txt".to_string()];
        let semilla = git_ok(&repo, &["rev-parse", "HEAD"]);

        // Enter vacío («no») y «no» escrito no crean commit.
        for respuesta in ["\n", "no\n"] {
            let mut preguntas: Vec<String> = Vec::new();
            let resultado = ofrecer_subida(&repo, &archivos, true, true, &mut |pregunta: &str| {
                preguntas.push(pregunta.to_string());
                respuesta.to_string()
            });
            assert_eq!(resultado, None, "respuesta {respuesta:?} no debe subir");
            assert_eq!(git_ok(&repo, &["rev-parse", "HEAD"]), semilla);
            assert_eq!(preguntas.len(), 1);
            assert!(
                preguntas[0].contains("origin/main") && preguntas[0].contains("sí"),
                "la pregunta nombra la rama y el sí: {}",
                preguntas[0]
            );
        }

        // Solo un «sí» escrito commitea y sube.
        let mut preguntas: Vec<String> = Vec::new();
        let resultado = ofrecer_subida(&repo, &archivos, true, true, &mut |pregunta: &str| {
            preguntas.push(pregunta.to_string());
            "sí\n".to_string()
        });
        let sha = git_ok(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        assert_eq!(resultado, Some(ResultadoSubida::Subido(sha.clone())));
        assert!(
            git_ok(&bare, &["ls-tree", "--name-only", "main"]).contains("de-setup.txt"),
            "la configuración quedó en el remoto"
        );
        assert_eq!(git_ok(&repo, &["rev-parse", "HEAD"]).trim(), sha);
    }

    #[test]
    fn el_commit_de_setup_deja_intactos_los_otros_cambios_preparados_o_no() {
        let (_dir, repo, bare) = repo_para_subida();
        std::fs::write(repo.join("de-setup.txt"), "config\n").expect("archivo de setup");
        std::fs::write(repo.join("preparado.txt"), "ya estaba preparado\n").expect("preparado");
        git_ok(&repo, &["add", "--", "preparado.txt"]);
        std::fs::write(repo.join("suelto.txt"), "sin preparar\n").expect("suelto");
        let archivos = vec!["de-setup.txt".to_string()];
        let resultado = ofrecer_subida(&repo, &archivos, true, true, &mut |_: &str| {
            "sí\n".to_string()
        });
        assert!(matches!(resultado, Some(ResultadoSubida::Subido(_))));

        let en_el_commit = git_ok(&repo, &["show", "--name-only", "--format=", "HEAD"]);
        assert!(en_el_commit.contains("de-setup.txt"), "{en_el_commit}");
        assert!(!en_el_commit.contains("preparado.txt"), "{en_el_commit}");
        assert!(!en_el_commit.contains("suelto.txt"), "{en_el_commit}");
        assert!(
            !git_ok(&bare, &["ls-tree", "--name-only", "main"]).contains("preparado.txt"),
            "lo preparado por la persona no viajó en el commit de setup"
        );
        let estado = git_ok(&repo, &["status", "--porcelain"]);
        assert!(
            estado.contains("A  preparado.txt"),
            "sigue preparado, intacto: {estado}"
        );
        assert!(
            estado.contains("?? suelto.txt"),
            "sigue sin preparar, intacto: {estado}"
        );
        assert!(
            !estado.contains("de-setup.txt"),
            "el archivo de setup quedó limpio tras el commit: {estado}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn push_rechazado_queda_local_y_ofrece_comando_pr() {
        let (_dir, repo, bare) = repo_para_subida();
        // Un remoto que rechaza todo push (hook que sale 1).
        let hook = bare.join("hooks/pre-receive");
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").expect("hook");
        let mut permisos = std::fs::metadata(&hook).expect("hook meta").permissions();
        use std::os::unix::fs::PermissionsExt;
        permisos.set_mode(0o755);
        std::fs::set_permissions(&hook, permisos).expect("hook chmod");

        std::fs::write(repo.join("de-setup.txt"), "config\n").expect("archivo de setup");
        let archivos = vec!["de-setup.txt".to_string()];
        let resultado = ofrecer_subida(&repo, &archivos, true, true, &mut |_: &str| {
            "sí\n".to_string()
        });
        let sha = git_ok(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        match &resultado {
            Some(ResultadoSubida::RechazadoPush(sha_push, motivo)) => {
                assert_eq!(sha_push, &sha, "el commit quedó hecho");
                assert!(
                    !motivo.trim().is_empty(),
                    "el fallo de push conserva la primera línea del motivo de git"
                );
            }
            otro => panic!("el commit quedó hecho aunque el push falló: {otro:?}"),
        }
        assert!(
            !git_ok(&bare, &["ls-tree", "--name-only", "main"]).contains("de-setup.txt"),
            "sin push forzado: el remoto no recibió el commit"
        );
        let comando = comando_pr(&repo);
        assert!(comando.contains("gh pr create"), "{comando}");
        assert!(!comando.contains("--force"), "{comando}");
        assert!(
            comando.contains(&format!("--head relay/setup-{}", &sha[..8])),
            "la secuencia nombra la rama nueva desde HEAD: {comando}"
        );
    }

    /// SETUP-OFRECE-SUBIR (rework ronda 2): with HEAD detached there
    /// is no current branch to push to, so the offer asks nothing,
    /// commits nothing and leaves the files listed for the person.
    #[test]
    fn sin_rama_actual_no_pregunta_ni_commitea() {
        let (_dir, repo, _bare) = repo_para_subida();
        git_ok(&repo, &["checkout", "-q", "--detach", "HEAD"]);
        assert_eq!(rama_actual(&repo), None, "HEAD separado no tiene rama");
        std::fs::write(repo.join("de-setup.txt"), "config\n").expect("archivo de setup");
        let antes = git_ok(&repo, &["rev-parse", "HEAD"]);
        let archivos = vec!["de-setup.txt".to_string()];
        let resultado = ofrecer_subida(&repo, &archivos, true, true, &mut |_: &str| -> String {
            panic!("sin rama actual no se pregunta")
        });
        assert_eq!(resultado, None);
        assert_eq!(git_ok(&repo, &["rev-parse", "HEAD"]), antes);
        assert!(
            git_ok(&repo, &["status", "--porcelain"]).contains("de-setup.txt"),
            "el archivo queda sin commitear"
        );
    }

    /// SETUP-OFRECE-SUBIR (rework ronda 2): a README.md the person had
    /// already staged before setup and setup edits further never
    /// enters the automatic commit — neither the person's staged part
    /// nor setup's — and is named apart instead.
    #[test]
    fn un_archivo_ya_cambiado_antes_de_setup_no_entra_al_commit() {
        let (mut fixture, repo, bare) = repo_para_subida();
        std::fs::write(repo.join("README.md"), "base\n").expect("README base");
        fixture.commit("base README").expect("commit README");
        git_ok(&repo, &["push", "-q", "origin", "main"]);
        // La persona ya tenía su cambio preparado antes de setup.
        std::fs::write(repo.join("README.md"), "de la persona\n").expect("README persona");
        git_ok(&repo, &["add", "--", "README.md"]);
        let antes = estado_git(&repo);
        // Setup edita el mismo archivo y escribe uno nuevo.
        std::fs::write(repo.join("README.md"), "de la persona\nde setup\n").expect("README setup");
        std::fs::write(repo.join("de-setup.txt"), "config\n").expect("archivo de setup");
        let despues = estado_git(&repo);
        let (limpios, previos) = lista_para_commit(&antes, &despues);
        assert_eq!(previos, vec!["README.md".to_string()]);
        assert_eq!(limpios, vec!["de-setup.txt".to_string()]);

        let resultado = ofrecer_subida(&repo, &limpios, true, true, &mut |_: &str| {
            "sí\n".to_string()
        });
        assert!(matches!(resultado, Some(ResultadoSubida::Subido(_))));
        let en_el_commit = git_ok(&repo, &["show", "--name-only", "--format=", "HEAD"]);
        assert!(en_el_commit.contains("de-setup.txt"), "{en_el_commit}");
        assert!(
            !en_el_commit.contains("README.md"),
            "el README con cambios previos no entró al commit automático: {en_el_commit}"
        );
        assert_eq!(
            git_ok(&bare, &["show", "main:README.md"]),
            "base\n",
            "ni lo de la persona (sigue solo preparado en local) ni lo de setup viajaron en el commit"
        );
        let estado = git_ok(&repo, &["status", "--porcelain"]);
        assert!(
            estado.contains("README.md"),
            "el README sigue guardado para la persona: {estado}"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("README.md")).expect("README local"),
            "de la persona\nde setup\n"
        );
    }

    /// SETUP-OFRECE-SUBIR (rework ronda 2): when the remote rejects
    /// only the main branch, the git commands printed for the pull
    /// request actually leave the new branch on the remote.
    #[cfg(unix)]
    #[test]
    fn el_comando_pr_impreso_sube_una_rama_nueva_si_main_se_rechaza() {
        let (_dir, repo, bare) = repo_para_subida();
        // Un remoto que rechaza solo la rama principal.
        let hook = bare.join("hooks/pre-receive");
        std::fs::write(
            &hook,
            "#!/bin/sh\n\
             while read -r _vieja _nueva ref; do\n\
             \x20 if [ \"$ref\" = \"refs/heads/main\" ]; then exit 1; fi\n\
             done\n\
             exit 0\n",
        )
        .expect("hook");
        let mut permisos = std::fs::metadata(&hook).expect("hook meta").permissions();
        use std::os::unix::fs::PermissionsExt;
        permisos.set_mode(0o755);
        std::fs::set_permissions(&hook, permisos).expect("hook chmod");

        std::fs::write(repo.join("de-setup.txt"), "config\n").expect("archivo de setup");
        let archivos = vec!["de-setup.txt".to_string()];
        let resultado = ofrecer_subida(&repo, &archivos, true, true, &mut |_: &str| {
            "sí\n".to_string()
        });
        let sha = git_ok(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        assert!(
            matches!(resultado, Some(ResultadoSubida::RechazadoPush(_, _))),
            "main protegido: el commit quedó local: {resultado:?}"
        );

        let comando = comando_pr(&repo);
        assert!(!comando.contains("--force"), "sin forzar: {comando}");
        assert!(
            comando.contains(&format!("git checkout -b relay/setup-{} HEAD", &sha[..8])),
            "rama nueva desde HEAD: {comando}"
        );
        assert!(
            comando.contains(&format!("git push -u origin relay/setup-{}", &sha[..8])),
            "push sin forzar de la rama nueva: {comando}"
        );
        assert!(
            comando.contains("--base main")
                && comando.contains("--title")
                && comando.contains("--body"),
            "gh pr create con base del remoto, título y cuerpo: {comando}"
        );
        // Los comandos git impresos, ejecutados tal cual, dejan la
        // rama nueva en el remoto con el commit de setup.
        for linea in comando.lines() {
            let linea = linea.trim();
            let Some(resto) = linea.strip_prefix("git ") else {
                continue;
            };
            let args: Vec<&str> = resto.split_whitespace().collect();
            git_ok(&repo, &args);
        }
        let nueva = format!("relay/setup-{}", &sha[..8]);
        assert_eq!(
            git_ok(&bare, &["rev-parse", &nueva]).trim(),
            sha,
            "la rama nueva quedó en el remoto"
        );
        assert!(
            git_ok(&bare, &["ls-tree", "--name-only", &nueva]).contains("de-setup.txt"),
            "el commit de setup viajó en la rama nueva"
        );
        assert!(
            !git_ok(&bare, &["ls-tree", "--name-only", "main"]).contains("de-setup.txt"),
            "main sigue sin el commit: el rechazo se respetó"
        );
    }

    /// DEMO-MUESTRA-ENLACE: while one thread registers the PR of a seeded
    /// order, this thread reads `avance_demo` without pause. A reading
    /// that sees the PR must always carry its link, which here can only
    /// come from the receipt's `pr_repo` (the project has no GitHub
    /// remote): `PrAbierta` and the receipt commit in one transaction,
    /// so reading the PR first guarantees the receipt read after it
    /// already carries `pr_repo`. Repeated over several orders so the
    /// race gets several chances to land in the middle of a reading.
    #[test]
    fn lectura_con_pr_nunca_deja_el_enlace_vacio_mientras_otro_hilo_registra_la_pr() {
        const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        const HEAD: &str = "cccccccccccccccccccccccccccccccccccccccc";
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        let proyecto = dir.path().join("proyecto-sin-remoto");
        std::fs::create_dir_all(&proyecto).expect("proyecto sin remoto");
        assert_eq!(
            slug_remoto(&proyecto),
            None,
            "el proyecto de la prueba no tiene remoto de GitHub"
        );

        for n in 1..=8_u64 {
            let id = format!("CARRERA-1--PO-x--{n}");
            let pid = relay_core::ids::PedidoId::nuevo(&id).expect("pedido sintetico");
            let doc = |status: &str| {
                serde_json::json!({
                    "id": id.as_str(), "ticket": "CARRERA-1",
                    "branch": format!("dev/{id}"),
                    "base": BASE, "intento": "I-1", "session": "ses-carrera",
                    "status": status, "commit": HEAD, "por": "dev-carrera",
                })
            };
            {
                let mut base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("base");
                for (k, status) in ["pending", "lanzado", "delivered", "verified"]
                    .into_iter()
                    .enumerate()
                {
                    relay_log::registrar_recibo(
                        &mut base,
                        &inbox,
                        &pid,
                        &doc(status),
                        "2026-12-25T00:00:00Z",
                        "dev-carrera",
                        &format!("carrera-semilla#{n}#{k}"),
                    )
                    .expect("semilla entregada sin PR");
                }
            }
            let pr_numero = 40 + n;
            let url_esperada = format!("https://github.com/ejemplo/carrera/pull/{pr_numero}");
            let doc_pr = serde_json::json!({
                "id": id.as_str(), "ticket": "CARRERA-1",
                "branch": format!("dev/{id}"),
                "base": BASE, "intento": "I-1", "session": "ses-carrera",
                "status": "registrado", "commit": HEAD,
                "pr": pr_numero, "pr_repo": "ejemplo/carrera", "pr_head": HEAD,
                "por": "dev-carrera",
            });
            let salida = std::sync::Arc::new(std::sync::Barrier::new(2));
            let hilo_escritor = {
                let inbox_h = inbox.clone();
                let id_h = id.clone();
                let salida_h = salida.clone();
                std::thread::spawn(move || -> Result<(), String> {
                    salida_h.wait();
                    let pid_h =
                        relay_core::ids::PedidoId::nuevo(&id_h).map_err(|e| e.to_string())?;
                    let mut ultimo = String::new();
                    for _ in 0..200 {
                        let res = relay_log::conectar(&relay_log::ruta_db(&inbox_h))
                            .map_err(|e| e.to_string())
                            .and_then(|mut base| {
                                relay_log::registrar_recibo(
                                    &mut base,
                                    &inbox_h,
                                    &pid_h,
                                    &doc_pr,
                                    "2026-12-25T00:00:01Z",
                                    "dev-carrera",
                                    &format!("carrera-pr/{id_h}"),
                                )
                                .map_err(|e| e.to_string())
                            });
                        match res {
                            Ok(_) => return Ok(()),
                            Err(e) => {
                                ultimo = e;
                                std::thread::sleep(std::time::Duration::from_millis(2));
                            }
                        }
                    }
                    Err(ultimo)
                })
            };
            salida.wait();
            let mut lecturas = 0_usize;
            let mut vista: Option<AvanceDemo> = None;
            while lecturas < 20_000 && !hilo_escritor.is_finished() {
                let avance = avance_demo(&inbox, &id, &proyecto);
                lecturas += 1;
                if avance.pr.is_some() {
                    assert_eq!(
                        avance.pr_url.as_deref(),
                        Some(url_esperada.as_str()),
                        "pedido {id} lectura {lecturas}: PR vista sin el enlace del recibo: {avance:?}"
                    );
                    vista = Some(avance);
                    break;
                }
            }
            hilo_escritor
                .join()
                .expect("hilo escritor")
                .expect("registro de la PR en paralelo");
            let avance = vista.unwrap_or_else(|| avance_demo(&inbox, &id, &proyecto));
            assert_eq!(
                avance.pr,
                Some(pr_numero),
                "pedido {id} tras {lecturas} lecturas"
            );
            assert_eq!(
                avance.pr_url.as_deref(),
                Some(url_esperada.as_str()),
                "pedido {id}: {avance:?}"
            );
        }
    }

    /// While one thread imports a `sin_entrega` receipt (with its motive)
    /// over a seeded order, this thread reads `avance_demo` without
    /// pause. A reading that sees the terminal `Caido` state must always
    /// carry the imported motive: the events, the projection and the
    /// receipt row commit in one transaction, so reading the projection
    /// before the receipt guarantees the receipt read after it already
    /// carries `motivo`. Repeated over several orders so the race gets
    /// several chances to land in the middle of a reading.
    #[test]
    fn lectura_con_caido_nunca_deja_el_motivo_vacio_mientras_otro_hilo_importa_el_rechazo() {
        const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        const HEAD: &str = "cccccccccccccccccccccccccccccccccccccccc";
        const MOTIVO: &str = "gate sintetico de ejemplo: hello.txt no traia hello";
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        let proyecto = dir.path().join("proyecto-sin-remoto");
        std::fs::create_dir_all(&proyecto).expect("proyecto sin remoto");

        for n in 1..=8_u64 {
            let id = format!("CARRERA-2--PO-x--{n}");
            let pid = relay_core::ids::PedidoId::nuevo(&id).expect("pedido sintetico");
            let doc = |status: &str| {
                serde_json::json!({
                    "id": id.as_str(), "ticket": "CARRERA-2",
                    "branch": format!("dev/{id}"),
                    "base": BASE, "intento": "I-1", "session": "ses-carrera",
                    "status": status, "commit": HEAD, "por": "dev-carrera",
                })
            };
            {
                let mut base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("base");
                for (k, status) in ["pending", "lanzado"].into_iter().enumerate() {
                    relay_log::registrar_recibo(
                        &mut base,
                        &inbox,
                        &pid,
                        &doc(status),
                        "2026-12-25T00:00:00Z",
                        "dev-carrera",
                        &format!("carrera-semilla-motivo#{n}#{k}"),
                    )
                    .expect("semilla lanzada sin motivo");
                }
            }
            let doc_rechazo = serde_json::json!({
                "id": id.as_str(), "ticket": "CARRERA-2",
                "branch": format!("dev/{id}"),
                "base": BASE, "intento": "I-1", "session": "ses-carrera",
                "status": "sin_entrega", "motivo": MOTIVO, "commit": HEAD,
            });
            let salida = std::sync::Arc::new(std::sync::Barrier::new(2));
            let hilo_escritor = {
                let inbox_h = inbox.clone();
                let id_h = id.clone();
                let doc_h = doc_rechazo.clone();
                let salida_h = salida.clone();
                std::thread::spawn(move || -> Result<(), String> {
                    salida_h.wait();
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    let pid_h =
                        relay_core::ids::PedidoId::nuevo(&id_h).map_err(|e| e.to_string())?;
                    let mut ultimo = String::new();
                    for _ in 0..200 {
                        let res = relay_log::conectar(&relay_log::ruta_db(&inbox_h))
                            .map_err(|e| e.to_string())
                            .and_then(|mut base| {
                                relay_log::importar_recibo(
                                    &mut base,
                                    &inbox_h,
                                    &pid_h,
                                    &doc_h,
                                    "2026-12-25T00:00:01Z",
                                    "test/motor-carrera",
                                    &format!("carrera-motivo/{id_h}"),
                                )
                                .map_err(|e| e.to_string())
                            });
                        match res {
                            Ok(_) => return Ok(()),
                            Err(e) => {
                                ultimo = e;
                                std::thread::sleep(std::time::Duration::from_millis(2));
                            }
                        }
                    }
                    Err(ultimo)
                })
            };
            salida.wait();
            let mut lecturas = 0_usize;
            while lecturas < 20_000 && !hilo_escritor.is_finished() {
                let avance = avance_demo(&inbox, &id, &proyecto);
                lecturas += 1;
                if avance.estado == "Caido" {
                    assert_eq!(
                        avance.motivo.as_deref(),
                        Some(MOTIVO),
                        "pedido {id} lectura {lecturas}: Caido sin el motivo del recibo: {avance:?}"
                    );
                }
            }
            hilo_escritor
                .join()
                .expect("hilo escritor")
                .expect("importacion del rechazo en paralelo");
            let avance = avance_demo(&inbox, &id, &proyecto);
            assert_eq!(
                avance.estado, "Caido",
                "pedido {id} tras {lecturas} lecturas"
            );
            assert_eq!(
                avance.motivo.as_deref(),
                Some(MOTIVO),
                "pedido {id}: {avance:?}"
            );
        }
    }
}
