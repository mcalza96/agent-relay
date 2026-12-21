//! Merge precheck (`merge_previo`) over a real git repo and a temporary
//! inbox. Replaces the Python tests of `merge_precheck.prechequear` and
//! `_falta_preview`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_core::testkit::repo::Repo;
use relay_engine::merge_previo::{falta_preview, prechequear, previa_fusion, Freno, Previo};
use relay_engine_entrega::merge_encolar::{encolar_merge, Encargo, Salida};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use relay_core::testkit::git::run as git;

struct Caso {
    _repo: Repo,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
}

/// `main` with `a.txt`; `origin/main` points at it.
fn caso() -> Caso {
    let mut repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let root = gestion.join("inbox");
    let project = repo.app().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    repo.write(".agent-relay/proyecto.toml", "ui = false\n")
        .unwrap();
    repo.write("a.txt", "uno\n").unwrap();
    repo.commit("base").unwrap();
    let main = repo.head().to_string();
    repo.git(&["update-ref", "refs/remotes/origin/main", main.as_str()])
        .unwrap();
    Caso {
        _repo: repo,
        gestion,
        root,
        project,
    }
}

/// A PR commit on a branch from `desde` writing `contenido` to `a.txt`.
fn rama(c: &Caso, desde: &str, contenido: &str) -> String {
    git(&c.project, &["checkout", "-q", "--detach", desde]);
    std::fs::write(c.project.join("a.txt"), contenido).unwrap();
    git(&c.project, &["commit", "-qam", "pr"]);
    git(&c.project, &["rev-parse", "HEAD"])
}

fn recibo(c: &Caso, head: &str, preview: bool) {
    let mut d = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": head,
                       "project": c.project, "commit": "c1"});
    if preview {
        d["preview"] = json!("");
    }
    crate::recibo_tipado::escribir(&c.root, &d);
}

/// A PM verdict as the receipt revision over `commit`, written through the
/// typed receipt path: the table is the single source, so mutating only the
/// file would be invisible to the decision.
fn revisar(c: &Caso, veredicto: &str, commit: &str, por: &str) {
    let ruta = c.root.join(".lanzar/T-1.delivery");
    let mut d: Value = serde_json::from_str(&std::fs::read_to_string(&ruta).unwrap()).unwrap();
    d["revision"] = json!({"veredicto": veredicto, "commit": commit, "por": por,
                           "motivo": "falta evidencia"});
    crate::recibo_tipado::escribir(&c.root, &d);
}

/// Declares an unrelated protected zone: this PR touches none. Since
/// REVISION-UNICA-PO zones no longer exempt a PR from the PO's signature.
fn fuera_de_zona(c: &Caso) {
    std::fs::write(
        c.project.join(".agent-relay/proyecto.toml"),
        "ui = false\n[firma]\nzonas = [\"crates/**\"]\n",
    )
    .unwrap();
}

fn firmar(c: &Caso, head: &str) {
    crate::recibo_tipado::aprobar(
        &c.root,
        7,
        head,
        relay_core::evento::ApprovalSource::Supervisor,
        "tecnica",
        None,
    );
}

fn previo<'a>(c: &'a Caso, head: &'a str, forja: &'a FakeGitHub) -> Previo<'a> {
    Previo {
        project: &c.project,
        root: &c.root,
        gestion: &c.gestion,
        pr: 7,
        head: Some(head),
        candados_ok: None,
        merge_auto: false,
        git: &GitCli,
        forja,
    }
}

#[test]
fn a_pr_without_request_is_refused_first() {
    let c = caso();
    let f = FakeGitHub::default();
    let m = prechequear(&previo(&c, "abc", &f)).unwrap();
    assert_eq!(
        m,
        Freno::Otro(
            "PR #7 sin pedido: la línea o el pedido ya no tiene entregas para mergear".into()
        )
    );
}

