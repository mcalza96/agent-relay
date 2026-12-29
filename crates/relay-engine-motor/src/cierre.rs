//! `relay dev_worktree cerrar <root> --pedido ID --integrado SHA
//! [--sincronizar] [--completo]`: closes an integrated delivery — checks,
//! retires the preview and request worktrees and branch, and moves the
//! receipt `verified` then `closed`. No suites (the gate ran at merge).

use crate::cierre_git::{esperados, integrado, marker_coincide};
use crate::cierre_pasos::{
    borrar_rama_si_libre, cabeza_o_huerfano, manual, pedidos_vivos, preview_extra,
    releer_ya_cerrado, retirar_worktree, transicionar, verificar_o_releer, ya_cerrado,
};
use relay_core::json::texto;
use relay_engine::delivery::{dirty, resolve};
use relay_engine::sesion_dev::{exigir_idle, harness_de, harness_propio};
use relay_engine_base::cierre_main::{fusion_vacia, sincronizar};
use relay_engine_base::lanzamiento::{entrada, ubicacion, vinculo};
use relay_git::arbol::{Git, GitCli};
use relay_git::github::GhCli;
use relay_request::candado::candado_lanzar;
use relay_request::close::{
    cerrar_pr_huerfana, integrada_por_otro, sello_cierre, verificar_cierre, Cuadro,
};
use relay_request::deploy;
use relay_request::identidad::identidad_contradice;
use relay_request::retiro::motivo_pedido_vivo;
use relay_request::worktree_marca::borrar_rama_remota;
use relay_request::worktree_marca::metadata;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const SIN_LANZAMIENTO: &str = "pedido sin lanzamiento único registrado";

/// GitHub says the receipt's PR merged `tip` as its head and `sha` is that
/// merge: a squash or rebase merge never puts `tip` in main's ancestry, so
/// the forge is the only witness that the delivery reached main.
///
/// Otherwise it returns the PR head GitHub merged as `sha`: a rebased head
/// that is a parent of that merge, or a head that descends from `tip` (the
/// PR grew after the receipt and was squashed). An open or unmerged PR
/// matches neither.
fn merge_por_forja(
    git: &dyn Git,
    project: &Path,
    data: &Value,
    tip: &str,
    sha: &str,
) -> (bool, Option<String>) {
    let Some(pr) = crate::reconciliar::pr_de_forja(&GhCli, data) else {
        return (false, None);
    };
    if crate::reconciliar::merge_de_forja(&pr, tip).is_some_and(|merge| merge == sha) {
        return (true, None);
    }
    let fundida = pr
        .get("merged_at")
        .is_some_and(|m| m.as_str().is_some_and(|s| !s.is_empty()));
    let merge = pr.get("merge_commit_sha").and_then(Value::as_str);
    let head = pr.pointer("/head/sha").and_then(Value::as_str);
    let (true, Some(merge), Some(head)) = (fundida, merge, head) else {
        return (false, None);
    };
    // What reached main is the merged head: a parent of the merge commit
    // (rebased head), or a head that holds the delivery (a squash of a PR
    // that grew after the receipt, #1932: no parent, no tip in main).
    if merge != sha
        || head == tip
        || !relay_git::en_main(git, project, sha)
        || !(relay_git::ancestro(git, project, tip, head).unwrap_or(false)
            || relay_git::padres(git, project, sha)
                .is_some_and(|padres| padres.iter().any(|p| p == head)))
    {
        return (false, None);
    }
    (true, Some(head.to_string()))
}

/// A head past the delivered `tip` that loses no work once `tip` is in main:
/// every non-merge commit of `tip..head` is already in `origin/main`, so the
/// head only synced with main after the delivery.
fn ya_en_main(git: &dyn Git, project: &Path, head: &str, tip: &str, tip_en_main: bool) -> bool {
    let rango = format!("{tip}..{head}");
    tip_en_main
        && (relay_git::en_main(git, project, head)
            || git
                .correr(
                    project,
                    &[
                        "rev-list",
                        "--no-merges",
                        &rango,
                        "^refs/remotes/origin/main",
                    ],
                )
                .is_ok_and(|propios| propios.trim().is_empty()))
}

fn rama_actual(git: &dyn Git, project: &Path, branch: &str) -> Option<String> {
    git.correr(
        project,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )
    .ok()
    .map(|s| s.trim().to_string())
}

