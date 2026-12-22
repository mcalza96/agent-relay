//! `merge_lote::fusionar_lote` over real git and a local bare remote:
//! 3 signed merges, one suite, ordered pushes; red bisect; conflict-out.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine_merge::merge_cadena::Puerta;
use relay_engine_merge::merge_lote::{
    fusionar_lote, DestinoMiembro, Miembro, MundoLote, SalidaLote, TOPE_LOTE,
};
use relay_git::arbol::GitCli;
use relay_git::fusion::VistaPr;
use serde_json::Value;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &str) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args.split(' '))
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Repo with `main` on a bare remote plus one head commit per file: PR
/// 100+i touches `archivos[i]` with content `pr{i}`.
///
/// El repo vive siempre bajo el tempdir del test: si alguna refactorización
/// lo saca (p. ej. al cwd del checkout), pánico antes de escribir nada.
/// Así un `write` copiado a mano fuera del tempdir nunca ensucia el repo.
fn afirmar_en_tempdir(tmp: &tempfile::TempDir, repo: &Path) {
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let repo_canon = relay_core::fs::canonical(repo).unwrap_or_else(|_| repo.to_path_buf());
    assert!(
        repo_canon.starts_with(&base),
        "el repo del test debe vivir bajo su tempdir: {repo_canon:?} fuera de {base:?}",
    );
}

fn nuevo(archivos: &[&str]) -> (tempfile::TempDir, PathBuf, String, Vec<(u64, String)>) {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let repo = base.join("repo");
    afirmar_en_tempdir(&tmp, &repo);
    git(
        &base,
        &format!("init -q --bare {}", base.join("o.git").display()),
    );
    git(&base, &format!("init -q -b main {}", repo.display()));
    git(&repo, "config user.email t@t");
    git(&repo, "config user.name t");
    git(&repo, "commit -q --allow-empty -m base");
    git(
        &repo,
        &format!(
            "remote add origin {}",
            relay_core::testkit::repo::url_git_local(&base.join("o.git"))
        ),
    );
    git(&repo, "push -q origin main");
    let main = git(&repo, "rev-parse HEAD");
    let mut prs = Vec::new();
    for (i, archivo) in archivos.iter().enumerate() {
        std::fs::write(repo.join(archivo), format!("pr{i}\n")).unwrap();
        git(&repo, &format!("add {archivo}"));
        git(&repo, &format!("commit -q -m pr{i}"));
        prs.push((100 + i as u64, git(&repo, "rev-parse HEAD")));
        // Vuelve al base: `commit` ya movió la rama `main`, así que
        // `reset --hard main` sería no-op y apilaría los heads.
        git(&repo, &format!("reset -q --hard {main}"));
    }
    (tmp, repo, main, prs)
}

/// Fake suite over `repo`: red when the fusion tree carries any of `rojos`
/// (`archivo:contenido`), like one failing test per poisoned file.
struct Falso {
    repo: PathBuf,
    rojos: Vec<(String, String)>,
    llamadas: RefCell<usize>,
    bases: RefCell<Vec<String>>,
    origenes: RefCell<Vec<String>>,
    vetos: Vec<(u64, String)>,
}

impl Falso {
    fn verde(repo: &Path) -> Self {
        Self {
            repo: repo.to_path_buf(),
            rojos: Vec::new(),
            llamadas: RefCell::new(0),
            bases: RefCell::new(Vec::new()),
            origenes: RefCell::new(Vec::new()),
            vetos: Vec::new(),
        }
    }
}

impl MundoLote for Falso {
    fn puerta(&self, _numero: u64, fusion: &str, base: &str, origen: &str) -> Puerta {
        *self.llamadas.borrow_mut() += 1;
        self.bases.borrow_mut().push(base.to_string());
        self.origenes.borrow_mut().push(origen.to_string());
        for (archivo, contenido) in &self.rojos {
            let out = Command::new("git")
                .arg("-C")
                .arg(&self.repo)
                .args(["cat-file", "-p", &format!("{fusion}:{archivo}")])
                .output()
                .unwrap();
            if String::from_utf8_lossy(&out.stdout).trim() == contenido {
                return Puerta::Rojo(format!("FAIL: {archivo} roto por el lote"));
            }
        }
        Puerta::Verde
    }
    fn head_actual(&self, _numero: u64) -> Option<String> {
        None
    }
    fn veto_de(&self, numero: u64, _fila: &str) -> Option<String> {
        self.vetos
            .iter()
            .find(|(n, _)| *n == numero)
            .map(|(_, d)| d.clone())
    }
    fn publicar(&self, _fila: &str, _campos: Value) {}
}

