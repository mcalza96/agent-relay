//! An owner action needs a decision that cites it (RUST-66 B): ports
//! `roles.exigir_decision_dueno`, `autorizacion_citada`, `decision_citada`,
//! `roles_con_autoriza`, `config_autoriza` and `projects.repo_de`. A typed
//! authorization (`--pide <tipo>`) counts when a mailbox with
//! `autoriza:<tipo>` answered its `M-NNN`; else the motive must cite an
//! `M-`/`D-` id present in a decision or mailbox that names the action.

use relay_avisos::autorizacion::{es_copia, grupo_copia};
use relay_config::proyecto::{self, ProyectoConfig};
use relay_config::roles::{self, RolEntrada};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The config that governs `desde` and whether a file declares it.
fn config_con_ruta(desde: &Path) -> Result<Option<ProyectoConfig>, String> {
    let mut d = desde.to_path_buf();
    loop {
        if d.join(".agent-relay").is_dir() || d.join(".scrum.toml").is_file() {
            return proyecto::leer(&d).map(Some).map_err(|e| e.to_string());
        }
        if d.join(".git").exists() || !d.pop() {
            return Ok(None);
        }
    }
}

fn roles_de(cfg: Option<&ProyectoConfig>) -> HashMap<String, RolEntrada> {
    cfg.map(ProyectoConfig::roles_vigentes).unwrap_or_default()
}

fn declara_autoriza(r: &HashMap<String, RolEntrada>) -> bool {
    r.values()
        .any(|e| e.acciones.iter().any(|a| a.starts_with("autoriza:")))
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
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
            p.join(".agent-relay/proyecto.toml").is_file()
                || p.join(".agent-relay/local.toml").is_file()
                || p.join(".scrum.toml").is_file()
        })
        .collect();
    repos.sort();
    for repo in repos {
        let Some(g) = proyecto::leer(&repo).ok().and_then(|c| c.gestion) else {
            continue;
        };
        if real(&repo.join(g)) == real(gestion) {
            return real(&repo);
        }
    }
    gestion.to_path_buf()
}

/// Roles that rule `autoriza:*`: the call's config, else the repo that
/// declares this gestion.
fn roles_autoriza(base: &Path) -> HashMap<String, RolEntrada> {
    let propios = roles_de(config_con_ruta(base).ok().flatten().as_ref());
    if declara_autoriza(&propios) {
        return propios;
    }
    let gestion = if base.file_name().is_some_and(|n| n == "inbox") {
        base.parent().unwrap_or(base)
    } else {
        base
    };
    let repo = repo_de(gestion, gestion.parent().unwrap_or(gestion));
    if real(&repo) != real(gestion) {
        let otros = roles_de(config_con_ruta(&repo).ok().flatten().as_ref());
        if declara_autoriza(&otros) {
            return otros;
        }
    }
    propios
}

/// Mailboxes of the roles that hold `accion`, with no role filtered.
///
/// FLUJO-BLOQUEO-SOLO-PM: the PO exclusion lives only at the dev-`[bloqueo]`
/// copy site (`routing.py::_copiar_bloqueo_al_decisor`), never here: `tecnica`
/// and `po` share a mailbox in the real gestion, and filtering it here would
/// also silence the technical delegation that `--pide` and
/// `autorizacion_citada` (registrar/aprobar/mergear) rely on.
#[must_use]
pub fn roles_con_autoriza(accion: &str, base: &Path) -> Vec<String> {
    let r = if accion.starts_with("autoriza:") {
        roles_autoriza(base)
    } else {
        roles_de(config_con_ruta(base).ok().flatten().as_ref())
    };
    r.iter()
        .filter(|(_, e)| e.acciones.iter().any(|a| a == accion))
        .filter_map(|(rol, _)| roles::buzon_de_rol(&r, rol).map(str::to_string))
        .collect()
}

/// `(mailbox, id, sender, text)` of every `| M-N | … |` row under `root`.
pub(crate) fn filas_buzon(root: &Path) -> Vec<(String, String, String, String)> {
    let mut nombres: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    nombres.sort();
    let mut filas = Vec::new();
    for ruta in nombres {
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        let buzon = ruta
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for linea in texto.lines() {
            let Some(resto) = linea.strip_prefix('|') else {
                continue;
            };
            let celdas: Vec<&str> = resto.split('|').collect();
            if celdas.len() < 5 {
                continue;
            }
            let id = celdas[0].trim();
            if !es_id(id, "M-") {
                continue;
            }
            filas.push((
                buzon.clone(),
                id.to_string(),
                celdas[1].trim().to_string(),
                celdas[3].trim().to_string(),
            ));
        }
    }
    filas
}

