//! `relay request transition` accepts the `--data` flag its usage names:
//! a queued order returns through `--a Devuelto --data '{"motivo":"m"}'`.

#![allow(clippy::unwrap_used)]

use relay_core::testkit::repo::git::run as git;
use std::path::{Path, PathBuf};

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ID: &str = "T9--PM-t--001";

fn inbox() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    (tmp, root)
}

fn transition(root: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let mut cmd = vec![
        "request".to_string(),
        "transition".to_string(),
        "--inbox".to_string(),
        root.to_string_lossy().to_string(),
    ];
    cmd.extend(args.iter().map(|s| s.to_string()));
    let salida = relay_core::testkit::bin::relay!()
        .args(&cmd)
        .output()
        .unwrap();
    (
        salida.status.code(),
        String::from_utf8_lossy(&salida.stdout).trim().to_string(),
        String::from_utf8_lossy(&salida.stderr).trim().to_string(),
    )
}

fn show(root: &Path) -> (Option<i32>, String, String) {
    let salida = relay_core::testkit::bin::relay!()
        .args([
            "request",
            "show",
            "--id",
            ID,
            "--json",
            "--inbox",
            &root.to_string_lossy(),
        ])
        .output()
        .unwrap();
    (
        salida.status.code(),
        String::from_utf8_lossy(&salida.stdout).trim().to_string(),
        String::from_utf8_lossy(&salida.stderr).trim().to_string(),
    )
}

fn sin_buzon(dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let salida = relay_core::testkit::bin::relay!()
        .args(args)
        .current_dir(dir)
        .env_remove("RELAY_INBOX")
        .output()
        .unwrap();
    (
        salida.status.code(),
        String::from_utf8_lossy(&salida.stdout).trim().to_string(),
        String::from_utf8_lossy(&salida.stderr).trim().to_string(),
    )
}

/// Sin buzón en el cwd el comando falla cerrado: no resuelve a `cwd` ni
/// crea un `eventos.db` fantasma (REQUEST-RAIZ-ESTRICTA).
#[test]
fn transition_sin_buzon_en_cwd_falla_cerrada() {
    let tmp = tempfile::tempdir().unwrap();
    let (rc, _out, err) = sin_buzon(
        tmp.path(),
        &[
            "request",
            "transition",
            "--id",
            ID,
            "--a",
            "Devuelto",
            "--data",
            r#"{"motivo":"m"}"#,
        ],
    );
    assert_ne!(rc, Some(0), "{err}");
    assert!(err.contains("no es un buzón"), "{err}");
    assert!(
        !tmp.path().join(".relay").exists(),
        "no crea base fantasma en el cwd"
    );
}

/// Lo mismo para `show`: todos los subcomandos exigen buzón.
#[test]
fn show_sin_buzon_en_cwd_falla_cerrada() {
    let tmp = tempfile::tempdir().unwrap();
    let (rc, _out, err) = sin_buzon(tmp.path(), &["request", "show", "--id", ID]);
    assert_ne!(rc, Some(0), "{err}");
    assert!(err.contains("no es un buzón"), "{err}");
}

/// Un pedido que no existe en ese `eventos.db` falla nombrando el id y la
/// ruta del buzón (REQUEST-RAIZ-ESTRICTA).
#[test]
fn transition_id_inexistente_nombra_id_y_buzon() {
    let (_tmp, root) = inbox();
    let ausente = "T9--PM-t--404";
    let (rc, _out, err) = transition(
        &root,
        &[
            "--id",
            ausente,
            "--a",
            "Devuelto",
            "--data",
            r#"{"motivo":"m"}"#,
        ],
    );
    assert_ne!(rc, Some(0), "{err}");
    assert!(err.contains(ausente), "{err}");
    assert!(err.contains(&root.to_string_lossy().to_string()), "{err}");
}

