//! RUST-66 step 2 (MD-4): what `relay dev_worktree descartar` retires besides
//! the request: the gate queue rows of the request and the open line left
//! without live requests (LINEA-HUERFANA). Replaces
//! `test_ticket_previo::LineaHuerfanaTest` and
//! `test_gate_cola_reemplazo::DescartarTest`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod descartar_mundo;

use descartar_mundo::{correr, Mundo, ID};
use serde_json::{json, Value};

/// Opens line `x` (`pm/x`, locked worktree, `.lineas/x.json`) and puts the
/// request in it, with `otros` launched in the same line.
fn con_linea(m: &mut Mundo, otros: &[Value]) {
    let base = m.root.parent().unwrap().parent().unwrap().to_path_buf();
    let dir = base.join("linea-x");
    let dir_s = dir.to_string_lossy().to_string();
    correr(
        &m.app,
        "git",
        &["worktree", "add", "-q", "-b", "pm/x", &dir_s, "main"],
    );
    correr(
        &m.app,
        "git",
        &["worktree", "lock", "--reason", "línea abierta", &dir_s],
    );
    let ln = json!({"id": "linea-x", "linea": "x", "pm": "PM-a", "project": m.app,
                    "branch": "pm/x", "base": m.entry["base"], "gestion": m.entry["gestion"],
                    "directory": dir_s});
    let gitdir = m.app.join(".git").join("worktrees").join("linea-x");
    std::fs::write(gitdir.join("scrum-dev.json"), ln.to_string()).unwrap();
    std::fs::create_dir_all(m.root.join(".lineas")).unwrap();
    std::fs::write(m.root.join(".lineas").join("x.json"), ln.to_string()).unwrap();
    m.entry["linea"] = json!("x");
    let log: String = std::iter::once(&m.entry)
        .chain(otros)
        .map(|e| format!("{e}\n"))
        .collect();
    std::fs::write(m.root.join(".lanzar").join("log"), log).unwrap();
}

fn linea(m: &Mundo) -> Value {
    let t = std::fs::read_to_string(m.root.join(".lineas").join("x.json")).unwrap();
    serde_json::from_str(&t).unwrap()
}

/// Was `test_descartar_unico_pedido_deja_linea_discarded…` and
/// `test_abort_unico_pedido_tambien_descarta_la_linea`: retiring the last
/// live request of a line without PR discards the line, delivered or not.
#[test]
fn the_last_request_of_a_line_takes_the_line_with_it() {
    let mut m = Mundo::nuevo();
    con_linea(&mut m, &[]);
    m.entregar("delivered");
    let (code, v, err) = m.descartar(ID, "ya no va");
    assert_eq!(
        (code, v["status"].as_str()),
        (0, Some("descartado")),
        "{err}"
    );
    assert_eq!(linea(&m)["motivo"], "sin pedidos vivos");

    let mut sin = Mundo::nuevo();
    con_linea(&mut sin, &[]);
    let (code, _, err) = sin.descartar(ID, "muerto sin entregar");
    assert_eq!(code, 0, "{err}");
    assert_eq!(linea(&sin)["motivo"], "sin pedidos vivos");
}

/// Was `test_linea_con_pedido_vivo_no_se_toca`.
#[test]
fn a_line_with_another_live_request_is_kept() {
    let mut m = Mundo::nuevo();
    let mut otro = m.entry.clone();
    otro["id"] = json!("TK-2--PM-a--002");
    otro["session"] = json!("ses-2");
    otro["linea"] = json!("x");
    con_linea(&mut m, std::slice::from_ref(&otro));
    let mut recibo = otro.clone();
    recibo["status"] = json!("delivered");
    recibo["commit"] = m.entry["base"].clone();
    let ruta = m.root.join(".lanzar").join("TK-2--PM-a--002.delivery");
    std::fs::write(ruta, recibo.to_string()).unwrap();
    let (code, _, err) = m.descartar(ID, "muerto");
    assert_eq!(code, 0, "{err}");
    assert!(linea(&m).get("motivo").is_none(), "{}", linea(&m));
}

