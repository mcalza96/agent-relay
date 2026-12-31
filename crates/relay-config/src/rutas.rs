//! Gestion, PO and repo resolution (CONS-PRIMITIVAS): the single
//! definitions of `gestion_de`, `po_de` and `repo_de` every crate used to
//! copy, plus the named variants whose semantics actually differed.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};

use crate::proyecto::{self, ProyectoConfig, RUTA_CONFIG, RUTA_LOCAL};
use crate::roles::{self, RolEntrada};

fn real(p: &Path) -> PathBuf {
    relay_core::fs::canonical(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The gestion a root belongs to: its parent when the root is `inbox`,
/// else the root itself.
#[must_use]
pub fn gestion_de(raiz: &Path) -> PathBuf {
    if raiz.file_name().is_some_and(|n| n == "inbox") {
        raiz.parent().map(Path::to_path_buf).unwrap_or(raiz.into())
    } else {
        raiz.to_path_buf()
    }
}

/// Gestion of `repo`: the dir itself when it carries `inbox/`, else the
/// closest ancestor that does, else `repo` itself.
#[must_use]
pub fn gestion_hasta(repo: &Path) -> PathBuf {
    let mut base: Option<&Path> = Some(repo);
    while let Some(dir) = base {
        if dir.join("inbox").is_dir() {
            return dir.to_path_buf();
        }
        base = dir.parent();
    }
    repo.to_path_buf()
}

/// Checkout that owns a linked worktree's common dir: the `.git` file
/// names its gitdir and that gitdir's `commondir` names the common dir
/// (usually `<main>/.git`), whose parent is the main checkout. `None`
/// for a plain checkout (`.git` is a directory) or a pointer without a
/// reachable common dir.
fn checkout_dueno(project: &Path) -> Option<PathBuf> {
    let texto = std::fs::read_to_string(project.join(".git")).ok()?;
    let resto = texto.trim().strip_prefix("gitdir:")?.trim();
    if resto.is_empty() {
        return None;
    }
    let relativo = Path::new(resto);
    let gitdir = if relativo.is_absolute() {
        relativo.to_path_buf()
    } else {
        project.join(relativo)
    };
    let comun_txt = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let comun_txt = comun_txt.trim();
    if comun_txt.is_empty() {
        return None;
    }
    let comun_rel = Path::new(comun_txt);
    let comun = if comun_rel.is_absolute() {
        comun_rel.to_path_buf()
    } else {
        gitdir.join(comun_rel)
    };
    let dueno = real(&comun).parent()?.to_path_buf();
    (real(&dueno) != real(project)).then_some(dueno)
}

/// The main checkout whose `local.toml` rules in `project`: only for a
/// linked worktree without one of its own.
pub(crate) fn principal_con_local(project: &Path) -> Option<PathBuf> {
    if project.join(RUTA_LOCAL).is_file() {
        return None;
    }
    checkout_dueno(project).filter(|p| p.join(RUTA_LOCAL).is_file())
}

/// Gestion a linked worktree inherits from its main checkout when it
/// carries no `local.toml` of its own (`local.toml` is gitignored, so a
/// fresh worktree never has one): the main checkout's own resolution,
/// relative `gestion` included, so `quien` from the worktree answers
/// the same gestion as from the checkout. `None` when the worktree has
/// its own `local.toml`, is not a linked worktree, or the main checkout
/// declares no gestion either. Environment variables are the caller's
/// business and are checked before this fallback.
#[must_use]
pub fn gestion_del_checkout_principal(project: &Path) -> Option<PathBuf> {
    let principal = principal_con_local(project)?;
    let declarada = proyecto::leer(&principal).ok()?.gestion?;
    Some(match declarada.as_str() {
        "" | "." | "./" => principal,
        g if Path::new(g).is_absolute() => PathBuf::from(g),
        g => principal.join(g),
    })
}

/// Gestion variables in precedence order: `AGENT_RELAY_GESTION` wins over
/// `GESTION`; blank values never win. The single two-variable resolver
/// every gestion reader shares (PUE-5 unified `lanzables` onto it).
const GESTION_ENV: [&str; 2] = ["AGENT_RELAY_GESTION", "GESTION"];

/// The gestion named by an injected environment: `AGENT_RELAY_GESTION`
/// when set and non-blank, else `GESTION`. `None` when neither names one.
/// `AGENT_RELAY_DIR`/`AGENT_RELAY_CASA` are house variables and are never
/// read here: they must not resolve a gestion.
#[must_use]
pub fn gestion_de_entorno(sistema: &(impl Entorno + ?Sized)) -> Option<String> {
    GESTION_ENV
        .iter()
        .find_map(|nombre| sistema.var(nombre).filter(|g| !g.trim().is_empty()))
}

/// The management folder of `project`: the declared one (`AGENT_RELAY_GESTION`,
/// `GESTION` or the config's `gestion`), or itself. A linked worktree
/// without its own `local.toml` and without a declared `gestion`
/// inherits the main checkout's (see [`gestion_del_checkout_principal`]).
#[must_use]
pub fn gestion_declarada(project: &Path) -> PathBuf {
    let sistema = Sistema;
    let declarada = gestion_de_entorno(&sistema)
        .or_else(|| proyecto::leer(project).ok().and_then(|c| c.gestion));
    if declarada.is_none() {
        if let Some(gestion) = gestion_del_checkout_principal(project) {
            return gestion;
        }
    }
    match declarada.as_deref() {
        None | Some("" | "." | "./") => project.to_path_buf(),
        Some(g) if Path::new(g).is_absolute() => PathBuf::from(g),
        Some(g) => project.join(g),
    }
}

/// Whether `raiz` carries a board: some `epic-*/STATUS.md` under it (the
/// `relay_board::filas::tableros` shape for `STATUS.md`, answered here so
/// this crate stays free of a `relay-board` dependency).
fn tiene_tablero(raiz: &Path) -> bool {
    let Ok(entradas) = std::fs::read_dir(raiz) else {
        return false;
    };
    entradas.flatten().map(|e| e.path()).any(|p| {
        p.is_dir()
            && p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
            && p.join("STATUS.md").is_file()
    })
}

/// Gestion of `raiz` for board commands (`status`, `pendientes`): `raiz`
/// itself when it already is one — it carries `inbox/` or an
/// `epic-*/STATUS.md` board — else the declared one
/// ([`gestion_declarada`]). The explicit root wins over `AGENT_RELAY_GESTION` /
/// `GESTION` / the project config, so a stray exported gestion never
/// redirects a board command away from the root it was handed.
#[must_use]
pub fn gestion_raiz(raiz: &Path) -> PathBuf {
    if raiz.join("inbox").is_dir() || tiene_tablero(raiz) {
        return raiz.to_path_buf();
    }
    gestion_declarada(raiz)
}

/// Gestion resolution behind a `--gestion` flag already extracted by the
/// caller: the flag, else the launcher variables (`AGENT_RELAY_GESTION`,
/// `GESTION`, trimmed and returned as-is), else the config's declared
/// gestion (absolute, or joined onto `repo`), else the main checkout's
/// gestion for a linked worktree without its own `local.toml` (see
/// [`gestion_del_checkout_principal`]), else `repo` itself.
#[must_use]
pub fn gestion_de_args(flag: Option<String>, repo: &Path) -> PathBuf {
    if let Some(gestion) = flag {
        return PathBuf::from(gestion);
    }
    let sistema = Sistema;
    if let Some(crudo) = gestion_de_entorno(&sistema) {
        return PathBuf::from(crudo.trim());
    }
    let propia = proyecto::leer(repo).ok().and_then(|c| c.gestion);
    if let Some(gestion) = propia
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty() && *g != "." && *g != "./")
    {
        let ruta = PathBuf::from(gestion);
        if ruta.is_absolute() {
            return ruta;
        }
        return repo.join(ruta);
    }
    if propia.is_none() {
        if let Some(gestion) = gestion_del_checkout_principal(repo) {
            return gestion;
        }
    }
    repo.to_path_buf()
}

/// Management config that owns role mailboxes for `config`: the `gestion`
/// it declares, read once. `None` when it declares none (or a relative one
/// cannot be located because the config came from memory).
fn config_de_gestion(config: &ProyectoConfig) -> Option<ProyectoConfig> {
    let gestion = config
        .gestion
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty() && *g != "." && *g != "./")?;
    let rel = Path::new(gestion);
    let dir = if rel.is_absolute() {
        rel.to_path_buf()
    } else {
        // The config file lives in `<proyecto>/.agent-relay/`: a relative
        // gestion joins the project checkout.
        let ruta = config.ruta.as_deref()?;
        let carpeta = ruta.parent()?;
        let base = if carpeta.file_name().is_some_and(|n| n == ".agent-relay") {
            carpeta.parent()?
        } else {
            carpeta
        };
        base.join(rel)
    };
    proyecto::leer(&dir).ok()
}

