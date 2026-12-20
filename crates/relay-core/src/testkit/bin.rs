//! El binario `relay` de los tests: el único constructor que siempre fija un
//! `AGENT_RELAY_DIR` en un temporal del test, para que ninguna corrida de test
//! escriba en el registro real de la máquina (`~/.agent-relay`).
//!
//! `crates/relay-core/tests/it/primitivas_unicas.rs` falla si un test pide el
//! binario (`CARGO_BIN_EXE_relay`) por fuera de este módulo: se usa
//! `relay_core::testkit::bin::relay!()`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::repo::Temporal;

thread_local! {
    /// Un registro por hilo de test: el mismo durante todo el test (dos
    /// llamadas del mismo test comparten estado) y nuevo en el siguiente.
    /// Se borra al terminar el hilo.
    static CASA: RefCell<Option<Temporal>> = const { RefCell::new(None) };
}

/// Directorio del registro de máquina de este test: el `AGENT_RELAY_DIR` que
/// reciben sus comandos. Se crea la primera vez y se borra al terminar el
/// hilo del test.
pub fn casa_del_test() -> PathBuf {
    CASA.with(|c| {
        let mut c = c.borrow_mut();
        let temporal = c.get_or_insert_with(|| {
            Temporal::nuevo("bin")
                .unwrap_or_else(|e| panic!("no se pudo crear la casa del test: {e}"))
        });
        temporal.ruta().to_path_buf()
    })
}

/// El comando `ruta` con `AGENT_RELAY_DIR` en el temporal de este test.
/// `ruta` es el binario a lanzar; el macro [`relay!`](crate::testkit::bin::relay)
/// pasa el de este crate.
pub fn relay(ruta: impl AsRef<Path>) -> Command {
    let mut cmd = Command::new(ruta.as_ref());
    cmd.env("AGENT_RELAY_DIR", casa_del_test());
    cmd
}

/// Como [`relay`], reusando un temporal que el test ya tiene (p. ej. el que
/// entrega `testkit::repo::Repo::base`): `AGENT_RELAY_DIR` queda en
/// `<base>/.agent-relay`, el mismo registro que vería un binario con `HOME`
/// en `base`.
pub fn relay_en(base: &Path, ruta: impl AsRef<Path>) -> Command {
    let dir = base.join(".agent-relay");
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut cmd = Command::new(ruta.as_ref());
    cmd.env("AGENT_RELAY_DIR", dir);
    cmd
}

/// `relay!()`: el comando del binario `relay` con su registro de máquina
/// aislado. `relay!(base)`: lo mismo, reusando un temporal existente.
#[macro_export]
macro_rules! relay_cmd {
    () => {
        $crate::testkit::bin::relay(env!("CARGO_BIN_EXE_relay"))
    };
    ($base:expr) => {
        $crate::testkit::bin::relay_en($base, env!("CARGO_BIN_EXE_relay"))
    };
}

pub use crate::relay_cmd as relay;

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::{casa_del_test, relay, relay_en};
    use crate::testkit::repo::Repo;

    fn agent_relay_dir(cmd: &std::process::Command) -> Option<String> {
        cmd.get_envs()
            .find(|(k, _)| *k == "AGENT_RELAY_DIR")
            .and_then(|(_, v)| v)
            .map(|v| v.to_string_lossy().into_owned())
    }

    #[test]
    fn dos_llamadas_del_mismo_test_comparten_casa() {
        assert_eq!(
            casa_del_test(),
            casa_del_test(),
            "el test conserva su registro entre llamadas"
        );
    }

    #[test]
    fn el_comando_siempre_lleva_agent_relay_dir() {
        let cmd = relay("/bin/true");
        assert_eq!(agent_relay_dir(&cmd).as_deref(), casa_del_test().to_str());
    }

    #[test]
    fn relay_en_reusa_el_temporal_de_testkit_repo() {
        let repo = Repo::nuevo().unwrap();
        let cmd = relay_en(repo.base(), "/bin/true");
        let esperado = repo.base().join(".agent-relay");
        assert_eq!(agent_relay_dir(&cmd).as_deref(), esperado.to_str());
        assert!(esperado.is_dir(), "el registro reusado existe");
    }
}
