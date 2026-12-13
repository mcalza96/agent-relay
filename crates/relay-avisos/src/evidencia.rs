//! Evidence for the finished-dev notice: last turn, shell commands,
//! commits and pending jobs from the opencode store, the `reported` STATUS
//! cell, the expected artifact and the fresh-job wait. Pure reads; the pass
//! in `terminados` decides.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use relay_harness::sesion::{Estado, ObservarSesion, Opencode};

/// Fresh-job wait, ms (the default of `umbrales.json` / `[topes]`).
pub const JOB_TOPE_MS: i64 = 1_800_000;

/// The last turn the store shows: stamp, user text and shell commands.
#[derive(Debug, Clone, Default)]
pub struct Turno {
    pub vivo: bool,
    pub prompt: String,
    pub shell: Vec<String>,
}

/// What the finished-dev pass reads from the session store.
pub trait Sesiones {
    /// Session state; `None` when the store cannot answer (fail-closed).
    fn estado(&self, sesion: &str) -> Option<Estado>;
    /// Last turn; empty (not alive) when the session is archived.
    fn turno(&self, sesion: &str) -> Turno;
    /// SHAs the session committed.
    fn commits(&self, sesion: &str) -> Vec<String>;
    /// A job without a closing synthetic: its id and last activity (ms).
    fn trabajo(&self, sesion: &str) -> Option<(String, i64)>;
}

/// The opencode store: states through `relay_harness`, turns and jobs
/// through the store SQL.
pub struct Tienda {
    db: PathBuf,
    observador: Opencode,
}

impl Tienda {
    /// Store from the environment (`OPENCODE_DB`, else the default path).
    #[must_use]
    pub fn del_entorno(entorno: &dyn relay_core::entorno::Entorno) -> Option<Self> {
        Opencode::del_entorno(entorno).map(|observador| {
            let db = observador.ruta().to_path_buf();
            Self { db, observador }
        })
    }

    /// Store at `db` (tests).
    #[must_use]
    pub fn en(db: PathBuf) -> Self {
        Self {
            observador: Opencode::en(db.clone()),
            db,
        }
    }

    fn abrir(&self) -> Option<Connection> {
        let base = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let _ = base.busy_timeout(std::time::Duration::from_secs(5));
        Some(base)
    }
}

fn texto_fila(fila: &rusqlite::Row<'_>, i: usize) -> String {
    fila.get::<_, Option<String>>(i)
        .unwrap_or_default()
        .unwrap_or_default()
}

impl Sesiones for Tienda {
    fn estado(&self, sesion: &str) -> Option<Estado> {
        self.observador.estado(sesion).ok()
    }

    fn turno(&self, sesion: &str) -> Turno {
        let Some(base) = self.abrir() else {
            return Turno::default();
        };
        let prompt: String = base
            .query_row(
                "select data from session_message where session_id = ?1 and type = 'user'
             order by time_created desc limit 1",
                [sesion],
                |f| Ok(texto_fila(f, 0)),
            )
            .unwrap_or_default();
        let shell: Vec<String> = comandos(&base, sesion)
            .into_iter()
            .map(|(c, _)| c)
            .collect();
        let mut stamp: Option<i64> = None;
        for columna in ["time_updated", "time_created"] {
            stamp = base
                .query_row(
                    &format!("select max({columna}) from session_message where session_id = ?1"),
                    [sesion],
                    |f| f.get(0),
                )
                .ok()
                .flatten();
            if stamp.is_some() {
                break;
            }
        }
        Turno {
            vivo: stamp.is_some(),
            prompt: texto_usuario(&prompt),
            shell,
        }
    }

    fn commits(&self, sesion: &str) -> Vec<String> {
        let Some(base) = self.abrir() else {
            return Vec::new();
        };
        let mut shas = Vec::new();
        for (cmd, salida) in comandos(&base, sesion) {
            if es_commit(&cmd) {
                shas.extend(shas_de(&salida));
            }
        }
        shas.sort();
        shas.dedup();
        shas
    }