/// PUNTO-UNICO-MERGE: the precheck never judges the signature; the merge
/// decision does. An unsigned clean PR passes it.
#[test]
fn a_missing_signature_is_not_the_prechecks_business() {
    let c = caso();
    let main = git(&c.project, &["rev-parse", "main"]);
    let head = rama(&c, &main, "dos\n");
    recibo(&c, &head, true);
    let f = FakeGitHub::default();
    assert_eq!(prechequear(&previo(&c, &head, &f)), None);
}

/// REVISION-UNICA-PO (a): the PO's signature without any PM `ok` queues,
/// also outside every `[firma]` zone.
#[test]
fn a_pr_signed_by_the_po_without_a_pm_ok_queues() {
    let c = caso();
    fuera_de_zona(&c);
    let main = git(&c.project, &["rev-parse", "main"]);
    let head = rama(&c, &main, "dos\n");
    recibo(&c, &head, true);
    firmar(&c, &head);
    let f = FakeGitHub::default();
    assert_eq!(prechequear(&previo(&c, &head, &f)), None);
}

/// PRECHEQUEO-UNICO: outside every `[firma]` zone the reviewers decide, so
/// the PM's `ok` needs no PO signature at the precheck.
#[test]
fn outside_the_zones_a_pm_ok_needs_no_po_signature() {
    let c = caso();
    fuera_de_zona(&c);
    let main = git(&c.project, &["rev-parse", "main"]);
    let head = rama(&c, &main, "dos\n");
    recibo(&c, &head, true);
    revisar(&c, "ok", &head, "PM-x");
    let f = FakeGitHub::default();
    assert_eq!(prechequear(&previo(&c, &head, &f)), None);
}

/// PUNTO-UNICO-MERGE: a live PM `devuelve` is no longer a signature brake
/// (the judgement asks only for an `Approved` in force): the queue table
/// refuses the order, not the precheck.
#[test]
fn a_live_pm_return_is_not_a_signature_brake() {
    let c = caso();
    let main = git(&c.project, &["rev-parse", "main"]);
    let head = rama(&c, &main, "dos\n");
    recibo(&c, &head, true);
    firmar(&c, &head);
    revisar(&c, "devuelve", "c1", "PM-x");
    let f = FakeGitHub::default();
    assert_eq!(prechequear(&previo(&c, &head, &f)), None);
}

/// The drainer's enqueue waits for the PO's signature without a red alarm:
/// it is `Pendiente` even with the PM's `ok`, and no queue row is written.
#[test]
fn without_the_pos_signature_the_enqueue_is_pending_and_writes_no_row() {
    let c = caso();
    let main = git(&c.project, &["rev-parse", "main"]);
    let head = rama(&c, &main, "dos\n");
    recibo(&c, &head, true);
    revisar(&c, "ok", &head, "PM-x");
    let f = FakeGitHub::default();
    let mut p = previo(&c, &head, &f);
    p.merge_auto = true;
    let encargo = Encargo {
        previo: p,
        ticket: Some("T-1"),
        pm: Some("PM-x"),
        request_id: Some("T-1"),
        sin_rojo: None,
        relay: Path::new("/no/existe/bin/relay"),
    };
    let salida = encolar_merge(&encargo).unwrap();
    assert!(
        matches!(salida, Salida::Pendiente(ref m) if m.starts_with("faltan aprobaciones") && m.contains("dev_worktree aprobar")),
        "{salida:?}"
    );
    assert!(
        relay_gate::cola_io::leer(&c.gestion).unwrap().is_empty(),
        "a pending merge writes no queue row"
    );
}

#[test]
fn a_text_conflict_with_main_is_refused_with_its_files() {
    let c = caso();
    let base = git(&c.project, &["rev-parse", "main"]);
    let nuevo_main = rama(&c, &base, "main cambió\n");
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &nuevo_main],
    );
    let head = rama(&c, &base, "la PR cambió\n");
    recibo(&c, &head, true);
    firmar(&c, &head);
    let f = FakeGitHub::default();
    let m = prechequear(&previo(&c, &head, &f)).unwrap();
    assert_eq!(
        m.motivo(),
        "el PR #7 atrasa origin/main con conflictos de texto (a.txt): ponla al día y vuelve a registrar"
    );
}

