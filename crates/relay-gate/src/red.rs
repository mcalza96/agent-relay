//! Red without the fix (`relay gate red`): the PR's tests must fail on the base.
//!
//! `registrar-pr` asks once per head whether the tests the PR adds or changes
//! detect it: they run over the base with only those files laid on top. A head
//! already judged answers from the cache (`<git-common-dir>/scrum-rojo-verde`)
//! without a row; a fresh run takes the head's lock
//! (`<gestion>/.sesiones/rojo-<sha12>.lock`), runs once and leaves one
//! `rojo-sin-fix` row. Every refusal is an `Error::Payload` the caller shows
//! as is; the answer is `None` (detects) or the declared exception.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use relay_git::arbol::Git;
use relay_rules::red as rules;
use serde_json::{Map, Value};

use crate::delivery::{load_1m, now_iso, record};
use crate::tree::{self, Setup, State};
use crate::Error;

/// Cache of verdicts by head, beside the green cache.
pub const RED_CACHE: &str = "scrum-rojo-verde";
/// A lock without a readable pid older than this is an orphan (seconds).
pub const ORPHAN_LOCK_S: u64 = 60;

/// One question: does the PR between `base` and `head` carry a detecting test?
#[derive(Debug, Clone)]
pub struct Request {
    pub project: PathBuf,
    pub gestion: PathBuf,
    /// Checkout scripts missing from the tree come from.
    pub tool: PathBuf,
    pub base: String,
    pub head: String,
    pub ticket: Option<String>,
    pub pr: Option<i64>,
    /// `--sin-rojo "<reason>"` of this registration, if any.
    pub exception: Option<String>,
    /// `rojo = "<cmd> {tests}"`; `None` when undeclared.
    pub command: Option<String>,
    /// `[gate_sin] rojo`: the project renounced the red run.
    pub renounced: bool,
    /// `tests_glob` as declared, `None` for the default.
    pub tests_glob: Option<String>,
    pub junit: Vec<String>,
    pub known_failures: Option<String>,
    pub state: State,
    pub timeout_s: f64,
    pub test_max_s: f64,
    pub failures_max: f64,
}

impl Request {
    fn globs(&self) -> &str {
        self.tests_glob
            .as_deref()
            .unwrap_or(rules::TESTS_GLOB_DEFAULT)
    }
}

fn refuse(text: impl Into<String>) -> Error {
    Error::Payload(text.into())
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// `None` when a test detects the change, `Some(reason)` for an exception.
pub fn red(req: &Request, git: &dyn Git) -> Result<Option<String>, Error> {
    let exception = req
        .exception
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    let base = git_out(
        git,
        &req.project,
        &["rev-parse", &format!("{}^{{commit}}", req.base)],
    )?;
    let head = git_out(
        git,
        &req.project,
        &["rev-parse", &format!("{}^{{commit}}", req.head)],
    )?;
    let changed = lines(&git_out(
        git,
        &req.project,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            &format!("{base}...{head}"),
        ],
    )?);
    if exception.is_none() {
        if let Some(only) = rules::ruta_solo_tests(&changed, req.tests_glob.is_some(), req.globs())
        {
            return Ok(Some(only.to_string()));
        }
    }
    let cache = cache_path(git, &req.project);
    if let Some(answer) = cached(cache.as_deref(), &head, exception.as_deref())? {
        return Ok(answer);
    }
    let lock = Lock::take(&req.gestion, &head)?;
    let answer = match cached(cache.as_deref(), &head, exception.as_deref())? {
        Some(answer) => Ok(answer),
        None => run(
            req,
            git,
            &base,
            &head,
            &changed,
            exception,
            cache.as_deref(),
        ),
    };
    drop(lock);
    answer
}

fn git_out(git: &dyn Git, project: &Path, args: &[&str]) -> Result<String, Error> {
    git.correr(project, args)
        .map_err(|e| Error::Payload(format!("git {}: {e}", args.join(" "))))
}

