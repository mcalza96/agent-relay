//! `relay dev_worktree integrar <root> --pedido ID [--candados-ok MOTIVO]
//! [--completo]` (RUST-90-ESTADO): the PM merges a verified delivery into its
//! line with `merge --no-ff`, in the line's worktree. Port of
//! `worktree/lines.py::integrate`.
//!
//! Checks run under the launch lock; the merge, the receipt projection, the
//! push and the PR registration run outside it (TRANSICION-UNICA,
//! INTEGRAR-SIN-AUTOBLOQUEO: the receipt writer and `registrar` take the same
//! non-reentrant lock).

use relay_avisos::envio::{enviar, Envio};
use relay_config::roles;
use relay_core::entorno::Sistema;
use relay_engine::avisos_real::{config_de, EntornoReal};
use relay_engine::lanzamiento::entrada;
use relay_engine::proyeccion::recibos::devs_procesados;
use relay_engine::proyeccion::status::{estado_escrito, filas_status};
use relay_gate::borrados::{revisar, Salida};
use relay_git::arbol::{Git, GitCli};
use relay_harness::sesion::{exigir_terminada, Estado, NoObservada, ObservarSesion, Opencode};
use relay_request::integrar_reglas::{
    anotar_candados_ok, bajo_candado, congelada, corrige_devuelto as devuelto, pr_a_registrar,
    previas,
};
use relay_request::lineas_descarte::candado_lanzar;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::{lineas, lineas_integra};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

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

pub(crate) fn lector(harness: &str) -> Box<dyn ObservarSesion> {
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
pub(crate) fn exigir_idle(
    root: &Path,
    entry: &Value,
    data: Option<&Value>,
    propio: &str,
) -> Result<(), String> {
    let sesion = texto(entry, "session");
    let harness = match texto(entry, "harness") {
        "" => propio,
        h => h,
    };
    exigir_terminada(
        lector(harness).as_ref(),
        sesion,
        data.is_some_and(|d| entregado(&GitCli, entry, d)),
        devs_procesados(root).contains(sesion),
    )
}

/// The dev harness of the project's roles, else agent-relay's own (`lanzar.propio`).
pub(crate) fn harness_propio(repo: &Path) -> String {
    let de = |p: &Path| roles::harness(&config_de(p).roles_vigentes(), "dev").map(str::to_string);
    de(repo)
        .or_else(|| crate::enrutador::raiz_repo().and_then(|r| de(&r)))
        .unwrap_or_default()
}

fn corrige_devuelto(entry: &Value) -> bool {
    let (gestion, ticket) = (texto(entry, "gestion"), texto(entry, "ticket"));
    if gestion.is_empty() || ticket.is_empty() {
        return false;
    }
    let estados: Vec<Option<String>> = filas_status(Path::new(gestion))
        .into_iter()
        .filter(|(t, _, _)| t == ticket)
        .map(|(_, _, celdas)| celdas.get(3).and_then(|c| estado_escrito(c)))
        .collect();
    devuelto(&estados)
}

/// `integrable.exigir` past the hold: deleted assertions stop here.
fn exigir_candados(git: &dyn Git, entry: &Value, data: &Value) -> Result<(), String> {
    let project = match texto(data, "project") {
        "" => texto(entry, "project"),
        p => p,
    };
    let commit = texto(data, "commit");
    if commit.is_empty() || !Path::new(project).join(".git").exists() {
        return Ok(());
    }
    let globs = relay_config::proyecto::leer(Path::new(project))
        .ok()
        .and_then(|c| c.tests_glob)
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string());
    let ok = data.get("candados_ok").and_then(Value::as_str);
    match revisar(git, Path::new(project), commit, ok, &globs) {
        Ok(Salida::Rechazo(t)) => Err(t),
        // git could not judge the diff: closing resolves it, not a rejection.
        Ok(Salida::Pasa(_)) | Err(_) => Ok(()),
    }
}

/// Everything checked under the launch lock (the caller takes it): the
/// launch record, the receipt, the line and the frozen-PR rule.
fn comprobar(root: &Path, id: &str, propio: &str) -> Result<(Value, Value, Value), String> {
    let git = GitCli;
    let entry = entrada(root, id, &git)?;
    let ruta = root.join(".lanzar").join(format!("{id}.delivery"));
    let data: Value = std::fs::read_to_string(&ruta)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .ok_or("falta una entrega con commit")?;
    let nombre = previas(&entry, &data)?;
    exigir_candados(&git, &entry, &data)?;
    let ln = lineas::destino(root, nombre)
        .ok_or_else(|| format!("la línea {nombre} ya no tiene worktree: no se integra"))?;
    exigir_idle(root, &entry, Some(&data), propio)?;
    let pr = lineas::pr_de_linea(root, nombre);
    congelada(
        nombre,
        pr,
        pr.is_some() && corrige_devuelto(&entry),
        &root.display().to_string(),
    )?;
    Ok((entry, data, ln))
}