#[test]
fn the_preview_is_missing_only_without_the_key() {
    let c = caso();
    recibo(&c, "h", false);
    assert!(falta_preview(&c.root, 7));
    recibo(&c, "h", true);
    assert!(!falta_preview(&c.root, 7));
}

/// COLA-MERGE-MECANICA: two branches adding a different `pub mod` in the
/// same `lib.rs` and one test at the end of the same file each. The raw
/// fusion is a text conflict (today's refusal); the precheck resolves it
/// mechanically and the merge queues with both additions.
#[test]
fn a_mechanical_text_conflict_queues_with_both_additions() {
    let c = caso();
    std::fs::write(c.project.join("lib.rs"), "pub mod a;\n").unwrap();
    git(&c.project, &["add", "lib.rs"]);
    git(&c.project, &["commit", "-qm", "lib"]);
    let base = git(&c.project, &["rev-parse", "main"]);
    std::fs::write(
        c.project.join("lib.rs"),
        "pub mod a;\npub mod main_mod;\n\n#[test]\nfn main_test() {}\n",
    )
    .unwrap();
    git(&c.project, &["commit", "-qam", "main"]);
    let nuevo_main = git(&c.project, &["rev-parse", "main"]);
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &nuevo_main],
    );
    git(&c.project, &["checkout", "-q", "--detach", &base]);
    std::fs::write(
        c.project.join("lib.rs"),
        "pub mod a;\npub mod head_mod;\n\n#[test]\nfn head_test() {}\n",
    )
    .unwrap();
    git(&c.project, &["commit", "-qam", "head"]);
    let head = git(&c.project, &["rev-parse", "HEAD"]);
    recibo(&c, &head, true);
    firmar(&c, &head);
    // Red side: plain git sees the conflict, which today's code refuses.
    let (limpia, archivos) =
        previa_fusion(&GitCli, &c.project, "refs/remotes/origin/main", &head).unwrap();
    assert!(!limpia);
    assert!(archivos.contains(&"lib.rs".to_string()), "{archivos:?}");
    // Green side: the precheck resolves it and the request queues.
    let f = FakeGitHub::default();
    assert_eq!(prechequear(&previo(&c, &head, &f)), None);
}

/// `git` real que cuenta sus fusiones (`merge-tree`).
struct GitContado<'a> {
    base: &'a dyn relay_git::arbol::Git,
    merges: std::cell::Cell<usize>,
}

impl relay_git::arbol::Git for GitContado<'_> {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
        if args.first() == Some(&"merge-tree") {
            self.merges.set(self.merges.get() + 1);
        }
        self.base.correr(repo, args)
    }
}

/// Git double that fails the first deleted-assertions head lookup and works
/// after: a transient failure must not be cached as a fact.
struct FallaUnaVez<'a> {
    base: &'a dyn relay_git::arbol::Git,
    intentos: std::cell::Cell<usize>,
}

impl relay_git::arbol::Git for FallaUnaVez<'_> {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
        // `rev-parse <head>^{commit}` is borrados' own first call; the precheck
        // reads main and `cat-file -e` before it.
        if args.first() == Some(&"rev-parse") && args.iter().any(|a| a.contains("^{commit}")) {
            self.intentos.set(self.intentos.get() + 1);
            if self.intentos.get() == 1 {
                return Err(relay_git::Error::Git {
                    args: args.join(" "),
                    detalle: "fallo transitorio".to_string(),
                });
            }
        }
        self.base.correr(repo, args)
    }
}

fn previo_git<'a>(
    c: &'a Caso,
    head: &'a str,
    forja: &'a FakeGitHub,
    git: &'a dyn relay_git::arbol::Git,
) -> Previo<'a> {
    Previo {
        project: &c.project,
        root: &c.root,
        gestion: &c.gestion,
        pr: 7,
        head: Some(head),
        candados_ok: None,
        merge_auto: false,
        git,
        forja,
    }
}

