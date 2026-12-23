//! RUST-60 stage 3: `delivery.validate` / `delivery.live_entry` over a real
//! git repo in a tempdir (the request checks of `entregar`).

#![allow(clippy::unwrap_used)]

use relay_core::testkit::repo::git::run as git;
use relay_engine::delivery::{live_entry, validate};
use relay_git::arbol::GitCli;
use serde_json::json;
use std::path::{Path, PathBuf};

struct Fixture {
    _tmp: tempfile::TempDir,
    entry: serde_json::Value,
    dir: PathBuf,
    base: String,
}

const ID: &str = "EJ-1--PM-x--1";

/// A gestion with one launched request and its managed worktree.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = relay_core::fs::canonical(tmp.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", root.join(".agent-relay"));
    let app = root.join("app");
    let base = relay_core::testkit::repo::git::init(&app, "a.txt", "a\n").unwrap();
    let dir = relay_core::fs::worktrees_root(&app).join(ID);
    git(
        &app,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &format!("dev/{ID}"),
            dir.to_str().unwrap(),
            &base,
        ],
    );
    let gestion = root.join("gestion");
    std::fs::create_dir_all(&gestion).unwrap();
    let datos = json!({"id": ID, "project": app, "branch": format!("dev/{ID}"), "base": base,
                       "gestion": gestion, "directory": dir});
    std::fs::write(
        app.join(".git")
            .join("worktrees")
            .join(ID)
            .join("relay-dev.json"),
        datos.to_string(),
    )
    .unwrap();
    let mut entry = datos.clone();
    entry["ticket"] = json!("EJ-1");
    entry["pm"] = json!("PM-x");
    Fixture {
        _tmp: tmp,
        entry,
        dir,
        base,
    }
}

fn commit(f: &Fixture) -> String {
    std::fs::write(f.dir.join("b.txt"), "b\n").unwrap();
    git(&f.dir, &["add", "b.txt"]);
    git(&f.dir, &["commit", "-q", "-m", "work"]);
    git(&f.dir, &["rev-parse", "HEAD"])
}

#[test]
fn a_new_head_from_its_worktree_passes_the_request_checks() {
    let f = fixture();
    let sha = commit(&f);
    let (entry, got, errors, avisos) =
        validate(&GitCli, f.entry.clone(), &sha[..12], &f.dir, None).unwrap();
    assert_eq!(got, sha);
    assert_eq!(entry["ticket"], "EJ-1");
    assert!(
        errors.iter().all(|e| !e.contains("cambios sin commit")),
        "{errors:?}"
    );
    assert_eq!(avisos, Vec::<String>::new(), "no ticket files: no notice");
}

#[test]
fn a_dirty_tree_is_listed_with_the_other_rules() {
    let f = fixture();
    let sha = commit(&f);
    std::fs::write(f.dir.join("suelto.txt"), "x\n").unwrap();
    let (_, _, errors, _) = validate(&GitCli, f.entry.clone(), &sha, &f.dir, None).unwrap();
    assert!(
        errors.iter().any(|e| e
            == "[regla:limpio] el worktree tiene cambios sin commit o archivos sin seguimiento: suelto.txt; haz commit de esos archivos o límpialos y vuelve a entregar"),
        "{errors:?}"
    );
}

#[test]
fn the_base_a_foreign_cwd_or_a_non_sha_is_refused_at_once() {
    let f = fixture();
    let head_nuevo = format!(
        "[regla:head-nuevo] el commit entregado debe ser el HEAD nuevo del worktree (dado {}, HEAD {}); haz commit y entrega con `--commit {}`",
        f.base, f.base, f.base
    );
    assert_eq!(
        validate(&GitCli, f.entry.clone(), &f.base, &f.dir, None).unwrap_err(),
        head_nuevo
    );
    let sha = commit(&f);
    assert_eq!(
        validate(
            &GitCli,
            f.entry.clone(),
            &sha,
            f.dir.parent().unwrap(),
            None
        )
        .unwrap_err(),
        format!(
            "[regla:cwd] la entrega debe ejecutarse desde el worktree del pedido ({}); haz `cd` a ese directorio y repite la entrega",
            f.dir.display()
        )
    );
    let app = PathBuf::from(f.entry["project"].as_str().unwrap());
    assert_eq!(
        validate(&GitCli, f.entry.clone(), "HEAD", &f.dir, None).unwrap_err(),
        format!(
            "[regla:sha] se requiere un SHA de commit (7 a 40 dígitos hex); entrega con `--commit $(git -C {} rev-parse HEAD)`",
            app.display()
        )
    );
    assert_eq!(
        validate(&GitCli, f.entry.clone(), &f.base, &f.dir, None).unwrap_err(),
        format!(
            "[regla:head-nuevo] el commit entregado debe ser el HEAD nuevo del worktree (dado {}, HEAD {}); haz commit y entrega con `--commit {}`",
            f.base, sha, sha
        )
    );
}

