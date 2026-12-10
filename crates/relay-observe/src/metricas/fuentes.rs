//! One read of every source; all metrics share the window.
//!
//! Read-only over the management tree, git (injected) and `gh` (injected).
//! A source that cannot be read leaves its field empty: the metric then says
//! `sin dato`, it never estimates.

use super::fecha::Ts;
use super::mensajes::{archivos, leer_mensajes, leer_rollback, lineas_json, Mensaje};
use super::{Gh, Ventana};
use relay_git::Git;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// Directory of the delivery receipts inside `inbox/`.
pub const QUEUE_DIRNAME: &str = ".lanzar";
const REPO_POR_DEFECTO: &str = "agent-relay";

/// A merge commit of a pull request (sync merges are not counted).
#[derive(Debug, Clone)]
pub struct Merge {
    pub sha: String,
    pub ts: Option<Ts>,
    pub pr: i64,
    pub rama: String,
    pub ticket: Option<String>,
    pub entrega: Option<Value>,
}

/// A row of `.sesiones/gates.jsonl` with its parsed start.
#[derive(Debug, Clone)]
pub struct Gate {
    pub ts: Option<Ts>,
    pub dato: Value,
}

impl Gate {
    pub fn texto(&self, campo: &str) -> &str {
        self.dato.get(campo).and_then(Value::as_str).unwrap_or("")
    }
}

/// Everything the six measures read.
#[derive(Default)]
pub struct Fuentes {
    pub gestion: PathBuf,
    pub entregas: Vec<Value>,
    pub repo: Option<PathBuf>,
    pub altas: BTreeMap<String, Ts>,
    pub merges: Vec<Merge>,
    pub commits: HashMap<String, Option<Ts>>,
    pub gates: Vec<Gate>,
    pub mensajes: Vec<Mensaje>,
    pub releases: Option<Vec<Value>>,
    pub rollback: usize,
    pub head: Option<String>,
    pub cambios: Vec<(Option<Ts>, String)>,
}

/// Python truthiness of an optional JSON value.
pub fn verdad(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// `str(value)` for the fields the receipts carry.
pub fn texto_de(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".into(),
        Some(Value::String(s)) => s.clone(),
        Some(otro) => otro.to_string(),
    }
}

fn leer_entregas(gestion: &Path) -> Vec<Value> {
    // Single source (FUENTE-UNICA-R1): the id set unions the live `.delivery`
    // files with the `recibos` table, and every payload comes from
    // `mostrar_recibos` in one pass (file first, then the table row, so a
    // projected row without its file still answers). `vivos` is the liveness
    // check downstream; this list keeps every object receipt, as before.
    let inbox = gestion.join("inbox");
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut por_archivo: BTreeMap<String, Value> = BTreeMap::new();
    for ruta in archivos(&inbox.join(QUEUE_DIRNAME), "delivery") {
        let id = fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| {
                let id = v
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| ruta.file_stem().map(|n| n.to_string_lossy().into_owned()))?;
                por_archivo.entry(id.clone()).or_insert(v);
                Some(id)
            });
        if let Some(id) = id {
            ids.insert(id);
        }
    }
    // Table-only rows (projected, file pruned): the walk never sees them.
    // Read-only: never creates a missing database.
    let ruta_db = relay_log::ruta_db(&inbox);
    let base = ruta_db
        .is_file()
        .then(|| relay_log::conectar(&ruta_db).ok())
        .flatten();
    if let Some(ref base) = base {
        if let Ok(mut consulta) = base.prepare("SELECT id FROM recibos") {
            if let Ok(filas) = consulta.query_map([], |fila| fila.get::<_, String>(0)) {
                for fila in filas.flatten() {
                    ids.insert(fila);
                }
            }
        }
    }
    let validos: Vec<relay_core::ids::PedidoId> = ids
        .iter()
        .filter_map(|id| relay_core::ids::PedidoId::nuevo(id).ok())
        .collect();
    let lote = base
        .as_ref()
        .map_or_else(
            || relay_log::mostrar_recibos(None, &inbox, &validos),
            |base| relay_log::mostrar_recibos(Some(base), &inbox, &validos),
        )
        .unwrap_or_default();
    ids.into_iter()
        .filter_map(|id| {
            lote.get(&id)
                .and_then(|v| v.clone())
                .or_else(|| por_archivo.remove(&id))
        })
        .filter(Value::is_object)
        .collect()
}

