//! `relay panel` interactivo (UI-PULSO, fase 1): pulso del enjambre en
//! vivo en la terminal, solo lectura.
//!
//! Evoluciona el `relay panel` actual: en una TTY sin flags de foto dibuja
//! esta TUI con ratatui dentro del mismo binario; con `--una-vez`,
//! `--json`, `--refrescos` o sin TTY rige la foto legada de `panel_live`.
//!
//! La TUI lee `eventos.db` en modo solo lectura y redibuja cuando el
//! archivo cambia, avisada por el sistema operativo (crate `notify`): no
//! hay polling. `--cada` queda solo como respaldo cuando el aviso no se
//! puede armar. La UI nunca escribe en la base: la abre con
//! `SQLITE_OPEN_READ_ONLY` mas `PRAGMA query_only=ON`, y sin archivo
//! muestra el ultimo estado conocido (o el vacio) sin crear nada.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

// ---------------------------------------------------------------- foto

/// Pedidos agrupados por estado normalizado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GrupoEstado {
    /// Estado normalizado (`consultas::normalizar`).
    pub estado: String,
    /// Cuantos pedidos.
    pub n: usize,
    /// Ids ordenados (los primeros [`TOP_IDS`]).
    pub ids: Vec<String>,
    /// Ids que no caben en [`TOP_IDS`].
    pub resto: usize,
}

/// Una fila de la cola de lanzamiento con el ultimo veredicto del gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilaCola {
    /// Id del pedido.
    pub id: String,
    /// Etapa de la cola (`encolado`, `tomado`, `bloqueado`, `descartado`).
    pub etapa: String,
    /// Ultimo veredicto del gate (`ok-…`, `rojo`, `cache`, `—`).
    pub veredicto: String,
    /// Marca temporal de la fila.
    pub ts: String,
}

/// Una PR abierta con sus pedidos y firmas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilaPr {
    /// Numero de PR.
    pub pr: String,
    /// `abierta` o `cerrada`.
    pub estado: String,
    /// Ids de pedidos, ordenados.
    pub pedidos: Vec<String>,
    /// Firmas registradas sobre la PR.
    pub firmas: usize,
}

/// Una sesion registrada con su buzon y su vida.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilaPm {
    /// Buzon de la sesion.
    pub buzon: String,
    /// Rol (`pm`, `dev`, …).
    pub rol: String,
    /// Id de sesion.
    pub sesion: String,
    /// La sesion sostiene trabajo abierto.
    pub vivo: bool,
}

/// Un pedido rechazado al lanzar, tal como lo lee
/// `relay_engine::proyeccion::rechazados` del recibo bloqueado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilaRechazo {
    /// Ticket del pedido.
    pub ticket: String,
    /// Id del pedido.
    pub pedido: String,
    /// Motivo registrado del bloqueo (`error` del recibo).
    pub motivo: String,
    /// Arreglo (`aviso::arreglo`): relanzar o descartar.
    pub arreglo: String,
}

/// Foto de solo lectura de una gestion: pedidos por estado, cola del gate
/// con su veredicto, PRs abiertas y PMs con sus devs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Foto {
    /// Nombre de la gestion (del registro).
    pub gestion: String,
    /// Marca de novedad (`marca_novedad`) al leer, si habia base.
    pub marca: Option<i64>,
    /// Habia `eventos.db`: sin motor la vista muestra el ultimo estado.
    pub hay_base: bool,
    /// Pedidos por estado, por conteo descendente.
    pub pedidos: Vec<GrupoEstado>,
    /// Cola de lanzamiento con veredicto.
    pub cola: Vec<FilaCola>,
    /// PRs con pedidos.
    pub prs: Vec<FilaPr>,
    /// Sesiones con vida.
    pub pms: Vec<FilaPm>,
    /// Pedidos rechazados al lanzar, aun bloqueados.
    pub rechazados: Vec<FilaRechazo>,
}

/// Ids mostrados por grupo de estado antes del `+N mas`.
const TOP_IDS: usize = 8;
/// Filas de gate recordadas por pedido (la ultima manda).
const TOP_GATE: usize = 200;

/// Raiz de inbox de la gestion y ruta de su base.
fn rutas(gestion: &Path) -> (PathBuf, PathBuf) {
    let inbox = relay_core::inbox::resolve_inbox(gestion);
    let db = relay_log::ruta_db(&inbox);
    (inbox, db)
}

/// Marca de novedad de la gestion (`None` sin base): el mundo cambia solo
/// cuando esta marca cambia, asi sin eventos no hay relectura.
pub fn marca_de(gestion: &Path) -> Option<i64> {
    let (_, db) = rutas(gestion);
    let base = relay_log::abrir_lectura(&db).ok()?;
    relay_log::consultas::marca_novedad(&base).ok()
}

/// La vista esta al dia cuando su marca iguala la actual: con la misma
/// marca no hay redibujado ni lectura de la base.
#[must_use]
pub fn necesita_refresco(marca_vista: Option<i64>, marca_actual: Option<i64>) -> bool {
    marca_vista != marca_actual
}

/// Relee la foto solo cuando la marca cambio: sin eventos responde `None`
/// sin tocar la base (el `cargar` ni se llama).
pub fn refrescar_si_cambio(
    marca_vista: &mut Option<i64>,
    marca_actual: Option<i64>,
    cargar: &mut dyn FnMut() -> Foto,
) -> Option<Foto> {
    if !necesita_refresco(*marca_vista, marca_actual) {
        return None;
    }
    *marca_vista = marca_actual;
    Some(cargar())
}

/// Etapa humana del sufijo de cola.
fn etapa_de(sufijo: &str) -> &'static str {
    if sufijo.ends_with(".discarded") {
        "descartado"
    } else if sufijo.ends_with(".blocked") {
        "bloqueado"
    } else if sufijo.ends_with(".claim") {
        "tomado"
    } else {
        "encolado"
    }
}

/// Veredicto humano del resultado crudo del gate.
fn veredicto_de(resultado: &serde_json::Value) -> String {
    let texto = resultado.as_str().unwrap_or("").trim().to_ascii_lowercase();
    if texto.is_empty() {
        "—".to_string()
    } else {
        texto
    }
}

fn texto_de(valor: &serde_json::Value) -> String {
    match valor {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Null => String::new(),
        otro => otro.to_string(),
    }
}