/// PRECHEQUEO-UNICO (a): the delay of a registered PR (ancestry, fusion and
/// tree) runs once and is reused while head and main hold; a new main
/// recomputes it.
#[test]
fn the_delay_of_a_registered_pr_runs_once_until_head_or_main_changes() {
    let c = caso();
    let base = git(&c.project, &["rev-parse", "main"]);
    // main advances on another file: the PR falls behind with a clean fusion.
    std::fs::write(c.project.join("otro.txt"), "main\n").unwrap();
    git(&c.project, &["add", "."]);
    git(&c.project, &["commit", "-qm", "main avanza"]);
    let main1 = git(&c.project, &["rev-parse", "HEAD"]);
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &main1],
    );
    git(&c.project, &["checkout", "-q", "--detach", &base]);
    let head = rama(&c, &base, "dos\n");
    recibo(&c, &head, true);
    firmar(&c, &head);
    let f = FakeGitHub::default();
    let contado = GitContado {
        base: &GitCli,
        merges: std::cell::Cell::new(0),
    };
    let p = previo_git(&c, &head, &f, &contado);
    assert_eq!(prechequear(&p), None);
    let primera = contado.merges.get();
    assert!(primera > 0, "la primera vez fusiona");
    assert_eq!(prechequear(&p), None);
    assert_eq!(
        contado.merges.get(),
        primera,
        "mismo head y main: no se repite la fusión"
    );
    // A new main invalidates the fact.
    git(&c.project, &["checkout", "-q", "main"]);
    std::fs::write(c.project.join("tercero.txt"), "main\n").unwrap();
    git(&c.project, &["add", "."]);
    git(&c.project, &["commit", "-qm", "main otra vez"]);
    let main2 = git(&c.project, &["rev-parse", "HEAD"]);
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &main2],
    );
    assert_eq!(prechequear(&p), None);
    assert!(contado.merges.get() > primera, "main cambió: se recalcula");
}

/// PRECHEQUEO-UNICO: an infrastructure error is not a fact. A transient git
/// failure of the deleted-assertions check brakes that pass, and the next pass
/// retries instead of reusing the cached error.
#[test]
fn a_transient_git_failure_is_not_reused_as_a_fact() {
    let c = caso();
    let main = git(&c.project, &["rev-parse", "main"]);
    let head = rama(&c, &main, "dos\n");
    recibo(&c, &head, true);
    firmar(&c, &head);
    let f = FakeGitHub::default();
    let git = FallaUnaVez {
        base: &GitCli,
        intentos: std::cell::Cell::new(0),
    };
    let p = previo_git(&c, &head, &f, &git);
    let primera = prechequear(&p);
    assert!(matches!(primera, Some(Freno::Otro(_))), "{primera:?}");
    assert_eq!(
        prechequear(&p),
        None,
        "la pasada siguiente reintenta y pasa"
    );
    assert_eq!(git.intentos.get(), 2, "el chequeo se intentó dos veces");
}

/// PRECHEQUEO-UNICO (a): what `registrar-pr` seeds is what the precheck
/// reuses: an up-to-date PR does not fuse again.
#[test]
fn a_seeded_up_to_date_head_fuses_nothing() {
    let c = caso();
    let main = git(&c.project, &["rev-parse", "main"]);
    let head = rama(&c, &main, "dos\n");
    recibo(&c, &head, true);
    firmar(&c, &head);
    relay_engine::merge_previo::sembrar_atraso(&c.root, 7, &head, &main, true, None);
    let f = FakeGitHub::default();
    let contado = GitContado {
        base: &GitCli,
        merges: std::cell::Cell::new(0),
    };
    assert_eq!(prechequear(&previo_git(&c, &head, &f, &contado)), None);
    assert_eq!(contado.merges.get(), 0, "ya sembrado: no fusiona");
}

/// FLUJO-ARBOL-ANTES-DE-COLA: the declared tree tests run over the fusion
/// before the merge queues, in the gate's tree mechanism and cache.
#[cfg(unix)]
mod arbol_antes_de_cola {
    use super::*;
    use relay_engine_entrega::merge_encolar::{encolar_merge, Encargo, Salida};

