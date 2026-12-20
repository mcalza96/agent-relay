//! The «PR listo» notice of `registrar-pr` (replaces the Python tests of
//! `register._avisar_pr_al_po`, `parte_candados` and `prefirma.aviso_sin_ui`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::testkit::EntornoFalso;
use relay_core::testkit::repo::Repo;
use relay_engine::aviso_pr::{avisar, Aviso};
use relay_git::arbol::GitCli;
use relay_rules::presign::Salida;
use serde_json::{json, Value};
use std::path::Path;

#[allow(dead_code)]
fn salida(detalles: usize, avisos: usize, devoluciones: usize) -> Salida {
    let v = |n: usize, p: &str| (0..n).map(|i| format!("{p}{i}")).collect();
    Salida {
        ok: devoluciones == 0,
        detalles: v(detalles, "d"),
        avisos: v(avisos, "a"),
        devoluciones: v(devoluciones, "x"),
    }
}

use relay_core::testkit::git::run as git;

fn commit(repo: &Path, archivo: &str, texto: &str) -> String {
    let ruta = repo.join(archivo);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", archivo]);
    git(repo, &["rev-parse", "HEAD"])
}

fn repo() -> Repo {
    let repo = Repo::nuevo().unwrap();
    repo.git(&["remote", "remove", "origin"]).unwrap();
    repo
}

fn buzones(root: &Path) -> String {
    let mut out = String::new();
    for e in std::fs::read_dir(root).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "md") {
            out.push_str(&format!("== {}\n", e.file_name().to_string_lossy()));
            out.push_str(&std::fs::read_to_string(e.path()).unwrap());
        }
    }
    out
}

fn llamar(root: &Path, entry: &Value, data: &Value) -> Option<String> {
    avisar(&Aviso {
        root,
        entry,
        data,
        git: &GitCli,
        entorno: &entorno(),
    })
    .unwrap()
}

#[test]
fn avisa_una_vez_por_head() {
    let d = repo();
    let p = d.app();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-9--PM-x--1", "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 9, "pr_head": head, "pr_repo": "o/r"});
    let primero = llamar(root, &entry, &data);
    let texto = buzones(root);
    assert!(primero.is_some(), "{texto}");
    assert!(texto.contains("[encargo] PR #9"), "{texto}");
    assert!(texto.contains(&format!("[pr:o/r#9@{head}]")), "{texto}");
    assert!(texto.contains("(pedido T-9--PM-x--1,)"), "{texto}");
    assert_eq!(
        llamar(root, &entry, &data),
        None,
        "same head: no second notice"
    );
    assert_eq!(buzones(root), texto);
}

#[test]
fn un_assert_borrado_pide_candados_en_el_encargo_de_firma() {
    let d = repo();
    let p = d.app();
    let base = commit(
        p,
        "tests/test_a.py",
        "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n",
    );
    let head = commit(p, "tests/test_a.py", "def test_a():\n    assert 1 == 1\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-8--PM-x--1", "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 8, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(root, &entry, &data).is_some());
    let texto = buzones(root);
    assert!(texto.contains("candados: "), "{texto}");
    assert!(
        texto.contains(&format!("aprobar --pr 8 --sha {head} --candados-ok")),
        "{texto}"
    );
    assert!(!texto.contains("--pide candados-ok"), "{texto}");
}

#[test]
fn con_candados_ok_no_se_pide_nada() {
    let d = repo();
    let p = d.app();
    let base = commit(
        p,
        "tests/test_a.py",
        "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n",
    );
    let head = commit(p, "tests/test_a.py", "def test_a():\n    assert 1 == 1\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-7--PM-x--1", "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_head": head, "pr_repo": "o/r", "candados_ok": "M-1: ok"});
    assert!(llamar(root, &entry, &data).is_some());
    assert!(!buzones(root).contains("candados"), "{}", buzones(root));
}