/// Overlays the management's mailbox policy on the checkout's roles:
/// `buzon` and `acciones` are declared in the management, while
/// `harness`/`modelo` stay from the checkout (machine-dependent values).
fn superponer(roles: &mut HashMap<String, RolEntrada>, gestion: HashMap<String, RolEntrada>) {
    for (rol, m) in gestion {
        let e = roles.entry(rol).or_default();
        if m.buzon.is_some() {
            e.buzon = m.buzon;
        }
        if !m.acciones.is_empty() {
            e.acciones = m.acciones;
        }
    }
}

/// Roles that own role mailboxes for `config` (PO-BUZON-UNICO): the
/// management it declares supplies `buzon` and `acciones` (mailboxes are
/// declared there); `harness`/`modelo` stay from `config`, which is where the
/// machine-dependent values live.
#[must_use]
pub fn roles_efectivos(config: &ProyectoConfig) -> HashMap<String, RolEntrada> {
    let mut roles = config.roles_vigentes();
    if let Some(gestion) = config_de_gestion(config) {
        superponer(&mut roles, gestion.roles_vigentes());
    }
    roles
}

/// Role mailboxes for `config` when the management is known by another
/// route (a dev worktree's marker knows it though its checkout declares no
/// `gestion`): same overlay as [`roles_efectivos`].
#[must_use]
pub fn roles_efectivos_en(config: &ProyectoConfig, gestion: &Path) -> HashMap<String, RolEntrada> {
    let mut roles = config.roles_vigentes();
    if let Ok(g) = proyecto::leer(gestion) {
        superponer(&mut roles, g.roles_vigentes());
    }
    roles
}

