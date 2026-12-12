#![forbid(unsafe_code)]

//! Metrics tests (RUST-82): the parity snapshot of the Python report plus the
//! per-measure cases of the deleted `test_metricas.py`.

use relay_git::arbol::FalsoGit;
use relay_observe::metricas::{escribir, fecha::Ts, medir, Gh, Informe, Medida};
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

const ALTAS: &str = "log --since=2026-08-25T21:00:00-03:00 --format=%cI|%s --grep=status.py alta";
const MERGES: &str = "log --merges --since=2026-11-23T21:00:00-03:00 --format=%H|%cI|%s";
const CAMBIOS: &str = "log --since=2026-11-23T21:00:00-03:00 --format=%cI|%s";

struct FakeGh {
    salida: Option<String>,
    llamadas: Cell<usize>,
}

impl Gh for FakeGh {
    fn releases(&self) -> Option<String> {
        self.llamadas.set(self.llamadas.get() + 1);
        self.salida.clone()
    }
}

fn gh(salida: Option<&str>) -> FakeGh {
    FakeGh {
        salida: salida.map(str::to_string),
        llamadas: Cell::new(0),
    }
}

fn fixed_ts() -> Ts {
    Ts::parse("2026-11-30T21:00:00-03:00").unwrap()
}

/// Fixture dirs whose real names (`.sesiones/`, `reports/`) are gitignored, so
/// they are committed under these names and renamed when copied.
fn nombre_real(n: std::ffi::OsString) -> std::ffi::OsString {
    match n.to_str() {
        Some("sesiones") => ".sesiones".into(),
        Some("informes") => "reports".into(),
        _ => n,
    }
}

fn copiar(origen: &Path, destino: &Path) {
    fs::create_dir_all(destino).unwrap();
    for e in fs::read_dir(origen).unwrap().flatten() {
        let a = destino.join(nombre_real(e.file_name()));
        if e.path().is_dir() {
            copiar(&e.path(), &a);
        } else {
            fs::copy(e.path(), a).unwrap();
        }
    }
}

/// A management tree in a tempdir plus the repo next to it.
struct Esc {
    raiz: tempfile::TempDir,
    git: FalsoGit,
}

impl Esc {
    fn vacio() -> Esc {
        let raiz = tempfile::tempdir().unwrap();
        let r = raiz.path().canonicalize().unwrap();
        fs::create_dir_all(r.join("gestion/inbox/.lanzar")).unwrap();
        fs::create_dir_all(r.join("gestion/.sesiones")).unwrap();
        fs::create_dir_all(r.join("gestion/.git")).unwrap();
        fs::create_dir_all(r.join("agent-relay/.git")).unwrap();
        Esc {
            raiz,
            git: FalsoGit::default(),
        }
    }

    fn gestion(&self) -> PathBuf {
        self.raiz.path().canonicalize().unwrap().join("gestion")
    }

    fn escribe(&self, rel: &str, texto: &str) {
        let p = self.gestion().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut previo = fs::read_to_string(&p).unwrap_or_default();
        previo.push_str(texto);
        previo.push('\n');
        fs::write(p, previo).unwrap();
    }

    /// Seeds one gate event (the row shape the old book file carried).
    fn gate(&self, texto: &str) {
        let fila: serde_json::Value = serde_json::from_str(texto).unwrap();
        relay_log::gate::record_at(&self.gestion(), &fila).unwrap();
    }

    fn git(mut self, args: &str, salida: &str) -> Esc {
        self.git = self.git.con(args, Ok(salida));
        self
    }

    fn informe(&self, dias: i64, g: &FakeGh) -> Informe {
        medir(&self.gestion(), dias, fixed_ts(), &self.git, g, None)
    }

    fn medida(&self, prefijo: &str, g: &FakeGh) -> Medida {
        let i = self.informe(7, g);
        i.medidas
            .into_iter()
            .find(|m| m.nombre.starts_with(prefijo))
            .unwrap()
    }
}

const PR10: &str =
    "m1|2026-11-30T12:00:00-03:00|Merge pull request #10 from mcalza96/dev/T1--PM-x--1";

#[test]
fn parity_snapshot_matches_the_python_report() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/metricas");
    let esc = Esc::vacio();
    copiar(&fixtures.join("gestion"), &esc.gestion());
    // The fixture still carries the legacy book file; the native reader
    // takes gate rows from events, so seed them (the file is ignored).
    let legacy = esc.gestion().join(".sesiones/gates.jsonl");
    if let Ok(texto) = fs::read_to_string(&legacy) {
        for linea in texto.lines().filter(|l| !l.trim().is_empty()) {
            // Broken lines never guess a verdict: the old reader skipped
            // them, and the events simply do not carry them.
            if serde_json::from_str::<serde_json::Value>(linea).is_ok() {
                esc.gate(linea);
            }
        }
    }
    let guion: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixtures.join("git.json")).unwrap()).unwrap();
    let mut git = FalsoGit::default();
    for (k, v) in guion.as_object().unwrap() {
        git = git.con(k, Ok(v.as_str().unwrap()));
    }
    let skill = esc.gestion().parent().unwrap().join("skill/0123456789ab");
    fs::create_dir_all(&skill).unwrap();
    let releases = fs::read_to_string(fixtures.join("gh.json")).unwrap();
    let informe = medir(
        &esc.gestion(),
        7,
        fixed_ts(),
        &git,
        &gh(Some(releases.trim())),
        skill.parent(),
    );
    let tmp = esc.gestion().parent().unwrap().display().to_string();
    insta::assert_snapshot!(
        "parity_python_report",
        informe.markdown().replace(&tmp, "<TMP>")
    );
}

