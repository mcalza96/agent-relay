//! JUnit reader: counts, names and times in a single parse.
//!
//! Ports `scripts/gate/failures.py`: `classname > name` for failure names
//! (the `fallos-conocidos.txt` format), `classname::name` for timings,
//! `<flakyFailure>`/`<rerunFailure>` as notice only. Over the size cap
//! nothing parses, not even the times.

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::Error;

/// Cap from `failures.py`: over it nothing parses, including times.
pub const TOP_BYTES: u64 = 20 * 1024 * 1024;

/// One slow test of the summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slow {
    pub nombre: String,
    pub segundos: f64,
}

/// One test seen in a run, keyed by the timing id (`classname::name`).
///
/// The gate row keeps a capped subset of these (`pruebas`); the per-run
/// history file keeps all of them. English struct: new code is English.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestDetail {
    /// Timing id (`classname::name`, `?` fallbacks like the summary).
    pub name: String,
    /// Rounded seconds of this run.
    pub seconds: f64,
    /// Rounded milliseconds of this run (the history unit).
    pub ms: f64,
    /// The run failed this test (`<failure>`).
    pub failed: bool,
    /// The run errored this test (`<error>`).
    pub error: bool,
    /// The run skipped this test (`<skipped>`).
    pub skipped: bool,
    /// Runner-reported flakes on this test (`<flakyFailure>`/`<rerunFailure>`).
    pub flaky: usize,
}

/// Whole-run summary: same keys as the Python reader.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub tests: usize,
    pub fallos: usize,
    pub fallidos: usize,
    pub errores: usize,
    pub saltados: usize,
    #[serde(default)]
    pub nombres: Vec<String>,
    #[serde(default)]
    pub conocidos: Vec<String>,
    #[serde(default)]
    pub errores_mensajes: Vec<String>,
    pub flaky: usize,
    #[serde(default)]
    pub lentos: Vec<Slow>,
    /// Timing ids of the tests the runner itself flagged as flaky
    /// (`<flakyFailure>`/`<rerunFailure>`): the names behind the counter.
    #[serde(default)]
    pub flaky_names: Vec<String>,
}

/// Count row: same keys as `conteo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub corridos: usize,
    pub fallidos: usize,
    pub errores: usize,
    pub saltados: usize,
}

/// `int(float(v))` or 0, like the Python reader.
fn entero(value: Option<&str>) -> usize {
    value
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(0, |n| n as usize)
}

/// `round(x, 3)` with ties to even, like Python.
fn redondeo3(value: f64) -> f64 {
    (value * 1000.0).round_ties_even() / 1000.0
}

fn atributo<'a>(elemento: &'a quick_xml::events::BytesStart<'a>, clave: &str) -> Option<String> {
    elemento
        .attributes()
        .filter_map(Result::ok)
        .find(|a| a.key.as_ref() == clave)
        .and_then(|a| a.normalized_value(quick_xml::XmlVersion::default()).ok())
        .map(|v| v.into_owned())
}

struct Caso {
    nombre: Option<String>,
    clase: Option<String>,
    segundos: f64,
    fallo: bool,
    error: bool,
    mensaje_error: String,
    saltado: bool,
    flaky: usize,
}

impl Caso {
    /// A `testcase` element, open or self-closed: children still to come.
    fn nuevo(elemento: &quick_xml::events::BytesStart) -> Self {
        Self {
            nombre: atributo(elemento, "name"),
            clase: atributo(elemento, "classname"),
            segundos: atributo(elemento, "time")
                .as_deref()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0),
            fallo: false,
            error: false,
            mensaje_error: String::new(),
            saltado: false,
            flaky: 0,
        }
    }

    /// Markers of a child element: only direct children count as verdict,
    /// `<flakyFailure>`/`<rerunFailure>` anywhere inside count as notice.
    fn marca(
        &mut self,
        elemento: &quick_xml::events::BytesStart,
        nombre: &str,
        hijo_directo: bool,
    ) {
        if hijo_directo {
            if nombre == "failure" {
                self.fallo = true;
            } else if nombre == "error" {
                self.error = true;
                self.mensaje_error = atributo(elemento, "message").unwrap_or_default();
            } else if nombre == "skipped" {
                self.saltado = true;
            }
        }
        if nombre == "flakyFailure" || nombre == "rerunFailure" {
            self.flaky += 1;
        }
    }
}