/// Foto de solo lectura de la gestion bajo `gestion`.
pub fn foto(gestion: &Path, nombre: &str) -> Foto {
    let (inbox, db) = rutas(gestion);
    let base = relay_log::abrir_lectura(&db).ok();
    let referencia = base.as_ref();
    let entregas = relay_log::proyectar_recibo::show_deliveries(referencia, &inbox);

    let mut grupos: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut prs: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    let mut tickets: BTreeMap<String, String> = BTreeMap::new();
    for (id, datos) in &entregas {
        if let Some(ticket) = datos
            .get("ticket")
            .and_then(serde_json::Value::as_str)
            .filter(|t| !t.is_empty())
        {
            tickets.insert(id.clone(), ticket.to_string());
        }
        let crudo = datos
            .get("status")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("sin-estado");
        let estado = relay_log::consultas::normalizar(crudo).to_string();
        grupos.entry(estado).or_default().push(id.clone());
        let pr = datos.get("pr").map(texto_de).unwrap_or_default();
        if !pr.is_empty() {
            let abierta = !relay_log::consultas::es_final(crudo);
            prs.entry(pr).or_default().push((id.clone(), abierta));
        }
    }
    let mut pedidos: Vec<GrupoEstado> = grupos
        .into_iter()
        .map(|(estado, mut ids)| {
            ids.sort();
            let resto = ids.len().saturating_sub(TOP_IDS);
            let visibles = ids.iter().take(TOP_IDS).cloned().collect();
            GrupoEstado {
                estado,
                n: ids.len(),
                ids: visibles,
                resto,
            }
        })
        .collect();
    pedidos.sort_by(|a, b| b.n.cmp(&a.n).then_with(|| a.estado.cmp(&b.estado)));

    let mut veredictos: BTreeMap<String, String> = BTreeMap::new();
    if let Some(base) = referencia {
        // The newest TOP_GATE rows without their per-test list: SQLite
        // windows them, so a redraw never parses the whole gate history.
        if let Ok(filas) = relay_log::consultas::gate_rows_resumen(base, None, Some(TOP_GATE)) {
            for fila in &filas {
                let pedido = fila
                    .get("ticket")
                    .or_else(|| fila.get("id"))
                    .or_else(|| fila.get("tree"))
                    .map(texto_de)
                    .unwrap_or_default();
                if !pedido.is_empty() {
                    let veredicto = fila
                        .get("resultado")
                        .map(veredicto_de)
                        .unwrap_or_else(|| "—".to_string());
                    veredictos.insert(pedido, veredicto);
                }
            }
        }
    }
    let cola: Vec<FilaCola> = relay_log::proyectar_recibo::show_queue(referencia, &inbox)
        .into_iter()
        .map(|e| {
            let id = e
                .name
                .strip_suffix(&e.suffix)
                .unwrap_or(&e.name)
                .to_string();
            // El gate clavea por ticket, la cola por id: el veredicto se
            // busca por id y luego por el ticket del pedido.
            let veredicto = veredictos
                .get(&id)
                .or_else(|| tickets.get(&id).and_then(|t| veredictos.get(t)))
                .cloned()
                .unwrap_or_else(|| "—".to_string());
            FilaCola {
                id,
                etapa: etapa_de(&e.suffix).to_string(),
                veredicto,
                ts: e.ts,
            }
        })
        .collect();

    let firmas_por_pr: BTreeMap<String, usize> = referencia
        .and_then(|b| relay_log::consultas::firmas(b).ok())
        .unwrap_or_default()
        .iter()
        .filter_map(|f| f.get("pr").map(texto_de))
        .filter(|pr| !pr.is_empty())
        .fold(BTreeMap::new(), |mut acc, pr| {
            *acc.entry(pr).or_insert(0) += 1;
            acc
        });
    let mut prs_filas: Vec<FilaPr> = prs
        .into_iter()
        .map(|(pr, filas)| {
            let mut pedidos: Vec<String> = filas.iter().map(|(id, _)| id.clone()).collect();
            pedidos.sort();
            let estado = if filas.iter().any(|(_, abierta)| *abierta) {
                "abierta"
            } else {
                "cerrada"
            };
            FilaPr {
                firmas: firmas_por_pr.get(&pr).copied().unwrap_or(0),
                pr,
                estado: estado.to_string(),
                pedidos,
            }
        })
        .collect();
    prs_filas.sort_by(|a, b| b.estado.cmp(&a.estado).then_with(|| a.pr.cmp(&b.pr)));

    let lanzamientos = referencia
        .and_then(|b| relay_log::consultas::lanzamientos(b).ok())
        .unwrap_or_default();
    let vivas: std::collections::BTreeSet<String> = lanzamientos
        .iter()
        .filter(|f| {
            !relay_log::consultas::es_final(
                f.get("status")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(""),
            )
        })
        .filter_map(|f| {
            f.get("session")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .collect();
    let mut pms: Vec<FilaPm> = referencia
        .and_then(|b| relay_log::consultas::sesiones(b).ok())
        .unwrap_or_default()
        .iter()
        .map(|s| {
            let sesion = s
                .get("sesion")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string();
            FilaPm {
                buzon: s
                    .get("buzon")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("—")
                    .to_string(),
                rol: s
                    .get("rol")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("—")
                    .to_string(),
                vivo: vivas.contains(&sesion),
                sesion,
            }
        })
        .collect();
    pms.sort_by(|a, b| b.vivo.cmp(&a.vivo).then_with(|| a.buzon.cmp(&b.buzon)));

    // Rechazados al lanzar: la única lectura es la de `rechazados` (los
    // recibos aún `blocked` con su `error`); sin otra consulta ni regla.
    // Al relanzar (superseded) o descartar el recibo, salen solos.
    let rechazados: Vec<FilaRechazo> = relay_engine::proyeccion::rechazados(&inbox)
        .into_iter()
        .map(|r| FilaRechazo {
            ticket: r.ticket,
            pedido: r.pedido,
            motivo: r.motivo,
            arreglo: r.arreglo,
        })
        .collect();

    Foto {
        gestion: nombre.to_string(),
        marca: referencia.and_then(|b| relay_log::consultas::marca_novedad(b).ok()),
        hay_base: base.is_some(),
        pedidos,
        cola,
        prs: prs_filas,
        pms,
        rechazados,
    }
}

// ---------------------------------------------------------------- texto

/// Linea de un grupo de estados para la foto de texto.
fn linea_grupo(g: &GrupoEstado) -> String {
    let mut linea = format!("  {:<14} {:>3}", g.estado, g.n);
    if !g.ids.is_empty() {
        linea.push_str(&format!("  {}", g.ids.join(", ")));
    }
    if g.resto > 0 {
        linea.push_str(&format!("  +{} mas", g.resto));
    }
    linea
}

/// Foto en texto plano de una foto (pantallas sin ratatui, `--foto`,
/// tuberias). Se llama `foto_texto` y no `texto`: el `fn texto` canonico
/// vive en su dueno (`relay-avisos::siguiente::texto` y demas filas de la
/// tabla de `definiciones_unicas`).
#[must_use]
pub fn foto_texto(foto: &Foto) -> String {
    let mut salida = String::new();
    salida.push_str(&format!("pulso {}\n", foto.gestion));
    if !foto.hay_base {
        salida.push_str("sin motor: ultimo estado no disponible\n");
    }
    salida.push_str("== pedidos por estado ==\n");
    if foto.pedidos.is_empty() {
        salida.push_str("  (vacio)\n");
    }
    for g in &foto.pedidos {
        salida.push_str(&linea_grupo(g));
        salida.push('\n');
    }
    if !foto.rechazados.is_empty() {
        salida.push_str("== rechazados ==\n");
        for r in &foto.rechazados {
            salida.push_str(&format!(
                "  {} ({}): {} — {}\n",
                r.ticket, r.pedido, r.motivo, r.arreglo
            ));
        }
    }
    salida.push_str("== cola del gate ==\n");
    if foto.cola.is_empty() {
        salida.push_str("  (vacia)\n");
    }
    for f in &foto.cola {
        salida.push_str(&format!(
            "  {:<10} {:<28} {}  {}\n",
            f.etapa, f.id, f.veredicto, f.ts
        ));
    }
    salida.push_str("== prs ==\n");
    if foto.prs.is_empty() {
        salida.push_str("  (ninguna)\n");
    }
    for p in &foto.prs {
        salida.push_str(&format!(
            "  #{} {:<7} firmas:{}  {}\n",
            p.pr,
            p.estado,
            p.firmas,
            p.pedidos.join(", ")
        ));
    }
    salida.push_str("== pms y devs ==\n");
    if foto.pms.is_empty() {
        salida.push_str("  (sin sesiones)\n");
    }
    for pm in &foto.pms {
        salida.push_str(&format!(
            "  {} {} {}  {}\n",
            pm.buzon,
            pm.rol,
            pm.sesion,
            if pm.vivo { "vivo" } else { "idle" }
        ));
    }
    salida
}

// ---------------------------------------------------------------- tui

/// Una gestion registrada para el pulso.
#[derive(Debug, Clone)]
pub struct Gestion {
    /// Nombre (repo o gestion del registro).
    pub nombre: String,
    /// Ruta de la gestion.
    pub ruta: PathBuf,
}

/// Gestiones registradas (`proyectos.toml`), solo las que existen.
pub fn gestiones(casa: &Path) -> Vec<Gestion> {
    let base = relay_core::entorno::agent_relay_dir().unwrap_or_else(|| casa.join(".agent-relay"));
    let registro =
        relay_config::registro::leer_registro(&base.join("proyectos.toml")).unwrap_or_default();
    registro
        .lista()
        .into_iter()
        .filter(|e| Path::new(&e.gestion).is_dir())
        .map(|e| {
            let nombre = Path::new(if e.repo.is_empty() {
                &e.gestion
            } else {
                &e.repo
            })
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
            Gestion {
                nombre,
                ruta: PathBuf::from(&e.gestion),
            }
        })
        .collect()
}

/// Elige la gestion inicial: la que contiene al directorio actual (rutas
/// por `relay_core::fs`, que resuelve alias como `/tmp` en macOS) o la
/// primera registrada.
pub fn elegir(gestiones: &[Gestion], actual: &Path) -> usize {
    let canon = relay_core::fs::canonical(actual).unwrap_or_else(|_| actual.to_path_buf());
    let canon_s = relay_core::fs::resolve_alias(&canon.to_string_lossy());
    gestiones
        .iter()
        .position(|g| {
            let ruta = relay_core::fs::canonical(&g.ruta).unwrap_or_else(|_| g.ruta.clone());
            let ruta_s = relay_core::fs::resolve_alias(&ruta.to_string_lossy());
            canon_s == ruta_s || canon_s.starts_with(format!("{ruta_s}/").as_str())
        })
        .unwrap_or(0)
}

/// Secciones navegables de la TUI.
pub const SECCIONES: [&str; 4] = ["pedidos", "cola", "prs", "pms"];

/// Estado de la TUI.
pub struct App {
    /// Gestiones registradas.
    pub gestiones: Vec<Gestion>,
    /// Gestion enfocada.
    pub actual: usize,
    /// Ultima foto dibujada.
    pub foto: Foto,
    /// Marca de la foto dibujada.
    pub marca: Option<i64>,
    /// Seccion enfocada.
    pub seccion: usize,
    /// Cursor por seccion.
    pub cursores: [usize; 4],
    /// Aviso por SO (`true`) o respaldo por `--cada` (`false`).
    pub con_notify: bool,
    /// Hay que redibujar (tecla o foto nueva).
    pub sucia: bool,
    /// Machine load read from `<gestion>/.sesiones/carga.jsonl`.
    pub maquina: Maquina,
}

/// One machine-load sample (a `carga.jsonl` row). Every figure the row
/// lacks stays `None`: nothing is invented.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Muestra {
    pub ts: f64,
    pub carga_1m: Option<f64>,
    pub ncpu: Option<u64>,
    pub mem_libre_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
    pub devs: Option<u64>,
    pub suites: Option<u64>,
    /// Top consumers: `(name, cpu %, rss MB)`.
    pub top: Vec<(String, f64, f64)>,
}

/// The machine section: samples of the last hour, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Maquina {
    pub muestras: Vec<Muestra>,
    /// The line for a failed last alarm send (`relay canal`), if any.
    pub canal_error: Option<String>,
}

