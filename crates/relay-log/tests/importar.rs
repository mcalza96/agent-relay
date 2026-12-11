//! Criterios de RUST-21: paridad con Python, idempotencia, informe y autoimporte.
//!
//! Todo corre sobre `tempdir`: las fixtures se copian, nunca se tocan datos reales.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::entorno::testkit::FalsoReloj;
use relay_core::entorno::Reloj;
use relay_core::estado::Pedido;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{IntentoId, PedidoId, SesionId};
use relay_log::{conectar, importar, importar_seco, registrar, ruta_db};
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// Fixture recortada (18 pedidos, sin datos privados): se materializa en `tempdir`.
const FIRMAS: &str = r#"{"fecha": "2026-12-01T11:00:00Z", "por": "po", "pr": 902, "sha": "cccccccccccccccccccccccccccccccccccccccc"}
{"fecha": "2026-12-01T11:05:00Z", "por": "tecnica", "pr": 903, "sha": "9999999999999999999999999999999999999999"}"#;
const GATES: &str = r#"{"pr": 901, "proyecto": "fixture", "resultado": "ok", "sha": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "tests": {"corridos": 10, "errores": 0, "fallidos": 0}}
{"pr": 902, "proyecto": "fixture", "resultado": "ok", "sha": "cccccccccccccccccccccccccccccccccccccccc", "tests": {"corridos": 12, "errores": 0, "fallidos": 0}}
{"pr": 904, "proyecto": "fixture", "resultado": "rojo", "sha": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"}"#;
const LOG: &str = r#"{"id": "FIX-SUFIJO-CLAIM", "status": "launching"}"#;
const RECIBOS: &[(&str, &str)] = &[
    (
        "FIX-BLOQUEADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-BLOQUEADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-BLOQUEADO", "status": "bloqueado", "ticket": "FIX-BLOQUEADO"}"#,
    ),
    (
        "FIX-CERRADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-CERRADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-CERRADO", "pr": 905, "pr_head": "7777777777777777777777777777777777777777", "status": "closed", "ticket": "FIX-CERRADO"}"#,
    ),
    (
        "FIX-DESCARTADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-DESCARTADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-DESCARTADO", "status": "descartado", "ticket": "FIX-DESCARTADO"}"#,
    ),
    (
        "FIX-EN-GATE.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-EN-GATE", "created": "2026-12-01T00:00:00Z", "id": "FIX-EN-GATE", "status": "en_gate", "ticket": "FIX-EN-GATE"}"#,
    ),
    (
        "FIX-ENCOLADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-ENCOLADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-ENCOLADO", "status": "encolado", "ticket": "FIX-ENCOLADO"}"#,
    ),
    (
        "FIX-ENTREGADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-ENTREGADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-ENTREGADO", "status": "delivered", "ticket": "FIX-ENTREGADO"}"#,
    ),
    (
        "FIX-EXCEPCION.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-EXCEPCION", "created": "2026-12-01T00:00:00Z", "excepcion": "gate interrumpido", "id": "FIX-EXCEPCION", "status": "delivered", "ticket": "FIX-EXCEPCION"}"#,
    ),
    (
        "FIX-FIRMADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-FIRMADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-FIRMADO", "pr": 902, "pr_head": "cccccccccccccccccccccccccccccccccccccccc", "status": "delivered", "ticket": "FIX-FIRMADO"}"#,
    ),
    (
        "FIX-INTEGRADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-INTEGRADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-INTEGRADO", "linea_integrada": "dddddddddddddddddddddddddddddddddddddddd", "pr": 904, "pr_head": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee", "status": "delivered", "ticket": "FIX-INTEGRADO"}"#,
    ),
    (
        "FIX-LANZADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-LANZADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-LANZADO", "status": "lanzado", "ticket": "FIX-LANZADO"}"#,
    ),
    (
        "FIX-MERGEADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-MERGEADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-MERGEADO", "merged_at": "2026-12-01T10:00:00Z", "pr": 903, "pr_head": "9999999999999999999999999999999999999999", "status": "delivered", "ticket": "FIX-MERGEADO"}"#,
    ),
    (
        "FIX-REGISTRADO.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-REGISTRADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-REGISTRADO", "pr": 901, "pr_head": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "status": "delivered", "ticket": "FIX-REGISTRADO"}"#,
    ),
    (
        "FIX-SIN-ENTREGA.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-SIN-ENTREGA", "created": "2026-12-01T00:00:00Z", "id": "FIX-SIN-ENTREGA", "status": "sin_entrega", "ticket": "FIX-SIN-ENTREGA"}"#,
    ),
    (
        "FIX-SUFIJO-BLOQUEADO.json.blocked",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-SUFIJO-BLOQUEADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-SUFIJO-BLOQUEADO", "status": "bloqueado", "ticket": "FIX-SUFIJO-BLOQUEADO"}"#,
    ),
    (
        "FIX-SUFIJO-CLAIM.json.claim",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-SUFIJO-CLAIM", "created": "2026-12-01T00:00:00Z", "id": "FIX-SUFIJO-CLAIM", "status": "encolado", "ticket": "FIX-SUFIJO-CLAIM"}"#,
    ),
    (
        "FIX-SUFIJO-DESCARTADO.json.discarded",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-SUFIJO-DESCARTADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-SUFIJO-DESCARTADO", "status": "descartado", "ticket": "FIX-SUFIJO-DESCARTADO"}"#,
    ),
    (
        "FIX-SUFIJO-JSON.json",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-SUFIJO-JSON", "created": "2026-12-01T00:00:00Z", "id": "FIX-SUFIJO-JSON", "status": "encolado", "ticket": "FIX-SUFIJO-JSON"}"#,
    ),
    (
        "FIX-SUPERSEDED.delivery",
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-SUPERSEDED", "created": "2026-12-01T00:00:00Z", "id": "FIX-SUPERSEDED", "status": "superseded", "ticket": "FIX-SUPERSEDED"}"#,
    ),
];