#[test]
fn m1_lead_time_with_four_legs() {
    let esc = Esc::vacio()
        .git(ALTAS, "2026-11-30T09:00:00-03:00|status.py alta T1")
        .git(MERGES, PR10)
        .git(CAMBIOS, "");
    esc.escribe(
        "inbox/.lanzar/T1.delivery",
        r#"{"ticket":"T1","pr":10,"created":"2026-11-30 10:00 -0300","commit":"c1","revision":{"veredicto":"ok","fecha":"2026-11-30T11:30:00-03:00"}}"#,
    );
    let esc = esc.git(
        "log --no-walk --format=%H|%cI c1",
        "c1|2026-11-30T11:00:00-03:00",
    );
    let m = esc.medida("1.", &gh(None));
    assert!(
        m.valor.starts_with("p50 3.00 h · p90 3.00 h · n=1"),
        "{}",
        m.valor
    );
    for t in [
        "alta→lanzamiento p50 1.00",
        "lanzamiento→entrega p50 1.00",
        "entrega→firma p50 0.50",
        "firma→merge p50 0.50",
    ] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
    assert!(m.denominador.contains("n=1 de 1"));
}

#[test]
fn m1_without_alta_says_sin_dato() {
    let esc = Esc::vacio().git(MERGES, PR10);
    let m = esc.medida("1.", &gh(None));
    assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
    assert!(m.valor.contains("sin alta en 1 tickets"));
}

#[test]
fn m2_first_time_yield_causes_and_report_rounds() {
    let merges = format!(
        "{PR10}\nm2|2026-11-30T12:30:00-03:00|Merge pull request #11 from mcalza96/dev/T2--PM-x--1"
    );
    let esc = Esc::vacio().git(MERGES, &merges);
    for (t, n, veredicto, motivo) in [
        ("T1", 10, "ok", ""),
        ("T2", 11, "Devuelve", "PREFIRMA-MECANICA x"),
    ] {
        esc.escribe(
            &format!("inbox/.lanzar/{t}.delivery"),
            &format!(
                r#"{{"ticket":"{t}","pr":{n},"created":"2026-11-30T10:00:00-03:00","revision":{{"veredicto":"{veredicto}","motivo":"{motivo}"}}}}"#
            ),
        );
    }
    esc.escribe("epic-x/reports/T2-R2.md", "ronda 2");
    esc.escribe("epic-x/reports/T2-R03x.md", "no es ronda");
    let m = esc.medida("2.", &gh(None));
    for t in ["50.0 % (1/2)", "PREFIRMA-MECANICA=1", "T1=1", "T2=2"] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
}

#[test]
fn m3_reds_group_by_pr_and_head_and_ignore_other_stages() {
    let esc = Esc::vacio();
    for fila in [
        r#"{"inicio":"2026-11-30T11:00:00-03:00","pr":10,"head":"aaa","etapa":"mergear","resultado":"rojo"}"#,
        r#"{"inicio":"2026-11-30T11:01:00-03:00","pr":10,"head":"aaa","etapa":"rojo-sin-fix","resultado":"rojo"}"#,
        r#"{"inicio":"2026-11-30T11:02:00-03:00","pr":11,"head":"bbb","etapa":"mergear","resultado":"ok"}"#,
        r#"{"inicio":"2026-11-30T11:03:00-03:00","pr":12,"head":"ccc","etapa":"mergear-total","resultado":"rojo"}"#,
        r#"{"inicio":"2026-11-30T11:10:00-03:00","pr":null,"head":"ddd","etapa":"mergear","resultado":"rojo"}"#,
    ] {
        esc.gate(fila);
    }
    let m = esc.medida("3.", &gh(None));
    assert!(m.valor.contains("rojos por PR 66.7 % (2/3)"), "{}", m.valor);
    assert!(m.denominador.contains("PRs con gate de merge"));
}

