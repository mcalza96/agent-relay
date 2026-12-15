#![forbid(unsafe_code)]

//! Metrics tests (RUST-82): the parity snapshot of the Python report plus the
//! per-measure cases of the deleted `test_metricas.py`.

use relay_git::arbol::FalsoGit;
use relay_observe::metricas::despliegue::LectorTokens;
use relay_observe::metricas::{escribir, fecha::Ts, medir, Gh, Informe, Medida};
use relay_observe::observar::tokens::{FilaMensaje, Puerto, ResumenTurnos, Totales};
use std::cell::Cell;
use std::collections::HashMap;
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

/// El dir de máquina que las medidas de línea leen: cada test apunta
/// `AGENT_RELAY_DIR` a un dir propio y vacío bajo un candado global, para
/// que el `tiempos.jsonl` real (y el de otros tests) nunca contamine.
static MAQUINA: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn aislar_maquina(dir: &Path) -> std::sync::MutexGuard<'static, ()> {
    // Un snapshot pendiente de actualizar no puede envenenar a los demás.
    let candado = MAQUINA.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("AGENT_RELAY_DIR", dir);
    candado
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

    /// Seeds typed cycle events in a fixture `eventos.db`: each row is
    /// `(request, kind, ts, reason)`, stored with the typed payload shape
    /// `registrar` writes (`datos.<kind>.{motivo,en}`). The timestamp text
    /// is stored verbatim, so a row can carry either stored shape.
    fn seed_typed_events(&self, rows: &[(&str, &str, &str, Option<&str>)]) {
        let db = self.gestion().join("inbox/.relay/eventos.db");
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let base = relay_log::conectar(&db).unwrap();
        let esc = |s: &str| s.replace('\'', "''");
        for (i, (request, kind, ts, reason)) in rows.iter().enumerate() {
            let motivo = reason.map_or(String::new(), |r| format!(",\"motivo\":\"{}\"", esc(r)));
            let datos = format!(
                "{{\"{kind}\":{{\"pedido\":\"{}\"{motivo},\"actor\":\"fixture\",\"en\":\"{}\"}}}}",
                esc(request),
                esc(ts)
            );
            base.execute(
                &format!(
                    "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen) \
                     VALUES('{}', 'I-1', '{}', '{}', 'fixture', '{}', 'fixture-{i}')",
                    esc(request),
                    esc(kind),
                    esc(&datos),
                    esc(ts)
                ),
                [],
            )
            .unwrap();
        }
    }

    fn git(mut self, args: &str, salida: &str) -> Esc {
        self.git = self.git.con(args, Ok(salida));
        self
    }

    fn informe(&self, dias: i64, g: &FakeGh) -> Informe {
        let m = self.maquina_dir();
        fs::create_dir_all(&m).unwrap();
        let _candado = aislar_maquina(&m);
        medir(&self.gestion(), dias, fixed_ts(), &self.git, g, None, None)
    }

    fn informe_con_lector(&self, dias: i64, g: &FakeGh, lector: Option<LectorTokens>) -> Informe {
        let m = self.maquina_dir();
        fs::create_dir_all(&m).unwrap();
        let _candado = aislar_maquina(&m);
        medir(
            &self.gestion(),
            dias,
            fixed_ts(),
            &self.git,
            g,
            None,
            lector,
        )
    }

    /// Dir de máquina de este escenario (vacío salvo lo que el test escriba).
    fn maquina_dir(&self) -> PathBuf {
        self.raiz.path().canonicalize().unwrap().join("maquina")
    }

    /// Escribe líneas de `tiempos.jsonl` en el dir de máquina que la
    /// medida de línea lee.
    fn tiempos(&self, lineas: &[String]) {
        let m = self.maquina_dir();
        fs::create_dir_all(&m).unwrap();
        fs::write(m.join("tiempos.jsonl"), lineas.join("\n") + "\n").unwrap();
    }

    /// Seeds typed events with a verbatim payload (METRICAS-POR-PR): each
    /// row is `(request, kind, intento, ts, datos)`, so `Arrancado` rows can
    /// carry their `sesion` and `PrAbierta` rows their `pr`.
    fn seed_eventos(&self, rows: &[(&str, &str, &str, &str, &str)]) {
        let db = self.gestion().join("inbox/.relay/eventos.db");
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let base = relay_log::conectar(&db).unwrap();
        let esc = |s: &str| s.replace('\'', "''");
        for (i, (request, kind, intento, ts, datos)) in rows.iter().enumerate() {
            base.execute(
                &format!(
                    "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen) \
                     VALUES('{}', '{}', '{}', '{}', 'fixture', '{}', 'fixture-{i}')",
                    esc(request),
                    esc(intento),
                    esc(kind),
                    esc(datos),
                    esc(ts)
                ),
                [],
            )
            .unwrap();
        }
    }

    /// Registers a dev session in the `sesiones` table (its harness).
    fn seed_sesion(&self, sesion: &str, harness: &str) {
        let db = self.gestion().join("inbox/.relay/eventos.db");
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let base = relay_log::conectar(&db).unwrap();
        relay_log::sesiones::registrar(
            &base,
            "dev",
            "hash",
            None,
            harness,
            sesion,
            "2026-11-30T10:00:00-03:00",
        )
        .unwrap();
    }

    /// Registers the live PM/PO bindings the single token source reads
    /// (the registry file the panel joins with the store rows).
    fn seed_buzones(&self, texto: &str) {
        let inbox = self.gestion().join("inbox");
        fs::create_dir_all(&inbox).unwrap();
        fs::write(inbox.join(".pm-sessions.json"), texto).unwrap();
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

/// Map-backed token port for measure 4: the harness adapter in miniature
/// (the CLI wires the real opencode store the same way). Every role comes
/// from message rows, like the panel's single source.
struct FalsoPuerto {
    filas: HashMap<String, Vec<FilaMensaje>>,
    turnos: HashMap<String, ResumenTurnos>,
}

impl Puerto for FalsoPuerto {
    fn totales(&self, _sid: &str) -> Option<Totales> {
        None
    }

    fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
        false
    }

    fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
        self.filas
            .get(sid)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|m| desde_s.is_none_or(|d| m.ts >= d))
            .collect()
    }

    fn resumen_turnos(&self, sid: &str) -> Option<ResumenTurnos> {
        self.turnos.get(sid).copied()
    }
}

