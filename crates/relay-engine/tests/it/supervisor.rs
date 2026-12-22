//! Quota and resource-guard tests: the machine cap and the disk/memory guards, with fake resources and no real IO.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine_base::cupo::{puede_lanzar, Recursos};

/// The machine cap is the only quota: a project may hold every slot while
/// one is free, and no one launches over the top.
#[test]
fn the_machine_cap_is_the_only_quota() {
    let sanos = Recursos::default();
    let (puede, razon) = puede_lanzar(12, 11, &sanos, 20.0);
    assert!(puede, "one slot is free: {razon:?}");
    let (puede, razon) = puede_lanzar(12, 12, &sanos, 20.0);
    assert!(!puede, "the machine is full");
    assert_eq!(razon.as_deref(), Some("sin cupo de máquina (12/12)"));
}

/// The machine caps are each user's: `[topes] devs_maquina` (default 12) and
/// `revisores_maquina` (default 3), one per lane.
#[test]
fn cupo_maquina_del_usuario() {
    use relay_engine_base::cupo::{cupo_maquina, Tipo};
    let tmp = tempfile::tempdir().expect("tmp");
    assert_eq!(cupo_maquina(None, Tipo::Dev), 12);
    assert_eq!(cupo_maquina(None, Tipo::Revisor), 3);
    assert_eq!(
        cupo_maquina(Some(tmp.path()), Tipo::Dev),
        12,
        "sin config.toml"
    );
    assert_eq!(cupo_maquina(Some(tmp.path()), Tipo::Revisor), 3);
    std::fs::write(
        tmp.path().join("config.toml"),
        "[topes]\ndevs_maquina = 9\nrevisores_maquina = 5\n",
    )
    .expect("w");
    assert_eq!(cupo_maquina(Some(tmp.path()), Tipo::Dev), 9);
    assert_eq!(cupo_maquina(Some(tmp.path()), Tipo::Revisor), 5);
    std::fs::write(
        tmp.path().join("config.toml"),
        "[topes]\ndevs_maquina = 0\nrevisores_maquina = 0\n",
    )
    .expect("w");
    assert_eq!(
        cupo_maquina(Some(tmp.path()), Tipo::Dev),
        12,
        "0 no es un tope"
    );
    assert_eq!(
        cupo_maquina(Some(tmp.path()), Tipo::Revisor),
        3,
        "0 no es un tope"
    );
}

/// GUARDA-RECURSOS: low disk refuses before the quota, naming both amounts.
#[test]
fn recursos_disco_bajo_rechaza() {
    use relay_engine_base::cupo::Recursos;
    let bajos = Recursos {
        disco_libre_gb: 12.0,
        memoria_baja: false,
    };
    let (puede, razon) = puede_lanzar(4, 0, &bajos, 20.0);
    assert!(!puede, "no disk means no launch");
    assert_eq!(razon.as_deref(), Some("free disk 12 GB < 20 GB"));
}

/// GUARDA-RECURSOS: low memory refuses even with disk and quota to spare.
#[test]
fn recursos_memoria_baja_rechaza() {
    use relay_engine_base::cupo::Recursos;
    let corta = Recursos {
        disco_libre_gb: 100.0,
        memoria_baja: true,
    };
    let (puede, razon) = puede_lanzar(4, 0, &corta, 20.0);
    assert!(!puede, "no memory means no launch");
    assert!(
        razon.unwrap_or_default().contains("low memory"),
        "the reason names the memory"
    );
}

/// GUARDA-RECURSOS: with disk and memory fine the quota decides as before.
#[test]
fn recursos_sanos_mantienen_el_cupo() {
    use relay_engine_base::cupo::Recursos;
    let sanos = Recursos {
        disco_libre_gb: 100.0,
        memoria_baja: false,
    };
    let (puede, razon) = puede_lanzar(4, 0, &sanos, 20.0);
    assert!(puede, "healthy resources launch: {razon:?}");
}
