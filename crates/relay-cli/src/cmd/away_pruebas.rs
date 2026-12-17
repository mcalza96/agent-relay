//! Parity tests for `relay away`: every refusal, the happy
//! path of `merge` and the window cycle, all with a scripted [`Mundo`] and a
//! fixed clock. No `gh`, `git`, gate or network here.

use super::*;
use std::cell::RefCell;

const PO: &str = "PO-1";
const RELOJ: Reloj = Reloj {
    epoch: 1_765_226_400,
    offset: -10_800,
};

fn pr(rama: &str, cuerpo: &str) -> Pr {
    Pr {
        rama: rama.to_string(),
        head: "0123456789abcdef0123456789abcdef01234567".to_string(),
        cuerpo: cuerpo.to_string(),
    }
}

struct FalsoMundo {
    pr: Result<Pr, String>,
    numstat: Result<String, String>,
    base: Option<String>,
    diff: Option<String>,
    definidos: Vec<String>,
    entrega: Result<(), String>,
    skill: Option<String>,
    buzon: String,
    fusionado: RefCell<bool>,
    /// Set to run the real checkout sync against that repo; `None` scripts it.
    checkout: Option<std::path::PathBuf>,
}

impl FalsoMundo {
    fn verde() -> Self {
        Self {
            pr: Ok(pr(&format!("{PO}/fix"), "")),
            numstat: Ok(String::new()),
            base: None,
            diff: None,
            definidos: Vec::new(),
            entrega: Ok(()),
            skill: Some("abc123".to_string()),
            buzon: PO.to_string(),
            fusionado: RefCell::new(false),
            checkout: None,
        }
    }
}

impl Mundo for FalsoMundo {
    fn ver_pr(&self, _proyecto: &Path, _numero: u64) -> Result<Pr, String> {
        self.pr.clone()
    }
    fn traer(&self, _proyecto: &Path, _rama: &str) -> Result<(), String> {
        Ok(())
    }
    fn numstat(&self, _proyecto: &Path, _head: &str) -> Result<String, String> {
        self.numstat.clone()
    }
    fn base(&self, _proyecto: &Path) -> Option<String> {
        self.base.clone()
    }
    fn diff(&self, _proyecto: &Path, _base: &str, _head: &str) -> Option<String> {
        self.diff.clone()
    }
    fn definido(&self, _proyecto: &Path, _head: &str, ruta: &str, ultimo: &str) -> bool {
        self.definidos.contains(&format!("{ruta}::{ultimo}"))
    }
    fn entrega(
        &self,
        _proyecto: &Path,
        _gestion: &Path,
        _head: &str,
        _pr: u64,
    ) -> Result<(), String> {
        self.entrega.clone()
    }
    fn fusionar(&self, _proyecto: &Path, _numero: u64, _head: &str) -> Result<(), String> {
        *self.fusionado.borrow_mut() = true;
        Ok(())
    }
    fn skill(&self, _inbox: &Path) -> String {
        self.skill
            .clone()
            .unwrap_or_else(|| "not advanced".to_string())
    }
    fn sincronizar(&self, proyecto: &Path) -> Result<String, String> {
        if self.checkout.is_some() {
            MundoReal.sincronizar(proyecto)
        } else {
            Ok("checkout principal al día".to_string())
        }
    }
    fn po_mailbox(&self, _proyecto: &Path) -> String {
        PO.to_string()
    }
    fn buzon(&self) -> String {
        self.buzon.clone()
    }
    fn reloj(&self) -> Reloj {
        RELOJ
    }
}

#[allow(clippy::too_many_arguments)]
fn niega(
    ventana: bool,
    po: Option<&str>,
    buzon: &str,
    rama: &str,
    cuerpo: &str,
    borrados: usize,
    existe: &dyn Fn(&str) -> bool,
    red: (i64, i64),
) -> Option<String> {
    refusal(
        ventana.then_some(RELOJ.epoch + 3600),
        po,
        buzon,
        rama,
        cuerpo,
        borrados,
        existe,
        red,
    )
}

#[test]
fn ventana_cerrada_gana_a_todo() {
    assert_eq!(
        niega(
            false,
            Some(PO),
            PO,
            &format!("{PO}/fix"),
            "",
            0,
            &|_| true,
            (0, 0)
        ),
        Some("away window closed: the owner merges".to_string())
    );
}

