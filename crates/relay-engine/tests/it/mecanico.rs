//! PM-MECHANICAL-BY-CODE: `retocar` runs the `[retoque]` commands, commits
//! with the trailer and delivers again.
//!
//! One test per goal, over the decision core (no clock, no network; goal 3
//! uses a scripted git tree).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::git::run as git;
use relay_engine_base::retoque;
use relay_git::arbol::GitCli;
use serde_json::json;

// Goal 3: `retocar` runs `[retoque] comandos`, commits with the trailer and
// delivers the new head again; without the section it refuses naming it.
#[test]
fn retocar_corre_fija_y_entrega_de_nuevo() {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
    let project = base.join("app");
    let root = project.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    let id = "T-9--PM-x--1";
    let (dir, branch) = relay_engine_base::lanzamiento::ubicacion(&project, id);
    std::fs::create_dir_all(&dir).unwrap();
    // Both the project (the launch must come from the main checkout) and the
    // request worktree are git checkouts; the fix-up commits in the latter.
    relay_core::testkit::repo::init(&project).unwrap();
    let base = relay_core::testkit::repo::git::init(&dir, "a.txt", "uno\n").unwrap();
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
    // The double goes through testkit: a `.sh` by path is not spawnable
    // on Windows; there it is `relay-falso.cmd`, with one batch echo
    // per argv word plus the cwd.
    let registro = d.path().join("argv.txt");
    let chivato = relay_core::testkit::bin::write_double(
        d.path(),
        "relay-falso",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\npwd >> {}\n",
            registro.display(),
            registro.display()
        ),
        &format!(
            "@echo off\n\
             > \"{}\" echo %1\n\
             >> \"{}\" echo %2\n\
             >> \"{}\" echo %3\n\
             >> \"{}\" echo %4\n\
             >> \"{}\" echo %5\n\
             >> \"{}\" echo %6\n\
             >> \"{}\" echo %7\n\
             >> \"{}\" echo %CD%\n",
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display(),
            registro.display()
        ),
    );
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