fn remoto(repo: &Path) -> String {
    git(repo, "ls-remote origin refs/heads/main")
        .split('\t')
        .next()
        .unwrap()
        .to_string()
}

fn miembros<'a>(
    prs: &'a [(u64, String)],
    filas: &'a [String],
    vista: &'a VistaPr,
) -> Vec<Miembro<'a>> {
    prs.iter()
        .zip(filas.iter())
        .map(|((numero, head), fila)| Miembro {
            fila,
            numero: *numero,
            head,
            vista,
        })
        .collect()
}

#[test]
fn tope_del_lote_en_cuatro() {
    assert_eq!(TOPE_LOTE, 4);
}

#[test]
fn repo_de_test_siempre_en_tempdir() {
    // Candado: el helper nunca resuelve el repo fuera de su tempdir.
    let (tmp, repo, _main, _prs) = nuevo(&["a"]);
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let repo_canon = relay_core::fs::canonical(&repo).unwrap();
    assert!(
        repo_canon.starts_with(&base),
        "{repo_canon:?} fuera de {base:?}"
    );
    let temp = relay_core::fs::canonical(&std::env::temp_dir()).unwrap();
    assert!(
        repo_canon.starts_with(&temp),
        "{repo_canon:?} fuera del temp del sistema {temp:?}",
    );
    let cwd = relay_core::fs::canonical(&std::env::current_dir().unwrap()).unwrap();
    assert!(
        !repo_canon.starts_with(&cwd),
        "{repo_canon:?} dentro del checkout {cwd:?}",
    );
}

#[test]
#[should_panic(expected = "bajo su tempdir")]
fn repo_fuera_de_tempdir_panico_antes_de_escribir() {
    // Candado: el guard pánica ante una ruta fuera del tempdir (p. ej. `a`
    // en el cwd), así el fallo es local y nunca un commit basura.
    let tmp = tempfile::tempdir().unwrap();
    afirmar_en_tempdir(&tmp, Path::new("a"));
}

#[test]
fn lote_verde_una_suite_tres_pushes_en_orden() {
    let (_t, repo, main, prs) = nuevo(&["a", "b", "c"]);
    let vista = VistaPr::default();
    let filas: Vec<String> = (0..3).map(|i| format!("G-{i}")).collect();
    let miembros = miembros(&prs, &filas, &vista);
    let mundo = Falso::verde(&repo);
    let salida: SalidaLote =
        fusionar_lote(&GitCli, &repo, &repo, main.clone(), &miembros, &mundo).unwrap();
    assert_eq!(*mundo.llamadas.borrow(), 1, "una sola suite sobre Fn");
    assert_eq!(salida.suites, 1);
    assert!(salida.error.is_none(), "{:?}", salida.error);
    let fusiones: Vec<String> = salida
        .miembros
        .iter()
        .map(|d| match d {
            DestinoMiembro::Fusionado { fusion } => fusion.clone(),
            otro => panic!("esperaba Fusionado, fue {otro:?}"),
        })
        .collect();
    assert_eq!(fusiones.len(), 3);
    assert_eq!(remoto(&repo), fusiones[2], "main = F3");
    for w in fusiones.windows(2) {
        let padres = git(&repo, &format!("rev-list --parents -n 1 {}", w[1]));
        assert!(
            padres.split_whitespace().any(|p| p == w[0]),
            "cada Fi va sobre la anterior: {padres}",
        );
    }
    // Each Fi keeps its own GitHub merge message.
    for (f, (numero, _)) in fusiones.iter().zip(prs.iter()) {
        let mensaje = git(&repo, &format!("log -1 --format=%B {f}"));
        assert!(
            mensaje.contains(&format!("Merge pull request #{numero}")),
            "{mensaje}"
        );
    }
}