fn cache_path(git: &dyn Git, project: &Path) -> Option<PathBuf> {
    git.correr(
        project,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .ok()
    .map(|d| Path::new(&d).join(RED_CACHE))
}

/// Latest cached verdict of `head`, answered: detects, or the exception
/// declared again in this registration (it is never inherited silently).
fn cached(
    cache: Option<&Path>,
    head: &str,
    exception: Option<&str>,
) -> Result<Option<Option<String>>, Error> {
    let text = cache
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let verdict = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|row| row.get("head").and_then(Value::as_str) == Some(head))
        .filter_map(|row| {
            row.get("veredicto")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .next_back();
    match verdict.as_deref() {
        Some("detecta") => Ok(Some(None)),
        Some("excepcion") => match exception {
            Some(m) => Ok(Some(Some(m.to_string()))),
            None => Err(refuse(
                "rojo sin el fix: el par ya quedó exceptuado pero la excepción se declara \
en cada registro con --sin-rojo \"<motivo>\"; no se registra",
            )),
        },
        _ => Ok(None),
    }
}

fn remember(cache: Option<&Path>, base: &str, head: &str, verdict: &str, reason: Option<&str>) {
    let Some(path) = cache else { return };
    let mut row = Map::new();
    row.insert("base".into(), Value::from(base));
    row.insert("head".into(), Value::from(head));
    row.insert("veredicto".into(), Value::from(verdict));
    if let Some(r) = reason {
        row.insert("motivo".into(), Value::from(r));
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{}", Value::Object(row));
    }
}

/// One registration per head: `mkdir` + pid, orphans reclaimed.
struct Lock(PathBuf);

impl Lock {
    fn take(gestion: &Path, head: &str) -> Result<Self, Error> {
        let short: String = head.chars().take(12).collect();
        let dir = gestion.join(".sesiones");
        std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
        let lock = dir.join(format!("rojo-{short}.lock"));
        let pid_path = lock.join("pid");
        let me = std::process::id();
        loop {
            if std::fs::create_dir(&lock).is_ok() {
                let _ = std::fs::write(&pid_path, me.to_string());
                return Ok(Self(lock));
            }
            let owner = std::fs::read_to_string(&pid_path)
                .ok()
                .and_then(|t| t.trim().parse::<u32>().ok())
                .unwrap_or(0);
            if owner == me {
                return Ok(Self(lock));
            }
            let stale = if owner == 0 {
                std::fs::metadata(&lock)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .is_some_and(|age| age > Duration::from_secs(ORPHAN_LOCK_S))
            } else {
                !alive(owner)
            };
            if stale {
                let _ = std::fs::remove_file(&pid_path);
                let _ = std::fs::remove_dir(&lock);
                continue;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let pid_path = self.0.join("pid");
        let mine = std::fs::read_to_string(&pid_path)
            .is_ok_and(|t| t.trim() == std::process::id().to_string());
        if mine {
            let _ = std::fs::remove_file(&pid_path);
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn alive(pid: u32) -> bool {
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    match nix::sys::signal::kill(nix::unistd::Pid::from_raw(raw), None) {
        Ok(()) | Err(nix::errno::Errno::EPERM) => true,
        Err(_) => false,
    }
}

fn io(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    }
}

struct Row<'a> {
    req: &'a Request,
    base: &'a str,
    head: &'a str,
    start: String,
    load: Option<f64>,
    t0: Instant,
}

impl Row<'_> {
    fn write(&self, result: &str, reason: Option<&str>) -> Result<(), Error> {
        let mut row = Map::new();
        let name = self
            .req
            .project
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for (key, value) in [
            ("inicio", Value::from(self.start.clone())),
            ("proyecto", Value::from(name)),
            (
                "ticket",
                self.req.ticket.clone().map_or(Value::Null, Value::from),
            ),
            ("pr", self.req.pr.map_or(Value::Null, Value::from)),
            ("etapa", Value::from("rojo-sin-fix")),
            (
                "duracion_s",
                Value::from(self.t0.elapsed().as_secs_f64().round() as u64),
            ),
            ("resultado", Value::from(result)),
            ("carga_1m", self.load.map_or(Value::Null, Value::from)),
            ("base", Value::from(self.base)),
            ("head", Value::from(self.head)),
            ("cache", Value::Null),
        ] {
            row.insert(key.into(), value);
        }
        if let Some(r) = reason {
            row.insert("motivo".into(), Value::from(r));
        }
        record(&self.req.gestion, &row)
    }
}

fn run(
    req: &Request,
    git: &dyn Git,
    base: &str,
    head: &str,
    changed: &[String],
    exception: Option<String>,
    cache: Option<&Path>,
) -> Result<Option<String>, Error> {
    let row = Row {
        req,
        base,
        head,
        start: now_iso(),
        load: load_1m(),
        t0: Instant::now(),
    };
    if let Some(reason) = exception {
        row.write("excepcion", Some(&reason))?;
        remember(cache, base, head, "excepcion", Some(&reason));
        return Ok(Some(reason));
    }
    let added_or_changed = lines(&git_out(
        git,
        &req.project,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=AM",
            &format!("{base}...{head}"),
        ],
    )?);
    let in_head: BTreeSet<String> = lines(&git_out(
        git,
        &req.project,
        &["ls-tree", "-r", "--name-only", head],
    )?)
    .into_iter()
    .collect();
    let tests = rules::tests_del_pr(&added_or_changed, &in_head, req.globs());
    if tests.is_empty() {
        if rules::solo_prosa(changed) {
            return Ok(None);
        }
        return Err(refuse(
            "rojo sin el fix: el PR no agrega ni modifica tests ejecutables sobre la base. \
Agrega al menos un test que falle sin el fix, o declara la excepción de refactor \
sin cambio de comportamiento con --sin-rojo \"<motivo>\" en registrar-pr; no se registra",
        ));
    }
    if req.renounced {
        return Ok(None);
    }
    let Some(template) = req.command.as_deref().filter(|c| c.contains("{tests}")) else {
        return Err(refuse(
            "rojo sin el fix: el proyecto no declara `rojo = \"<comando> {tests}\"` en \
.agent-relay/proyecto.toml (o la renuncia en [gate_sin]); no se registra",
        ));
    };
    let quoted: Vec<String> = tests.iter().map(|t| shell_quote(t)).collect();
    let command = template.replace("{tests}", &quoted.join(" "));
    let sample = tests.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        + if tests.len() > 3 { " …" } else { "" };
    let setup = Setup {
        project: req.project.clone(),
        gestion: req.gestion.clone(),
        tool: req.tool.clone(),
        tip: base.to_string(),
        phases: vec![command],
        junit: req.junit.clone(),
        known_failures: req.known_failures.clone(),
        extra: std::collections::BTreeMap::new(),
        overlay: Some((head.to_string(), tests.clone())),
        state: req.state.clone(),
        timeout_s: req.timeout_s,
        test_max_s: req.test_max_s,
        failures_max: req.failures_max,
        clean_junit: true,
    };
    let ran = tree::run(&setup, git)?;
    eprint!("{}", ran.run.output);
    if ran.run.timed_out {
        row.write("tope", None)?;
        return Err(refuse(
            "rojo sin el fix: la corrida acotada excedió el tope; no prueba nada y no se registra",
        ));
    }
    let code = ran.run.code;
    let empty = || -> Error {
        refuse(format!(
            "rojo sin el fix: la corrida acotada sobre la base no corrió ningún test \
(código {code}) sobre ({sample}): el candado pasaría sin haber probado nada. \
Agrega un test que detecte el cambio, o declara la excepción con \
--sin-rojo \"<motivo>\" en registrar-pr; no se registra"
        ))
    };
    let passes = || -> Error {
        refuse(format!(
            "rojo sin el fix: los tests del PR pasan sobre la base ({sample}). \
Ningún test detecta el cambio: agrega uno que falle sin él, o declara \
la excepción con --sin-rojo \"<motivo>\" en registrar-pr; no se registra"
        ))
    };
    let not_loading = |message: &str| -> Error {
        refuse(format!(
            "rojo sin el fix: el test no carga sobre la base: {message}. \
Arregla la carga del test (un test que no carga no prueba nada); no se registra"
        ))
    };
    let detects = || -> Result<Option<String>, Error> {
        row.write("rojo", None)?;
        remember(cache, base, head, "detecta", None);
        Ok(None)
    };
    if let Some(summary) = ran.summary.as_ref() {
        if summary.tests == 0 {
            row.write("vacia", None)?;
            return Err(empty());
        }
        let messages = &summary.errores_mensajes;
        if summary.errores > 0 {
            let bad: Vec<&String> = messages
                .iter()
                .filter(|m| legit_load(req, git, base, head, std::slice::from_ref(*m)).is_empty())
                .collect();
            if messages.is_empty() || !bad.is_empty() {
                let first = bad
                    .first()
                    .map(|m| m.as_str())
                    .or_else(|| messages.first().map(String::as_str))
                    .unwrap_or("sin mensaje");
                let message = format!(
                    "{} de {} errores no es legítimo: {first}",
                    bad.len(),
                    summary.errores
                );
                row.write("carga", Some(&message))?;
                return Err(not_loading(&message));
            }
            announce(&legit_load(req, git, base, head, messages));
        }
        if summary.fallos > 0 || summary.errores > 0 {
            return detects();
        }
        row.write("ok", None)?;
        return Err(passes());
    }
    let output = &ran.run.output;
    if code == 5 || output.contains("Ran 0 tests") {
        row.write("vacia", None)?;
        return Err(empty());
    }
    if code != 0 && load_error(output) {
        let message = load_message(output);
        let names = legit_load(req, git, base, head, std::slice::from_ref(&message));
        if !names.is_empty() {
            announce(&names);
            return detects();
        }
        row.write("carga", Some(&message))?;
        return Err(not_loading(&message));
    }
    if code == 0 {
        row.write("ok", None)?;
        return Err(passes());
    }
    detects()
}

fn announce(names: &[String]) {
    if names.is_empty() {
        return;
    }
    let quoted: Vec<String> = names.iter().map(|n| format!("'{n}'")).collect();
    eprintln!(
        "[rojo-sin-fix] el test importa {}, que agrega el PR: sin el fix no carga (rojo legítimo)",
        quoted.join(", ")
    );
}

fn shell_quote(text: &str) -> String {
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c))
    {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\"'\"'"))
    }
}

