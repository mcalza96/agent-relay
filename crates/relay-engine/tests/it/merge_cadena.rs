#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `merge_cadena::fusionar` over real git and a local bare remote; the gate,
//! the forge head and the veto are a fake `Mundo`.

use relay_engine_merge::merge_cadena::{fusionar, ChainError, Fin, Mundo, Paso, Puerta};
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

/// Repo with `main` on a bare remote, plus a PR head touching `f`.
fn nuevo() -> (tempfile::TempDir, PathBuf, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let repo = base.join("repo");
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
    std::fs::write(repo.join("f"), "pr\n").unwrap();
    git(&repo, "add f");
    git(&repo, "commit -q -m pr");
    let head = git(&repo, "rev-parse HEAD");
    git(&repo, "reset -q --hard main");
    (tmp, repo, main, head)
}

/// Pushes a commit writing `archivo` onto the remote main, as another merge would.
fn otro_merge(repo: &Path, archivo: &str) -> String {
    git(repo, "fetch -q origin main");
    git(repo, "checkout -q -B otro origin/main");
    std::fs::write(repo.join(archivo), "otro\n").unwrap();
    git(repo, &format!("add {archivo}"));
    git(repo, "commit -q -m otro");
    git(repo, "push -q origin otro:main");
    git(repo, "rev-parse HEAD")
}

/// Pushes an empty commit onto the remote main, as a merge with no content
/// change would: same tree, new sha.
fn otro_merge_vacio(repo: &Path) -> String {
    git(repo, "fetch -q origin main");
    git(repo, "checkout -q -B otro origin/main");
    git(repo, "commit -q --allow-empty -m otro");
    git(repo, "push -q origin otro:main");
    git(repo, "rev-parse HEAD")
}

#[derive(Default)]
struct Falso {
    puertas: RefCell<Vec<(String, String)>>,
    desdes: RefCell<Vec<Option<String>>>,
    rojo: Option<String>,
    tope: bool,
    head: Option<String>,
    veto: Option<String>,
    veto_tardio: bool,
    al_gate: Option<Box<dyn Fn()>>,
    publicado: RefCell<Vec<Value>>,
}

impl Mundo for Falso {
    fn puerta(&self, fusion: &str, base: &str, desde: Option<&str>) -> Puerta {
        self.puertas.borrow_mut().push((fusion.into(), base.into()));
        self.desdes.borrow_mut().push(desde.map(str::to_string));
        if let Some(f) = &self.al_gate {
            f();
        }
        match (&self.rojo, self.tope) {
            (_, true) => Puerta::Tope("tope".into()),
            (Some(t), _) => Puerta::Rojo(t.clone()),
            _ => Puerta::Verde,
        }
    }
    fn head_actual(&self) -> Option<String> {
        self.head.clone()
    }
    fn veto(&self) -> Option<String> {
        // A late veto only surfaces once a gate has run: it models a
        // return recorded while the suite was running.
        if self.veto_tardio && self.puertas.borrow().is_empty() {
            return None;
        }
        self.veto.clone()
    }
    fn publicar(&self, campos: Value) {
        self.publicado.borrow_mut().push(campos);
    }
}

fn correr(repo: &Path, head: &str, base: &str, m: &Falso) -> Result<Fin, ChainError> {
    let vista = VistaPr::default();
    let p = Paso {
        project: repo,
        gestion: repo,
        numero: 7,
        head,
        vista: &vista,
    };
    fusionar(&GitCli, &p, base.into(), m)
}

