//! Quota and resource-guard tests: the machine cap, the fair share per
//! project and the disk/memory guards, with fake resources and no real IO.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;

use relay_engine_base::cupo::{puede_lanzar, Recursos};

/// The machine cap denies over the top, like `core/records.py`.
/// Fair share (owner, 2026-12-09): the cap over the ACTIVE projects only
/// (live devs, demand, or the caller); an idle registered project lends its
/// slots. With `c` idle, `a` and `b` split 12 as 6 each; `c` with demand
/// makes it 4 each. Another user's cap and projects change the share.
#[test]
fn parte_justa_por_proyecto() {
    let sanos = Recursos::default();
    let tope = 12;
    let h = |v: &[(&str, usize)]| -> HashMap<String, usize> {
        v.iter().map(|(k, n)| ((*k).to_string(), *n)).collect()
    };

    let solo = h(&[("a", 4), ("b", 0), ("c", 0)]);
    let (puede, razon) = puede_lanzar(tope, &solo, "a", &|_| false, &sanos, 20.0);
    assert!(puede, "sin demanda ajena se presta lo libre: {razon:?}");

    let idle_c = h(&[("a", 5), ("b", 2), ("c", 0)]);
    let (puede, razon) = puede_lanzar(tope, &idle_c, "a", &|o| o == "b", &sanos, 20.0);
    assert!(
        puede,
        "c ocioso no reserva: a y b se reparten 6 y 6: {razon:?}"
    );

    let b_sin_demanda = h(&[("a", 8), ("b", 2), ("c", 0)]);
    let (puede, _) = puede_lanzar(tope, &b_sin_demanda, "a", &|_| false, &sanos, 20.0);
    assert!(
        puede,
        "b vivo pero sin demanda: a toma lo libre sobre su parte"
    );

    let b_bajo = h(&[("a", 6), ("b", 3), ("c", 0)]);
    let (puede, razon) = puede_lanzar(tope, &b_bajo, "a", &|o| o == "b", &sanos, 20.0);
    assert!(!puede, "b bajo sus 6 con demanda: a en 6 espera");
    assert!(razon
        .unwrap_or_default()
        .contains("parte justa llena (6/6)"));

    let presta = h(&[("a", 4), ("b", 0), ("c", 1)]);
    let (puede, razon) = puede_lanzar(tope, &presta, "a", &|o| o == "b", &sanos, 20.0);
    assert!(
        puede,
        "a sobre su parte toma lo libre que nadie debe: b espera sus 4 y quedan 7 libres: {razon:?}"
    );
    let cede = h(&[("a", 7), ("b", 0), ("c", 1)]);
    let (puede, _) = puede_lanzar(tope, &cede, "a", &|o| o == "b", &sanos, 20.0);
    assert!(
        !puede,
        "quedan 4 libres, justo los que b tiene seguros: a cede"
    );

    let llega_c = h(&[("a", 8), ("b", 3), ("c", 0)]);
    let (puede, _) = puede_lanzar(tope, &llega_c, "c", &|_| true, &sanos, 20.0);
    assert!(puede, "c entra bajo su parte");
    let (puede, _) = puede_lanzar(tope, &llega_c, "a", &|o| o == "c", &sanos, 20.0);
    assert!(!puede, "a sobre 4 cede a c");

    let lleno = h(&[("a", 8), ("b", 4), ("c", 0)]);
    let (puede, razon) = puede_lanzar(tope, &lleno, "c", &|_| true, &sanos, 20.0);
    assert!(!puede, "máquina llena: c espera a que a libere");
    assert!(razon.unwrap_or_default().contains("sin cupo"));

    let otro_usuario = h(&[("a", 5), ("b", 2)]);
    let (puede, razon) = puede_lanzar(10, &otro_usuario, "a", &|_| true, &sanos, 20.0);
    assert!(!puede, "10 sobre 2 = 5: a en su parte cede a b");
    assert!(razon.unwrap_or_default().contains("(5/5)"));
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
    let conteo = HashMap::from([("a".to_string(), 0)]);
    let bajos = Recursos {
        disco_libre_gb: 12.0,
        memoria_baja: false,
    };
    let (puede, razon) = puede_lanzar(4, &conteo, "a", &|_| false, &bajos, 20.0);
    assert!(!puede, "no disk means no launch");
    assert_eq!(razon.as_deref(), Some("free disk 12 GB < 20 GB"));
}

/// GUARDA-RECURSOS: low memory refuses even with disk and quota to spare.
#[test]
fn recursos_memoria_baja_rechaza() {
    use relay_engine_base::cupo::Recursos;
    let conteo = HashMap::from([("a".to_string(), 0)]);
    let corta = Recursos {
        disco_libre_gb: 100.0,
        memoria_baja: true,
    };
    let (puede, razon) = puede_lanzar(4, &conteo, "a", &|_| false, &corta, 20.0);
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
    let conteo = HashMap::from([("a".to_string(), 1), ("b".to_string(), 0)]);
    let sanos = Recursos {
        disco_libre_gb: 100.0,
        memoria_baja: false,
    };
    let (puede, razon) = puede_lanzar(4, &conteo, "a", &|_| false, &sanos, 20.0);
    assert!(puede, "healthy resources launch: {razon:?}");
}