/// Window the sparkline covers.
const VENTANA_MAQUINA_S: f64 = 3600.0;

fn muestra_de_linea(linea: &str) -> Option<Muestra> {
    let v: serde_json::Value = serde_json::from_str(linea).ok()?;
    let ts = relay_core::tiempo::parsear_iso(v.get("ts")?.as_str()?)?;
    let num = |k: &str| v.get(k).and_then(serde_json::Value::as_f64);
    let ent = |k: &str| v.get(k).and_then(serde_json::Value::as_u64);
    let top = v
        .get("top")
        .and_then(serde_json::Value::as_array)
        .map(|a| {
            a.iter()
                .take(3)
                .filter_map(|p| {
                    Some((
                        p.get("nombre")?.as_str()?.to_string(),
                        p.get("cpu")?.as_f64()?,
                        p.get("rss_mb")?.as_f64()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Muestra {
        ts,
        carga_1m: num("carga_1m"),
        ncpu: ent("ncpu"),
        mem_libre_mb: num("mem_libre_mb"),
        mem_total_mb: num("mem_total_mb"),
        devs: ent("devs"),
        suites: ent("suites"),
        top,
    })
}

impl Maquina {
    /// The load samples of `gestion` and the machine's channel failure.
    pub fn leer(gestion: &Path) -> Self {
        Self {
            muestras: Self::muestras_de(gestion),
            canal_error: relay_core::entorno::agent_relay_dir()
                .and_then(|casa| super::panel_live::linea_error_canal(&casa)),
        }
    }

    /// Reads `<gestion>/.sesiones/carga.jsonl`; a missing, empty or
    /// unreadable file gives no samples. Corrupt lines are skipped.
    fn muestras_de(gestion: &Path) -> Vec<Muestra> {
        if gestion.as_os_str().is_empty() {
            return Vec::new();
        }
        let Ok(dir) = relay_config::rutas::sesiones_de(gestion) else {
            return Vec::new();
        };
        let ruta = dir.join("carga.jsonl");
        let Ok(bytes) = std::fs::read(&ruta) else {
            return Vec::new();
        };
        let texto = String::from_utf8_lossy(&bytes);
        let mut muestras: Vec<Muestra> = texto.lines().filter_map(muestra_de_linea).collect();
        let Some(ultimo) = muestras.last().map(|m| m.ts) else {
            return Vec::new();
        };
        muestras.retain(|m| m.ts >= ultimo - VENTANA_MAQUINA_S);
        muestras
    }
}

/// Sparkline of `carga_1m` over the samples, one block per sample.
fn sparkline(valores: &[f64]) -> String {
    const BLOQUES: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let max = valores.iter().cloned().fold(0.0_f64, f64::max);
    valores
        .iter()
        .map(|v| {
            if max <= 0.0 {
                BLOQUES[0]
            } else {
                BLOQUES[((v / max) * 7.0).round().clamp(0.0, 7.0) as usize]
            }
        })
        .collect()
}

fn lineas_maquina(m: &Maquina) -> Vec<Line<'static>> {
    let Some(u) = m.muestras.last() else {
        return vec![Line::from(Span::raw("sin muestras"))];
    };
    let carga = match (u.carga_1m, u.ncpu) {
        (Some(c), Some(n)) => format!("carga {c:.2} / {n} cpu"),
        (Some(c), None) => format!("carga {c:.2}"),
        _ => "carga sin dato".to_string(),
    };
    let mem = match (u.mem_libre_mb, u.mem_total_mb) {
        (Some(l), Some(t)) => format!("mem libre {l:.0} / {t:.0} MB"),
        (Some(l), None) => format!("mem libre {l:.0} MB"),
        _ => "mem sin dato".to_string(),
    };
    let cuenta = |k: &str, v: Option<u64>| match v {
        Some(n) => format!("{k} {n}"),
        None => format!("{k} ?"),
    };
    let serie: Vec<f64> = m.muestras.iter().filter_map(|x| x.carga_1m).collect();
    let mut lineas = vec![
        Line::from(Span::raw(format!(
            "{carga} · {mem} · {} · {}",
            cuenta("devs", u.devs),
            cuenta("suites", u.suites)
        ))),
        Line::from(Span::raw(format!("carga 60 min {}", sparkline(&serie)))),
    ];
    let top: Vec<String> = u
        .top
        .iter()
        .map(|(n, cpu, rss)| format!("{n} {cpu:.0}% {rss:.0}MB"))
        .collect();
    lineas.push(Line::from(Span::raw(if top.is_empty() {
        "top sin dato".to_string()
    } else {
        format!("top {}", top.join(" · "))
    })));
    lineas
}

impl App {
    /// Estado inicial sobre las gestiones, con la primera foto ya leida.
    pub fn nueva(mut gestiones: Vec<Gestion>, actual: usize, con_notify: bool) -> Self {
        if gestiones.is_empty() {
            gestiones.push(Gestion {
                nombre: "(sin gestiones)".to_string(),
                ruta: PathBuf::new(),
            });
        }
        let actual = actual.min(gestiones.len() - 1);
        let foto = if gestiones[actual].ruta.as_os_str().is_empty() {
            Foto {
                gestion: gestiones[actual].nombre.clone(),
                marca: None,
                hay_base: false,
                pedidos: Vec::new(),
                cola: Vec::new(),
                prs: Vec::new(),
                pms: Vec::new(),
                rechazados: Vec::new(),
            }
        } else {
            foto(&gestiones[actual].ruta, &gestiones[actual].nombre.clone())
        };
        let marca = foto.marca;
        let maquina = Maquina::leer(&gestiones[actual].ruta);
        App {
            gestiones,
            actual,
            foto,
            marca,
            seccion: 0,
            cursores: [0; 4],
            con_notify,
            sucia: true,
            maquina,
        }
    }

    /// Filas de la seccion enfocada.
    fn filas_seccion(&self) -> usize {
        match self.seccion {
            0 => self.foto.pedidos.len(),
            1 => self.foto.cola.len(),
            2 => self.foto.prs.len(),
            _ => self.foto.pms.len(),
        }
    }

    /// Mueve el cursor dentro de la seccion (`delta` con signo).
    pub fn mover(&mut self, delta: isize) {
        let n = self.filas_seccion();
        if n == 0 {
            return;
        }
        let cur = self.cursores[self.seccion] as isize;
        let next = (cur + delta).clamp(0, n as isize - 1) as usize;
        if next != self.cursores[self.seccion] {
            self.cursores[self.seccion] = next;
            self.sucia = true;
        }
    }

    /// Cambia de seccion (`delta` con signo, circular).
    pub fn seccion_mover(&mut self, delta: isize) {
        let n = SECCIONES.len() as isize;
        self.seccion = (self.seccion as isize + delta).rem_euclid(n) as usize;
        self.sucia = true;
    }

    /// Cambia de gestion (`delta` con signo, circular) y relee su foto.
    pub fn gestion_mover(&mut self, delta: isize) {
        if self.gestiones.len() < 2 {
            return;
        }
        let n = self.gestiones.len() as isize;
        self.actual = (self.actual as isize + delta).rem_euclid(n) as usize;
        self.recargar();
    }

    /// Relee la foto de la gestion enfocada.
    pub fn recargar(&mut self) {
        let g = &self.gestiones[self.actual];
        if g.ruta.as_os_str().is_empty() {
            return;
        }
        self.foto = foto(&g.ruta, &g.nombre.clone());
        self.marca = self.foto.marca;
        self.cursores = [0; 4];
        self.maquina = Maquina::leer(&g.ruta);
        self.sucia = true;
    }

    /// Rereads `carga.jsonl` (the OS told us it changed).
    pub fn recargar_maquina(&mut self) {
        let nueva = Maquina::leer(&self.gestiones[self.actual].ruta);
        if nueva != self.maquina {
            self.maquina = nueva;
            self.sucia = true;
        }
    }
}

// -- dibujado con ratatui (el backend de prueba dibuja lo mismo) --------

use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};
use ratatui::Frame;

fn bloque(titulo: &str, enfocado: bool) -> Block<'static> {
    let estilo = if enfocado {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    Block::default()
        .borders(Borders::ALL)
        .border_style(estilo)
        .title(Span::raw(titulo.to_string()))
}

fn filas_pedidos(foto: &Foto, cursor: usize) -> Vec<ListItem<'static>> {
    foto.pedidos
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let mut texto = format!("{:<14} {:>3}", g.estado, g.n);
            if !g.ids.is_empty() {
                texto.push_str(&format!("  {}", g.ids.join(", ")));
            }
            if g.resto > 0 {
                texto.push_str(&format!("  +{} mas", g.resto));
            }
            let estilo = if i == cursor {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(Span::styled(texto, estilo)))
        })
        .collect()
}

