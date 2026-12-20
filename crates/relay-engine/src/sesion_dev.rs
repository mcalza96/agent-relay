//! A dev session's end, shared by every worktree transition (cerrar,
//! descartar, reubicar, sin-merge): which harness reads the session and
//! whether it ended.

use crate::avisos_real::config_de;
use crate::proyeccion::recibos::devs_procesados;
use relay_config::roles;
use relay_core::json::texto;
use relay_git::arbol::{Git, GitCli};
use relay_harness::sesion::{exigir_terminada, Estado, NoObservada, ObservarSesion};
use serde_json::Value;
use std::path::Path;

/// The session's end as [`crate::reacciones::viveza_de`] answers it, in
/// the shape [`exigir_terminada`] reads (VIVEZA-RESTO): a live dev is busy
/// (an idle session whose recorded process still runs included), a dead
/// one is over, and an unobservable one names its harness and passes only
/// for a delivered or processed receipt (like `NoSoportado` in Python).
struct PorViveza {
    viveza: crate::reacciones::Viveza,
    harness: String,
}

impl ObservarSesion for PorViveza {
    fn estado(&self, _: &str) -> Result<Estado, NoObservada> {
        use crate::reacciones::Viveza;
        match self.viveza {
            Viveza::Viva => Ok(Estado::Ocupada),
            Viveza::Muerta => Ok(Estado::Muerta),
            Viveza::NoConsultable(razon) => Err(NoObservada(format!(
                "el harness {} no informa el estado de la sesión ({})",
                self.harness,
                razon.as_str()
            ))),
        }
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
    // The launch entry speaks for the session; the process its receipt
    // recorded fills in when the entry carries none.
    let mut datos = entry.clone();
    if crate::reacciones::proceso_dev(entry).is_none() {
        if let (Some(dev), Some(o)) = (data.and_then(|d| d.get("dev")), datos.as_object_mut()) {
            o.insert("dev".into(), dev.clone());
        }
    }
    // An own PR's request: no dev ever ran, its session is synthetic.
    if crate::pedido_propio::es_sesion_propia(sesion) {
        return Ok(());
    }
    let observa = PorViveza {
        viveza: crate::reacciones::viveza_de(
            &datos,
            Some(&crate::recursos::puerto_real(root)),
            relay_core::proceso::viva,
            relay_core::proceso::sigue,
        ),
        harness: harness_de(entry, propio).to_string(),
    };
    exigir_terminada(
        &observa,
        sesion,
        data.is_some_and(|d| entregado(&GitCli, entry, d)),
        devs_procesados(root).contains(sesion),
    )
}

/// The harness that ran a launch: the one it recorded, else the one its
/// session id names (the port's map), else the project's dev role. The
/// role is today's config: a launch older than a harness change must not
/// be read with the new one.
pub fn harness_de<'a>(entry: &'a Value, propio: &'a str) -> &'a str {
    relay_harness::fabrica::harness_de_sesion(
        texto(entry, "harness"),
        texto(entry, "session"),
        propio,
    )
}

/// The dev harness of the project's roles, else agent-relay's own (`lanzar.propio`).
pub fn harness_propio(repo: &Path) -> String {
    let de = |p: &Path| roles::harness(&config_de(p).roles_vigentes(), "dev").map(str::to_string);
    de(repo)
        .or_else(|| relay_core::raiz::raiz_repo().and_then(|r| de(&r)))
        .unwrap_or_default()
}

/// Closes the surface tab the receipt of `pedido` records (ORCA-ADAPTER),
/// before the harness stop: a dev hosted in a visible tab stops with it.
/// Best effort, logged: the harness stop (kill by the pedido marker) stays
/// the fallback.
pub fn cerrar_superficie(root: &Path, pedido: &str) {
    let Some(registro) = relay_engine_base::receipt_base::show(root, pedido)
        .and_then(|d| d.get("superficie").cloned())
    else {
        return;
    };
    if let Err(e) = relay_harness::fabrica::cerrar_de_recibo(&registro) {
        eprintln!("[aviso] {pedido}: the surface tab did not close ({e})");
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
        let ciego = PorViveza {
            viveza: crate::reacciones::Viveza::NoConsultable(crate::reacciones::Razon::SinReporte),
            harness: "codex".into(),
        };
        let err = exigir_terminada(&ciego, "s", false, false).unwrap_err();
        assert!(err.contains("el harness codex no informa"), "{err}");
        assert_eq!(exigir_terminada(&ciego, "s", true, false), Ok(()));
    }

    /// VIVEZA-RESTO: the transitions read the one liveness owner. A living
    /// dev (an idle session whose recorded process still runs included)
    /// stops them even after delivering; a dead one lets them through.
    #[test]
    fn a_living_dev_stops_the_transition_and_a_dead_one_passes() {
        use crate::reacciones::Viveza;
        let con = |viveza| PorViveza {
            viveza,
            harness: "opencode".into(),
        };
        assert!(exigir_terminada(&con(Viveza::Viva), "s", false, false).is_err());
        assert!(exigir_terminada(&con(Viveza::Viva), "s", true, true).is_err());
        assert_eq!(
            exigir_terminada(&con(Viveza::Muerta), "s", false, false),
            Ok(())
        );
    }
    /// An own PR's request never had a dev: its session is the synthetic
    /// `propio-<id>`, which no harness reads, so discarding or closing it
    /// waits for nothing (PO-2136 could not be discarded after VIVEZA-RESTO).
    #[test]
    fn an_own_request_has_no_session_to_wait_for() {
        let root = tempfile::tempdir().expect("tempdir");
        let propio = json!({
            "directory": "/wt",
            "session": crate::pedido_propio::sesion_propia("PO-2136"),
        });
        assert_eq!(exigir_idle(root.path(), &propio, None, "opencode"), Ok(()));
    }
}