fn es_id(t: &str, prefijo: &str) -> bool {
    t.strip_prefix(prefijo)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Every `M-N` (or also `D-N` with `con_d`) standing as a word in `texto`.
fn ids(texto: &str, con_d: bool) -> Vec<String> {
    let b = texto.as_bytes();
    let mut fuera = Vec::new();
    for (i, _) in texto.match_indices('-') {
        let Some(&letra) = i.checked_sub(1).and_then(|j| b.get(j)) else {
            continue;
        };
        if !(letra == b'M' || (con_d && letra == b'D')) {
            continue;
        }
        let antes_ok = i < 2 || !(b[i - 2].is_ascii_alphanumeric() || b[i - 2] == b'_');
        let fin = b[i + 1..]
            .iter()
            .position(|c| !c.is_ascii_digit())
            .map_or(b.len(), |p| i + 1 + p);
        let despues_ok = b
            .get(fin)
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'));
        if antes_ok && fin > i + 1 && despues_ok {
            fuera.push(texto[i - 1..fin].to_string());
        }
    }
    fuera
}

/// `autorizacion tipo=T ticket=K head=H PM=P motivo=` inside a row text.
fn marca(texto: &str) -> Option<(String, String)> {
    let bajo = texto.to_lowercase();
    let i = bajo.find("autorizacion tipo=")?;
    let campos: Vec<&str> = texto[i + "autorizacion ".len()..]
        .split_whitespace()
        .take(5)
        .collect();
    let valor = |k: &str, j: usize| {
        campos
            .get(j)
            .and_then(|c| c.split_once('='))
            .filter(|(n, v)| n.eq_ignore_ascii_case(k) && !v.is_empty())
            .map(|(_, v)| v.to_string())
    };
    valor("pm", 3)?;
    campos
        .get(4)
        .filter(|c| c.to_lowercase().starts_with("motivo="))?;
    valor("head", 2)?;
    Some((valor("tipo", 0)?, valor("ticket", 1)?))
}

/// `(state, mid)`: ok | otro-tipo | otro-ticket | sin-respuesta | sin-cita.
#[must_use]
pub fn autorizacion_citada(
    root: &Path,
    tipo: &str,
    ticket: Option<&str>,
    motivo: &str,
    base: &Path,
) -> (&'static str, String) {
    let filas = filas_buzon(root);
    let mut solicitadas: HashMap<&str, (&str, String, String)> = HashMap::new();
    for (buzon, mid, _, texto) in &filas {
        if let Some((t, k)) = marca(texto) {
            solicitadas.insert(mid, (buzon, t, k));
        }
    }
    let autorizados = roles_con_autoriza(&format!("autoriza:{tipo}"), base);
    for mid in ids(motivo, false) {
        let Some((buzon, tipo_citado, ticket_citado)) = solicitadas.get(mid.as_str()) else {
            continue;
        };
        if tipo_citado != tipo {
            return ("otro-tipo", mid);
        }
        if ticket.is_some_and(|t| t != ticket_citado) {
            return ("otro-ticket", mid);
        }
        // M-2924: la respuesta puede citar la copia BLOQUEO-AL-DECISOR en vez
        // del original (y viceversa); la copia misma nunca cuenta como
        // respuesta y la solicitud se sigue excluyendo por buzón + id.
        let pares: Vec<(&str, &str, &str)> = filas
            .iter()
            .map(|(b, i, _, t)| (b.as_str(), i.as_str(), t.as_str()))
            .collect();
        let respondida = grupo_copia(&pares, buzon, &mid).iter().any(|(pb, pm)| {
            filas.iter().any(|(b, i, remitente, texto)| {
                !(b == pb && i == pm)
                    && !es_copia(texto)
                    && autorizados.contains(remitente)
                    && ids(texto, false).contains(pm)
            })
        });
        return (if respondida { "ok" } else { "sin-respuesta" }, mid);
    }
    ("sin-cita", String::new())
}

fn md_en(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    v.sort();
    v
}

/// Whether an owner decision cited by `motivo` names `accion`.
#[must_use]
pub fn decision_citada(root: &Path, accion: &str, motivo: &str) -> bool {
    let citados = ids(motivo, true);
    if motivo.trim().is_empty() || citados.is_empty() {
        return false;
    }
    let token = accion.replace("--", "");
    let mut archivos = md_en(&root.join("decisiones"));
    archivos.extend(md_en(&root.join("inbox")));
    archivos.iter().any(|a| {
        std::fs::read_to_string(a).is_ok_and(|t| {
            (t.contains(&token) || t.contains(accion)) && citados.iter().any(|i| t.contains(i))
        })
    })
}

/// What `exigir_decision_dueno` reads.
pub struct Exigencia<'a> {
    pub buzon: &'a str,
    pub accion: &'a str,
    pub motivo: &'a str,
    pub root: &'a Path,
    pub base: &'a Path,
    pub tipo: Option<&'a str>,
    pub ticket: Option<&'a str>,
}

/// Refuses an owner action without a decision or authorization citing it.
pub fn exigir_decision_dueno(e: &Exigencia) -> Result<(), String> {
    let Some(cfg) = config_con_ruta(e.base)? else {
        return Ok(());
    };
    let r = cfg.roles_vigentes();
    if !r.values().any(|x| x.acciones.iter().any(|a| a == e.accion)) {
        return Ok(());
    }
    roles::exigir(&r, e.buzon, e.accion).map_err(|x| x.to_string())?;
    if let Some(tipo) = e.tipo {
        let (estado, mid) = autorizacion_citada(e.root, tipo, e.ticket, e.motivo, e.base);
        match estado {
            "ok" => return Ok(()),
            "otro-tipo" => {
                return Err(format!(
                    "{}: el {mid} citado es de otro tipo, no de {tipo}",
                    e.accion
                ))
            }
            "otro-ticket" => {
                return Err(format!("{}: el {mid} citado es de otro ticket", e.accion))
            }
            "sin-respuesta" => {
                return Err(format!(
                    "{}: el {mid} citado no fue respondido por un buzón con autoriza:{tipo}",
                    e.accion
                ))
            }
            _ => {}
        }
    }
    if decision_citada(e.root, e.accion, e.motivo) {
        return Ok(());
    }
    Err(format!(
        "{} exige una decisión del dueño que lo cite (p. ej. 'OK del dueño M-NNN: motivo', \
         o una autorización --pide {} respondida por su rol)",
        e.accion,
        e.tipo.unwrap_or(e.accion)
    ))
}