fn filas_cola(foto: &Foto, cursor: usize) -> Vec<ListItem<'static>> {
    foto.cola
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let texto = format!("{:<10} {:<28} {}  {}", f.etapa, f.id, f.veredicto, f.ts);
            let estilo = if i == cursor {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(Span::styled(texto, estilo)))
        })
        .collect()
}

fn filas_prs(foto: &Foto, cursor: usize) -> Vec<ListItem<'static>> {
    foto.prs
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let texto = format!(
                "#{} {:<7} firmas:{}  {}",
                p.pr,
                p.estado,
                p.firmas,
                p.pedidos.join(", ")
            );
            let estilo = if i == cursor {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(Span::styled(texto, estilo)))
        })
        .collect()
}

fn filas_pms(foto: &Foto, cursor: usize) -> Vec<ListItem<'static>> {
    foto.pms
        .iter()
        .enumerate()
        .map(|(i, pm)| {
            let texto = format!(
                "{} {} {}  {}",
                pm.buzon,
                pm.rol,
                pm.sesion,
                if pm.vivo { "vivo" } else { "idle" }
            );
            let estilo = if i == cursor {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(Span::styled(texto, estilo)))
        })
        .collect()
}

/// Corta `texto` a `ancho` columnas (con `…` si sobra): un motivo mas
/// largo que la vista se corta sin romperla.
fn cortar(texto: &str, ancho: usize) -> String {
    if ancho == 0 {
        return String::new();
    }
    if texto.chars().count() <= ancho {
        return texto.to_string();
    }
    let mut cortado: String = texto.chars().take(ancho - 1).collect();
    cortado.push('…');
    cortado
}