// RETRY-ENTREGA-HEAD-NUEVO: a `--retry <sha>` lane delivers a new HEAD over
// the rescued commit; a HEAD equal to `base` or one that does not descend
// from it is still refused.
#[test]
fn a_retry_lane_delivers_a_new_head_over_the_rescued_commit() {
    // Nuevo HEAD encima del rescatado: antes rechazado, ahora entrega.
    let f = fixture();
    let rescatado = commit(&f);
    std::fs::write(f.dir.join("c.txt"), "c\n").unwrap();
    git(&f.dir, &["add", "c.txt"]);
    git(&f.dir, &["commit", "-q", "-m", "fix"]);
    let nuevo = git(&f.dir, &["rev-parse", "HEAD"]);
    assert_ne!(nuevo, rescatado);
    let mut retry = f.entry.clone();
    retry["retry_sha"] = json!(rescatado);
    let (entry, got, _, _) = validate(&GitCli, retry, &nuevo, &f.dir, None).unwrap();
    assert_eq!(got, nuevo);
    assert_eq!(entry["retry_sha"], json!(rescatado));
    // HEAD igual a `base` sigue rechazado en lane retry.
    let g = fixture();
    let rescatado_g = commit(&g);
    git(&g.dir, &["reset", "-q", "--hard", &g.base]);
    let mut retry_base = g.entry.clone();
    retry_base["retry_sha"] = json!(rescatado_g);
    assert_eq!(
        validate(&GitCli, retry_base, &g.base, &g.dir, None).unwrap_err(),
        format!(
            "[regla:head-nuevo] el commit entregado debe ser el HEAD nuevo del worktree (dado {}, HEAD {}); haz commit y entrega con `--commit {}`",
            g.base, g.base, g.base
        )
    );
    // HEAD que no desciende de `base` sigue rechazado en lane retry.
    let h = fixture();
    git(&h.dir, &["checkout", "-q", "--orphan", "huerfana"]);
    std::fs::write(h.dir.join("z.txt"), "z\n").unwrap();
    git(&h.dir, &["add", "z.txt"]);
    git(&h.dir, &["commit", "-q", "-m", "huerfano"]);
    let huerfano = git(&h.dir, &["rev-parse", "HEAD"]);
    let mut retry_huerfano = h.entry.clone();
    retry_huerfano["retry_sha"] = json!(h.base);
    let corto_base: String = h.base.chars().take(12).collect();
    assert_eq!(
        validate(&GitCli, retry_huerfano, &huerfano, &h.dir, None).unwrap_err(),
        format!(
            "[regla:base] el commit entregado no desciende de la base {corto_base} del pedido; actualiza la rama sobre la base y entrega su HEAD nuevo"
        )
    );
}

