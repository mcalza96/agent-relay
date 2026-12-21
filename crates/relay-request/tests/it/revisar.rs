//! NR-BOARD-SIN-ENGINE: direct coverage of the moved `deriva_returned`,
//! formerly exercised only through `relay_engine_base::revisar::frenos`.

use relay_request::revisar::{deriva_returned, Recibo, Revision};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_NUEVO: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn recibo(commit: &str, revision: Option<Revision>) -> Recibo {
    Recibo {
        id: "P-1".to_string(),
        commit: Some(commit.to_string()),
        revision,
    }
}

fn revision(veredicto: &str, commit: &str) -> Revision {
    Revision {
        veredicto: veredicto.to_string(),
        commit: Some(commit.to_string()),
        motivo: "faltó evidencia".to_string(),
    }
}

#[test]
fn deriva_returned_solo_con_devuelve_vigente() {
    assert!(!deriva_returned(&recibo(SHA, None)));
    assert!(!deriva_returned(&recibo(SHA, Some(revision("ok", SHA)))));
    assert!(deriva_returned(&recibo(
        SHA,
        Some(revision("devuelve", SHA))
    )));
    assert!(!deriva_returned(&recibo(
        SHA_NUEVO,
        Some(revision("devuelve", SHA))
    )));
}
