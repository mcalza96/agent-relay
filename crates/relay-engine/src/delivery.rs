//! RUST-60 stage 3: the request checks of `dev_worktree entregar`, ported
//! from `worktree/delivery.py` (`pedido_vivo`, `_validar_entrega`) and
//! the marker check of `core/worktree_marker.py`. Messages keep the Python wording:
//! devs read them in the delivery refusal and the Python tests pin them.

#![forbid(unsafe_code)]

use crate::delivery_check::{estimate_notice, rules, Delivery};
use crate::launch_check::ticket_of;
use crate::proyeccion::tickets::archivos_ticket;
use relay_git::arbol::{Git, GitCli};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The identity card a launch writes in the worktree's gitdir.
pub const MARKER: &str = "scrum-dev.json";

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The marker of a worktree created by this cycle, or `None` (`metadata`).
pub fn marker(dir: &Path) -> Result<Option<Value>, String> {
    let Ok(puntero) = std::fs::read_to_string(dir.join(".git")) else {
        return Ok(None);
    };
    let Some(sufijo) = puntero.trim().strip_prefix("gitdir: ") else {
        return Ok(None);
    };
    let Ok(gitdir) = dir.join(sufijo).canonicalize() else {
        return Ok(None);
    };
    let Ok(datos) = std::fs::read_to_string(gitdir.join(MARKER)) else {
        return Ok(None);
    };
    let datos: Value = serde_json::from_str(&datos).map_err(|e| e.to_string())?;
    let real = dir.canonicalize().map_err(|e| e.to_string())?;
    if datos.is_object() && text(&datos, "directory") == real.to_string_lossy() {
        Ok(Some(datos))
    } else {
        Err("metadata de worktree inconsistente".to_string())
    }
}

/// The launch record's worktree is still the launch's (`pedido_vivo`;
/// the record itself comes from `_entry`, the launch log's single reader).
pub fn live_entry(entry: Value) -> Result<Value, String> {
    let meta = marker(Path::new(text(&entry, "directory")))?;
    let coincide = meta.as_ref().and_then(Value::as_object).is_some_and(|m| {
        m.iter()
            .all(|(k, v)| entry.get(k).unwrap_or(&Value::Null) == v)
    });
    if coincide {
        Ok(entry)
    } else {
        Err("metadata no coincide con el lanzamiento".to_string())
    }
}

/// `commit` as a full SHA of a commit of `project` (`_commit`).
pub fn resolve(git: &dyn Git, project: &Path, commit: &str) -> Result<String, String> {
    let hex = (7..=40).contains(&commit.len()) && commit.chars().all(|c| c.is_ascii_hexdigit());
    if !hex {
        return Err("se requiere un SHA de commit".to_string());
    }
    git.correr(project, &["rev-parse", &format!("{commit}^{{commit}}")])
        .map_err(|e| e.to_string())
}

/// Files with changes or untracked, outside `target/` (`_clean`).
pub fn dirty(git: &dyn Git, dir: &Path) -> Result<(), String> {
    let salida = git
        .correr(
            dir,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                ":!target/",
            ],
        )
        .map_err(|e| e.to_string())?;
    if salida.trim().is_empty() {
        return Ok(());
    }
    let lista: Vec<&str> = salida
        .lines()
        .filter_map(|l| l.trim_start().split_once(char::is_whitespace))
        .map(|(_, ruta)| ruta.trim())
        .collect();
    Err(format!(
        "el worktree tiene cambios sin commit o archivos sin seguimiento: {}",
        lista.join(", ")
    ))
}

/// The delivery checks of `entregar` before the frontier reconcile.
///
/// `Err` is a refusal that stops at once (the request or the commit is not
/// this delivery's); `Ok((entry, sha, errors, avisos))` lists every failed
/// rule plus the off-estimate Files notice for the owning PM (never blocking).
///
/// Before the gate the dev worktree heals itself with the project's
/// `[retoque] comandos` (the same commands `retocar` runs). Without the
/// section the checks behave as before; with it a failing command refuses
/// the delivery, and touched files refuse it with the exact commit command
/// so the dev delivers a healed head instead of mechanical red.
pub fn validate(
    git: &dyn Git,
    entry: Value,
    commit: &str,
    cwd: &Path,
    casa: Option<&Path>,
) -> Result<(Value, String, Vec<String>, Vec<String>), String> {
    let entry = live_entry(entry)?;
    let dir = PathBuf::from(text(&entry, "directory"));
    let same = |a: &Path, b: &Path| a.canonicalize().ok() == b.canonicalize().ok();
    if !same(cwd, &dir) {
        return Err("la entrega debe ejecutarse desde el worktree del pedido".to_string());
    }
    let project = PathBuf::from(text(&entry, "project"));
    let base = text(&entry, "base").to_string();
    let sha = resolve(git, &project, commit)?;
    let head = git
        .correr(&dir, &["rev-parse", "HEAD"])
        .map_err(|e| e.to_string())?;
    // DELIVER-NATIVE-UNBLOCK C2: a `--retry <sha>` lane delivers the rescued
    // commit itself (`base` is its parent); a plain request still needs a new
    // HEAD over its base.
    if !text(&entry, "retry_sha").is_empty() {
        let esperado = resolve(git, &project, text(&entry, "retry_sha"))?;
        if head != sha || sha != esperado {
            return Err("el commit entregado debe ser el HEAD nuevo del worktree".to_string());
        }
    } else if head != sha || sha == base {
        return Err("el commit entregado debe ser el HEAD nuevo del worktree".to_string());
    }
    git.correr(&project, &["merge-base", "--is-ancestor", &base, &sha])
        .map_err(|_| "el commit entregado no desciende de la base del pedido".to_string())?;
    crate::retoque::heal_for_delivery(git, &project, &dir)?;
    let mut errors: Vec<String> = dirty(git, &dir).err().into_iter().collect();
    let gestion = PathBuf::from(text(&entry, "gestion"));
    let ticket = ticket_of(
        text(&entry, "id"),
        entry.get("ticket").and_then(Value::as_str),
    );
    let ticket = Some(ticket.as_str()).filter(|t| !t.is_empty());
    let delivery = Delivery {
        project: &project,
        gestion: &gestion,
        base: &base,
        sha: &sha,
        ticket,
        declared: ticket
            .map(|t| archivos_ticket(&gestion, casa, t))
            .unwrap_or_default(),
    };
    errors.extend(rules(git, &delivery));
    let changed_paths = crate::delivery_check::changed(git, &delivery);
    let avisos: Vec<String> = estimate_notice(&delivery, &changed_paths)
        .into_iter()
        .collect();
    Ok((entry, sha, errors, avisos))
}