fn falso_puerto(pares: &[(&str, Vec<FilaMensaje>)]) -> FalsoPuerto {
    FalsoPuerto {
        filas: pares
            .iter()
            .map(|(s, f)| (s.to_string(), f.clone()))
            .collect(),
        turnos: HashMap::new(),
    }
}

/// Map-backed turn port for measure 8 (TURNOS-AGRUPADOS): turn summaries
/// come precomputed, like the CLI reads them from the opencode store.
fn falso_puerto_turnos(pares: &[(&str, ResumenTurnos)]) -> FalsoPuerto {
    FalsoPuerto {
        filas: HashMap::new(),
        turnos: pares.iter().map(|(s, r)| (s.to_string(), *r)).collect(),
    }
}

/// One message row of `sesion` at `ts` with its trio.
fn fila(sesion: &str, id: &str, ts: f64, entrada: i64, cache: i64, salida: i64) -> FilaMensaje {
    FilaMensaje {
        id: id.to_string(),
        ts,
        sesion: sesion.to_string(),
        modelo: Some("m-x".to_string()),
        entrada,
        cache,
        salida,
    }
}

/// One message row of `sesion` with an explicit model (`None` only when the
/// store names none).
fn fila_modelo(sesion: &str, id: &str, ts: f64, modelo: Option<&str>) -> FilaMensaje {
    FilaMensaje {
        id: id.to_string(),
        ts,
        sesion: sesion.to_string(),
        modelo: modelo.map(str::to_string),
        entrada: 60,
        cache: 20,
        salida: 40,
    }
}

/// Mid-window instant of the measure-4 fixtures (the window ends at
/// `2026-11-30T21:00:00-03:00`, seven days back).
fn en_ventana() -> f64 {
    Ts::parse("2026-11-30T12:00:00+00:00").unwrap().utc as f64
}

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
    let maquina = tempfile::tempdir().unwrap();
    let _candado = aislar_maquina(maquina.path());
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
        None,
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
fn m2_dev_sessions_returns_by_cause_and_first_time_over_every_merge() {
    let merges = format!(
        "{PR10}\nm2|2026-11-30T12:30:00-03:00|Merge pull request #11 from mcalza96/dev/T2--PM-x--1"
    );
    let esc = Esc::vacio().git(MERGES, &merges);
    fn fuga(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }
    let arrancado = |pedido: &'static str, sesion: &str| {
        (
            pedido,
            "Arrancado",
            "I-1",
            "2026-11-30 10:00 -0300",
            fuga(format!(
                "{{\"Arrancado\":{{\"pedido\":\"{pedido}\",\"intento\":\"I-1\",\"sesion\":\"{sesion}\",\"actor\":\"fixture\",\"en\":\"2026-11-30 10:00 -0300\"}}}}"
            )),
        )
    };
    // 'static payloads: the leaks above are test-only.
    let pr_abierta = |pedido: &'static str, pr: i64, ts: &'static str| {
        (
            pedido,
            "PrAbierta",
            "I-1",
            ts,
            fuga(
                format!(
                    "{{\"PrAbierta\":{{\"pedido\":\"{pedido}\",\"pr\":{pr},\"head\":\"h\",\"actor\":\"fixture\",\"en\":\"{ts}\"}}}}"
                )
            ),
        )
    };
    let devuelto = |pedido: &'static str, motivo: &'static str, ts: &'static str| {
        (
            pedido,
            "Devuelto",
            "I-1",
            ts,
            fuga(
                format!(
                    "{{\"Devuelto\":{{\"pedido\":\"{pedido}\",\"motivo\":\"{motivo}\",\"actor\":\"fixture\",\"en\":\"{ts}\"}}}}"
                )
            ),
        )
    };
    let descartado = |pedido: &'static str, motivo: &'static str, ts: &'static str| {
        (
            pedido,
            "Descartado",
            "I-1",
            ts,
            fuga(
                format!(
                    "{{\"Descartado\":{{\"pedido\":\"{pedido}\",\"motivo\":\"{motivo}\",\"actor\":\"fixture\",\"en\":\"{ts}\"}}}}"
                )
            ),
        )
    };
    let a1 = arrancado("T1--PM-x--1", "ses-a");
    let a2 = arrancado("T1--PM-x--2", "ses-b");
    let a3 = arrancado("T2--PM-x--1", "ses-c");
    esc.seed_eventos(&[
        pr_abierta("T1--PM-x--1", 10, "2026-11-30 11:00 -0300"),
        pr_abierta("T2--PM-x--1", 11, "2026-11-30 11:30 -0300"),
        a1,
        a2,
        a3,
        // The retry pedido never opened its own PR: the ticket prefix still
        // attributes its session and its return to PR 10. PR 11 stays clean.
        devuelto("T1--PM-x--1", "rojo-dev", "2026-11-30 12:00 -0300"),
        // Free-text motives count as unclassified, never as a closed cause.
        descartado("T1--PM-x--3", "texto libre viejo", "2026-11-30 12:15 -0300"),
    ]);
    let m = esc.medida("2.", &gh(None));
    assert!(m.valor.contains("50.0 % (1/2)"), "{}", m.valor);
    assert!(m.valor.contains("media 1.5"), "{}", m.valor);
    for t in ["10=2", "11=1", "rojo-dev=1", "sin clasificar=1"] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
    assert!(m.denominador.contains("n=2"), "{}", m.denominador);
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
fn m4_without_a_reader_is_sin_dato() {
    let m = Esc::vacio()
        .git(MERGES, PR10)
        .informe(7, &gh(None))
        .medidas
        .into_iter()
        .find(|m| m.nombre.starts_with("4."))
        .unwrap();
    assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
    assert!(m.valor.contains("sin lector"), "{}", m.valor);
}