/// Was `test_revert_de_linea_ok_delega_en_abort`: the integra reverts
/// cleanly and the request is retired.
#[test]
fn a_clean_revert_lets_the_discard_go_on() {
    let mut m = Mundo::nuevo();
    con_linea(&mut m, &[]);
    relay_request::lineas_integra::integrar(&m.root, "x", ID, "TK-1", &m.tip).unwrap();
    let (code, v, err) = m.descartar(ID, "no va");
    assert_eq!(
        (code, v["status"].as_str()),
        (0, Some("descartado")),
        "{err}"
    );
    assert!(!m.dir.exists() && !m.rama());
    assert_eq!(linea(&m)["motivo"], "sin pedidos vivos");
}

/// Was `test_revert_de_linea_en_conflicto_no_llega_a_abort`: the request's
/// integra that no longer reverts cleanly stops the discard with the
/// worktree, the branch and the line intact.
#[test]
fn a_revert_in_conflict_stops_before_retiring_anything() {
    let mut m = Mundo::nuevo();
    con_linea(&mut m, &[]);
    relay_request::lineas_integra::integrar(&m.root, "x", ID, "TK-1", &m.tip).unwrap();
    let dir = m.root.parent().unwrap().parent().unwrap().join("linea-x");
    std::fs::write(dir.join("hecho.txt"), "otro pedido lo cambió\n").unwrap();
    correr(&dir, "git", &["commit", "-q", "-am", "otro"]);
    let antes = correr(&dir, "git", &["rev-parse", "HEAD"]);
    let (code, _, err) = m.descartar(ID, "no va");
    assert_eq!(code, 2);
    assert!(err.contains("conflicto al revertir Integra"), "{err}");
    assert!(m.dir.exists() && m.rama() && !m.ruta().exists());
    assert_eq!(correr(&dir, "git", &["rev-parse", "HEAD"]), antes);
}

/// Was `DescartarTest::test_descartar_enganca_el_retiro_de_la_cola`: the
/// request's live gate rows leave the queue; other rows stay.
#[test]
fn the_live_gate_rows_of_the_request_leave_the_queue() {
    let m = Mundo::nuevo();
    let gestion = m.root.parent().unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    let root = m.root.to_string_lossy().to_string();
    let fila = |id: &str, seq: u64, pedido: &str| {
        json!({"id": id, "seq": seq, "proyecto": m.app, "tipo": "entrega",
               "estado": "encolado", "root": root, "request_id": pedido})
    };
    let filas = [fila("G-1", 1, ID), fila("G-2", 2, "TK-9--PM-a--009")];
    let texto: String = filas.iter().map(|f| format!("{f}\n")).collect();
    let cola = gestion.join(".sesiones").join("gate-cola.jsonl");
    std::fs::write(&cola, texto).unwrap();
    let (code, _, err) = m.descartar(ID, "ya no sirve");
    assert_eq!(code, 0, "{err}");
    let quedan = std::fs::read_to_string(&cola).unwrap();
    assert!(
        !quedan.contains("\"G-1\"") && quedan.contains("\"G-2\""),
        "{quedan}"
    );
}

/// Was `test_branch_guard::DescartarRamaCompartida`: the branch another live
/// request still holds with an open PR stays; without it, it goes.
#[test]
fn a_branch_another_live_request_holds_with_its_pr_stays() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let mut otro = m.recibo();
    otro["id"] = json!("TK-2--PM-a--002");
    otro["pr"] = json!(7);
    let ruta = m.root.join(".lanzar").join("TK-2--PM-a--002.delivery");
    std::fs::write(&ruta, otro.to_string()).unwrap();
    let (code, v, err) = m.descartar(ID, "ya no va");
    assert_eq!(
        (code, v["status"].as_str()),
        (0, Some("descartado")),
        "{err}"
    );
    assert!(m.rama() && !m.dir.exists());
    assert!(
        err.contains("no se borra refs/heads/dev/TK-1--PM-a--001"),
        "{err}"
    );
    assert!(
        err.contains("TK-2--PM-a--002") && err.contains("#7"),
        "{err}"
    );

    let libre = Mundo::nuevo();
    libre.entregar("delivered");
    let mut cerrado = otro.clone();
    cerrado["status"] = json!("descartado");
    let ruta = libre.root.join(".lanzar").join("TK-2--PM-a--002.delivery");
    std::fs::write(ruta, cerrado.to_string()).unwrap();
    let (code, _, err) = libre.descartar(ID, "ya no va");
    assert_eq!(code, 0, "{err}");
    assert!(!libre.rama(), "{err}");
}
