//! What the machine knows about who signs: the harness adapters of the tool
//! checkout and the harness a legacy session entry belongs to. Every command
//! that signs builds its `Firmante` here.

use relay_config::roles;
use relay_engine::avisos_real::config_de;
use relay_engine_base::firmante::{adapters, dir_adapters, Adapter, Firmante, SistemaReal};
use std::path::Path;

#[derive(Default)]
pub struct Identidad {
    adapters: Vec<Adapter>,
    propio: String,
}

impl Identidad {
    /// Reads them from the tool checkout `repo`.
    #[must_use]
    pub fn de(repo: &Path) -> Self {
        Self {
            adapters: adapters(&dir_adapters(repo)),
            propio: roles::harness(&config_de(repo).roles_vigentes(), "dev")
                .unwrap_or_default()
                .to_string(),
        }
    }

    /// The signer over the inbox `root`, on the real machine.
    #[must_use]
    pub fn firmante<'a>(&'a self, root: &'a Path) -> Firmante<'a> {
        Firmante {
            root,
            adapters: &self.adapters,
            propio: &self.propio,
            sistema: &SistemaReal,
        }
    }
}
