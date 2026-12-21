//! Criterios de RUST-20: concurrencia, rechazo limpio, atomicidad y latido.
//!
//! Todo corre sobre `tempdir`: prohibido tocar datos reales.
#![allow(clippy::expect_used)]

use relay_core::entorno::testkit::FakeClock;
use relay_core::entorno::Reloj;
use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, Evento};
use relay_core::ids::{IntentoId, PedidoId, Sha, Ticket};
use relay_log::{conectar, es_reservado, registrar, registrar_latido, Origen, TIPO_LATIDO_CHECK};
use std::path::Path;
use std::sync::{Arc, Barrier};

fn reloj() -> String {
    FakeClock("2026-12-02T00:00:00Z")
        .ahora()
        .as_str()
        .to_string()
}

fn sha(n: u64) -> Sha {
    Sha::nuevo(format!("{n:040x}")).expect("sha de prueba")
}

fn lanzado(pedido: &str, intento: &str, n: u64) -> Evento {
    Evento::Lanzado {
        pedido: PedidoId::nuevo(pedido.to_string()).expect("pedido de prueba"),
        intento: IntentoId::nuevo(intento.to_string()).expect("intento de prueba"),
        base: sha(n),
        rama: format!("dev/{pedido}"),
        actor: Actor::nuevo("test").expect("actor de prueba"),
        en: relay_core::evento::Instante::nuevo(reloj()).expect("instante de prueba"),
    }
}

fn sembrar(base: &mut rusqlite::Connection, pedido: &str) {
    let id = PedidoId::nuevo(pedido.to_string()).expect("pedido de prueba");
    let ticket = Ticket::nuevo(pedido.to_string()).expect("ticket de prueba");
    let semilla = Pedido::nuevo(id, ticket, format!("dev/{pedido}"));
    let tx = base
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .expect("tx de siembra");
    relay_log::sembrar(&tx, &semilla, &reloj()).expect("siembra");
    tx.commit().expect("commit de siembra");
}

fn contar(base: &rusqlite::Connection, tabla: &str) -> i64 {
    base.query_row(&format!("SELECT COUNT(*) FROM {tabla}"), [], |fila| {
        fila.get(0)
    })
    .expect("conteo")
}

fn abrir(ruta: &Path) -> rusqlite::Connection {
    conectar(ruta).expect("la base abre")
}

/// Criterio 1: dos hilos x 500 eventos no pierden nada ni rompen proyecciones.
#[test]
fn dos_hilos_quinientos_eventos_sin_perdidas() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ruta = tmp.path().join("eventos.db");
    abrir(&ruta);
    let ruta = Arc::new(ruta);
    let barrera = Arc::new(Barrier::new(2));
    std::thread::scope(|s| {
        for hilo in 0..2 {
            let ruta = Arc::clone(&ruta);
            let barrera = Arc::clone(&barrera);
            s.spawn(move || {
                let mut base = abrir(&ruta);
                barrera.wait();
                for n in 0..500 {
                    let id = format!("h{hilo}-p{n:04}");
                    sembrar(&mut base, &id);
                    let evento = lanzado(&id, &format!("i{hilo}-{n:04}"), n);
                    registrar(&mut base, &evento, &format!("origen-h{hilo}-{n}"), None)
                        .expect("registra");
                }
            });
        }
    });
    let base = abrir(&ruta);
    assert_eq!(contar(&base, "eventos"), 1000, "sin eventos perdidos");
    assert_eq!(contar(&base, "pedidos"), 1000, "una proyeccion por pedido");
    let id = PedidoId::nuevo("h1-p0499".to_string()).expect("id");
    let pedido = relay_log::leer(&base, &id).expect("lee").expect("existe");
    assert_eq!(*pedido.estado(), Estado::Encolado, "proyeccion consistente");
}

/// Criterio 2: un rechazo no deja ninguna fila nueva.
#[test]
fn rechazo_sin_filas_nuevas() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ruta = tmp.path().join("eventos.db");
    let mut base = abrir(&ruta);
    sembrar(&mut base, "p1");
    let primero = lanzado("p1", "i1", 1);
    registrar(&mut base, &primero, "origen-1", None).expect("el primero entra");
    assert_eq!(contar(&base, "eventos"), 1);
    // Segundo Lanzado: la tabla lo rechaza (ya esta encolado).
    let duplicado = lanzado("p1", "i1", 1);
    let error = registrar(&mut base, &duplicado, "origen-2", None).expect_err("rechaza");
    assert!(error.to_string().contains("transicion invalida"), "{error}");
    assert_eq!(contar(&base, "eventos"), 1, "sin filas del rechazo");
    assert_eq!(contar(&base, "outbox"), 0, "sin avisos del rechazo");
    let id = PedidoId::nuevo("p1".to_string()).expect("id");
    let pedido = relay_log::leer(&base, &id).expect("lee").expect("existe");
    assert_eq!(*pedido.estado(), Estado::Encolado, "proyeccion intacta");
}

