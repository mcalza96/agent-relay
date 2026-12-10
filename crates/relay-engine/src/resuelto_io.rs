//! Disk/network side of resolved-reference evidence (IO half of
//! `messaging.resuelto`; decisions stay pure in `relay_avisos::resuelto`).
//! `gh`, `git` and a `STATUS.md` scan fail open to `None`, like Python.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use relay_avisos::resuelto::{ClaveCurso, Evidencia};
use serde_json::Value;

/// `gh pr view` state of the PR, lowercased; `None` when `gh` fails.
pub fn pr_estado(repo: &str, num: u64) -> Option<String> {
    let salida = std::process::Command::new("gh")
        .args([
            "pr",
            "view",
            &num.to_string(),
            "--repo",
            repo,
            "--json",
            "state",
        ])
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    let valor: Value = serde_json::from_slice(&salida.stdout).ok()?;
    Some(
        valor
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase(),
    )
}

/// Local directory of the reference repo (`_repo_path`: sibling wins, else `root`).
pub fn repo_camino(repo: &str, root: &Path) -> PathBuf {
    let base = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    if repo.is_empty() {
        return base;
    }
    let nombre = repo.rsplit('/').next().unwrap_or(repo);
    let candidato = base
        .parent()
        .map(|p| p.join(nombre))
        .unwrap_or_else(|| base.clone());
    if candidato.join(".git").is_dir() {
        candidato
    } else {
        base
    }
}

/// Whether `sha` is an ancestor of `origin/main` in the reference repo.
pub fn es_ancestro(repo: &str, sha: &str, root: &Path) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(repo_camino(repo, root))
        .args(["merge-base", "--is-ancestor", sha, "origin/main"])
        .output()
        .is_ok_and(|s| s.status.success())
}

/// PRs merged per local receipts (`closed` + number), without new network.
pub fn prs_mergeadas(root: &Path) -> HashSet<u64> {
    let mut salida = HashSet::new();
    for (_, datos) in recibos_de(root) {
        if datos.get("status").and_then(Value::as_str) != Some("closed") {
            continue;
        }
        if let Some(pr) = datos.get("pr").and_then(Value::as_u64) {
            salida.insert(pr);
        }
    }
    salida
}

/// `(pid, receipt)` of every legible `.delivery`, live or archived.
///
/// The files stay the enumeration; rows the base knows without a file join
/// in from `deliveries` (same table behind `vivos` and `mostrar_recibos`,
/// without their live-only filter: merged PRs are closed receipts). With the
/// single writer both copies agree; the base wins when they disagree.
pub fn recibos_de(root: &Path) -> Vec<(String, Value)> {
    let mut salida = recibos_de_archivos(root);
    let Some(base) = crate::recibos_base::abrir(root) else {
        return salida;
    };
    let Ok(filas) = relay_log::deliveries(&base) else {
        return salida;
    };
    let en_archivo: std::collections::BTreeSet<&str> =
        salida.iter().map(|(pid, _)| pid.as_str()).collect();
    let mut resto: Vec<(String, Value)> = filas
        .into_iter()
        .filter(|(id, _)| !en_archivo.contains(id.as_str()))
        .collect();
    resto.sort_by(|a, b| a.0.cmp(&b.0));
    salida.extend(resto);
    salida
}

/// The file walk behind [`recibos_de`]: live `*.delivery` plus `archivo/**`.
fn recibos_de_archivos(root: &Path) -> Vec<(String, Value)> {
    let lanzar = root.join(".lanzar");
    let mut rutas = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&lanzar) {
        rutas.extend(
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("delivery")),
        );
    }
    let mut pila = vec![lanzar.join("archivo")];
    while let Some(dir) = pila.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entrada in rd.flatten() {
            let camino = entrada.path();
            if camino.is_dir() {
                pila.push(camino);
            } else if camino.extension().and_then(|e| e.to_str()) == Some("delivery") {
                rutas.push(camino);
            }
        }
    }
    rutas.sort();
    rutas
        .into_iter()
        .filter_map(|ruta| {
            let texto = std::fs::read_to_string(&ruta).ok()?;
            let datos: Value = serde_json::from_str(&texto).ok()?;
            if !datos.is_object() {
                return None;
            }
            let pid = datos
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    ruta.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string()
                });
            Some((pid, datos))
        })
        .collect()
}

