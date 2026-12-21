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
    buzon: String,
    encolado: RefCell<bool>,
    candados: RefCell<Option<String>>,
}

impl FalsoMundo {
    fn verde() -> Self {
        Self {
            pr: Ok(pr(&format!("{PO}/fix"), "")),
            numstat: Ok(String::new()),
            base: None,
            diff: None,
            definidos: Vec::new(),
            buzon: PO.to_string(),
            encolado: RefCell::new(false),
            candados: RefCell::new(None),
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
    fn encolar(
        &self,
        _proyecto: &Path,
        _inbox: &Path,
        _numero: u64,
        _head: &str,
        candados: Option<&str>,
    ) -> Result<String, String> {
        *self.encolado.borrow_mut() = true;
        *self.candados.borrow_mut() = candados.map(str::to_string);
        Ok("merge-7".to_string())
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
fn la_ventana_abierta_encola_y_lo_reporta() {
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
    assert!(*mundo.encolado.borrow());
    let reporte = tmp
        .path()
        .join("buzon")
        .join("observabilidad")
        .join("AWAY.md");
    let texto = std::fs::read_to_string(&reporte).expect("reporte");
    assert!(
        texto.contains("#7 PO-1/fix 0123456789ab: queued by the PO while away as gate row merge-7")
    );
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
    assert!(!*mundo.encolado.borrow());
}

#[test]
fn borrado_sin_reemplazo_no_encola() {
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
    assert!(!*mundo.encolado.borrow());
}

/// #2250 (2026-12-21): the merge checked every removed assert against its
/// `Replacement:`, queued the row, and the drainer refused it for a missing
/// `candados_ok`. The checked replacements travel as the authorization.
#[test]
fn borrado_con_reemplazo_encola_con_la_autorizacion() {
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
        pr: Ok(pr(
            &format!("{PO}/fix"),
            "fix\nReplacement: tests/nuevo.py::test_nuevo\n",
        )),
        base: Some("base".to_string()),
        diff: Some(diff.to_string()),
        definidos: vec!["tests/nuevo.py::test_nuevo".to_string()],
        ..FalsoMundo::verde()
    };
    assert_eq!(merge_con(&mundo, &inbox, 7, &proyecto), 0);
    assert!(*mundo.encolado.borrow());
    let candados = mundo.candados.borrow().clone().expect("autorización");
    assert!(
        candados.contains("tests/nuevo.py::test_nuevo"),
        "{candados}"
    );
    // Without removed asserts nothing is authorized.
    let limpio = FalsoMundo::verde();
    assert_eq!(merge_con(&limpio, &inbox, 7, &proyecto), 0);
    assert!(limpio.candados.borrow().is_none());
}