/// One parse, four outputs: summary, notice, times by id, per-test details.
type Lectura = (
    Option<Summary>,
    Option<String>,
    BTreeMap<String, Vec<f64>>,
    Vec<TestDetail>,
);

/// The single notice for an unreadable report: same literal everywhere.
fn aviso() -> Lectura {
    (
        None,
        Some("junit inválido, no se pudo parsear".to_string()),
        BTreeMap::new(),
        Vec::new(),
    )
}

/// The root counts, read once from the first element: when the report
/// carries no `<testcase>` children the Python reader falls back to these
/// attributes (`tests`, `failures`, `errors`, `skipped` of the root).
fn raiz(
    elemento: &quick_xml::events::BytesStart,
    visto: &mut bool,
    conteo: &mut Option<[String; 4]>,
) {
    if !*visto {
        *visto = true;
        *conteo = Some([
            atributo(elemento, "tests").unwrap_or_default(),
            atributo(elemento, "failures").unwrap_or_default(),
            atributo(elemento, "errors").unwrap_or_default(),
            atributo(elemento, "skipped").unwrap_or_default(),
        ]);
    }
}

/// Display and timing ids of one case, with the reader's `?` fallbacks.
///
/// The timing id maps an empty name to `?` (`or` in Python); the display
/// name keeps it (default only when missing).
fn ids(caso: &Caso) -> (String, String) {
    let base = match caso.nombre.as_deref() {
        Some(n) if !n.is_empty() => n,
        _ => "?",
    };
    let id = match caso.clase.as_deref() {
        Some(c) if !c.is_empty() => format!("{c}::{base}"),
        _ => base.to_string(),
    };
    let crudo = caso.nombre.as_deref().unwrap_or("?");
    let nombre = match caso.clase.as_deref() {
        Some(c) if !c.is_empty() => format!("{c} > {crudo}"),
        _ => crudo.to_string(),
    };
    (id, nombre)
}

