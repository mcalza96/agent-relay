//! `relay rendimiento <gestion> [--dias N] [--desde FECHA] [--json]`: foto de
//! solo lectura del consumo y los tiempos del flujo (RENDIMIENTO-CMD).
//!
//! Siete secciones, cada una con la fuente que el flujo ya registra:
//!
//! 1. pasos por pedido (`inbox/.relay/eventos.db`, primer evento de cada tipo);
//! 2. tramos por PR (`eventos.db`, puntos del recorrido de cada PR y su mediana);
//! 3. devoluciones (el mismo lector de solo lectura de `eventos.db` de los
//!    pasos: PR integradas en la ventana de pasos y cuántas no tuvieron
//!    ningún `Devuelto` tras su primera `PrAbierta`, sin los de reemplazo
//!    según la causa cerrada de `relay-observe`; espera hasta la siguiente
//!    `ARevision`);
//! 4. cola del gate (`.sesiones/gate-cola.jsonl`, última fila por id);
//! 5. subcomandos (`~/.agent-relay/tiempos.jsonl` y su rotado si la ventana lo alcanza, dos primeros tokens de `cmd`);
//! 6. procesos (foto `ps`: RSS y %CPU agrupados por tipo);
//! 7. disco (rutas administradas + espacio libre).
//!
//! No escribe nada: `eventos.db` se abre `mode=ro` con `query_only`, y el
//! resto son lecturas de archivos, de la tabla de procesos y del volumen.
//! La ventana es `--dias N` (pasos 3 por defecto; gate y subcomandos 1), los
//! tramos aceptan `--desde FECHA`, y el reloj es el del sistema, solo al leer.

#![forbid(unsafe_code)]

use crate::args;
use relay_config::proyecto;
use relay_core::entorno::{agent_relay_dir, casa, epoch_now};
use relay_engine_base::firmante;
use relay_gate::cola::Entrada;
use relay_git::{Git, GitCli};
use relay_observe::metricas::fecha::Ts;
use relay_observe::metricas::presupuesto::percentil;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const USO: &str = "uso: relay rendimiento <gestion> [--dias N] [--desde FECHA] [--json]\n\
     \x20 --dias N    ventana en días (pasos 3 por defecto; gate y subcomandos 1)\n\
     \x20 --desde F   inicio de la ventana de los tramos de PR (ISO o YYYY-MM-DD;\n\
     \x20             por defecto, la de pasos)\n\
     \x20 --json      el mismo informe como objeto, para la fila de seguimiento";

/// Tipos de evento que marcan los pasos, en el orden del flujo.
const TIPOS: [&str; 8] = [
    "Lanzado",
    "Arrancado",
    "Entregado",
    "PrAbierta",
    "Approved",
    "Firmada",
    "EncoladaMerge",
    "Cerrado",
];

/// Los pasos del flujo: (id, nombre, desde, hasta). El total va aparte.
const PASOS: [(&str, &str, &str, &str); 6] = [
    ("P1", "Lanzar", "Lanzado", "Arrancado"),
    ("P2", "Implementar", "Arrancado", "Entregado"),
    ("P3", "Abrir PR", "Entregado", "PrAbierta"),
    ("P4", "Firmar", "PrAbierta", "Approved"),
    ("P5", "Encolar", "Approved", "EncoladaMerge"),
    ("P6", "Merge", "EncoladaMerge", "Cerrado"),
];

/// Tipos de proceso con nombre fijo; un harness conserva el nombre del adapter.
const MOTOR: &str = "motor";
const RELAY: &str = "relay (otros)";
const CARGO: &str = "cargo";
const RUSTC: &str = "rustc";
const NEXTEST: &str = "nextest";
const SCCACHE: &str = "sccache";

/// Una llamada de subcomando cuya mediana dura al menos esto es de larga
/// vida: un vigía o watcher vive mientras vive lo que acompaña, así que su
/// total es tiempo de pared de un proceso que sigue corriendo, no costo del
/// flujo. Se decide por la mediana (robusta a una llamada colgada) de las
/// duraciones ya registradas, no por una lista de nombres.
const LARGA_VIDA_MEDIANA_MIN: i64 = 10;

/// Un paso del flujo con sus duraciones ya resumidas.
#[derive(Debug, Clone)]
struct FilaPaso {
    paso: &'static str,
    nombre: &'static str,
    de: &'static str,
    a: &'static str,
    n: usize,
    mediana_s: Option<f64>,
    p90_s: Option<f64>,
}

/// Cola del gate por tipo, con la última fila de cada id.
#[derive(Debug, Clone)]
struct FilaGate {
    tipo: String,
    n: usize,
    abiertas: usize,
    no_ok: usize,
    espera_mediana_s: Option<f64>,
    espera_p90_s: Option<f64>,
    corrida_mediana_s: Option<f64>,
    corrida_p90_s: Option<f64>,
    corrida_max_s: Option<f64>,
}

/// Un subcomando (dos primeros tokens de `cmd`) con sus tiempos.
#[derive(Debug, Clone)]
struct FilaCmd {
    cmd: String,
    llamadas: usize,
    total_ms: i64,
    mediana_ms: Option<f64>,
    max_ms: Option<i64>,
}

/// Un tipo de proceso con la suma de la foto.
#[derive(Debug, Clone)]
struct FilaProceso {
    tipo: String,
    n: usize,
    rss_mb: f64,
    cpu_pct: f64,
}

/// Una ruta administrada por el flujo y su tamaño.
#[derive(Debug, Clone)]
struct FilaDisco {
    nombre: String,
    ruta: Option<PathBuf>,
    bytes: Option<u64>,
}

/// El informe completo: cada sección ya calculada.
#[derive(Debug, Clone)]
struct Informe {
    ahora: String,
    dias_pasos: i64,
    dias_gate: i64,
    dias_sub: i64,
    pasos: Vec<FilaPaso>,
    /// Tramos por PR (`None` sin `eventos.db` legible).
    tramos: Option<Vec<FilaTramo>>,
    /// Mediana y p90 por tramo sobre las PRs de la ventana.
    tramos_resumen: Vec<FilaResumenTramo>,
    /// Inicio de la ventana de los tramos (epoch).
    desde_tramos: i64,
    /// Devoluciones de la ventana de pasos (`None` sin `eventos.db` legible).
    devoluciones: Option<FilaDevoluciones>,
    gate: Vec<FilaGate>,
    subcomandos: Vec<FilaCmd>,
    subcomandos_largos: Vec<FilaCmd>,
    procesos: Option<Vec<FilaProceso>>,
    disco: Vec<FilaDisco>,
    libre_gb: f64,
}