fn repo_de(gestion: &Path, entregas: &[Value]) -> Option<PathBuf> {
    let mut orden: Vec<&Value> = entregas.iter().collect();
    orden.sort_by_key(|e| std::cmp::Reverse(texto_de(e.get("created"))));
    for e in orden {
        if !verdad(e.get("project")) {
            continue;
        }
        let c = PathBuf::from(texto_de(e.get("project")));
        if c.join(".git").exists() {
            return Some(c);
        }
    }
    let c = gestion.parent()?.join(REPO_POR_DEFECTO);
    c.join(".git").exists().then_some(c)
}

/// `status.py alta <TICKET>` in a commit subject.
fn ticket_de_alta(asunto: &str) -> Option<&str> {
    const CLAVE: &str = "status.py alta";
    let mut desde = 0;
    while let Some(i) = asunto[desde..].find(CLAVE) {
        let resto = &asunto[desde + i + CLAVE.len()..];
        let sin = resto.trim_start();
        if sin.len() < resto.len() && sin.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            let n = sin
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(sin.len());
            return Some(&sin[..n]);
        }
        desde += i + CLAVE.len();
    }
    None
}

/// `dev/<TICKET>--PM-` branch name: the shortest ticket that fits.
fn ticket_de_rama(rama: &str) -> Option<String> {
    let valido = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    for (i, _) in rama.match_indices("dev/") {
        let r = &rama[i + 4..];
        if !r.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            continue;
        }
        for (n, c) in r.char_indices() {
            if !valido(c) {
                break;
            }
            if n >= 1 && r[n..].starts_with("--PM-") {
                return Some(r[..n].to_string());
            }
        }
    }
    None
}

/// `Merge pull request #N from owner/branch`: number and branch.
fn pr_de_asunto(asunto: &str) -> Option<(i64, &str)> {
    let r = asunto.strip_prefix("Merge pull request #")?;
    let n = r.bytes().take_while(u8::is_ascii_digit).count();
    let pr = r[..n].parse().ok()?;
    let (dueno, rama) = r[n..].strip_prefix(" from ")?.split_once('/')?;
    let rama = rama.split_whitespace().next()?;
    (!dueno.is_empty()).then_some((pr, rama))
}

fn leer_altas(git: &dyn Git, gestion: &Path, v: &Ventana) -> BTreeMap<String, Ts> {
    let mut altas = BTreeMap::new();
    if !gestion.join(".git").exists() {
        return altas;
    }
    let desde = format!("--since={}", v.inicio.mas(-90 * 86_400).iso());
    let args = ["log", &desde, "--format=%cI|%s", "--grep=status.py alta"];
    let Ok(salida) = git.correr(gestion, &args) else {
        return altas;
    };
    for linea in salida.lines() {
        let Some((ts, asunto)) = linea.split_once('|') else {
            continue;
        };
        if let (Some(t), Some(ticket)) = (Ts::parse(ts), ticket_de_alta(asunto)) {
            let e = altas.entry(ticket.to_string()).or_insert(t);
            if t < *e {
                *e = t;
            }
        }
    }
    altas
}