fn semilla_costo(esc: &Esc) {
    fn fuga(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }
    esc.seed_eventos(&[
        (
            "T1--PM-x--1",
            "PrAbierta",
            "I-1",
            "2026-11-30 11:00 -0300",
            fuga("{\"PrAbierta\":{\"pedido\":\"T1--PM-x--1\",\"pr\":10,\"head\":\"h\",\"actor\":\"fixture\",\"en\":\"2026-11-30 11:00 -0300\"}}".to_string()),
        ),
        (
            "T2--PM-x--1",
            "PrAbierta",
            "I-1",
            "2026-11-30 11:30 -0300",
            fuga("{\"PrAbierta\":{\"pedido\":\"T2--PM-x--1\",\"pr\":11,\"head\":\"h\",\"actor\":\"fixture\",\"en\":\"2026-11-30 11:30 -0300\"}}".to_string()),
        ),
        (
            "T1--PM-x--1",
            "Arrancado",
            "I-1",
            "2026-11-30 10:00 -0300",
            fuga("{\"Arrancado\":{\"pedido\":\"T1--PM-x--1\",\"intento\":\"I-1\",\"sesion\":\"ses-a\",\"actor\":\"fixture\",\"en\":\"2026-11-30 10:00 -0300\"}}".to_string()),
        ),
        (
            "T1--PM-x--2",
            "Arrancado",
            "I-1",
            "2026-11-30 10:05 -0300",
            fuga("{\"Arrancado\":{\"pedido\":\"T1--PM-x--2\",\"intento\":\"I-1\",\"sesion\":\"ses-b\",\"actor\":\"fixture\",\"en\":\"2026-11-30 10:05 -0300\"}}".to_string()),
        ),
        (
            "T2--PM-x--1",
            "Arrancado",
            "I-1",
            "2026-11-30 10:10 -0300",
            fuga("{\"Arrancado\":{\"pedido\":\"T2--PM-x--1\",\"intento\":\"I-1\",\"sesion\":\"ses-c\",\"actor\":\"fixture\",\"en\":\"2026-11-30 10:10 -0300\"}}".to_string()),
        ),
    ]);
    for sesion in ["ses-a", "ses-b", "ses-c"] {
        esc.seed_sesion(sesion, "opencode");
    }
    esc.seed_buzones(
        r#"{"PM-x":{"harness":"opencode","id":"pm-1"},"PO":{"harness":"opencode","id":"po-1"}}"#,
    );
}

#[test]
fn m4_cost_by_role_comes_from_the_port_rows() {
    let merges = format!(
        "{PR10}\nm2|2026-11-30T12:30:00-03:00|Merge pull request #11 from mcalza96/dev/T2--PM-x--1"
    );
    let esc = Esc::vacio().git(MERGES, &merges);
    semilla_costo(&esc);
    let ts = en_ventana();
    let puerto = falso_puerto(&[
        ("ses-a", vec![fila("ses-a", "r1", ts, 100, 10, 50)]),
        ("ses-b", vec![fila("ses-b", "r2", ts, 20, 5, 30)]),
        ("ses-c", vec![fila("ses-c", "r3", ts, 10, 0, 10)]),
        (
            "pm-1",
            vec![
                fila("pm-1", "p1", ts, 30, 10, 20),
                fila("pm-1", "p2", ts, 30, 10, 20),
            ],
        ),
        ("po-1", vec![fila("po-1", "o1", ts, 10, 5, 10)]),
    ]);
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let m = esc
        .informe_con_lector(7, &gh(None), Some(lector))
        .medidas
        .into_iter()
        .find(|m| m.nombre.starts_with("4."))
        .unwrap();
    // Dev: PR 10 sums both sessions (150+50, cache 10+5), PR 11 its own.
    for t in ["10 e+s=200 cache=15", "11 e+s=20 cache=0"] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
    // PM/PO: window rows prorated over the 2 merges.
    for t in [
        "pm/ventana por PR: e+s=50.0 cache=10.0",
        "po/ventana por PR: e+s=10.0 cache=2.5",
    ] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
    assert!(m.denominador.contains("n=2"), "{}", m.denominador);
    assert!(m.denominador.contains("3/3"), "{}", m.denominador);
}

#[test]
fn m4_other_harness_without_a_reader_is_sin_dato_naming_it() {
    let esc = Esc::vacio().git(MERGES, PR10);
    semilla_costo(&esc);
    // One dev session lives in another harness: the whole measure answers
    // `sin dato` naming it, never a partial sum.
    esc.seed_sesion("ses-a", "claude");
    let ts = en_ventana();
    let puerto = falso_puerto(&[("ses-a", vec![fila("ses-a", "r1", ts, 1, 1, 1)])]);
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let m = esc
        .informe_con_lector(7, &gh(None), Some(lector))
        .medidas
        .into_iter()
        .find(|m| m.nombre.starts_with("4."))
        .unwrap();
    assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
    assert!(m.valor.contains("claude"), "{}", m.valor);
}

#[test]
fn m4_sessions_without_window_rows_stay_sin_dato_by_role() {
    let esc = Esc::vacio().git(MERGES, PR10);
    semilla_costo(&esc);
    let ts = en_ventana();
    let puerto = falso_puerto(&[
        ("ses-a", vec![fila("ses-a", "r1", ts, 100, 10, 50)]),
        ("ses-b", vec![fila("ses-b", "r2", ts, 20, 5, 30)]),
    ]);
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let m = esc
        .informe_con_lector(7, &gh(None), Some(lector))
        .medidas
        .into_iter()
        .find(|m| m.nombre.starts_with("4."))
        .unwrap();
    assert!(m.valor.contains("10 e+s=200 cache=15"), "{}", m.valor);
    assert!(
        m.valor.contains("pm/ventana por PR: sin dato"),
        "{}",
        m.valor
    );
    assert!(
        m.valor.contains("po/ventana por PR: sin dato"),
        "{}",
        m.valor
    );
}