#[test]
fn m3_change_failure_is_one_merge_and_recovery_is_measured() {
    let esc = Esc::vacio()
        .git(MERGES, PR10)
        .git(CAMBIOS, "2026-11-30T13:00:00-03:00|Revert T1 por main rojo");
    esc.gate(r#"{"inicio":"2026-11-30T13:00:00-03:00","pr":10,"head":"a","etapa":"main-post-merge","resultado":"rojo"}"#);
    esc.gate(r#"{"inicio":"2026-11-30T14:00:00-03:00","pr":10,"head":"a","etapa":"main-post-merge","resultado":"ok"}"#);
    let m = esc.medida("3.", &gh(None));
    assert!(
        m.valor.contains("fallas de cambio 100.0 % (1/1)"),
        "{}",
        m.valor
    );
    assert!(m.valor.contains("recuperación 1.00 h"), "{}", m.valor);
}

#[test]
fn m4_cost_is_sin_dato_by_dependency() {
    let m = Esc::vacio().medida("4.", &gh(None));
    assert!(m.valor.starts_with("sin dato:") && m.valor.contains("TOKENS-SIN-HUECO"));
    assert!(m.valor.contains("se agrega cuando ese ticket mergee"));
}

#[test]
fn m5_two_levels_and_gh_failure_is_sin_dato() {
    let esc = Esc::vacio()
        .git(MERGES, PR10)
        .git("rev-parse HEAD", "0123456789abcdef");
    let skill = esc.gestion().parent().unwrap().join("skill/0123456789ab");
    fs::create_dir_all(&skill).unwrap();
    let g = gh(Some(""));
    let i = medir(&esc.gestion(), 7, fixed_ts(), &esc.git, &g, skill.parent());
    let filas: Vec<_> = i
        .medidas
        .iter()
        .filter(|m| m.nombre.starts_with('5'))
        .collect();
    assert_eq!(filas.len(), 2);
    assert!(filas[0].valor.contains("skill local en head: sí"));
    assert!(filas[0].denominador.contains("n=8"));
    assert!(filas[1]
        .valor
        .starts_with("0 releases: sin despliegue externo"));
    assert!(!filas[0].valor.contains("releases"));
    assert_eq!(g.llamadas.get(), 1, "one read-only call to gh");
    let externo = esc.medida("5b", &gh(None));
    assert!(externo.valor.starts_with("sin dato: releases externas"));
}

#[test]
fn no_sources_estimates_nothing() {
    let esc = Esc::vacio();
    let i = esc.informe(7, &gh(Some("")));
    assert!(!i.medidas.is_empty());
    for m in &i.medidas {
        if m.nombre.starts_with("5b") {
            assert!(
                m.valor.contains("0 releases: sin despliegue externo"),
                "{}",
                m.valor
            );
        } else {
            assert!(m.valor.contains("sin dato:"), "{}: {}", m.nombre, m.valor);
        }
    }
}

#[test]
fn m6_decisions_by_message_date_with_broadcast_counted_once() {
    let esc = Esc::vacio();
    let fila = |clase: &str, dia: &str| {
        format!("| M-1 | PM | {dia} 10:00 -0300 | [{clase}] aviso | unread |")
    };
    esc.escribe("inbox/PM-a.md", &fila("al-dueño", "2026-11-30"));
    esc.escribe("inbox/PM-b.md", &fila("al-dueño", "2026-11-30"));
    esc.escribe("inbox/PM-a.md", &fila("decisión-dueño", "2026-11-29"));
    esc.escribe("inbox/PM-a.md", &fila("al-dueño", "2026-11-20"));
    let m = esc.medida("6.", &gh(None));
    assert!(m.valor.contains("a dueño 0.12/día"), "{}", m.valor);
    assert!(m.valor.contains("decisión dueño 0.12/día"));
    assert!(m.valor.contains("'al-dueño': 1"));
    assert!(!m.valor.contains("2026-11-20"));
}

#[test]
fn one_window_cuts_every_measure() {
    let merges = format!(
        "{PR10}\nm9|2026-11-20T12:00:00-03:00|Merge pull request #9 from mcalza96/dev/FUERA--PM-x--1"
    );
    let esc = Esc::vacio().git(MERGES, &merges);
    let g = gh(None);
    let largo = esc.informe(7, &g);
    let corto = esc.informe(1, &g);
    assert!(largo.medidas.iter().all(|m| m.desde == "2026-11-23"));
    assert!(corto.medidas.iter().all(|m| m.desde == "2026-11-29"));
    assert!(corto.medidas.iter().all(|m| !m.valor.contains("FUERA")));
}

#[test]
fn only_writes_the_report_under_observabilidad() {
    let esc = Esc::vacio().git(MERGES, PR10);
    let antes = lista(esc.raiz.path());
    let informe = esc.informe(7, &gh(None));
    let ruta = escribir(&informe).unwrap();
    let nuevos: Vec<_> = lista(esc.raiz.path())
        .into_iter()
        .filter(|p| !antes.contains(p))
        .collect();
    assert_eq!(nuevos.len(), 1, "{nuevos:?}");
    assert!(nuevos[0].contains("gestion/observabilidad/METRICAS-2026-11-30.md"));
    let texto = fs::read_to_string(ruta).unwrap();
    for t in [
        "Comando: `relay metricas",
        "Ventana:",
        "sin dato: tokens y US$/PR",
    ] {
        assert!(texto.contains(t), "{t}");
    }
    assert_eq!(informe.json()["medidas"].as_array().unwrap().len(), 7);
}

fn lista(dir: &Path) -> Vec<String> {
    let mut v = Vec::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            v.extend(lista(&p));
        } else {
            v.push(p.display().to_string());
        }
    }
    v
}
