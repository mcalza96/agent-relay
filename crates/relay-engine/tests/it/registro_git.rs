//! Git facts of `registrar-pr` and the BORRA-PYTHON net. Replaces the
//! Python tests of `_previa_fusion`, `_ancestor` and `_exigir_neto_python`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::registro_git::previa_fusion;
use relay_git::arbol::GitCli;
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

fn commit(repo: &Path, archivo: &str, texto: &str) -> String {
    let ruta = repo.join(archivo);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", archivo]);
    git(repo, &["rev-parse", "HEAD"])
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "user.email", "t@t"]);
    git(d.path(), &["config", "user.name", "t"]);
    d
}

#[test]
fn ancestry_and_the_merge_precheck_name_the_conflict() {
    let d = repo();
    let p = d.path();
    let base = commit(p, "a.txt", "uno\n");
    git(p, &["checkout", "-qb", "pr"]);
    let head = commit(p, "a.txt", "pr\n");
    git(p, &["checkout", "-q", "main"]);
    assert!(relay_git::ancestro_verified(&GitCli, p, &base, &head).unwrap());
    let main = commit(p, "a.txt", "main\n");
    assert!(!relay_git::ancestro_verified(&GitCli, p, &main, &head).unwrap());
    assert!(relay_git::ancestro_verified(&GitCli, p, "0000000", &head).is_err());
    assert_eq!(
        previa_fusion(&GitCli, p, &main, &head).unwrap(),
        (false, vec!["a.txt".to_string()])
    );
    git(p, &["checkout", "-qb", "limpia", &base]);
    let limpia = commit(p, "b.txt", "otro\n");
    assert_eq!(
        previa_fusion(&GitCli, p, &main, &limpia).unwrap(),
        (true, vec![])
    );
}

#[test]
fn the_d41_gate_reads_port_and_adapters_from_git() {
    use relay_engine::capacidades_harness::{
        cambia_matriz, es_de_adapter, exigir_capacidades_harness,
    };
    assert!(es_de_adapter("scripts/harness.py") && es_de_adapter("adapters/x/adapter.toml"));
    assert!(
        !es_de_adapter("adapters/x/harness.py")
            && !es_de_adapter("adapters/x/y/adapter.toml")
            && !es_de_adapter("scripts/otro.py")
    );
    for r in ",adapters//adapter.toml,adapters/x/adapter.toml/,/adapters/x/adapter.toml".split(',')
    {
        assert!(!es_de_adapter(r) && !es_de_adapter(&format!("o{r}")), "{r}");
    }
    let d = repo();
    let p = d.path();
    let puerto = "def exigir_capacidades_nuevas(): pass\nBASICA = \"basica\"\nCONOCIDAS = frozenset({BASICA})\n";
    commit(p, "scripts/harness.py", puerto);
    let marca = "[matriz]\n\"basica\" = { estado = \"verificado\", fecha = \"2026-11-22\", evidencia = \"ok\" }\n";
    let base = commit(p, "adapters/x/adapter.toml", marca);
    let nuevo = format!("{puerto}NUEVA = \"nueva\"\nCONOCIDAS = frozenset({{BASICA, NUEVA}})\n");
    commit(p, "scripts/harness.py", &nuevo);
    let pendiente =
        format!("{marca}\"nueva\" = {{ estado = \"pendiente\", ticket = \"T-NUEVA\" }}\n");
    let head = commit(p, "adapters/x/adapter.toml", &pendiente);
    assert!(cambia_matriz(&GitCli, p, &base, &head).unwrap());
    let e = exigir_capacidades_harness(&GitCli, p, &base, &head).unwrap_err();
    assert!(e.contains("x: nueva"), "{e}");
    let completa = format!("{marca}\"nueva\" = {{ estado = \"verificado\", fecha = \"2026-11-22\", evidencia = \"ok\" }}\n");
    let ok = commit(p, "adapters/x/adapter.toml", &completa);
    assert!(exigir_capacidades_harness(&GitCli, p, &base, &ok).is_ok());
}

#[test]
fn the_owner_ok_needs_the_phrase_and_a_citation() {
    use relay_engine::registro_rojo::ok_dueno;
    assert!(ok_dueno("OK del dueño M-12: limpieza"));
    assert!(ok_dueno("ok  DEL\tDueño, ver m-3"));
    assert!(!ok_dueno("OK del dueño sin cita"));
    assert!(!ok_dueno("OK-del-dueño M-1"));
    assert!(!ok_dueno("OK del dueñoX M-1"));
    assert!(!ok_dueno("OK del dueño XM-1"));
}
