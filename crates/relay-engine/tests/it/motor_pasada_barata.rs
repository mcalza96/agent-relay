//! MOTOR-PASADA-BARATA: una pasada en reposo tarda menos de 5 s.
//!
//! Criterios con fakes contados:
//! - una pasada sin cambios no llama a `git` ni a `gh`;
//! - un SHA ya visto en `main` no vuelve a consultarse;
//! - una PR sin `updated_at` nuevo no relee su conversación;
//! - un worktree conservado sin cambios no vuelve a revisarse antes del
//!   intervalo.
//!
//! Los tests de `relay-git::memo` (SHA memoizado) y `relay-harness`
//! (`CorridasCache`: un `ps` por ventana) viven junto a su código; aquí
//! los de `reconciliar` (forja) y `recursos` (poda) sobre la API pública,
//! con dobles que cuentan llamadas.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::Cell;
use std::path::{Path, PathBuf};

use relay_core::GitHub;
use relay_engine::lanzador::encolar::Puerto;
use relay_engine::reconciliar::{Vista, VistaReal};
use serde_json::{json, Value};

const ID: &str = "BARATA-1--PM-a--001";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Doble de la forja que cuenta sus llamadas `api`.
struct ForjaContada {
    gh: relay_core::testkit::github::FalsoGitHub,
    llamadas: Cell<usize>,
}

impl ForjaContada {
    fn cerrada() -> Self {
        let pr = json!({
            "number": 9,
            "state": "closed",
            "merged_at": Value::Null,
            "title": "cierra",
            "html_url": "https://github.com/o/a/pull/9",
            "base": {"ref": "main", "repo": {"full_name": "o/a"}},
            "head": {"ref": "rama", "repo": {"full_name": "o/a"}, "sha": HEAD},
        });
        ForjaContada {
            gh: relay_core::testkit::github::FalsoGitHub::default()
                .con("api repos/o/a/pulls/9", Ok(&pr.to_string())),
            llamadas: Cell::new(0),
        }
    }

    fn abiertas() -> Self {
        // `api_paginada`: un arreglo de páginas, cada página un arreglo.
        let paginas = json!([[{
            "number": 11,
            "state": "open",
            "draft": false,
            "title": "otra",
            "html_url": "https://github.com/o/a/pull/11",
            "base": {"ref": "main", "repo": {"full_name": "o/a"}},
            "head": {"ref": "otra", "repo": {"full_name": "o/a"}, "sha": HEAD},
        }]]);
        ForjaContada {
            gh: relay_core::testkit::github::FalsoGitHub::default()
                .con("repo visto", Ok("o/a"))
                .con("repo view", Ok("o/a"))
                .con(
                    "api repos/o/a/pulls?state=open&base=main&per_page=100",
                    Ok(&paginas.to_string()),
                ),
            llamadas: Cell::new(0),
        }
    }
}

impl GitHub for ForjaContada {
    fn repo_visto(&self, repo: &str) -> Result<String, String> {
        self.gh.repo_visto(repo)
    }
    fn nombre_forja(&self, repo: &str) -> Result<String, String> {
        self.gh.nombre_forja(repo)
    }
    fn api(&self, repo: &str, ruta: &str) -> Result<String, String> {
        self.llamadas.set(self.llamadas.get() + 1);
        self.gh.api(repo, ruta)
    }
    fn pr_view(&self, repo: &str, number: u64) -> Result<String, String> {
        self.gh.pr_view(repo, number)
    }
    fn crear_pr(
        &mut self,
        repo: &str,
        base: &str,
        head: &str,
        titulo: &str,
        cuerpo: &str,
    ) -> Result<u64, String> {
        self.gh.crear_pr(repo, base, head, titulo, cuerpo)
    }
    fn cerrar_pr(&mut self, repo: &str, numero: u64, comentario: &str) -> Result<(), String> {
        self.gh.cerrar_pr(repo, numero, comentario)
    }
    fn comentar(&self, repo: &str, numero: u64, texto: &str) -> Result<(), String> {
        self.gh.comentar(repo, numero, texto)
    }
}

fn datos_pr() -> Value {
    json!({"id": ID, "pr": 9, "pr_repo": "o/a", "pr_branch": "rama",
           "project": "/p", "status": "delivered"})
}