// DELIVER-NATIVE-UNBLOCK C2, ampliado por RETRY-ENTREGA-HEAD-NUEVO: a
// `--retry <sha>` lane delivers the rescued commit itself; a foreign
// `retry_sha` no longer blocks a plain-valid head (it delivers); a plain
// request with HEAD == base is still refused (see
// `the_base_a_foreign_cwd_or_a_non_sha_is_refused_at_once`).
#[test]
fn a_retry_lane_delivers_its_rescued_commit_and_a_plain_valid_head() {
    let f = fixture();
    let sha = commit(&f);
    let mut retry = f.entry.clone();
    retry["retry_sha"] = json!(sha);
    let (entry, got, _, _) = validate(&GitCli, retry, &sha, &f.dir, None).unwrap();
    assert_eq!(got, sha);
    assert_eq!(entry["retry_sha"], json!(sha));
    let mut ajeno = f.entry.clone();
    ajeno["retry_sha"] = json!(f.base);
    let (_, got_ajeno, _, _) = validate(&GitCli, ajeno, &sha, &f.dir, None).unwrap();
    assert_eq!(got_ajeno, sha);
}

#[test]
fn the_worktree_marker_must_match_the_launch_record() {
    let f = fixture();
    assert_eq!(live_entry(f.entry.clone()).unwrap()["id"], ID);
    let marker = PathBuf::from(f.entry["project"].as_str().unwrap())
        .join(".git")
        .join("worktrees")
        .join(ID)
        .join("relay-dev.json");
    let mut datos: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&marker).unwrap()).unwrap();
    datos["base"] = json!("0000000");
    std::fs::write(&marker, datos.to_string()).unwrap();
    assert_eq!(
        live_entry(f.entry.clone()).unwrap_err(),
        "[regla:pedido-vivo] metadata no coincide con el lanzamiento: trabaja en el worktree del pedido o pide al supervisor que lo relance"
    );
}

#[test]
fn a_launch_receipt_is_completed_the_same_commit_is_idempotent_and_another_refuses() {
    use relay_engine::delivery::prior;
    let tmp = tempfile::tempdir().unwrap();
    let lanzar = tmp.path().join(".lanzar");
    std::fs::create_dir_all(&lanzar).unwrap();
    let sha = "a".repeat(40);
    assert_eq!(prior(tmp.path(), "R-1", &sha).unwrap(), None);
    std::fs::write(
        lanzar.join("R-1.delivery"),
        r#"{"id": "R-1", "status": "lanzado"}"#,
    )
    .unwrap();
    assert_eq!(prior(tmp.path(), "R-1", &sha).unwrap(), None);
    std::fs::write(
        lanzar.join("R-1.delivery"),
        format!(r#"{{"id": "R-1", "status": "delivered", "commit": "{sha}"}}"#),
    )
    .unwrap();
    assert_eq!(
        prior(tmp.path(), "R-1", &sha).unwrap().unwrap()["commit"],
        sha
    );
    assert_eq!(
        prior(tmp.path(), "R-1", &"b".repeat(40)).unwrap_err(),
        format!(
            "[regla:entrega-unica] the order already delivered another commit (aaaaaaaaaaaa); to keep commit {0} open a new order: `relay inbox lanzar {1} --ticket <ticket> --prompt <prompt> --retry {0} --causa <causa>`",
            "b".repeat(40),
            tmp.path().display()
        )
    );
}

#[test]
fn a_retry_supersedes_the_open_attempts_of_its_ticket_only() {
    use relay_engine::delivery::superseded;
    let tmp = tempfile::tempdir().unwrap();
    let lanzar = tmp.path().join(".lanzar");
    std::fs::create_dir_all(&lanzar).unwrap();
    for (id, status) in [
        ("T-1--A", "lanzado"),
        ("T-1--B", "delivered"),
        ("T-1--C", "descartado"),
        ("T-2--O", "lanzado"),
    ] {
        std::fs::write(
            lanzar.join(format!("{id}.delivery")),
            json!({"id": id, "status": status}).to_string(),
        )
        .unwrap();
    }
    let records: Vec<_> = ["T-1--A", "T-1--B", "T-1--C", "T-1--Z", "T-1--D"]
        .iter()
        .map(|id| json!({"id": id, "ticket": "T-1"}))
        .chain([json!({"id": "T-2--O", "ticket": "T-2"})])
        .collect();
    let retry = json!({"ticket": "T-1", "retry": true});
    let ids: Vec<_> = superseded(tmp.path(), &retry, "T-1--D", &records)
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["T-1--A", "T-1--B"]);
    let first = json!({"ticket": "T-1"});
    assert!(superseded(tmp.path(), &first, "T-1--D", &records).is_empty());
}