/// `tmp/gestion/inbox/.lanzar` + `tmp/gestion/.sesiones`, sin datos reales.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let lanzar = gestion.join("inbox/.lanzar");
    let sesiones = gestion.join(".sesiones");
    fs::create_dir_all(&lanzar).expect("lanzar");
    fs::create_dir_all(&sesiones).expect("sesiones");
    for (nombre, datos) in RECIBOS {
        fs::write(lanzar.join(nombre), datos).expect("recibo");
    }
    fs::write(lanzar.join("log"), LOG).expect("log");
    fs::write(sesiones.join("aprobaciones.jsonl"), FIRMAS).expect("firmas");
    fs::write(sesiones.join("gates.jsonl"), GATES).expect("gates");
    (tmp, gestion.join("inbox"))
}

fn conteo(base: &Connection, tabla: &str) -> i64 {
    base.query_row(&format!("SELECT COUNT(*) FROM {tabla}"), [], |fila| {
        fila.get(0)
    })
    .expect("conteo")
}

fn estados(base: &Connection) -> String {
    let mut consulta = base
        .prepare("SELECT id, datos FROM pedidos")
        .expect("consulta");
    let filas = consulta
        .query_map([], |fila| {
            Ok((fila.get::<_, String>(0)?, fila.get::<_, String>(1)?))
        })
        .expect("filas");
    let mut mapa = BTreeMap::new();
    for fila in filas {
        let (id, datos) = fila.expect("fila");
        let pedido: Pedido = serde_json::from_str(&datos).expect("pedido");
        mapa.insert(id, pedido.estado().nombre().to_string());
    }
    serde_json::to_string_pretty(&mapa).expect("json") + "\n"
}