/// Best-effort: the declared build output goes even when the worktree is
/// kept (live session, kept branch, removal error), plus always Rust's own
/// `target/`, which needs no declaration (DESCARTE-LIBERA-TARGET). Never
/// fails the caller: build output is regenerable, keeping it is never
/// needed to rescue work. Returns the freed `target/` bytes.
pub fn free_kept_build_dirs(project: &Path, dir: &Path) -> u64 {
    let dirs = relay_config::leer(project)
        .map(|c| relay_engine::recursos::build_dirs(&c))
        .unwrap_or_default();
    let _ = relay_engine::recursos::remove_build_dirs(dir, &dirs);
    relay_engine::recursos::liberar_target(dir)
}

/// The one retirement sequence: frees the build output, retires the worktree
/// at `entry.directory` and the preview worktree `extra`, then deletes the
/// branch at `tip` only when no live request holds it
/// (`motivo_pedido_vivo`) and its tip is safe ([`borrar_rama_si_libre`]);
/// otherwise the branch stays standing. Returns the kept branch refs (empty
/// when the branch went). `retirar_terminal` arms entry/tip/extra and calls
/// this; `descartar` and the ticket sweep call it directly.
pub fn retirar_restos(
    root: &Path,
    git: &dyn Git,
    entry: &Value,
    tip: Option<&str>,
    extra: Option<&Path>,
) -> Result<Vec<String>, String> {
    let project = Path::new(texto(entry, "project"));
    let dir = Path::new(texto(entry, "directory"));
    free_kept_build_dirs(project, dir);
    retirar_worktree(git, project, dir, true)?;
    if let Some(x) = extra {
        retirar_worktree(git, project, x, true)?;
    }
    let rama = format!("refs/heads/{}", texto(entry, "branch"));
    match tip {
        Some(t)
            if git
                .correr(project, &["rev-parse", "--verify", &rama])
                .is_ok() =>
        {
            match motivo_pedido_vivo(&rama, texto(entry, "id"), &pedidos_vivos(root)) {
                Some(motivo) => {
                    eprintln!("{motivo}");
                    Ok(vec![rama])
                }
                None => match borrar_rama_si_libre(git, project, &rama, t, dir)? {
                    true => Ok(vec![]),
                    false => Ok(vec![rama]),
                },
            }
        }
        _ => Ok(vec![]),
    }
}