/// Mediana con el criterio de siempre: el valor central, o el promedio de
/// los dos centrales cuando n es par.
fn mediana(valores: &[f64]) -> Option<f64> {
    if valores.is_empty() {
        return None;
    }
    let mut v = valores.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

/// p90 por rango más cercano sobre enteros ya acumulables (segundos o ms);
/// la regla vive en `presupuesto::percentil`, compartida con las métricas.
fn p90(valores: &[i64]) -> Option<f64> {
    if valores.is_empty() {
        return None;
    }
    let mut v = valores.to_vec();
    v.sort_unstable();
    percentil(&v, 0.9).map(|x| x as f64)
}

fn mediana_i(valores: &[i64]) -> Option<f64> {
    let f: Vec<f64> = valores.iter().map(|x| *x as f64).collect();
    mediana(&f)
}

// ── 1. Pasos ─────────────────────────────────────────────────────────────

/// Primer evento de cada tipo por pedido, como epoch: el mínimo por
/// (pedido, tipo), no la primera fila del archivo (el orden textual de `ts`
/// no es el del tiempo entre husos).
fn primeros_eventos(inbox: &Path) -> Option<BTreeMap<String, BTreeMap<String, i64>>> {
    let base = relay_log::abrir_lectura(&relay_log::ruta_db(inbox)).ok()?;
    let marcas = vec!["?"; TIPOS.len()].join(",");
    let sql = format!("SELECT pedido, tipo, ts FROM eventos WHERE tipo IN ({marcas})");
    let mut consulta = base.prepare(&sql).ok()?;
    let filas = consulta
        .query_map(rusqlite::params_from_iter(TIPOS.iter()), |fila| {
            Ok((
                fila.get::<_, String>(0)?,
                fila.get::<_, String>(1)?,
                fila.get::<_, String>(2)?,
            ))
        })
        .ok()?;
    let mut por_pedido: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for (pedido, tipo, ts) in filas.flatten() {
        let Some(t) = Ts::parse(&ts) else {
            continue;
        };
        // A legacy `Firmada` is the same step as `Approved`.
        let tipo = relay_core::evento::tipo_vigente(&tipo).to_string();
        let e = por_pedido
            .entry(pedido)
            .or_default()
            .entry(tipo)
            .or_insert(t.utc);
        *e = (*e).min(t.utc);
    }
    Some(por_pedido)
}

/// Un paso: duraciones de los pares consecutivos cuyo inicio cae en la
/// ventana, descartando los pares con fin anterior al inicio.
fn resumir_paso(
    paso: &'static str,
    nombre: &'static str,
    de: &'static str,
    a: &'static str,
    por_pedido: &BTreeMap<String, BTreeMap<String, i64>>,
    desde: i64,
    hasta: i64,
) -> FilaPaso {
    let mut dur: Vec<i64> = Vec::new();
    for tipos in por_pedido.values() {
        let (Some(&ini), Some(&fin)) = (tipos.get(de), tipos.get(a)) else {
            continue;
        };
        if fin < ini || ini < desde || ini > hasta {
            continue;
        }
        dur.push(fin - ini);
    }
    FilaPaso {
        paso,
        nombre,
        de,
        a,
        n: dur.len(),
        mediana_s: mediana_i(&dur),
        p90_s: p90(&dur),
    }
}

fn pasos(inbox: &Path, desde: i64, hasta: i64) -> Vec<FilaPaso> {
    let Some(por_pedido) = primeros_eventos(inbox) else {
        return Vec::new();
    };
    let mut filas: Vec<FilaPaso> = PASOS
        .iter()
        .map(|(id, nombre, de, a)| resumir_paso(id, nombre, de, a, &por_pedido, desde, hasta))
        .collect();
    filas.push(resumir_paso(
        "Total",
        "flujo",
        "Lanzado",
        "Cerrado",
        &por_pedido,
        desde,
        hasta,
    ));
    filas
}

// ── 1b. Tramos de PR ────────────────────────────────────────────────────

/// Puntos del recorrido de una PR, en el orden en que el núcleo los registra:
/// entrega del dev, paso a revisión (`ARevision`, el paso tipado que escribe
/// `registrar-pr`), registro de la PR (`PrAbierta`), firma del PO, encolado del
/// drenador, inicio y fin de la corrida de merge del gate, y merge del motor.
/// Cada tramo une dos consecutivos y queda vacío si falta cualquiera de los dos.
const PUNTOS: [&str; 8] = [
    "entrega",
    "revisión",
    "registro",
    "firma",
    "encolado",
    "inicio gate",
    "fin gate",
    "merge",
];

/// Índices de `PUNTOS` que no vienen de un evento tipado.
const ENCOLADO: usize = 4;
const GATE_INICIO: usize = 5;
const GATE_FIN: usize = 6;

/// Tipos de evento del núcleo que marcan un punto del recorrido, con su índice
/// en `PUNTOS`. `gate.finished` no está aquí porque aporta dos puntos (inicio y
/// fin de la corrida) y se lee aparte.
const EVENTOS: [(&str, usize); 7] = [
    ("Entregado", 0),
    ("ARevision", 1),
    ("PrAbierta", 2),
    ("Approved", 3),
    ("Firmada", 3),
    ("EncoladaMerge", ENCOLADO),
    ("Mergeada", PUNTOS.len() - 1),
];

/// Tipo del hecho del gate en el registro.
const GATE: &str = "gate.finished";

/// PRs que lista el informe de texto; el JSON las trae todas.
const TRAMOS_TEXTO_MAX: usize = 20;

/// Punto que marca un evento tipado.
fn punto_de(tipo: &str) -> Option<usize> {
    EVENTOS.iter().find(|(t, _)| *t == tipo).map(|(_, i)| *i)
}

/// Número de PR de una fila: la columna plana (`pr`, la que llevan las filas
/// del gate) o el campo bajo el nombre del evento (`{"PrAbierta": {"pr": N}}`,
/// la forma en que `relay-log` serializa los eventos tipados).
fn pr_de_datos(tipo: &str, datos: &Value) -> Option<i64> {
    let numero = |v: &Value| {
        v.as_i64()
            .or_else(|| v.as_u64().and_then(|u| i64::try_from(u).ok()))
    };
    datos
        .get("pr")
        .and_then(numero)
        .or_else(|| datos.get(tipo).and_then(|d| d.get("pr")).and_then(numero))
}

/// Corrida del gate como (inicio, fin), o `None` si es la del gate de entrega
/// (corre antes de la PR y no es parte del recorrido del merge). `inicio` es el
/// ts de la fila (su arranque) y `fin` su `fin` o `inicio + duracion_s`;
/// cualquiera ausente queda ausente, nunca se completa.
fn gate_de(datos: &Value, ts: i64) -> Option<(i64, Option<i64>)> {
    if datos.get("etapa").and_then(Value::as_str) == Some("entrega") {
        return None;
    }
    let inicio = datos
        .get("inicio")
        .and_then(Ts::de_valor)
        .map_or(ts, |t| t.utc);
    let fin = datos
        .get("fin")
        .and_then(Ts::de_valor)
        .map(|t| t.utc)
        .or_else(|| {
            datos
                .get("duracion_s")
                .and_then(Value::as_i64)
                .map(|s| inicio + s)
        });
    Some((inicio, fin))
}

/// Una PR con el primer instante de cada punto (epoch; `None` = sin evento).
#[derive(Debug, Clone, Default)]
struct FilaTramo {
    pr: i64,
    puntos: [Option<i64>; PUNTOS.len()],
}

impl FilaTramo {
    /// Segundos del tramo `i`: `None` si falta un extremo o el fin precede al
    /// inicio. Nunca se estima.
    fn tramo(&self, i: usize) -> Option<i64> {
        let (ini, fin) = (self.puntos[i]?, self.puntos[i + 1]?);
        (fin >= ini).then_some(fin - ini)
    }
}

/// El resumen de un tramo sobre las PRs de la ventana.
#[derive(Debug, Clone)]
struct FilaResumenTramo {
    id: String,
    nombre: String,
    n: usize,
    mediana_s: Option<f64>,
    p90_s: Option<f64>,
}

/// Primer instante de cada punto por PR, desde `eventos.db` (la única verdad),
/// sin archivo ni contador aparte. Una PR entra si algún punto suyo cae en
/// `[desde, hasta]`; el gate de merge elegido es la primera corrida tras el
/// encolado (sin encolado, la primera), y una corrida posterior queda dentro
/// del tramo fin→merge. `None` si la base no se puede leer.
fn leer_tramos(inbox: &Path, desde: i64, hasta: i64) -> Option<Vec<FilaTramo>> {
    let base = relay_log::abrir_lectura(&relay_log::ruta_db(inbox)).ok()?;
    let tipos: Vec<&str> = EVENTOS.iter().map(|(t, _)| *t).chain([GATE]).collect();
    let marcas = vec!["?"; tipos.len()].join(",");
    let sql =
        format!("SELECT pedido, tipo, datos, ts FROM eventos WHERE tipo IN ({marcas}) ORDER BY id");
    let mut consulta = base.prepare(&sql).ok()?;
    let filas = consulta
        .query_map(rusqlite::params_from_iter(tipos.iter()), |fila| {
            Ok((
                fila.get::<_, String>(0)?,
                fila.get::<_, String>(1)?,
                fila.get::<_, String>(2)?,
                fila.get::<_, String>(3)?,
            ))
        })
        .ok()?;
    let filas: Vec<(String, String, String, String)> = filas.flatten().collect();
    // PR de cada pedido: el último `PrAbierta` manda (una PR por pedido).
    let mut pr_de: BTreeMap<String, i64> = BTreeMap::new();
    for (pedido, tipo, datos, _) in &filas {
        if tipo == "PrAbierta" {
            if let Some(pr) = serde_json::from_str::<Value>(datos)
                .ok()
                .as_ref()
                .and_then(|d| pr_de_datos(tipo, d))
            {
                pr_de.insert(pedido.clone(), pr);
            }
        }
    }

    /// Acumulado de una PR antes de resolver el gate.
    #[derive(Default)]
    struct Crudo {
        marcas: [Option<i64>; PUNTOS.len()],
        gates: Vec<(i64, Option<i64>)>,
    }
    let mut por_pr: BTreeMap<i64, Crudo> = BTreeMap::new();
    for (pedido, tipo, datos, ts) in &filas {
        let Some(t) = Ts::parse(ts).map(|t| t.utc) else {
            continue;
        };
        let datos: Value = serde_json::from_str(datos).unwrap_or(Value::Null);
        if tipo == GATE {
            let Some(pr) = pr_de_datos(tipo, &datos) else {
                continue;
            };
            if let Some((inicio, fin)) = gate_de(&datos, t) {
                por_pr.entry(pr).or_default().gates.push((inicio, fin));
            }
            continue;
        }
        let Some(pr) = pr_de.get(pedido).copied() else {
            continue;
        };
        let Some(i) = punto_de(tipo) else {
            continue;
        };
        let c = por_pr.entry(pr).or_default();
        c.marcas[i] = Some(c.marcas[i].map_or(t, |actual| actual.min(t)));
    }
    let out: Vec<FilaTramo> = por_pr
        .into_iter()
        .map(|(pr, c)| {
            let mut puntos = c.marcas;
            let encolado = puntos[ENCOLADO];
            let gate = c
                .gates
                .iter()
                .filter(|(inicio, _)| encolado.is_none_or(|e| *inicio >= e))
                .min_by_key(|(inicio, _)| *inicio);
            if let Some((inicio, fin)) = gate {
                puntos[GATE_INICIO] = Some(*inicio);
                puntos[GATE_FIN] = *fin;
            }
            FilaTramo { pr, puntos }
        })
        .filter(|f| {
            f.puntos
                .iter()
                .flatten()
                .any(|t| desde <= *t && *t <= hasta)
        })
        .collect();
    Some(out)
}

/// Resumen por tramo: mediana y p90 de las muestras cuyo punto de inicio cae
/// en la ventana, con su n. Un tramo sin muestras queda `None`.
fn resumen_tramos(filas: &[FilaTramo], desde: i64, hasta: i64) -> Vec<FilaResumenTramo> {
    (0..PUNTOS.len() - 1)
        .map(|i| {
            let vals: Vec<i64> = filas
                .iter()
                .filter(|f| f.puntos[i].is_some_and(|t| desde <= t && t <= hasta))
                .filter_map(|f| f.tramo(i))
                .collect();
            FilaResumenTramo {
                id: format!("T{}", i + 1),
                nombre: format!("{} → {}", PUNTOS[i], PUNTOS[i + 1]),
                n: vals.len(),
                mediana_s: mediana_i(&vals),
                p90_s: p90(&vals),
            }
        })
        .collect()
}

// ── 1c. Devoluciones (RENDIMIENTO-CUENTA-DEVOLUCIONES) ───────────────────

/// Devoluciones de la ventana de pasos: PR integradas y espera tras cada
/// `Devuelto` contado.
#[derive(Debug, Clone)]
struct FilaDevoluciones {
    prs_integradas: usize,
    sin_devolucion: usize,
    sin_devolucion_pct: Option<f64>,
    /// `Devuelto` contados (tras la primera `PrAbierta`, sin reemplazos)
    /// cuyo instante cae en la ventana.
    devueltos: usize,
    espera_n: usize,
    espera_mediana_min: Option<f64>,
    espera_total_min: Option<f64>,
}

/// Motivo de una fila, como lo lee el lector tipado de `relay-observe`:
/// bajo el nombre del evento (`{"Devuelto": {"motivo": …}}`) o plano
/// (`{"motivo": …}`); vacío o ausente queda ausente, nunca se inventa.
fn motivo_de_datos(tipo: &str, datos: &Value) -> Option<String> {
    datos
        .get(tipo)
        .and_then(|inner| inner.get("motivo"))
        .or_else(|| datos.get("motivo"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Cuenta las devoluciones con el lector de solo lectura de `eventos.db`
/// de este informe y la causa cerrada de `medidas::causa_devolucion`: un
/// `Devuelto` cuenta solo si es posterior a la primera `PrAbierta` de su
/// pedido y su causa no es reemplazo. Integrada es la PR con un `Mergeada`
/// en la ventana; sin devolución, la que ningún pedido suyo devolvió así.
/// La espera empareja cada `Devuelto` contado de la ventana con la siguiente
/// `ARevision` de su pedido. `None` sin `eventos.db` legible.
fn devoluciones(gestion: &Path, desde: i64, hasta: i64) -> Option<FilaDevoluciones> {
    // El lector de solo lectura de pasos y tramos: `relay-observe` abre el
    // almacén con `conectar` (migra y escribe WAL), y este informe no
    // escribe nada.
    let base = relay_log::abrir_lectura(&relay_log::ruta_db(&gestion.join("inbox"))).ok()?;
    let tipos = ["PrAbierta", "Mergeada", "ARevision", "Devuelto"];
    let marcas = vec!["?"; tipos.len()].join(",");
    let sql =
        format!("SELECT pedido, tipo, datos, ts FROM eventos WHERE tipo IN ({marcas}) ORDER BY id");
    let mut consulta = base.prepare(&sql).ok()?;
    let filas = consulta
        .query_map(rusqlite::params_from_iter(tipos.iter()), |fila| {
            Ok((
                fila.get::<_, String>(0)?,
                fila.get::<_, String>(1)?,
                fila.get::<_, String>(2)?,
                fila.get::<_, String>(3)?,
            ))
        })
        .ok()?;
    #[derive(Default)]
    struct PorPedido {
        primera_pr: Option<i64>,
        pr: Option<i64>,
        merge_en_ventana: bool,
        devueltos: Vec<(i64, Option<String>)>,
        revisiones: Vec<i64>,
    }
    let mut por_pedido: BTreeMap<String, PorPedido> = BTreeMap::new();
    for (pedido, tipo, datos_texto, ts_texto) in filas.flatten() {
        let Some(ts) = Ts::parse(&ts_texto).map(|t| t.utc) else {
            continue;
        };
        let datos: Value = serde_json::from_str(&datos_texto).unwrap_or(Value::Null);
        let p = por_pedido.entry(pedido).or_default();
        match tipo.as_str() {
            "PrAbierta" => {
                p.primera_pr = Some(p.primera_pr.map_or(ts, |actual| actual.min(ts)));
                if let Some(pr) = pr_de_datos(&tipo, &datos) {
                    p.pr = Some(pr);
                }
            }
            "Mergeada" => {
                if desde <= ts && ts <= hasta {
                    p.merge_en_ventana = true;
                }
            }
            "ARevision" => p.revisiones.push(ts),
            "Devuelto" => p.devueltos.push((ts, motivo_de_datos(&tipo, &datos))),
            _ => {}
        }
    }
    let reemplazo = relay_log::causa_derivada::Causa::Reemplazo.nombre();
    let mut contados: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (pedido, p) in &por_pedido {
        let Some(primera) = p.primera_pr else {
            continue;
        };
        let lista: Vec<i64> = p
            .devueltos
            .iter()
            .filter(|(ts, motivo)| {
                *ts > primera
                    && relay_observe::metricas::medidas::causa_devolucion(motivo.as_deref())
                        != reemplazo
            })
            .map(|(ts, _)| *ts)
            .collect();
        if !lista.is_empty() {
            contados.insert(pedido.clone(), lista);
        }
    }
    // Unidad: la PR del pedido (su última `PrAbierta` con número); sin
    // número, el propio pedido es su unidad.
    let mut integradas: BTreeMap<String, bool> = BTreeMap::new();
    for (pedido, p) in &por_pedido {
        if !p.merge_en_ventana {
            continue;
        }
        let unidad =
            p.pr.map_or_else(|| format!("pedido:{pedido}"), |pr| format!("pr:{pr}"));
        let con_devolucion = integradas.entry(unidad).or_insert(false);
        if contados.contains_key(pedido) {
            *con_devolucion = true;
        }
    }
    let prs_integradas = integradas.len();
    let con = integradas.values().filter(|c| **c).count();
    let sin = prs_integradas - con;
    let mut devueltos_en_ventana = 0usize;
    let mut muestras: Vec<f64> = Vec::new();
    for (pedido, lista) in &contados {
        let Some(p) = por_pedido.get(pedido) else {
            continue;
        };
        for ts in lista {
            if *ts < desde || *ts > hasta {
                continue;
            }
            devueltos_en_ventana += 1;
            if let Some(siguiente) = p.revisiones.iter().filter(|r| **r >= *ts).min() {
                muestras.push((*siguiente - *ts) as f64 / 60.0);
            }
        }
    }
    let espera_total_min = if muestras.is_empty() {
        None
    } else {
        Some(muestras.iter().sum())
    };
    Some(FilaDevoluciones {
        prs_integradas,
        sin_devolucion: sin,
        sin_devolucion_pct: (prs_integradas > 0)
            .then(|| sin as f64 * 100.0 / prs_integradas as f64),
        devueltos: devueltos_en_ventana,
        espera_n: muestras.len(),
        espera_mediana_min: mediana(&muestras),
        espera_total_min,
    })
}

// ── 2. Gate ─────────────────────────────────────────────────────────────

fn f64_de(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

/// Lo que se acumula por tipo de fila del gate.
#[derive(Debug, Default)]
struct AcumGate {
    espera_ms: Vec<i64>,
    corrida_ms: Vec<i64>,
    /// Filas con veredicto (terminadas).
    n: usize,
    /// Filas sin veredicto (encoladas o corriendo).
    abiertas: usize,
    /// Terminadas cuyo veredicto no es `ok`.
    no_ok: usize,
}

fn gate(gestion: &Path, desde: f64, hasta: f64) -> Vec<FilaGate> {
    let Ok(filas) = relay_gate::cola_io::leer(gestion) else {
        return Vec::new();
    };
    // Última fila por id: el archivo se reescribe en orden, así que la
    // posterior gana.
    let mut ultimas: BTreeMap<String, Entrada> = BTreeMap::new();
    for fila in filas {
        ultimas.insert(fila.id.clone(), fila);
    }
    let mut por_tipo: BTreeMap<String, AcumGate> = BTreeMap::new();
    for fila in ultimas.values() {
        if fila.encolado_ts < desde || fila.encolado_ts > hasta {
            continue;
        }
        let tipo = if fila.tipo.is_empty() {
            "otro".to_string()
        } else {
            fila.tipo.clone()
        };
        let e = por_tipo.entry(tipo).or_default();
        let Some(veredicto) = fila.veredicto.as_ref() else {
            e.abiertas += 1;
            continue;
        };
        e.n += 1;
        if veredicto.estado != "ok" {
            e.no_ok += 1;
        }
        let Some(inicio) = f64_de(fila.resto.get("inicio_ts")) else {
            continue;
        };
        let espera = inicio - fila.encolado_ts;
        if espera >= 0.0 {
            e.espera_ms.push((espera * 1000.0).round() as i64);
        }
        let corrida = veredicto.ts - inicio;
        if corrida >= 0.0 {
            e.corrida_ms.push((corrida * 1000.0).round() as i64);
        }
    }
    por_tipo
        .into_iter()
        .map(|(tipo, e)| FilaGate {
            tipo,
            n: e.n,
            abiertas: e.abiertas,
            no_ok: e.no_ok,
            espera_mediana_s: mediana_i(&e.espera_ms).map(|ms| ms / 1000.0),
            espera_p90_s: p90(&e.espera_ms).map(|ms| ms / 1000.0),
            corrida_mediana_s: mediana_i(&e.corrida_ms).map(|ms| ms / 1000.0),
            corrida_p90_s: p90(&e.corrida_ms).map(|ms| ms / 1000.0),
            corrida_max_s: e.corrida_ms.iter().max().map(|ms| *ms as f64 / 1000.0),
        })
        .collect()
}

// ── 3. Subcomandos ──────────────────────────────────────────────────────

/// Los dos primeros tokens de `cmd`; vacío cuenta como `(sin comando)`.
fn clave_cmd(cmd: &str) -> String {
    let clave = cmd.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    if clave.is_empty() {
        "(sin comando)".to_string()
    } else {
        clave
    }
}

/// Una fila es de larga vida cuando su llamada típica (la mediana) dura al
/// menos [`LARGA_VIDA_MEDIANA_MIN`] minutos: un proceso que acompaña a otro,
/// no un paso del flujo.
fn es_larga_vida(f: &FilaCmd) -> bool {
    f.mediana_ms
        .is_some_and(|ms| ms >= (LARGA_VIDA_MEDIANA_MIN * 60_000) as f64)
}

fn subcomandos(dir: Option<&Path>, desde: i64, hasta: i64) -> Vec<FilaCmd> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let Ok(texto) = relay_core::rotation::read_since_epoch(&dir.join("tiempos.jsonl"), desde)
    else {
        return Vec::new();
    };
    let mut por_cmd: BTreeMap<String, (Vec<i64>, i64)> = BTreeMap::new();
    for linea in texto.lines() {
        let Ok(v) = serde_json::from_str::<Value>(linea) else {
            continue;
        };
        let (Some(ts), Some(cmd), Some(ms)) = (
            v.get("ts").and_then(Value::as_i64),
            v.get("cmd").and_then(Value::as_str),
            v.get("ms").and_then(Value::as_i64),
        ) else {
            continue;
        };
        if ts < desde || ts > hasta {
            continue;
        }
        let e = por_cmd.entry(clave_cmd(cmd)).or_default();
        e.0.push(ms);
        e.1 += ms;
    }
    let mut filas: Vec<FilaCmd> = por_cmd
        .into_iter()
        .map(|(cmd, (mut ms, total))| {
            ms.sort_unstable();
            FilaCmd {
                cmd,
                llamadas: ms.len(),
                total_ms: total,
                mediana_ms: mediana_i(&ms),
                max_ms: ms.last().copied(),
            }
        })
        .collect();
    filas.sort_by(|a, b| b.total_ms.cmp(&a.total_ms).then_with(|| a.cmd.cmp(&b.cmd)));
    filas
}

// ── 4. Procesos ────────────────────────────────────────────────────────

/// Nombre del ejecutable de un token (`/usr/bin/opencode` → `opencode`).
fn nombre_de(token: &str) -> String {
    Path::new(token)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| token.to_string())
}

/// Tipo de un proceso según su argv: motor u otro subcomando de relay, un
/// harness declarado, o una herramienta de build. Lo desconocido no cuenta.
fn clasificar(cmdline: &[String], exe: &Path, adapters: &[firmante::Adapter]) -> Option<String> {
    let primero = cmdline
        .first()
        .map(|t| nombre_de(t))
        .or_else(|| exe.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    if primero == "relay" {
        return Some(
            if cmdline.get(1).is_some_and(|s| s.as_str() == "motor") {
                MOTOR
            } else {
                RELAY
            }
            .to_string(),
        );
    }
    for a in adapters {
        if a.ejecutables.iter().any(|e| e == &primero) {
            return Some(a.nombre.clone());
        }
    }
    let tokens: Vec<String> = cmdline.iter().map(|t| nombre_de(t)).collect();
    if tokens
        .iter()
        .any(|t| t == "nextest" || t == "cargo-nextest")
    {
        return Some(NEXTEST.to_string());
    }
    match primero.as_str() {
        "cargo" => Some(CARGO.to_string()),
        "rustc" => Some(RUSTC.to_string()),
        "sccache" => Some(SCCACHE.to_string()),
        _ => None,
    }
}

/// Orden de las filas: motor, relay, harnesses (por nombre), herramientas.
fn prioridad(tipo: &str) -> (u8, String) {
    let p = match tipo {
        MOTOR => 0,
        RELAY => 1,
        CARGO => 5,
        RUSTC => 6,
        NEXTEST => 7,
        SCCACHE => 8,
        _ => 2,
    };
    (p, tipo.to_string())
}

fn procesos(adapters: &[firmante::Adapter]) -> Option<Vec<FilaProceso>> {
    // Dos fotos separadas: el %CPU de sysinfo es el delta entre refrescos; la
    // primera llamada de `listar` ya trae una lectura real y la segunda, 300 ms
    // después, da la ventana más estable que resume el informe.
    let _primera = relay_core::proceso::listar()?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    let lista = relay_core::proceso::listar()?;
    let mut por_tipo: BTreeMap<String, (usize, u64, f64)> = BTreeMap::new();
    for p in &lista {
        let Some(tipo) = clasificar(&p.cmdline, &p.exe, adapters) else {
            continue;
        };
        let e = por_tipo.entry(tipo).or_default();
        e.0 += 1;
        e.1 += p.rss_bytes;
        e.2 += f64::from(p.cpu_percent);
    }
    let mut filas: Vec<FilaProceso> = por_tipo
        .into_iter()
        .map(|(tipo, (n, rss, cpu))| FilaProceso {
            tipo,
            n,
            rss_mb: rss as f64 / 1_000_000.0,
            cpu_pct: cpu,
        })
        .collect();
    filas.sort_by_key(|f| prioridad(&f.tipo));
    Some(filas)
}

// ── 5. Disco ───────────────────────────────────────────────────────────

/// Tamaño de una ruta sin seguir enlaces (archivo o suma recursiva de un
/// directorio); `None` cuando no existe o no se puede leer.
fn tamano(ruta: &Path) -> Option<u64> {
    let meta = std::fs::symlink_metadata(ruta).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    if meta.is_file() {
        return Some(meta.len());
    }
    let mut total = 0u64;
    let mut pila = vec![ruta.to_path_buf()];
    while let Some(dir) = pila.pop() {
        let Ok(entradas) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entradas.flatten() {
            let Ok(tipo) = e.file_type() else {
                continue;
            };
            if tipo.is_symlink() {
                continue;
            }
            if tipo.is_dir() {
                pila.push(e.path());
            } else if let Ok(m) = e.metadata() {
                total += m.len();
            }
        }
    }
    Some(total)
}

/// Raíz del árbol actual (checkout o worktree): de ahí salen `adapters/` y
/// `proyecto.toml`.
fn repo_actual() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let out = GitCli
        .correr(&cwd, &["rev-parse", "--show-toplevel"])
        .ok()?;
    Some(PathBuf::from(out))
}

/// Worktrees roots to size: `worktrees_root` of the main checkout when a
/// repo resolves; without one, every machine parent of
/// `worktrees_parents` (new folder first, then the legacy one), so the
/// report never drops a generation.
fn raices_worktrees() -> Vec<PathBuf> {
    let maquina = || {
        let home = casa().unwrap_or_else(|| PathBuf::from("."));
        let padres = relay_core::fs::worktrees_parents(&home);
        if padres.is_empty() {
            vec![relay_core::fs::worktrees_dir(&home)]
        } else {
            padres
        }
    };
    main_checkout().map_or_else(maquina, |main| vec![relay_core::fs::worktrees_root(&main)])
}

/// The main checkout behind the current directory, when git resolves it.
fn main_checkout() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let comun = GitCli
        .correr(&cwd, &["rev-parse", "--git-common-dir"])
        .ok()?;
    let comun = PathBuf::from(comun);
    let comun = if comun.is_absolute() {
        comun
    } else {
        cwd.join(comun)
    };
    let comun = relay_core::fs::canonical(&comun).ok()?;
    let main = comun.parent()?.to_path_buf();
    main.file_name()?;
    Some(main)
}

/// The legacy root of this project while it still exists on disk (it
/// drains on its own); `None` once nothing is left there.
fn raiz_worktrees_legada() -> Option<PathBuf> {
    let main = main_checkout()?;
    let legada = relay_core::fs::legacy_worktrees_root(&main);
    if legada != relay_core::fs::worktrees_root(&main) && legada.is_dir() {
        Some(legada)
    } else {
        None
    }
}

/// `CARGO_TARGET_DIR` efectivo: el del usuario manda, luego `[entorno_dev]`
/// de `proyecto.toml` (con `~` expandido); sin declaración, cada árbol usa
/// su `target/` y no hay una sola ruta que medir.
fn target_efectivo(repo: Option<&Path>) -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    let config = proyecto::leer(repo?).ok()?;
    proyecto::dev_env(&config)
        .get("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// El `dir` de `[resources.cache]`, con `~` expandido por la única regla de
/// relay-config; `None` cuando el proyecto no lo declara.
fn cache_de_recursos(repo: Option<&Path>) -> Option<PathBuf> {
    let config = proyecto::leer(repo?).ok()?;
    let dir = config.resources?.cache?.dir?;
    Some(PathBuf::from(proyecto::expand_home(&dir)))
}

/// El `target/` de cada árbol temporal del gate vivo, con el nombre que lo
/// identifica: los worktrees registrados de este repo que viven bajo el temp
/// de la máquina (`g-<pid>-*/wt`). El gate los registra con `git worktree
/// add` y poda los muertos, así que la lista de git es la de los vivos. Los
/// slots tibios viven bajo la raíz de worktrees y ya cuentan en esa fila.
/// `target_para` decide la ruta igual que el gate; con `CARGO_TARGET_DIR`
/// declarado todos comparten esa ruta y ya la mide su fila.
fn targets_del_gate(repo: Option<&Path>) -> Vec<(String, PathBuf)> {
    let Some(repo) = repo else {
        return Vec::new();
    };
    if target_efectivo(Some(repo)).is_some() {
        return Vec::new();
    }
    let Ok(lista) = GitCli.correr(repo, &["worktree", "list", "--porcelain"]) else {
        return Vec::new();
    };
    let temporales = relay_core::fs::temp_roots();
    let mut out = Vec::new();
    for arbol in lista
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(PathBuf::from)
    {
        let real = relay_core::fs::canonical(&arbol).unwrap_or_else(|_| arbol.clone());
        if !temporales.iter().any(|r| real.starts_with(r)) {
            continue;
        }
        // El temporal cuelga de <temp>/g-<pid>-*/wt: la base lleva el pid.
        let base = arbol
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push((
            format!("target (gate tmp {base})"),
            PathBuf::from(relay_gate::tree::target_para(None, None, None, &arbol)),
        ));
    }
    out
}

fn disco(gestion: &Path, repo: Option<&Path>) -> (Vec<FilaDisco>, f64) {
    let entrada = |nombre: &str, ruta: Option<PathBuf>| {
        let bytes = ruta.as_deref().and_then(tamano);
        FilaDisco {
            nombre: nombre.to_string(),
            ruta,
            bytes,
        }
    };
    let mut rutas: Vec<FilaDisco> = raices_worktrees()
        .into_iter()
        .enumerate()
        .map(|(i, raiz)| {
            let nombre = if i == 0 {
                "worktrees"
            } else {
                "worktrees (legacy)"
            };
            entrada(nombre, Some(raiz))
        })
        .collect();
    rutas.push(entrada("target (CARGO_TARGET_DIR)", target_efectivo(repo)));
    if let Some(legada) = raiz_worktrees_legada() {
        rutas.push(entrada("worktrees (legacy)", Some(legada)));
    }
    rutas.extend(
        targets_del_gate(repo)
            .into_iter()
            .map(|(nombre, ruta)| entrada(&nombre, Some(ruta))),
    );
    rutas.push(entrada(
        "cache ([resources.cache])",
        cache_de_recursos(repo),
    ));
    rutas.extend([
        entrada("sesiones", relay_config::rutas::sesiones_de(gestion).ok()),
        entrada("inbox/.relay", Some(gestion.join("inbox").join(".relay"))),
        entrada("~/.agent-relay", agent_relay_dir()),
    ]);
    (rutas, relay_avisos::disco::libre_gb(gestion))
}

// ── Informe ────────────────────────────────────────────────────────────

fn iso(epoch: i64) -> String {
    Ts { utc: epoch, off: 0 }.iso()
}

fn informe(gestion: &Path, dias: Option<i64>, desde: Option<i64>) -> Informe {
    let ahora = epoch_now() as i64;
    let dias_pasos = dias.unwrap_or(3);
    let dias_gate = dias.unwrap_or(1);
    let dias_sub = dias.unwrap_or(1);
    let desde_tramos = desde.unwrap_or(ahora - dias_pasos * 86_400);
    let desde_pasos = ahora - dias_pasos * 86_400;
    let repo = repo_actual();
    let adapters = firmante::adapters(&firmante::dir_adapters(
        repo.as_deref().unwrap_or_else(|| Path::new(".")),
    ));
    let (disco, libre_gb) = disco(gestion, repo.as_deref());
    let (subcomandos, subcomandos_largos) = subcomandos(
        agent_relay_dir().as_deref(),
        ahora - dias_sub * 86_400,
        ahora,
    )
    .into_iter()
    .partition(|f| !es_larga_vida(f));
    let tramos = leer_tramos(&gestion.join("inbox"), desde_tramos, ahora);
    let tramos_resumen = tramos
        .as_deref()
        .map(|filas| resumen_tramos(filas, desde_tramos, ahora))
        .unwrap_or_default();
    Informe {
        ahora: iso(ahora),
        dias_pasos,
        dias_gate,
        dias_sub,
        pasos: pasos(&gestion.join("inbox"), desde_pasos, ahora),
        tramos,
        tramos_resumen,
        desde_tramos,
        devoluciones: devoluciones(gestion, desde_pasos, ahora),
        gate: gate(gestion, (ahora - dias_gate * 86_400) as f64, ahora as f64),
        subcomandos,
        subcomandos_largos,
        procesos: procesos(&adapters),
        disco,
        libre_gb,
    }
}

fn opcion_json<T: serde::Serialize>(v: Option<T>) -> Value {
    v.map_or(Value::Null, |x| json!(x))
}

impl Informe {
    fn json(&self) -> Value {
        json!({
            "ahora": self.ahora,
            "ventana": {
                "pasos_dias": self.dias_pasos,
                "gate_dias": self.dias_gate,
                "subcomandos_dias": self.dias_sub,
            },
            "pasos": self.pasos.iter().map(|f| json!({
                "paso": f.paso,
                "nombre": f.nombre,
                "de": f.de,
                "a": f.a,
                "n": f.n,
                "mediana_s": opcion_json(f.mediana_s),
                "p90_s": opcion_json(f.p90_s),
            })).collect::<Vec<_>>(),
            "tramos": {
                "desde": iso(self.desde_tramos),
                "puntos": PUNTOS,
                "prs": self.tramos.as_ref().map(|filas| filas.iter().map(|f| json!({
                    "pr": f.pr,
                    "tramos_s": (0..PUNTOS.len() - 1)
                        .map(|i| opcion_json(f.tramo(i)))
                        .collect::<Vec<_>>(),
                })).collect::<Vec<_>>()),
                "resumen": self.tramos_resumen.iter().map(|r| json!({
                    "tramo": r.id,
                    "nombre": r.nombre,
                    "n": r.n,
                    "mediana_s": opcion_json(r.mediana_s),
                    "p90_s": opcion_json(r.p90_s),
                })).collect::<Vec<_>>(),
            },
            "devoluciones": self.devoluciones.as_ref().map(|d| json!({
                "prs_integradas": d.prs_integradas,
                "sin_devolucion": d.sin_devolucion,
                "con_devolucion": d.prs_integradas - d.sin_devolucion,
                "sin_devolucion_pct": opcion_json(d.sin_devolucion_pct),
                "devueltos_en_ventana": d.devueltos,
                "espera_n": d.espera_n,
                "espera_mediana_min": opcion_json(d.espera_mediana_min),
                "espera_total_min": opcion_json(d.espera_total_min),
            })),
            "gate": self.gate.iter().map(|f| json!({
                "tipo": f.tipo,
                "n": f.n,
                "abiertas": f.abiertas,
                "no_ok": f.no_ok,
                "espera_mediana_s": opcion_json(f.espera_mediana_s),
                "espera_p90_s": opcion_json(f.espera_p90_s),
                "corrida_mediana_s": opcion_json(f.corrida_mediana_s),
                "corrida_p90_s": opcion_json(f.corrida_p90_s),
                "corrida_max_s": opcion_json(f.corrida_max_s),
            })).collect::<Vec<_>>(),
            "subcomandos": self.subcomandos.iter().map(|f| json!({
                "cmd": f.cmd,
                "llamadas": f.llamadas,
                "total_ms": f.total_ms,
                "mediana_ms": opcion_json(f.mediana_ms),
                "max_ms": opcion_json(f.max_ms),
            })).collect::<Vec<_>>(),
            "subcomandos_largos": self.subcomandos_largos.iter().map(|f| json!({
                "cmd": f.cmd,
                "llamadas": f.llamadas,
                "total_ms": f.total_ms,
                "mediana_ms": opcion_json(f.mediana_ms),
                "max_ms": opcion_json(f.max_ms),
            })).collect::<Vec<_>>(),
            "procesos": self.procesos.as_ref().map(|filas| filas.iter().map(|f| json!({
                "tipo": f.tipo,
                "n": f.n,
                "rss_mb": (f.rss_mb * 10.0).round() / 10.0,
                "cpu_pct": (f.cpu_pct * 10.0).round() / 10.0,
            })).collect::<Vec<_>>()),
            "disco": {
                "rutas": self.disco.iter().map(|f| json!({
                    "nombre": f.nombre,
                    "ruta": f.ruta.as_ref().map(|r| r.display().to_string()),
                    "bytes": opcion_json(f.bytes),
                })).collect::<Vec<_>>(),
                "libre_gb": (self.libre_gb * 10.0).round() / 10.0,
            },
        })
    }

    fn render(&self) -> String {
        let mut out = String::new();
        let sin = "sin dato";
        let minutos = |s: Option<f64>| match s {
            Some(s) => format!("{:.1} min", s / 60.0),
            None => sin.to_string(),
        };
        let dur = |ms: f64| {
            if ms >= 3_600_000.0 {
                format!("{:.1} h", ms / 3_600_000.0)
            } else if ms >= 60_000.0 {
                format!("{:.1} min", ms / 60_000.0)
            } else if ms >= 1_000.0 {
                format!("{:.1} s", ms / 1_000.0)
            } else {
                format!("{ms:.0} ms")
            }
        };
        let bytes = |b: Option<u64>| match b {
            Some(b) => {
                let b = b as f64;
                if b >= 1_000_000_000.0 {
                    format!("{:.1} GB", b / 1_000_000_000.0)
                } else if b >= 1_000_000.0 {
                    format!("{:.1} MB", b / 1_000_000.0)
                } else if b >= 1_000.0 {
                    format!("{:.1} KB", b / 1_000.0)
                } else {
                    format!("{b:.0} B")
                }
            }
            None => sin.to_string(),
        };

        out.push_str(&format!("Rendimiento · ahora {}\n\n", self.ahora));

        out.push_str(&format!(
            "## Pasos del flujo (eventos.db; primer evento de cada tipo por pedido; ventana {} d)\n",
            self.dias_pasos
        ));
        if self.pasos.iter().all(|f| f.n == 0) {
            out.push_str(&format!("{sin}: sin eventos en la ventana\n"));
        } else {
            out.push_str(&format!(
                "{:<6} {:<12} {:<24} {:>5} {:>10} {:>10}\n",
                "paso", "nombre", "de → a", "n", "mediana", "p90"
            ));
            for f in &self.pasos {
                out.push_str(&format!(
                    "{:<6} {:<12} {:<24} {:>5} {:>10} {:>10}\n",
                    f.paso,
                    f.nombre,
                    format!("{} → {}", f.de, f.a),
                    f.n,
                    minutos(f.mediana_s),
                    minutos(f.p90_s)
                ));
            }
        }
        out.push('\n');

        out.push_str(&format!(
            "## Tramos de PR (eventos.db; primer evento de cada punto por PR; desde {})\n",
            iso(self.desde_tramos)
        ));
        let segs = |s: Option<f64>| match s {
            Some(s) if s >= 3_600.0 => format!("{:.1} h", s / 3_600.0),
            Some(s) if s >= 60.0 => format!("{:.1} min", s / 60.0),
            Some(s) => format!("{s:.0} s"),
            None => "-".to_string(),
        };
        match &self.tramos {
            None => out.push_str(&format!(
                "{sin}: tramos de PR (sin eventos legibles en inbox/.relay/eventos.db)\n"
            )),
            Some(filas) if filas.is_empty() => {
                out.push_str(&format!("{sin}: sin PR con eventos en la ventana\n"));
            }
            Some(filas) => {
                out.push_str(&format!(
                    "{:<4} {:<26} {:>4} {:>10} {:>10}\n",
                    "tramo", "nombre", "n", "mediana", "p90"
                ));
                for r in &self.tramos_resumen {
                    out.push_str(&format!(
                        "{:<4} {:<26} {:>4} {:>10} {:>10}\n",
                        r.id,
                        r.nombre,
                        r.n,
                        segs(r.mediana_s),
                        segs(r.p90_s)
                    ));
                }
                out.push_str(&format!(
                    "{:>7} {}\n",
                    "PR",
                    (0..PUNTOS.len() - 1)
                        .map(|i| format!("{:>10}", format!("T{}", i + 1)))
                        .collect::<String>()
                ));
                let recorte = filas.len().saturating_sub(TRAMOS_TEXTO_MAX);
                for f in &filas[recorte..] {
                    out.push_str(&format!("{:>7}", format!("#{}", f.pr)));
                    for i in 0..PUNTOS.len() - 1 {
                        out.push_str(&format!(" {:>10}", segs(f.tramo(i).map(|s| s as f64))));
                    }
                    out.push('\n');
                }
                if recorte > 0 {
                    out.push_str(&format!("(+{recorte} PRs anteriores; --json trae todas)\n"));
                }
                out.push_str(
                    "(- = falta el evento o el fin precede al inicio; mediana y p90 \
                     cuentan el tramo cuyo inicio cae en la ventana)\n",
                );
            }
        }
        out.push('\n');

        out.push_str(&format!(
            "## Devoluciones (eventos.db; ventana de pasos {} d; Devuelto tras la primera PrAbierta, sin los de reemplazo)\n",
            self.dias_pasos
        ));
        match &self.devoluciones {
            None => out.push_str(&format!(
                "{sin}: devoluciones (sin eventos legibles en inbox/.relay/eventos.db)\n"
            )),
            Some(d) if d.prs_integradas == 0 => {
                out.push_str(&format!("{sin}: sin PR integradas en la ventana\n"))
            }
            Some(d) => out.push_str(&format!(
                "PR integradas {} · sin devolución {} ({:.1} %) · con devolución {}\n",
                d.prs_integradas,
                d.sin_devolucion,
                d.sin_devolucion_pct.unwrap_or(0.0),
                d.prs_integradas - d.sin_devolucion
            )),
        }
        if let Some(d) = &self.devoluciones {
            match (d.espera_mediana_min, d.espera_total_min) {
                (Some(mediana), Some(total)) => out.push_str(&format!(
                    "Devuelto → siguiente ARevision: n={} · mediana {mediana:.1} min · total {total:.1} min\n",
                    d.espera_n
                )),
                _ => {
                    out.push_str(&format!("Devuelto → siguiente ARevision: {sin}\n"))
                }
            }
        }
        out.push('\n');

        out.push_str(&format!(
            "## Gate (gate-cola.jsonl; última fila por id; ventana {} d)\n",
            self.dias_gate
        ));
        if self.gate.is_empty() {
            out.push_str(&format!("{sin}: sin filas en la ventana\n"));
        } else {
            out.push_str(&format!(
                "{:<8} {:>5} {:>6} {:>7} {:>18} {:>26}\n",
                "tipo", "n", "no-ok", "abiertas", "espera med/p90", "corrida med/p90/máx"
            ));
            for f in &self.gate {
                out.push_str(&format!(
                    "{:<8} {:>5} {:>6} {:>7} {:>18} {:>26}\n",
                    f.tipo,
                    f.n,
                    f.no_ok,
                    f.abiertas,
                    format!(
                        "{} / {}",
                        minutos(f.espera_mediana_s),
                        minutos(f.espera_p90_s)
                    ),
                    format!(
                        "{} / {} / {}",
                        minutos(f.corrida_mediana_s),
                        minutos(f.corrida_p90_s),
                        minutos(f.corrida_max_s)
                    )
                ));
            }
        }
        out.push('\n');

        out.push_str(&format!(
            "## Subcomandos (tiempos.jsonl; ventana {} d; top 10 por total)\n",
            self.dias_sub
        ));
        if self.subcomandos.is_empty() {
            out.push_str(&format!("{sin}: sin líneas en la ventana\n"));
        } else {
            out.push_str(&format!(
                "{:<44} {:>8} {:>12} {:>12} {:>12}\n",
                "subcomando", "llamadas", "total", "mediana", "máx"
            ));
            for f in self.subcomandos.iter().take(10) {
                out.push_str(&format!(
                    "{:<44} {:>8} {:>12} {:>12} {:>12}\n",
                    f.cmd,
                    f.llamadas,
                    dur(f.total_ms as f64),
                    dur(f.mediana_ms.unwrap_or(0.0)),
                    dur(f.max_ms.unwrap_or(0) as f64)
                ));
            }
        }
        out.push('\n');

        out.push_str(&format!(
            "## Subcomandos de larga vida (mediana ≥ {} min por llamada)\n",
            LARGA_VIDA_MEDIANA_MIN
        ));
        if self.subcomandos_largos.is_empty() {
            out.push_str(&format!("{sin}: ninguno en la ventana\n"));
        } else {
            out.push_str(&format!(
                "{:<44} {:>8} {:>12} {:>12}\n",
                "subcomando", "llamadas", "total", "máx"
            ));
            for f in &self.subcomandos_largos {
                out.push_str(&format!(
                    "{:<44} {:>8} {:>12} {:>12}\n",
                    f.cmd,
                    f.llamadas,
                    dur(f.total_ms as f64),
                    dur(f.max_ms.unwrap_or(0) as f64)
                ));
            }
        }
        out.push('\n');

        out.push_str("## Procesos (foto ps: RSS y %CPU por tipo)\n");
        match &self.procesos {
            None => out.push_str(&format!("{sin}: no se pudo leer la tabla de procesos\n")),
            Some(filas) if filas.is_empty() => {
                out.push_str(&format!("{sin}: sin procesos del flujo\n"));
            }
            Some(filas) => {
                out.push_str(&format!(
                    "{:<20} {:>5} {:>10} {:>9}\n",
                    "tipo", "n", "RSS MB", "%CPU"
                ));
                for f in filas {
                    out.push_str(&format!(
                        "{:<20} {:>5} {:>10.1} {:>9.1}\n",
                        f.tipo, f.n, f.rss_mb, f.cpu_pct
                    ));
                }
            }
        }
        out.push('\n');

        out.push_str("## Disco (rutas administradas por el flujo)\n");
        for f in &self.disco {
            out.push_str(&format!(
                "{:<26} {:<52} {:>10}\n",
                f.nombre,
                f.ruta
                    .as_ref()
                    .map_or_else(|| "(sin declarar)".to_string(), |r| r.display().to_string()),
                bytes(f.bytes)
            ));
        }
        out.push_str(&format!(
            "{:<26} {:<52} {:>10}\n",
            "libre del volumen",
            "",
            format!("{:.1} GB", self.libre_gb)
        ));
        out
    }
}

/// `0` con el informe; `2` en mal uso; `1` si la gestión no existe.
pub fn run(args: &[String]) -> i32 {
    let pide_dias = args
        .iter()
        .any(|a| a == "--dias" || a.starts_with("--dias="));
    let dias = match args::tomar_o_igual(args, "--dias") {
        Some(texto) => match texto.parse::<i64>() {
            Ok(n) if n >= 1 => Some(n),
            _ => return crate::salida::uso(USO),
        },
        None if pide_dias => return crate::salida::uso(USO),
        None => None,
    };
    let pide_desde = args
        .iter()
        .any(|a| a == "--desde" || a.starts_with("--desde="));
    let desde = match args::tomar_o_igual(args, "--desde") {
        Some(texto) => match Ts::parse(&texto) {
            Some(t) => Some(t.utc),
            None => return crate::salida::uso(USO),
        },
        None if pide_desde => return crate::salida::uso(USO),
        None => None,
    };
    let Some(gestion) = args::posicional(args, &["--dias", "--desde"]) else {
        return crate::salida::uso(USO);
    };
    imprimir(&gestion, dias, desde, args.iter().any(|a| a == "--json"))
}

fn imprimir(gestion: &str, dias: Option<i64>, desde: Option<i64>, json: bool) -> i32 {
    let Some(gestion) = relay_core::fs::canonical(Path::new(gestion))
        .ok()
        .filter(|p| p.is_dir())
    else {
        return crate::salida::falla("rendimiento", "no existe la gestión");
    };
    let informe = informe(&gestion, dias, desde);
    if json {
        println!("{:#}", informe.json());
    } else {
        print!("{}", informe.render());
    }
    0
}