/// Tells the PM which files stopped the revert in its line (`_bloqueo_revert`).
/// `operacion` names it: `reintegra de <id>` or `revert de Integra <id>`.
pub(crate) fn bloqueo_revert(
    root: &Path,
    entry: &Value,
    ln: &Value,
    archivos: &str,
    operacion: &str,
) {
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
        relay: std::env::current_exe().ok(),
    };
    if let Err(e) = enviar(root, &envio, &entorno) {
        eprintln!("integrar: [bloqueo] no enviado ({e})");
    }
}

/// Integrates request `id`; returns the projected receipt.
pub fn integrar(root: &Path, id: &str, repo: &Path) -> Result<Value, String> {
    let propio = harness_propio(repo);
    let (entry, data, ln) = bajo_candado(|| candado_lanzar(root), || comprobar(root, id, &propio))?;
    let git = GitCli;
    let project = Path::new(texto(&entry, "project"));
    let tip = git
        .correr(
            project,
            &[
                "rev-parse",
                &format!("{}^{{commit}}", texto(&data, "commit")),
            ],
        )
        .map_err(|e| e.to_string())?;
    let nombre = texto(&entry, "linea");
    let hecho = lineas_integra::integrar(root, nombre, id, texto(&entry, "ticket"), tip.trim())?;
    if let Some(conflicto) = hecho.get("conflicto").and_then(Value::as_array) {
        let archivos: Vec<&str> = conflicto.iter().filter_map(Value::as_str).collect();
        let lista = if archivos.is_empty() {
            "sin archivos listados".to_string()
        } else {
            archivos.join(", ")
        };
        bloqueo_revert(root, &entry, &ln, &lista, &format!("reintegra de {id}"));
        return Err(format!(
            "conflicto al reintegrar {id} en {} ({lista}): revert abortado, línea intacta, \
             PM avisado con [bloqueo]",
            texto(&ln, "branch")
        ));
    }
    let head = texto(&hecho, "head").to_string();
    let mut datos = Map::new();
    datos.insert("linea_integrada".into(), Value::String(head.clone()));
    let cambio = Cambio {
        datos,
        esperado: Some(data),
        ..Cambio::default()
    };
    let mut proyectado = recibo_escritor::actualizar(root, id, &cambio, "integrar")?;
    let pr = pr_a_registrar(lineas::pr_abierta_de_linea(root, nombre), |pr| {
        crate::dev_worktree_integrar_pr::sigue_abierta(project, pr)
    });
    if let Some(pr) = pr {
        git.correr(project, &["push", "origin", texto(&ln, "branch")])
            .map_err(|e| e.to_string())?;
        crate::dev_worktree_integrar_pr::registrar_linea(root, id, pr, &head, repo)?;
        proyectado = std::fs::read_to_string(root.join(".lanzar").join(format!("{id}.delivery")))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(proyectado);
    }
    Ok(proyectado)
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
}

/// `args` start at `integrar`.
pub fn run(args: &[String]) -> i32 {
    let root = args.iter().enumerate().skip(1).find_map(|(i, a)| {
        (!a.starts_with("--") && !matches!(args[i - 1].as_str(), "--pedido" | "--candados-ok"))
            .then_some(a)
    });
    let (Some(root), Some(id)) = (root, flag(args, "--pedido")) else {
        eprintln!("uso: relay dev_worktree integrar <root> --pedido ID [--candados-ok MOTIVO]");
        return 2;
    };
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| PathBuf::from(root));
    let resultado = (|| {
        let repo = crate::enrutador::raiz_repo()
            .ok_or("no se encontró la raíz de agent-relay (scripts/cli/relay.py)")?;
        anotar_candados_ok(&root, id, flag(args, "--candados-ok"))?;
        integrar(&root, id, &repo)
    })();
    match resultado {
        Ok(v) if args.iter().any(|a| a == "--completo") => {
            println!("{v}");
            0
        }
        Ok(v) => {
            println!("{}", crate::dev_worktree::resumir(v, &root));
            0
        }
        Err(e) => {
            eprintln!(
                "error: {e}\nNo retires manualmente la entrega. Usa el inbox registrado y \
                 conserva el error completo (sin ocultarlo con tail)."
            );
            2
        }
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