/// The one retire path of an already-terminal receipt (CAUSAS-Y-DESCARTE
/// 19:00/19:30): a repeated `cerrar`/`descartar` on a closed, discarded or
/// superseded order returns its receipt and retires the directory, its
/// preview and its branch. The branch goes only when no live request holds
/// it (`motivo_pedido_vivo`) and its tip is safe
/// ([`borrar_rama_si_libre`]); otherwise it is kept and named in
/// `ramas_conservadas`. A marker naming another order still refuses; a
/// missing marker does not. Entry identity comes from the launch entry,
/// with the receipt's own `project`/`branch`/`directory` filling it. Like
/// the first retire, while the worktree stands it demands the idle session
/// and propagates the preview refusal instead of swallowing it.
pub fn retirar_terminal(
    root: &Path,
    git: &dyn Git,
    id: &str,
    data: &Value,
) -> Result<Value, String> {
    let mut map = entrada(root, id, git)
        .ok()
        .and_then(|e| e.as_object().cloned())
        .unwrap_or_default();
    map.entry("id".to_string())
        .or_insert_with(|| Value::String(id.to_string()));
    for k in ["project", "branch", "directory"] {
        if let Some(v) = data.get(k).filter(|v| !v.is_null()) {
            map.insert(k.into(), v.clone());
        }
    }
    let entry = Value::Object(map);
    let directory = PathBuf::from(texto(&entry, "directory"));
    let project = PathBuf::from(texto(&entry, "project"));
    let con_ramas = |hecho: Value, conservadas: Vec<String>| {
        let mut hecho = hecho;
        if let Some(m) = hecho.as_object_mut() {
            m.insert(
                "ramas_conservadas".into(),
                Value::Array(conservadas.into_iter().map(Value::String).collect()),
            );
        }
        hecho
    };
    if directory.as_os_str().is_empty() || project.as_os_str().is_empty() {
        return Ok(con_ramas(data.clone(), Vec::new()));
    }
    if directory.exists() {
        exigir_idle(root, &entry, Some(data), &harness_propio(&project))?;
        if let Some(marca) = metadata(&directory)? {
            if !marker_coincide(Some(&marca), &entry) {
                return Err("metadata no coincide".into());
            }
        }
    }
    let tip = resolve(git, &project, texto(data, "commit"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| rama_actual(git, &project, texto(&entry, "branch")));
    let extra = preview_extra(git, &entry, data)?;
    // The one retirement sequence is `retirar_restos`; this path only arms
    // the entry, tip and preview extra it needs. The entry handed over names
    // this order, as the live-request guard expects.
    let mut para_restos = entry.clone();
    if let Some(m) = para_restos.as_object_mut() {
        m.insert("id".into(), Value::String(id.to_string()));
    }
    let conservadas = retirar_restos(root, git, &para_restos, tip.as_deref(), extra.as_deref())?;
    Ok(con_ramas(data.clone(), conservadas))
}

/// An already-closed close keeps the worktree: it still sheds `target/`,
/// reported on the returned value only — the stored receipt is not rewritten.
fn anotar_target_liberado(hecho: &mut Value, dir: &Path) {
    let n = relay_engine::recursos::liberar_target(dir);
    if n > 0 {
        hecho["target_liberado"] = n.into();
    }
}

/// Stops the dev session of `id` through the one stop door when the idle
/// check failed: a dev alive after the merge is stopped, never a reason to
/// leave the request open (2026-12-20: a dev 49 min past delivery). An
/// unproven stop keeps the original refusal (`err`): the worktree stays put
/// until the stop is proven, exactly as `descartar --detener` leaves it.
fn detener_dev_vivo(
    root: &Path,
    id: &str,
    entry: &Value,
    data: &Value,
    project: &Path,
    err: String,
) -> Result<(), String> {
    let sesion = texto(entry, "session");
    if sesion.is_empty() || relay_engine::pedido_propio::es_sesion_propia(sesion) {
        return Err(err);
    }
    let propio = harness_propio(project);
    let harness = harness_de(entry, &propio);
    match relay_engine::detencion::detener(root, id, harness, sesion, data) {
        relay_core::proceso::Detencion::Probada(_) => Ok(()),
        relay_core::proceso::Detencion::SinPrueba(_) => Err(err),
    }
}

/// Stops the live reviewers of the merged head (REVISOR-MUERE-CON-PEDIDO):
/// best effort here, because the `Mergeada` transition also queues the
/// `StopReviewers` effect the motor retries.
fn detener_revisores(root: &Path, id: &str) {
    if let Err(e) =
        relay_engine::revisores::detener_ronda(root, id, &relay_engine::revisores::detener_sesion)
    {
        eprintln!("[aviso] {id}: revisores no detenidos ({e})");
    }
}

/// Close of request `id` at the integrated `integrado` (any SHA of main
/// holding the delivery).
pub fn cerrar(
    root: &Path,
    id: &str,
    integrado_sha: &str,
    sincroniza: bool,
) -> Result<Value, String> {
    let git = GitCli;
    let entry = match entrada(root, id, &git) {
        Ok(e) => e,
        Err(e) if e == SIN_LANZAMIENTO => {
            return cerrar_manual(root, id, integrado_sha, sincroniza)
        }
        Err(e) => return Err(e),
    };
    let mut data = relay_log::receipt_at(root, id).ok_or("falta una entrega con commit")?;
    if identidad_contradice(&entry, &data) {
        return Err("la entrega no corresponde al lanzamiento".into());
    }
    let project = PathBuf::from(texto(&entry, "project"));
    let directory = PathBuf::from(texto(&entry, "directory"));
    if texto(&data, "status") == "superseded" {
        // Terminal for closing: no-op with its receipt, and the remains
        // retire through the one path (CAUSAS-Y-DESCARTE 19:00/19:30).
        return retirar_terminal(root, &git, id, &data);
    }
    if texto(&data, "status") == "closed" {
        let sha = resolve(&git, &project, integrado_sha)?;
        let hecho = ya_cerrado(&git, &project, data, &sha)?;
        return retirar_terminal(root, &git, id, &hecho);
    }
    let sha = resolve(&git, &project, integrado_sha)?;
    let verificado: Option<String> =
        Some(texto(&data, "verified").to_string()).filter(|v| !v.is_empty());
    let reanudado = texto(&data, "status") == "verified"
        || (crate::reconciliar::mergeado(&data) && verificado.is_some());
    if !relay_git::en_main(&git, &project, &sha)
        || (reanudado && !relay_git::en_main(&git, &project, verificado.as_deref().unwrap_or(&sha)))
    {
        return Err(
            verificar_cierre(Some(verificado.as_deref().unwrap_or(&sha)), &sha, false)
                .err()
                .map_or_else(
                    || "--integrado no está en origin/main".into(),
                    |e| e.to_string(),
                ),
        );
    }
    // The merge is confirmed in main: the close owns everything that hangs
    // from the request (2026-12-20: dev 49 min past delivery, reviewers of a
    // merged head). A dev still alive is stopped with proof, never left as a
    // reason to keep the request open; its reviewers stop either way.
    if let Err(e) = exigir_idle(root, &entry, Some(&data), &harness_propio(&project)) {
        detener_dev_vivo(root, id, &entry, &data, &project, e)?;
        data = relay_log::receipt_at(root, id).unwrap_or(data);
    }
    detener_revisores(root, id);
    let tip = resolve(&git, &project, texto(&data, "commit"))?;
    let mut validos = esperados(&git, &project, &tip, &data)?;
    let aviso = sincroniza
        .then(|| sincronizar(&git, &project))
        .transpose()?
        .and_then(|s| s.aviso().map(str::to_string));
    let (merge_forja, head_rebasado) = merge_por_forja(&git, &project, &data, &tip, &sha);
    let por_forja = !relay_git::en_main(&git, &project, &tip) && merge_forja;
    // The head the forge merged is a judged head even when the receipt
    // missed its registration (#1932: the PR grew after `registrar-pr`).
    if por_forja {
        validos.extend(head_rebasado.clone());
    }
    // A delivery whose content already landed under another commit (a
    // squash, a reubicar onto main) needs no PR nor preview to close: the
    // board derives it in main by the same empty-merge rule.
    let tip_en_main =
        por_forja || relay_git::en_main(&git, &project, &tip) || fusion_vacia(&git, &project, &tip);
    if data.get("preview").is_none() && !tip_en_main {
        return Err("falta registrar preview o --sin-preview; no se retira la entrega".into());
    }
    let existe = directory.exists();
    let md = if existe { metadata(&directory)? } else { None };
    let (mut cabeza, mut huerfano) = (None, false);
    if reanudado && existe && md.is_none() && !directory.join(".git").exists() {
        if directory != ubicacion(&project, texto(&entry, "id")).0 {
            return Err("metadata no coincide".into());
        }
        let d = directory.to_string_lossy();
        let _ = git.correr(&project, &["worktree", "unlock", &d]);
        std::fs::remove_dir_all(&directory).map_err(|e| e.to_string())?;
        git.correr(&project, &["worktree", "prune"])
            .map_err(|e| e.to_string())?;
    } else if existe {
        if !marker_coincide(md.as_ref(), &entry) {
            return Err("metadata no coincide".into());
        }
        if !reanudado {
            (cabeza, huerfano) = cabeza_o_huerfano(&git, &directory, tip_en_main)?;
            if let Some(c) = cabeza.as_deref().filter(|_| !huerfano) {
                if validos.contains(c) {
                    // HEAD still at the delivered tip: dirt is the dev's own,
                    // not the merge step's. Merged still refuses it. An own
                    // request's worktree is the reviewers' disposable copy:
                    // the supervisor works elsewhere, so nothing is lost.
                    if !relay_engine::pedido_propio::es_id_propio(id) {
                        dirty(&git, &directory)?;
                    }
                } else if !ya_en_main(&git, &project, c, &tip, tip_en_main) {
                    return Err("el worktree avanzó después de entregar".into());
                }
            }
        }
    } else if !tip_en_main && verificado.as_deref() != Some(sha.as_str()) {
        return Err("el worktree desapareció antes del cierre; requiere revisión".into());
    }
    let base = texto(&entry, "base");
    if !por_forja {
        integrado(&git, &project, &sha, &tip, base)?;
    }
    let branch = texto(&entry, "branch");
    let actual = rama_actual(&git, &project, branch);
    if let Some(a) = actual.as_deref() {
        if reanudado && !relay_git::en_main(&git, &project, a) {
            return Err(format!(
                "la rama {branch} apunta a {}, fuera de origin/main: falta integrar ese commit; \
                 el recibo sigue verified",
                &a[..a.len().min(12)]
            ));
        }
        if !reanudado && !validos.contains(a) && !ya_en_main(&git, &project, a, &tip, tip_en_main) {
            return Err("la rama avanzó durante el cierre".into());
        }
    }
    let extra = if reanudado {
        None
    } else {
        preview_extra(&git, &entry, &data)?
    };
    if let Some(dir) = &extra {
        let sha_preview = texto(data.get("preview").unwrap_or(&Value::Null), "sha");
        integrado(&git, &project, &sha, sha_preview, base)?;
        dirty(&git, dir)?;
    }
    let mut cambios = Map::new();
    cambios.insert("verified".into(), json!(sha));
    if let Some(a) = &aviso {
        cambios.insert("sin-sincronizar".into(), json!(a));
    }
    let cuadro = Cuadro {
        tip_en_main,
        existe_dir: existe,
        cabeza_es_tip: cabeza.as_deref() == Some(tip.as_str()),
        tiene_preview: data.get("preview").is_some(),
        tiene_pr: relay_request::recibos::tiene_pr(&data),
        sha: sha.clone(),
    };
    if let Some(sello) = sello_cierre(&cuadro) {
        cambios.insert("cerrado-por".into(), json!(sello));
    }
    let pr_para_cierre = data.get("pr").and_then(Value::as_u64).filter(|n| *n > 0);
    if let Some(mut c) = verificar_o_releer(&git, root, id, &project, &sha, cambios, data.clone())?
    {
        anotar_target_liberado(&mut c, &directory);
        return Ok(c);
    }
    if let Some(dir) = extra.filter(|d| d.exists()) {
        git.correr(&project, &["worktree", "remove", &dir.to_string_lossy()])
            .map_err(|e| e.to_string())?;
    }
    // Free (and count) `target/` before retiring the directory, like
    // `retirar_restos` does: afterwards its bytes are unmeasurable.
    let target_liberado = relay_engine::recursos::liberar_target(&directory);
    retirar_worktree(&git, &project, &directory, huerfano || tip_en_main)?;
    if let Some(a) = &actual {
        borrar_rama_si_libre(
            &git,
            &project,
            &format!("refs/heads/{branch}"),
            a,
            &directory,
        )?;
    }
    let mut cierre = Map::new();
    let p = project.to_string_lossy();
    cierre.insert("despliegue".into(), deploy::estado(&GhCli, &p, &sha));
    if let Some(motivo) = borrar_rama_remota(&p, branch)? {
        cierre.insert("rama-remota".into(), json!(motivo));
    }
    // Content that reached main under another commit leaves the PR open with
    // an empty diff: retire it too, best-effort, with a comment.
    let tip_ancestro = relay_git::en_main(&git, &project, &tip);
    if integrada_por_otro(tip_en_main, por_forja, tip_ancestro) {
        if let Some(n) = pr_para_cierre {
            let mut gh = GhCli;
            if let Some(nota) = cerrar_pr_huerfana(&mut gh, &p, &json!({"pr": n}), &sha, true) {
                cierre.insert("pr-cerrada".into(), json!(nota));
            }
        }
    }
    if let Some(mut c) = releer_ya_cerrado(&git, root, id, &project, &sha)? {
        if target_liberado > 0 {
            c["target_liberado"] = target_liberado.into();
        }
        return Ok(c);
    }
    // One close: every observed merge (queue, forge, hand) walks `Mergeada`
    // before `Cerrado`, through the same cohort walk `fusionar` uses and only
    // when missing. A forge merge may have bypassed `fusionar` with a rebased
    // head; the queue path is already `EnColaMerge` and only records the step.
    if relay_request::recibos::tiene_pr(&data) {
        let head = head_rebasado
            .clone()
            .or_else(|| {
                Some(texto(&data, "pr_head"))
                    .filter(|h| !h.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| tip.clone());
        relay_engine_entrega::cohorte_eventos::registrar_mergeada_si_falta(
            root,
            &[id.to_string()],
            &head,
            "cerrar",
            &relay_engine_base::consumidor::ahora_iso(),
        )?;
    }
    let mut cerrado = transicionar(root, id, "closed", cierre, None)?;
    if target_liberado > 0 {
        if let Some(m) = cerrado.as_object_mut() {
            m.insert("target_liberado".into(), target_liberado.into());
        }
    }
    // TABLERO-AL-DIA: el cierre pone al día la fila del ticket con la misma
    // derivación de `status sincronizar`, limitada a esa fila. Fail-open.
    relay_engine::tablero::refrescar_ticket(
        &relay_config::gestion_de(root),
        &relay_engine::tablero::ticket_de(root, id),
    );
    if let Some(texto) = deploy::aviso(cerrado.get("despliegue").unwrap_or(&Value::Null)) {
        eprintln!("{texto}");
    }
    if relay_engine::pedido_propio::es_id_propio(id) {
        avisar_propia_integrada(root, id, pr_para_cierre, &sha, aviso.as_deref());
    }
    Ok(cerrado)
}

/// Tells the supervisor that its own PR is in main. A dev's merge needs no
/// message (the board says it), but the supervisor that opened the PR has
/// nobody else to wake it, and waited on a polling command instead (#2540).
/// `[aviso]` opens no commitment, and `decision` is the class the mailbox
/// takes and wakes for: what comes next is the supervisor's call. A
/// checkout left behind main (`rezago`) goes in the same message. Best
/// effort: the close already happened.
fn avisar_propia_integrada(
    root: &Path,
    id: &str,
    pr: Option<u64>,
    sha: &str,
    rezago: Option<&str>,
) {
    let pr = pr.map_or_else(String::new, |n| format!("PR #{n} "));
    let rezago = rezago.map_or_else(String::new, |r| format!(" Además, {r}."));
    let texto = format!(
        "[aviso] {pr}entró a main en {} y su pedido {id} quedó cerrado: sigue con lo que \
         dependía de ella.{rezago}",
        &sha[..sha.len().min(12)]
    );
    let objeto = format!("integrada:{id}");
    let envio = relay_avisos::envio::Envio {
        clase: "decision",
        remitente: "motor",
        texto: &texto,
        objeto: Some(&objeto),
        head: Some(sha),
        ..relay_avisos::envio::Envio::default()
    };
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: root.to_path_buf(),
        relay: relay_core::entorno::exe_actual(),
    };
    if let Err(e) = relay_avisos::envio::enviar(root, &envio, &entorno) {
        eprintln!("[aviso] {id}: aviso de merge no enviado ({e})");
    }
}

/// Post-merge retire with no receipt: same checks and final state as
/// `cerrar`, no session nor preview; writes no receipt.
fn cerrar_manual(
    root: &Path,
    id: &str,
    integrado_sha: &str,
    sincroniza: bool,
) -> Result<Value, String> {
    let git = GitCli;
    let entry = manual(root, id).ok_or(SIN_LANZAMIENTO)?;
    let project = vinculo(root, Path::new(texto(&entry, "project")), &git)?;
    let sha = resolve(&git, &project, integrado_sha)?;
    let branch = texto(&entry, "branch");
    let tip = rama_actual(&git, &project, branch)
        .ok_or_else(|| format!("la rama {branch} no existe; no hay entrega manual que cerrar"))?;
    let directory = PathBuf::from(texto(&entry, "directory"));
    let sigue = |momento: &str| -> Result<(), String> {
        if directory.exists() {
            let cabeza = git
                .correr(&directory, &["rev-parse", "HEAD"])
                .map_err(|e| e.to_string())?;
            if cabeza.trim() != tip {
                return Err(format!("el worktree avanzó {momento}"));
            }
            dirty(&git, &directory)?;
        }
        Ok(())
    };
    sigue("después de entregar")?;
    integrado(&git, &project, &sha, &tip, texto(&entry, "base"))?;
    let aviso = sincroniza
        .then(|| sincronizar(&git, &project))
        .transpose()?
        .and_then(|s| s.aviso().map(str::to_string));
    if !relay_git::en_main(&git, &project, &sha) {
        return Err(format!(
            "--integrado {} no está en main: usa un SHA de main que contenga la entrega (el tip \
             actual o un ancestro posterior a su integración) y repite el cierre",
            &sha[..sha.len().min(12)]
        ));
    }
    let _candado = candado_lanzar(root)?;
    if !relay_git::en_main(&git, &project, &sha) {
        return Err(
            "main cambió y --integrado ya no está en main; repite con el SHA actual".into(),
        );
    }
    if rama_actual(&git, &project, branch).as_deref() != Some(tip.as_str()) {
        return Err("la rama avanzó durante el cierre".into());
    }
    sigue("durante el cierre")?;
    retirar_worktree(&git, &project, &directory, false)?;
    borrar_rama_si_libre(
        &git,
        &project,
        &format!("refs/heads/{branch}"),
        &tip,
        &directory,
    )?;
    let mut fuera = json!({"id": id, "project": project, "branch": branch,
        "directory": directory, "base": entry.get("base"), "commit": tip,
        "status": "closed", "manual": true, "verified": sha});
    if let Some(a) = aviso {
        fuera["sin-sincronizar"] = json!(a);
    }
    Ok(fuera)
}