#[test]
fn m4_lists_models_without_tariff_by_name() {
    let esc = Esc::vacio().git(MERGES, PR10);
    semilla_costo(&esc);
    // Tariff table covering one of the port models; the other must list.
    esc.escribe(
        ".agent-relay/proyecto.toml",
        "[precios.m-con-tarifa]\nentrada = 1.0\ncache = 0.5\nsalida = 2.0\n",
    );
    let ts = en_ventana();
    let puerto = falso_puerto(&[
        (
            "ses-a",
            vec![fila_modelo("ses-a", "r1", ts, Some("m-con-tarifa"))],
        ),
        (
            "ses-b",
            vec![fila_modelo("ses-b", "r2", ts, Some("m-sin-tarifa"))],
        ),
        (
            "ses-c",
            vec![fila_modelo("ses-c", "r3", ts, Some("m-con-tarifa"))],
        ),
        (
            "pm-1",
            vec![
                fila_modelo("pm-1", "p1", ts, None),
                fila_modelo("pm-1", "p2", ts, Some("<synthetic>")),
            ],
        ),
        (
            "po-1",
            vec![fila_modelo("po-1", "o1", ts, Some("m-con-tarifa"))],
        ),
    ]);
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let m = esc
        .informe_con_lector(7, &gh(None), Some(lector))
        .medidas
        .into_iter()
        .find(|m| m.nombre.starts_with("4."))
        .unwrap();
    assert!(m.valor.contains("sin tarifa: m-sin-tarifa"), "{}", m.valor);
    assert!(!m.valor.contains("m-con-tarifa"), "{}", m.valor);
    assert!(!m.valor.contains("<synthetic>"), "{}", m.valor);
}

/// TARIFAS-UNA-FUENTE: a provider-prefixed store id values at its bare
/// tariff id, so it never lists under `sin tarifa`.
#[test]
fn m4_el_modelo_con_proveedor_usa_la_tarifa_base() {
    let esc = Esc::vacio().git(MERGES, PR10);
    semilla_costo(&esc);
    esc.escribe(
        ".agent-relay/proyecto.toml",
        "[precios.m-con-tarifa]\nentrada = 1.0\ncache = 0.5\nsalida = 2.0\n",
    );
    let ts = en_ventana();
    let puerto = falso_puerto(&[
        (
            "ses-a",
            vec![fila_modelo("ses-a", "r1", ts, Some("prov/m-con-tarifa"))],
        ),
        (
            "ses-b",
            vec![fila_modelo("ses-b", "r2", ts, Some("m-sin-tarifa"))],
        ),
        (
            "ses-c",
            vec![fila_modelo("ses-c", "r3", ts, Some("m-con-tarifa"))],
        ),
        (
            "po-1",
            vec![fila_modelo("po-1", "o1", ts, Some("m-con-tarifa"))],
        ),
    ]);
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let m = esc
        .informe_con_lector(7, &gh(None), Some(lector))
        .medidas
        .into_iter()
        .find(|m| m.nombre.starts_with("4."))
        .unwrap();
    assert!(m.valor.contains("sin tarifa: m-sin-tarifa"), "{}", m.valor);
    assert!(
        !m.valor.contains("prov/m-con-tarifa"),
        "prefixed id matches its bare tariff: {}",
        m.valor
    );
    assert!(!m.valor.contains("m-con-tarifa"), "{}", m.valor);
}

/// Totals plus names without the rows: a store-backed port answers both
/// window aggregates without ever pulling message rows, and m4 still sums
/// the totals and names the tariff-less models (no anonymous blind counts,
/// no lost totals, no full-history row scan).
#[test]
fn m4_names_tariff_less_models_from_totals_without_rows() {
    use std::cell::RefCell;
    struct PuertoAgregados {
        totales: HashMap<String, (i64, i64, i64)>,
        modelos: HashMap<String, Vec<String>>,
        filas_pedidas: RefCell<usize>,
    }
    impl Puerto for PuertoAgregados {
        fn totales(&self, _sid: &str) -> Option<Totales> {
            None
        }
        fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
            false
        }
        fn mensajes(&self, _sid: &str, _desde_s: Option<f64>) -> Vec<FilaMensaje> {
            *self.filas_pedidas.borrow_mut() += 1;
            Vec::new()
        }
        fn totales_ventana(
            &self,
            sid: &str,
            _desde_s: f64,
            _hasta_s: f64,
        ) -> Option<(i64, i64, i64)> {
            self.totales.get(sid).copied()
        }
        fn modelos_ventana(&self, sid: &str, _desde_s: f64, _hasta_s: f64) -> Vec<String> {
            self.modelos.get(sid).cloned().unwrap_or_default()
        }
    }
    let esc = Esc::vacio().git(MERGES, PR10);
    semilla_costo(&esc);
    // Tariff table covering one of the port models; the other must list.
    esc.escribe(
        ".agent-relay/proyecto.toml",
        "[precios.m-con-tarifa]\nentrada = 1.0\ncache = 0.5\nsalida = 2.0\n",
    );
    let total = (60i64, 20i64, 40i64);
    let puerto = PuertoAgregados {
        totales: HashMap::from([
            ("ses-a".to_string(), total),
            ("ses-b".to_string(), total),
            ("ses-c".to_string(), total),
            ("pm-1".to_string(), total),
            ("po-1".to_string(), total),
        ]),
        modelos: HashMap::from([
            ("ses-a".to_string(), vec!["m-con-tarifa".to_string()]),
            ("ses-b".to_string(), vec!["m-sin-tarifa".to_string()]),
            ("ses-c".to_string(), vec!["m-con-tarifa".to_string()]),
            ("po-1".to_string(), vec!["m-con-tarifa".to_string()]),
        ]),
        filas_pedidas: RefCell::new(0),
    };
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let m = esc
        .informe_con_lector(7, &gh(None), Some(lector))
        .medidas
        .into_iter()
        .find(|m| m.nombre.starts_with("4."))
        .unwrap();
    // Dev sums come from the totals (PR 10 owns ses-a and ses-b).
    assert!(m.valor.contains("10 e+s=200 cache=40"), "{}", m.valor);
    // The tariff-less model still lists by name (the model-less pm-1
    // names nothing, the synthetic mark never appears).
    assert!(m.valor.contains("sin tarifa: m-sin-tarifa"), "{}", m.valor);
    assert!(!m.valor.contains("m-con-tarifa"), "{}", m.valor);
    assert!(!m.valor.contains("<synthetic>"), "{}", m.valor);
    // And no message row was ever pulled for either aggregate.
    assert_eq!(*puerto.filas_pedidas.borrow(), 0);
}