/// Port of `test_candados_registro_main`: an assert rewritten on main and
/// brought into the PR by a sync is not the PR's deletion, so no candados.
#[test]
fn un_assert_que_trae_main_por_sync_no_pide_candados() {
    let d = repo();
    let p = d.app();
    commit(p, "tests/test_a.py", "def test_a():\n    assert x == 1\n");
    let main1 = commit(p, "tests/test_b.py", "def test_b():\n    assert z == 2\n");
    git(p, &["checkout", "-q", "-b", "pr"]);
    commit(
        p,
        "tests/test_nuevo.py",
        "def test_nuevo():\n    assert n == 3\n",
    );
    git(p, &["checkout", "-q", "main"]);
    let main2 = commit(p, "tests/test_b.py", "def test_b():\n    assert z != 0\n");
    git(p, &["update-ref", "refs/remotes/origin/main", &main2]);
    git(p, &["checkout", "-q", "pr"]);
    git(p, &["merge", "-q", "-m", "sync con main", "main"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-7--PM-x--1", "project": p.to_str().unwrap(), "base": main1, "pm": "PM-x"});
    let data = json!({"pr": 7, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(root, &entry, &data).is_some());
    let texto = buzones(root);
    assert!(!texto.contains("--pide candados-ok"), "{texto}");
    assert!(!texto.contains("candados: "), "{texto}");
}

/// Port of `test_tecnica_directa`: with `ui = false` the signature request
/// asks for the technical signature only; the policy itself is
/// `firmar.rs::politica_por_defecto_y_receta`.
#[test]
fn sin_ui_el_encargo_pide_solo_la_firma_tecnica_en_una_linea() {
    let d = repo();
    let p = d.app();
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(p.join(".agent-relay/proyecto.toml"), "ui = false\n").unwrap();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let entry =
        json!({"id": "T-6--PM-x--1", "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 6, "pr_head": head, "pr_repo": "o/r",
                      "project": p.to_str().unwrap(), "status": "delivered"});
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(root.join(".lanzar/T-6--PM-x--1.delivery"), data.to_string()).unwrap();
    assert!(llamar(root, &entry, &data).is_some());
    let texto = buzones(root);
    // Default roles: po and tecnica share one mailbox, so no separate aviso.
    assert_eq!(texto.matches("[encargo] PR #6").count(), 1, "{texto}");
    assert!(texto.contains("firma tecnica"), "{texto}");
    assert!(!texto.contains("firma po"), "{texto}");
    assert!(!texto.contains("[aviso]"), "{texto}");
    // Port of `test_avisos_cortos`: one line with head, PM, URL and token.
    let fila = texto
        .lines()
        .find(|l| l.contains("[encargo] PR #6"))
        .unwrap();
    for trozo in [
        &head[..12],
        "PM PM-x",
        "https://github.com/o/r/pull/6",
        &format!("[pr:o/r#6@{head}]"),
    ] {
        assert!(fila.contains(trozo), "{trozo}: {fila}");
    }
}

fn aviso(root: &Path, p: &Path, base: &str, id: &str, pr: u64, head: &str) -> Option<String> {
    let entry = json!({"id": id, "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    llamar(
        root,
        &entry,
        &json!({"pr": pr, "pr_head": head, "pr_repo": "o/r"}),
    )
}

/// Port of `test_un_mensaje_por_hecho::test_01`: a new head of the same PR
/// leaves one live notice; the old one says the system replaced it.
#[test]
fn a_new_head_replaces_the_previous_notice() {
    let d = repo();
    let p = d.app();
    let base = commit(p, "a.txt", "uno\n");
    let viejo = commit(p, "b.txt", "dos\n");
    let nuevo = commit(p, "c.txt", "tres\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    assert!(aviso(root, p, &base, "T-9--PM-x--1", 9, &viejo).is_some());
    assert!(aviso(root, p, &base, "T-9--PM-x--1", 9, &nuevo).is_some());
    let texto = buzones(root);
    assert_eq!(texto.matches("[encargo] PR #9").count(), 2, "{texto}");
    let reemplazadas: Vec<&str> = texto
        .lines()
        .filter(|l| l.contains("reemplazado por"))
        .collect();
    assert_eq!(reemplazadas.len(), 1, "{texto}");
    assert!(reemplazadas[0].contains(&viejo[..12]), "{texto}");
}

/// Port of `test_un_mensaje_por_hecho::test_03`: notices of distinct PRs
/// do not replace each other.
#[test]
fn notices_of_distinct_prs_do_not_replace_each_other() {
    let d = repo();
    let p = d.app();
    let base = commit(p, "a.txt", "uno\n");
    let a = commit(p, "b.txt", "dos\n");
    let b = commit(p, "c.txt", "tres\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    assert!(aviso(root, p, &base, "T-1--PM-x--1", 7, &a).is_some());
    assert!(aviso(root, p, &base, "T-2--PM-x--1", 8, &b).is_some());
    let texto = buzones(root);
    assert!(texto.contains("[encargo] PR #7"), "{texto}");
    assert!(texto.contains("[encargo] PR #8"), "{texto}");
    assert!(!texto.contains("reemplazado por"), "{texto}");
}

/// The `registrar-pr` notice carries the report's `## Criterios` table, so
/// the PO reviews `fuera:` rows and cited tests first.
#[test]
fn the_signature_notice_carries_the_criteria_table_for_the_po() {
    let d = repo();
    let p = d.app();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    let gestion = root.join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::create_dir_all(epic.join("reports")).unwrap();
    std::fs::write(epic.join("tickets/T-9.md"), "# T-9 · demo\n").unwrap();
    std::fs::write(
        epic.join("reports/T-9.md"),
        "abcdef12\n\n## Decisiones fuera del ticket\nNinguna\n\n## Criterios\n\n| punto | qué lo hace | test que lo cubre |\n|---|---|---|\n| 1 | src/a.rs::hacer | tests/test_a.rs::test_hacer |\n| 2 | fuera: se mueve a otro ticket | — |\n",
    )
    .unwrap();
    let entry = json!({"id": "T-9--PM-x--1", "ticket": "T-9", "gestion": gestion.to_str().unwrap(),
                       "project": p.to_str().unwrap(), "base": base, "pm": "PM-x"});
    let data = json!({"pr": 9, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(root, &entry, &data).is_some());
    let texto = buzones(root);
    assert!(texto.contains("criterios:"), "{texto}");
    assert!(texto.contains("fuera: se mueve a otro ticket"), "{texto}");
    assert!(texto.contains("tests/test_a.rs::test_hacer"), "{texto}");
}

/// Port of `test_tecnica_buzon_propio::test_con_ui_encargo_a_po_y_tecnica`:
/// with UI (no `ui = false`, fail closed) and `merge_autoriza = [po, tecnica]`
/// each signing role gets its own `[encargo]` in its own mailbox.
#[test]
fn with_ui_the_po_and_tecnica_mailboxes_each_get_the_encargo() {
    let d = repo();
    let p = d.app();
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "merge_autoriza = [\"po\", \"tecnica\"]\n",
    )
    .unwrap();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let gestion = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(gestion.path().join(".agent-relay")).unwrap();
    std::fs::write(
        gestion.path().join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"A\"\n[roles.tecnica]\nbuzon = \"B\"\n",
    )
    .unwrap();
    let root = gestion.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let rec = json!({"id": "T-7--PM-x--1", "pr": 7, "pr_head": head,
                     "project": p.to_str().unwrap(), "status": "delivered"});
    std::fs::write(root.join(".lanzar/T-7--PM-x--1.delivery"), rec.to_string()).unwrap();
    assert!(aviso(&root, p, &base, "T-7--PM-x--1", 7, &head).is_some());
    for buzon in ["A", "B"] {
        let texto = std::fs::read_to_string(root.join(format!("{buzon}.md"))).unwrap_or_default();
        assert_eq!(
            texto.matches("[encargo] PR #7").count(),
            1,
            "{buzon}: {texto}"
        );
    }
}

/// M-5349: the `--pide candados-ok` request is written to the mailbox that
/// holds the authorization (técnica), resolved from the management, never
/// to the PM that owns the pedido nor to a historic literal.
#[test]
fn the_candados_request_goes_to_the_declared_tecnica_mailbox() {
    const PO: &str = "PO-de-prueba";
    const TEC: &str = "TEC-de-prueba";
    let d = repo();
    let p = d.app();
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "merge_autoriza = [\"tecnica\"]\n",
    )
    .unwrap();
    let base = commit(
        p,
        "tests/test_a.py",
        "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n",
    );
    let head = commit(p, "tests/test_a.py", "def test_a():\n    assert 1 == 1\n");
    let gestion = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(gestion.path().join(".agent-relay")).unwrap();
    std::fs::write(
        gestion.path().join(".agent-relay/proyecto.toml"),
        format!(
            "[roles.po]\nbuzon = \"{PO}\"\n\
             [roles.tecnica]\nbuzon = \"{TEC}\"\n\
             acciones = [\"aprobar:tecnica\", \"autoriza:candados-ok\"]\n"
        ),
    )
    .unwrap();
    let root = gestion.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let entry = json!({"id": "T-8--PM-x--1", "project": p.to_str().unwrap(), "base": base,
                       "pm": "PM-x"});
    let data = json!({"pr": 8, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(&root, &entry, &data).is_some());
    let tec = std::fs::read_to_string(root.join(format!("{TEC}.md"))).unwrap_or_default();
    assert!(tec.contains("candados: "), "{tec}");
    assert!(tec.contains("--candados-ok"), "{tec}");
    assert!(
        !root.join("PM-x.md").exists(),
        "the request must not go to the pedido's PM"
    );
    assert!(
        !root.join("claude.md").exists(),
        "the request must not go to the historic technical mailbox"
    );
}

/// AVISOS-RESULTADO-A-EVENTO: one registration leaves one message in the
/// signer's mailbox. When the signer also holds the lock authorization,
/// the `--pide candados-ok` request rides inside the signature request
/// instead of arriving as a second encargo.
#[test]
fn a_registration_with_locks_leaves_one_message_to_a_signer_that_authorizes() {
    const PO: &str = "PO-de-prueba";
    let d = repo();
    let p = d.app();
    let base = commit(
        p,
        "tests/test_a.py",
        "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n",
    );
    let head = commit(p, "tests/test_a.py", "def test_a():\n    assert 1 == 1\n");
    let gestion = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(gestion.path().join(".agent-relay")).unwrap();
    std::fs::write(
        gestion.path().join(".agent-relay/proyecto.toml"),
        format!("[roles.po]\nbuzon = \"{PO}\"\nacciones = [\"autoriza:candados-ok\"]\n"),
    )
    .unwrap();
    let root = gestion.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let entry = json!({"id": "T-8--PM-x--1", "project": p.to_str().unwrap(), "base": base,
                       "pm": "PM-x"});
    let data = json!({"pr": 8, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(&root, &entry, &data).is_some());
    let filas = relay_notify::mailbox::Mailbox::new(&root, PO)
        .unwrap()
        .messages()
        .unwrap();
    assert_eq!(filas.len(), 1, "{filas:#?}");
    let texto = &filas[0].text;
    assert!(texto.starts_with("[encargo] PR #8"), "{texto}");
    assert!(texto.contains("candados: "), "{texto}");
    assert!(
        texto.contains(&format!("aprobar --pr 8 --sha {head} --candados-ok")),
        "{texto}"
    );
}

/// PRECHEQUEO-UNICO (c): when the signer and the lock authorizer are
/// different mailboxes, a registration with deleted assertions leaves one
/// message, to the signer, carrying the locks line; the authorizer gets none.
#[test]
fn a_registration_with_locks_messages_only_the_signer() {
    const PO: &str = "PO-de-prueba";
    const TEC: &str = "TEC-de-prueba";
    let d = repo();
    let p = d.app();
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "merge_autoriza = [\"po\"]\n",
    )
    .unwrap();
    let base = commit(
        p,
        "tests/test_a.py",
        "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n",
    );
    let head = commit(p, "tests/test_a.py", "def test_a():\n    assert 1 == 1\n");
    let gestion = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(gestion.path().join(".agent-relay")).unwrap();
    std::fs::write(
        gestion.path().join(".agent-relay/proyecto.toml"),
        format!(
            "[roles.po]\nbuzon = \"{PO}\"\n\
             [roles.tecnica]\nbuzon = \"{TEC}\"\n\
             acciones = [\"autoriza:candados-ok\"]\n"
        ),
    )
    .unwrap();
    let root = gestion.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let entry = json!({"id": "T-8--PM-x--1", "project": p.to_str().unwrap(), "base": base,
                       "pm": "PM-x"});
    let data = json!({"pr": 8, "pr_head": head, "pr_repo": "o/r"});
    assert!(llamar(&root, &entry, &data).is_some());
    let filas = relay_notify::mailbox::Mailbox::new(&root, PO)
        .unwrap()
        .messages()
        .unwrap();
    assert_eq!(filas.len(), 1, "{filas:#?}");
    assert!(filas[0].text.contains("candados: "), "{}", filas[0].text);
    assert!(
        !root.join(format!("{TEC}.md")).exists(),
        "el autorizador no recibe un segundo encargo"
    );
}

fn repo_fuera_de_zonas() -> (Repo, String, String) {
    let d = repo();
    let proyecto = d.app().to_str().unwrap().to_string();
    let p = Path::new(&proyecto).to_path_buf();
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "ui = false\n\n[firma]\nzonas = [\"crates/relay-gate/**\", \
         \"crates/relay-engine/**\", \"crates/relay-core/**\", \
         \".agent-relay/proyecto.toml\"]\n",
    )
    .unwrap();
    let base = commit(&p, "docs/indice.md", "uno\n");
    git(&p, &["update-ref", "refs/remotes/origin/main", &base]);
    (d, proyecto, base)
}

fn entregado(root: &Path, proyecto: &str, id: &str, pr: u64, head: &str) {
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let rec = json!({"id": id, "pr": pr, "pr_head": head,
                     "project": proyecto, "status": "delivered"});
    std::fs::write(root.join(format!(".lanzar/{id}.delivery")), rec.to_string()).unwrap();
}

fn textos_estado(root: &Path) -> String {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    relay_log::notice::state_texts(&base)
        .unwrap_or_default()
        .into_iter()
        .map(|(texto, _)| texto)
        .collect::<Vec<_>>()
        .join("\n")
}

/// REVISION-UNICA-PO: an out-of-zone diff without UI no longer merges on
/// `revisar ok` + gate. The PO gets the technical signature `[encargo]` like
/// any other PR, and no informative «entra con revisar ok» `[aviso]`.
#[test]
fn out_of_zone_without_ui_asks_the_po_for_the_signature() {
    let (_repo, proyecto, base) = repo_fuera_de_zonas();
    let p = Path::new(&proyecto);
    let head = commit(p, "docs/nota.md", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    entregado(root, &proyecto, "T-6--PM-x--1", 6, &head);
    let entry = json!({"id": "T-6--PM-x--1", "project": proyecto, "base": base, "pm": "PM-x"});
    let data = json!({"pr": 6, "pr_head": head, "pr_repo": "o/r"});
    assert!(
        llamar(root, &entry, &data).is_some(),
        "the signature encargo went out"
    );
    let texto = buzones(root);
    assert!(texto.contains("[encargo] PR #6"), "{texto}");
    assert!(texto.contains("firma tecnica"), "{texto}");
    let avisos = textos_estado(root);
    assert!(!avisos.contains("entra con revisar ok"), "{avisos}");
}

/// Control: the same repo without UI, but the diff touches a protected
/// zone. The technical signature `[encargo]` goes out exactly as before.
#[test]
fn in_zone_without_ui_keeps_the_technical_signature_encargo() {
    let (_repo, proyecto, base) = repo_fuera_de_zonas();
    let p = Path::new(&proyecto);
    let head = commit(p, "crates/relay-engine/src/cambio.rs", "dos\n");
    let inbox = tempfile::tempdir().unwrap();
    let root = inbox.path();
    entregado(root, &proyecto, "T-6--PM-x--1", 6, &head);
    let entry = json!({"id": "T-6--PM-x--1", "project": proyecto, "base": base, "pm": "PM-x"});
    let data = json!({"pr": 6, "pr_head": head, "pr_repo": "o/r"});
    assert!(
        llamar(root, &entry, &data).is_some(),
        "the encargo went out"
    );
    let texto = buzones(root);
    assert!(texto.contains("[encargo] PR #6"), "{texto}");
    assert!(texto.contains("firma tecnica"), "{texto}");
}

fn entorno() -> EntornoFalso {
    EntornoFalso {
        destinos: vec!["PO".to_string()],
        ..EntornoFalso::default()
    }
}