/// Without a JUnit: does the output read as "does not load" rather than a failed assertion?
#[must_use]
pub fn load_error(output: &str) -> bool {
    let text = output.to_lowercase();
    text.contains("error") && !text.contains("fail:")
}

/// The error line quoted in «el test no carga sobre la base: <message>».
#[must_use]
pub fn load_message(output: &str) -> String {
    let all = lines(output);
    let with_error: Vec<&String> = all
        .iter()
        .filter(|l| {
            l.to_lowercase().contains("error")
                && !(l.starts_with("FAILED") || l.starts_with("Ran ") || l.starts_with("OK"))
        })
        .collect();
    if let Some(last) = with_error.last() {
        return (*last).clone();
    }
    all.iter()
        .rfind(|l| !l.starts_with("JUnit:"))
        .cloned()
        .unwrap_or_else(|| "el test no carga".to_string())
}

fn words(text: &str) -> BTreeSet<String> {
    text.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn name_and_stem(path: &str) -> [String; 2] {
    let p = Path::new(path);
    let name = p
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
    let stem = p
        .file_stem()
        .map_or_else(|| name.clone(), |n| n.to_string_lossy().into_owned());
    [name, stem]
}

/// Names the PR adds that every load error quotes; empty means not legitimate.
///
/// A name counts if it is a file the diff adds, or an identifier that a
/// production file (not a test) gains between base and head.
fn legit_load(
    req: &Request,
    git: &dyn Git,
    base: &str,
    head: &str,
    messages: &[String],
) -> Vec<String> {
    let Ok(diff) = git_out(
        git,
        &req.project,
        &[
            "diff",
            "--name-status",
            "--no-renames",
            &format!("{base}...{head}"),
        ],
    ) else {
        return Vec::new();
    };
    let mut added = BTreeSet::new();
    let mut seen: Vec<(BTreeSet<String>, BTreeSet<String>)> = Vec::new();
    for line in diff.lines() {
        let (status, path) = match line.split_once('\t') {
            Some((s, p)) => (s, p),
            None => ("A", line),
        };
        if status == "A" {
            added.extend(name_and_stem(path));
        }
        if (status == "A" || status == "M") && !rules::es_test(path, req.globs()) {
            let before = if status == "A" {
                BTreeSet::new()
            } else {
                words(
                    &git_out(git, &req.project, &["show", &format!("{base}:{path}")])
                        .unwrap_or_default(),
                )
            };
            let after = words(
                &git_out(git, &req.project, &["show", &format!("{head}:{path}")])
                    .unwrap_or_default(),
            );
            seen.push((before, after));
        }
    }
    let mut good = BTreeSet::new();
    for message in messages {
        let candidates = quoted(message);
        let hit = candidates.iter().flat_map(|c| name_and_stem(c)).find(|x| {
            added.contains(x) || seen.iter().any(|(b, h)| !b.contains(x) && h.contains(x))
        });
        match hit {
            Some(name) => {
                good.insert(name);
            }
            None => return Vec::new(),
        }
    }
    good.into_iter().collect()
}

/// Every `'...'` or `"..."` span (either quote closes), like `['"]([^'"]+)['"]`.
#[must_use]
pub fn quoted(text: &str) -> BTreeSet<String> {
    let chars: Vec<char> = text.chars().collect();
    let is_quote = |c: char| c == '\'' || c == '"';
    let mut found = BTreeSet::new();
    let mut i = 0;
    while i < chars.len() {
        if is_quote(chars[i]) {
            let mut j = i + 1;
            while j < chars.len() && !is_quote(chars[j]) {
                j += 1;
            }
            if j < chars.len() && j > i + 1 {
                found.insert(chars[i + 1..j].iter().collect());
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    found
}