/// Measure 8 of an `Informe`, asserting it exists (on a tree without the
/// measure this fails as an assertion on the expected report, never as an
/// unwrap on `None`).
fn medida_8(informe: &Informe) -> &Medida {
    let ochos: Vec<&Medida> = informe
        .medidas
        .iter()
        .filter(|m| m.nombre.starts_with("8."))
        .collect();
    assert_eq!(
        ochos.len(),
        1,
        "measure 8 carries the per-session turn medians, got: {:?}",
        informe
            .medidas
            .iter()
            .map(|m| m.nombre.as_str())
            .collect::<Vec<_>>()
    );
    ochos[0]
}

#[test]
fn m8_median_turns_context_and_calls_per_turn() {
    let merges = format!(
        "{PR10}\nm2|2026-11-30T12:30:00-03:00|Merge pull request #11 from mcalza96/dev/T2--PM-x--1"
    );
    let esc = Esc::vacio().git(MERGES, &merges);
    semilla_costo(&esc);
    // ses-a: 60 turns, 16k→98k, 120 calls (2.0/turn); ses-b: 30 turns,
    // 8k→40k, 30 calls (1.0/turn); ses-c: 145 turns, 32k→177k, 435 calls
    // (3.0/turn). Nearest-rank medians over the three sessions.
    let puerto = falso_puerto_turnos(&[
        (
            "ses-a",
            ResumenTurnos {
                turnos: 60,
                contexto_inicial: Some(16_000),
                contexto_final: Some(98_000),
                llamadas: 120,
            },
        ),
        (
            "ses-b",
            ResumenTurnos {
                turnos: 30,
                contexto_inicial: Some(8_000),
                contexto_final: Some(40_000),
                llamadas: 30,
            },
        ),
        (
            "ses-c",
            ResumenTurnos {
                turnos: 145,
                contexto_inicial: Some(32_000),
                contexto_final: Some(177_000),
                llamadas: 435,
            },
        ),
    ]);
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let informe = esc.informe_con_lector(7, &gh(None), Some(lector));
    let m = medida_8(&informe);
    for t in [
        "turnos p50 60 p90 145 (n=3)",
        "ctx inicial p50 16000 p90 32000",
        "ctx final p50 98000 p90 177000",
        "llamadas/turno p50 2.0 p90 3.0",
    ] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
    assert!(m.denominador.contains("n=2"), "{}", m.denominador);
    assert!(m.denominador.contains("3/3"), "{}", m.denominador);
}

#[test]
fn m8_without_a_reader_is_sin_dato() {
    let informe = Esc::vacio().git(MERGES, PR10).informe(7, &gh(None));
    let m = medida_8(&informe);
    assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
    assert!(m.valor.contains("sin lector"), "{}", m.valor);
}

#[test]
fn m8_other_harness_without_a_reader_is_sin_dato_naming_it() {
    let esc = Esc::vacio().git(MERGES, PR10);
    semilla_costo(&esc);
    // One dev session lives in another harness: the whole measure answers
    // `sin dato` naming it, never a partial median.
    esc.seed_sesion("ses-a", "claude");
    let puerto = falso_puerto_turnos(&[(
        "ses-a",
        ResumenTurnos {
            turnos: 10,
            contexto_inicial: Some(1_000),
            contexto_final: Some(2_000),
            llamadas: 10,
        },
    )]);
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let informe = esc.informe_con_lector(7, &gh(None), Some(lector));
    let m = medida_8(&informe);
    assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
    assert!(m.valor.contains("claude"), "{}", m.valor);
}

#[test]
fn m8_sessions_without_turn_rows_stay_sin_dato() {
    let esc = Esc::vacio().git(MERGES, PR10);
    semilla_costo(&esc);
    let puerto = falso_puerto(&[]);
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let informe = esc.informe_con_lector(7, &gh(None), Some(lector));
    let m = medida_8(&informe);
    assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
    assert!(m.valor.contains("sin lectura"), "{}", m.valor);
}

#[test]
fn m5_two_levels_and_gh_failure_is_sin_dato() {
    let esc = Esc::vacio()
        .git(MERGES, PR10)
        .git("rev-parse HEAD", "0123456789abcdef");
    let skill = esc.gestion().parent().unwrap().join("skill/0123456789ab");
    fs::create_dir_all(&skill).unwrap();
    let g = gh(Some(""));
    let i = medir(
        &esc.gestion(),
        7,
        fixed_ts(),
        &esc.git,
        &g,
        skill.parent(),
        None,
    );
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
    for t in ["Comando: `relay metricas", "Ventana:", "4. Costo por PR"] {
        assert!(texto.contains(t), "{t}");
    }
    assert_eq!(informe.json()["medidas"].as_array().unwrap().len(), 11);
}