/// Mailbox of `rol` under `config`: the single resolver every consumer
/// asks. A declared value always wins; the historic one only fills silence.
#[must_use]
pub fn buzon_de_rol_de(config: &ProyectoConfig, rol: &str) -> Option<String> {
    roles::buzon_de_rol(&roles_efectivos(config), rol).map(str::to_string)
}

/// Mailbox of `rol` under the config that governs `root` (see
/// [`buzon_de_rol_de`]).
#[must_use]
pub fn buzon_de_rol_en(root: &Path, rol: &str) -> Option<String> {
    let cfg = proyecto::leer(&resolver_base(root)).unwrap_or_else(|_| ProyectoConfig::vacia());
    buzon_de_rol_de(&cfg, rol)
}

/// Mailbox of `rol` under `root` when the management is known by another
/// route (see [`roles_efectivos_en`]).
#[must_use]
pub fn buzon_de_rol_en_gestion(root: &Path, gestion: &Path, rol: &str) -> Option<String> {
    let cfg = proyecto::leer(&resolver_base(root)).unwrap_or_else(|_| ProyectoConfig::vacia());
    roles::buzon_de_rol(&roles_efectivos_en(&cfg, gestion), rol).map(str::to_string)
}

/// Buzon of the PO role over the effective config (`roles.po`); when no
/// mailbox is declared the historic `PO` rules.
#[must_use]
pub fn po_de(config: &ProyectoConfig) -> String {
    buzon_de_rol_de(config, "po").unwrap_or_default()
}

/// PO mailbox of the project at `repo`, or the historic `PO` when the
/// config cannot be read.
#[must_use]
pub fn po_de_en(repo: &Path) -> String {
    buzon_de_rol_en(repo, "po").unwrap_or_default()
}

