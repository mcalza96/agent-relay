//! PM-MECHANICAL-BY-CODE: retry continues the previous attempt, the launcher
//! refuses a mechanical relaunch naming the PM command, and `retocar` runs
//! the `[retoque]` commands, commits with the trailer and delivers again.
//!
//! One test per goal, over the decision core (no clock, no network; goal 3
//! uses a scripted git tree).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::retoque;
use relay_git::arbol::GitCli;
use relay_request::register_pr::{previa_sin_pr, Lanzamiento, Recibo};
use serde_json::json;
use std::collections::BTreeMap;
use std::process::Command;

const TICKET: &str = "PM-MECHANICAL-BY-CODE";
const HEAD_VIEJO: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD_NUEVO: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn rama(pid: &str) -> String {
    format!("dev/{pid}")
}

fn recibo(pid: &str, estado: &str, sha: Option<&str>) -> Recibo {
    Recibo {
        id: pid.to_string(),
        ticket: Some(TICKET.to_string()),
        rama: rama(pid),
        estado: Some(estado.to_string()),
        sha: sha.map(str::to_string),
        ..Recibo::default()
    }
}

fn lanzamiento(pid: &str) -> Lanzamiento {
    Lanzamiento {
        id: pid.to_string(),
        ticket: Some(TICKET.to_string()),
        rama: Some(rama(pid)),
    }
}

// Goal 1: a retry without a PR starts at the previous attempt's head.
#[test]
fn retry_sin_pr_continua_el_intento_previo() {
    let r1 = format!("{TICKET}--PM-x--1");
    let r2 = format!("{TICKET}--PM-x--2");
    let lanzamientos = vec![lanzamiento(&r1)];
    let por_id: BTreeMap<String, String> = [(r1.clone(), TICKET.to_string())].into_iter().collect();
    let cabezas: BTreeMap<String, String> =
        [(rama(&r1), HEAD_VIEJO.to_string())].into_iter().collect();
    // Delivered SHA wins over the branch tip.
    let entregado = recibo(&r1, "delivered", Some(HEAD_NUEVO));
    let previa = previa_sin_pr(&[entregado], &por_id, TICKET, &r2, &lanzamientos, &cabezas)
        .expect("el intento entregado deja cabeza");
    assert_eq!(previa.base, HEAD_NUEVO);
    assert_eq!(previa.intento, r1);
    // Undelivered: the tip of its dev/<id> branch.
    let sin_entrega = recibo(&r1, "lanzado", None);
    let previa = previa_sin_pr(
        &[sin_entrega],
        &por_id,
        TICKET,
        &r2,
        &lanzamientos,
        &cabezas,
    )
    .expect("el intento sin entrega deja punta de rama");
    assert_eq!(previa.base, HEAD_VIEJO);
    assert_eq!((previa.intento, previa.rama), (r1.clone(), rama(&r1)));
    // No previous attempt, or only a terminal one: start from main.
    assert!(previa_sin_pr(&[], &por_id, TICKET, &r2, &[], &cabezas).is_none());
    let cerrado = recibo(&r1, "descartado", Some(HEAD_NUEVO));
    assert!(previa_sin_pr(&[cerrado], &por_id, TICKET, &r2, &lanzamientos, &cabezas).is_none());
    // The current request never seeds its own retry.
    let propio = recibo(&r2, "lanzado", Some(HEAD_NUEVO));
    assert!(previa_sin_pr(
        &[propio],
        &por_id,
        TICKET,
        &r2,
        &[lanzamiento(&r2)],
        &cabezas
    )
    .is_none());
}

use relay_core::testkit::git::run as git;

// Goal 3: `retocar` runs `[retoque] comandos`, commits with the trailer and
// delivers the new head again; without the section it refuses naming it.
#[test]
fn retocar_corre_fija_y_entrega_de_nuevo() {
    let d = tempfile::tempdir().unwrap();
    let project = relay_core::fs::canonical(d.path()).unwrap().join("app");
    let root = project.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    let id = "T-9--PM-x--1";
    let (dir, branch) = relay_engine::lanzamiento::ubicacion(&project, id);
    std::fs::create_dir_all(&dir).unwrap();
    // Both the project (the launch must come from the main checkout) and the
    // request worktree are git checkouts; the fix-up commits in the latter.
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.email", "t@t"]);
    git(&dir, &["config", "user.name", "t"]);
    std::fs::write(dir.join("a.txt"), "uno\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "base"]);
    let base = git(&dir, &["rev-parse", "HEAD"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        "[retoque]\ncomandos = [\"printf 'retoque\\\\n' >> a.txt\"]\nfases = [\"fase-x\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": id, "project": project, "branch": branch,
                   "base": base, "directory": dir})
        ),
    )
    .unwrap();
    let salida = retoque::aplicar(&root, id, &GitCli).expect("el retoque aplica");
    assert_eq!(salida.get("id").and_then(|v| v.as_str()), Some(id));
    assert_eq!(
        salida.get("committed").and_then(|v| v.as_bool()),
        Some(true)
    );
    let head = salida
        .get("commit")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    assert!(!head.is_empty() && head != base);
    let mensaje = git(&dir, &["log", "-1", "--format=%B"]);
    assert!(
        mensaje.contains(&retoque::trailer(id)),
        "el commit lleva el trailer: {mensaje}"
    );
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    // Without `[retoque]` the refusal names the section.
    std::fs::write(project.join(".agent-relay/proyecto.toml"), "ui = false\n").unwrap();
    let err = retoque::aplicar(&root, id, &GitCli).unwrap_err();
    assert!(err.contains("[retoque]"), "{err}");
    // The redelivery goes through the request's own command with the new head.
    let chivato = d.path().join("relay-falso.sh");
    let registro = d.path().join("argv.txt");
    std::fs::write(
        &chivato,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\npwd >> {}\n",
            registro.display(),
            registro.display()
        ),
    )
    .unwrap();
    Command::new("chmod")
        .arg("+x")
        .arg(&chivato)
        .output()
        .unwrap();
    let rc = retoque::entregar_con(&chivato, &root, id, &head, &dir);
    assert_eq!(rc, 0);
    let lineas: Vec<String> = std::fs::read_to_string(&registro)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        lineas,
        vec![
            "dev_worktree".to_string(),
            "entregar".to_string(),
            root.display().to_string(),
            "--pedido".to_string(),
            id.to_string(),
            "--commit".to_string(),
            head,
            dir.display().to_string(),
        ]
    );
}