/// One full cycle, one ticket discarded and relaunched, one still open.
/// Both stored timestamp shapes appear (`2026-11-30 10:10 -0300` and
/// `2026-11-30T15:00:00Z`), and the open request carries a duplicate
/// later `Arrancado` that the first occurrence must win over.
fn pert_scenario() -> Esc {
    let full = "FULL--PM-calidad--20261130-00001";
    let discarded = "RELAUNCH--PM-calidad--20261130-00002";
    let relaunched = "RELAUNCH--PM-calidad--20261130-00003";
    let open = "OPEN--PM-calidad--20261130-00004";
    let esc = Esc::vacio();
    esc.seed_typed_events(&[
        (full, "Lanzado", "2026-11-30T10:00:00-03:00", None),
        (full, "Arrancado", "2026-11-30 10:10 -0300", None),
        (full, "Entregado", "2026-11-30T11:10:00-03:00", None),
        (full, "ARevision", "2026-11-30T11:20:00-03:00", None),
        (full, "PrAbierta", "2026-11-30T11:25:00-03:00", None),
        (full, "Firmada", "2026-11-30T11:35:00-03:00", None),
        (full, "EncoladaMerge", "2026-11-30T11:40:00-03:00", None),
        (full, "GateTerminado", "2026-11-30T11:55:00-03:00", None),
        (full, "Cerrado", "2026-11-30 12:05 -0300", None),
        (discarded, "Lanzado", "2026-11-30T09:00:00-03:00", None),
        (discarded, "Arrancado", "2026-11-30T09:30:00-03:00", None),
        (discarded, "Entregado", "2026-11-30T09:45:00-03:00", None),
        (
            discarded,
            "Descartado",
            "2026-11-30T15:00:00Z",
            Some("atascado: lanzado 21600s"),
        ),
        (relaunched, "Lanzado", "2026-11-30 12:30 -0300", None),
        (relaunched, "Arrancado", "2026-11-30T13:00:00-03:00", None),
        (relaunched, "Entregado", "2026-11-30T13:30:00-03:00", None),
        (open, "Lanzado", "2026-11-30T14:00:00-03:00", None),
        (open, "Arrancado", "2026-11-30T14:20:00-03:00", None),
        (open, "Entregado", "2026-11-30T15:20:00-03:00", None),
        (open, "Arrancado", "2026-11-30T16:00:00-03:00", None),
    ]);
    esc
}

#[test]
fn m1_stages_from_typed_events_ordered_by_total() {
    let m = pert_scenario().medida("1.", &gh(None));
    // Arrancado→Entregado: 60, 15, 30, 60 min (the duplicate Arrancado loses).
    let dev = "Arrancado→Entregado n=4 · p50 30.00 min · p90 60.00 min · total 165.00 min";
    // Lanzado→Arrancado: 10, 30, 30, 20 min.
    let launch = "Lanzado→Arrancado n=4 · p50 20.00 min · p90 30.00 min · total 90.00 min";
    for t in [
        dev,
        launch,
        "EncoladaMerge→GateTerminado n=1 · p50 15.00 min · p90 15.00 min · total 15.00 min",
        // Only the full cycle reaches the later stages: the open request
        // adds samples only up to the stages it reached.
        "Entregado→ARevision n=1",
        "GateTerminado→Cerrado n=1",
    ] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
    // Critical path first: the largest total precedes the smaller one.
    assert!(
        m.valor.find("Arrancado→Entregado").unwrap() < m.valor.find("Lanzado→Arrancado").unwrap(),
        "{}",
        m.valor
    );
    assert!(
        m.denominador
            .contains("requests with stage events in the window (n=4)"),
        "{}",
        m.denominador
    );
}

#[test]
fn m7_counts_relaunches_and_normalized_discard_reasons() {
    let m = pert_scenario().medida("7.", &gh(None));
    for t in [
        "1 ticket(s) with >1 request · 1 extra request(s)",
        "top: RELAUNCH=2, FULL=1, OPEN=1",
        "discards: atascado: lanzado Ns=1",
    ] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
    assert!(!m.valor.contains("21600"), "{}", m.valor);
    assert!(
        m.denominador
            .contains("Lanzado requests in the window (n=4)")
            && m.denominador.contains("tickets (n=3)")
            && m.denominador.contains("Descartado events (n=1)"),
        "{}",
        m.denominador
    );
}

#[test]
fn m7_without_event_db_says_sin_dato() {
    let m = Esc::vacio().medida("7.", &gh(None));
    assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
    assert!(m.valor.contains("eventos.db"), "{}", m.valor);
}

#[test]
fn both_stored_timestamp_shapes_parse() {
    assert_eq!(
        Ts::parse("2026-12-13 18:30 +0000"),
        Ts::parse("2026-12-13T18:30:00Z")
    );
    assert_eq!(
        Ts::parse("2026-12-12T21:11:09Z"),
        Ts::parse("2026-12-12T21:11:09+00:00")
    );
    let space = Ts::parse("2026-12-13 18:30 +0000").unwrap();
    let zone = Ts::parse("2026-12-12T21:11:09Z").unwrap();
    assert_eq!(space.utc - zone.utc, 21 * 3_600 + 18 * 60 + 51);
}

#[test]
fn json_carries_the_same_numbers_as_the_table() {
    let esc = pert_scenario();
    let informe = esc.informe(7, &gh(None));
    let medidas = informe.json()["medidas"].as_array().unwrap().clone();
    let find = |prefix: &str| {
        medidas
            .iter()
            .find(|m| m["nombre"].as_str().unwrap().starts_with(prefix))
            .unwrap()
            .clone()
    };
    let (m1_json, m7_json) = (find("1."), find("7."));
    let table = informe
        .medidas
        .iter()
        .find(|m| m.nombre.starts_with("1."))
        .unwrap();
    assert_eq!(m1_json["valor"].as_str().unwrap(), table.valor);
    for t in ["total 165.00 min", "p50 30.00 min"] {
        assert!(m1_json["valor"].as_str().unwrap().contains(t), "{m1_json}");
    }
    assert!(
        m7_json["valor"]
            .as_str()
            .unwrap()
            .contains("top: RELAUNCH=2"),
        "{m7_json}"
    );
    assert!(
        m7_json["valor"]
            .as_str()
            .unwrap()
            .contains("atascado: lanzado Ns=1"),
        "{m7_json}"
    );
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

/// Single token source (TOKENS-FUENTE-UNICA): m4 reads per-session window
/// totals through the port, never the rows. The default port sums the rows
/// (exact), so a store-backed override keeps the same numbers.
#[test]
fn m4_reads_per_session_window_totals_not_the_rows() {
    use relay_observe::observar::tokens::FilaMensaje;
    use std::cell::RefCell;

    struct PuertoTotales {
        filas: HashMap<String, Vec<FilaMensaje>>,
        mensajes_llamados: RefCell<usize>,
    }

    impl Puerto for PuertoTotales {
        fn totales(&self, _sid: &str) -> Option<Totales> {
            None
        }

        fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
            false
        }

        fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
            *self.mensajes_llamados.borrow_mut() += 1;
            self.filas
                .get(sid)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|m| desde_s.is_none_or(|d| m.ts >= d))
                .collect()
        }

        fn totales_ventana(
            &self,
            sid: &str,
            desde_s: f64,
            hasta_s: f64,
        ) -> Option<(i64, i64, i64)> {
            let mut trio = (0i64, 0i64, 0i64);
            let mut filas = 0u32;
            for m in self.filas.get(sid).cloned().unwrap_or_default() {
                if desde_s <= m.ts && m.ts <= hasta_s {
                    trio.0 += m.entrada;
                    trio.1 += m.cache;
                    trio.2 += m.salida;
                    filas += 1;
                }
            }
            (filas > 0).then_some(trio)
        }
    }

    let fila = |id: &str, ts: f64| FilaMensaje {
        id: id.to_string(),
        ts,
        sesion: "s1".to_string(),
        modelo: Some("m-x".to_string()),
        entrada: 10,
        cache: 5,
        salida: 1,
    };
    let puerto = PuertoTotales {
        filas: HashMap::from([("s1".to_string(), vec![fila("r1", 100.0), fila("r2", 200.0)])]),
        mensajes_llamados: RefCell::new(0),
    };
    // Inside the window both rows count; the port answers from its totals.
    assert_eq!(puerto.totales_ventana("s1", 50.0, 250.0), Some((20, 10, 2)));
    // Outside the window the session reads blind, never zero.
    assert_eq!(puerto.totales_ventana("s1", 300.0, 400.0), None);
    assert_eq!(puerto.totales_ventana("nadie", 0.0, 500.0), None);
    // The rows were never pulled for the totals.
    assert_eq!(*puerto.mensajes_llamados.borrow(), 0);
}