/// Mailbox the motor and daemon escalate to: the single role that merges
/// (`mergear`), else the project's PO. The literal `PO` lookup it replaces
/// never matched the lowercase `po` role, so every escalation fell to the
/// historic `PO` mailbox even where the PO reads another one.
#[must_use]
pub fn po_que_mergea(repo: &str) -> String {
    po_con_accion(Path::new(repo), "mergear")
}

/// Mailbox of the single role holding `accion` in `repo`, else its PO.
#[must_use]
pub fn po_con_accion(repo: &Path, accion: &str) -> String {
    let cfg = proyecto::leer(&resolver_base(repo)).unwrap_or_else(|_| ProyectoConfig::vacia());
    roles::buzon_con_accion(&roles_efectivos(&cfg), accion)
        .map(str::to_string)
        .unwrap_or_else(|| po_de(&cfg))
}

/// The repo under `raiz/*` whose config declares `gestion`, or `gestion`.
#[must_use]
pub fn repo_de(gestion: &Path, raiz: &Path) -> PathBuf {
    let mut repos: Vec<PathBuf> = std::fs::read_dir(raiz)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && (p.join(".agent-relay/proyecto.toml").is_file()
                    || p.join(".agent-relay/local.toml").is_file())
        })
        .collect();
    repos.sort();
    for repo in repos {
        let Some(g) = proyecto::leer(&repo)
            .ok()
            .and_then(|c| c.gestion)
            .filter(|d| !d.is_empty())
        else {
            continue;
        };
        if real(&repo.join(g)) == real(gestion) {
            return real(&repo);
        }
    }
    gestion.to_path_buf()
}

/// `<gestion>/.sesiones`, creating only that directory inside an existing
/// gestion (GESTION-SIN-FLAG): a flag-shaped or missing gestion is refused,
/// so a stray `--help` where `<gestion>` was expected never creates a folder.
pub fn sesiones_de(gestion: &Path) -> Result<PathBuf, String> {
    let tiene_flag = gestion
        .components()
        .any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().starts_with('-')));
    if tiene_flag || !gestion.is_dir() {
        return Err(format!(
            "{} no es una carpeta de gestión",
            gestion.display()
        ));
    }
    let dir = gestion.join(".sesiones");
    match std::fs::create_dir(&dir) {
        Ok(()) => Ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(dir),
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}

/// App repo of a gestion through the projects registry (`casa` holds
/// `proyectos.toml`), when registered with a non-empty repo.
#[must_use]
pub fn repo_de_registro(gestion: &Path, casa: &Path) -> Option<String> {
    let registro = crate::registro::leer_registro(&casa.join("proyectos.toml")).ok()?;
    let real_gestion = real(gestion);
    registro.lista().into_iter().find_map(|e| {
        let g = real(Path::new(&e.gestion));
        (g == real_gestion && !e.repo.is_empty()).then(|| e.repo.clone())
    })
}

/// Ticket file (`<gestion>/*/tickets/<ticket>.md`), first in path order, if
/// any. Any direct child holding `tickets/<ticket>.md` counts: in a real
/// gestion only `epic-*` dirs hold one.
#[must_use]
pub fn ruta_ticket(gestion: &Path, ticket: &str) -> Option<PathBuf> {
    let mut hallados: Vec<PathBuf> = std::fs::read_dir(gestion)
        .ok()?
        .flatten()
        .map(|e| e.path().join("tickets").join(format!("{ticket}.md")))
        .filter(|p| p.is_file())
        .collect();
    hallados.sort();
    hallados.into_iter().next()
}

/// Mailbox root of a gestion (`<gestion>/inbox`).
#[must_use]
pub fn raiz_inbox(gestion: &Path) -> PathBuf {
    gestion.join("inbox")
}

/// Inbox of the declared gestion of `project`.
#[must_use]
pub fn inbox_de(project: &Path) -> PathBuf {
    gestion_declarada(project).join("inbox")
}

