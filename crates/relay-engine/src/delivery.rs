//! RUST-60 stage 3: the request checks of `dev_worktree entregar`, ported
//! from `worktree/delivery.py` (`pedido_vivo`, `_validar_entrega`) and
//! the marker check of `core/worktree_marker.py`. Messages keep the Python wording:
//! devs read them in the delivery refusal and the Python tests pin them.

#![forbid(unsafe_code)]

use crate::delivery_check::{plantilla, report_of, rules, Delivery};
use crate::launch_check::ticket_of;
use relay_git::arbol::Git;
use serde_json::Value;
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
        Err("[regla:pedido-vivo] metadata no coincide con el lanzamiento: trabaja en el worktree del pedido o pide a tu PM que lo relance".to_string())
    }
}

/// `commit` as a full SHA of a commit of `project` (`_commit`).
pub fn resolve(git: &dyn Git, project: &Path, commit: &str) -> Result<String, String> {
    let hex = (7..=40).contains(&commit.len()) && commit.chars().all(|c| c.is_ascii_hexdigit());
    if !hex {
        let proyecto = project.display();
        return Err(format!(
            "[regla:sha] se requiere un SHA de commit (7 a 40 dígitos hex); entrega con `--commit $(git -C {proyecto} rev-parse HEAD)`"
        ));
    }
    git.correr(project, &["rev-parse", &format!("{commit}^{{commit}}")])
        .map_err(|e| e.to_string())
}

/// Whether `sha` may deliver over `base`: it descends from the stored
/// base, or it was rebased onto main (REWORK-BASE-MAIN: a rebase onto
/// main is legitimate even when the pedido still records the old base,
/// e.g. a rework the PO ordered onto main while the launch kept the
/// line base). The current `origin/main` tip anchors the rebase; without
/// a resolvable main the answer is the old check alone.
pub fn base_holds(git: &dyn Git, project: &Path, base: &str, sha: &str) -> bool {
    if relay_git::ancestro(git, project, base, sha).unwrap_or(false) {
        return true;
    }
    let main = git
        .correr(
            project,
            &["rev-parse", "--verify", "refs/remotes/origin/main"],
        )
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if main.is_empty() {
        return false;
    }
    relay_git::ancestro(git, project, &main, sha).unwrap_or(false)
}

/// Paths with changes or untracked, outside `target/` (`_clean`).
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
        "[regla:limpio] el worktree tiene cambios sin commit o archivos sin seguimiento: {}; haz commit de esos archivos o límpialos y vuelve a entregar",
        lista.join(", ")
    ))
}

/// The delivery checks of `entregar` before the frontier reconcile.
///
/// `Err` is a refusal that stops at once (the request or the commit is not
/// this delivery's); `Ok((entry, sha, errors, avisos))` lists every failed
/// rule (`avisos` stays empty for the owning PM).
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
    _casa: Option<&Path>,
) -> Result<(Value, String, Vec<String>, Vec<String>), String> {
    let entry = live_entry(entry)?;
    let dir = PathBuf::from(text(&entry, "directory"));
    let same = |a: &Path, b: &Path| a.canonicalize().ok() == b.canonicalize().ok();
    if !same(cwd, &dir) {
        return Err(format!(
            "[regla:cwd] la entrega debe ejecutarse desde el worktree del pedido ({}); haz `cd` a ese directorio y repite la entrega",
            dir.display()
        ));
    }
    let project = PathBuf::from(text(&entry, "project"));
    let base = text(&entry, "base").to_string();
    let sha = resolve(git, &project, commit)?;
    let head = git
        .correr(&dir, &["rev-parse", "HEAD"])
        .map_err(|e| e.to_string())?;
    // RETRY-ENTREGA-HEAD-NUEVO: a `--retry <sha>` lane delivers the rescued
    // commit itself, plus anything a plain request accepts (a new HEAD over
    // its base); a plain request still needs a new HEAD over its base.
    let exige_head = |dado: &str, vigente: &str| {
        format!(
            "[regla:head-nuevo] el commit entregado debe ser el HEAD nuevo del worktree (dado {dado}, HEAD {vigente}); haz commit y entrega con `--commit {vigente}`"
        )
    };
    if !text(&entry, "retry_sha").is_empty() {
        let esperado = resolve(git, &project, text(&entry, "retry_sha"))?;
        if head != sha || (sha != esperado && sha == base) {
            return Err(exige_head(commit, &head));
        }
    } else if head != sha || sha == base {
        return Err(exige_head(commit, &head));
    }
    if !base_holds(git, &project, &base, &sha) {
        let corto_base: String = base.chars().take(12).collect();
        return Err(format!(
            "[regla:base] el commit entregado no desciende de la base {corto_base} del pedido; actualiza la rama sobre la base y entrega su HEAD nuevo"
        ));
    }
    crate::retoque::heal_for_delivery(git, &project, &dir)
        .map_err(|e| format!("[regla:retoque] {e}"))?;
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
    };
    // ENTREGA-REPORTE-DE-UNA: a missing report starts from a template.
    // `create_new` never touches an existing report; the creation round
    // refuses at once with the path so the dev completes it and retries.
    if let Some(t) = ticket {
        if let Some(report) = report_of(&gestion, t) {
            if !report.exists() {
                if let Some(padre) = report.parent() {
                    std::fs::create_dir_all(padre).map_err(|e| e.to_string())?;
                }
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&report)
                {
                    Ok(mut creado) => {
                        use std::io::Write as _;
                        let corto: String = sha.chars().take(8).collect();
                        creado
                            .write_all(plantilla(t, &corto).as_bytes())
                            .map_err(|e| e.to_string())?;
                        return Err(format!(
                            "[regla:reporte] reporte creado desde plantilla en {}: complétalo (cita el SHA entregado, llena `## Decisiones fuera del ticket` y `## Transiciones` si el proyecto la exige) y vuelve a entregar",
                            report.display()
                        ));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
    }
    errors.extend(rules(git, &delivery));
    Ok((entry, sha, errors, Vec::new()))
}

/// The receipt already delivered for `sha`, `None` when there is none yet
/// (`_recibo_previo`): the launch receipt (no commit) is completed, not a
/// delivery; another commit is refused.
pub fn prior(inbox: &Path, id: &str, sha: &str) -> Result<Option<Value>, String> {
    // A `--retry` launch never projects the file: read through the single
    // fallback so the native receipt answers like the projected one.
    let old = match relay_log::receipt_at(inbox, id) {
        Some(old) => old,
        None => return Ok(None),
    };
    match old.get("commit") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(c)) if c.is_empty() => Ok(None),
        Some(Value::String(c)) if c == sha => Ok(Some(old)),
        Some(Value::String(c)) => {
            let corto: String = c.chars().take(12).collect();
            Err(format!(
                "[regla:entrega-unica] el pedido ya tiene otro commit entregado ({corto}); para entregar un commit existente usa `entregar --pedido <vigente> --commit <sha>`"
            ))
        }
        Some(_) => Err("[regla:entrega-unica] el pedido ya tiene otro commit entregado; para entregar un commit existente usa `entregar --pedido <vigente> --commit <sha>`".to_string()),
    }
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
