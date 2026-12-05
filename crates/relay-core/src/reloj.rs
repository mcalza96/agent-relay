//! Sleep-aware clock (RUST-50): the routine that discounts machine rest.
//!
//! Pure port of `scripts/core/reposo.py`. The operating-system source is an
//! injectable [`FuenteReposo`]; with no source (or a failing one) the result
//! is the plain wall clock, exactly like Python. No `std::env` here: the
//! caller resolves the source and passes the pairs in.

/// Sleep source: `(start, end)` epoch pairs clipped by the caller window.
///
/// Implemented for closures, so tests pass a fixed vector and the daemon
/// passes the macOS reader. A failing source reports no sleep.
pub trait FuenteReposo {
    /// Sleep pairs of the pass, unfiltered; the core clips each window.
    fn intervalos(&self, desde: f64, hasta: f64) -> Vec<(f64, f64)>;
}

impl<F> FuenteReposo for F
where
    F: Fn(f64, f64) -> Vec<(f64, f64)>,
{
    fn intervalos(&self, desde: f64, hasta: f64) -> Vec<(f64, f64)> {
        (*self)(desde, hasta)
    }
}

/// No sleep: the wall clock, as if the machine never rested.
#[derive(Debug, Clone, Copy, Default)]
pub struct SinReposo;

impl FuenteReposo for SinReposo {
    fn intervalos(&self, _desde: f64, _hasta: f64) -> Vec<(f64, f64)> {
        Vec::new()
    }
}

impl FuenteReposo for Vec<(f64, f64)> {
    /// A fixed pair list ignores the window; the caller clips per window.
    fn intervalos(&self, _desde: f64, _hasta: f64) -> Vec<(f64, f64)> {
        self.clone()
    }
}

/// Sleep clipped to the window; `[]` with no data.
#[must_use]
pub fn recortar(pares: &[(f64, f64)], desde: f64, hasta: f64) -> Vec<(f64, f64)> {
    let mut recortados = Vec::new();
    for (ini, fin) in pares {
        if *fin > *ini && *fin > desde && *ini < hasta {
            recortados.push((ini.max(desde), fin.min(hasta)));
        }
    }
    recortados
}

/// Awake minutes between `desde` and `hasta`.
#[must_use]
pub fn minutos_despiertos(desde: f64, hasta: f64, fuente: &dyn FuenteReposo) -> f64 {
    let pares = fuente.intervalos(desde, hasta);
    let reposo: f64 = recortar(&pares, desde, hasta)
        .iter()
        .map(|(ini, fin)| fin - ini)
        .sum();
    ((hasta - desde - reposo) / 60.0).max(0.0)
}

/// End of the last rest of the window, or `None` without rest.
#[must_use]
pub fn despertar_entre(desde: f64, hasta: f64, fuente: &dyn FuenteReposo) -> Option<f64> {
    recortar(&fuente.intervalos(desde, hasta), desde, hasta)
        .iter()
        .map(|(_, fin)| *fin)
        .fold(None, |maximo: Option<f64>, fin| {
            Some(maximo.map_or(fin, |m| m.max(fin)))
        })
}

/// First pass after waking: silent, records the fact in `visto`.
///
/// The next pass already measures with [`minutos_despiertos`]. Returns
/// whether this pass woke up after a rest unseen before.
#[derive(Debug, Clone, Default)]
pub struct Vigilia {
    visto: Option<f64>,
}

impl Vigilia {
    /// Empty: no rest seen yet.
    #[must_use]
    pub fn nueva() -> Self {
        Self { visto: None }
    }

    /// Silence this pass when it follows an unseen wake; `false` otherwise.
    pub fn pasada_muda(&mut self, hoy: f64, fuente: &dyn FuenteReposo, ventana_s: f64) -> bool {
        let Some(despertar) = despertar_entre(hoy - ventana_s, hoy, fuente) else {
            return false;
        };
        let muda = self.visto != Some(despertar);
        self.visto = Some(despertar);
        muda
    }
}