/// Ticket state from the `STATUS.md` scan (`_estado_ticket`); `None` unreadable.
pub fn estado_ticket(ticket: &str, root: &Path) -> Option<String> {
    let base = std::path::absolute(root)
        .unwrap_or_else(|_| root.to_path_buf())
        .parent()
        .map(Path::to_path_buf)?;
    let mut patrones: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&base) {
        for entrada in rd.flatten() {
            let status = entrada.path().join("STATUS.md");
            if status.is_file() {
                patrones.push(status);
            }
        }
    }
    patrones.sort();
    for ruta in patrones {
        let texto = std::fs::read_to_string(&ruta).unwrap_or_default();
        for linea in texto.lines() {
            if !contiene_palabra(linea, ticket) {
                continue;
            }
            let celdas: Vec<&str> = linea.split('|').collect();
            if let Some(estado) = celdas.get(3).map(|c| c.trim()).filter(|c| !c.is_empty()) {
                let primero: String = estado
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_lowercase();
                return Some(primero);
            }
        }
    }
    None
}

/// Word-boundary match, like Python's `\b{ticket}\b` over the line.
fn contiene_palabra(linea: &str, ticket: &str) -> bool {
    let mut desde = 0;
    while let Some(pos) = linea[desde..].find(ticket) {
        let ini = desde + pos;
        let fin = ini + ticket.len();
        let antes = linea[..ini]
            .chars()
            .next_back()
            .is_none_or(|c| !es_palabra(c));
        let despues = linea[fin..].chars().next().is_none_or(|c| !es_palabra(c));
        if antes && despues {
            return true;
        }
        desde = fin;
    }
    false
}