/// Filas de rechazados: ticket y motivo en una linea, el arreglo en la
/// siguiente, ambas cortadas al ancho interior del panel.
fn filas_rechazados(foto: &Foto, ancho: usize) -> Vec<ListItem<'static>> {
    let mut filas = Vec::new();
    for r in &foto.rechazados {
        filas.push(ListItem::new(Line::from(Span::raw(cortar(
            &format!("{} ({}): {}", r.ticket, r.pedido, r.motivo),
            ancho,
        )))));
        filas.push(ListItem::new(Line::from(Span::raw(cortar(
            &format!("  — {}", r.arreglo),
            ancho,
        )))));
    }
    filas
}

/// Dibuja la TUI (el mismo codigo dibuja el terminal y el backend de
/// prueba de ratatui).
pub fn dibujar(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let filas = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(8),
            Constraint::Length(1),
        ])
        .split(area);
    let modo = if app.con_notify { "notify" } else { "respaldo" };
    let marca = app
        .marca
        .map(|m| m.to_string())
        .unwrap_or_else(|| "sin-base".to_string());
    let cabeza = Paragraph::new(vec![
        Line::from(Span::styled(
            format!("pulso {}", app.foto.gestion),
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::raw(format!(
            "marca {marca} · {modo} · [ ] gestion · tab seccion · q sale"
        ))),
    ])
    .block(Block::default().borders(Borders::ALL));
    frame.render_widget(cabeza, filas[0]);

    let zonas = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(8),
            Constraint::Length(5 + u16::from(app.maquina.canal_error.is_some())),
        ])
        .split(filas[1]);
    let mut lineas = lineas_maquina(&app.maquina);
    if let Some(error) = &app.maquina.canal_error {
        lineas.insert(0, Line::from(Span::raw(error.clone())));
    }
    let maquina = Paragraph::new(lineas).block(bloque("máquina", false));
    frame.render_widget(maquina, zonas[1]);

    // Sin rechazados el cuerpo es el de siempre; con ellos aparece su
    // panel (no navegable) entre pedidos y cola, sin tocar las secciones.
    let (cuerpo, titulos, listas, enfocados) = if app.foto.rechazados.is_empty() {
        let cuerpo = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Percentage(25),
                Constraint::Percentage(30),
                Constraint::Percentage(25),
                Constraint::Percentage(20),
            ])
            .split(zonas[0])
            .to_vec();
        (
            cuerpo,
            vec!["pedidos por estado", "cola del gate", "prs", "pms y devs"],
            vec![
                filas_pedidos(&app.foto, app.cursores[0]),
                filas_cola(&app.foto, app.cursores[1]),
                filas_prs(&app.foto, app.cursores[2]),
                filas_pms(&app.foto, app.cursores[3]),
            ],
            vec![
                app.seccion == 0,
                app.seccion == 1,
                app.seccion == 2,
                app.seccion == 3,
            ],
        )
    } else {
        let cuerpo = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Percentage(15),
                Constraint::Percentage(27),
                Constraint::Percentage(20),
                Constraint::Percentage(18),
                Constraint::Percentage(20),
            ])
            .split(zonas[0])
            .to_vec();
        let ancho_rechazados = cuerpo
            .get(1)
            .map_or(0, |r| r.width.saturating_sub(2) as usize);
        (
            cuerpo,
            vec![
                "pedidos por estado",
                "rechazados",
                "cola del gate",
                "prs",
                "pms y devs",
            ],
            vec![
                filas_pedidos(&app.foto, app.cursores[0]),
                filas_rechazados(&app.foto, ancho_rechazados),
                filas_cola(&app.foto, app.cursores[1]),
                filas_prs(&app.foto, app.cursores[2]),
                filas_pms(&app.foto, app.cursores[3]),
            ],
            vec![
                app.seccion == 0,
                false,
                app.seccion == 1,
                app.seccion == 2,
                app.seccion == 3,
            ],
        )
    };
    for (i, (titulo, items)) in titulos.iter().zip(listas).enumerate() {
        let lista = List::new(items).block(bloque(titulo, enfocados[i]));
        frame.render_widget(lista, cuerpo[i]);
    }

    let pie = Paragraph::new(Line::from(Span::raw(
        "↑↓ cursor · tab sección · [ ] gestión · r recarga · q sale",
    )));
    frame.render_widget(pie, filas[2]);
}

// ---------------------------------------------------------------- bucle

/// Argumentos del pulso (los nombra `panel_live`, dueño de `relay panel`).
pub struct Args {
    /// Intervalo de respaldo cuando `notify` no se puede armar.
    pub cada: f64,
    /// Imprime la foto en texto y sale.
    pub foto: bool,
}