/// Criterio 1: snapshot capturado con `worktree.state_store.estado` (antes `dw.estado`).
#[test]
fn estados_proyectados_iguales_a_python() {
    let (_tmp, inbox) = fixture();
    let mut base = conectar(&ruta_db(&inbox)).expect("base");
    let informe = importar(&mut base, &inbox).expect("importa");
    assert!(informe.sin_mapear.is_empty(), "{:?}", informe.sin_mapear);
    let estados = estados(&base);
    insta::assert_snapshot!(estados, @r###"
    {
      "FIX-BLOQUEADO": "Detenido",
      "FIX-CERRADO": "Cerrado",
      "FIX-DESCARTADO": "Descartado",
      "FIX-EN-GATE": "Entregado",
      "FIX-ENCOLADO": "Encolado",
      "FIX-ENTREGADO": "Entregado",
      "FIX-EXCEPCION": "Caido",
      "FIX-FIRMADO": "Firmada",
      "FIX-INTEGRADO": "Mergeado",
      "FIX-LANZADO": "Trabajando",
      "FIX-MERGEADO": "Mergeado",
      "FIX-REGISTRADO": "PrAbierta",
      "FIX-SIN-ENTREGA": "Caido",
      "FIX-SUFIJO-BLOQUEADO": "Detenido",
      "FIX-SUFIJO-CLAIM": "Trabajando",
      "FIX-SUFIJO-DESCARTADO": "Descartado",
      "FIX-SUFIJO-JSON": "Encolado",
      "FIX-SUPERSEDED": "Devuelto"
    }
    "###);
}

/// Criterio 2: la segunda pasada no duplica eventos ni proyecciones.
#[test]
fn importar_dos_veces_no_duplica() {
    let (_tmp, inbox) = fixture();
    let mut base = conectar(&ruta_db(&inbox)).expect("base");
    let primero = importar(&mut base, &inbox).expect("primera");
    let eventos = conteo(&base, "eventos");
    let proyecciones = conteo(&base, "pedidos");
    let segundo = importar(&mut base, &inbox).expect("segunda");
    assert_eq!(conteo(&base, "eventos"), eventos, "sin duplicados");
    assert_eq!(conteo(&base, "pedidos"), proyecciones, "proyeccion estable");
    assert_eq!(segundo.eventos, 0, "nada nuevo en la segunda pasada");
    assert_eq!(primero.lineas, segundo.lineas, "mismas líneas mapeadas");
    assert!(eventos >= primero.lineas as i64, "una fila por línea");
}

/// Criterio 3: la fixture completa no deja nada sin mapear (ni en seco).
#[test]
fn informe_cero_sin_mapear() {
    let (_tmp, inbox) = fixture();
    let informe = importar_seco(&inbox).expect("seco");
    assert!(informe.sin_mapear.is_empty(), "{:?}", informe.sin_mapear);
    assert_eq!(informe.pedidos, 18, "18 pedidos en la fixture");
    assert!(!ruta_db(&inbox).exists(), "--seco no crea la base");
}

/// Lo que no mapea se informa con su `origen` y no se inventa como evento.
#[test]
fn sin_mapear_va_al_informe() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let lanzar = gestion.join("inbox/.lanzar");
    let sesiones = gestion.join(".sesiones");
    fs::create_dir_all(&lanzar).expect("lanzar");
    fs::create_dir_all(&sesiones).expect("sesiones");
    fs::write(
        sesiones.join("aprobaciones.jsonl"),
        "{\"pr\":1,\"sha\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"por\":\"dev\"}\n",
    )
    .expect("firma de rol no aceptado");
    fs::write(
        sesiones.join("gates.jsonl"),
        "{\"pr\":1,\"sha\":\"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\",\"resultado\":\"nuevo\"}\n",
    )
    .expect("gate");
    let inbox = gestion.join("inbox");
    let informe = importar_seco(&inbox).expect("seco");
    let origenes: Vec<_> = informe
        .sin_mapear
        .iter()
        .map(|f| f.origen.as_str())
        .collect();
    assert!(
        origenes.contains(&".sesiones/aprobaciones.jsonl#1"),
        "{origenes:?}"
    );
    assert!(
        origenes.contains(&".sesiones/gates.jsonl#1"),
        "{origenes:?}"
    );
    assert_eq!(informe.lineas, 0, "nada inventado");
}

/// `registrar` con la base vacía importa antes del primer evento.
#[test]
fn registrar_importa_si_la_base_esta_vacia() {
    let (_tmp, inbox) = fixture();
    let mut base = conectar(&ruta_db(&inbox)).expect("base");
    assert_eq!(conteo(&base, "eventos"), 0);
    let en = FalsoReloj("2026-12-02T00:00:00Z").ahora();
    let evento = Evento::Arrancado {
        pedido: PedidoId::nuevo("FIX-ENCOLADO".to_string()).expect("id"),
        intento: IntentoId::nuevo("I-1".to_string()).expect("intento"),
        sesion: SesionId::nuevo("ses-test".to_string()).expect("sesion"),
        actor: Actor::nuevo("test").expect("actor"),
        en: Instante::nuevo(en.as_str()).expect("instante"),
    };
    registrar(&mut base, &evento, "origen-nuevo", None).expect("registra");
    assert!(conteo(&base, "eventos") > 1, "importó antes del evento");
}

