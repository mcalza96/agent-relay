//! `ruteo.enviar` for system senders (RUST-66 B): the one entry that resolves
//! the class, marks it, groups the notices of one fact and keeps the facts
//! index `<inbox>/.hechos.jsonl` (UN-MENSAJE-POR-HECHO, UN-AVISO-POR-ESTADO).
//!
//! Who reads the recipients is the caller's ([`Entorno::destinos`]): the
//! `firma` class needs the signing policy, which lives above this crate.

use crate::ruteo::{self, Modo};
use relay_notify::format::{parse, Message};
use relay_notify::mailbox::{Mailbox, SendRequest};
use serde_json::{json, Map, Value};
use std::fs::OpenOptions;
use std::io::{Read, Seek, Write};
use std::path::Path;

/// Facts index next to the mailboxes; it survives archiving them.
pub const INDICE: &str = ".hechos.jsonl";

/// One notice. `objeto` and `head` together key it; `hecho` groups emitters.
#[derive(Debug, Clone, Default)]
pub struct Envio<'a> {
    pub clase: &'a str,
    pub remitente: &'a str,
    pub texto: &'a str,
    pub ticket: Option<&'a str>,
    pub pr: Option<u64>,
    /// Explicit recipient (the PM of a line or request).
    pub pm: Option<&'a str>,
    pub objeto: Option<&'a str>,
    pub head: Option<&'a str>,
    pub hecho: Option<&'a str>,
}

/// What `enviar` needs from the world: recipients, clock and the wake.
pub trait Entorno {
    /// Mailboxes of the class' role; empty when none resolves.
    fn destinos(&self, clase: &str, ticket: Option<&str>, pr: Option<u64>) -> Vec<String>;
    /// The owner's assistant mailbox.
    fn asistente(&self) -> String;
    /// UN-AVISO-POR-ESTADO window, seconds.
    fn ventana_s(&self) -> f64;
    /// Epoch seconds.
    fn ahora(&self) -> f64;
    /// Mailbox timestamp.
    fn cuando(&self) -> String;
    /// Wake the mailbox's session (detached).
    fn despertar(&self, buzon: &str);
}

fn io(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

/// `change(text) -> text` on `path` under an exclusive lock of the file itself
/// (the lock the Python writers take).
fn bajo_candado(path: &Path, change: impl FnOnce(&str) -> String) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    }
    let mut f = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)
        .map_err(|e| io(path, e))?;
    f.lock().map_err(|e| io(path, e))?;
    let mut old = String::new();
    f.read_to_string(&mut old).map_err(|e| io(path, e))?;
    let new = change(&old);
    f.set_len(0).map_err(|e| io(path, e))?;
    f.rewind().map_err(|e| io(path, e))?;
    f.write_all(new.as_bytes()).map_err(|e| io(path, e))?;
    Ok(())
}

fn filas(texto: &str) -> Vec<Map<String, Value>> {
    texto
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .collect()
}

fn escribir_filas(filas: &[Map<String, Value>]) -> String {
    filas
        .iter()
        .map(|f| format!("{}\n", Value::Object(f.clone())))
        .collect()
}

/// The facts index (unreadable lines skipped).
#[must_use]
pub fn leer_hechos(root: &Path) -> Vec<Map<String, Value>> {
    filas(&std::fs::read_to_string(root.join(INDICE)).unwrap_or_default())
}

/// `change(rows) -> rows` on the facts index, locked.
pub fn escribir_hechos(
    root: &Path,
    change: impl FnOnce(Vec<Map<String, Value>>) -> Vec<Map<String, Value>>,
) -> Result<(), String> {
    bajo_candado(&root.join(INDICE), |old| {
        escribir_filas(&change(filas(old)))
    })
}

fn s<'a>(f: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    f.get(k).and_then(Value::as_str)
}

/// Whether `clase` already went out for `(objeto, head)`.
#[must_use]
pub fn hecho_enviado(root: &Path, clase: &str, objeto: &str, head: &str) -> bool {
    leer_hechos(root).iter().any(|f| {
        s(f, "clase") == Some(clase) && s(f, "objeto") == Some(objeto) && s(f, "head") == Some(head)
    })
}

/// The one key of a merge notice.
#[must_use]
pub fn hecho_merge(pr: u64, head: &str, desenlace: &str) -> (String, String, String) {
    (
        "merge".to_string(),
        format!("PR {pr}"),
        format!("{head} · {desenlace}"),
    )
}

/// Rewrite the rows of `buzon` whose id satisfies `cambia`, locked.
fn reescribir(
    root: &Path,
    buzon: &str,
    mut cambia: impl FnMut(&mut Message) -> bool,
) -> Result<(), String> {
    let path = Mailbox::new(root, buzon).map_err(|e| e.to_string())?.path();
    if !path.is_file() {
        return Ok(());
    }
    bajo_candado(&path, |old| {
        let mut out: Vec<String> = Vec::new();
        for linea in old.lines() {
            let mut fila = linea.to_string();
            if let Some(mut m) = parse(linea).into_iter().next() {
                if cambia(&mut m) {
                    fila = m.row();
                }
            }
            out.push(fila);
        }
        format!("{}\n", out.join("\n"))
    })
}

