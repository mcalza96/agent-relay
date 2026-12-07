//! Preview identity and stop over the fake `ps`/`lsof`/`kill` (RUST-66).
//! Replaces `scripts/tests/unit/worktree/test_preview_process.py`.
#![allow(clippy::unwrap_used)]

use relay_core::testkit::{FalsoPid, FalsosPuertos};
use relay_request::preview::{self, ErrorPreview, ESPERA_CIERRE_S};
use serde_json::{json, Value};

const ES: &str = "sáb.  7 nov 23:42:58 2026";
const EN: &str = "Sat Nov  7 23:42:58 2026";

fn previo(started: &str) -> Value {
    json!({"pid": 1234, "started": started, "cwd": "/preview", "port": 3106, "sha": "a".repeat(40)})
}

fn proceso(inicio: &str, grupo: u32, puerto: Option<u16>) -> FalsoPid {
    FalsoPid {
        inicio: inicio.into(),
        cwd: "/preview".into(),
        grupo,
        escucha: puerto
            .map(|p| vec![(p, format!("127.0.0.1:{p}"))])
            .unwrap_or_default(),
        terco: false,
    }
}

#[test]
fn pid_reutilizado_no_recibe_senal() {
    let mut p =
        FalsosPuertos::default().con(1234, proceso("Sat Nov  7 23:50:00 2026", 1234, Some(3106)));
    assert_eq!(
        preview::detener(&mut p, &previo(ES)),
        Err(ErrorPreview::Reutilizado)
    );
    assert!(p.senales.is_empty());
}

#[test]
fn listener_de_otro_grupo_no_recibe_senal() {
    let mut p = FalsosPuertos::default()
        .con(1234, proceso(EN, 1234, Some(3106)))
        .con(999, proceso(EN, 999, Some(3106)));
    assert_eq!(
        preview::detener(&mut p, &previo(ES)),
        Err(ErrorPreview::Ajeno)
    );
    assert!(p.senales.is_empty());
}

#[test]
fn terminando_no_autoriza_el_cierre_y_no_escala() {
    let mut terco = proceso(EN, 1234, Some(3106));
    terco.terco = true;
    let mut p = FalsosPuertos::default().con(1234, terco);
    assert_eq!(
        preview::detener(&mut p, &previo(ES)),
        Err(ErrorPreview::Activo)
    );
    assert_eq!(p.senales, vec![(1234, false)]);
}

#[test]
fn muerto_con_puerto_libre_es_idempotente() {
    let mut p = FalsosPuertos::default();
    preview::detener(&mut p, &previo(ES)).unwrap();
    assert!(p.senales.is_empty());
}

#[test]
fn pid_muerto_con_listener_ajeno_no_envia_senal() {
    let mut p = FalsosPuertos::default().con(999, proceso(EN, 999, Some(3106)));
    preview::detener(&mut p, &previo(ES)).unwrap();
    assert!(p.senales.is_empty());
}

#[test]
fn ingles_y_espanol_son_la_misma_identidad_en_ambas_direcciones() {
    let punto = "sáb.  7 nov. 23:42:58 2026";
    for (vivo, registrado) in [(EN, ES), (ES, EN), (EN, punto), (punto, EN)] {
        let p = FalsosPuertos::default().con(1234, proceso(vivo, 1234, None));
        assert!(
            preview::viva(&p, &previo(registrado)).unwrap(),
            "{vivo} vs {registrado}"
        );
    }
}

#[test]
fn fecha_cwd_o_pid_distintos_rechazan_la_identidad() {
    let base = preview::Identidad {
        pid: 1234,
        started: EN.into(),
        cwd: "/preview".into(),
    };
    for started in [
        "Sat Nov  7 23:42:59 2026",
        "Sat Nov  7 23:43:58 2026",
        "Sat Nov  7 22:42:58 2026",
        "Sun Nov  8 23:42:58 2026",
        "Wed Oct  7 23:42:58 2026",
        "Fri Nov  7 23:42:58 2025",
    ] {
        let o = preview::Identidad {
            started: started.into(),
            ..base.clone()
        };
        assert!(!preview::misma(Some(&o), &previo(ES)), "{started}");
    }
    let otro_cwd = preview::Identidad {
        cwd: "/otro".into(),
        ..base.clone()
    };
    assert!(!preview::misma(Some(&otro_cwd), &previo(ES)));
    let otro_pid = preview::Identidad { pid: 999, ..base };
    assert!(!preview::misma(Some(&otro_pid), &previo(ES)));
}