// FLUJO-RECIBO-RETRY: a `--retry` launch never projects the `.delivery`
// file; the native receipt still answers. `registrar_recibo` writes both,
// so the retry is staged by projecting and then dropping the file.

/// The native receipt of `id` with no projected file on disk.
fn recibo_nativo_sin_archivo(root: &Path, id: &str, datos: serde_json::Value) {
    use relay_core::ids::PedidoId;
    let pid = PedidoId::nuevo(id).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let ruta = root.join(".lanzar").join(format!("{id}.delivery"));
    let mut datos = datos;
    datos["_ruta"] = json!(ruta.to_string_lossy().to_string());
    relay_log::importar_recibo(
        &mut base,
        root,
        &pid,
        &datos,
        "2026-12-08T00:00:00Z",
        "dev-test",
        "fluio-recibo-retry",
    )
    .unwrap();
    drop(base);
    let _ = std::fs::remove_file(&ruta); // R4: the projector writes no file any more
    assert!(!ruta.is_file(), "retry sin archivo proyectado");
}

/// Criterio 1: `prior` sobre un retry sin `.delivery` devuelve lo mismo que
/// con el archivo proyectado.
#[test]
fn prior_reads_the_native_receipt_when_the_retry_never_projected_the_file() {
    use relay_engine::delivery::prior;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let sha = "a".repeat(40);
    recibo_nativo_sin_archivo(
        &root,
        "R-1",
        json!({"id": "R-1", "status": "delivered", "commit": sha}),
    );
    let sin_archivo = prior(&root, "R-1", &sha).unwrap().unwrap();
    assert_eq!(sin_archivo["commit"], json!(sha));
    assert_eq!(
        prior(&root, "R-1", &"b".repeat(40)).unwrap_err(),
        format!(
            "[regla:entrega-unica] the order already delivered another commit (aaaaaaaaaaaa); to keep commit {0} open a new order: `relay inbox lanzar {1} --ticket <ticket> --prompt <prompt> --retry {0} --causa <causa>`",
            "b".repeat(40),
            root.display()
        )
    );
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(
        root.join(".lanzar/R-1.delivery"),
        json!({"id": "R-1", "status": "delivered", "commit": sha}).to_string(),
    )
    .unwrap();
    let con_archivo = prior(&root, "R-1", &sha).unwrap().unwrap();
    assert_eq!(con_archivo["commit"], sin_archivo["commit"]);
}

/// HEAD-UN-DUENO (D6) criterion 2: a new commit of the same attempt replaces
/// the previous one when the prior delivery is no longer in force (red gate
/// or open PR without merge), and never once the PR merged.
#[test]
fn a_second_commit_replaces_a_delivery_that_is_no_longer_in_force() {
    use relay_engine::delivery::prior;
    let sha = "a".repeat(40);
    let nuevo = "b".repeat(40);
    // Red gate: the gate writes the receipt back to `lanzado`.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    recibo_nativo_sin_archivo(
        &root,
        "R-1",
        json!({"id": "R-1", "status": "lanzado", "commit": sha}),
    );
    assert_eq!(prior(&root, "R-1", &nuevo).unwrap(), None);
    // Open PR without merge: the registered head is still replaceable.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    recibo_nativo_sin_archivo(
        &root,
        "R-1",
        json!({"id": "R-1", "status": "delivered", "commit": sha,
               "pr": 7, "pr_head": sha, "branch": "dev/R-1"}),
    );
    assert_eq!(prior(&root, "R-1", &nuevo).unwrap(), None);
    // Merged PR: the previous receipt is never replaced.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    recibo_nativo_sin_archivo(
        &root,
        "R-1",
        json!({"id": "R-1", "status": "mergeado", "commit": sha,
               "pr": 7, "pr_head": sha, "branch": "dev/R-1"}),
    );
    assert!(prior(&root, "R-1", &nuevo).is_err());
}

/// Launch fixture with a managed worktree (`registro_preview::caso`): the
/// receipt lives only in the native table, the file was never projected.
struct Lanzado {
    _d: tempfile::TempDir,
    root: PathBuf,
    head: String,
}

