//! `relay dev_worktree reubicar <root> --pedido ID [--continuar|--abortar]`
//! (RUST-66 step 2, MD-4): brings a delivery without a line onto the current
//! `origin/main` by a merge in its own worktree. Port of
//! `worktree/close.py::rebase`. Only on conflict: a registered PR whose
//! merge with main is clean is integrated by the merge row (SOLO-CONFLICTO).

use crate::dev_worktree_entregar_pasos::fase_rapida_roja;
use crate::dev_worktree_sin_merge::exigir_limpio;
use relay_core::json::texto;
use relay_engine::delivery_check::quick;
use relay_engine::sesion_dev::{exigir_idle, harness_propio};
use relay_engine_base::lanzamiento::entrada;
use relay_engine_motor::cierre_git::marker_coincide;
use relay_git::arbol::{Git, GitCli};
use relay_request::identidad::identidad_contradice;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::worktree_marca::metadata;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// REUBICAR-SOBRE-ORIGIN: the base gate and merge use, not the local `main`.
const MAIN: &str = "refs/remotes/origin/main";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    Empezar,
    Continuar,
    Abortar,
}

fn correr(git: &dyn Git, dir: &Path, args: &[&str]) -> Result<String, String> {
    git.correr(dir, args)
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
}

/// The git operation left half-done in the worktree (`merge` or `rebase`).
fn en_curso(git: &dyn Git, dir: &Path) -> Option<&'static str> {
    [
        ("MERGE_HEAD", "merge"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
    ]
    .into_iter()
    .find(|(nombre, _)| {
        correr(git, dir, &["rev-parse", "--git-path", nombre]).is_ok_and(|r| dir.join(r).exists())
    })
    .map(|(_, modo)| modo)
}

fn cambiar(
    root: &Path,
    id: &str,
    esperado: &Value,
    datos: Map<String, Value>,
    quitar: bool,
) -> Result<Value, String> {
    let cambio = Cambio {
        datos,
        quitar: if quitar {
            vec!["reubicando".into()]
        } else {
            Vec::new()
        },
        esperado: Some(esperado.clone()),
        ..Cambio::default()
    };
    recibo_escritor::actualizar(root, id, &cambio, "reubicar")
}

/// REUBICAR-TRAS-ROJO-MERGE: a `Devuelto` request is moved onto main only
/// when its return came from a merge-gate red over the delivered head
/// (the PR then re-registers with the new head). A review return still
/// needs a relaunch. Any other state is not judged here.
fn exigir_devuelto_por_merge(root: &Path, id: &str, commit: &str) -> Result<(), String> {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return Ok(());
    };
    let pid = relay_core::ids::PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let devuelto = matches!(
        relay_log::proyeccion::leer(&base, &pid),
        Ok(Some(p)) if p.estado() == &relay_core::estado::Estado::Devuelto
    );
    if !devuelto {
        return Ok(());
    }
    match relay_log::ultimo_gate_terminado(&base, id).map_err(|e| e.to_string())? {
        Some((head, false)) if head == commit => Ok(()),
        _ => Err(format!(
            "{id} volvió por una revisión, no por el gate de merge: no se reubica; relánzalo"
        )),
    }
}