/// Foto en texto de la gestion enfocada (para `--foto` y tuberias).
pub fn correr_foto() -> i32 {
    let actual = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let lista = gestiones(&relay_core::entorno::casa().unwrap_or_default());
    if lista.is_empty() {
        println!("pulso: sin gestiones registradas");
        return 0;
    }
    let idx = elegir(&lista, &actual);
    let f = foto(&lista[idx].ruta, &lista[idx].nombre.clone());
    print!("{}", foto_texto(&f));
    if let Some(error) = Maquina::leer(&lista[idx].ruta).canal_error {
        println!("{error}");
    }
    let _ = std::io::stdout().flush();
    0
}

/// What the OS watcher reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aviso {
    /// `eventos.db` (or its WAL) changed.
    Base,
    /// `.sesiones/carga.jsonl` changed.
    Carga,
}

/// Watches `<inbox>/.relay` (`eventos.db`) and `<gestion>/.sesiones`
/// (`carga.jsonl`) with the OS notifier; no polling.
fn vigilar(
    relay: &Path,
    gestion: &Path,
) -> Option<(notify::RecommendedWatcher, std::sync::mpsc::Receiver<Aviso>)> {
    use notify::{RecursiveMode, Watcher as _};
    let (tx, rx) = std::sync::mpsc::channel::<Aviso>();
    let mut observador = notify::RecommendedWatcher::new(
        move |res: Result<notify::Event, notify::Error>| {
            let Ok(ev) = res else { return };
            let nombre = |n: &str| {
                ev.paths.iter().any(|p| {
                    p.file_name()
                        .and_then(|f| f.to_str())
                        .is_some_and(|f| f.starts_with(n))
                })
            };
            if nombre("eventos.db") {
                let _ = tx.send(Aviso::Base);
            }
            if nombre("carga.jsonl") {
                let _ = tx.send(Aviso::Carga);
            }
        },
        notify::Config::default(),
    )
    .ok()?;
    observador
        .watch(&relay.join(".relay"), RecursiveMode::NonRecursive)
        .ok()?;
    // The load file is optional: a gestion without `.sesiones` still works.
    if let Ok(sesiones) = relay_config::rutas::sesiones_de(gestion) {
        let _ = observador.watch(&sesiones, RecursiveMode::NonRecursive);
    }
    Some((observador, rx))
}

/// Bucle interactivo: bloqueado en el aviso del SO o en la tecla, sin
/// polling; solo relee la base cuando la marca cambio.
pub fn correr(args: &Args) -> i32 {
    if args.foto {
        return correr_foto();
    }
    use crossterm::event::{Event as Evt, KeyCode};

    let actual = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let lista = gestiones(&relay_core::entorno::casa().unwrap_or_default());
    let idx = elegir(&lista, &actual);
    let gestion_ruta = lista
        .get(idx)
        .map(|g| g.ruta.clone())
        .unwrap_or_else(|| PathBuf::from("."));
    let inbox = relay_core::inbox::resolve_inbox(&gestion_ruta);
    let vigia = vigilar(&inbox, &gestion_ruta);
    let con_notify = vigia.is_some();
    // El observador vive hasta el final del bucle: soltarlo calla el aviso.
    let (_guardia, rx) = match vigia {
        Some((w, r)) => (Some(w), Some(r)),
        None => (None, None),
    };

    let mut app = App::nueva(lista, idx, con_notify);
    let mut terminal = match enable_aplicacion() {
        Some(t) => t,
        None => {
            eprintln!("pulso: sin terminal");
            return 1;
        }
    };
    let cada = Duration::from_secs_f64(args.cada.max(1.0));
    let mut ultimo_respaldo = std::time::Instant::now();
    loop {
        if app.sucia {
            let dibuja = terminal.draw(|f| dibujar(f, &app));
            app.sucia = false;
            if dibuja.is_err() {
                break;
            }
        }
        let mut toco_base = false;
        let mut toco_carga = false;
        while let Some(aviso) = rx.as_ref().and_then(|r| r.try_recv().ok()) {
            match aviso {
                Aviso::Base => toco_base = true,
                Aviso::Carga => toco_carga = true,
            }
        }
        if toco_carga {
            app.recargar_maquina();
        }
        if !con_notify && ultimo_respaldo.elapsed() >= cada {
            ultimo_respaldo = std::time::Instant::now();
            toco_base = true;
            app.recargar_maquina();
        }
        if toco_base {
            let g = app.gestiones[app.actual].clone();
            if !g.ruta.as_os_str().is_empty() {
                let marca = marca_de(&g.ruta);
                let mut vista = app.marca;
                let mut cargador = || foto(&g.ruta, &g.nombre.clone());
                if let Some(f) = refrescar_si_cambio(&mut vista, marca, &mut cargador) {
                    app.foto = f;
                    app.marca = vista;
                    app.cursores = [0; 4];
                    app.sucia = true;
                }
            }
        }
        if crossterm::event::poll(Duration::from_millis(250)).unwrap_or(false) {
            let tecla = crossterm::event::read();
            let sale = match tecla {
                Ok(Evt::Key(k)) => match k.code {
                    KeyCode::Char('q') | KeyCode::Esc => true,
                    KeyCode::Tab | KeyCode::Right | KeyCode::Left => {
                        app.seccion_mover(if k.code == KeyCode::Left { -1 } else { 1 });
                        false
                    }
                    KeyCode::Up | KeyCode::Down => {
                        app.mover(if k.code == KeyCode::Up { -1 } else { 1 });
                        false
                    }
                    KeyCode::Char('r') => {
                        app.recargar();
                        false
                    }
                    KeyCode::Char('[') => {
                        app.gestion_mover(-1);
                        false
                    }
                    KeyCode::Char(']') => {
                        app.gestion_mover(1);
                        false
                    }
                    KeyCode::Char('c')
                        if k.modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL) =>
                    {
                        true
                    }
                    _ => false,
                },
                Ok(Evt::Resize(_, _)) => {
                    app.sucia = true;
                    false
                }
                _ => false,
            };
            if sale {
                break;
            }
        }
    }
    restaurar(terminal);
    0
}

type TerminalApp = ratatui::Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>;

/// Entra a la pantalla alterna con modo crudo.
fn enable_aplicacion() -> Option<TerminalApp> {
    use crossterm::terminal::EnterAlternateScreen;
    if crossterm::terminal::enable_raw_mode().is_err() {
        return None;
    }
    let mut salida = std::io::stdout();
    if crossterm::execute!(salida, EnterAlternateScreen).is_err() {
        let _ = crossterm::terminal::disable_raw_mode();
        return None;
    }
    ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(salida)).ok()
}

