//! `relay setup [proyecto]`: guided composition of the commands a fresh
//! project needs, in order, without rewriting any of their logic:
//! `init` (management), the minimal config, `generar`, `install`
//! (entries and plugins), registering the project in the machine registry
//! the motor reads, `motor instalar`, the PO registration when the
//! caller is inside an agent session, and `verificar` last. It never
//! installs programs and never commits: requirements it cannot satisfy
//! are named with their fix before anything is touched, and the files
//! the run changed are listed for the user to commit.

use crate::args::{posicional, tomar_o_igual};
use relay_core::entorno::{Entorno, Sistema};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

pub(crate) const USO: &str = "usage: relay setup [project] [--yes] [--gate CMD] \
     [--harness H] [--modelo M] [--gestion DIR] [--casa DIR] [--adapters-dir DIR]";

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
        if token.starts_with('-') && token != "--yes" && !es_conocida {
            return Err(());
        }
    }
    let mut opciones = Opciones {
        proyecto: posicional(args, &OPCIONES_CON_VALOR).unwrap_or_else(|| ".".to_string()),
        yes: args.iter().any(|a| a == "--yes"),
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
/// resolves it: `--casa` when given, else `AGENT_RELAY_DIR`, else
/// `~/.agent-relay`. Setup registers the project in that same dir, so the
/// motor installed right after already sees it.
fn casa_maquina(opciones: &Opciones, sistema: &impl Entorno) -> PathBuf {
    if let Some(casa) = &opciones.casa {
        return casa.clone();
    }
    if let Some(dir) = sistema
        .var("AGENT_RELAY_DIR")
        .filter(|d| !d.trim().is_empty())
    {
        return PathBuf::from(dir);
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

/// Supported harnesses with at least one executable declared: an adapter
/// declaring none (a fixture double) supports no real launch.
fn harnesses_soportados(dir: &Path) -> Vec<relay_engine_base::firmante::Adapter> {
    relay_engine_base::firmante::adapters(dir)
        .into_iter()
        .filter(|a| !a.ejecutables.is_empty())
        .collect()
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

/// Values an existing config already answers for, so setup neither asks
/// again nor overwrites them.
#[derive(Debug, Default)]
struct Existente {
    gate: Option<String>,
    harness_dev: Option<String>,
    modelo_dev: Option<String>,
    gestion: Option<String>,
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
    let roles = cfg.roles_vigentes();
    Ok(Existente {
        gate,
        harness_dev: roles
            .get("dev")
            .and_then(|r| r.harness.clone())
            .filter(|h| !h.trim().is_empty()),
        modelo_dev: roles
            .get("dev")
            .and_then(|r| r.modelo.clone())
            .filter(|m| !m.trim().is_empty()),
        gestion: cfg.gestion,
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

/// The agent session this process runs inside, when it does: the
/// declared session id plus the harness that owns it, when known. A
/// bare invented id is never created here (that is registrar's seam).
fn sesion_en_curso(
    sistema: &impl Entorno,
    soportados: &[relay_engine_base::firmante::Adapter],
) -> Option<(String, Option<String>)> {
    let sesion = sistema
        .var("AGENT_RELAY_SESION")
        .filter(|s| !s.trim().is_empty())?;
    let harness = sistema
        .var("AGENT_RELAY_HARNESS")
        .filter(|h| !h.trim().is_empty())
        .or_else(|| {
            soportados.iter().find_map(|a| {
                a.variables_sesion
                    .iter()
                    .any(|v| sistema.var(v).is_some_and(|x| !x.trim().is_empty()))
                    .then(|| a.nombre.clone())
            })
        });
    Some((sesion, harness))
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
    if let Some(env) = sistema
        .var("AGENT_RELAY_GESTION")
        .or_else(|| sistema.var("GESTION"))
        .filter(|g| !g.trim().is_empty())
    {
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
        texto.push_str(&format!(
            "\n[roles.dev]\nharness = {}\n",
            toml_texto(&respuestas.harness)
        ));
        if let Some(modelo) = &respuestas.modelo {
            texto.push_str(&format!("modelo = {}\n", toml_texto(modelo)));
        }
        relay_config::proyecto::desde_texto_tolerante(&texto, &ruta).map_err(|e| {
            format!(
                "generated {} does not parse ({e}); nothing was written — create it \
                 manually with `gestion`, `gate` and a `[roles.dev]` harness/modelo",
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

/// `git status --porcelain --untracked-files=all` lines of `proyecto`.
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
        .map(str::to_string)
        .collect()
}

/// The files this run left to commit: porcelain entries that were not
/// already there when setup started.
fn lista_para_commit(antes: &[String], despues: &[String]) -> Vec<String> {
    despues
        .iter()
        .filter(|l| !antes.contains(l))
        .map(|l| {
            let ruta = l.get(3..).unwrap_or(l.as_str());
            ruta.rsplit(" -> ").next().unwrap_or(ruta).to_string()
        })
        .collect()
}

/// Failure of one composed step, naming the first fix to try.
fn paso_fallido(paso: &str, codigo: i32, primer_arreglo: &str) -> i32 {
    eprintln!("relay setup: step `{paso}` failed (exit {codigo}); first fix: {primer_arreglo}");
    1
}

/// First fix when `verificar` rejects with `mensaje` (the exact text it
/// already printed): registration causes go back to `registrar`; any
/// other cause remits to the fix verificar itself named.
fn primer_arreglo_verificar(mensaje: &str) -> String {
    if mensaje.contains("no registrada")
        || mensaje.contains("no session detected")
        || mensaje.contains("hash viejo")
    {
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
    sistema: &impl Entorno,
    soportados: &[relay_engine_base::firmante::Adapter],
) -> Result<(), i32> {
    let Some((sesion, harness)) = sesion_en_curso(sistema, soportados) else {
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
    args.push(proyecto.to_string_lossy().into_owned());
    match super::registrar::ejecutar(&args, sistema) {
        0 => {
            println!("relay setup: PO session {sesion} registered");
            Ok(())
        }
        codigo => Err(paso_fallido(
            "registrar (PO)",
            codigo,
            "run `relay registrar --rol po` from the project inside your agent session",
        )),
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
    let soportados = harnesses_soportados(&dir_adapters);
    let lectura = LecturaRequisitos {
        hay_git: en_path(sistema, "git"),
        es_repositorio: es_repositorio(&proyecto),
        gh: estado_gh(sistema),
        harnesses_soportados: soportados.iter().map(|a| a.nombre.clone()).collect(),
        harness_instalados: harness_instalados(sistema, &soportados),
    };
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

    let codigo = super::init::run(&[gestion.to_string_lossy().into_owned()]);
    if codigo != 0 {
        return paso_fallido(
            "init",
            codigo,
            &format!("re-run `relay init {}`", gestion.display()),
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

    let codigo = super::generar::run(&[proyecto.to_string_lossy().into_owned()]);
    if codigo != 0 {
        return paso_fallido(
            "generar",
            codigo,
            &format!("re-run `relay generar {}`", proyecto.display()),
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
        return paso_fallido(
            "motor instalar",
            codigo,
            "run `relay motor instalar` and fix what it names, then re-run `relay setup`",
        );
    }
    if let Err(codigo) = alta_po(&proyecto, sistema, &soportados) {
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
    let para_commit = lista_para_commit(&antes, &despues);
    if para_commit.is_empty() {
        println!("relay setup: files to commit: none (this run changed nothing; no commit made)");
    } else {
        println!("relay setup: files to commit (no commit made):");
        for ruta in &para_commit {
            println!("  {ruta}");
        }
    }
    if let Some(mensaje) = &rechazo_verificar {
        return paso_fallido("verificar", 1, &primer_arreglo_verificar(mensaje));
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
        assert!(texto.contains("[roles.dev]"), "{texto}");
        assert!(texto.contains("harness = \"opencode\""), "{texto}");
        assert!(texto.contains("modelo = \"m1\""), "{texto}");

        let conservada = "skill_min = \"0.10.0\"\ngestion = \"/tmp/otra\"\ngate = \"make check\"\n\
            \n[roles.dev]\nharness = \"claude\"\nmodelo = \"m2\"\n";
        std::fs::write(proyecto.join(".agent-relay/proyecto.toml"), conservada).expect("escribe");
        let existente = Existente {
            gate: Some("make check".to_string()),
            harness_dev: Some("claude".to_string()),
            modelo_dev: Some("m2".to_string()),
            gestion: Some("/tmp/otra".to_string()),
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
            PathBuf::from("/tmp/env-casa")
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
    fn cabecera_con_comentario_no_duplica_la_tabla_del_rol() {
        let dir = tempfile::tempdir().expect("tempdir");
        let proyecto = dir.path();
        std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("mkdir");
        let original =
            "gate = \"make check\"\n\n[roles.dev] # nota del equipo\nharness = \"claude\"\n";
        std::fs::write(proyecto.join(".agent-relay/proyecto.toml"), original).expect("escribe");
        let existente = Existente {
            gate: Some("make check".to_string()),
            harness_dev: Some("claude".to_string()),
            modelo_dev: None,
            gestion: None,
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
            vec![".agent-relay/proyecto.toml", "AGENTS.md"]
        );
    }
}