#[test]
fn fechas_desconocidas_ambiguas_o_invalidas_fallan_cerrado() {
    for started in [
        "original",
        "07/11/2026 23:42:58",
        "Sat 11 7 23:42:58 2026",
        "Sat Nov 31 23:42:58 2026",
        "Sun Nov 7 23:42:58 2026",
        "Sat Nov 7 24:42:58 2026",
        "Sat Nov 7 23:60:58 2026",
    ] {
        assert_eq!(preview::iniciado(started), None, "{started}");
        let mut p = FalsosPuertos::default().con(1234, proceso(started, 1234, Some(3106)));
        assert!(!preview::viva(&p, &previo(started)).unwrap());
        assert_eq!(
            preview::detener(&mut p, &previo(started)),
            Err(ErrorPreview::Reutilizado)
        );
        assert!(p.senales.is_empty());
    }
    assert!(!preview::misma(None, &previo(ES)));
}

#[test]
fn un_hijo_del_grupo_en_el_puerto_baja_con_el_grupo() {
    let mut p = FalsosPuertos::default()
        .con(1234, proceso(EN, 1234, None))
        .con(1240, proceso(EN, 1234, Some(3106)));
    preview::detener(&mut p, &previo(ES)).unwrap();
    assert_eq!(p.senales, vec![(1234, true)]);
    assert!(p.pids.is_empty());
}

#[test]
fn el_grupo_que_no_suelta_el_puerto_espera_el_tope_y_no_escala() {
    let mut hijo = proceso(EN, 1234, Some(3106));
    hijo.terco = true;
    let mut p = FalsosPuertos::default()
        .con(1234, proceso(EN, 1234, None))
        .con(1240, hijo);
    assert_eq!(
        preview::detener(&mut p, &previo(ES)),
        Err(ErrorPreview::Activo)
    );
    assert_eq!(p.senales, vec![(1234, true)]);
    assert!(p.esperado >= ESPERA_CIERRE_S);
}

#[test]
fn loopback_exige_solo_direcciones_locales() {
    let mut pid = proceso(EN, 1234, None);
    pid.escucha = vec![(3106, "127.0.0.1:3106".into()), (3106, "[::1]:3106".into())];
    let p = FalsosPuertos::default().con(1234, pid.clone());
    assert!(preview::solo_loopback(&p, &json!(1234), &json!(3106)).unwrap());
    pid.escucha.push((3106, "*:3106".into()));
    let p = FalsosPuertos::default().con(1234, pid);
    assert!(!preview::solo_loopback(&p, &json!(1234), &json!(3106)).unwrap());
    assert!(!preview::solo_loopback(&p, &json!(1234), &json!(9999)).unwrap());
}

#[test]
fn pid_y_puerto_invalidos_se_rechazan() {
    let p = FalsosPuertos::default();
    assert_eq!(
        preview::identidad(&p, &json!(1)),
        Err(ErrorPreview::PidInvalido)
    );
    assert_eq!(
        preview::identidad(&p, &json!(true)),
        Err(ErrorPreview::PidInvalido)
    );
    assert_eq!(
        preview::escuchas(&p, &json!(0)),
        Err(ErrorPreview::PuertoInvalido)
    );
    assert_eq!(
        preview::escuchas(&p, &json!(70_000)),
        Err(ErrorPreview::PuertoInvalido)
    );
}

#[test]
fn cwd_no_observable_no_es_el_preview_y_no_aborta() {
    let mut borrado = proceso(EN, 1234, Some(3106));
    borrado.cwd = String::new();
    let mut p = FalsosPuertos::default().con(1234, borrado);
    assert_eq!(preview::identidad(&p, &json!(1234)), Ok(None));
    // The close goes on: an unobservable pid is not the registered preview.
    preview::detener(&mut p, &previo(ES)).unwrap();
    assert!(p.senales.is_empty());
}
