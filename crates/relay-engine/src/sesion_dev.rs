//! A dev session's end and the PM's revert notice, shared by every
//! worktree transition (integrar, cerrar, descartar, reubicar, sin-merge):
//! which harness reads the session, whether it ended, and the `[bloqueo]`
//! sent when a revert in a line conflicts.

use crate::avisos_real::{config_de, EntornoReal};
use crate::proyeccion::recibos::devs_procesados;
use relay_avisos::envio::{enviar, Envio};
use relay_config::roles;
use relay_core::entorno::{exe_real, Sistema};
use relay_core::json::texto;
use relay_git::arbol::{Git, GitCli};
use relay_harness::sesion::{exigir_terminada, Estado, NoObservada, ObservarSesion, Opencode};
use serde_json::Value;
use std::path::Path;

/// Harness without a native store reader: it cannot tell, like
/// `NoSoportado` in Python (passes only for a delivered receipt).
struct SinLector(String);

impl ObservarSesion for SinLector {
    fn estado(&self, _: &str) -> Result<Estado, NoObservada> {
        Err(NoObservada(format!(
            "el harness {} no informa el estado de la sesión",
            self.0
        )))
    }
}

/// A harness without a session reader whose launch recorded the dev
/// process: the process answers (alive = a turn may still run).
struct PorProceso(bool);

impl ObservarSesion for PorProceso {
    fn estado(&self, _: &str) -> Result<Estado, NoObservada> {
        Ok(if self.0 {
            Estado::Ocupada
        } else {
            Estado::Muerta
        })
    }
}

pub fn lector(harness: &str) -> Box<dyn ObservarSesion> {
    match (harness, Opencode::del_entorno(&Sistema)) {
        ("opencode", Some(oc)) => Box::new(oc),
        _ => Box::new(SinLector(harness.to_string())),
    }
}

/// Receipt delivered over the worktree's clean HEAD (`_idle`'s `entregado`).
fn entregado(git: &dyn Git, entry: &Value, data: &Value) -> bool {
    if !matches!(texto(data, "status"), "delivered" | "verified" | "closed") {
        return false;
    }
    let dir = Path::new(texto(entry, "directory"));
    let limpio = git
        .correr(
            dir,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                ":!target/",
            ],
        )
        .is_ok_and(|s| s.trim().is_empty());
    limpio
        && git
            .correr(dir, &["rev-parse", "HEAD"])
            .is_ok_and(|h| h.trim() == texto(data, "commit"))
}

/// The ticket's STATUS row reads `returned` (`_corrige_devuelto`).
/// `_idle`: the dev's session ended (its harness reports it idle or dead,
/// or the reap processed it); a delivery over the clean HEAD only stops a
/// session that is still busy.
pub fn exigir_idle(
    root: &Path,
    entry: &Value,
    data: Option<&Value>,
    propio: &str,
) -> Result<(), String> {
    let sesion = texto(entry, "session");
    let harness = harness_de(entry, propio);
    let dev = crate::reacciones::proceso_dev(entry)
        .or_else(|| data.and_then(crate::reacciones::proceso_dev));
    let observa: Box<dyn ObservarSesion> = match dev {
        Some((pid, desde)) if harness != "opencode" => {
            Box::new(PorProceso(relay_core::proceso::sigue(pid, desde)))
        }
        _ => lector(harness),
    };
    exigir_terminada(
        observa.as_ref(),
        sesion,
        data.is_some_and(|d| entregado(&GitCli, entry, d)),
        devs_procesados(root).contains(sesion),
    )
}

/// The harness that ran a launch: the one it recorded, else the one its
/// session id names (`ses_…` is opencode's), else the project's dev role.
/// The role is today's config: a launch older than a harness change must
/// not be read with the new one.
pub fn harness_de<'a>(entry: &'a Value, propio: &'a str) -> &'a str {
    match texto(entry, "harness") {
        "" if relay_harness::lanzar_opencode::es_sesion_opencode(texto(entry, "session")) => {
            "opencode"
        }
        "" => propio,
        h => h,
    }
}