fn remoto(repo: &Path) -> String {
    git(repo, "ls-remote origin refs/heads/main")
        .split('\t')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn a_green_f_is_pushed_and_main_becomes_f() {
    let (_t, repo, main, head) = nuevo();
    let m = Falso::default();
    let Ok(Fin::Empujado(f)) = correr(&repo, &head, &main, &m) else {
        panic!()
    };
    assert_eq!(remoto(&repo), f);
    assert_eq!(m.puertas.borrow()[0], (f.clone(), main));
    assert_eq!(m.publicado.borrow().last().unwrap()["empujado"], f.as_str());
}

#[test]
fn a_red_or_a_timeout_never_pushes_and_the_red_names_the_test() {
    let (_t, repo, main, head) = nuevo();
    let rojo = Falso {
        rojo: Some("FAIL: test_x".into()),
        ..Falso::default()
    };
    assert_eq!(
        correr(&repo, &head, &main, &rojo),
        Ok(Fin::Rojo("FAIL: test_x".into()))
    );
    let tope = Falso {
        tope: true,
        ..Falso::default()
    };
    assert_eq!(
        correr(&repo, &head, &main, &tope),
        Ok(Fin::Tope("tope".into()))
    );
    assert_eq!(remoto(&repo), main);
}

#[test]
fn main_moving_during_the_gate_rebuilds_f_on_the_new_main() {
    let (_t, repo, main, head) = nuevo();
    let r = repo.clone();
    let hecho = RefCell::new(None);
    let m = Falso {
        al_gate: Some(Box::new(move || {
            if hecho.borrow().is_none() {
                *hecho.borrow_mut() = Some(otro_merge(&r, "g"));
            }
        })),
        ..Falso::default()
    };
    let Ok(Fin::Empujado(f)) = correr(&repo, &head, &main, &m) else {
        panic!()
    };
    let puertas = m.puertas.borrow();
    assert_eq!(puertas.len(), 2);
    assert_ne!(
        puertas[1].1, main,
        "the second F is built on the moved main"
    );
    assert_eq!(remoto(&repo), f);
    assert_eq!(
        *m.desdes.borrow(),
        vec![None, Some(main.clone())],
        "the F rebuilt after an outside advance runs only the selection since the green base"
    );
}

/// SUITE-UNA-VEZ: main moves with no content change during the gate, so the
/// rebuilt F lands on the same tree the suite already passed: the verdict is
/// reused and the suite runs once, not twice.
#[test]
fn a_rebuilt_f_on_the_same_tree_reuses_the_green_verdict() {
    let (_t, repo, main, head) = nuevo();
    let r = repo.clone();
    let base0 = main.clone();
    let hecho = RefCell::new(None);
    let m = Falso {
        al_gate: Some(Box::new(move || {
            if hecho.borrow().is_none() {
                let vacio = otro_merge_vacio(&r);
                assert_ne!(vacio, base0, "the empty push really moved main");
                *hecho.borrow_mut() = Some(vacio);
            }
        })),
        ..Falso::default()
    };
    let Ok(Fin::Empujado(f)) = correr(&repo, &head, &main, &m) else {
        panic!()
    };
    let puertas = m.puertas.borrow();
    assert_eq!(puertas.len(), 1, "one suite per tree: {puertas:?}");
    let primero = git(&repo, &format!("rev-parse {}^{{tree}}", puertas[0].0));
    let empujado = git(&repo, &format!("rev-parse {f}^{{tree}}"));
    assert_eq!(primero, empujado, "the pushed F keeps the gated tree");
    assert_eq!(remoto(&repo), f);
}

#[test]
fn a_head_changed_during_the_gate_is_refused_without_pushing() {
    let (_t, repo, main, head) = nuevo();
    let m = Falso {
        head: Some("otro".into()),
        ..Falso::default()
    };
    let e = correr(&repo, &head, &main, &m).unwrap_err();
    assert!(matches!(e, ChainError::Replaced(_)), "{e}");
    assert!(
        e.to_string().contains("repite registrar-pr; no se mergeó"),
        "{e}"
    );
    assert_eq!(remoto(&repo), main);
    assert!(
        m.puertas.borrow().is_empty(),
        "a head already replaced never gets a gate"
    );
}

#[test]
fn a_veto_before_the_push_is_refused_without_pushing() {
    let (_t, repo, main, head) = nuevo();
    let m = Falso {
        veto: Some(
            "fila G-1 retirada: pedido Devuelto por PO a las 2026-12-14T13:47:16Z".to_string(),
        ),
        veto_tardio: true,
        ..Falso::default()
    };
    let e = correr(&repo, &head, &main, &m).unwrap_err();
    assert!(matches!(e, ChainError::Replaced(_)), "{e}");
    assert!(e.to_string().contains("fila G-1 retirada"), "{e}");
    assert_eq!(remoto(&repo), main, "a veto never pushes");
    assert_eq!(m.puertas.borrow().len(), 1, "the gate already ran");
}

/// A row already vetoed when its turn starts never spends a gate: the
/// counting double records zero suite runs and nothing is pushed.
#[test]
fn a_veto_from_the_start_is_refused_without_a_gate() {
    let (_t, repo, main, head) = nuevo();
    let m = Falso {
        veto: Some(
            "fila G-1 retirada: pedido Devuelto por PO a las 2026-12-14T13:47:16Z".to_string(),
        ),
        ..Falso::default()
    };
    let e = correr(&repo, &head, &main, &m).unwrap_err();
    assert!(matches!(e, ChainError::Replaced(_)), "{e}");
    assert!(e.to_string().contains("fila G-1 retirada"), "{e}");
    assert!(
        m.puertas.borrow().is_empty(),
        "a vetoed row runs no gate: {:?}",
        m.puertas.borrow()
    );
    assert_eq!(remoto(&repo), main, "a veto never pushes");
}

/// Main rewritten during the gate no longer holds the base that passed: the
/// rebuilt F owes the full suite, not the selection since that base.
#[test]
fn a_rewritten_main_rebuilds_f_with_the_full_suite() {
    let (_t, repo, main, head) = nuevo();
    let retirada = otro_merge(&repo, "g");
    let r = repo.clone();
    let hecho = RefCell::new(false);
    let m = Falso {
        al_gate: Some(Box::new(move || {
            if !hecho.replace(true) {
                git(&r, &format!("push -q -f origin {main}:main"));
                otro_merge(&r, "h");
            }
        })),
        ..Falso::default()
    };
    let Ok(Fin::Empujado(f)) = correr(&repo, &head, &retirada, &m) else {
        panic!()
    };
    assert_eq!(remoto(&repo), f);
    let puertas = m.puertas.borrow();
    assert_eq!(puertas.len(), 2);
    assert_ne!(puertas[1].1, retirada);
    assert_eq!(*m.desdes.borrow(), vec![None, None]);
}

#[test]
fn a_clash_with_the_f_ahead_retries_on_main_and_a_clash_with_main_is_refused() {
    let (_t, repo, main, head) = nuevo();
    let adelante = otro_merge(&repo, "f"); // touches the PR's file
    git(&repo, &format!("push -q -f origin {main}:main"));
    let m = Falso::default();
    let Ok(Fin::Empujado(_)) = correr(&repo, &head, &adelante, &m) else {
        panic!()
    };
    assert_eq!(m.puertas.borrow()[0].1, main);
    let (_t2, repo2, _, head2) = nuevo();
    let choca = otro_merge(&repo2, "f");
    let m2 = Falso::default();
    let Ok(Fin::Conflicto(e)) = correr(&repo2, &head2, &choca, &m2) else {
        panic!()
    };
    assert!(e.contains("conflictos de texto"), "{e}");
    assert!(m2.puertas.borrow().is_empty(), "no gate on a real conflict");
}