/// Una PR que ya no está abierta se consulta una sola vez: su estado
/// final queda guardado y la pasada siguiente no toca la forja.
#[test]
fn pr_cerrada_se_consulta_una_sola_vez_entre_pasadas() {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path().to_path_buf();
    let datos = datos_pr();
    let gh = ForjaContada::cerrada();
    let vista = VistaReal::new(&gh).con_gestion(&gestion);
    assert_eq!(vista.pr_cerrada(&datos), Some((9, HEAD.to_string())));
    assert_eq!(gh.llamadas.get(), 1, "la primera pasada consulta la PR");
    drop(vista);
    let segunda = VistaReal::new(&gh).con_gestion(&gestion);
    assert_eq!(
        segunda.pr_cerrada(&datos),
        Some((9, HEAD.to_string())),
        "el resultado no cambia"
    );
    assert_eq!(
        gh.llamadas.get(),
        1,
        "la final guardada no vuelve a la forja"
    );
}

/// Una sola llamada por pasada lista las PRs abiertas: dos relevos en la
/// misma pasada comparten el listado.
#[test]
fn relevo_lista_las_abiertas_una_vez_por_pasada() {
    let tmp = tempfile::tempdir().unwrap();
    let gh = ForjaContada::abiertas();
    let vista = VistaReal::new(&gh).con_gestion(tmp.path());
    let datos = json!({"id": ID, "project": "/p"});
    assert_eq!(vista.relevo(&datos, 9, HEAD), Some(11));
    assert_eq!(vista.relevo(&datos, 9, HEAD), Some(11));
    assert_eq!(gh.llamadas.get(), 1, "un solo listado por pasada");
}

/// Los dos pasos de la pasada comparten un solo listado: el relevo del
/// reconciliar y el del motor (otra vista, misma pasada) no listan dos
/// veces por proyecto.
#[test]
fn dos_pasos_comparten_un_solo_listado_por_pasada() {
    use relay_engine::forja_memo::ListadoForja;
    let tmp = tempfile::tempdir().unwrap();
    let gh = ForjaContada::abiertas();
    let lista = ListadoForja::compartido();
    let primero = VistaReal::new(&gh)
        .con_gestion(tmp.path())
        .con_listadas(std::rc::Rc::clone(&lista));
    let segundo = VistaReal::new(&gh)
        .con_gestion(tmp.path())
        .con_listadas(lista);
    let datos = json!({"id": ID, "project": "/p"});
    assert_eq!(primero.relevo(&datos, 9, HEAD), Some(11));
    assert_eq!(segundo.relevo(&datos, 9, HEAD), Some(11));
    assert_eq!(
        gh.llamadas.get(),
        1,
        "dos pasos, un solo listado por pasada"
    );
}

/// Puerto mínimo: la sesión nombrada corre.
struct PuertoFalso;
impl Puerto for PuertoFalso {
    fn corriendo(&self, _entry: &Value) -> Option<bool> {
        Some(true)
    }
    fn estado(&self, _sid: &str) -> Option<&'static str> {
        Some("ocupada")
    }
    fn turno_ok(&self, _sid: &str) -> bool {
        false
    }
}

/// `git` real que cuenta sus llamadas.
struct GitContado {
    llamadas: Cell<usize>,
}

impl relay_git::arbol::Git for GitContado {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
        self.llamadas.set(self.llamadas.get() + 1);
        relay_git::arbol::GitCli.correr(repo, args)
    }
}

/// Fixture mínima de poda: repo con `origin/main`, lanzamiento y recibo
/// terminal, worktree administrado con sesión viva (se conserva).
struct Poda {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    dir: PathBuf,
    revision: PathBuf,
}

