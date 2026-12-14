#![forbid(unsafe_code)]

//! The turn row of `relay metricas` (TURNOS-AGRUPADOS): median turns,
//! initial and final context, and calls per turn of the dev sessions in the
//! window. Uses only the pre-existing surface (`medir` with no reader), so
//! on main this fails as an assertion (no such row), never as a compile
//! error, an import error, or a panic.

use relay_git::arbol::FalsoGit;
use relay_observe::metricas::{fecha::Ts, medir, Gh};

struct SinGh;

impl Gh for SinGh {
    fn releases(&self) -> Option<String> {
        None
    }
}

#[test]
fn metricas_muestra_la_fila_de_turnos_dev() {
    let raiz = tempfile::tempdir().unwrap();
    let gestion = raiz.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox/.lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(gestion.join(".git")).unwrap();
    std::fs::create_dir_all(raiz.path().join("agent-relay/.git")).unwrap();
    let ahora = Ts::parse("2026-11-30T21:00:00-03:00").unwrap();
    let informe = medir(&gestion, 7, ahora, &FalsoGit::default(), &SinGh, None, None);
    assert!(
        informe.medidas.iter().any(|m| m.nombre == "8. Turnos dev"),
        "sin fila de turnos: {:?}",
        informe
            .medidas
            .iter()
            .map(|m| m.nombre.as_str())
            .collect::<Vec<_>>()
    );
}