#[test]
fn solo_el_po_fusiona() {
    assert_eq!(
        niega(
            true,
            Some(PO),
            "PM-1",
            &format!("{PO}/fix"),
            "",
            0,
            &|_| true,
            (0, 0)
        ),
        Some(format!(
            "only the PO ({PO}) merges while away; this session is PM-1"
        ))
    );
    assert_eq!(
        niega(
            true,
            None,
            "",
            &format!("{PO}/fix"),
            "",
            0,
            &|_| true,
            (0, 0)
        ),
        Some("only the PO (no PO) merges while away; this session is no mailbox".to_string())
    );
}

#[test]
fn rama_fuera_de_po() {
    assert_eq!(
        niega(true, Some(PO), PO, "main", "", 0, &|_| true, (0, 0)),
        Some(format!("branch is not {PO}/*"))
    );
}

#[test]
fn neto_anade_python() {
    assert_eq!(
        niega(
            true,
            Some(PO),
            PO,
            &format!("{PO}/fix"),
            "",
            0,
            &|_| true,
            (3, 0)
        ),
        Some("adds Python (code 3, tests 0)".to_string())
    );
    assert_eq!(
        niega(
            true,
            Some(PO),
            PO,
            &format!("{PO}/fix"),
            "",
            0,
            &|_| true,
            (0, 2)
        ),
        Some("adds Python (code 0, tests 2)".to_string())
    );
    assert_eq!(
        niega(
            true,
            Some(PO),
            PO,
            &format!("{PO}/fix"),
            "",
            0,
            &|_| true,
            (-5, 9)
        ),
        None
    );
}

#[test]
fn borrados_sin_reemplazo() {
    assert_eq!(
        niega(
            true,
            Some(PO),
            PO,
            &format!("{PO}/fix"),
            "",
            2,
            &|_| true,
            (0, 0)
        ),
        Some("removes 2 assert(s) without replacement (add «Replacement: path::test»)".to_string())
    );
}

#[test]
fn reemplazo_ausente_en_head() {
    let cuerpo = "fixes it\nReplacement: crates/x.rs::test_viejo\n";
    assert_eq!(
        niega(
            true,
            Some(PO),
            PO,
            &format!("{PO}/fix"),
            cuerpo,
            1,
            &|_| false,
            (0, 0)
        ),
        Some("replacement not found at head: crates/x.rs::test_viejo".to_string())
    );
    assert_eq!(
        niega(
            true,
            Some(PO),
            PO,
            &format!("{PO}/fix"),
            cuerpo,
            1,
            &|r| r == "crates/x.rs::test_viejo",
            (0, 0)
        ),
        None
    );
}

#[test]
fn reemplazos_lee_marcas() {
    let cuerpo =
        "Replacement: crates/a.rs::test_uno\nReemplazo: crates/b.rs::test_dos\nReplacement: roto\n";
    assert_eq!(
        reemplazos(cuerpo),
        vec![
            "crates/a.rs::test_uno".to_string(),
            "crates/b.rs::test_dos".to_string()
        ]
    );
}

#[test]
fn parte_ref_da_palabra_del_grep() {
    assert_eq!(
        parte_ref("crates/a.rs::test_uno"),
        ("crates/a.rs".to_string(), "test_uno".to_string())
    );
    assert_eq!(
        parte_ref("modulo::Clase.metodo"),
        ("modulo".to_string(), "metodo".to_string())
    );
}

#[test]
fn red_neto_reparte_codigo_y_pruebas() {
    let numstat = "5\t3\tcodigo.py\n2\t0\ttests/prueba.py\n1\t1\tbinario.py\n-\t-\tquien.py\n";
    assert_eq!(red_neto(numstat), (2, 2));
}

#[test]
fn iso_ida_y_vuelta_con_desfase() {
    let (epoch, offset) = parse_iso("2026-12-08T23:45:00-03:00").expect("parse");
    assert_eq!(offset, -10_800);
    assert_eq!(iso_de(epoch, offset), "2026-12-08T23:45:00-03:00");
    assert_eq!(muestra(epoch, offset), "2026-12-08 23:45");
}

