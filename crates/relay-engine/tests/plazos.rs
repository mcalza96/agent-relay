//! RUST-50 parity and deadline behavior: the Rust motor reproduces the
//! Python background it replaces. Fixtures were captured from the live
//! Python *before* bridging (`tests/fixtures/paridad.json`,
//! `tests/fixtures/aviso.json`).
//!
//! Criterion 1: with a simulated clock, a deadline fires once and escalates
//! once even when the process restarts between ticks.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::reloj::{despertar_entre, minutos_despiertos, recortar, Vigilia};
use relay_engine::autoexec;
use relay_engine::plazos::{
    adquirir, decidir, renovar, Accion, Arriendo, Causa, Decision, Plazo, Plazos,
};
use relay_engine::puente;
use relay_engine::reposo_macos;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

fn fixture(nombre: &str) -> Value {
    let ruta = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(nombre);
    let texto = std::fs::read_to_string(&ruta).expect("fixture legible");
    serde_json::from_str(&texto).expect("fixture valida")
}

fn pares(v: &Value) -> Vec<(f64, f64)> {
    v.as_array()
        .expect("pares")
        .iter()
        .map(|p| {
            let a = p.as_array().expect("par");
            (a[0].as_f64().expect("ini"), a[1].as_f64().expect("fin"))
        })
        .collect()
}

fn cerca(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn pares_cerca(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| cerca(x.0, y.0) && cerca(x.1, y.1))
}

#[test]
fn paridad_reloj() {
    let f = fixture("paridad.json");
    let fuente = pares(&f["reposo.intervalos"]);
    // Clipping is per window, over the pairs the source reports.
    assert!(pares_cerca(
        &recortar(
            &[(100.0, 160.0), (300.0, 330.0), (900.0, 2000.0)],
            0.0,
            1000.0
        ),
        &fuente
    ));
    assert!(pares_cerca(
        &recortar(
            &[(100.0, 160.0), (300.0, 330.0), (900.0, 2000.0)],
            120.0,
            320.0
        ),
        &pares(&f["reposo.intervalos_recorte"])
    ));
    assert!(cerca(
        minutos_despiertos(0.0, 1000.0, &fuente),
        f["reposo.minutos"].as_f64().expect("minutos")
    ));
    assert!(cerca(
        minutos_despiertos(0.0, 600.0, &Vec::new()),
        f["reposo.minutos_sin_fuente"].as_f64().expect("minutos")
    ));
    assert!(cerca(
        despertar_entre(0.0, 1000.0, &fuente).expect("despertar"),
        f["reposo.despertar"].as_f64().expect("despertar")
    ));
    // A failing source is no sleep.
    assert!(minutos_despiertos(0.0, 100.0, &Vec::new()) == 100.0 / 60.0);
    // First pass after waking is silent; the next one measures.
    let mut vigilia = Vigilia::nueva();
    assert!(vigilia.pasada_muda(500.0, &fuente, 86400.0));
    assert!(!vigilia.pasada_muda(500.0, &fuente, 86400.0));
    let mut vacia = Vigilia::nueva();
    assert!(!vacia.pasada_muda(500.0, &Vec::new(), 86400.0));
}

#[test]
fn paridad_puente_reloj() {
    let f = fixture("paridad.json");
    let esperados = f["reposo.intervalos"].clone();
    let r = puente::atender(
        &json!({"op": "reloj.minutos", "desde": 0.0, "hasta": 1000.0, "pares": esperados.clone()}),
    )
    .expect("op");
    assert!(cerca(
        r["minutos"].as_f64().expect("minutos"),
        f["reposo.minutos"].as_f64().expect("minutos")
    ));
    let r = puente::atender(&json!({"op": "reloj.intervalos", "desde": 120.0, "hasta": 320.0, "pares": esperados.clone()}))
        .expect("op");
    assert!(pares_cerca(
        &pares(&r["pares"]),
        &pares(&f["reposo.intervalos_recorte"])
    ));
    let r = puente::atender(&json!({"op": "reloj.despertar", "desde": 0.0, "hasta": 1000.0, "pares": esperados.clone()}))
        .expect("op");
    assert!(cerca(
        r["despertar"].as_f64().expect("despertar"),
        f["reposo.despertar"].as_f64().expect("despertar")
    ));
}

