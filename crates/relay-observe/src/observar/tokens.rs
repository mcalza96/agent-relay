//! Puerto de medida de tokens (TOKENS-FUENTE-UNICA).
//!
//! El adaptador del harness responde totales, filas de mensajes y resúmenes de
//! turnos; las métricas los leen a través de [`Puerto`]. Este módulo no nombra
//! harnesses, no abre tiendas y no lanza procesos.

use std::collections::BTreeSet;

/// Totales de una sesión para la medida (las tres claves del panel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totales {
    /// Tokens de entrada acumulados.
    pub entrada: i64,
    /// Tokens de caché acumulados.
    pub cache: i64,
    /// Tokens de salida acumulados.
    pub salida: i64,
}

/// One store message with its token trio (TOKENS-FUENTE-UNICA): every panel
/// window filters these same rows by time, so 1h, today, month and previous
/// month can never disagree. Rows without a complete integer trio never
/// leave the harness reader (never zero, never estimated).
#[derive(Debug, Clone, PartialEq)]
pub struct FilaMensaje {
    /// Row id for dedupe across incremental refreshes.
    pub id: String,
    /// Epoch seconds of the message.
    pub ts: f64,
    /// Owning session id.
    pub sesion: String,
    /// Model of this message (`None` only when the store names none).
    pub modelo: Option<String>,
    /// Input, cache-read and output tokens of this message only.
    pub entrada: i64,
    pub cache: i64,
    pub salida: i64,
}

/// Per-session turn summary for measure 8 (TURNOS-AGRUPADOS): how many
/// assistant turns the harness store holds for one session, the context of
/// the first and the last turn, and the total tool calls across turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumenTurnos {
    /// Assistant turns in the store (`0` when none names this session).
    pub turnos: usize,
    /// Context of the first turn (`None` when the store names none).
    pub contexto_inicial: Option<i64>,
    /// Context of the last turn (`None` when the store names none).
    pub contexto_final: Option<i64>,
    /// Tool calls across every turn.
    pub llamadas: usize,
}

/// Puerto del harness para medir tokens: los datos llegan inyectados; el
/// núcleo no nombra harnesses ni abre bases ni lanza procesos.
pub trait Puerto {
    /// Totales actuales de `sid` (`None` = sin dato: fila ciega una vez).
    fn totales(&self, sid: &str) -> Option<Totales>;
    /// Message rows of `sid` at or after `desde_s` (`None` reads all): one
    /// row per message with its model and trio. The default answers none,
    /// so ports without a message store keep compiling and read blind.
    fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
        let _ = (sid, desde_s);
        Vec::new()
    }

    /// `(input, cache, output)` of `sid` inside `[desde_s, hasta_s]` for one
    /// window (m4 reads per-session totals, never the rows). `None` without
    /// a single window row (blind, never zero). The default sums
    /// [`Self::mensajes`], so fake ports keep their numbers; store-backed
    /// ports answer from their totals instead of re-reading the rows.
    fn totales_ventana(&self, sid: &str, desde_s: f64, hasta_s: f64) -> Option<(i64, i64, i64)> {
        let mut trio = (0i64, 0i64, 0i64);
        let mut filas = 0u32;
        for m in self.mensajes(sid, Some(desde_s)) {
            if m.ts > hasta_s {
                continue;
            }
            trio.0 += m.entrada;
            trio.1 += m.cache;
            trio.2 += m.salida;
            filas += 1;
        }
        (filas > 0).then_some(trio)
    }

    /// Distinct model names of `sid` inside `[desde_s, hasta_s]` for one
    /// window (m4 names tariff-less models, never anonymous blind counts).
    /// Empty without a single named window row (model-less rows name
    /// nothing). The default reads the bounded window rows, so fake ports
    /// keep their names; store-backed ports answer with one `DISTINCT`
    /// aggregate instead of the rows.
    fn modelos_ventana(&self, sid: &str, desde_s: f64, hasta_s: f64) -> Vec<String> {
        let mut vistos = BTreeSet::new();
        for m in self.mensajes(sid, Some(desde_s)) {
            if m.ts > hasta_s {
                continue;
            }
            if let Some(modelo) = m.modelo.as_deref() {
                if !modelo.is_empty() {
                    vistos.insert(modelo.to_string());
                }
            }
        }
        vistos.into_iter().collect()
    }

    /// Turn summary of `sid` for measure 8 (TURNOS-AGRUPADOS): turns and
    /// their first/last context straight from the harness store. `None`
    /// without a single turn row (blind, never zero). The default answers
    /// none, so ports without turn detail keep compiling and read blind.
    fn resumen_turnos(&self, _sid: &str) -> Option<ResumenTurnos> {
        None
    }

    /// `(input, cache, output)` of `sid` inside `[desde_s, hasta_s]` for one
    /// window, grouped by model (`None` when the store named none). The
    /// default groups [`Self::mensajes`], so fake ports keep their numbers;
    /// store-backed ports answer from their totals instead of re-reading the
    /// rows. Empty without a single window row (blind, never zero). The
    /// groups partition the same rows [`Self::totales_ventana`] sums, so
    /// adding them up answers the same total.
    fn ventana_por_modelo(
        &self,
        sid: &str,
        desde_s: f64,
        hasta_s: f64,
    ) -> Vec<(Option<String>, (i64, i64, i64))> {
        let mut grupos: std::collections::BTreeMap<Option<String>, (i64, i64, i64)> =
            std::collections::BTreeMap::new();
        for m in self.mensajes(sid, Some(desde_s)) {
            if m.ts > hasta_s {
                continue;
            }
            let b = grupos.entry(m.modelo.clone()).or_default();
            b.0 += m.entrada;
            b.1 += m.cache;
            b.2 += m.salida;
        }
        grupos.into_iter().collect()
    }
}
