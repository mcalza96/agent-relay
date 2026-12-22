//! PROMPT-ENTREGAR-EXACTO: el prompt auto trae el `entregar` exacto.
//!
//! El dev de un lanzamiento automático solo recibía
//! `` `<relay> dev_worktree entregar` `` pelado (sin inbox, sin `--pedido`,
//! sin `--commit`) y entregaba con el id del ticket, que `entregar` rechaza
//! con `[regla:pedido-vivo]`. El prompt generado por `lanzar_auto` debe
//! traer la línea exacta del constructor compartido con `prompt::armar`:
//! inbox, `--pedido <id del pedido lanzado>` y el SHA de su worktree.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::lanzador::encolar::Puerto;
use relay_engine_entrega::lanzador::auto::lanzar_auto;
use serde_json::Value;
use std::process::Command;

struct Falso;
impl Puerto for Falso {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        None
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

/// Mundo mínimo: una gestión con un ticket `pending` lanzable sin prompt
/// propio (sin `prompts/<T>-dev.md` ni `## Prompt dev`) y un proyecto cuyo
/// `local.toml` apunta a su inbox. Devuelve (dir temporal, proyecto, inbox).
fn mundo() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
    let gestion = base.join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::write(epic.join("tickets/T-1.md"), "# T-1\n\n## Qué\nHaz T-1.\n").unwrap();
    std::fs::write(
        epic.join("STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T-1 | pm/x |  | pending |  |  |  |\n",
    )
    .unwrap();
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(root.join("PM-x.md"), "").unwrap();
    let project = base.join("app");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&project)
        .status()
        .unwrap();
    std::fs::write(
        project.join(".agent-relay/local.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    // Casa vacía: la proyección no lee el registro real de proyectos.
    let casa = base.join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    (tmp, project, root)
}

/// El prompt auto generado por `lanzar_auto` contiene `--pedido <id>` con
/// el id del pedido lanzado, la ruta del inbox y el `git -C` de su worktree
/// (la misma línea exacta que `prompt::armar` agrega al lanzar).
#[test]
fn el_prompt_auto_trae_el_entregar_exacto_del_pedido_lanzado() {
    let (_tmp, project, root) = mundo();
    let ids = lanzar_auto(&root, Some(&project), None, &Falso);
    assert_eq!(
        ids.len(),
        1,
        "lanzar_auto encola el ticket lanzable: {ids:?}"
    );
    let id = &ids[0];
    let texto = std::fs::read_to_string(root.join(".lanzar/prompts-auto/T-1-auto.md")).unwrap();
    assert!(
        texto.contains(&format!("--pedido {id}")),
        "falta --pedido {id} en el prompt auto:\n{texto}"
    );
    assert!(
        texto.contains(&*root.to_string_lossy()),
        "falta la ruta del inbox {} en el prompt auto:\n{texto}",
        root.display()
    );
    let dir = relay_engine_base::lanzamiento::ubicacion(&project, id).0;
    let exacta = format!(
        "dev_worktree entregar {} --pedido {id} --commit $(git -C {} rev-parse HEAD)",
        root.display(),
        dir.display()
    );
    assert!(
        texto.contains(&exacta),
        "falta la línea exacta {exacta:?} en el prompt auto:\n{texto}"
    );
}

/// LANZAR-SIN-PM: a lane with no `PM-*` mailbox still launches, and the
/// canonical dev prompt names no PM and ends in «Entrega y termina».
#[test]
fn a_lane_without_pm_launches_and_the_canonical_prompt_names_no_pm() {
    let (_tmp, project, root) = mundo();
    let gestion = root.parent().unwrap();
    std::fs::remove_file(root.join("PM-x.md")).unwrap();
    std::fs::write(
        gestion.join("epic-x/STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T-1 | sin-pm |  | pending |  |  |  |\n",
    )
    .unwrap();
    let ids = lanzar_auto(&root, Some(&project), None, &Falso);
    assert_eq!(ids.len(), 1, "no PM owner is no block: {ids:?}");
    let texto = std::fs::read_to_string(root.join(".lanzar/prompts-auto/T-1-auto.md")).unwrap();
    // The worktree path may spell PM (the ticket id); the prompt itself
    // must not.
    let base = root.parent().unwrap().parent().unwrap();
    let sin_rutas = texto.replace(&base.to_string_lossy().into_owned(), "<base>");
    assert!(
        !sin_rutas.contains("PM"),
        "the prompt names no PM:\n{texto}"
    );
    assert!(
        texto.trim_end().ends_with("Entrega y termina."),
        "the prompt ends in the delivery:\n{texto}"
    );
}

/// AUTO-DEV-HARNESS: a PM registered on another harness never decides the
/// dev's harness. The automatic launch leaves it to the project's
/// `[roles.dev].harness` (2026-12-16: PM-ejecutable on opencode sent two
/// auto launches to opencode while the project ran devs on claude).
#[test]
fn el_lanzamiento_auto_no_hereda_el_harness_del_pm() {
    let (_tmp, project, root) = mundo();
    std::fs::write(
        root.join(".pm-sessions.json"),
        r#"{"PM-x": {"id": "ses-pm", "harness": "opencode"}}"#,
    )
    .unwrap();
    let ids = lanzar_auto(&root, Some(&project), None, &Falso);
    assert_eq!(
        ids.len(),
        1,
        "lanzar_auto encola el ticket lanzable: {ids:?}"
    );
    let v = relay_log::receipt_at(&root, &ids[0]).expect("pedido encolado");
    assert_eq!(
        v.get("harness"),
        Some(&Value::Null),
        "el pedido auto tomó el harness del PM: {v}"
    );
}
