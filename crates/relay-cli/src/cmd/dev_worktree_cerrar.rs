//! `relay dev_worktree cerrar <root> --pedido ID --integrado SHA
//! [--sincronizar] [--completo]`: closes an integrated delivery — checks,
//! retires the preview and request worktrees and branch, and moves the
//! receipt `verified` then `closed`. No suites (the gate ran at merge).

use crate::args::{flag, flag_present, posicional};
use crate::dev_worktree_cerrar_pasos::{
    borrar_rama_si_libre, cabeza_o_huerfano, leer_recibo, manual, preview_extra, releer_ya_cerrado,
    retirar_worktree, transicionar, ya_cerrado,
};
use crate::dev_worktree_integrar::{exigir_idle, harness_propio};
use relay_core::json::texto;
use relay_engine::cierre_git::{esperados, integrado, marker_coincide};
use relay_engine::cierre_main::{fusion_vacia, sincronizar};
use relay_engine::delivery::{dirty, resolve};
use relay_engine::lanzamiento::{entrada, ubicacion, vinculo};
use relay_git::arbol::{Git, GitCli};
use relay_git::github::GhCli;
use relay_request::close::{
    cerrar_pr_huerfana, integrada_por_otro, sello_cierre, verificar_cierre, Cuadro,
};
use relay_request::deploy;
use relay_request::integrar_reglas::identidad_contradice;
use relay_request::lineas_descarte::candado_lanzar;
use relay_request::lineas_remotas::borrar_rama_remota;
use relay_request::lineas_sync::metadata;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const SIN_LANZAMIENTO: &str = "pedido sin lanzamiento único registrado";

/// GitHub says the receipt's PR merged `tip` as its head and `sha` is that
/// merge: a squash or rebase merge never puts `tip` in main's ancestry, so
/// the forge is the only witness that the delivery reached main.
///
/// The rebased variant returns the PR head instead: GitHub reports the PR
/// merged, `sha` is its merge commit in `origin/main`, and that merge has
/// the (rebased, not descending from `tip`) head as a parent — what
/// integrated is the judged head, so no lineage tip→head is owed. An open
/// or unmerged PR matches neither.
fn merge_por_forja(
    git: &dyn Git,
    project: &Path,
    data: &Value,
    tip: &str,
    sha: &str,
) -> (bool, Option<String>) {
    let Some(pr) = relay_engine::reconciliar::pr_de_forja(&GhCli, data) else {
        return (false, None);
    };
    if relay_engine::reconciliar::merge_de_forja(&pr, tip).is_some_and(|merge| merge == sha) {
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
    if merge != sha
        || head == tip
        || !relay_git::en_main(git, project, sha)
        || !relay_git::padres(git, project, sha)
            .is_some_and(|padres| padres.iter().any(|p| p == head))
        || relay_git::ancestro(git, project, tip, head).unwrap_or(false)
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

/// An already-closed close keeps the worktree: it still sheds `target/`,
/// reported on the returned value only — the stored receipt is not rewritten.
fn anotar_target_liberado(hecho: &mut Value, dir: &Path) {
    let n = relay_engine::recursos::liberar_target(dir);
    if n > 0 {
        hecho["target_liberado"] = n.into();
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
    let data = leer_recibo(root, id).ok_or("falta una entrega con commit")?;
    if identidad_contradice(&entry, &data) {
        return Err("la entrega no corresponde al lanzamiento".into());
    }
    if texto(&data, "status") == "superseded" {
        let por = match texto(&data, "superseded_by") {
            "" => "None",
            s => s,
        };
        return Err(format!(
            "entrega superada por {por}; no se cierra: retírala con descartar --pedido {id} \
             --motivo \"<texto>\""
        ));
    }
    let project = PathBuf::from(texto(&entry, "project"));
    let directory = PathBuf::from(texto(&entry, "directory"));
    if texto(&data, "status") == "closed" {
        let sha = resolve(&git, &project, integrado_sha)?;
        let mut hecho = ya_cerrado(&git, &project, data, &sha)?;
        anotar_target_liberado(&mut hecho, &directory);
        return Ok(hecho);
    }
    exigir_idle(root, &entry, Some(&data), &harness_propio(&project))?;
    let sha = resolve(&git, &project, integrado_sha)?;
    let reanudado = texto(&data, "status") == "verified";
    let verificado = Some(texto(&data, "verified")).filter(|v| !v.is_empty());
    if !relay_git::en_main(&git, &project, &sha)
        || (reanudado && !relay_git::en_main(&git, &project, verificado.unwrap_or(&sha)))
    {
        return Err(
            verificar_cierre(Some(verificado.unwrap_or(&sha)), &sha, false)
                .err()
                .map_or_else(
                    || "--integrado no está en origin/main".into(),
                    |e| e.to_string(),
                ),
        );
    }
    let tip = resolve(&git, &project, texto(&data, "commit"))?;
    let validos = esperados(&git, &project, &tip, &data)?;
    let aviso = sincroniza
        .then(|| sincronizar(&git, &project))
        .transpose()?
        .and_then(|s| s.aviso().map(str::to_string));
    let (merge_forja, head_rebasado) = merge_por_forja(&git, &project, &data, &tip, &sha);
    let por_forja = !relay_git::en_main(&git, &project, &tip) && merge_forja;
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
                    // not the merge step's. Merged still refuses it.
                    dirty(&git, &directory)?;
                } else if !ya_en_main(&git, &project, c, &tip, tip_en_main) {
                    return Err("el worktree avanzó después de entregar".into());
                }
            }
        }
    } else if !tip_en_main && verificado != Some(sha.as_str()) {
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
        tiene_pr: data.get("pr").is_some(),
        sha: sha.clone(),
    };
    if let Some(sello) = sello_cierre(&cuadro) {
        cambios.insert("cerrado-por".into(), json!(sello));
    }
    if let Some(mut c) = releer_ya_cerrado(&git, root, id, &project, &sha)? {
        anotar_target_liberado(&mut c, &directory);
        return Ok(c);
    }
    let pr_para_cierre = data.get("pr").and_then(Value::as_u64).filter(|n| *n > 0);
    transicionar(root, id, "verified", cambios, Some(data))?;
    if let Some(dir) = extra.filter(|d| d.exists()) {
        git.correr(&project, &["worktree", "remove", &dir.to_string_lossy()])
            .map_err(|e| e.to_string())?;
    }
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
        anotar_target_liberado(&mut c, &directory);
        return Ok(c);
    }
    // A rebased-head forge merge bypassed `fusionar`: the machine owes
    // `Mergeada` on that head before `Cerrado` (recorded through the same
    // cohort walk `fusionar` uses, only when missing).
    if por_forja {
        if let Some(head) = &head_rebasado {
            relay_engine::cohorte_eventos::registrar_mergeada_si_falta(
                root,
                &[id.to_string()],
                head,
                "cerrar",
                &relay_engine::consumidor::ahora_iso(),
            )?;
        }
    }
    let cerrado = transicionar(root, id, "closed", cierre, None)?;
    // TABLERO-AL-DIA: el cierre pone al día la fila del ticket con la misma
    // derivación de `status sincronizar`, limitada a esa fila. Fail-open.
    crate::status::refrescar_ticket(
        &relay_config::gestion_de(root),
        &crate::status::ticket_de(root, id),
    );
    if let Some(texto) = deploy::aviso(cerrado.get("despliegue").unwrap_or(&Value::Null)) {
        eprintln!("{texto}");
    }
    Ok(cerrado)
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

