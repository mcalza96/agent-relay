//! The presign rules over a real repo, ported from the Python
//! `test_prefirma` cases whose `register._avisar_pr_al_po` entry went with
//! #1246: what returns the PR and what must not.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::prefirma::{chequear, prefirma_de_pr};
use relay_git::arbol::GitCli;
use relay_rules::presign::Salida;
use serde_json::json;
use std::path::Path;
use std::process::Command;

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn escribir(repo: &Path, archivos: &[(&str, &str)], mensaje: &str) -> String {
    for (ruta, texto) in archivos {
        let p = repo.join(ruta);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, texto).unwrap();
    }
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", mensaje]);
    git(repo, &["rev-parse", "HEAD"])
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "user.email", "t@t"]);
    git(d.path(), &["config", "user.name", "t"]);
    d
}

/// The module table the presign reads from the repo, as in agent-relay.
const LAYOUT: (&str, &str) = (
    "scripts/core/layout.py",
    "MODULES = {\"ruteo\": (\"messaging\", \"routing\")}\n",
);

/// Base commit with `base`, head commit on top with `head`; the presign of head.
fn caso(base: &[(&str, &str)], head: &[(&str, &str)]) -> Salida {
    let d = repo();
    escribir(d.path(), &[LAYOUT], "layout");
    let b = escribir(d.path(), base, "base");
    let h = escribir(d.path(), head, "head");
    chequear(&GitCli, d.path(), &b, &h, std::slice::from_ref(&h))
}

fn devuelve(s: &Salida, aguja: &str) {
    assert!(!s.ok, "{:?}", s.detalles);
    assert!(
        s.devoluciones.iter().any(|d| d.contains(aguja)),
        "{aguja}: {:?}",
        s.devoluciones
    );
}

fn pasa(s: &Salida) {
    assert!(s.ok && s.devoluciones.is_empty(), "{:?}", s.devoluciones);
}

/// Was `test_03_acceso_privado_nuevo_entre_modulos_devuelve`.
#[test]
fn a_new_private_access_across_modules_returns() {
    let s = caso(
        &[
            ("scripts/foo.py", "import ruteo\n"),
            (
                "scripts/messaging/routing.py",
                "def _leer_hechos():\n    return 1\n",
            ),
        ],
        &[(
            "scripts/foo.py",
            "import ruteo\n\ndef ver():\n    return ruteo._leer_hechos\n",
        )],
    );
    devuelve(&s, "ruteo._leer_hechos");
    devuelve(&s, "módulo ruteo ajeno");
}

/// Was `test_04_self_y_acceso_del_mismo_modulo_no_cuentan`.
#[test]
fn self_and_same_module_access_do_not_count() {
    let s = caso(
        &[("scripts/messaging/routing.py", "VALOR = 1\n")],
        &[(
            "scripts/messaging/routing.py",
            "import ruteo\n\nclass C:\n    def m(self):\n        self._x = 1\n        return ruteo._leer_hechos\n",
        )],
    );
    pasa(&s);
}

/// Was `test_13_from_import_privado_entre_modulos_devuelve`.
#[test]
fn a_private_from_import_across_modules_returns() {
    let s = caso(
        &[
            ("scripts/foo.py", "VALOR = 1\n"),
            (
                "scripts/messaging/routing.py",
                "def _leer_hechos():\n    return 1\n",
            ),
        ],
        &[(
            "scripts/foo.py",
            "from ruteo import _leer_hechos\n\nVALOR = _leer_hechos\n",
        )],
    );
    devuelve(&s, "accesos privados");
    devuelve(&s, "_leer_hechos");
}

/// Was `test_14_from_import_privado_mismo_modulo_o_test_no_cuenta`.
#[test]
fn a_private_from_import_in_its_own_module_or_a_test_does_not_count() {
    let s = caso(
        &[
            (
                "scripts/messaging/routing.py",
                "def _leer_hechos():\n    return 1\n",
            ),
            ("scripts/tests/test_x.py", "VALOR = 1\n"),
        ],
        &[
            (
                "scripts/messaging/routing.py",
                "from ruteo import _leer_hechos\n",
            ),
            (
                "scripts/tests/test_x.py",
                "from ruteo import _leer_hechos\n",
            ),
        ],
    );
    pasa(&s);
}

/// Was `test_08_funcion_nueva_en_lineas_normales_pasa`.
#[test]
fn a_new_function_in_normal_lines_passes() {
    let frontera = "R5 scripts/gate/queue.py:917  # REFACTOR-NO-CRECE\n";
    let viejo = "def vieja():\n    return 1\n";
    let nuevo = format!("{viejo}\ndef nueva():\n    a = 1\n    b = 2\n    return a + b\n");
    let s = caso(
        &[
            ("scripts/gate/queue.py", viejo),
            ("scripts/frontera.txt", frontera),
        ],
        &[("scripts/gate/queue.py", &nuevo)],
    );
    pasa(&s);
}

/// Was `test_15_compactacion_de_sentencias_a_nivel_de_modulo_devuelve`.
#[test]
fn compacting_module_level_statements_returns() {
    let frontera = "R5 scripts/modulo.py:20  # REFACTOR-NO-CRECE\n";
    let s = caso(
        &[
            ("scripts/modulo.py", "x = 1\ny = 2\n"),
            ("scripts/frontera.txt", frontera),
        ],
        &[("scripts/modulo.py", "x = 1; y = 2\n")],
    );
    devuelve(&s, "compactación");
    devuelve(&s, "<modulo>");
}

/// Was `test_10_agregar_codigo_sin_borrar_documentacion_pasa`.
#[test]
fn adding_code_without_deleting_documentation_passes() {
    let viejo =
        "\"\"\"Foco.\"\"\"\n\n# nota uno\n# nota dos\n# nota tres\n\ndef f():\n    return 1\n";
    let extra: String = (0..200).map(|i| format!("x{i} = {i}\n")).collect();
    let s = caso(
        &[("scripts/board/focus.py", viejo)],
        &[("scripts/board/focus.py", &format!("{viejo}\n{extra}"))],
    );
    pasa(&s);
}

/// Was `test_05b_retry_que_repone_filas_de_main_no_devuelve`: measured
/// against `origin/main`, a retry that restores main's row adds none.
#[test]
fn a_retry_that_restores_a_main_row_is_measured_against_main() {
    let d = repo();
    let p = d.path();
    let fila = "# deuda\nC1 foo -> bar  # B\n";
    let main = escribir(p, &[("scripts/capas.txt", fila)], "main");
    git(p, &["update-ref", "refs/remotes/origin/main", &main]);
    let ronda1 = escribir(p, &[("scripts/capas.txt", "# deuda\n")], "ronda 1");
    let ronda2 = escribir(p, &[("scripts/capas.txt", fila)], "ronda 2");
    let entry = json!({"project": p, "base": ronda1});
    let data = json!({"pr_head": ronda2, "commit": ronda2});
    pasa(&prefirma_de_pr(&GitCli, &entry, &data));
    // Against the retry's base the row would be new.
    devuelve(
        &chequear(&GitCli, p, &ronda1, &ronda2, std::slice::from_ref(&ronda2)),
        "filas nuevas",
    );
}