/// The dev harness of the project's roles, else agent-relay's own (`lanzar.propio`).
pub fn harness_propio(repo: &Path) -> String {
    let de = |p: &Path| roles::harness(&config_de(p).roles_vigentes(), "dev").map(str::to_string);
    de(repo)
        .or_else(|| relay_core::raiz::raiz_repo().and_then(|r| de(&r)))
        .unwrap_or_default()
}

/// Tells the PM which files stopped the revert in its line (`_bloqueo_revert`).
/// `operacion` names it: `reintegra de <id>` or `revert de Integra <id>`.
pub fn bloqueo_revert(root: &Path, entry: &Value, ln: &Value, archivos: &str, operacion: &str) {
    let texto_aviso = format!(
        "[bloqueo] {operacion} en {rama} en conflicto ({archivos}): revert \
         abortado, línea intacta. Resuélvelo a mano en {dir} y repite.",
        rama = texto(ln, "branch"),
        dir = texto(ln, "directory"),
    );
    let envio = Envio {
        clase: "tecnico",
        remitente: "dev_worktree",
        texto: &texto_aviso,
        pm: Some(texto(entry, "pm")).filter(|p| !p.is_empty()),
        ..Envio::default()
    };
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay: exe_real(),
    };
    if let Err(e) = enviar(root, &envio, &entorno) {
        eprintln!("integrar: [bloqueo] no enviado ({e})");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use serde_json::json;

    /// `git status --porcelain` answers `sucio`; `rev-parse HEAD` answers `head`.
    struct Arbol {
        sucio: &'static str,
        head: &'static str,
    }

    impl Git for Arbol {
        fn correr(&self, _: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
            Ok(if args[0] == "status" {
                self.sucio
            } else {
                self.head
            }
            .to_string())
        }
    }

    #[test]
    fn a_launch_without_harness_is_read_by_its_session_id() {
        let opencode = json!({"session": "ses_d7f0aa3d8ffelWLN0lOQKBI8uP"});
        assert_eq!(harness_de(&opencode, "grok"), "opencode");
        let otro = json!({"session": "cb0f8cd9-148d-450e-a037-a9e1163fc547"});
        assert_eq!(harness_de(&otro, "grok"), "grok");
        let dicho = json!({"session": "ses_x", "harness": "codex"});
        assert_eq!(harness_de(&dicho, "grok"), "codex");
    }

    /// Was `test_motor_idle_por_recibo` (head moved, no receipt, receipt on the commit).
    #[test]
    fn delivered_means_a_delivered_receipt_over_the_clean_head() {
        let entry = json!({"directory": "/wt"});
        let recibo = |status: &str| json!({"status": status, "commit": "c1"});
        let limpio = Arbol {
            sucio: "",
            head: "c1",
        };
        for status in ["delivered", "verified", "closed"] {
            assert!(entregado(&limpio, &entry, &recibo(status)), "{status}");
        }
        assert!(!entregado(&limpio, &entry, &recibo("lanzado")));
        let movido = Arbol {
            sucio: "",
            head: "c2",
        };
        assert!(!entregado(&movido, &entry, &recibo("delivered")));
        let sucio = Arbol {
            sucio: " M a.rs",
            head: "c1",
        };
        assert!(!entregado(&sucio, &entry, &recibo("delivered")));
    }

    /// Was `test_idle_puerto::test_adapter_sin_estado_nombra_el_harness` and the
    /// codex half of `test_sid_codex_ausente_de_la_db_de_opencode_no_se_rechaza_por_eso`.
    #[test]
    fn a_harness_without_a_reader_names_itself_and_fails_closed() {
        let err = exigir_terminada(lector("codex").as_ref(), "s", false, false).unwrap_err();
        assert!(err.contains("el harness codex no informa"), "{err}");
        assert_eq!(
            exigir_terminada(lector("codex").as_ref(), "s", true, false),
            Ok(())
        );
    }
}
