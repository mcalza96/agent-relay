//! Common double for tests: a fake session driver with no harness behind it.
//!
//! Unit tests drive the wake nucleus through this fake exactly like the
//! Python ones drove it through `types.SimpleNamespace` doubles: sessions
//! and busyness are preloaded, deliveries are recorded, compaction answers
//! on demand. No processes, no store, no clock.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use crate::trait_harness::Harness;

/// Fake harness: preloaded sessions, recorded deliveries.
#[derive(Debug, Default)]
pub struct FalsoHarness {
    sesiones: HashMap<String, String>,
    ocupadas: HashSet<String>,
    no_despertables: HashSet<String>,
    compactadas: HashSet<String>,
    entregados: Vec<(String, String)>,
}

impl FalsoHarness {
    /// Empty fake: no sessions bound.
    #[must_use]
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// Binds `sesion` to `buzon` (what `encontrar_sesion` returns).
    pub fn con_sesion(mut self, buzon: &str, sesion: &str) -> Self {
        self.sesiones.insert(buzon.to_string(), sesion.to_string());
        self
    }

    /// Marks `sesion` as busy (rounds end with `busy`, nothing delivered).
    pub fn con_ocupada(mut self, sesion: &str) -> Self {
        self.ocupadas.insert(sesion.to_string());
        self
    }

    /// Marks `sesion` as not wakeable (interactive opt-out).
    pub fn con_no_despertable(mut self, sesion: &str) -> Self {
        self.no_despertables.insert(sesion.to_string());
        self
    }

    /// Marks `sesion` as compacted (anchor-once condition c fires).
    pub fn con_compactada(mut self, sesion: &str) -> Self {
        self.compactadas.insert(sesion.to_string());
        self
    }

    /// Deliveries so far, in order.
    #[must_use]
    pub fn entregados(&self) -> &[(String, String)] {
        &self.entregados
    }
}

impl Harness for FalsoHarness {
    fn encontrar_sesion(&self, buzon: &str) -> Option<String> {
        self.sesiones.get(buzon).cloned()
    }

    fn ocupada(&self, sesion: &str) -> bool {
        self.ocupadas.contains(sesion)
    }

    fn despertable(&self, sesion: &str) -> bool {
        !self.no_despertables.contains(sesion)
    }

    fn entregar(&mut self, sesion: &str, aviso: &str) -> bool {
        self.entregados
            .push((sesion.to_string(), aviso.to_string()));
        true
    }

    fn compacto_desde(&self, sesion: &str, _ts: f64) -> Option<bool> {
        Some(self.compactadas.contains(sesion))
    }
}