#[test]
fn ventana_rueda_al_dia_siguiente() {
    let (base, offset) = parse_iso("2026-12-08T23:00:00-03:00").expect("parse");
    let reloj = Reloj {
        epoch: base,
        offset,
    };
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().join("buzon").join("PO-1.md");
    std::fs::create_dir_all(inbox.parent().expect("padre")).expect("mkdir");
    std::fs::write(&inbox, "hola\n").expect("inbox");
    let inbox = inbox.to_string_lossy().into_owned();
    assert_eq!(
        abrir_ventana(&inbox, "06:00", &reloj).expect("abre"),
        "2026-12-09 06:00"
    );
    assert_eq!(
        abrir_ventana(&inbox, "23:30", &reloj).expect("abre"),
        "2026-12-08 23:30"
    );
}

#[test]
fn ventana_abre_y_cierra() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().join("buzon").join("PO-1.md");
    std::fs::create_dir_all(inbox.parent().expect("padre")).expect("mkdir");
    std::fs::write(&inbox, "hola\n").expect("inbox");
    let inbox = inbox.to_string_lossy().into_owned();
    assert!(ventana_hasta(&inbox, RELOJ.epoch).is_none());
    let fin = abrir_ventana(&inbox, "06:00", &RELOJ).expect("abre");
    assert_eq!(fin, "2025-12-09 06:00");
    assert!(ventana_hasta(&inbox, RELOJ.epoch).is_some());
    assert!(ventana_hasta(&inbox, RELOJ.epoch + 100_000).is_none());
    assert!(abrir_ventana(&inbox, "25:00", &RELOJ).is_err());
}

#[test]
fn fusion_feliz_escribe_el_reporte() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let proyecto = tmp.path().join("proyecto");
    let inbox = tmp.path().join("buzon").join("PO-1.md");
    std::fs::create_dir_all(inbox.parent().expect("padre")).expect("mkdir");
    std::fs::write(&inbox, "hola\n").expect("inbox");
    let inbox = inbox.to_string_lossy().into_owned();
    abrir_ventana(&inbox, "06:00", &RELOJ).expect("abre");
    let mundo = FalsoMundo::verde();
    let codigo = merge_con(&mundo, &inbox, 7, &proyecto);
    assert_eq!(codigo, 0);
    assert!(*mundo.fusionado.borrow());
    let reporte = tmp
        .path()
        .join("buzon")
        .join("observabilidad")
        .join("AWAY.md");
    let texto = std::fs::read_to_string(&reporte).expect("reporte");
    assert!(texto.contains("#7 PO-1/fix 0123456789ab: merged by the PO while away"));
}

fn git(repo: &Path, args: &[&str]) {
    std::fs::create_dir_all(repo).expect("mkdir");
    let salida = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        salida.status.success(),
        "{}",
        String::from_utf8_lossy(&salida.stderr)
    );
}

fn cabeza(repo: &Path, rev: &str) -> String {
    relay_core::testkit::git::commit(repo, rev).expect("rev-parse")
}

/// A checkout one commit behind its origin: `(tempdir, checkout, origin/main)`.
fn checkout_atrasado() -> (tempfile::TempDir, std::path::PathBuf, String) {
    let base = tempfile::tempdir().expect("tempdir");
    let origin = base.path().join("origin");
    let seed = base.path().join("seed");
    let checkout = base.path().join("checkout");
    git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    relay_core::testkit::git::init(&seed, "f.txt", "one\n").expect("init");
    git(
        &seed,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    git(&seed, &["push", "-q", "origin", "main"]);
    git(
        base.path(),
        &[
            "clone",
            "-q",
            &origin.to_string_lossy(),
            &checkout.to_string_lossy(),
        ],
    );
    relay_core::testkit::git::cometer(&seed, "f.txt", "one\ntwo\n", "second").expect("cometer");
    git(&seed, &["push", "-q", "origin", "main"]);
    git(&checkout, &["fetch", "-q", "origin"]);
    let remoto = cabeza(&checkout, "origin/main");
    (base, checkout, remoto)
}

fn inbox_abierto() -> (tempfile::TempDir, String) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().join("buzon").join("PO-1.md");
    std::fs::create_dir_all(inbox.parent().expect("padre")).expect("mkdir");
    std::fs::write(&inbox, "hola\n").expect("inbox");
    let inbox = inbox.to_string_lossy().into_owned();
    abrir_ventana(&inbox, "06:00", &RELOJ).expect("abre");
    (tmp, inbox)
}

