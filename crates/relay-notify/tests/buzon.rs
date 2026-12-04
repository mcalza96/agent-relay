//! Criterios de RUST-30 sobre fixtures: paridad con Python, ID monotono y
//! dedup por clave. Nada toca datos reales; todo corre en `tempdir`.
#![allow(clippy::expect_used)]

use relay_notify::{check, numero, Buzon, Envio};
use std::collections::HashSet;
use std::env;
use std::path::Path;
use std::process::Command;

const CUANDO: &str = "2026-12-04 10:00 +0000";

fn temporal(nombre: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(nombre)
        .tempdir()
        .expect("tempdir de prueba")
}

fn enviar(buzon: &Buzon, sender: &str, texto: &str, pedido: &str) -> String {
    buzon
        .send(&Envio {
            sender,
            texto,
            when: CUANDO,
            pedido,
            evento: None,
        })
        .expect("envio")
        .id
}

/// Captura de `messaging.store.send/read/ack` sobre el buzón fixture.
#[test]
fn paridad_send_leer_ack() {
    let dir = temporal("avisos-paridad-");
    let root = dir.path();
    let buz = Buzon::nuevo(root, "PM-rust").expect("buzon");

    assert_eq!(enviar(&buz, "dev-A", "[encargo] haz la cosa", "T1"), "M-1");
    assert_eq!(enviar(&buz, "dev-B", "[aviso] listo el informe", "T2"), "M-2");
    insta::assert_snapshot!("archivo_tras_send", std::fs::read_to_string(buz.ruta()).expect("archivo"));

    let redactado = |texto: String| texto.replace(&root.display().to_string(), "<ROOT>");
    insta::assert_snapshot!("leer_no_leidos", redactado(buz.leer(false).expect("leer")));
    insta::assert_snapshot!("leer_todos", redactado(buz.leer(true).expect("leer todos")));

    let id1 = vec!["M-1".to_string()];
    assert!(buz.ack(&id1, CUANDO, "PM-rust").expect("ack").is_empty());
    insta::assert_snapshot!("archivo_tras_ack", std::fs::read_to_string(buz.ruta()).expect("archivo"));
    insta::assert_snapshot!("leer_tras_ack", redactado(buz.leer(false).expect("leer")));
    assert_eq!(
        buz.ack(&["M-404".to_string()], CUANDO, "PM-rust").expect("ack"),
        vec!["M-404".to_string()]
    );
}

/// Captura de `messaging.mailbox.check` sobre un buzón con duplicado, fecha
/// ilegible y un aviso viejo.
#[test]
fn paridad_check() {
    let dir = temporal("avisos-check-");
    let root = dir.path();
    std::fs::write(
        root.join("PM-rust.md"),
        "# Inbox of PM-rust\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | dev-A | 2026-12-04 10:00 +0000 | [encargo] viejo | unread |\n\
         | M-1 | dev-B | 2026-12-04 10:00 +0000 | [aviso] duplicado | unread |\n\
         | M-2 | dev-C | no-es-fecha | [aviso] mala fecha | unread |\n\
         | M-3 | dev-D | 2026-12-04 10:00 +0000 | [aviso] leido | 2026-12-04 11:00 +0000 |\n",
    )
    .expect("fixture");
    insta::assert_snapshot!(
        "check_cuatro_horas",
        check(root, 4.0, "2026-12-04 12:00 +0000").expect("check").join("\n")
    );
    insta::assert_snapshot!(
        "check_una_hora",
        check(root, 1.0, "2026-12-04 12:00 +0000").expect("check").join("\n")
    );
}

#[test]
fn reenvio_misma_clave_deja_una_fila() {
    let dir = temporal("avisos-dedup-");
    let buz = Buzon::nuevo(dir.path(), "PM-rust").expect("buzon");
    let envio = Envio {
        sender: "dev-A",
        texto: "[aviso] informe listo",
        when: CUANDO,
        pedido: "RUST-30",
        evento: None,
    };
    let primero = buz.send(&envio).expect("primer envio");
    let segundo = buz.send(&envio).expect("reenvio");
    assert!(!primero.duplicado && segundo.duplicado);
    assert_eq!(primero.id, segundo.id);
    assert_eq!(buz.mensajes().expect("mensajes").len(), 1);
    let otro = Envio {
        sender: "dev-A",
        texto: "[aviso] otro informe",
        ..envio
    };
    assert_ne!(buz.send(&otro).expect("otro").id, primero.id);
    assert_eq!(buz.mensajes().expect("mensajes").len(), 2);
}

/// Proceso worker: lo lanza `mil_envios_cuatro_procesos` cuatro veces.
#[test]
fn worker_envios() {
    let Ok(root) = env::var("RELAY_AVISOS_WORKER_ROOT") else {
        return;
    };
    let n: usize = env::var("RELAY_AVISOS_WORKER_N")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let prefijo = env::var("RELAY_AVISOS_WORKER_PRE").unwrap_or_default();
    let buz = Buzon::nuevo(Path::new(&root), "PM-rust").expect("buzon del worker");
    for i in 0..n {
        let texto = format!("[aviso] {prefijo}-{i}");
        enviar(&buz, "dev-A", &texto, "RUST-30");
    }
}

#[test]
fn mil_envios_cuatro_procesos() {
    let dir = temporal("avisos-concurrencia-");
    let root = dir.path().to_string_lossy().to_string();
    for proceso in 0..4 {
        let estado = Command::new(env::current_exe().expect("binario de tests"))
            .args(["--exact", "worker_envios", "--nocapture"])
            .env("RELAY_AVISOS_WORKER_ROOT", &root)
            .env("RELAY_AVISOS_WORKER_PRE", format!("p{proceso}"))
            .env("RELAY_AVISOS_WORKER_N", "250")
            .status()
            .expect("worker");
        assert!(estado.success(), "el worker {proceso} falló");
    }
    let buz = Buzon::nuevo(dir.path(), "PM-rust").expect("buzon");
    let mensajes = buz.mensajes().expect("mensajes");
    assert_eq!(mensajes.len(), 1000);
    let numeros: Vec<i64> = mensajes.iter().filter_map(|m| numero(&m.id)).collect();
    assert_eq!(numeros.len(), 1000);
    assert_eq!(numeros.iter().copied().collect::<HashSet<_>>().len(), 1000);
    assert!(numeros.windows(2).all(|par| par[0] < par[1]), "IDs no crecientes");
}