    fn trabajo(&self, sesion: &str) -> Option<(String, i64)> {
        let base = self.abrir()?;
        let mut stmt = base
            .prepare(
                "select type, time_created, data from session_message where session_id = ?1
             and (data like '%shellID%' or data like '%jobID%')",
            )
            .ok()?;
        let filas = stmt
            .query_map([sesion], |f| {
                Ok((
                    texto_fila(f, 0),
                    f.get::<_, i64>(1).unwrap_or(0),
                    texto_fila(f, 2),
                ))
            })
            .ok()?;
        let (mut lanzados, mut ultima, mut cerrados): (
            Vec<String>,
            HashMap<String, i64>,
            HashSet<String>,
        ) = (Vec::new(), HashMap::new(), HashSet::new());
        for (tipo, creado, datos) in filas.flatten() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&datos) else {
                continue;
            };
            if tipo == "assistant" {
                for job in trabajos_lanzados(&v) {
                    ultima
                        .entry(job.clone())
                        .and_modify(|t| *t = (*t).max(creado))
                        .or_insert(creado);
                    if !lanzados.contains(&job) {
                        lanzados.push(job);
                    }
                }
            } else if tipo == "synthetic" {
                let Some(job) = v
                    .get("metadata")
                    .and_then(|m| m.get("jobID"))
                    .and_then(|j| j.as_str())
                else {
                    continue;
                };
                cerrados.insert(job.to_string());
                ultima
                    .entry(job.to_string())
                    .and_modify(|t| *t = (*t).max(creado))
                    .or_insert(creado);
            }
        }
        lanzados
            .into_iter()
            .find(|j| !cerrados.contains(j))
            .map(|j| (j.clone(), ultima.get(&j).copied().unwrap_or(0)))
    }
}

/// `(command, output)` of every shell tool call the session ran.
fn comandos(base: &Connection, sid: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let filas = base
        .prepare("select data from session_message where session_id = ?1 and type = 'assistant'")
        .and_then(|mut s| {
            s.query_map([sid], |f| f.get::<_, String>(0))
                .map(|f| f.collect::<Vec<_>>())
        });
    for datos in filas.unwrap_or_default().into_iter().flatten() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&datos) else {
            continue;
        };
        let partes = v
            .get("content")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        for parte in partes {
            if parte.get("type").and_then(|t| t.as_str()) != Some("tool") {
                continue;
            }
            let estado = parte.get("state").cloned().unwrap_or_default();
            let Some(cmd) = estado
                .get("input")
                .and_then(|i| i.get("command"))
                .and_then(|c| c.as_str())
            else {
                continue;
            };
            out.push((
                cmd.to_string(),
                match estado.get("content") {
                    Some(serde_json::Value::Array(t)) => t
                        .iter()
                        .filter_map(|t| t.get("text").and_then(|t| t.as_str()))
                        .collect(),
                    Some(serde_json::Value::String(t)) => t.clone(),
                    _ => String::new(),
                },
            ));
        }
    }
    out
}