/// FUENTE-UNICA-R1: archived `.delivery` files enter the `recibos` table
/// (documents only, never events); a rerun adds nothing; the live file wins
/// over the archived one and a native projection wins over any import.
#[test]
fn archivo_delivery_enters_recibos_and_rerun_adds_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    let lanzar = inbox.join(".lanzar");
    let archivo = lanzar.join("archivo").join("2026-11");
    fs::create_dir_all(&archivo).expect("archivo");
    fs::create_dir_all(gestion.join(".sesiones")).expect("sesiones");
    let live = r#"{"id": "T-BOTH--PM-x--1", "status": "delivered", "pr": 7, "pr_head": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "ticket": "T-BOTH"}"#;
    let old = r#"{"id": "T-BOTH--PM-x--1", "status": "closed", "pr": 7, "pr_head": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "ticket": "T-BOTH"}"#;
    let only = r#"{"id": "T-OLD--PM-x--1", "status": "delivered", "pr": 7, "pr_head": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "linea": "n", "ticket": "T-OLD"}"#;
    fs::write(lanzar.join("T-BOTH--PM-x--1.delivery"), live).expect("live");
    fs::write(archivo.join("T-BOTH--PM-x--1.delivery"), old).expect("old");
    fs::write(archivo.join("T-OLD--PM-x--1.delivery"), only).expect("only");
    let mut base = conectar(&ruta_db(&inbox)).expect("base");
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![
            "T-NAT--PM-x--1",
            r#"{"id": "T-NAT--PM-x--1", "status": "delivered"}"#,
            "h",
            ".delivery",
            "2026-12-10T00:00:00Z",
        ],
    )
    .expect("nativa");
    fs::write(
        lanzar.join("T-NAT--PM-x--1.delivery"),
        r#"{"id": "T-NAT--PM-x--1", "status": "closed", "pr": 7, "pr_head": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
    )
    .expect("nat");
    let filas = |base: &Connection| {
        let mut consulta = base
            .prepare("SELECT id, datos FROM recibos ORDER BY id")
            .expect("consulta");
        consulta
            .query_map([], |fila| {
                let id: String = fila.get(0)?;
                let datos: String = fila.get(1)?;
                Ok((id, datos))
            })
            .expect("filas")
            .collect::<Result<BTreeMap<String, String>, _>>()
            .expect("mapa")
    };
    let primero = importar(&mut base, &inbox).expect("primera");
    assert!(primero.sin_mapear.is_empty(), "{:?}", primero.sin_mapear);
    let antes = filas(&base);
    assert_eq!(antes.len(), 3, "{antes:?}");
    let estado = |id: &str| {
        let datos: serde_json::Value =
            serde_json::from_str(antes.get(id).expect("fila")).expect("json");
        datos
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(estado("T-BOTH--PM-x--1"), "delivered", "live wins");
    assert_eq!(estado("T-OLD--PM-x--1"), "delivered", "archived-only lands");
    assert_eq!(estado("T-NAT--PM-x--1"), "delivered", "native wins");
    let segundo = importar(&mut base, &inbox).expect("segunda");
    assert_eq!(segundo.eventos, 0, "rerun adds no events");
    assert_eq!(filas(&base), antes, "rerun adds no rows");
    assert_eq!(
        relay_log::pedidos_de_pr(&base, 7).expect("pr"),
        vec!["T-BOTH--PM-x--1".to_string(), "T-OLD--PM-x--1".to_string()],
    );
    assert!(relay_log::vivos(&base)
        .expect("vivos")
        .contains(&"T-OLD--PM-x--1".to_string()));
    let linea = relay_log::recibos_de_linea(&base, "n").expect("linea");
    assert_eq!(linea.len(), 1, "{linea:?}");
    assert_eq!(linea[0].id, "T-OLD--PM-x--1");
}