/// The unread row of the previous fact is read by the system and annotated.
pub fn reemplazar(root: &Path, anterior: &Map<String, Value>, mid: &str, cuando: &str) {
    let (Some(viejo), Some(buzon)) = (s(anterior, "mid"), s(anterior, "buzon")) else {
        return;
    };
    let _ = reescribir(root, buzon, |m| {
        if m.id != viejo || !m.unread() {
            return false;
        }
        m.read = cuando.to_string();
        m.text = format!("{} (sistema: reemplazado por {mid})", m.text);
        true
    });
}

fn sin_marca(texto: &str) -> &str {
    match texto.rfind(" {clase:") {
        Some(i) if texto.ends_with('}') => texto[..i].trim_end(),
        _ => texto.trim_end(),
    }
}

fn plano(texto: &str) -> String {
    texto.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn etiqueta_al_dueno(texto: &str) -> String {
    let resto = match (texto.starts_with('['), texto.find(']')) {
        (true, Some(i)) => texto[i + 1..].trim_start(),
        _ => texto,
    };
    format!("[al-dueño] {resto}")
}

/// One system send through the mailbox writer: nonce event (every call writes
/// a row), wake by class, and the owner's copy of `[al-dueño]`.
fn mandar(
    root: &Path,
    buzon: &str,
    de: &str,
    texto: &str,
    e: &dyn Entorno,
) -> Result<String, String> {
    // Every call writes a row, even with a repeated text (the uuid nonce of Python).
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nonce = format!("{texto}#{nanos:x}-{}-{n}", std::process::id());
    let r = Mailbox::new(root, buzon)
        .and_then(|b| {
            b.send(&SendRequest {
                sender: de,
                text: texto,
                when: &e.cuando(),
                ticket: "",
                event: Some(&nonce),
            })
        })
        .map_err(|x| x.to_string())?;
    if ruteo::despierta(texto, de) {
        e.despertar(buzon);
    }
    let asistente = e.asistente();
    let decision = texto
        .to_lowercase()
        .replace('ó', "o")
        .replace('ñ', "n")
        .contains("[decision-dueno]");
    if (decision || crate::dueno::es_al_dueno(texto)) && buzon != asistente && de != asistente {
        let _ = mandar(root, &asistente, de, texto, e);
    }
    Ok(r.id)
}

/// `ruteo.enviar`: the id of the first row written or reused, or `None`.
pub fn enviar(root: &Path, envio: &Envio<'_>, e: &dyn Entorno) -> Result<Option<String>, String> {
    let modo = ruteo::modo_de(envio.clase).map_err(|x| x.to_string())?;
    if modo == Modo::Consultable {
        // RUST-32: state notices only leave the JSONL constancy for the PO hook.
        let destino = root
            .parent()
            .unwrap_or(root)
            .join(".sesiones")
            .join("estado-avisos.jsonl");
        if let Some(dir) = destino.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&destino) {
            let fila = json!({"texto": envio.texto, "ticket": envio.ticket, "pr": envio.pr});
            let _ = writeln!(f, "{fila}");
        }
        return Ok(None);
    }
    let mut destinos: Vec<String> = match envio.pm {
        Some(pm) => vec![pm.to_string()],
        None => e.destinos(envio.clase, envio.ticket, envio.pr),
    };
    let mut texto = envio.texto.to_string();
    let sin_destino = destinos.is_empty();
    if sin_destino {
        destinos = vec![e.asistente()];
        texto = format!(
            "{} (sin destinatario para {}; se envía por al-dueno)",
            etiqueta_al_dueno(&texto),
            envio.clase
        );
    }
    let mut vistos = std::collections::BTreeSet::new();
    destinos.retain(|b| vistos.insert(b.clone()));
    let clave = envio.hecho.unwrap_or(envio.clase);
    let llano = plano(&texto);
    let mut ahora = 0.0;
    if let (Some(objeto), Some(head)) = (envio.objeto, envio.head) {
        ahora = e.ahora();
        let hechos = leer_hechos(root);
        if envio.hecho.is_none() {
            let ya = |b: &str| {
                hechos.iter().any(|f| {
                    s(f, "clase") == Some(clave)
                        && s(f, "objeto") == Some(objeto)
                        && s(f, "head") == Some(head)
                        && s(f, "buzon") == Some(b)
                })
            };
            let restantes: Vec<String> = destinos.iter().filter(|b| !ya(b)).cloned().collect();
            if restantes.is_empty() {
                return Ok(hechos
                    .iter()
                    .find(|f| {
                        s(f, "clase") == Some(clave)
                            && s(f, "objeto") == Some(objeto)
                            && s(f, "head") == Some(head)
                            && s(f, "buzon").is_some_and(|b| destinos.iter().any(|d| d == b))
                    })
                    .and_then(|f| s(f, "mid").map(str::to_string)));
            }
            destinos = restantes;
        } else {
            let grupo: Vec<&Map<String, Value>> = hechos
                .iter()
                .filter(|f| {
                    s(f, "objeto") == Some(objeto)
                        && s(f, "head") == Some(head)
                        && s(f, "buzon").is_some_and(|b| destinos.iter().any(|d| d == b))
                })
                .collect();
            let ya_dicho = grupo.iter().any(|f| {
                f.get("textos")
                    .and_then(Value::as_array)
                    .is_some_and(|t| t.iter().any(|x| x.as_str() == Some(&llano)))
            });
            if ya_dicho {
                return Ok(grupo
                    .iter()
                    .find(|f| f.get("hecho").and_then(Value::as_bool) == Some(true))
                    .and_then(|f| s(f, "mid").map(str::to_string)));
            }
            let ventana = e.ventana_s();
            let sin_leer = |buzon: &str, mid: &str| {
                Mailbox::new(root, buzon)
                    .and_then(|b| b.messages())
                    .is_ok_and(|ms| ms.iter().any(|m| m.id == mid && m.unread()))
            };
            let mut frescas: Vec<(String, String, bool)> = Vec::new();
            for f in &grupo {
                let (Some(buzon), Some(mid)) = (s(f, "buzon"), s(f, "mid")) else {
                    continue;
                };
                let ts = f.get("ts").and_then(Value::as_f64).unwrap_or(0.0);
                if f.get("hecho").and_then(Value::as_bool) == Some(true)
                    && ahora - ts <= ventana
                    && sin_leer(buzon, mid)
                    && !frescas.iter().any(|(b, _, _)| b == buzon)
                {
                    let desperto = f.get("desperto").and_then(Value::as_bool) == Some(true);
                    frescas.push((buzon.to_string(), mid.to_string(), desperto));
                }
            }
            let despierta = ruteo::despierta_por_modo(Some(envio.clase));
            for (buzon, mid, desperto) in &frescas {
                let nuevo = llano.replace('|', "\\|");
                let _ = reescribir(root, buzon, |m| {
                    if &m.id != mid || !m.unread() {
                        return false;
                    }
                    m.text = format!("{} · {nuevo} {{clase:{}}}", sin_marca(&m.text), envio.clase);
                    true
                });
                if !desperto && despierta {
                    e.despertar(buzon);
                }
            }
            if !frescas.is_empty() {
                let vivos: Vec<String> = frescas.iter().map(|(_, m, _)| m.clone()).collect();
                escribir_hechos(root, |mut fs| {
                    for f in &mut fs {
                        if s(f, "mid").is_some_and(|m| vivos.iter().any(|v| v == m)) {
                            f.insert("ts".into(), json!(ahora));
                            let mut t = f
                                .get("textos")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            t.push(json!(llano));
                            f.insert("textos".into(), Value::Array(t));
                            let d = f.get("desperto").and_then(Value::as_bool) == Some(true);
                            f.insert("desperto".into(), json!(d || despierta));
                        }
                    }
                    fs
                })?;
            }
            destinos.retain(|b| !frescas.iter().any(|(f, _, _)| f == b));
            if destinos.is_empty() {
                return Ok(frescas.first().map(|(_, m, _)| m.clone()));
            }
        }
    }
    let marcado = format!("{texto} {{clase:{}}}", envio.clase);
    let de = if sin_destino {
        "check"
    } else {
        envio.remitente
    };
    let mut mids: Vec<(String, String)> = Vec::new();
    for buzon in &destinos {
        mids.push((buzon.clone(), mandar(root, buzon, de, &marcado, e)?));
    }
    let primero = mids.first().map(|(_, m)| m.clone());
    if let (Some(objeto), Some(head), Some(_)) = (envio.objeto, envio.head, &primero) {
        let cuando = e.cuando();
        let despierta = ruteo::despierta_por_modo(Some(envio.clase));
        let mid_de = |b: &str| mids.iter().find(|(x, _)| x == b).map(|(_, m)| m.clone());
        escribir_hechos(root, |fs| {
            let (viejas, mut quedan): (Vec<_>, Vec<_>) = fs.into_iter().partition(|f| {
                s(f, "objeto") == Some(objeto)
                    && s(f, "clase") == Some(clave)
                    && s(f, "head") != Some(head)
                    && s(f, "buzon").is_some_and(|b| destinos.iter().any(|d| d == b))
            });
            for anterior in &viejas {
                if let Some(nuevo) = s(anterior, "buzon").and_then(mid_de) {
                    reemplazar(root, anterior, &nuevo, &cuando);
                }
            }
            for (buzon, mid) in &mids {
                let mut f = Map::new();
                f.insert("clase".into(), json!(clave));
                f.insert("objeto".into(), json!(objeto));
                f.insert("head".into(), json!(head));
                f.insert("mid".into(), json!(mid));
                f.insert("buzon".into(), json!(buzon));
                if envio.hecho.is_some() {
                    f.insert("hecho".into(), json!(true));
                    f.insert("ts".into(), json!(ahora));
                    f.insert("textos".into(), json!([llano]));
                    f.insert("desperto".into(), json!(despierta));
                }
                quedan.push(f);
            }
            quedan
        })?;
    }
    Ok(primero)
}