/// The user text of a stored message: a non-empty `text` wins, an empty one
/// falls back to the `content` parts, and non-JSON reads as the raw row.
#[must_use]
pub fn texto_usuario(datos: &str) -> String {
    if datos.is_empty() {
        return String::new();
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(datos) else {
        return datos.to_string();
    };
    if let Some(t) = v.get("text").and_then(|t| t.as_str()) {
        if !t.is_empty() {
            return t.to_string();
        }
    }
    v.get("content")
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

/// Shell words of `s` (`\b` words, like the Python `re`).
fn palabras(s: &str) -> Vec<&str> {
    s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .collect()
}

/// Whether `cmd` runs `git ... commit` in one command segment.
fn es_commit(cmd: &str) -> bool {
    cmd.split(['|', ';', '&', '\n']).any(|trozo| {
        let ws = palabras(trozo);
        ws.iter()
            .position(|w| *w == "git")
            .is_some_and(|g| ws.iter().skip(g + 1).any(|w| *w == "commit"))
    })
}

/// SHAs of the `[branch sha]` lines `git commit` prints, in order.
fn shas_de(salida: &str) -> Vec<String> {
    let mut shas = Vec::new();
    for linea in salida.lines() {
        let Some(resto) = linea.trim_start().strip_prefix('[') else {
            continue;
        };
        let Some(fin) = resto.find(']') else { continue };
        let (rama, sha) = match resto[..fin].split_once(' ') {
            Some(p) => p,
            None => continue,
        };
        let rama_limpia = !rama.is_empty() && !rama.bytes().any(|b| b == b' ' || b == b'\t');
        if !rama_limpia
            || !(7..=40).contains(&sha.len())
            || !sha.bytes().all(|b| b.is_ascii_hexdigit())
        {
            continue;
        }
        if !shas.contains(&sha.to_string()) {
            shas.push(sha.to_string());
        }
    }
    shas
}

/// `shellID`s the assistant tools of a message launched.
fn trabajos_lanzados(v: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    let partes = v
        .get("content")
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default();
    for parte in partes {
        if parte.get("type").and_then(|t| t.as_str()) != Some("tool") {
            continue;
        }
        if let Some(job) = parte
            .get("state")
            .and_then(|e| e.get("metadata"))
            .and_then(|m| m.get("shellID"))
            .and_then(|j| j.as_str())
            .filter(|j| !j.is_empty())
        {
            out.push(job.to_string());
        }
    }
    out
}

/// Whether `shell` shows the dev sending to its PM (a `[listo]` mention is not a notice).
#[must_use]
pub fn escribio_a_pm(shell: &[String], buzon: &str) -> bool {
    shell
        .iter()
        .any(|c| c.contains("inbox send") && envia_a(c, buzon) && !c.contains("[listo]"))
}

/// `--to[ =]['"]?<buzon>` past a word boundary.
fn envia_a(cmd: &str, buzon: &str) -> bool {
    let mut resto = cmd;
    while let Some(i) = resto.find("--to") {
        let mut tras = &resto[i + 4..];
        tras = tras.strip_prefix([' ', '=']).unwrap_or(tras);
        tras = tras.strip_prefix(['\'', '"']).unwrap_or(tras);
        if tras.strip_prefix(buzon).is_some_and(|cola| {
            cola.chars()
                .next()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'))
        }) {
            return true;
        }
        resto = tras;
    }
    false
}

/// Summary of the last turn for the notice.
#[must_use]
pub fn ultimo_mensaje(turno: &Turno) -> String {
    let plano: String = turno
        .prompt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let texto = if plano.is_empty() {
        turno.shell.join(" ")
    } else {
        plano
    };
    if texto.trim().is_empty() {
        return "(sin mensaje)".to_string();
    }
    texto.chars().take(400).collect()
}

/// Fresh-job wait, ms: `umbrales.json` over the default.
#[must_use]
pub fn tope_job_ms(raiz: &Path) -> i64 {
    std::fs::read_to_string(relay_config::gestion_de(raiz).join("umbrales.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.get("job_tope_ms")
                .and_then(|n| n.as_f64())
                .map(|n| n as i64)
        })
        .filter(|n| *n >= 0)
        .unwrap_or(JOB_TOPE_MS)
}

/// Known STATUS states, longest first (like the Python table parser).
const CONOCIDOS: [&str; 7] = [
    "in progress",
    "reported",
    "deferred",
    "dropped",
    "returned",
    "closed",
    "pending",
];

/// Cells of a `| a | b |` row; `None` outside a table row.
fn celdas(linea: &str) -> Option<Vec<String>> {
    if !linea.trim().starts_with('|') {
        return None;
    }
    let (mut cs, mut actual, mut esc) = (Vec::new(), String::new(), false);
    for c in linea.trim().chars() {
        if esc {
            actual.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '|' {
            cs.push(actual.trim().to_string());
            actual = String::new();
        } else {
            actual.push(c);
        }
    }
    cs.push(actual.trim().to_string());
    if cs.first().is_some_and(String::is_empty) {
        cs.remove(0);
    }
    if cs.last().is_some_and(String::is_empty) {
        cs.pop();
    }
    (!cs.is_empty()).then_some(cs)
}

/// The state a cell opens with, if it is a known one.
fn estado_de(celda: &str) -> Option<&str> {
    let texto = celda.trim().trim_matches('*').trim();
    CONOCIDOS.iter().find_map(|e| {
        texto.strip_prefix(e).filter(|cola| {
            cola.chars()
                .next()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        })?;
        Some(*e)
    })
}

/// Whether the ticket's STATUS row reads `reported` (the cell wins).
#[must_use]
pub fn reportado(gestion: &Path, ticket: Option<&str>) -> bool {
    let Some(t) = ticket.filter(|t| !t.is_empty() && *t != "?") else {
        return false;
    };
    let Ok(rd) = std::fs::read_dir(gestion) else {
        return false;
    };
    for entrada in rd.flatten() {
        if !entrada.file_name().to_string_lossy().starts_with("epic-") || !entrada.path().is_dir() {
            continue;
        }
        let Ok(archivos) = std::fs::read_dir(entrada.path()) else {
            continue;
        };
        for archivo in archivos.flatten() {
            let nombre = archivo.file_name().to_string_lossy().into_owned();
            if nombre != "STATUS.md" && !(nombre.starts_with("STATUS-") && nombre.ends_with(".md"))
            {
                continue;
            }
            for linea in std::fs::read_to_string(archivo.path())
                .unwrap_or_default()
                .lines()
            {
                let Some(mut cs) = celdas(linea) else {
                    continue;
                };
                if cs.len() < 2 || (cs[0] != t && !cs[0].starts_with(&format!("{t} "))) {
                    continue;
                }
                while cs.len() < 4 {
                    cs.push(String::new());
                }
                if estado_de(&cs[3]) == Some("reported") || cs[1..4].iter().any(|c| c == "reported")
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Whether `patron` (`*` runs) matches `nombre` (one path segment).
fn calza(patron: &str, nombre: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (patron.chars().collect(), nombre.chars().collect());
    let (mut pi, mut ni, mut estrella, mut marca) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && p[pi] == n[ni] {
            (pi, ni) = (pi + 1, ni + 1);
        } else if pi < p.len() && p[pi] == '*' {
            (estrella, pi, marca) = (Some(pi), pi + 1, ni);
        } else if let Some(e) = estrella {
            (pi, marca, ni) = (e + 1, marca + 1, marca + 1);
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Whether the `*` pattern matches something under `base`.
fn existe_glob(base: &Path, patron: &str) -> bool {
    let mut dirs = vec![base.to_path_buf()];
    let partes: Vec<&str> = patron.split('/').collect();
    for (i, parte) in partes.iter().enumerate() {
        let ultimo = i + 1 == partes.len();
        let mut siguientes = Vec::new();
        for dir in &dirs {
            if parte.contains('*') {
                let Ok(rd) = std::fs::read_dir(dir) else {
                    continue;
                };
                for e in rd.flatten() {
                    if calza(parte, &e.file_name().to_string_lossy())
                        && (ultimo || e.path().is_dir())
                    {
                        siguientes.push(e.path());
                    }
                }
            } else if ultimo || dir.join(parte).is_dir() {
                siguientes.push(dir.join(parte));
            }
        }
        dirs = siguientes;
    }
    !dirs.is_empty()
}

/// Whether the ticket left its expected artifact (report or launch file).
#[must_use]
pub fn artefacto(ticket: Option<&str>, gestion: &Path, expected: Option<&str>) -> bool {
    if let Some(t) = ticket.filter(|t| !t.is_empty() && *t != "?") {
        if existe_glob(gestion, &format!("epic-*/reports/{t}.md"))
            || existe_glob(gestion, &format!("epic-*/reports/{t}.*"))
        {
            return true;
        }
    }
    let Some(exp) = expected.filter(|e| !e.is_empty()) else {
        return false;
    };
    if exp.contains('*') {
        return existe_glob(gestion, exp);
    }
    let ruta = Path::new(exp);
    (if ruta.is_absolute() {
        ruta.to_path_buf()
    } else {
        gestion.join(exp)
    })
    .exists()
        || existe_glob(gestion, exp)
}

#[cfg(test)]
mod pruebas {
    use super::texto_usuario;

    #[test]
    fn stored_user_text_reads_text_then_content_parts() {
        assert_eq!(
            texto_usuario(r#"{"text":"hola","content":[{"text":"x"}]}"#),
            "hola"
        );
        assert_eq!(
            texto_usuario(r#"{"text":"","content":[{"text":"a"},{"text":"b"},7]}"#),
            "ab"
        );
        assert_eq!(texto_usuario("plain prompt"), "plain prompt");
        assert_eq!(texto_usuario("[1,2]"), "");
        assert_eq!(texto_usuario("{}"), "");
    }
}