/// The default `totales_ventana` sums the message rows, so fake ports keep
/// their numbers without an override.
#[test]
fn totales_ventana_por_defecto_suma_las_filas() {
    use relay_observe::observar::tokens::FilaMensaje;
    use std::cell::RefCell;

    struct PuertoMensajes {
        filas: HashMap<String, Vec<FilaMensaje>>,
        vistos: RefCell<Vec<(String, Option<f64>)>>,
    }

    impl Puerto for PuertoMensajes {
        fn totales(&self, _sid: &str) -> Option<Totales> {
            None
        }

        fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
            false
        }

        fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
            self.vistos.borrow_mut().push((sid.to_string(), desde_s));
            self.filas
                .get(sid)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|m| desde_s.is_none_or(|d| m.ts >= d))
                .collect()
        }
    }

    let fila = |id: &str, ts: f64| FilaMensaje {
        id: id.to_string(),
        ts,
        sesion: "s1".to_string(),
        modelo: Some("m-x".to_string()),
        entrada: 10,
        cache: 5,
        salida: 1,
    };
    let puerto = PuertoMensajes {
        filas: HashMap::from([("s1".to_string(), vec![fila("r1", 100.0), fila("r2", 200.0)])]),
        vistos: RefCell::new(Vec::new()),
    };
    assert_eq!(puerto.totales_ventana("s1", 0.0, 150.0), Some((10, 5, 1)));
    assert_eq!(puerto.totales_ventana("s1", 0.0, 500.0), Some((20, 10, 2)));
    assert_eq!(puerto.totales_ventana("s1", 300.0, 400.0), None);
}

/// METRICAS-LINEA: una línea de `tiempos.jsonl` del escenario.
fn uso_ts(ts: i64, cmd: &str, ms: u64, git_n: u64, git_ms: u64) -> String {
    format!(
        "{{\"ts\":{ts},\"cmd\":\"{cmd}\",\"ms\":{ms},\"code\":0,\"git\":[{git_n},{git_ms}],\"gh\":[0,0]}}"
    )
}

/// METRICAS-LINEA: la sección «Línea» suma por estación, aparta trabajo de
/// espera y acompaña, deja lo desconocido en «sin estación» con su nombre
/// y no cuenta lo fuera de ventana.
#[test]
fn linea_estaciones_suman_y_apartan_tipos() {
    let esc = Esc::vacio();
    // Ventana de 7 d hasta fixed_ts (2026-11-30T21:00-03:00).
    let fin = fixed_ts().utc;
    let h = |n: i64| fin - n * 3_600;
    let fuera = fin - 8 * 86_400;
    esc.tiempos(&[
        uso_ts(h(10), "dev_worktree entregar", 3_600_000, 10, 3_600_000),
        uso_ts(h(9), "dev_worktree entregar", 1_800_000, 0, 0),
        uso_ts(h(8), "panel", 1_800_000, 0, 0),
        uso_ts(h(7), "recursos slot", 72_000_000, 0, 0),
        uso_ts(h(6), "lanzar vigia", 324_000_000, 0, 0),
        uso_ts(h(5), "frobnicar algo", 60_000, 0, 0),
        // Fuera de ventana: no cuenta aunque sea conocido.
        uso_ts(fuera, "dev_worktree entregar", 3_600_000, 99, 3_600_000),
    ]);
    let informe = esc.informe(7, &gh(None));
    let nombres: Vec<&str> = informe.medidas.iter().map(|m| m.nombre.as_str()).collect();
    let resumen = informe
        .medidas
        .iter()
        .find(|m| m.nombre == "9. Línea")
        .unwrap_or_else(|| panic!("metricas expone el resumen 9. Línea: {nombres:?}"));
    assert!(resumen.valor.contains("6 llamadas"), "{}", resumen.valor);
    assert!(
        resumen.valor.contains("cuadra con tiempos.jsonl: 112.02 h"),
        "{}",
        resumen.valor
    );
    assert!(
        resumen
            .valor
            .contains("top git/llamada: Entregar 5.0, Espera de cupo 0.0, Tablero 0.0"),
        "{}",
        resumen.valor
    );
    let fila = |nombre: &str| {
        informe
            .medidas
            .iter()
            .find(|m| m.nombre == nombre)
            .unwrap_or_else(|| panic!("metricas expone la fila {nombre}: {nombres:?}"))
    };
    let entregar = fila("9. Línea: Entregar (trabajo)");
    assert!(
        entregar
            .valor
            .contains("2 llamadas · 1.50 h · p50 0.50 h · p90 1.00 h"),
        "{}",
        entregar.valor
    );
    assert!(
        entregar
            .valor
            .contains("git 10 en 1.00 h · gh 0 en 0.00 h · top: dev_worktree entregar 1.50 h"),
        "{}",
        entregar.valor
    );
    assert!(
        fila("9. Línea: Tablero (trabajo)")
            .valor
            .contains("1 llamadas · 0.50 h"),
        "{}",
        fila("9. Línea: Tablero (trabajo)").valor
    );
    assert!(
        fila("9. Línea: Espera de cupo (espera)")
            .valor
            .contains("1 llamadas · 20.00 h"),
        "{}",
        fila("9. Línea: Espera de cupo (espera)").valor
    );
    let sin = fila("9. Línea: sin estación (trabajo)");
    assert!(sin.valor.contains("cmds: frobnicar algo"), "{}", sin.valor);
    // Trabajo por horas, luego espera, luego acompaña, sin estación al final.
    let pos = |nombre: &str| nombres.iter().position(|n| *n == nombre).unwrap();
    assert!(
        pos("9. Línea: Entregar (trabajo)") < pos("9. Línea: Tablero (trabajo)")
            && pos("9. Línea: Tablero (trabajo)") < pos("9. Línea: Espera de cupo (espera)")
            && pos("9. Línea: Espera de cupo (espera)") < pos("9. Línea: Vigía (acompaña)")
            && pos("9. Línea: Vigía (acompaña)") < pos("9. Línea: sin estación (trabajo)"),
        "{nombres:?}"
    );
    // `--json` lleva los mismos números que la tabla.
    let medidas = informe.json()["medidas"].as_array().unwrap().clone();
    let j = medidas
        .iter()
        .find(|m| m["nombre"] == "9. Línea")
        .expect("json expone 9. Línea");
    assert_eq!(j["valor"].as_str().unwrap(), resumen.valor);
}