#[test]
fn paridad_arriendo() {
    let f = fixture("paridad.json");
    let arriendo = |pid: i64, fin: f64| {
        Some(Arriendo {
            pid: pid as i32,
            fin,
        })
    };
    // No file: the old flock rules.
    assert!(matches!(decidir(None, 1000.0, true), Decision::SinArriendo));
    // Live lease in force: busy.
    assert!(matches!(
        decidir(arriendo(111, 1200.0).as_ref(), 1000.0, true),
        Decision::Vigente
    ));
    // Expired with a live owner: takeover, killed by the caller.
    assert!(matches!(
        decidir(arriendo(111, 200.0).as_ref(), 1000.0, true),
        Decision::Relevo(Causa::Vencido)
    ));
    // Dead owner, live lease: takeover without killing.
    assert!(matches!(
        decidir(arriendo(999, 1200.0).as_ref(), 1000.0, false),
        Decision::Relevo(Causa::DuenoMuerto)
    ));
    assert_eq!(adquirir(None, 1000.0, true, 60.0), Some(1060.0));
    assert_eq!(
        renovar(arriendo(222, 1060.0).as_ref(), 222, 1060.0, 1010.0, 60.0),
        f["plazo.renovar"].as_f64()
    );
    assert_eq!(
        renovar(arriendo(111, 1060.0).as_ref(), 222, 1060.0, 1010.0, 60.0),
        None
    );
    // Bridge decisions match the same table.
    let r = puente::atender(&json!({"op": "plazo.decidir", "ahora": 1000.0, "vivo": true}))
        .expect("op");
    assert_eq!(r["decision"], "sin");
    let r = puente::atender(&json!({
        "op": "plazo.decidir",
        "arriendo": {"pid": 111, "fin": 200.0},
        "ahora": 1000.0, "vivo": true
    }))
    .expect("op");
    assert_eq!(r["decision"], "relevo");
    assert_eq!(r["causa"], "plazo vencido");
    let r = puente::atender(&json!({
        "op": "plazo.adquirir", "ahora": 1000.0, "vivo": true, "plazo_s": 60.0
    }))
    .expect("op");
    assert_eq!(r["fin"], f["plazo.adquirir_fin"]);
    let r = puente::atender(&json!({
        "op": "plazo.renovar",
        "arriendo": {"pid": 222, "fin": 1060.0},
        "yo": 222, "fin": 1060.0, "ahora": 1010.0, "plazo_s": 60.0
    }))
    .expect("op");
    assert_eq!(r["nuevo"], f["plazo.renovar"]);
}

#[test]
fn paridad_reposo_macos() {
    let f = fixture("paridad.json");
    let texto = "2026-11-01 02:00:00 -0300 Sleep                   Entering Sleep state due to 'Idle': Using AC (Charge:100%) 120 secs\n\
         2026-11-01 02:05:00 -0300 Wake                    Wake from Normal Sleep [CDNVA] : Using AC\n\
         2026-11-01 03:00:00 -0300 Sleep                   Entering Sleep state due to 'Idle'\n\
         2026-11-01 03:10:00 -0300 DarkWake                 DarkWake from Normal Sleep [CDN] : Using AC\n\
         2026-11-01 03:12:00 -0300 Wake                    Wake from Normal Sleep [CDNVA] : Using AC\n\
         linea rota sin formato\n\
         2026-11-01 04:00:00 -0300 Sleep                   Entering Sleep state due to 'Lid'\n";
    let medidos = reposo_macos::parse_log(texto);
    assert_eq!(
        medidos.len(),
        f["macos.pares_n"].as_u64().expect("n") as usize
    );
    let duraciones: Vec<f64> = medidos.iter().map(|(a, b)| b - a).collect();
    for (medida, esperada) in duraciones
        .iter()
        .zip(f["macos.duraciones"].as_array().expect("duraciones").iter())
    {
        assert!(cerca(*medida, esperada.as_f64().expect("duracion")));
    }
    assert!(reposo_macos::parse_log("basura sin lineas\n").is_empty());
    let r = puente::atender(&json!({"op": "reposo.parse", "texto": texto})).expect("op");
    assert!(pares_cerca(&pares(&r["pares"]), &medidos));
    // `sysctl` fast path: same waketime reuses the cache, no `pmset`.
    let guardado = ("w1".to_string(), vec![(1.0, 2.0)]);
    let (salida, refrescar) =
        reposo_macos::seleccionar(Some("w1"), Some(guardado.clone()), vec![(9.0, 9.5)], 100.0);
    assert!(!refrescar);
    assert!(pares_cerca(&salida, &guardado.1));
    let (salida, refrescar) =
        reposo_macos::seleccionar(Some("w2"), Some(guardado), vec![(90.0, 95.0)], 100.0);
    assert!(refrescar);
    assert!(pares_cerca(&salida, &[(90.0, 95.0)]));
}