fn reporte_away(tmp: &Path) -> String {
    std::fs::read_to_string(tmp.join("buzon").join("observabilidad").join("AWAY.md"))
        .expect("reporte")
}

/// A direct away merge leaves the shared checkout at the new `origin/main`.
#[test]
fn fusion_feliz_sincroniza_el_checkout() {
    let (_base, checkout, remoto) = checkout_atrasado();
    let (_tmp, inbox) = inbox_abierto();
    let mundo = FalsoMundo {
        checkout: Some(checkout.clone()),
        ..FalsoMundo::verde()
    };
    assert_eq!(merge_con(&mundo, &inbox, 7, &checkout), 0);
    assert_eq!(cabeza(&checkout, "HEAD"), remoto, "checkout al día");
    assert!(
        reporte_away(Path::new(&inbox).parent().unwrap().parent().unwrap())
            .contains("checkout principal avanzó"),
        "el reporte lo informa"
    );
}

/// Tracked changes: the checkout stays exactly where it was, informed.
#[test]
fn checkout_con_cambios_se_conserva_y_se_informa() {
    let (_base, checkout, _remoto) = checkout_atrasado();
    let antes = cabeza(&checkout, "HEAD");
    std::fs::write(checkout.join("f.txt"), "edición local\n").expect("dirty");
    let (_tmp, inbox) = inbox_abierto();
    let mundo = FalsoMundo {
        checkout: Some(checkout.clone()),
        ..FalsoMundo::verde()
    };
    assert_eq!(merge_con(&mundo, &inbox, 7, &checkout), 0);
    assert_eq!(cabeza(&checkout, "HEAD"), antes, "no se toca");
    let texto = reporte_away(Path::new(&inbox).parent().unwrap().parent().unwrap());
    assert!(
        texto.contains("sin sincronizar") && texto.contains("cambios rastreados"),
        "{texto}"
    );
}

#[test]
fn puerta_roja_no_fusiona() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let proyecto = tmp.path().join("proyecto");
    let inbox = tmp.path().join("buzon").join("PO-1.md");
    std::fs::create_dir_all(inbox.parent().expect("padre")).expect("mkdir");
    std::fs::write(&inbox, "hola\n").expect("inbox");
    let inbox = inbox.to_string_lossy().into_owned();
    abrir_ventana(&inbox, "06:00", &RELOJ).expect("abre");
    let mundo = FalsoMundo {
        entrega: Err("1 failure".to_string()),
        ..FalsoMundo::verde()
    };
    assert_eq!(merge_con(&mundo, &inbox, 7, &proyecto), 1);
    assert!(!*mundo.fusionado.borrow());
}

#[test]
fn ventana_cerrada_no_mira_la_red() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let proyecto = tmp.path().join("proyecto");
    let inbox = tmp.path().join("buzon").join("PO-1.md");
    std::fs::create_dir_all(inbox.parent().expect("padre")).expect("mkdir");
    let inbox = inbox.to_string_lossy().into_owned();
    let mundo = FalsoMundo::verde();
    assert_eq!(merge_con(&mundo, &inbox, 7, &proyecto), 1);
    assert!(!*mundo.fusionado.borrow());
}

#[test]
fn borrado_sin_reemplazo_no_fusiona() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let proyecto = tmp.path().join("proyecto");
    let inbox = tmp.path().join("buzon").join("PO-1.md");
    std::fs::create_dir_all(inbox.parent().expect("padre")).expect("mkdir");
    std::fs::write(&inbox, "hola\n").expect("inbox");
    let inbox = inbox.to_string_lossy().into_owned();
    abrir_ventana(&inbox, "06:00", &RELOJ).expect("abre");
    let diff =
        "diff --git a/tests/fallo.py b/tests/fallo.py\n@@ -1,2 +1,1 @@\n-assert roto\n pass\n";
    let mundo = FalsoMundo {
        base: Some("base".to_string()),
        diff: Some(diff.to_string()),
        ..FalsoMundo::verde()
    };
    assert_eq!(merge_con(&mundo, &inbox, 7, &proyecto), 1);
    assert!(!*mundo.fusionado.borrow());
}
