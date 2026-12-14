//! `relay request transition` accepts the `--data` flag its usage names:
//! a queued order returns through `--a Devuelto --data '{"motivo":"m"}'`.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ID: &str = "T9--PM-t--001";

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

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
    let salida = Command::new(binario()).args(&cmd).output().unwrap();
    (
        salida.status.code(),
        String::from_utf8_lossy(&salida.stdout).trim().to_string(),
        String::from_utf8_lossy(&salida.stderr).trim().to_string(),
    )
}

fn show(root: &Path) -> (Option<i32>, String, String) {
    let salida = Command::new(binario())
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
            "Firmada",
            "--data",
            &format!(r#"{{"head":"{HEAD}"}}"#),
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