#[test]
fn paridad_json_acotado() {
    let f = fixture("paridad.json");
    let r = puente::atender(&json!({"op": "json.acotado", "texto": "{\"a\": 1}", "tope": 262144}))
        .expect("op");
    assert_eq!(r["valor"], f["tick.json_ok"]);
    let r = puente::atender(&json!({"op": "json.acotado", "texto": "{\"a\":", "tope": 262144}))
        .expect("op");
    assert!(r["valor"].is_null());
    let grande = "x".repeat(262145);
    let r = puente::atender(&json!({"op": "json.acotado", "texto": grande, "tope": 262144}))
        .expect("op");
    assert!(r["valor"].is_null());
    let r = puente::atender(&json!({
        "op": "json.cola",
        "texto": "{\"sid\": \"s1\"}\nno json\n{\"sid\": \"s2\", \"x\": 1}\n",
        "tope": 262144
    }))
    .expect("op");
    assert_eq!(r["filas"], f["tick.cola"]);
}

#[test]
fn paridad_aviso() {
    let f = fixture("aviso.json");
    let base = |caso: &str| {
        let (entrada, datos) = match caso {
            "sin_fila" => (
                json!({"ticket": "T1--x", "id": "T1--x--dev", "pm": "PM-uno", "project": "proj"}),
                json!({"pr_repo": "org/repo", "pr": 9, "pr_head": "b".repeat(40)}),
            ),
            _ => (
                json!({"ticket": "T1--x", "id": "T1--x--dev", "pm": "PM-uno", "project": "proj"}),
                json!({"pr_repo": "org/repo", "pr": 42, "pr_head": "a".repeat(40)}),
            ),
        };
        (entrada, datos)
    };
    let mut comun = HashMap::new();
    comun.insert(
        "corto",
        json!({"firmas": ["PM-uno"], "reporte": "/r/rep.txt", "token": "tok", "alcance": "alc"}),
    );
    comun.insert(
        "largo",
        json!({"firmas": ["PM-uno", "PM-dos"], "reporte": "/r/reporte-con-nombre-muy-largo-para-forzar-recorte.txt",
               "decisiones": "cambia el alcance del pedido sin pasar por el ticket",
               "atrasada": "atrasada 3 dias", "token": "tok", "alcance": "alcance-largo",
               "candados": "candados-ok firma ya"}),
    );
    comun.insert(
        "mirar",
        json!({"firmas": ["PM-uno"], "reporte": "/r/rep.txt",
               "decisiones": "fuera de ticket", "token": "tok", "alcance": "alc",
               "mirar": "la decision X"}),
    );
    comun.insert(
        "recorte",
        json!({"firmas": ["PM-uno", "PM-dos", "PM-tres"],
               "reporte": "/r/reporte-con-nombre-muy-largo-para-forzar-recorte.txt",
               "decisiones": "cambia el alcance del pedido sin pasar por el ticket y mueve la fecha",
               "atrasada": "atrasada 12 dias", "token": "tok",
               "alcance": "alcance-muy-largo-que-se-recorta-primero",
               "candados": "candados-ok firma ya"}),
    );
    for caso in ["corto", "largo", "mirar", "sin_fila", "recorte"] {
        let (entrada, datos) = base(caso);
        let clave = if caso == "sin_fila" { "corto" } else { caso };
        let mut carga = comun[clave].clone();
        carga["op"] = Value::String("aviso.linea".to_string());
        carga["entrada"] = entrada;
        carga["datos"] = datos;
        carga["filas"] = f["filas"].clone();
        let r = puente::atender(&carga).expect("op");
        assert_eq!(r["texto"], f[caso], "caso {caso}");
    }
}