/// Sale de la pantalla alterna y devuelve el terminal.
fn restaurar(mut terminal: TerminalApp) {
    use crossterm::terminal::LeaveAlternateScreen;
    let _ = crossterm::execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = crossterm::terminal::disable_raw_mode();
    let _ = terminal.show_cursor();
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn gestion_vacia(ruta: &Path, nombre: &str) -> Foto {
        foto(ruta, nombre)
    }

    fn pantalla(app: &App, ancho: u16, alto: u16) -> String {
        let backend = TestBackend::new(ancho, alto);
        let mut terminal = ratatui::Terminal::new(backend).expect("terminal de prueba");
        terminal.draw(|f| dibujar(f, app)).expect("dibuja");
        let buf = terminal.backend().buffer().clone();
        let mut filas = Vec::new();
        for y in 0..alto {
            let mut fila = String::new();
            for x in 0..ancho {
                fila.push_str(buf[(x, y)].symbol());
            }
            filas.push(fila.trim_end().to_string());
        }
        filas.join("\n")
    }

    #[test]
    fn sin_base_no_hay_marca_ni_refresco() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(marca_de(dir.path()), None);
        let mut vista: Option<i64> = None;
        let mut llamadas = 0;
        let nada = refrescar_si_cambio(&mut vista, None, &mut || {
            llamadas += 1;
            gestion_vacia(dir.path(), "g")
        });
        assert!(nada.is_none(), "sin eventos no hay redibujado");
        assert_eq!(llamadas, 0, "sin eventos no hay lectura de la base");
        assert!(!necesita_refresco(None, None));
        assert!(necesita_refresco(None, Some(3)));
        assert!(necesita_refresco(Some(2), Some(3)));
    }

    #[test]
    fn un_evento_nuevo_provoca_un_redibujado_con_el_dato_nuevo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".relay")).expect("relay dir");
        let ruta = relay_log::ruta_db(&inbox);
        let base = relay_log::conectar(&ruta).expect("base");
        drop(base);
        let antes = foto(dir.path(), "g");
        assert!(!antes.hay_base || antes.pedidos.is_empty());

        let base = relay_log::conectar(&ruta).expect("base");
        let datos = serde_json::json!({"id":"T-99--PM-x--1","ticket":"T-99","status":"lanzado"})
            .to_string();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.delivery', ?3)",
            rusqlite::params!["T-99--PM-x--1", datos, "2026-12-01 12:00 +0000"],
        )
        .expect("inserta recibo");
        drop(base);
        let mut base = relay_log::conectar(&ruta).expect("base");
        relay_log::gate::registrar(
            &mut base,
            &serde_json::json!({
                "ticket": "T-99",
                "resultado": "ok-incremental",
                "modo": "incremental",
                "inicio": "2026-12-01T12:00:00Z",
                "sha": "abc123",
            }),
        )
        .expect("registra gate");
        drop(base);

        let despues = foto(dir.path(), "g");
        assert!(
            necesita_refresco(antes.marca, despues.marca),
            "la marca cambia con el evento"
        );
        let gestion = Gestion {
            nombre: "g".to_string(),
            ruta: dir.path().to_path_buf(),
        };
        let app_antes = App {
            gestiones: vec![gestion.clone()],
            actual: 0,
            foto: antes,
            marca: None,
            seccion: 0,
            cursores: [0; 4],
            con_notify: true,
            sucia: true,
            maquina: Maquina::default(),
        };
        let app_despues = App {
            gestiones: vec![gestion],
            actual: 0,
            foto: despues,
            marca: None,
            seccion: 0,
            cursores: [0; 4],
            con_notify: true,
            sucia: true,
            maquina: Maquina::default(),
        };
        let texto_antes = pantalla(&app_antes, 100, 30);
        let texto_despues = pantalla(&app_despues, 100, 30);
        assert!(
            !texto_antes.contains("T-99"),
            "antes del evento no esta:\n{texto_antes}"
        );
        assert!(
            texto_despues.contains("T-99"),
            "el redibujado trae el dato nuevo:\n{texto_despues}"
        );
        assert!(
            texto_despues.contains("cola del gate"),
            "la seccion de cola existe:\n{texto_despues}"
        );
    }

    fn app_en(dir: &Path) -> App {
        let g = Gestion {
            nombre: "g".to_string(),
            ruta: dir.to_path_buf(),
        };
        App::nueva(vec![g], 0, true)
    }

    fn escribe_carga(dir: &Path, filas: &[String]) {
        let sesiones = dir.join(".sesiones");
        std::fs::create_dir_all(&sesiones).expect("sesiones");
        std::fs::write(sesiones.join("carga.jsonl"), filas.join("\n") + "\n").expect("carga");
    }

    fn fila_carga(ts: &str, carga: f64, devs: u64) -> String {
        serde_json::json!({
            "ts": ts, "carga_1m": carga, "ncpu": 10, "mem_total_mb": 16384.0,
            "mem_libre_mb": 4321.0, "devs": devs, "suites": 1,
            "top": [{"pid": 1, "cpu": 45.6, "rss_mb": 90.9, "nombre": "cargo"}]
        })
        .to_string()
    }

    const MOTIVO_REJ: &str = "falta la fila sintetica de REJ-9 en el tablero";

    /// Planta (o cambia el estado de) un recibo rechazado al lanzar.
    fn planta_rechazado(dir: &Path, status: &str, motivo: &str) {
        let inbox = dir.join("inbox");
        std::fs::create_dir_all(inbox.join(".relay")).expect("relay dir");
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("base");
        let datos = serde_json::json!({
            "id": "REJ-9--PM-x--1", "ticket": "REJ-9",
            "status": status, "error": motivo,
            "prompt": "/nonexistent/synth-prompt.md",
        })
        .to_string();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) \
             VALUES('REJ-9--PM-x--1', ?1, 'h', '.json', '2026-12-01 12:00 +0000') \
             ON CONFLICT(id) DO UPDATE SET datos = excluded.datos",
            rusqlite::params![datos],
        )
        .expect("recibo rechazado");
    }

    #[test]
    fn la_foto_muestra_el_rechazo_con_ticket_motivo_y_arreglo() {
        let dir = tempfile::tempdir().expect("tempdir");
        planta_rechazado(dir.path(), "blocked", MOTIVO_REJ);
        let f = foto(dir.path(), "g");
        assert_eq!(f.rechazados.len(), 1, "un rechazado: {:?}", f.rechazados);
        assert_eq!(f.rechazados[0].ticket, "REJ-9");
        assert_eq!(f.rechazados[0].motivo, MOTIVO_REJ);
        assert!(
            f.rechazados[0]
                .arreglo
                .contains("relanza con relay inbox lanzar"),
            "arreglo de relanzar: {}",
            f.rechazados[0].arreglo
        );
        assert!(
            f.rechazados[0]
                .arreglo
                .contains("descarta con relay dev_worktree descartar"),
            "arreglo de descartar: {}",
            f.rechazados[0].arreglo
        );

        let texto = foto_texto(&f);
        assert!(texto.contains("== rechazados =="), "seccion:\n{texto}");
        assert!(texto.contains("REJ-9"), "ticket en la foto:\n{texto}");
        assert!(texto.contains(MOTIVO_REJ), "motivo en la foto:\n{texto}");
        assert!(
            texto.contains("relanza con relay inbox lanzar"),
            "arreglo en la foto:\n{texto}"
        );

        let app = app_en(dir.path());
        let pantalla = pantalla(&app, 110, 36);
        assert!(
            pantalla.contains("rechazados"),
            "panel de rechazados:\n{pantalla}"
        );
        assert!(pantalla.contains("REJ-9"), "ticket en la TUI:\n{pantalla}");
        assert!(
            pantalla.contains(MOTIVO_REJ),
            "motivo en la TUI:\n{pantalla}"
        );
        assert!(
            pantalla.contains("relanza con relay inbox lanzar"),
            "arreglo en la TUI:\n{pantalla}"
        );
    }

    #[test]
    fn el_rechazo_desaparece_al_recastarlo_o_descartarlo() {
        let dir = tempfile::tempdir().expect("tempdir");
        planta_rechazado(dir.path(), "blocked", MOTIVO_REJ);
        assert_eq!(foto(dir.path(), "g").rechazados.len(), 1);

        planta_rechazado(dir.path(), "discarded", MOTIVO_REJ);
        let tras_descarte = foto(dir.path(), "g");
        assert!(tras_descarte.rechazados.is_empty(), "descartado ya no sale");
        assert!(
            !foto_texto(&tras_descarte).contains("rechazados"),
            "la seccion de rechazados ya no sale:\n{}",
            foto_texto(&tras_descarte)
        );
        assert!(
            !foto_texto(&tras_descarte).contains(MOTIVO_REJ),
            "el motivo ya no sale"
        );

        planta_rechazado(dir.path(), "blocked", MOTIVO_REJ);
        assert_eq!(foto(dir.path(), "g").rechazados.len(), 1);
        planta_rechazado(dir.path(), "superseded", MOTIVO_REJ);
        assert!(
            foto(dir.path(), "g").rechazados.is_empty(),
            "relanzado (superseded) ya no sale"
        );
    }

    #[test]
    fn sin_rechazados_la_vista_es_la_de_siempre() {
        let dir = tempfile::tempdir().expect("tempdir");
        let f = foto(dir.path(), "g");
        assert!(f.rechazados.is_empty());
        assert_eq!(
            foto_texto(&f),
            "pulso g\n\
             sin motor: ultimo estado no disponible\n\
             == pedidos por estado ==\n\
             \u{20} (vacio)\n\
             == cola del gate ==\n\
             \u{20} (vacia)\n\
             == prs ==\n\
             \u{20} (ninguna)\n\
             == pms y devs ==\n\
             \u{20} (sin sesiones)\n"
        );
        let app = app_en(dir.path());
        let pantalla = pantalla(&app, 100, 30);
        assert!(
            !pantalla.contains("rechazados"),
            "sin rechazados no hay panel nuevo:\n{pantalla}"
        );
    }

    #[test]
    fn un_motivo_mas_largo_que_el_ancho_se_corta_sin_romper_la_vista() {
        let dir = tempfile::tempdir().expect("tempdir");
        let motivo_largo = format!("motivo-largo-REJ-9 {}", "x".repeat(300));
        planta_rechazado(dir.path(), "blocked", &motivo_largo);
        let app = app_en(dir.path());
        let pantalla = pantalla(&app, 40, 30);
        assert!(pantalla.contains("REJ-9"), "el ticket se ve:\n{pantalla}");
        assert!(
            pantalla.contains("motivo-largo-"),
            "el arranque del motivo se ve:\n{pantalla}"
        );
        assert!(
            pantalla.contains("corrige y relanza"),
            "el arreglo se ve:\n{pantalla}"
        );
        for linea in pantalla.lines() {
            assert!(
                linea.chars().count() <= 40,
                "ninguna linea pasa el ancho: {linea:?}"
            );
        }
        assert!(
            !pantalla.contains(&"x".repeat(60)),
            "el motivo queda cortado, no entero:\n{pantalla}"
        );
    }

    #[test]
    fn la_maquina_sin_carga_dice_sin_muestras() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = app_en(dir.path());
        let texto = pantalla(&app, 100, 36);
        assert!(texto.contains("máquina"), "la sección existe:\n{texto}");
        assert!(texto.contains("sin muestras"), "ausente:\n{texto}");
        escribe_carga(dir.path(), &[]);
        let mut app = app_en(dir.path());
        app.recargar_maquina();
        let texto = pantalla(&app, 100, 36);
        assert!(texto.contains("sin muestras"), "vacío:\n{texto}");
    }

    #[test]
    fn a_failed_channel_send_shows_in_the_live_view() {
        let dir = tempfile::tempdir().expect("tempdir");
        escribe_carga(dir.path(), &[fila_carga("2026-12-16T10:00:00Z", 2.5, 3)]);
        let mut app = app_en(dir.path());
        app.maquina.canal_error = None;
        let without = pantalla(&app, 110, 36);
        assert!(!without.contains("canal:"), "{without}");
        app.maquina.canal_error = Some("canal: último envío falló: boom-9".to_string());
        let with = pantalla(&app, 110, 36);
        assert!(with.contains("canal: último envío falló: boom-9"), "{with}");
        assert!(with.contains("cargo 46%"), "the rest still fits:\n{with}");
    }

    #[test]
    fn una_fila_nueva_de_carga_se_redibuja_con_su_dato() {
        let dir = tempfile::tempdir().expect("tempdir");
        escribe_carga(dir.path(), &[fila_carga("2026-12-16T10:00:00Z", 2.5, 3)]);
        let mut app = app_en(dir.path());
        let antes = pantalla(&app, 110, 36);
        assert!(antes.contains("carga 2.50 / 10 cpu"), "{antes}");
        assert!(antes.contains("devs 3"), "{antes}");
        assert!(antes.contains("cargo 46%"), "{antes}");

        escribe_carga(
            dir.path(),
            &[
                fila_carga("2026-12-16T10:00:00Z", 2.5, 3),
                "basura que no es json".to_string(),
                fila_carga("2026-12-16T10:01:00Z", 7.25, 4),
            ],
        );
        app.sucia = false;
        app.recargar_maquina();
        assert!(app.sucia, "una fila nueva pide redibujar");
        let despues = pantalla(&app, 110, 36);
        assert!(despues.contains("carga 7.25 / 10 cpu"), "{despues}");
        assert!(despues.contains("devs 4"), "{despues}");
        assert_eq!(app.maquina.muestras.len(), 2);
    }
}
