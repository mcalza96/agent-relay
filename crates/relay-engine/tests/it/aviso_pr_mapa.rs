//! MAPA-FIRMA-PO: el encargo de firma de `registrar-pr` trae el bloque
//! de duplicados que `entregar` ya dejó en el reporte (recortado a
//! `[mapa] max_chars`, sin volver a correr el comando); sin sección,
//! una línea `sin mapa de duplicados (motivo)`, nunca silencio.
//! Solo usa la API pública vigente (`avisar`): en `main` sin la
//! funcionalidad estos tests fallan por la aserción sobre el buzón,
//! no por error de compilación.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_engine::aviso_pr::{avisar, Aviso};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Mundo;

impl Entorno for Mundo {
    fn destinos(&self, _: &str, _: Option<&str>, _: Option<u64>) -> Vec<String> {
        vec!["PO".to_string()]
    }
    fn asistente(&self) -> String {
        "asistente".to_string()
    }
    fn ventana_s(&self) -> f64 {
        60.0
    }
    fn epoch(&self) -> f64 {
        1000.0
    }
    fn cuando(&self) -> String {
        "2026-12-07T12:00:00-03:00".to_string()
    }
    fn despertar(&self, _: &str) {}
}

fn git(repo: &Path, args: &[&str]) {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

fn commit(repo: &Path, archivo: &str, texto: &str) -> String {
    let ruta = repo.join(archivo);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", archivo]);
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Caso {
    _repo: tempfile::TempDir,
    _gestion: tempfile::TempDir,
    _inbox: tempfile::TempDir,
    root: PathBuf,
    entry: Value,
    data: Value,
}

/// Repo + gestión + inbox: el reporte (`<epic>/reports/T-9.md`) trae
/// `cuerpo_reporte` con `{HEAD}` sustituido y el proyecto declara
/// `[mapa]` con `max_chars` dado.
fn caso(cuerpo_reporte: &str, max_chars: u64) -> Caso {
    let repo = tempfile::tempdir().unwrap();
    let p = repo.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        format!("[mapa]\nduplicados = \"echo dup\"\nmax_chars = {max_chars}\n"),
    )
    .unwrap();
    let base = commit(p, "a.txt", "uno\n");
    let head = commit(p, "b.txt", "dos\n");
    let gestion = tempfile::tempdir().unwrap();
    let epic = gestion.path().join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::create_dir_all(epic.join("reports")).unwrap();
    std::fs::write(epic.join("tickets/T-9.md"), "# T-9\n").unwrap();
    std::fs::write(
        epic.join("reports/T-9.md"),
        cuerpo_reporte.replace("{HEAD}", &head),
    )
    .unwrap();
    let inbox = tempfile::tempdir().unwrap();
    let entry = json!({
        "id": "T-9--PM-x--1", "ticket": "T-9",
        "gestion": gestion.path().to_str().unwrap(),
        "project": p.to_str().unwrap(), "base": base, "pm": "PM-x",
    });
    let data = json!({"pr": 9, "pr_head": head, "pr_repo": "o/r"});
    Caso {
        root: inbox.path().to_path_buf(),
        _repo: repo,
        _gestion: gestion,
        _inbox: inbox,
        entry,
        data,
    }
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

fn avisar_caso(c: &Caso) {
    let mid = avisar(&Aviso {
        root: &c.root,
        entry: &c.entry,
        data: &c.data,
        git: &GitCli,
        entorno: &Mundo,
    })
    .unwrap();
    assert!(mid.is_some(), "{}", buzones(&c.root));
}

#[test]
fn el_encargo_de_firma_trae_la_seccion_de_duplicados_recortada() {
    let cola = "x".repeat(120);
    let cuerpo = format!(
        "# T-9\n\nSHA `{{HEAD}}`\n\n## Decisiones fuera del ticket\n\nNinguna.\n\n\
         ## Posibles duplicados\n\ndup_nuevo -> previo.rs:7 sim=0.91\nsegunda {cola} TAILMARK\n\n\
         ## Qué mirar con sesión\n\nnada-que-mirar-aqui\n"
    );
    let c = caso(&cuerpo, 90);
    avisar_caso(&c);
    let texto = buzones(&c.root);
    assert!(texto.contains("## Posibles duplicados"), "{texto}");
    assert!(
        texto.contains("dup_nuevo -> previo.rs:7 sim=0.91"),
        "{texto}"
    );
    assert!(
        !texto.contains("TAILMARK"),
        "el bloque va recortado a max_chars=90:\n{texto}"
    );
    assert!(
        !texto.contains("nada-que-mirar-aqui"),
        "la copia se corta en la siguiente sección:\n{texto}"
    );
}

#[test]
fn sin_seccion_el_encargo_trae_el_motivo_del_reporte() {
    let c = caso(
        "# T-9\n\nSHA `{HEAD}`\n\n## Decisiones fuera del ticket\n\nNinguna.\n\n\
         Duplicados no revisados: motivo=fallo\n",
        90,
    );
    avisar_caso(&c);
    let texto = buzones(&c.root);
    assert!(texto.contains("sin mapa de duplicados (fallo)"), "{texto}");
    assert!(!texto.contains("## Posibles duplicados"), "{texto}");
}

#[test]
fn sin_seccion_ni_motivo_el_encargo_trae_sin_seccion() {
    let c = caso(
        "# T-9\n\nSHA `{HEAD}`\n\n## Decisiones fuera del ticket\n\nNinguna.\n",
        90,
    );
    avisar_caso(&c);
    let texto = buzones(&c.root);
    assert!(
        texto.contains("sin mapa de duplicados (sin-seccion)"),
        "{texto}"
    );
}