/// METRICAS-LINEA: cada etapa del flujo dice cuántos entraron, cuántos se
/// perdieron por causa y cuántos siguen en curso, y todo cuadra.
#[test]
fn flujo_pierde_por_causa_y_suma() {
    let esc = Esc::vacio();
    esc.seed_typed_events(&[
        ("FULL", "Lanzado", "2026-11-24T10:00:00-03:00", None),
        ("FULL", "Arrancado", "2026-11-24T10:10:00-03:00", None),
        ("FULL", "Entregado", "2026-11-24T11:00:00-03:00", None),
        ("FULL", "PrAbierta", "2026-11-24T11:10:00-03:00", None),
        ("FULL", "Cerrado", "2026-11-24T12:00:00-03:00", None),
        ("BUG", "Lanzado", "2026-11-25T10:00:00-03:00", None),
        ("BUG", "Arrancado", "2026-11-25T10:10:00-03:00", None),
        ("BUG", "Entregado", "2026-11-25T11:00:00-03:00", None),
        ("BUG", "PrAbierta", "2026-11-25T11:10:00-03:00", None),
        (
            "BUG",
            "Descartado",
            "2026-11-25T12:00:00-03:00",
            Some("bug-flujo"),
        ),
        ("ATAS", "Lanzado", "2026-11-26T10:00:00-03:00", None),
        ("ATAS", "Arrancado", "2026-11-26T10:10:00-03:00", None),
        (
            "ATAS",
            "Descartado",
            "2026-11-26T11:00:00-03:00",
            Some("atascado: lanzado 21600s"),
        ),
        ("OPEN", "Lanzado", "2026-11-27T10:00:00-03:00", None),
        ("OPEN", "Arrancado", "2026-11-27T10:10:00-03:00", None),
        ("PREMISA", "Lanzado", "2026-11-28T10:00:00-03:00", None),
        (
            "PREMISA",
            "Descartado",
            "2026-11-28T10:05:00-03:00",
            Some("premisa-falsa"),
        ),
        // Lanzado fuera de ventana: la cohorte no lo cuenta.
        ("FUERA", "Lanzado", "2026-11-01T10:00:00-03:00", None),
        ("FUERA", "Arrancado", "2026-11-01T10:10:00-03:00", None),
    ]);
    let informe = esc.informe(7, &gh(None));
    let nombres: Vec<&str> = informe.medidas.iter().map(|m| m.nombre.as_str()).collect();
    let m = informe
        .medidas
        .iter()
        .find(|m| m.nombre.starts_with("10. Flujo"))
        .unwrap_or_else(|| panic!("metricas expone la medida 10. Flujo: {nombres:?}"));
    for t in [
        "Lanzado n=5 → Arrancado 4 · pierden 1 (premisa-falsa=1) · en curso 0",
        "Arrancado n=4 → Entregado 2 · pierden 1 (atascado=1) · en curso 1",
        "Entregado n=2 → PR 2 · pierden 0 · en curso 0",
        "PR n=2 → merge 1 · pierden 1 (bug-flujo=1) · en curso 0",
    ] {
        assert!(m.valor.contains(t), "{t}: {}", m.valor);
    }
    assert!(!m.valor.contains("21600"), "{}", m.valor);
    assert!(m.denominador.contains("n=5"), "{}", m.denominador);
    let medidas = informe.json()["medidas"].as_array().unwrap().clone();
    let j = medidas
        .iter()
        .find(|m| m["nombre"].as_str().unwrap().starts_with("10. Flujo"))
        .expect("json expone 10. Flujo");
    assert_eq!(j["valor"].as_str().unwrap(), m.valor);
}

/// METRICAS-LINEA: las medianas de la medida 1 cuentan solo a quien llega
/// a ambos extremos, y el denominador lo dice.
#[test]
fn m1_medianas_solo_supervivientes() {
    let m = pert_scenario().medida("1.", &gh(None));
    assert!(
        m.denominador.contains("medianas solo supervivientes"),
        "{}",
        m.denominador
    );
}
