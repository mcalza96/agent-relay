//! `relay dev_worktree aprobar <root> --pr N --sha SHA [--nota T]
//! [--candados-ok MOTIVO] [--borrado-ok TEXTO] [--sin-preview] [--sin-revisores MOTIVO] [--completo]`:
//! the signature is native. `--candados-ok` is the owner's: it needs a
//! decision or typed authorization that cites it. `--sin-revisores` signs
//! without waiting for the review lenses and records its motive.

use crate::args::{flag_present, flag_validado, posicional};
use relay_engine_entrega::aprobar::{aprobar, Aprobacion};
use relay_engine_servicio::decision_dueno::{exigir_decision_dueno, Exigencia};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const USO: &str = "uso: relay dev_worktree aprobar <root> --pr N --sha SHA \
    [--candados-ok \"<motivo>\"] [--borrado-ok \"<palabras del dueño>\"] \
    [--sin-revisores \"<motivo>\"] [--sin-preview] [--nota \"<texto>\"]";

fn falla(e: &str) -> i32 {
    eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
    2
}

/// `args` start at `aprobar`.
pub fn run(args: &[String]) -> i32 {
    let root = posicional(
        &args[1..],
        &[
            "--pr",
            "--sha",
            "--nota",
            "--candados-ok",
            "--borrado-ok",
            "--sin-revisores",
        ],
    );
    let Some(root) = root else {
        eprintln!("{USO}");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => return falla(&e),
    };
    match ejecutar(args, &root) {
        Ok(fila) => {
            let codigo = codigo_salida(&fila);
            let pr = fila.get("pr").cloned().unwrap_or(Value::Null);
            if flag_present(args, "--completo") {
                println!("{fila}");
            } else {
                println!("{}", crate::dev_worktree::resumir(fila, Path::new(&root)));
            }
            if codigo != 0 {
                eprintln!(
                    "aprobar: firma guardada pero la PR {pr} no tiene head registrado; \
                     no se encola (ver merge_auto.accion)"
                );
            }
            codigo
        }
        Err(e) => falla(&e),
    }
}

/// Exit code of a signed row: 1 when the merge stayed unqueued for lack of
/// a PR registration (the signature is saved and printed anyway), else 0.
fn codigo_salida(fila: &Value) -> i32 {
    if relay_engine_entrega::aprobar::sin_pr_registrada(fila) {
        1
    } else {
        0
    }
}

fn ejecutar(args: &[String], root: &Path) -> Result<serde_json::Value, String> {
    // Every flag with a value goes through the validated primitive, so a
    // present-but-valueless flag is an error here — before anything is
    // stamped, signed or registered — instead of looking like absent.
    let pr = flag_validado(args, "--pr")?
        .and_then(|p| p.parse::<u64>().ok())
        .ok_or("--pr debe ser entero positivo")?;
    let sha = flag_validado(args, "--sha")?.ok_or("--sha es obligatorio")?;
    let candados = flag_validado(args, "--candados-ok")?;
    let borrado = flag_validado(args, "--borrado-ok")?;
    let nota = flag_validado(args, "--nota")?;
    let sin_revisores = flag_validado(args, "--sin-revisores")?;
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim();
    if let Some(motivo) = candados.filter(|m| !m.trim().is_empty()) {
        exigir_decision_dueno(&Exigencia {
            buzon,
            accion: "candados-ok",
            motivo,
            root,
            base: root,
            tipo: Some("candados-ok"),
            ticket: None,
        })?;
    }
    let ventana_away = crate::away::ventana_hasta(
        &root.to_string_lossy(),
        relay_core::entorno::epoch_now() as i64,
    )
    .is_some();
    let repo = crate::raiz::raiz_repo().ok_or(crate::raiz::ROOT_NOT_FOUND)?;
    let identidad = crate::identidad::Identidad::de(&repo);
    let firmante = identidad.firmante(root);
    let relay = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
    aprobar(&Aprobacion {
        root,
        pr,
        sha,
        nota,
        candados_ok: candados,
        borrado_ok: borrado,
        ventana_away,
        sin_preview: flag_present(args, "--sin-preview"),
        sin_revisores,
        buzon,
        firmante: &firmante,
        git: &GitCli,
        forja: &GhCli,
        relay: &relay,
    })
}

#[cfg(test)]
mod tests {
    use super::codigo_salida;
    use super::USO;
    use relay_engine_entrega::merge_auto::NoEncolado;
    use serde_json::json;

    /// APROBAR-VE-CANDADOS (point 5): the one help text names every flag
    /// `aprobar` already accepts, `--candados-ok` first among them.
    #[test]
    fn la_ayuda_nombra_candados_ok_sin_revisores_sin_preview_y_nota() {
        for bandera in [
            "--candados-ok",
            "--borrado-ok",
            "--sin-revisores",
            "--sin-preview",
            "--nota",
        ] {
            assert!(USO.contains(bandera), "{bandera} en {USO}");
        }
    }

    #[test]
    fn el_codigo_es_distinto_de_cero_solo_sin_pr_registrada() {
        assert_eq!(codigo_salida(&json!({})), 0);
        assert_eq!(
            codigo_salida(&json!({"merge_auto": {"estado": "merge-encolado"}})),
            0
        );
        assert_eq!(
            codigo_salida(
                &json!({"merge_auto": {"estado": "no-encolado", "codigo": NoEncolado::PROYECTO_AMBIGUO}})
            ),
            0
        );
        assert_eq!(
            codigo_salida(
                &json!({"merge_auto": {"estado": "no-encolado", "codigo": NoEncolado::SIN_PR}})
            ),
            1
        );
        assert_eq!(
            codigo_salida(
                &json!({"merge_auto": {"estado": "no-encolado", "codigo": NoEncolado::SIN_PEDIDOS}})
            ),
            1
        );
    }
}
