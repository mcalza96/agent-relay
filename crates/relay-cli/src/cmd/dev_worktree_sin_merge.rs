//! `relay dev_worktree cerrar <root> --pedido ID --sin-merge --reporte R`
//! (RUST-66 step 2, MD-4): closes a read-only request (Lane «solo lectura»)
//! without a merge. Port of `worktree/close.py::close_sin_merge`: the line
//! integra is reverted, the worktree and the anchor branch are retired and
//! the receipt is written `closed` with `sin_merge` and the report.

use crate::dev_worktree_cerrar_pasos::{borrar_rama_si_libre, leer, retirar_worktree, texto};
use crate::dev_worktree_descartar::revertir;
use crate::dev_worktree_integrar::{exigir_idle, harness_propio};
use relay_engine::cierre_git::marker_coincide;
use relay_engine::lanzamiento::entrada;
use relay_engine::proyeccion::status::filas_status;
use relay_git::arbol::Git;
use relay_request::lineas_sync::metadata;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{Map, Value};
use std::path::Path;

pub const SOLO_LECTURA: &str = "solo lectura";
const LLAVES: [&str; 7] = [
    "id",
    "project",
    "branch",
    "base",
    "gestion",
    "directory",
    "session",
];

/// The normalized Lane of the ticket's only row in `epic-*/STATUS.md`;
/// `None` without exactly one row (`state.lane`).
pub fn lane(gestion: &Path, ticket: &str) -> Option<String> {
    let filas: Vec<_> = filas_status(gestion)
        .into_iter()
        .filter(|(_, t, _)| t == ticket)
        .collect();
    let [(_, _, celdas)] = filas.as_slice() else {
        return None;
    };
    let celda = celdas.get(1)?.trim_matches(|c| c == '*' || c == ' ');
    Some(
        celda
            .to_lowercase()
            .replace('-', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

pub(crate) fn exigir_limpio(git: &dyn Git, dir: &Path) -> Result<(), String> {
    let sucios = git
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
    if sucios.trim().is_empty() {
        return Ok(());
    }
    let lista: Vec<&str> = sucios
        .lines()
        .filter_map(|l| l.get(3..))
        .map(str::trim)
        .collect();
    Err(format!(
        "el worktree tiene cambios sin commit o archivos sin seguimiento: {}",
        lista.join(", ")
    ))
}

fn exigir_reporte(gestion: &Path, reporte: &str) -> Result<std::path::PathBuf, String> {
    let error = || "--reporte debe ser un archivo no vacío dentro de la carpeta de gestión";
    let ruta = std::fs::canonicalize(reporte).map_err(|_| error())?;
    let gestion = std::fs::canonicalize(gestion).map_err(|_| error())?;
    let lleno = std::fs::read_to_string(&ruta).is_ok_and(|t| !t.trim().is_empty());
    if !lleno || ruta == gestion || !ruta.starts_with(&gestion) {
        return Err(error().into());
    }
    Ok(ruta)
}

/// Closes read-only request `id` with report `reporte`; idempotent.
pub fn cerrar_sin_merge(
    root: &Path,
    id: &str,
    reporte: &str,
    git: &dyn Git,
) -> Result<Value, String> {
    let entry = entrada(root, id, git)?;
    let ruta = root.join(".lanzar").join(format!("{id}.delivery"));
    let previo = leer(&ruta);
    let data = previo.clone().unwrap_or_else(|| {
        LLAVES
            .iter()
            .filter_map(|k| entry.get(*k).map(|v| ((*k).to_string(), v.clone())))
            .collect::<Map<_, _>>()
            .into()
    });
    if LLAVES.iter().any(|k| data.get(*k) != entry.get(*k)) {
        return Err("el recibo no corresponde al lanzamiento".into());
    }
    if texto(&data, "status") == "closed" {
        return Ok(data);
    }
    let gestion = Path::new(texto(&entry, "gestion"));
    let ticket = texto(&entry, "ticket");
    let hallada = lane(gestion, ticket);
    if hallada.as_deref() != Some(SOLO_LECTURA) {
        let hallada = hallada.unwrap_or_else(|| "sin fila única en epic-*/STATUS.md".into());
        return Err(format!(
            "{ticket}: Lane «{hallada}»; --sin-merge solo cierra tickets con Lane \
             «{SOLO_LECTURA}» y no adivina"
        ));
    }
    let reporte = exigir_reporte(gestion, reporte)?;
    let project = Path::new(texto(&entry, "project"));
    let dir = Path::new(texto(&entry, "directory"));
    exigir_idle(root, &entry, previo.as_ref(), &harness_propio(project))?;
    // LINEA-REVERT: an integra in the line goes out by revert before anything is retired.
    let revertido = revertir(root, &entry)?.is_some();
    if dir.exists() {
        if !marker_coincide(metadata(dir)?.as_ref(), &entry) {
            return Err("metadata no coincide".into());
        }
        exigir_limpio(git, dir)?;
    }
    let rama = format!("refs/heads/{}", texto(&entry, "branch"));
    let tip = git
        .correr(project, &["rev-parse", "--verify", &rama])
        .ok()
        .map(|t| t.trim().to_string());
    if let Some(t) = &tip {
        let base = texto(&entry, "base");
        if !revertido && git.correr(project, &["diff", "--quiet", base, t]).is_err() {
            return Err(
                "la rama trae cambios; un ticket de solo lectura no deja commits \
                        (usa el cierre con merge)"
                    .into(),
            );
        }
    }
    retirar_worktree(git, project, dir, true)?;
    if let Some(t) = &tip {
        borrar_rama_si_libre(git, project, &rama, t, dir)?;
    }
    let mut datos: Map<String, Value> = data
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| *k != "id" && *k != "status")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    datos.insert("sin_merge".into(), true.into());
    datos.insert(
        "reporte".into(),
        reporte.to_string_lossy().into_owned().into(),
    );
    let cambio = Cambio {
        a: Some("closed".into()),
        datos,
        esperado: previo,
        ..Cambio::default()
    };
    recibo_escritor::actualizar(root, id, &cambio, "cerrar")
}