fn es_palabra(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// PR evidence, one query per PR per pass via `memo` (`red = false`: local).
pub fn evidencia_pr(
    repo: &str,
    num: u64,
    sha: Option<&str>,
    root: &Path,
    red: bool,
    memo: &mut HashMap<(String, u64), String>,
) -> Option<Evidencia> {
    if num == 0 {
        let sha = sha.filter(|s| !s.is_empty())?;
        return es_ancestro(repo, sha, root).then(|| {
            let donde = if repo.is_empty() {
                repo_camino("", root).display().to_string()
            } else {
                repo.to_string()
            };
            Evidencia(format!("sha {sha} en origin/main de {donde}"))
        });
    }
    let clave = (repo.to_string(), num);
    if !memo.contains_key(&clave) {
        let estado = if red {
            pr_estado(repo, num)?
        } else if prs_mergeadas(root).contains(&num) {
            "merged".to_string()
        } else {
            "open".to_string()
        };
        memo.insert(clave.clone(), estado);
    }
    match memo.get(&clave).map(String::as_str) {
        Some("merged" | "closed") => {
            let estado = memo.get(&clave).cloned().unwrap_or_default();
            Some(Evidencia(format!("PR {repo}#{num} {estado}")))
        }
        _ => {
            let sha = sha.filter(|s| !s.is_empty())?;
            es_ancestro(repo, sha, root)
                .then(|| Evidencia(format!("sha {sha} en origin/main de {repo}")))
        }
    }
}

/// Ticket evidence from the `STATUS.md` scan next to `root`.
pub fn evidencia_ticket(ticket: &str, root: &Path) -> Option<Evidencia> {
    let estado = estado_ticket(ticket, root)?;
    matches!(estado.as_str(), "closed" | "dropped")
        .then(|| Evidencia(format!("ticket {ticket} {estado}")))
}

/// `[encargo]` rows after `desde`: `(mailbox, id, text)` over the inbox.
pub fn posteriores(root: &Path, desde_epoch: f64) -> Vec<(String, String, String)> {
    let mut salida = Vec::new();
    let cajas = relay_notify::mailboxes(root).unwrap_or_default();
    for buzon in cajas {
        let ruta = root.join(format!("{buzon}.md"));
        let texto = std::fs::read_to_string(&ruta).unwrap_or_default();
        for mensaje in relay_notify::format::parse(&texto) {
            if !es_encargo(&mensaje.text) {
                continue;
            }
            if relay_avisos::ruteo::SISTEMA.contains(&mensaje.sender.as_str()) {
                continue;
            }
            let cuando = relay_notify::mailbox::seconds(&mensaje.sent).map(|s| s as f64);
            if cuando.is_some_and(|t| t > desde_epoch) {
                salida.push((buzon.clone(), mensaje.id.clone(), mensaje.text.clone()));
            }
        }
    }
    salida
}

/// `[encargo]` prefix, case-insensitive.
fn es_encargo(texto: &str) -> bool {
    let resto = texto.trim_start();
    resto.len() > 9
        && resto[..9].eq_ignore_ascii_case("[encargo]")
        && resto[9..].chars().next().is_none_or(|c| c.is_whitespace())
}

/// Index keys `(mid, mailbox)` of the in-progress fact for `clave`.
pub fn mids_en_curso(root: &Path, clave: &ClaveCurso) -> Vec<(String, String)> {
    let objeto = format!("{}#{}", clave.repo, clave.num);
    let head = clave.sha.clone().unwrap_or_default();
    let texto = std::fs::read_to_string(root.join(".hechos.jsonl")).unwrap_or_default();
    texto
        .lines()
        .filter_map(|linea| serde_json::from_str::<Value>(linea).ok())
        .filter(|fila| {
            fila.get("hecho")
                .is_some_and(|h| !h.is_null() && h != false && h != "")
                && fila.get("objeto").and_then(Value::as_str) == Some(objeto.as_str())
                && fila.get("head").and_then(Value::as_str).unwrap_or_default() == head
        })
        .filter_map(|fila| {
            Some((
                fila.get("mid")?.as_str()?.to_string(),
                fila.get("buzon")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

/// Live returns on this sha: `(pid, pm, true)` with a recent wake.
pub fn devoluciones(root: &Path, sha: &str, ahora_epoch: f64) -> Vec<(String, String, bool)> {
    if sha.is_empty() {
        return Vec::new();
    }
    let vivo_min = crate::avisos_real::config_de(root).topes.pm_vivo_min;
    let wakes = std::fs::read(root.join(".wakes.log")).unwrap_or_default();
    let cola = crate::despertar_log::cola_log(&wakes);
    let mut salida = Vec::new();
    for (pid, datos) in recibos_de(root) {
        let toca = datos.get("pr_head").and_then(|v| v.as_str()) == Some(sha)
            || datos.get("commit").and_then(|v| v.as_str()) == Some(sha);
        if !toca || !devuelve(&datos) {
            continue;
        }
        let Some(pm) = datos.get("pm").and_then(Value::as_str) else {
            continue;
        };
        let reciente = crate::despertar_log::ultimo_despertar(cola, pm)
            .is_some_and(|ultimo| ahora_epoch - ultimo < vivo_min * 60.0);
        if reciente {
            salida.push((pid, pm.to_string(), true));
        }
    }
    salida
}

/// `deriva_returned(recibo, False)`.
fn devuelve(datos: &Value) -> bool {
    use crate::revisar::{deriva_returned, Recibo, Revision};
    let revision = datos.get("revision").and_then(|r| {
        r.as_object().map(|rev| Revision {
            veredicto: rev
                .get("veredicto")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            commit: rev
                .get("commit")
                .and_then(Value::as_str)
                .map(str::to_string),
            motivo: rev
                .get("motivo")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    });
    deriva_returned(&Recibo {
        id: datos
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        commit: datos
            .get("commit")
            .and_then(Value::as_str)
            .map(str::to_string),
        revision,
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn repo_camino_hermano_gana_y_raro_cae_a_root() {
        let dir = tempfile::Builder::new()
            .prefix("resuelto-io-repo-")
            .tempdir()
            .expect("tempdir");
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).expect("root");
        let hermano = dir.path().join("r");
        std::fs::create_dir_all(hermano.join(".git")).expect("hermano");
        assert_eq!(repo_camino("o/r", &root), hermano);
        assert_eq!(repo_camino("", &root), root);
    }

    #[test]
    fn estado_ticket_lee_primera_celda_tras_el_ticket() {
        let dir = tempfile::Builder::new()
            .prefix("resuelto-io-ticket-")
            .tempdir()
            .expect("tempdir");
        let gest = dir.path().join("g");
        std::fs::create_dir_all(gest.join("epica")).expect("epica");
        std::fs::write(
            gest.join("epica").join("STATUS.md"),
            "| ABC-123 | x | closed hecho |\n| ABC-9 | x | open noted |\n",
        )
        .expect("status");
        let inbox = gest.join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        assert_eq!(estado_ticket("ABC-123", &inbox).as_deref(), Some("closed"));
        assert_eq!(estado_ticket("ABC-9", &inbox).as_deref(), Some("open"));
        assert_eq!(estado_ticket("ABC-404", &inbox), None);
        assert_eq!(
            evidencia_ticket("ABC-123", &inbox),
            Some(Evidencia("ticket ABC-123 closed".to_string()))
        );
        assert_eq!(evidencia_ticket("ABC-9", &inbox), None);
    }
}
