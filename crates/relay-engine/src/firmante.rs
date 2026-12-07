//! Who signs (RUST-66 B): ports `harness.sesion_actual`,
//! `sesion_registrada`, `_tomar_concesion`, `_concesion_viva` and
//! `inicio_proceso`. The core names no harness: each adapter declares its
//! session variables and executables in `adapters/<name>/adapter.toml`.
//! An inherited variable never accredits: the harness executable must be
//! an ancestor of this process. The per-process lease is taken under the
//! registry flock Python takes (`.pm-sessions.lock`).

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Identity data of one adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    pub nombre: String,
    pub variables_sesion: Vec<String>,
    pub ejecutables: Vec<String>,
}

fn nombre_valido(n: &str) -> bool {
    !n.is_empty()
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Every adapter of `dir` with a readable `adapter.toml`, sorted by name.
#[must_use]
pub fn adapters(dir: &Path) -> Vec<Adapter> {
    let mut nombres: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| nombre_valido(n))
        .collect();
    nombres.sort();
    nombres
        .into_iter()
        .filter_map(|nombre| {
            let texto = std::fs::read_to_string(dir.join(&nombre).join("adapter.toml")).ok()?;
            let t: toml::Table = texto.parse().ok()?;
            let lista = |k: &str| -> Vec<String> {
                t.get(k)
                    .and_then(toml::Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .filter(|x| !x.is_empty())
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Some(Adapter {
                variables_sesion: lista("variables_sesion"),
                ejecutables: lista("ejecutables"),
                nombre,
            })
        })
        .collect()
}

/// What identity reads from the machine: doubles answer it in tests.
pub trait Sistema {
    fn var(&self, nombre: &str) -> Option<String>;
    fn yo(&self) -> i64;
    /// `{pid: (ppid, command)}`, or `None` when `ps` fails (fail closed).
    fn tabla(&self) -> Option<HashMap<String, (i64, String)>>;
    /// Start time of `pid` (`ps -o lstart=` in the C locale).
    fn inicio(&self, pid: i64) -> Option<String>;
}

/// The real machine.
pub struct SistemaReal;

impl Sistema for SistemaReal {
    fn var(&self, nombre: &str) -> Option<String> {
        std::env::var(nombre).ok()
    }
    fn yo(&self) -> i64 {
        i64::from(std::process::id())
    }
    fn tabla(&self) -> Option<HashMap<String, (i64, String)>> {
        let o = Command::new("ps")
            .args(["-A", "-o", "pid=,ppid=,command="])
            .output()
            .ok()?;
        Some(crate::ops::parsear_tabla(&String::from_utf8_lossy(
            &o.stdout,
        )))
    }
    fn inicio(&self, pid: i64) -> Option<String> {
        if pid <= 1 {
            return None;
        }
        let o = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "lstart="])
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        if !matches!(o.status.code(), Some(0 | 1)) {
            return None;
        }
        let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
        (!t.is_empty()).then_some(t)
    }
}

/// Pid of the adapter's harness among this process's ancestors.
fn proceso_de(a: &Adapter, s: &dyn Sistema) -> Option<i64> {
    let ej: std::collections::HashSet<String> = a.ejecutables.iter().cloned().collect();
    crate::ops::por_ejecutable(&ej, &s.tabla()?, s.yo())
}

/// `(harness, id)` of the session running this process, or `None`.
#[must_use]
pub fn sesion_actual(adapters: &[Adapter], s: &dyn Sistema) -> Option<(String, String)> {
    adapters.iter().find_map(|a| {
        let sid = s.var(a.variables_sesion.first()?)?.trim().to_string();
        if sid.is_empty() {
            return None;
        }
        proceso_de(a, s)?;
        Some((a.nombre.clone(), sid))
    })
}