/// The first member is vetoed (its order was returned): it is withdrawn
/// with the veto reason, builds no F and spends no gate; the signed member
/// behind it is gated over main, never over the withdrawn member.
#[test]
fn a_vetoed_member_is_withdrawn_and_the_next_is_gated_over_main() {
    let (_t, repo, main, prs) = nuevo(&["a", "b"]);
    let vista = VistaPr::default();
    let filas: Vec<String> = (0..2).map(|i| format!("G-{i}")).collect();
    let miembros = miembros(&prs, &filas, &vista);
    let motivo = "fila G-0 retirada: pedido Devuelto por PO a las 2026-12-14T13:47:16Z".to_string();
    let mundo = Falso {
        vetos: vec![(prs[0].0, motivo.clone())],
        ..Falso::verde(&repo)
    };
    let salida: SalidaLote =
        fusionar_lote(&GitCli, &repo, &repo, main.clone(), &miembros, &mundo).unwrap();
    assert_eq!(
        salida.miembros[0],
        DestinoMiembro::Retirado { detalle: motivo },
        "the vetoed member is withdrawn with the same reason"
    );
    let DestinoMiembro::Fusionado { fusion: fusion_b } = &salida.miembros[1] else {
        panic!("the signed member behind merges: {:?}", salida.miembros[1])
    };
    assert_eq!(
        *mundo.llamadas.borrow(),
        1,
        "one suite, over the surviving F"
    );
    assert_eq!(
        *mundo.bases.borrow(),
        vec![main.clone()],
        "the surviving member is gated over main, not over the withdrawn one"
    );
    assert!(salida.error.is_none(), "{:?}", salida.error);
    assert_eq!(remoto(&repo), *fusion_b, "main = the surviving fusion");
    // The surviving fusion tree carries its own file, not the withdrawn
    // member's.
    let contenido_b = git(&repo, &format!("cat-file -p {fusion_b}:b"));
    assert_eq!(contenido_b, "pr1");
    let sin_a = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["cat-file", "-e", &format!("{fusion_b}:a")])
        .output()
        .unwrap();
    assert!(
        !sin_a.status.success(),
        "the withdrawn member's file is not in the surviving fusion"
    );
}

#[test]
fn lote_rojo_biseca_pr1_merged_pr2_devuelto_pr3_en_cola() {
    // PR2 (file "b", content "pr1") poisons its tree and every Fi over it.
    let (_t, repo, main, prs) = nuevo(&["a", "b", "c"]);
    let vista = VistaPr::default();
    let filas: Vec<String> = (0..3).map(|i| format!("G-{i}")).collect();
    let miembros = miembros(&prs, &filas, &vista);
    let mundo = Falso {
        repo: repo.clone(),
        rojos: vec![("b".to_string(), "pr1".to_string())],
        llamadas: RefCell::new(0),
        bases: RefCell::new(Vec::new()),
        origenes: RefCell::new(Vec::new()),
        vetos: Vec::new(),
    };
    let salida: SalidaLote =
        fusionar_lote(&GitCli, &repo, &repo, main.clone(), &miembros, &mundo).unwrap();
    assert!(
        *mundo.llamadas.borrow() <= 3,
        "a lo más 3 suites: {}",
        mundo.llamadas.borrow()
    );
    assert_eq!(salida.suites, *mundo.llamadas.borrow());
    assert_eq!(
        *mundo.origenes.borrow(),
        vec![main.clone(); 3],
        "Fn and every bisect step are measured from the main of the batch"
    );
    assert!(salida.error.is_none(), "{:?}", salida.error);
    // F3 rojo, F2 rojo, F1 verde: la primera roja es F2.
    assert_eq!(
        salida.bisect,
        vec![
            "F3: rojo".to_string(),
            "F2: rojo".to_string(),
            "F1: verde".to_string(),
        ],
        "{:?}",
        salida.bisect
    );
    match &salida.miembros[0] {
        DestinoMiembro::Fusionado { fusion } => {
            assert_eq!(remoto(&repo), *fusion, "PR1 merged, main = F1");
        }
        otro => panic!("PR1 debía fusionarse: {otro:?}"),
    }
    match &salida.miembros[1] {
        DestinoMiembro::Rojo { detalle, .. } => {
            assert!(detalle.contains("FAIL: b"), "{detalle}");
        }
        otro => panic!("PR2 debía devolverse con su resultado: {otro:?}"),
    }
    assert_eq!(salida.miembros[2], DestinoMiembro::EnCola);
}