    /// The machine registry of the test: slots and disk floor isolated.
    /// The floor must be positive: `disco_min_gb` ignores 0 and falls back
    /// to the 20 GB default, which made these tests fail whenever the host
    /// had less than 20 GB free.
    fn maquina(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        // The floor must stay positive: `disco_min_gb_en` treats 0 as unset
        // and falls back to the 20 GB default, which blocks the tree on a
        // small volume (the test only needs the guard not to refuse).
        std::fs::write(
            dir.join("config.toml"),
            "[topes]\ngate_disco_min_gb = 0.001\n[resources]\nheavy_slots = 1\n",
        )
        .unwrap();
    }

    /// An env var restored on drop: the test owns the process under nextest.
    struct EnvGuard(&'static str, Option<std::ffi::OsString>);

    impl EnvGuard {
        fn set(clave: &'static str, valor: &Path) -> Self {
            let anterior = std::env::var_os(clave);
            std::env::set_var(clave, valor);
            Self(clave, anterior)
        }

        fn remove(clave: &'static str) -> Self {
            let anterior = std::env::var_os(clave);
            std::env::remove_var(clave);
            Self(clave, anterior)
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.1 {
                Some(v) => std::env::set_var(self.0, v),
                None => std::env::remove_var(self.0),
            }
        }
    }

    struct Arbol {
        _d: tempfile::TempDir,
        _repo: Repo,
        gestion: PathBuf,
        root: PathBuf,
        project: PathBuf,
        cache: PathBuf,
        marca: PathBuf,
        target: PathBuf,
        marca_target: PathBuf,
        head: String,
    }

    impl Arbol {
        fn previo<'a>(&'a self, forja: &'a FakeGitHub) -> Previo<'a> {
            Previo {
                project: &self.project,
                root: &self.root,
                gestion: &self.gestion,
                pr: 7,
                head: Some(&self.head),
                candados_ok: None,
                merge_auto: false,
                git: &GitCli,
                forja,
            }
        }
    }

    /// `main` declares the tree rule after the branch point (`LISTA` names
    /// every `.txt`); with `rompe` the head adds `nuevo.txt` unlisted, so the
    /// head alone has no rule to break and only the fusion is red (without
    /// it, the head adds a file the rule ignores and the fusion is green).
    /// The fake `cargo` enforces it, writes the JUnit naming the failed test
    /// and the `[resources.cache]` and target markers.
    fn caso_arbol(tests_arbol: bool, rompe: bool) -> Arbol {
        let d = tempfile::tempdir().unwrap();
        let repo = Repo::new().unwrap();
        let gestion = d.path().join("gestion");
        let root = gestion.join("inbox");
        let project = repo.app().to_path_buf();
        let cache = d.path().join("cache");
        let marca = d.path().join("cache-vista");
        let target = d.path().join("target-compartido");
        let marca_target = d.path().join("target-visto");
        let bin = d.path().join("bin");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
        std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let cargo = bin.join("cargo");
        std::fs::write(
            &cargo,
            format!(
                "#!/bin/sh\n\
                 printf '%s' \"${{RELAY_CACHE_VISTA:-}}\" > '{marca}'\n\
                 printf '%s' \"${{CARGO_TARGET_DIR:-}}\" > '{marca_target}'\n\
                 [ -f LISTA ] || exit 0\n\
                 for f in *.txt; do\n\
                 \x20 if ! grep -qx \"$f\" LISTA; then\n\
                 \x20   mkdir -p reports\n\
                 \x20   printf '%s' '<testsuites><testsuite name=\"arbol\" tests=\"1\" failures=\"1\"><testcase classname=\"arbol\" name=\"reglas_unicas\"><failure message=\"sin listar\"/></testcase></testsuite></testsuites>' > reports/junit-rust.xml\n\
                 \x20   echo 'test reglas_unicas ... FAILED'\n\
                 \x20   exit 1\n\
                 \x20 fi\n\
                 done\n\
                 exit 0\n",
                marca = marca.display(),
                marca_target = marca_target.display()
            ),
        )
        .unwrap();
        relay_core::fs::make_executable(&cargo).unwrap();
        let mut config = String::from("ui = false\njunit = [\"reports/junit-rust.xml\"]\n");
        if tests_arbol {
            config.push_str("tests_arbol = [\"-p app --test arbol\"]\n");
        }
        config.push_str(&format!(
            "[entorno_dev]\nPATH = \"{}:/usr/bin:/bin\"\nCARGO_TARGET_DIR = \"{}\"\n\
             [resources.cache]\ndir = \"{}\"\nrequires = \"sh\"\n\
             env = {{ RELAY_CACHE_VISTA = \"{{dir}}\" }}\n",
            bin.display(),
            target.display(),
            cache.display()
        ));
        std::fs::write(project.join(".agent-relay/proyecto.toml"), config).unwrap();
        // A cargo workspace: the tree then honours the declared target.
        std::fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(project.join("a.txt"), "uno\n").unwrap();
        relay_core::testkit::repo::init(&project).unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "-qm", "base"]);
        let base = git(&project, &["rev-parse", "HEAD"]);
        // main advances with the rule the head will break.
        std::fs::write(project.join("LISTA"), "a.txt\n").unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "-qm", "regla"]);
        let main = git(&project, &["rev-parse", "HEAD"]);
        git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
        // The head comes from the branch point and adds an unlisted file
        // (or one the rule does not read, when it must stay green).
        git(&project, &["checkout", "-q", "--detach", &base]);
        let nuevo = if rompe { "nuevo.txt" } else { "b.md" };
        std::fs::write(project.join(nuevo), "dos\n").unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "-qm", "pr"]);
        let head = git(&project, &["rev-parse", "HEAD"]);
        crate::recibo_tipado::escribir(
            &root,
            &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": head,
                   "project": project, "commit": "c1", "preview": "", "pm": "PM-x",
                   "revision": {"veredicto": "ok", "commit": head, "por": "PM-x"}}),
        );
        crate::recibo_tipado::aprobar(
            &root,
            7,
            &head,
            relay_core::evento::ApprovalSource::Supervisor,
            "tecnica",
            None,
        );
        Arbol {
            _d: d,
            _repo: repo,
            gestion,
            root,
            project,
            cache,
            marca,
            target,
            marca_target,
            head,
        }
    }

    fn encargo<'a>(c: &'a Arbol, f: &'a FakeGitHub) -> Encargo<'a> {
        Encargo {
            previo: c.previo(f),
            ticket: Some("T-1"),
            pm: Some("PM-x"),
            request_id: Some("T-1"),
            sin_rojo: None,
            relay: Path::new("/no/existe/bin/relay"),
        }
    }

    /// A project with a real `Cargo.toml` and a fake `cargo` on PATH: the
    /// binary exits 0 only when the fused `lib.rs` carries both sides' lines
    /// (or always fails with `verde=false`), so the precheck's compile
    /// verification decides the request.
    fn caso_mecanico(verde: bool) -> Arbol {
        let d = tempfile::tempdir().unwrap();
        let repo = Repo::new().unwrap();
        let gestion = d.path().join("gestion");
        let root = gestion.join("inbox");
        let project = repo.app().to_path_buf();
        let cache = d.path().join("cache");
        let marca = d.path().join("cache-vista");
        let target = d.path().join("target-compartido");
        let marca_target = d.path().join("target-visto");
        let bin = d.path().join("bin");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
        std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let cargo = bin.join("cargo");
        let chequeo = if verde {
            "grep -q main_agrega lib.rs && grep -q head_agrega lib.rs"
        } else {
            "false"
        };
        std::fs::write(
            &cargo,
            format!(
                "#!/bin/sh\n\
                 printf '%s' \"${{RELAY_CACHE_VISTA:-}}\" > '{marca}'\n\
                 printf '%s' \"${{CARGO_TARGET_DIR:-}}\" > '{marca_target}'\n\
                 if ! {chequeo}; then\n\
                 \x20 mkdir -p reports\n\
                 \x20 printf '%s' '<testsuites><testsuite name=\"mec\" tests=\"1\" failures=\"1\"><testcase classname=\"mec\" name=\"compila\"><failure message=\"no compila\"/></testcase></testsuite></testsuites>' > reports/junit.xml\n\
                 \x20 echo 'error: no compila'\n\
                 \x20 exit 1\n\
                 fi\n\
                 exit 0\n",
                marca = marca.display(),
                marca_target = marca_target.display()
            ),
        )
        .unwrap();
        relay_core::fs::make_executable(&cargo).unwrap();
        std::fs::write(
            project.join(".agent-relay/proyecto.toml"),
            format!(
                "ui = false\njunit = [\"reports/junit.xml\"]\n\
                 [entorno_dev]\nPATH = \"{}:/usr/bin:/bin\"\nCARGO_TARGET_DIR = \"{}\"\n\
                 [resources.cache]\ndir = \"{}\"\nrequires = \"sh\"\n\
                 env = {{ RELAY_CACHE_VISTA = \"{{dir}}\" }}\n",
                bin.display(),
                target.display(),
                cache.display()
            ),
        )
        .unwrap();
        std::fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(project.join("lib.rs"), "base\n").unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "-qm", "base"]);
        let base = git(&project, &["rev-parse", "HEAD"]);
        std::fs::write(project.join("lib.rs"), "base\nmain_agrega\n").unwrap();
        git(&project, &["commit", "-qam", "main"]);
        let main = git(&project, &["rev-parse", "HEAD"]);
        git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
        git(&project, &["checkout", "-q", "--detach", &base]);
        std::fs::write(project.join("lib.rs"), "base\nhead_agrega\n").unwrap();
        git(&project, &["commit", "-qam", "head"]);
        let head = git(&project, &["rev-parse", "HEAD"]);
        crate::recibo_tipado::escribir(
            &root,
            &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": head,
                   "project": project, "commit": "c1", "preview": "", "pm": "PM-x",
                   "revision": {"veredicto": "ok", "commit": head, "por": "PM-x"}}),
        );
        crate::recibo_tipado::aprobar(
            &root,
            7,
            &head,
            relay_core::evento::ApprovalSource::Supervisor,
            "tecnica",
            None,
        );
        Arbol {
            _d: d,
            _repo: repo,
            gestion,
            root,
            project,
            cache,
            marca,
            target,
            marca_target,
            head,
        }
    }

    #[test]
    fn a_mechanical_conflict_runs_cargo_check_in_the_tree_and_queues_when_green() {
        let c = caso_mecanico(true);
        let casa = tempfile::tempdir().unwrap();
        maquina(casa.path());
        let _dir = EnvGuard::set("AGENT_RELAY_DIR", casa.path());
        let _held = EnvGuard::remove("RELAY_SLOT_HELD");
        let _target = EnvGuard::remove("CARGO_TARGET_DIR");
        let f = FakeGitHub::default();
        assert_eq!(prechequear(&c.previo(&f)), None);
        assert_eq!(
            std::fs::read_to_string(&c.marca_target).unwrap(),
            c.target.display().to_string(),
            "la verificación compila en el target del gate"
        );
    }

    #[test]
    fn a_mechanical_conflict_whose_cargo_check_fails_keeps_the_refusal() {
        let c = caso_mecanico(false);
        let casa = tempfile::tempdir().unwrap();
        maquina(casa.path());
        let _dir = EnvGuard::set("AGENT_RELAY_DIR", casa.path());
        let _held = EnvGuard::remove("RELAY_SLOT_HELD");
        let _target = EnvGuard::remove("CARGO_TARGET_DIR");
        let f = FakeGitHub::default();
        let freno = prechequear(&c.previo(&f));
        assert!(c.marca_target.exists(), "la verificación cargo corrió");
        let freno = freno.unwrap();
        assert!(
            matches!(freno, Freno::Conflicto { .. }),
            "un conflicto de texto es su propio freno: {freno:?}"
        );
        assert!(
            freno.motivo().contains("conflictos de texto"),
            "{}",
            freno.motivo()
        );
    }

    #[test]
    fn a_tree_test_that_the_fusion_breaks_refuses_without_queueing() {
        let c = caso_arbol(true, true);
        let casa = tempfile::tempdir().unwrap();
        maquina(casa.path());
        let _dir = EnvGuard::set("AGENT_RELAY_DIR", casa.path());
        let _held = EnvGuard::remove("RELAY_SLOT_HELD");
        let _target = EnvGuard::remove("CARGO_TARGET_DIR");
        let f = FakeGitHub::default();
        let salida = encolar_merge(&encargo(&c, &f)).unwrap();
        let Salida::Rechazado(motivo) = salida else {
            panic!("{salida:?}")
        };
        assert!(motivo.contains("reglas_unicas"), "{motivo}");
        assert!(motivo.contains("origin/main"), "{motivo}");
        assert!(
            relay_gate::cola_io::leer(&c.gestion).unwrap().is_empty(),
            "un rechazo no crea fila en la cola"
        );
        assert_eq!(
            std::fs::read_to_string(&c.marca).unwrap(),
            c.cache.display().to_string(),
            "las fases corren con la caché del gate"
        );
        assert_eq!(
            std::fs::read_to_string(&c.marca_target).unwrap(),
            c.target.display().to_string(),
            "las fases compilan en el target declarado, no en uno nuevo por chequeo"
        );
    }

    #[test]
    fn the_fusion_phases_reuse_the_gate_cache() {
        let c = caso_arbol(true, false);
        let casa = tempfile::tempdir().unwrap();
        maquina(casa.path());
        let _dir = EnvGuard::set("AGENT_RELAY_DIR", casa.path());
        let _held = EnvGuard::remove("RELAY_SLOT_HELD");
        let _target = EnvGuard::remove("CARGO_TARGET_DIR");
        let f = FakeGitHub::default();
        assert_eq!(prechequear(&c.previo(&f)), None);
        assert_eq!(
            std::fs::read_to_string(&c.marca).unwrap(),
            c.cache.display().to_string(),
            "las fases corren con la caché del gate"
        );
        assert_eq!(
            std::fs::read_to_string(&c.marca_target).unwrap(),
            c.target.display().to_string(),
            "las fases compilan en el target declarado, no en uno nuevo por chequeo"
        );
    }

    #[test]
    fn without_tests_arbol_the_precheck_runs_nothing() {
        let c = caso_arbol(false, true);
        let casa = tempfile::tempdir().unwrap();
        maquina(casa.path());
        let _dir = EnvGuard::set("AGENT_RELAY_DIR", casa.path());
        let _held = EnvGuard::remove("RELAY_SLOT_HELD");
        let f = FakeGitHub::default();
        assert_eq!(prechequear(&c.previo(&f)), None);
        assert!(!c.marca.exists(), "sin tests_arbol no corre nada");
    }

    #[test]
    fn a_busy_machine_queues_without_running_the_tree_tests() {
        let c = caso_arbol(true, true);
        let casa = tempfile::tempdir().unwrap();
        maquina(casa.path());
        let _dir = EnvGuard::set("AGENT_RELAY_DIR", casa.path());
        let _held = EnvGuard::remove("RELAY_SLOT_HELD");
        let slots = casa.path().join("slots");
        std::fs::create_dir_all(&slots).unwrap();
        let candado = relay_core::fs::try_lock_path(&slots.join("merge-prechequeo.lock")).unwrap();
        let f = FakeGitHub::default();
        assert_eq!(
            prechequear(&c.previo(&f)),
            None,
            "sin cupo el merge encola y el gate decide"
        );
        assert!(!c.marca.exists(), "sin cupo no corre los tests de árbol");
        drop(candado);
    }
}