/// Criterio 3: matar a mitad (tx sin commit) no deja estado parcial.
#[test]
fn corte_a_mitad_se_revierte() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ruta = tmp.path().join("eventos.db");
    let mut base = abrir(&ruta);
    sembrar(&mut base, "p1");
    {
        let tx = base
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .expect("tx");
        tx.execute(
            "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
             VALUES('p1', 'i9', 'Lanzado', '{}', 'test', '2026-12-02T00:00:00Z', 'corte')",
            [],
        )
        .expect("inserta");
        tx.rollback().expect("corte: revierte");
    }
    assert_eq!(contar(&base, "eventos"), 0, "el corte no deja filas");
    let id = PedidoId::nuevo("p1".to_string()).expect("id");
    let pedido = relay_log::leer(&base, &id).expect("lee").expect("existe");
    assert_eq!(*pedido.estado(), Estado::Alta, "proyeccion sin tocar");
}

/// M-26/M-95: el latido tiene tipo propio, no toca la proyeccion y el fondo
/// no puede usarlo.
#[test]
fn latido_reservado_fuera_del_fondo() {
    assert!(es_reservado("check.tick"), "el latido esta reservado");
    assert!(!es_reservado("Lanzado"), "el fondo no esta reservado");
    let tmp = tempfile::tempdir().expect("tempdir");
    let ruta = tmp.path().join("eventos.db");
    let mut base = abrir(&ruta);
    let id = registrar_latido(&mut base, "check", "reloj", &reloj(), "latido-1")
        .expect("el latido entra");
    assert!(id > 0, "devuelve el id del latido");
    assert_eq!(contar(&base, "eventos"), 1);
    assert_eq!(contar(&base, "pedidos"), 0, "sin proyeccion del latido");
    let tipo: String = base
        .query_row("SELECT tipo FROM eventos WHERE id = ?1", [id], |fila| {
            fila.get(0)
        })
        .expect("lee el tipo");
    assert_eq!(tipo, TIPO_LATIDO_CHECK, "tipo propio del check");
}

/// ORIGEN-EN-LA-ESCRITURA: dos conexiones registran a la vez con el mismo
/// prefijo numerado; las dos entran y sus orígenes difieren, porque el
/// número se lee dentro de la transacción de cada escritura y no antes.
#[test]
fn mismo_prefijo_numerado_en_dos_hilos_no_colisiona() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ruta = tmp.path().join("eventos.db");
    abrir(&ruta);
    let ruta = Arc::new(ruta);
    let barrera = Arc::new(Barrier::new(2));
    std::thread::scope(|s| {
        for hilo in 0..2 {
            let ruta = Arc::clone(&ruta);
            let barrera = Arc::clone(&barrera);
            s.spawn(move || {
                let mut base = abrir(&ruta);
                let id = format!("h{hilo}-origen");
                sembrar(&mut base, &id);
                let evento = lanzado(&id, &format!("i{hilo}"), 1);
                barrera.wait();
                registrar(&mut base, &evento, Origen::numerado("mismo-prefijo"), None)
                    .expect("las dos escrituras entran");
            });
        }
    });
    let base = abrir(&ruta);
    let mut consulta = base
        .prepare("SELECT origen FROM eventos ORDER BY pedido")
        .expect("consulta de orígenes");
    let filas = consulta
        .query_map([], |fila| fila.get::<_, String>(0))
        .expect("filas de orígenes");
    let origenes: Vec<String> = filas.collect::<Result<_, _>>().expect("orígenes");
    assert_eq!(origenes.len(), 2, "un evento por hilo: {origenes:?}");
    assert_ne!(
        origenes[0], origenes[1],
        "mismo prefijo, orígenes distintos: {origenes:?}"
    );
    for origen in &origenes {
        assert!(
            origen.starts_with("mismo-prefijo#"),
            "el número va tras el prefijo: {origen}"
        );
    }
}