#[test]
fn plazo_vence_y_escala_una_vez_entre_reinicios() {
    let dir = tempfile::tempdir().expect("tempdir");
    let estado = dir.path().join("plazos.json");
    // Simulated clock: the lease ends at 100, the process restarts at 150.
    let mut plazos = Plazos::cargar(&estado);
    plazos.registrar(vec![Plazo {
        id: "tick".to_string(),
        fin_base: 100.0,
        dueno: Some(1),
    }]);
    assert!(plazos.tick(50.0).is_empty());
    let acciones = plazos.tick(100.0);
    assert!(acciones.contains(&Accion::Vence("tick".to_string())));
    assert!(acciones.contains(&Accion::Escala("tick".to_string())));
    plazos.guardar(&estado).expect("guarda");
    // Restart: the persisted memory fires nothing again.
    let mut otros = Plazos::cargar(&estado);
    otros.registrar(vec![Plazo {
        id: "tick".to_string(),
        fin_base: 100.0,
        dueno: Some(1),
    }]);
    assert!(otros.tick(150.0).is_empty());
    assert!(otros.tick(10_000.0).is_empty());
}

#[test]
fn reposo_descuenta_el_vencimiento() {
    // 200 s asleep between ticks push the end 200 s forward.
    let mut plazos = Plazos::nuevos();
    plazos.registrar(vec![Plazo {
        id: "tick".to_string(),
        fin_base: 1000.0,
        dueno: None,
    }]);
    plazos.descontar_reposo(0.0, 500.0, &vec![(100.0, 300.0)]);
    assert!(plazos.tick(1100.0).is_empty());
    let acciones = plazos.tick(1200.0);
    assert!(acciones.contains(&Accion::Vence("tick".to_string())));
}

#[test]
fn autoexec_solo_ante_binario_nuevo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bin = dir.path().join("relay");
    let huella = dir.path().join("huella.json");
    std::fs::write(&bin, b"v1").expect("binario");
    // First run saves and keeps going: nothing to re-exec into.
    assert!(!autoexec::debe_autoexec(&bin, &huella));
    assert!(!autoexec::debe_autoexec(&bin, &huella));
    std::fs::write(&bin, b"v2").expect("binario nuevo");
    assert!(autoexec::debe_autoexec(&bin, &huella));
    // After re-exec the saved fingerprint matches again.
    assert!(!autoexec::debe_autoexec(&bin, &huella));
    let hash = autoexec::hash_de(&bin).expect("hash");
    assert!(hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn aviso_mirar_sin_preview() {
    // Shape contract (no fixture: the sweep path is machine-local).
    let r = puente::atender(&json!({
        "op": "aviso.linea",
        "entrada": {"ticket": "T", "id": "T--d", "pm": "P", "project": "proj"},
        "datos": {"pr_repo": "o/r", "pr": 1, "pr_head": "h"},
        "firmas": ["P"], "reporte": "/r", "token": "t", "alcance": "a",
        "mirar": "m", "root": "/tmp/x", "barrido": "/s/sweep.py",
        "filas": []
    }))
    .expect("op");
    let texto = r["texto"].as_str().expect("texto");
    // PREVIEW-FUERA: the notice names what to look at, never a preview command.
    assert!(texto.contains("Qué mirar con sesión: m"), "{texto}");
    assert!(!texto.contains("Preview:"), "{texto}");
    assert!(texto.ends_with(" t"), "{texto}");
}

#[test]
fn argv_relay_forma() {
    let r = puente::atender(&json!({
        "op": "argv.relay", "ruta": "/s/relay.py",
        "modulo": "barrido", "args": ["--fondo"]
    }))
    .expect("op");
    assert_eq!(
        r["argv"],
        json!(["python3", "/s/relay.py", "barrido", "--fondo"])
    );
    let r = puente::atender(&json!({"op": "argv.relay", "negado": true})).expect("op");
    assert!(r["argv"].is_null());
}