/// Directory whose config governs `desde`: from a file its dirname, then up
/// while no config file names it; the git checkout holding it is still
/// checked, nothing above it is.
#[must_use]
pub fn resolver_base(desde: &Path) -> PathBuf {
    let mut nivel = if desde.is_file() {
        desde
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| desde.to_path_buf())
    } else {
        desde.to_path_buf()
    };
    loop {
        if [RUTA_CONFIG, RUTA_LOCAL]
            .iter()
            .any(|nombre| nivel.join(nombre).is_file())
        {
            return nivel;
        }
        if nivel.join(".git").exists() {
            return nivel;
        }
        match nivel.parent() {
            Some(padre) => nivel = padre.to_path_buf(),
            None => return nivel,
        }
    }
}

/// A relative `head/rest` whose head is a gestion folder absent from the
/// worktree becomes absolute under gestion; anything else passes through.
#[must_use]
pub fn rutas_de_gestion(texto: &str, gestion: &str, worktree: &str) -> String {
    let cs: Vec<char> = texto.chars().collect();
    let mut out = String::with_capacity(texto.len());
    let mut i = 0;
    while i < cs.len() {
        let previo_libre = i == 0 || {
            let p = cs[i - 1];
            !(relay_core::texto::es_palabra(p) || matches!(p, '/' | '.' | '~' | ':' | '-'))
        };
        if previo_libre && (cs[i].is_ascii_alphanumeric() || cs[i] == '_') {
            let mut j = i + 1;
            while j < cs.len()
                && (relay_core::texto::es_palabra(cs[j]) || matches!(cs[j], '.' | '-'))
            {
                j += 1;
            }
            if j < cs.len() && cs[j] == '/' {
                let cabeza: String = cs[i..j].iter().collect();
                let mut k = j + 1;
                while k < cs.len() && !(cs[k].is_whitespace() || "`'\")]".contains(cs[k])) {
                    k += 1;
                }
                let ruta: String = cs[i..k].iter().collect();
                if Path::new(gestion).join(&cabeza).is_dir()
                    && !Path::new(worktree).join(&cabeza).exists()
                {
                    out.push_str(&format!("{}/{ruta}", gestion.trim_end_matches('/')));
                } else {
                    out.push_str(&ruta);
                }
                i = k;
                continue;
            }
        }
        out.push(cs[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::gestion_de_entorno;
    use relay_core::entorno::Entorno;
    use std::collections::HashMap;

    struct EnvDePrueba(HashMap<String, String>);

    impl Entorno for EnvDePrueba {
        fn var(&self, nombre: &str) -> Option<String> {
            self.0.get(nombre).cloned()
        }
    }

    fn env_con(pares: &[(&str, &str)]) -> EnvDePrueba {
        EnvDePrueba(
            pares
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        )
    }

    /// PUE-5: the shared two-variable gestion resolver accepts `GESTION`
    /// exactly like `AGENT_RELAY_GESTION`, with the precedence between
    /// them fixed (`AGENT_RELAY_GESTION` first); house variables never
    /// resolve a gestion.
    #[test]
    fn gestion_de_entorno_acepta_gestion_y_fija_la_precedencia() {
        assert_eq!(
            gestion_de_entorno(&env_con(&[("GESTION", "/tmp/gestion-corta")])),
            Some("/tmp/gestion-corta".to_string())
        );
        assert_eq!(
            gestion_de_entorno(&env_con(&[
                ("AGENT_RELAY_GESTION", "/tmp/gestion-larga"),
                ("GESTION", "/tmp/gestion-corta"),
            ])),
            Some("/tmp/gestion-larga".to_string())
        );
        assert_eq!(
            gestion_de_entorno(&env_con(&[
                ("AGENT_RELAY_GESTION", " "),
                ("GESTION", "/tmp/gestion-corta"),
            ])),
            Some("/tmp/gestion-corta".to_string()),
            "una en blanco no tapa a la otra"
        );
        assert_eq!(
            gestion_de_entorno(&env_con(&[
                ("AGENT_RELAY_CASA", "/tmp/casa"),
                ("AGENT_RELAY_DIR", "/tmp/casa-vieja"),
            ])),
            None,
            "las variables de casa nunca son gestión"
        );
    }
}