/// The full queue walk to `EnColaMerge` through the documented `--data`
/// flag, then back out with `Devuelto --data '{"motivo":"m"}'`.
#[test]
fn devuelve_con_data_mueve_a_devuelto() {
    let (_tmp, root) = inbox();
    let pasos: &[&[&str]] = &[
        &[
            "--id",
            ID,
            "--a",
            "Lanzado",
            "--data",
            &format!(r#"{{"intento":"I-1","base":"{COMMIT}","rama":"dev/T9","ticket":"T9"}}"#),
        ],
        &[
            "--id",
            ID,
            "--a",
            "Arrancado",
            "--data",
            r#"{"intento":"I-1","sesion":"ses-1"}"#,
        ],
        &[
            "--id",
            ID,
            "--a",
            "Entregado",
            "--data",
            &format!(r#"{{"intento":"I-1","head":"{COMMIT}"}}"#),
        ],
        &[
            "--id",
            ID,
            "--a",
            "ARevision",
            "--data",
            &format!(r#"{{"arbol":"{HEAD}"}}"#),
        ],
        &[
            "--id",
            ID,
            "--a",
            "PrAbierta",
            "--data",
            &format!(r#"{{"pr":7,"head":"{HEAD}"}}"#),
        ],
        &[
            "--id",
            ID,
            "--a",
            "Approved",
            "--data",
            &format!(r#"{{"head":"{HEAD}","source":"supervisor"}}"#),
        ],
        &["--id", ID, "--a", "EncoladaMerge"],
    ];
    for paso in pasos {
        let (rc, out, err) = transition(&root, paso);
        assert_eq!(rc, Some(0), "paso {paso:?}: {out} {err}");
    }
    let (rc, out, err) = show(&root);
    assert_eq!(rc, Some(0), "{out} {err}");
    assert!(out.contains("EnColaMerge"), "{out}");
    // The regression: with `--data` (not `--datos`) the motive lands and
    // the projection moves to `Devuelto`.
    let (rc, out, err) = transition(
        &root,
        &["--id", ID, "--a", "Devuelto", "--data", r#"{"motivo":"m"}"#],
    );
    assert_eq!(rc, Some(0), "{out} {err}");
    let (rc, out, err) = show(&root);
    assert_eq!(rc, Some(0), "{out} {err}");
    assert!(out.contains("Devuelto"), "{out}");
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let motivo: String = base
        .query_row(
            "SELECT json_extract(datos, '$.Devuelto.motivo') FROM eventos \
             WHERE pedido = ?1 AND tipo = 'Devuelto'",
            [ID],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(motivo, "m");
}

fn eventos(root: &Path) -> Vec<(String, String)> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let mut consulta = base
        .prepare("SELECT tipo, origen FROM eventos WHERE pedido = ?1 ORDER BY id")
        .unwrap();
    let filas = consulta
        .query_map([ID], |f| Ok((f.get(0)?, f.get(1)?)))
        .unwrap();
    filas.map(Result::unwrap).collect()
}

/// The options of the usage are the ones the command reads: `--expected`
/// guards the write, `--origin` names the event, and an option outside the
/// usage (or without its value) records nothing.
#[test]
fn transition_reads_the_options_of_its_usage_and_rejects_the_rest() {
    let (_tmp, root) = inbox();
    let datos = format!(r#"{{"intento":"I-1","base":"{COMMIT}","rama":"dev/T9","ticket":"T9"}}"#);
    let lanzar = ["--id", ID, "--a", "Lanzado", "--data", &datos];
    let (rc, lanzado, err) = transition(&root, &lanzar);
    assert_eq!(rc, Some(0), "{lanzado} {err}");
    let arrancar = [
        "--id",
        ID,
        "--a",
        "Arrancado",
        "--data",
        r#"{"intento":"I-1","sesion":"ses-1"}"#,
    ];
    let con = |extra: &[&str]| transition(&root, &[&arrancar[..], extra].concat());
    let (rc, _, err) = con(&["--expected", &lanzado, "--origin", "mano-1"]);
    assert_eq!(rc, Some(0), "the current projection passes: {err}");
    let antes = eventos(&root);
    assert_eq!(antes.last().unwrap().1, "mano-1", "{antes:?}");

    let devolver = ["--id", ID, "--a", "Devuelto", "--data", r#"{"motivo":"m"}"#];
    let con = |extra: &[&str]| transition(&root, &[&devolver[..], extra].concat());
    let (rc, _, err) = con(&["--expected", &lanzado]);
    assert_eq!(rc, Some(1), "a stale projection fails: {err}");
    for extra in [
        &["--esperado", &lanzado][..],
        &["--origen", "mano-2"],
        &["--expected"],
    ] {
        let (rc, _, err) = con(extra);
        assert_eq!(rc, Some(2), "{extra:?}: {err}");
        assert!(err.contains("usage: relay request transition"), "{err}");
    }
    assert_eq!(eventos(&root), antes, "nothing was recorded");
}

/// DEVUELVE-CANCELA-MERGE: `Devuelto` no pasa a `Mergeada` por
/// `request transition`, ni siquiera con la nota de reparación. El head del
/// fixture (`bbbb…`) no está en main de ningún repo: el rechazo es el
/// comportamiento exigido para ese caso. La única vía es
/// `reparar-mergeada`; el pedido sigue `Devuelto` y no se registra nada.
#[test]
fn devuelto_a_mergeada_por_transition_se_rechaza() {
    let (_tmp, root) = inbox();
    let pasos: &[&[&str]] = &[
        &[
            "--id",
            ID,
            "--a",
            "Lanzado",
            "--data",
            &format!(r#"{{"intento":"I-1","base":"{COMMIT}","rama":"dev/T9","ticket":"T9"}}"#),
        ],
        &[
            "--id",
            ID,
            "--a",
            "Arrancado",
            "--data",
            r#"{"intento":"I-1","sesion":"ses-1"}"#,
        ],
        &[
            "--id",
            ID,
            "--a",
            "Entregado",
            "--data",
            &format!(r#"{{"intento":"I-1","head":"{HEAD}"}}"#),
        ],
        &["--id", ID, "--a", "Devuelto", "--data", r#"{"motivo":"m"}"#],
    ];
    for paso in pasos {
        let (rc, out, err) = transition(&root, paso);
        assert_eq!(rc, Some(0), "paso {paso:?}: {out} {err}");
    }
    for datos in [None, Some(r#"{"nota":"integrado tras devolución"}"#)] {
        let mut args = vec!["--id", ID, "--a", "Mergeada"];
        if let Some(d) = datos {
            args.extend(["--data", d]);
        }
        let (rc, _out, err) = transition(&root, &args);
        assert_ne!(rc, Some(0), "Devuelto→Mergeada por transition: {err}");
        assert!(err.contains("reparar-mergeada"), "{err}");
    }
    let (rc, out, err) = show(&root);
    assert_eq!(rc, Some(0), "{out} {err}");
    assert!(out.contains("Devuelto"), "{out}");
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let n: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = ?1 AND tipo = 'Mergeada'",
            [ID],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(n, 0, "transition no registra Mergeada sobre Devuelto");
}

fn solicitud(root: &Path, sub: &str, resto: &[&str]) -> (Option<i32>, String, String) {
    let mut cmd = vec![
        "request".to_string(),
        sub.to_string(),
        "--inbox".to_string(),
        root.to_string_lossy().to_string(),
    ];
    cmd.extend(resto.iter().map(|s| s.to_string()));
    let salida = relay_core::testkit::bin::relay!()
        .args(&cmd)
        .output()
        .unwrap();
    (
        salida.status.code(),
        String::from_utf8_lossy(&salida.stdout).trim().to_string(),
        String::from_utf8_lossy(&salida.stderr).trim().to_string(),
    )
}

/// Lleva `id` a `Devuelto` por `transition` con `head` como entregado.
fn a_devuelto(root: &Path, id: &str, head: &str) {
    let base = COMMIT;
    let pasos: Vec<Vec<String>> = vec![
        vec![
            "--id".into(),
            id.into(),
            "--a".into(),
            "Lanzado".into(),
            "--data".into(),
            format!(r#"{{"intento":"I-1","base":"{base}","rama":"dev/T9","ticket":"T9"}}"#),
        ],
        vec![
            "--id".into(),
            id.into(),
            "--a".into(),
            "Arrancado".into(),
            "--data".into(),
            r#"{"intento":"I-1","sesion":"ses-1"}"#.into(),
        ],
        vec![
            "--id".into(),
            id.into(),
            "--a".into(),
            "Entregado".into(),
            "--data".into(),
            format!(r#"{{"intento":"I-1","head":"{head}"}}"#),
        ],
        vec![
            "--id".into(),
            id.into(),
            "--a".into(),
            "Devuelto".into(),
            "--data".into(),
            r#"{"motivo":"m"}"#.into(),
        ],
    ];
    for paso in &pasos {
        let args: Vec<&str> = paso.iter().map(String::as_str).collect();
        let (rc, out, err) = solicitud(root, "transition", &args);
        assert_eq!(rc, Some(0), "paso {paso:?}: {out} {err}");
    }
}

fn estado_de(root: &Path, id: &str) -> String {
    let salida = relay_core::testkit::bin::relay!()
        .args([
            "request",
            "show",
            "--id",
            id,
            "--inbox",
            &root.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(salida.status.success());
    String::from_utf8_lossy(&salida.stdout).trim().to_string()
}

/// DEVUELVE-CANCELA-MERGE §2 por el camino real: `reparar-mergeada`
/// registra `Mergeada` con la nota cuando el head está en main, y se
/// niega (sin escribir) cuando el head está fuera de main.
#[test]
fn reparar_mergeada_solo_con_head_en_main() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("app");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    let dentro = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["update-ref", "refs/remotes/origin/main", &dentro]);

    let (_tmp, root) = inbox();
    a_devuelto(&root, ID, &dentro);
    let (rc, out, err) = solicitud(
        &root,
        "reparar-mergeada",
        &[
            "--id",
            ID,
            "--head",
            &dentro,
            "--project",
            &repo.to_string_lossy(),
        ],
    );
    assert_eq!(rc, Some(0), "{out} {err}");
    assert!(estado_de(&root, ID).contains("Mergeado"), "{out}");
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let nota: String = base
        .query_row(
            "SELECT json_extract(datos, '$.Mergeada.nota') FROM eventos \
             WHERE pedido = ?1 AND tipo = 'Mergeada'",
            [ID],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(nota, "integrado tras devolución");

    // Un head fuera de main se rechaza: sigue `Devuelto`, sin `Mergeada`.
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "fuera"]);
    let fuera = git(&repo, &["rev-parse", "HEAD"]);
    let otro = "T9--PM-t--002";
    a_devuelto(&root, otro, &fuera);
    let (rc, _out, err) = solicitud(
        &root,
        "reparar-mergeada",
        &[
            "--id",
            otro,
            "--head",
            &fuera,
            "--project",
            &repo.to_string_lossy(),
        ],
    );
    assert_ne!(rc, Some(0), "head fuera de main se repara: {err}");
    assert!(estado_de(&root, otro).contains("Devuelto"));
    let n: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = ?1 AND tipo = 'Mergeada'",
            [otro],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(n, 0, "sin head en main no se registra Mergeada");
}