fn leer_merges(git: &dyn Git, repo: &Path, v: &Ventana, entregas: &[Value]) -> Vec<Merge> {
    let desde = format!("--since={}", v.inicio.iso());
    let args = ["log", "--merges", &desde, "--format=%H|%cI|%s"];
    let salida = git.correr(repo, &args).unwrap_or_default();
    let mut merges = Vec::new();
    for linea in salida.lines() {
        let p: Vec<&str> = linea.splitn(3, '|').collect();
        let [sha, ts, asunto] = p[..] else { continue };
        let Some((pr, rama)) = pr_de_asunto(asunto) else {
            continue;
        };
        let mut m = Merge {
            sha: sha.into(),
            ts: Ts::parse(ts),
            pr,
            rama: rama.into(),
            ticket: ticket_de_rama(rama),
            entrega: None,
        };
        // Later receipts win, like the dict comprehensions of the Python.
        let por_pr = entregas
            .iter()
            .rev()
            .find(|e| verdad(e.get("pr")) && e.get("pr").and_then(Value::as_i64) == Some(pr));
        let por_rama = entregas.iter().rev().find(|e| {
            verdad(e.get("branch")) && e.get("branch").and_then(Value::as_str) == Some(rama)
        });
        if let Some(e) = por_pr.or(por_rama) {
            if verdad(e.get("ticket")) {
                m.ticket = Some(texto_de(e.get("ticket")));
            }
            m.entrega = Some(e.clone());
        }
        merges.push(m);
    }
    merges
}

fn leer_commits(
    git: &dyn Git,
    repo: Option<&Path>,
    entregas: &[Value],
) -> HashMap<String, Option<Ts>> {
    let shas: BTreeSet<String> = entregas
        .iter()
        .filter(|e| verdad(e.get("commit")))
        .map(|e| texto_de(e.get("commit")))
        .collect();
    let mut tiempos = HashMap::new();
    let Some(repo) = repo.filter(|_| !shas.is_empty()) else {
        return tiempos;
    };
    let shas: Vec<String> = shas.into_iter().collect();
    for tanda in shas.chunks(100) {
        let mut args = vec!["log", "--no-walk", "--format=%H|%cI"];
        args.extend(tanda.iter().map(String::as_str));
        for linea in git.correr(repo, &args).unwrap_or_default().lines() {
            if let Some((sha, ts)) = linea.split_once('|') {
                tiempos.insert(sha.to_string(), Ts::parse(ts));
            }
        }
    }
    tiempos
}

impl Fuentes {
    /// Reads every source once. `repo` overrides the discovered repository.
    pub fn reunir(
        gestion: &Path,
        repo: Option<&Path>,
        v: &Ventana,
        git: &dyn Git,
        gh: &dyn Gh,
    ) -> Fuentes {
        let entregas = leer_entregas(gestion);
        let repo = repo
            .map(Path::to_path_buf)
            .or_else(|| repo_de(gestion, &entregas));
        let gates = lineas_json(&gestion.join(".sesiones").join("gates.jsonl"))
            .into_iter()
            .map(|dato| Gate {
                ts: dato.get("inicio").and_then(Ts::de_valor),
                dato,
            })
            .collect();
        let rep = repo.as_deref();
        let desde = format!("--since={}", v.inicio.iso());
        let cambios = rep
            .map(|r| {
                git.correr(r, &["log", &desde, "--format=%cI|%s"])
                    .unwrap_or_default()
            })
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('|'))
            .map(|(ts, asunto)| (Ts::parse(ts), asunto.to_string()))
            .collect();
        Fuentes {
            gestion: gestion.to_path_buf(),
            altas: leer_altas(git, gestion, v),
            merges: rep
                .map(|r| leer_merges(git, r, v, &entregas))
                .unwrap_or_default(),
            commits: leer_commits(git, rep, &entregas),
            gates,
            mensajes: leer_mensajes(gestion),
            releases: gh.releases().and_then(|t| {
                let t = if t.is_empty() { "[]".to_string() } else { t };
                serde_json::from_str::<Value>(&t).ok()?.as_array().cloned()
            }),
            rollback: leer_rollback(gestion, v),
            head: rep.map(|r| git.correr(r, &["rev-parse", "HEAD"]).unwrap_or_default()),
            cambios,
            entregas,
            repo,
        }
    }
}