#[test]
fn conflicto_deja_fuera_al_pr_y_conserva_su_fila() {
    // PR2 touches the same file as PR1 with other content: its fusion over
    // F1 conflicts, so it stays out with its row; PR3 is out too.
    let (_t, repo, main, prs) = nuevo(&["a"]);
    let head1 = prs[0].1.clone();
    std::fs::write(repo.join("a"), "pr-otro\n").unwrap();
    git(&repo, "add a");
    git(&repo, "commit -q -m otro");
    let head_otro = git(&repo, "rev-parse HEAD");
    git(&repo, "reset -q --hard main");
    std::fs::write(repo.join("c"), "pr2\n").unwrap();
    git(&repo, "add c");
    git(&repo, "commit -q -m pr2");
    let head3 = git(&repo, "rev-parse HEAD");
    git(&repo, "reset -q --hard main");
    let vista = VistaPr::default();
    let filas = vec!["G-0".to_string(), "G-1".to_string(), "G-2".to_string()];
    let prs = vec![(101, head1), (102, head_otro), (103, head3)];
    let miembros = miembros(&prs, &filas, &vista);
    let mundo = Falso::verde(&repo);
    let salida: SalidaLote =
        fusionar_lote(&GitCli, &repo, &repo, main.clone(), &miembros, &mundo).unwrap();
    assert_eq!(*mundo.llamadas.borrow(), 1, "una suite sobre F1");
    assert!(matches!(
        salida.miembros[0],
        DestinoMiembro::Fusionado { .. }
    ));
    assert!(
        matches!(salida.miembros[1], DestinoMiembro::Conflicto { .. }),
        "{:?}",
        salida.miembros[1]
    );
    assert_eq!(salida.miembros[2], DestinoMiembro::EnCola);
}

#[test]
fn lote_de_uno_gatea_y_empuja() {
    let (_t, repo, main, prs) = nuevo(&["a"]);
    let vista = VistaPr::default();
    let filas = vec!["G-0".to_string()];
    let miembros = miembros(&prs, &filas, &vista);
    let mundo = Falso::verde(&repo);
    let salida: SalidaLote =
        fusionar_lote(&GitCli, &repo, &repo, main.clone(), &miembros, &mundo).unwrap();
    assert_eq!(*mundo.llamadas.borrow(), 1);
    assert!(matches!(
        salida.miembros[0],
        DestinoMiembro::Fusionado { .. }
    ));
}

/// Infrastructure fails on a bisect step: the red Fn cannot be charged to
/// any PR, so nobody is returned and nothing is pushed.
#[test]
fn a_bisect_step_without_a_verdict_returns_nobody() {
    struct Cut(RefCell<usize>);
    impl MundoLote for Cut {
        fn puerta(&self, _: u64, _: &str, _: &str, _: &str) -> Puerta {
            *self.0.borrow_mut() += 1;
            if *self.0.borrow() == 1 {
                Puerta::Rojo("FAIL: b".to_string())
            } else {
                Puerta::Tope("database is locked".to_string())
            }
        }
        fn head_actual(&self, _: u64) -> Option<String> {
            None
        }
        fn veto_de(&self, _: u64, _: &str) -> Option<String> {
            None
        }
        fn publicar(&self, _: &str, _: Value) {}
    }
    let (_t, repo, main, prs) = nuevo(&["a", "b", "c"]);
    let vista = VistaPr::default();
    let filas: Vec<String> = (0..3).map(|i| format!("G-{i}")).collect();
    let miembros = miembros(&prs, &filas, &vista);
    let mundo = Cut(RefCell::new(0));
    let salida = fusionar_lote(&GitCli, &repo, &repo, main.clone(), &miembros, &mundo);
    assert_eq!(salida.unwrap_err(), "database is locked");
    assert_eq!(remoto(&repo), main, "main does not move");
}
