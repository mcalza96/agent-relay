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
}

/// Ids mostrados por grupo de estado antes del `+N mas`.
const TOP_IDS: usize = 8;
/// Filas de gate recordadas por pedido (la ultima manda).
const TOP_GATE: usize = 200;

/// Abre la base en modo estrictamente de solo lectura: sin archivo
/// responde `None` (los lectores nunca crean la base) y con archivo usa
/// `SQLITE_OPEN_READ_ONLY` mas `query_only`, asi la UI nunca escribe.
fn abrir_solo_lectura(ruta: &Path) -> Option<rusqlite::Connection> {
    if !ruta.is_file() {
        return None;
    }
    let base =
        rusqlite::Connection::open_with_flags(ruta, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()?;
    base.execute_batch("PRAGMA query_only=ON;").ok()?;
    Some(base)
}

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
    let base = abrir_solo_lectura(&db)?;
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
    let base = abrir_solo_lectura(&db);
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

    Foto {
        gestion: nombre.to_string(),
        marca: referencia.and_then(|b| relay_log::consultas::marca_novedad(b).ok()),
        hay_base: base.is_some(),
        pedidos,
        cola,
        prs: prs_filas,
        pms,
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
    let canon = std::fs::canonicalize(actual).unwrap_or_else(|_| actual.to_path_buf());
    let canon_s = relay_core::fs::resolve_alias(&canon.to_string_lossy());
    gestiones
        .iter()
        .position(|g| {
            let ruta = std::fs::canonicalize(&g.ruta).unwrap_or_else(|_| g.ruta.clone());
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
            }
        } else {
            foto(&gestiones[actual].ruta, &gestiones[actual].nombre.clone())
        };
        let marca = foto.marca;
        App {
            gestiones,
            actual,
            foto,
            marca,
            seccion: 0,
            cursores: [0; 4],
            con_notify,
            sucia: true,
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
        self.sucia = true;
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

    let cuerpo = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(25),
            Constraint::Percentage(30),
            Constraint::Percentage(25),
            Constraint::Percentage(20),
        ])
        .split(filas[1]);
    let titulos = ["pedidos por estado", "cola del gate", "prs", "pms y devs"];
    let listas = [
        filas_pedidos(&app.foto, app.cursores[0]),
        filas_cola(&app.foto, app.cursores[1]),
        filas_prs(&app.foto, app.cursores[2]),
        filas_pms(&app.foto, app.cursores[3]),
    ];
    for (i, (titulo, items)) in titulos.iter().zip(listas).enumerate() {
        let lista = List::new(items).block(bloque(titulo, app.seccion == i));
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
    let _ = std::io::stdout().flush();
    0
}

/// Mira `<inbox>/.relay`: avisa cuando `eventos.db` (o su WAL) cambia.
fn vigilar(relay: &Path) -> Option<(notify::RecommendedWatcher, std::sync::mpsc::Receiver<bool>)> {
    use notify::{RecursiveMode, Watcher as _};
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let mut observador = notify::RecommendedWatcher::new(
        move |res: Result<notify::Event, notify::Error>| {
            let toca = res.is_ok_and(|ev| {
                ev.paths.iter().any(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("eventos.db"))
                })
            });
            if toca {
                let _ = tx.send(true);
            }
        },
        notify::Config::default(),
    )
    .ok()?;
    observador
        .watch(&relay.join(".relay"), RecursiveMode::NonRecursive)
        .ok()?;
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
    let inbox = relay_core::inbox::resolve_inbox(
        lista
            .get(idx)
            .map(|g| g.ruta.as_path())
            .unwrap_or(Path::new(".")),
    );
    let vigia = vigilar(&inbox);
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
        while rx.as_ref().is_some_and(|r| r.try_recv().is_ok()) {
            toco_base = true;
        }
        if !con_notify && ultimo_respaldo.elapsed() >= cada {
            ultimo_respaldo = std::time::Instant::now();
            toco_base = true;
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
}