/// `args` start at `cerrar`.
pub fn run(args: &[String]) -> i32 {
    let con_valor = [
        "--pedido",
        "--integrado",
        "--linea",
        "--pr-head",
        "--reporte",
    ];
    let root = posicional(&args[1..], &con_valor);
    let objetivo = flag(args, "--pedido").or(flag(args, "--linea"));
    if flag_present(args, "--sin-merge") {
        let (Some(root), Some(id), Some(reporte), None, None) = (
            root,
            flag(args, "--pedido"),
            flag(args, "--reporte"),
            flag(args, "--integrado"),
            flag(args, "--linea"),
        ) else {
            eprintln!("error: --sin-merge exige --pedido y --reporte, y no lleva --integrado");
            return 2;
        };
        let root = match relay_core::inbox::require_inbox(Path::new(&root)) {
            Ok(buzon) => buzon,
            Err(e) => {
                eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
                return 2;
            }
        };
        let r = crate::dev_worktree_sin_merge::cerrar_sin_merge(&root, id, reporte, &GitCli);
        return terminar(args, &root, r);
    }
    let (Some(root), Some(id), Some(sha)) = (root, objetivo, flag(args, "--integrado")) else {
        eprintln!(
            "uso: relay dev_worktree cerrar <root> (--pedido ID | --linea X [--pr-head H]) \
             --integrado SHA [--sincronizar]"
        );
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            return 2;
        }
    };
    let sincroniza = flag_present(args, "--sincronizar");
    let resultado = if flag(args, "--linea").is_some() {
        crate::dev_worktree_cerrar_linea::cerrar_linea(
            &root,
            id,
            sha,
            sincroniza,
            flag(args, "--pr-head"),
        )
    } else {
        cerrar(&root, id, sha, sincroniza)
    };
    terminar(args, &root, resultado)
}

fn terminar(args: &[String], root: &Path, resultado: Result<Value, String>) -> i32 {
    match resultado {
        Ok(v) => {
            if flag_present(args, "--completo") {
                println!("{v}");
            } else {
                println!("{}", crate::dev_worktree::resumir(v, root));
            }
            // A finished dev may free a machine slot: the projects refused
            // for quota wake at once instead of waiting for their deadline.
            relay_engine::lanzador::reintento::despertar_rechazados(
                relay_core::entorno::agent_relay_dir().as_deref(),
            );
            0
        }
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            2
        }
    }
}