/// Single parse: `(summary|None, notice|None, times by id)`.
///
/// Times use `classname::name`; names use `classname > name`. A known
/// failure counts as seen, never as red. Notices are the same literals.
#[must_use]
pub fn parse_bytes(xml: &[u8], test_max_s: f64, conocidos: &BTreeSet<String>) -> Lectura {
    let texto = match std::str::from_utf8(xml) {
        Ok(t) => t,
        Err(_) => return aviso(),
    };
    let mut lector = Reader::from_str(texto);
    let mut buf = Vec::new();
    let mut raiz_conteo: Option<[String; 4]> = None;
    let mut visto_raiz = false;
    let mut casos: Vec<Caso> = Vec::new();
    let mut actual: Option<Caso> = None;
    let mut hondo_caso: usize = 0;
    let mut hondo: usize = 0;
    loop {
        let evento = lector.read_event_into(&mut buf);
        match evento {
            Ok(Event::Start(e)) => {
                let nombre = e.local_name();
                raiz(&e, &mut visto_raiz, &mut raiz_conteo);
                hondo += 1;
                if nombre.as_ref() == "testcase" {
                    actual = Some(Caso::nuevo(&e));
                    hondo_caso = hondo;
                } else if let Some(caso) = actual.as_mut() {
                    caso.marca(&e, nombre.as_ref(), hondo == hondo_caso + 1);
                }
            }
            Ok(Event::Empty(e)) => {
                let nombre = e.local_name();
                raiz(&e, &mut visto_raiz, &mut raiz_conteo);
                if nombre.as_ref() == "testcase" {
                    casos.push(Caso::nuevo(&e));
                } else if let Some(caso) = actual.as_mut() {
                    caso.marca(&e, nombre.as_ref(), hondo + 1 == hondo_caso + 1);
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == "testcase" && actual.is_some() && hondo == hondo_caso
                {
                    if let Some(caso) = actual.take() {
                        casos.push(caso);
                    }
                }
                hondo = hondo.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(_) => return aviso(),
            _ => {}
        }
        buf.clear();
    }

    let mut nombres = Vec::new();
    let mut vistos = Vec::new();
    let mut flaky = 0usize;
    let mut flaky_names: Vec<String> = Vec::new();
    let mut fallidos = 0usize;
    let mut errores = 0usize;
    let mut saltados = 0usize;
    let mut errores_mensajes = Vec::new();
    let mut corrida: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut lentos: Vec<Slow> = Vec::new();
    let mut detalles: Vec<TestDetail> = Vec::new();
    for caso in &casos {
        let (id, nombre) = ids(caso);
        let ms = redondeo3(caso.segundos * 1000.0);
        corrida.entry(id.clone()).or_default().push(ms);
        detalles.push(TestDetail {
            name: id.clone(),
            seconds: redondeo3(caso.segundos),
            ms,
            failed: caso.fallo,
            error: caso.error,
            skipped: caso.saltado,
            flaky: caso.flaky,
        });
        if caso.fallo || caso.error {
            if conocidos.contains(&nombre) {
                vistos.push(nombre);
                continue;
            }
            if caso.error {
                errores += 1;
                errores_mensajes.push(caso.mensaje_error.clone());
            } else {
                fallidos += 1;
            }
            nombres.push(nombre);
        }
        if caso.saltado {
            saltados += 1;
        }
        flaky += caso.flaky;
        if caso.flaky > 0 {
            flaky_names.push(id.clone());
        }
        if test_max_s > 0.0 && caso.segundos > test_max_s {
            lentos.push(Slow {
                nombre: id,
                segundos: caso.segundos,
            });
        }
    }
    let raiz_atributos = raiz_conteo.unwrap_or_default();
    let raiz_n = entero(Some(raiz_atributos[0].as_str()));
    let tests = if !casos.is_empty() && raiz_n == 0 {
        casos.len()
    } else {
        raiz_n
    };
    // Without `<testcase>` children the counts come from the root
    // attributes, like the Python reader; otherwise they come from the
    // cases and the attributes are ignored.
    let (fallidos, errores, saltados) = if casos.is_empty() {
        (
            entero(Some(raiz_atributos[1].as_str())),
            entero(Some(raiz_atributos[2].as_str())),
            entero(Some(raiz_atributos[3].as_str())),
        )
    } else {
        (fallidos, errores, saltados)
    };
    lentos.sort_by(|a, b| {
        b.segundos
            .partial_cmp(&a.segundos)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    lentos.truncate(10);
    for lento in &mut lentos {
        lento.segundos = redondeo3(lento.segundos);
    }
    let resumen = Summary {
        tests,
        fallos: fallidos + errores,
        fallidos,
        errores,
        saltados,
        nombres,
        conocidos: vistos,
        errores_mensajes,
        flaky,
        lentos,
        flaky_names,
    };
    (Some(resumen), None, corrida, detalles)
}

/// Parse a file: missing is a notice, over the cap is a notice.
pub fn parse_file(
    ruta: &Path,
    test_max_s: f64,
    conocidos: &BTreeSet<String>,
) -> Result<Lectura, Error> {
    let meta = std::fs::metadata(ruta).map_err(|e| Error::Io {
        path: ruta.display().to_string(),
        reason: e.to_string(),
    });
    let valido = match &meta {
        Ok(m) => m.is_file() && m.len() > 0,
        Err(_) => false,
    };
    if !valido {
        return Ok((
            None,
            Some("junit declarado y no generado".to_string()),
            BTreeMap::new(),
            Vec::new(),
        ));
    }
    if meta.map(|m| m.len()).unwrap_or(0) > TOP_BYTES {
        return Ok((
            None,
            Some("reporte demasiado grande, no se parsea".to_string()),
            BTreeMap::new(),
            Vec::new(),
        ));
    }
    let xml = std::fs::read(ruta).map_err(|e| Error::Io {
        path: ruta.display().to_string(),
        reason: e.to_string(),
    })?;
    Ok(parse_bytes(&xml, test_max_s, conocidos))
}