/// Starts, continues or aborts the move of request `id` onto origin/main.
pub fn reubicar(root: &Path, id: &str, modo: Modo, git: &dyn Git) -> Result<Value, String> {
    let entry = entrada(root, id, git)?;
    let mut data = relay_log::receipt_at(root, id).ok_or("falta una entrega con commit")?;
    if identidad_contradice(&entry, &data) {
        return Err("la entrega no corresponde al lanzamiento".into());
    }
    if texto(&data, "status") != "delivered" {
        return Err("solo una entrega pendiente admite reubicar".into());
    }
    let project = PathBuf::from(texto(&entry, "project"));
    exigir_idle(root, &entry, Some(&data), &harness_propio(&project))?;
    let dir = PathBuf::from(texto(&entry, "directory"));
    if !marker_coincide(metadata(&dir)?.as_ref(), &entry) {
        return Err("metadata no coincide".into());
    }
    let mut pendiente = data.get("reubicando").filter(|v| v.is_object()).cloned();
    match (modo, &pendiente) {
        (Modo::Empezar, Some(_)) => {
            return Err("reubicación en curso; usa --continuar o --abortar".into())
        }
        (Modo::Empezar, None) => {
            let commit = texto(&data, "commit").to_string();
            if correr(git, &dir, &["rev-parse", "HEAD"])? != commit {
                return Err("el worktree avanzó después de entregar".into());
            }
            exigir_limpio(git, &dir)?;
            exigir_devuelto_por_merge(root, id, &commit)?;
            let sobre = correr(git, &project, &["rev-parse", MAIN])?;
            if relay_git::ancestro(git, &project, &sobre, &commit).unwrap_or(false) {
                return Ok(data);
            }
            let arbol = [
                "merge-tree",
                "--write-tree",
                "--no-messages",
                &sobre,
                &commit,
            ];
            if data.get("pr").is_some_and(|p| !p.is_null()) && git.correr(&project, &arbol).is_ok()
            {
                return Err(format!(
                    "no hace falta reubicar: la fusión del pedido con origin/main {} es limpia \
                     y la fila de merge la integra; reubica solo con conflicto",
                    &sobre[..12.min(sobre.len())]
                ));
            }
            let p = json!({"desde": commit, "sobre": sobre});
            let mut datos = Map::new();
            datos.insert("reubicando".into(), p.clone());
            data = cambiar(root, id, &data, datos, false)?;
            pendiente = Some(p);
            let rama = texto(&entry, "branch");
            let corto = &sobre[..12.min(sobre.len())];
            let mensaje = format!("Sincroniza {rama} con main {corto}");
            if git
                .correr(&dir, &["merge", "--no-ff", "-m", &mensaje, &sobre])
                .is_err()
            {
                return Err(format!(
                    "conflicto al reubicar sobre origin/main {corto}: resuélvelo en {}, haz git \
                     add y repite con --continuar (o --abortar)",
                    dir.display()
                ));
            }
        }
        (_, None) => return Err("no hay reubicación en curso".into()),
        (Modo::Abortar, Some(p)) => {
            if let Some(op) = en_curso(git, &dir) {
                correr(git, &dir, &[op, "--abort"])?;
            }
            if correr(git, &dir, &["rev-parse", "HEAD"])? != texto(p, "desde") {
                return Err(
                    "el worktree no volvió a la entrega original; requiere revisión".into(),
                );
            }
            return cambiar(root, id, &data, Map::new(), true);
        }
        (Modo::Continuar, Some(_)) => {
            let sin = correr(git, &dir, &["diff", "--name-only", "--diff-filter=U"])?;
            if !sin.is_empty() {
                let lista: Vec<&str> = sin.lines().collect();
                return Err(format!("conflictos sin resolver: {}", lista.join(", ")));
            }
            if let Some(op) = en_curso(git, &dir) {
                // No editor: `GitCli` pins a non-interactive session editor
                // on every spawn, so `--continue` never hangs on `vi`.
                let args: &[&str] = if op == "merge" {
                    &["commit", "--no-edit"]
                } else {
                    &["rebase", "--continue"]
                };
                correr(git, &dir, args).map_err(|e| format!("git {op}: {e}"))?;
            }
        }
    }
    let p = pendiente.unwrap_or_default();
    let head = correr(git, &dir, &["rev-parse", "HEAD"])?;
    let rama = format!("refs/heads/{}", texto(&entry, "branch"));
    if correr(git, &dir, &["symbolic-ref", "HEAD"])? != rama {
        return Err("el worktree no quedó en la rama del pedido".into());
    }
    for k in ["sobre", "desde"] {
        // Propagating form: rc 1 fails with the same text `correr` produced.
        match relay_git::ancestro(git, &project, texto(&p, k), &head) {
            Ok(true) => {}
            Ok(false) => {
                return Err(relay_git::Error::Git {
                    args: format!("merge-base --is-ancestor {} {head}", texto(&p, k)),
                    detalle: String::new(),
                }
                .to_string())
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    exigir_limpio(git, &dir)?;
    // REUBICAR-FASES-RAPIDAS: the same quick phases of `gate_entrega` that
    // `entregar` already runs, over the merged tree, before registering it:
    // a sync that leaves the tree red never reaches the PR. A red keeps the
    // move in progress: fix, commit and repeat with --continuar.
    let rapidas = quick(&project, &dir)?;
    if !rapidas.ok {
        return Err(fase_rapida_roja(
            &rapidas,
            "reubicación rechazada",
            "la reubicación sigue en curso: corrige en este worktree, haz commit y repite con --continuar; no es una ronda nueva",
        ));
    }
    let mut reubicada = data
        .get("reubicada")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    reubicada.push(p);
    let mut datos = Map::new();
    datos.insert("commit".into(), head.into());
    datos.insert("reubicada".into(), reubicada.into());
    if data.get("preview_current").is_some() {
        datos.insert("preview_current".into(), false.into());
    }
    cambiar(root, id, &data, datos, true)
}

pub const USO: &str = "uso: relay dev_worktree reubicar <root> --pedido ID [--continuar|--abortar]";

/// `args` start at `reubicar`.
pub fn run(args: &[String]) -> i32 {
    let root = args
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(i, a)| (!a.starts_with("--") && args[i - 1] != "--pedido").then_some(a));
    let pedido = args
        .windows(2)
        .find(|w| w[0] == "--pedido")
        .map(|w| w[1].as_str());
    let continuar = args.iter().any(|a| a == "--continuar");
    let abortar = args.iter().any(|a| a == "--abortar");
    let (Some(root), Some(id), false) = (root, pedido, continuar && abortar) else {
        eprintln!("{USO}");
        return 2;
    };
    let modo = match (continuar, abortar) {
        (true, _) => Modo::Continuar,
        (_, true) => Modo::Abortar,
        _ => Modo::Empezar,
    };
    let root = match relay_core::inbox::require_inbox(Path::new(root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            return 2;
        }
    };
    match reubicar(&root, id, modo, &GitCli) {
        Ok(v) if args.iter().any(|a| a == "--completo") => {
            println!("{v}");
            0
        }
        Ok(v) => {
            println!("{}", crate::dev_worktree::resumir(v, &root));
            0
        }
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            2
        }
    }
}