fn leer(root: &Path) -> Map<String, Value> {
    std::fs::read_to_string(root.join(".pm-sessions.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn guardar(root: &Path, registro: &Map<String, Value>) -> Result<(), String> {
    let mut texto = serde_json::to_string_pretty(&Value::Object(registro.clone()))
        .map_err(|e| e.to_string())?;
    texto.push('\n');
    let tmp = root.join(format!(".pm-sessions.json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, texto).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, root.join(".pm-sessions.json")).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// `(harness, id)` stored for the mailbox; a legacy plain string has no harness.
fn registrada(reg: &Map<String, Value>, buzon: &str) -> Option<(Option<String>, String)> {
    match reg.get(buzon)? {
        Value::String(id) if !id.is_empty() => Some((None, id.clone())),
        Value::Object(e) => {
            let id = e.get("id")?.as_str().filter(|x| !x.is_empty())?;
            let h = e.get("harness").and_then(Value::as_str).map(str::to_string);
            Some((h, id.to_string()))
        }
        _ => None,
    }
}

fn texto_registrada(r: &(Option<String>, String)) -> String {
    r.0.as_ref()
        .map_or_else(|| r.1.clone(), |h| format!("{h} {}", r.1))
}

/// The registry's session id for `buzon` in `harness` (`sessions.sesion`).
fn sesion_en(reg: &Map<String, Value>, buzon: &str, harness: &str, propio: &str) -> Option<String> {
    match reg.get(buzon)? {
        Value::String(id) => (harness == propio && !id.is_empty()).then(|| id.clone()),
        Value::Object(e) => {
            if e.get("creating").and_then(Value::as_bool) == Some(true)
                || e.get("harness").and_then(Value::as_str).unwrap_or(propio) != harness
            {
                return None;
            }
            e.get("id")
                .and_then(Value::as_str)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
        }
        _ => None,
    }
}

fn distinta(r: &(Option<String>, String), buzon: &str, actual: &(String, String)) -> String {
    format!(
        "la sesión {} {} no es la registrada ({}) para el buzón {buzon}: solo el dueño cambia \
el registro; no se firmó",
        actual.0,
        actual.1,
        texto_registrada(r)
    )
}

/// A live lease: valid pid with the same start time observed today.
fn concesion_viva(c: Option<&Value>, s: &dyn Sistema) -> bool {
    let Some(c) = c.and_then(Value::as_object) else {
        return false;
    };
    let (Some(pid), Some(inicio)) = (
        c.get("pid").and_then(Value::as_i64),
        c.get("inicio").and_then(Value::as_str),
    ) else {
        return false;
    };
    pid > 1 && !inicio.is_empty() && s.inicio(pid).as_deref() == Some(inicio)
}

/// Where identity lives: the inbox root, its adapters and the own harness.
pub struct Firmante<'a> {
    pub root: &'a Path,
    pub adapters: &'a [Adapter],
    /// Harness a legacy plain entry belongs to (`sessions._propio`).
    pub propio: &'a str,
    pub sistema: &'a dyn Sistema,
}

/// `(harness, id)` verified against the registry under its lock, taking
/// the per-process lease; `None` when the registry does not know the mailbox.
pub fn sesion_registrada(f: &Firmante, buzon: &str) -> Result<Option<(String, String)>, String> {
    let lock_path = f.root.join(".pm-sessions.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&lock_path)
        .map_err(|e| format!("{}: {e}", lock_path.display()))?;
    lock.lock().map_err(|e| e.to_string())?;
    let mut reg = leer(f.root);
    let Some(r) = registrada(&reg, buzon) else {
        return Ok(None);
    };
    let Some(actual) = sesion_actual(f.adapters, f.sistema) else {
        return Err(format!(
            "sin sesión reconocible para firmar como {buzon}: este proceso no expone id de \
sesión; la registrada es {}; solo el dueño cambia el registro; no se firmó",
            texto_registrada(&r)
        ));
    };
    if sesion_en(&reg, buzon, &actual.0, f.propio).as_deref() != Some(actual.1.as_str()) {
        return Err(distinta(&r, buzon, &actual));
    }
    let adapter = f.adapters.iter().find(|a| a.nombre == actual.0);
    let Some(mio) = adapter.and_then(|a| proceso_de(a, f.sistema)) else {
        return Err(format!(
            "sin proceso reconocible para firmar como {buzon}: este proceso no expone el pid de \
su concesion; la registrada es {}; solo el dueño cambia el registro; no se firmó",
            texto_registrada(&r)
        ));
    };
    let Some(mi_inicio) = f.sistema.inicio(mio) else {
        return Err(format!(
            "proceso {mio} sin hora de arranque observable para firmar como {buzon}: solo el \
dueño cambia el registro; no se firmó"
        ));
    };
    let concedido = reg.get(buzon).and_then(|e| e.get("proceso")).cloned();
    if concedido.as_ref().is_some_and(|c| {
        c.get("pid").and_then(Value::as_i64) == Some(mio)
            && c.get("inicio").and_then(Value::as_str) == Some(mi_inicio.as_str())
    }) {
        return Ok(Some(actual));
    }
    if concesion_viva(concedido.as_ref(), f.sistema) {
        let pid = concedido
            .as_ref()
            .and_then(|c| c.get("pid"))
            .cloned()
            .unwrap_or(Value::Null);
        return Err(format!(
            "la sesión {} {} del buzón {buzon} ya la firma el proceso {pid}: solo el dueño \
cambia el registro; no se firmó",
            actual.0, actual.1
        ));
    }
    let entrada = reg
        .entry(buzon.to_string())
        .or_insert_with(|| json!({"harness": actual.0, "id": actual.1}));
    if !entrada.is_object() {
        *entrada = json!({"harness": actual.0, "id": actual.1});
    }
    if let Some(o) = entrada.as_object_mut() {
        o.insert("proceso".into(), json!({"pid": mio, "inicio": mi_inicio}));
    }
    guardar(f.root, &reg)?;
    Ok(Some(actual))
}

/// The adapters folder of the repo or installed skill holding `scripts/`.
#[must_use]
pub fn dir_adapters(raiz: &Path) -> PathBuf {
    raiz.join("adapters")
}