/// `delivery.validate`: `{entry, commit, cwd, casa?}` →
/// `{refusal}` or `{entry, sha, errors, avisos}`.
pub fn op_validate(payload: &Value) -> Result<Value, String> {
    let need = |k: &str| {
        payload
            .get(k)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("delivery.validate: missing `{k}`"))
    };
    let entry = payload.get("entry").cloned().unwrap_or(Value::Null);
    let casa = payload.get("casa").and_then(Value::as_str).map(Path::new);
    Ok(
        match validate(
            &GitCli,
            entry,
            need("commit")?,
            Path::new(need("cwd")?),
            casa,
        ) {
            Ok((entry, sha, errors, avisos)) => {
                json!({"entry": entry, "sha": sha, "errors": errors, "avisos": avisos})
            }
            Err(refusal) => json!({"refusal": refusal}),
        },
    )
}

/// The receipt already delivered for `sha`, `None` when there is none yet
/// (`_recibo_previo`): the launch receipt (no commit) is completed, not a
/// delivery; another commit is refused.
pub fn prior(inbox: &Path, id: &str, sha: &str) -> Result<Option<Value>, String> {
    // A `--retry` launch never projects the file: read through the single
    // fallback so the native receipt answers like the projected one.
    let old = match relay_request::recibo_escritor::leer_recibo(inbox, id) {
        Some(old) => old,
        None => return Ok(None),
    };
    match old.get("commit") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(c)) if c.is_empty() => Ok(None),
        Some(Value::String(c)) if c == sha => Ok(Some(old)),
        Some(_) => Err("el pedido ya tiene otro commit entregado".to_string()),
    }
}

/// `delivery.prior`: `{root, id, sha}` → `{prior}` or `{refusal}`.
pub fn op_prior(payload: &Value) -> Result<Value, String> {
    let text = |k: &str| payload.get(k).and_then(Value::as_str).unwrap_or("");
    Ok(
        match prior(Path::new(text("root")), text("id"), text("sha")) {
            Ok(old) => json!({"prior": old}),
            Err(refusal) => json!({"refusal": refusal}),
        },
    )
}

/// The earlier attempts of the ticket a retry delivery supersedes
/// (`_superseder_entregas_anteriores`): same ticket, another id, a receipt
/// on disk whose status is not final. `records` is the launch log as the
/// caller read it; a first launch (no `retry`) supersedes nobody.
pub fn superseded(inbox: &Path, entry: &Value, id: &str, records: &[Value]) -> Vec<Value> {
    let ticket = text(entry, "ticket");
    if ticket.is_empty()
        || !entry
            .get("retry")
            .is_some_and(|r| !r.is_null() && r != false)
    {
        return Vec::new();
    }
    records
        .iter()
        .filter(|prev| {
            let pid = text(prev, "id");
            !pid.is_empty() && pid != id && text(prev, "ticket") == ticket
        })
        .filter(|prev| {
            // FUENTE-UNICA-R3 item 5: liveness comes from the single-reader
            // document (`mostrar_recibos`, table first — its `status` is
            // the `estado_fila` vote when a row exists) judged with
            // `es_final`; a document without `status` stays non-final
            // exactly like the old file read. Never a direct
            // `{id}.delivery` read here.
            match crate::receipt_base::show(inbox, text(prev, "id")) {
                Some(doc) => {
                    let status = doc.get("status").and_then(Value::as_str).unwrap_or("");
                    !relay_log::consultas::es_final(status)
                }
                None => false,
            }
        })
        .cloned()
        .collect()
}

/// `delivery.superseded`: `{root, entry, id, records}` → `{records}`.
pub fn op_superseded(payload: &Value) -> Result<Value, String> {
    let root = payload.get("root").and_then(Value::as_str).unwrap_or("");
    let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
    let entry = payload.get("entry").cloned().unwrap_or(Value::Null);
    let records = payload
        .get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(json!({"records": superseded(Path::new(root), &entry, id, &records)}))
}

/// `delivery.live_entry`: `{entry}` → `{entry}` or `{refusal}` (`pedido_vivo`).
pub fn op_live_entry(payload: &Value) -> Result<Value, String> {
    let entry = payload.get("entry").cloned().unwrap_or(Value::Null);
    Ok(match live_entry(entry) {
        Ok(entry) => json!({"entry": entry}),
        Err(refusal) => json!({"refusal": refusal}),
    })
}