impl Poda {
    fn nueva() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = relay_core::fs::canonical(tmp.path()).unwrap();
        let app = base.join("app");
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
        std::fs::write(
            app.join(".agent-relay").join("proyecto.toml"),
            format!(
                "gestion = '{}'\n[resources]\nbuild_dirs = [\"target\"]\n",
                gestion.display()
            ),
        )
        .unwrap();
        let correr = |dir: &Path, args: &[&str]| {
            let o = std::process::Command::new("git")
                .current_dir(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "git {args:?}");
        };
        correr(&base, &["init", "-q", "--bare", "origin.git"]);
        let remoto = relay_core::fs::url_git_local(&base.join("origin.git"));
        std::fs::create_dir_all(&app).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.test"],
            &["config", "user.name", "T"],
            &["config", "core.hooksPath", "/dev/null"],
            &["remote", "add", "origin", &remoto],
            &["commit", "-q", "--allow-empty", "-m", "base"],
            &["push", "-q", "origin", "main"],
            &["fetch", "-q", "origin"],
        ] {
            correr(&app, args);
        }
        let dir = base.join(".scrum-worktrees").join("app").join(ID);
        std::fs::create_dir_all(&dir).unwrap();
        let rama = format!("dev/{ID}");
        let entry = json!({"id": ID, "project": app.to_string_lossy(),
            "branch": rama, "base": "a".repeat(40),
            "gestion": gestion.to_string_lossy(),
            "directory": dir.to_string_lossy(),
            "session": "ses_viva", "ticket": "BARATA-1", "pm": "PM-a"});
        std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
        let mut recibo = entry.clone();
        recibo["status"] = json!("discarded");
        recibo["motivo"] = json!("poda-test");
        recibo["causa"] = json!("poda-test");
        std::fs::write(
            root.join(".lanzar").join(format!("{ID}.delivery")),
            recibo.to_string(),
        )
        .unwrap();
        let revision = gestion
            .join(".sesiones")
            .join("motor")
            .join("poda-revision.json");
        Poda {
            _tmp: tmp,
            root,
            dir,
            revision,
        }
    }
}

/// Un worktree conservado sin cambios no vuelve a `git` antes del
/// intervalo; pasado el intervalo se revisa de nuevo.
#[test]
fn poda_sin_cambios_no_vuelve_a_git_antes_del_intervalo() {
    let f = Poda::nueva();
    let git = GitContado {
        llamadas: Cell::new(0),
    };
    let primera = relay_engine::recursos::reconcile_terminal(&f.root, &git, Some(&PuertoFalso));
    assert!(
        primera
            .iter()
            .any(|l| l.contains(ID) && l.contains("live session")),
        "la primera pasada conserva e informa: {primera:?}"
    );
    assert!(f.dir.is_dir(), "el worktree sigue");
    let tras_primera = git.llamadas.get();
    assert!(tras_primera > 0, "la primera pasada sí usa git");
    let segunda = relay_engine::recursos::reconcile_terminal(&f.root, &git, Some(&PuertoFalso));
    assert!(segunda.is_empty(), "sin cambios, sin líneas: {segunda:?}");
    assert_eq!(
        git.llamadas.get(),
        tras_primera,
        "la pasada sin cambios no llama a git"
    );
    // El intervalo venció (revisión vieja, mismo mtime): vuelve a revisar.
    let texto = std::fs::read_to_string(&f.revision).unwrap();
    let mut memo: Value = serde_json::from_str(&texto).unwrap();
    let entrada = memo.get_mut(ID).unwrap();
    let revisado = entrada.get("revisado").and_then(Value::as_f64).unwrap();
    entrada["revisado"] = json!(revisado - 601.0);
    std::fs::write(&f.revision, memo.to_string()).unwrap();
    let _ = relay_engine::recursos::reconcile_terminal(&f.root, &git, Some(&PuertoFalso));
    assert!(
        git.llamadas.get() > tras_primera,
        "pasado el intervalo vuelve a git"
    );
    assert!(f.dir.is_dir(), "el worktree sigue conservado");
}

/// MOTOR-MENOS-FORJA: a PR open in the pass's listing on its registered
/// branch is neither closed nor merged; the pass answers from the listing
/// and never asks the forge for `pulls/<n>` one by one.
#[test]
fn una_pr_abierta_en_el_listado_no_se_consulta_una_por_una() {
    let tmp = tempfile::tempdir().unwrap();
    let gh = ForjaContada::abiertas();
    let vista = VistaReal::new(&gh).con_gestion(tmp.path());
    let datos = json!({"id": ID, "pr": 11, "pr_repo": "o/a", "pr_branch": "otra",
                       "project": "/p", "status": "delivered"});
    assert_eq!(vista.pr_cerrada(&datos), None);
    assert_eq!(vista.pr_mergeada(&datos), None);
    assert_eq!(
        gh.llamadas.get(),
        1,
        "only the open listing reaches the forge"
    );
}