fn lanzado() -> Lanzado {
    use relay_engine_base::lanzamiento::ubicacion;
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    let project = base.join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = '{}'\nui = false\n", gestion.display()),
    )
    .unwrap();
    let main = relay_core::testkit::repo::git::init(&project, "a.txt", "uno\n").unwrap();
    git(&project, &["checkout", "-qb", "dev/T-1"]);
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["checkout", "-q", "main"]);
    let (dir, rama) = ubicacion(&project, "T-1");
    let lanz = json!({"id": "T-1", "project": project, "branch": rama, "base": main,
                      "directory": dir, "gestion": gestion});
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let mut rec = lanz.clone();
    for (k, v) in [
        ("status", json!("delivered")),
        ("pr", json!(7)),
        ("pr_head", json!(head)),
        ("commit", json!(head)),
    ] {
        rec[k] = v;
    }
    recibo_nativo_sin_archivo(&root, "T-1", rec);
    Lanzado { _d: d, root, head }
}

/// Criterio 2: `registrar_sin_preview` avanza sobre un retry sin archivo
/// (equivale al archivo proyectado) y materializa la proyección.
#[test]
fn registrar_sin_preview_advances_on_a_retry_without_a_projected_file() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_servicio::registro_preview::registrar_sin_preview;
    let c = lanzado();
    let pr = json!({"number": 7, "state": "open", "title": "T-1",
        "html_url": "https://github.com/o/app/pull/7",
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": "dev/T-1", "sha": c.head, "repo": {"full_name": "o/app"}}});
    let f = FakeGitHub::default()
        .with("repo visto", Ok("o/app"))
        .with("repo view", Ok("o/app"))
        .with("api repos/o/app/pulls/7", Ok(&pr.to_string()));
    registrar_sin_preview(&c.root, "T-1", Some(7), &GitCli, &f).unwrap();
    // FUENTE-UNICA-R4: the preview stamp lands in the row only.
    let r: serde_json::Value = {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo("T-1").unwrap();
        let docs = relay_log::mostrar_recibos(Some(&base), &c.root, &[pid]).unwrap();
        docs.get("T-1").cloned().flatten().unwrap()
    };
    assert_eq!(r["preview"], serde_json::Value::Null);
    assert_eq!(r["preview_current"], json!(false));
    assert_eq!(r["pr_repo"], json!("o/app"));
}

/// Criterio 3: `revisar` encuentra la entrega de un retry sin archivo (no
/// más «sin entrega registrada»).
#[test]
fn revisar_finds_the_delivery_of_a_retry_without_a_projected_file() {
    use relay_engine_entrega::revisar_aplicar::{revisar, Revision};
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n[roles.pm]\nbuzon = \"PM-x\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": "T-1", "ticket": "T", "pm": "PM-x", "project": project})
        ),
    )
    .unwrap();
    const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    recibo_nativo_sin_archivo(
        &root,
        "T-1",
        json!({"id": "T-1", "commit": COMMIT, "status": "delivered"}),
    );
    let hecho = revisar(&Revision {
        root: &root,
        id: "T-1",
        veredicto: "ok",
        motivo: "",
        causa: "",
        por: "PM-x",
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    assert_eq!(hecho["veredicto"], "ok");
    // FUENTE-UNICA-R4: the verdict lands in the row only.
    let r: serde_json::Value = {
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo("T-1").unwrap();
        let docs = relay_log::mostrar_recibos(Some(&base), &root, &[pid]).unwrap();
        docs.get("T-1").cloned().flatten().unwrap()
    };
    assert_eq!(r["revision"]["veredicto"], "ok");
}

// REWORK-BASE-MAIN: the METRICAS-LINEA shape — the pedido records the old
// base, main was rewritten without it (a sibling off the trunk, as a line
// base is), and the dev rebased onto the new main. Under the old ancestry
// check this refused `[regla:base]` and the attempt died silent-Caido.
struct Rebased {
    _tmp: tempfile::TempDir,
    entry: serde_json::Value,
    app: PathBuf,
    dir: PathBuf,
    base: String,
    head: String,
}

fn fixture_rebased() -> Rebased {
    let tmp = tempfile::tempdir().unwrap();
    let root = relay_core::fs::canonical(tmp.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", root.join(".agent-relay"));
    let app = root.join("app");
    std::fs::create_dir_all(&app).unwrap();
    relay_core::testkit::repo::init(&app).unwrap();
    std::fs::write(app.join("a.txt"), "a\n").unwrap();
    git(&app, &["add", "a.txt"]);
    git(&app, &["commit", "-q", "-m", "root"]);
    let trunk = git(&app, &["rev-parse", "HEAD"]);
    std::fs::write(app.join("a.txt"), "vieja\n").unwrap();
    git(&app, &["commit", "-qam", "base vieja"]);
    let base = git(&app, &["rev-parse", "HEAD"]);
    let dir = relay_core::fs::worktrees_root(&app).join(ID);
    git(
        &app,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &format!("dev/{ID}"),
            dir.to_str().unwrap(),
            &base,
        ],
    );
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(&dir, &["add", "b.txt"]);
    git(&dir, &["commit", "-q", "-m", "work"]);
    // Main rewritten without the old base: a sibling of it off the trunk,
    // on a file the work never touches so the rebase stays clean.
    git(&app, &["checkout", "-q", &trunk]);
    std::fs::write(app.join("main.txt"), "m\n").unwrap();
    git(&app, &["add", "main.txt"]);
    git(&app, &["commit", "-q", "-m", "main nuevo"]);
    let main = git(&app, &["rev-parse", "HEAD"]);
    git(&app, &["update-ref", "refs/remotes/origin/main", &main]);
    git(&dir, &["rebase", "-q", &main]);
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let gestion = root.join("gestion");
    std::fs::create_dir_all(&gestion).unwrap();
    let datos = json!({"id": ID, "project": app, "branch": format!("dev/{ID}"), "base": base,
                       "gestion": gestion, "directory": dir});
    std::fs::write(
        app.join(".git")
            .join("worktrees")
            .join(ID)
            .join("relay-dev.json"),
        datos.to_string(),
    )
    .unwrap();
    let mut entry = datos.clone();
    entry["ticket"] = json!("EJ-1");
    entry["pm"] = json!("PM-x");
    Rebased {
        _tmp: tmp,
        entry,
        app,
        dir,
        base,
        head,
    }
}

#[test]
fn a_head_rebased_onto_main_lands_over_a_stale_base() {
    let f = fixture_rebased();
    assert!(
        !relay_git::ancestro(&GitCli, &f.app, &f.base, &f.head).unwrap(),
        "the repro shape: the stored base is outside the rebased head"
    );
    let (entry, got, errores, avisos) =
        validate(&GitCli, f.entry.clone(), &f.head, &f.dir, None).unwrap();
    assert_eq!(got, f.head);
    assert_eq!(entry["ticket"], "EJ-1");
    assert!(
        errores.iter().all(|e| !e.contains("cambios sin commit")),
        "{errores:?}"
    );
    assert_eq!(avisos, Vec::<String>::new(), "no ticket files: no notice");
}

// REWORK-BASE-MAIN: the base rule stays alive — a head outside both the
// stored base and main is still refused with `[regla:base]`.
#[test]
fn a_head_outside_base_and_main_is_still_refused() {
    let f = fixture();
    git(&f.dir, &["checkout", "-q", "--orphan", "huerfana"]);
    std::fs::write(f.dir.join("z.txt"), "z\n").unwrap();
    git(&f.dir, &["add", "z.txt"]);
    git(&f.dir, &["commit", "-q", "-m", "huerfano"]);
    let huerfano = git(&f.dir, &["rev-parse", "HEAD"]);
    let corto_base: String = f.base.chars().take(12).collect();
    assert_eq!(
        validate(&GitCli, f.entry.clone(), &huerfano, &f.dir, None).unwrap_err(),
        format!(
            "[regla:base] el commit entregado no desciende de la base {corto_base} del pedido; actualiza la rama sobre la base y entrega su HEAD nuevo"
        )
    );
}
