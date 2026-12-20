//! METRICAS-LINEA: the production-line view over `tiempos.jsonl` plus the
//! request-cycle losses.
//!
//! One station table maps every relay subcommand (the `cmd` shape
//! `tiempos::empezar` records: canonical plus its first word) to one of
//! eleven stations, each typed `trabajo`, `espera` or `acompaña`. A command
//! missing from the table is never dropped: it counts under `sin estación`
//! and is listed by name. The section reads only `tiempos.jsonl` in the
//! machine registry dir (`AGENT_RELAY_DIR`, else `~/.agent-relay`), over the
//! same `--dias` window as the other measures; lines outside the window or
//! from a test probe (`test …`) do not count.
//!
//! The losses funnel reads the typed cycle events (`eventos.db`) plus the
//! merge table: per request the highest stage reached, with the ones that
//! never reached the next stage broken down by `Descartado.motivo`
//! (`atascado: …` groups as `atascado`) and the rest shown as still in
//! progress. Every stage adds up: lost + in progress + advanced = entered.

use super::fuentes::{Fuentes, TypedEvent};
use super::medidas::{percentile, ticket_of_request};
use super::{Medida, Ventana, SIN};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Name of the fallback station: a subcommand with no table row.
pub const SIN_ESTACION: &str = "sin estación";

/// Station type: real work, queue time, or accompaniment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tipo {
    Trabajo,
    Espera,
    Acompana,
}

impl Tipo {
    fn as_str(self) -> &'static str {
        match self {
            Tipo::Trabajo => "trabajo",
            Tipo::Espera => "espera",
            Tipo::Acompana => "acompaña",
        }
    }
}

/// The station of a `tiempos.jsonl` command plus its type.
///
/// The table is total: anything not listed answers `sin estación`, so no
/// subcommand is ever dropped silently. `Espera de cupo` is queue time, not
/// work; `Vigía` runs as long as its dev lives, so it is accompaniment, not
/// work. Everything else —including `Tablero`, the measurement itself— is
/// `trabajo`.
pub fn estacion_de(cmd: &str) -> (&'static str, Tipo) {
    use Tipo::{Acompana as A, Espera as E, Trabajo as T};
    match cmd {
        "inbox lanzar" | "lanzar" => ("Lanzar", T),
        "recursos slot" => ("Espera de cupo", E),
        "dev_worktree entregar" => ("Entregar", T),
        "dev_worktree registrar-pr" | "dev_worktree registrar-preview" => ("Registrar PR", T),
        "dev_worktree revisar"
        | "dev_worktree aprobar"
        | "dev_worktree retocar"
        | "dev_worktree integrar"
        | "dev_worktree retener"
        | "dev_worktree soltar"
        | "status revisar" => ("Firma y revisión", T),
        "gate_cola ejecutar"
        | "gate_cola paso"
        | "gate_cola estado"
        | "gate_cola lista"
        | "gate_cola"
        | "gate"
        | "gate deliver"
        | "gate tests-avisar"
        | "gate veredicto"
        | "gate full"
        | "gate inherited"
        | "dev_worktree mergear"
        | "dev_worktree fusionar"
        | "dev_worktree linea" => ("Gate y merge", T),
        "dev_worktree cerrar"
        | "dev_worktree cerrar_tras_merge"
        | "dev_worktree descartar"
        | "dev_worktree retirar_ticket"
        | "dev_worktree retirar_restos"
        | "dev_worktree migrar-descartes"
        | "dev_worktree"
        | "inbox retract"
        | "request transition"
        | "request reconcile"
        | "request reparar-mergeada"
        | "request comparar"
        | "request" => ("Cierre y descarte", T),
        "inbox send"
        | "inbox read"
        | "inbox leer"
        | "inbox ack"
        | "inbox check"
        | "inbox avisar"
        | "inbox messages"
        | "inbox mailboxes"
        | "inbox reemplazar"
        | "inbox sondeo"
        | "inbox traza"
        | "inbox relevada"
        | "inbox pending"
        | "inbox hook"
        | "inbox lanzables"
        | "inbox registrar"
        | "inbox pedidos"
        | "inbox pendientes"
        | "inbox lista"
        | "inbox list"
        | "inbox"
        | "avisos pasar"
        | "alarma infra-interrumpida"
        | "alarma"
        | "mandate open"
        | "mandate close"
        | "mandate next"
        | "mandate nudge"
        | "mandate show"
        | "mandate"
        | "despertar"
        | "wake"
        | "compromiso mios"
        | "compromiso"
        | "turn-end"
        | "notice" => ("Buzón y avisos", T),
        "panel"
        | "estado"
        | "estado inbox"
        | "status alta"
        | "status marcar"
        | "status depende"
        | "status reactivar"
        | "status reasignar"
        | "status sincronizar"
        | "status sin-retroceso"
        | "status tablero"
        | "status ver"
        | "status mostrar"
        | "status migrar"
        | "status lista"
        | "status estado"
        | "status reconcile"
        | "status"
        | "pendientes"
        | "pendientes MEC_OP"
        | "medir"
        | "metricas"
        | "db pedido"
        | "db"
        | "control"
        | "mapa consulta"
        | "mapa racha"
        | "mapa preparar"
        | "mapa uso"
        | "mapa"
        | "mapa-compactacion"
        | "lanzables"
        | "trinquete"
        | "trinquete list"
        | "trinquete suite"
        | "maquina"
        | "ancla"
        | "quien"
        | "verificar"
        | "sesiones show"
        | "sesiones"
        | "generar"
        | "dist build"
        | "dist publish"
        | "dist update"
        | "dist install"
        | "dist"
        | "publicar"
        | "update"
        | "build"
        | "skill_al_dia"
        | "skill_al_dia PM-urgencias"
        | "skill_al_dia inbox"
        | "stale_worktrees"
        | "archivar"
        | "away merge"
        | "away status"
        | "away"
        | "focus"
        | "focus anchor"
        | "focus ancla"
        | "focus check"
        | "focus claim"
        | "focus hook"
        | "config gate-values"
        | "config"
        | "despliegue"
        | "motor"
        | "motor instalar"
        | "motor tick"
        | "observar"
        | "observar gates-resumen"
        | "check_report"
        | "costo_fondo"
        | "log"
        | "log verify"
        | "request show"
        | "reglas"
        | "rules"
        | "signatures"
        | "pulso estado"
        | "fusionar-registro"
        | "recursos"
        | "recursos barrer" => ("Tablero", T),
        "dev_worktree reubicar" => ("Reubicar", T),
        "dev_worktree noexiste" => ("Cierre y descarte", T),
        "lanzar vigia" | "pr_watch" => ("Vigía", A),
        _ => (SIN_ESTACION, T),
    }
}

/// A test probe line (`test …`): the timing of a test run, never production
/// load. Real `tiempos.jsonl` carries no such command; the filter only
/// bites on planted probe lines.
fn es_prueba(cmd: &str) -> bool {
    cmd == "test" || cmd.starts_with("test ")
}

/// One parsed `tiempos.jsonl` line inside the window.
struct Reg {
    cmd: String,
    ms: u64,
    git_n: u64,
    git_ms: u64,
    gh_n: u64,
    gh_ms: u64,
}

fn par<T>(v: Option<&Value>, f: impl FnOnce(u64) -> T, defecto: T) -> T {
    v.and_then(Value::as_u64).map(f).unwrap_or(defecto)
}

/// Parses the file text: `(inside, outside, probes)`. Broken lines are
/// skipped silently; lines outside the window and test probes do not count.
fn leer_registros(texto: &str, v: &Ventana) -> (Vec<Reg>, usize, usize) {
    let (mut dentro, mut fuera, mut pruebas) = (Vec::new(), 0usize, 0usize);
    for linea in texto.lines() {
        let linea = linea.trim();
        if linea.is_empty() {
            continue;
        }
        let Ok(j) = serde_json::from_str::<Value>(linea) else {
            continue;
        };
        let cmd = j
            .get("cmd")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if cmd.is_empty() {
            continue;
        }
        if es_prueba(&cmd) {
            pruebas += 1;
            continue;
        }
        let ts = super::fecha::Ts::de_valor(j.get("ts").unwrap_or(&Value::Null));
        if !v.dentro(ts) {
            fuera += 1;
            continue;
        }
        let par_horas = |v: Option<&Value>| par(v, |n| n, 0);
        dentro.push(Reg {
            ms: j.get("ms").and_then(Value::as_u64).unwrap_or(0),
            git_n: j
                .get("git")
                .and_then(|g| g.get(0))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            git_ms: j
                .get("git")
                .and_then(|g| g.get(1))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            gh_n: j
                .get("gh")
                .and_then(|g| g.get(0))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            gh_ms: j
                .get("gh")
                .and_then(|g| g.get(1))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            cmd,
        });
        let _ = par_horas;
    }
    (dentro, fuera, pruebas)
}

/// One station row of the line.
#[derive(Debug, Clone)]
pub struct FilaLinea {
    pub estacion: String,
    pub tipo: Tipo,
    pub llamadas: usize,
    pub horas: f64,
    pub p50_h: f64,
    pub p90_h: f64,
    pub git_n: u64,
    pub git_h: f64,
    pub gh_n: u64,
    pub gh_h: f64,
    /// Subcommand with the most hours in this station.
    pub top_cmd: String,
    pub top_h: f64,
    /// Only the `sin estación` row carries this: the unknown commands seen.
    pub desconocidos: Vec<String>,
}

impl FilaLinea {
    /// `git` calls per call, for the top-3 ranking.
    pub fn git_por_llamada(&self) -> f64 {
        if self.llamadas == 0 {
            0.0
        } else {
            self.git_n as f64 / self.llamadas as f64
        }
    }

    fn json(&self) -> Value {
        json!({
            "estacion": self.estacion, "tipo": self.tipo.as_str(),
            "llamadas": self.llamadas, "horas": self.horas,
            "p50_h": self.p50_h, "p90_h": self.p90_h,
            "git": self.git_n, "git_h": self.git_h,
            "gh": self.gh_n, "gh_h": self.gh_h,
            "top_cmd": self.top_cmd, "top_h": self.top_h,
            "desconocidos": self.desconocidos,
        })
    }
}

/// The whole production line over the window.
#[derive(Debug, Clone)]
pub struct Linea {
    /// Rows sorted by hours inside each block; every `trabajo` row comes
    /// before any `espera` or `acompaña` row.
    pub filas: Vec<FilaLinea>,
    pub total_llamadas: usize,
    pub total_horas: f64,
    /// Top 3 stations by `git` calls per call (`estacion`, ratio).
    pub top_git: Vec<(String, f64)>,
    pub fuera_ventana: usize,
    pub pruebas: usize,
    pub fuente: String,
    pub denominador: String,
}

impl Linea {
    fn vacia(fuente: String, denominador: String) -> Linea {
        Linea {
            filas: Vec::new(),
            total_llamadas: 0,
            total_horas: 0.0,
            top_git: Vec::new(),
            fuera_ventana: 0,
            pruebas: 0,
            fuente,
            denominador,
        }
    }

    pub fn json(&self) -> Value {
        json!({
            "filas": self.filas.iter().map(FilaLinea::json).collect::<Vec<_>>(),
            "total_llamadas": self.total_llamadas, "total_horas": self.total_horas,
            "top_git_por_llamada": self.top_git.iter().map(|(e, r)| json!([e, r])).collect::<Vec<_>>(),
            "fuera_ventana": self.fuera_ventana, "pruebas": self.pruebas,
            "fuente": self.fuente, "denominador": self.denominador,
        })
    }

    /// Markdown section after the measures table. `trabajo` rows read first,
    /// then `espera` and `acompaña`, each sorted by hours.
    pub fn render(&self) -> String {
        if self.filas.is_empty() {
            return format!(
                "## Línea\n\n{SIN}: línea por estación (sin líneas de tiempos.jsonl en la ventana)\n\nFuente: {} · denominador: {}",
                self.fuente, self.denominador
            );
        }
        let mut t = vec![
            "## Línea — carga por estación".to_string(),
            String::new(),
            format!("Fuente: {} · denominador: {}", self.fuente, self.denominador),
            String::new(),
            "| estación | tipo | llamadas | horas | p50/llamada h | p90/llamada h | git | h git | gh | h gh | top subcomando |".to_string(),
            "|---|---|---|---|---|---|---|---|---|---|---|".to_string(),
        ];
        for f in &self.filas {
            t.push(format!(
                "| {} | {} | {} | {:.2} | {:.2} | {:.2} | {} | {:.2} | {} | {:.2} | {} ({:.2} h) |",
                f.estacion,
                f.tipo.as_str(),
                f.llamadas,
                f.horas,
                f.p50_h,
                f.p90_h,
                f.git_n,
                f.git_h,
                f.gh_n,
                f.gh_h,
                f.top_cmd,
                f.top_h
            ));
        }
        let top: Vec<String> = self
            .top_git
            .iter()
            .map(|(e, r)| format!("{e} ({r:.1} git/llamada)"))
            .collect();
        t.push(String::new());
        t.push(format!("top git por llamada: {}", top.join(", ")));
        if let Some(sin) = self.filas.iter().find(|f| f.estacion == SIN_ESTACION) {
            t.push(format!("sin estación: {}", sin.desconocidos.join(", ")));
        }
        t.join("\n")
    }
}

#[derive(Default)]
struct Acum {
    llamadas: usize,
    ms: u64,
    por_llamada: Vec<f64>,
    git_n: u64,
    git_ms: u64,
    gh_n: u64,
    gh_ms: u64,
    por_cmd_ms: BTreeMap<String, u64>,
}

fn agregar(regs: &[Reg], fuente: String, denominador: String) -> Linea {
    let mut por_estacion: BTreeMap<&'static str, Acum> = BTreeMap::new();
    let mut tipos: BTreeMap<&'static str, Tipo> = BTreeMap::new();
    for r in regs {
        let (est, tipo) = estacion_de(&r.cmd);
        tipos.insert(est, tipo);
        let a = por_estacion.entry(est).or_default();
        a.llamadas += 1;
        a.ms += r.ms;
        a.por_llamada.push(r.ms as f64 / 3_600_000.0);
        a.git_n += r.git_n;
        a.git_ms += r.git_ms;
        a.gh_n += r.gh_n;
        a.gh_ms += r.gh_ms;
        *a.por_cmd_ms.entry(r.cmd.clone()).or_insert(0) += r.ms;
    }
    let mut filas: Vec<FilaLinea> = por_estacion
        .into_iter()
        .map(|(est, mut a)| {
            let horas = a.ms as f64 / 3_600_000.0;
            a.por_llamada.sort_by(f64::total_cmp);
            let (p50_h, p90_h) = if a.por_llamada.is_empty() {
                (0.0, 0.0)
            } else {
                (
                    percentile(&a.por_llamada, 0.5),
                    percentile(&a.por_llamada, 0.9),
                )
            };
            let (top_cmd, top_ms) = a
                .por_cmd_ms
                .into_iter()
                .max_by_key(|(_, ms)| *ms)
                .unwrap_or_default();
            let desconocidos = if est == SIN_ESTACION {
                let mut cmds: BTreeSet<String> = BTreeSet::new();
                for r in regs {
                    if estacion_de(&r.cmd).0 == SIN_ESTACION {
                        cmds.insert(r.cmd.clone());
                    }
                }
                cmds.into_iter().collect()
            } else {
                Vec::new()
            };
            FilaLinea {
                estacion: est.to_string(),
                tipo: tipos[&est],
                llamadas: a.llamadas,
                horas,
                p50_h,
                p90_h,
                git_n: a.git_n,
                git_h: a.git_ms as f64 / 3_600_000.0,
                gh_n: a.gh_n,
                gh_h: a.gh_ms as f64 / 3_600_000.0,
                top_h: top_ms as f64 / 3_600_000.0,
                top_cmd,
                desconocidos,
            }
        })
        .collect();
    // `trabajo` first (hours desc inside), then `espera`, then `acompaña`.
    let bloque = |t: Tipo| match t {
        Tipo::Trabajo => 0,
        Tipo::Espera => 1,
        Tipo::Acompana => 2,
    };
    filas.sort_by(|a, b| {
        bloque(a.tipo)
            .cmp(&bloque(b.tipo))
            .then(b.horas.total_cmp(&a.horas))
    });
    let mut top_git: Vec<(String, f64)> = filas
        .iter()
        .map(|f| (f.estacion.clone(), f.git_por_llamada()))
        .collect();
    top_git.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    top_git.truncate(3);
    let (total_llamadas, total_ms): (usize, u64) =
        regs.iter().fold((0, 0), |(n, ms), r| (n + 1, ms + r.ms));
    Linea {
        total_llamadas,
        total_horas: total_ms as f64 / 3_600_000.0,
        top_git,
        filas,
        fuera_ventana: 0,
        pruebas: 0,
        fuente,
        denominador,
    }
}

/// Reads the line over `dir/tiempos.jsonl` (the machine registry dir, plus
/// its rotated generation when the window reaches it) and builds measure 9
/// plus the structured section. A missing or unreadable file stays
/// `sin dato`, it never estimates.
pub fn medir_linea(dir: Option<&Path>, v: &Ventana) -> (Medida, Linea) {
    let ruta = dir.map(|d| d.join("tiempos.jsonl"));
    let fuente = ruta
        .as_ref()
        .map_or("tiempos.jsonl (sin dir de máquina)".to_string(), |r| {
            r.display().to_string()
        });
    let Some(ruta) = ruta else {
        let l = Linea::vacia(fuente, "líneas de tiempos.jsonl en la ventana (n=0)".into());
        return (
            Medida::nueva(
                "10. Línea (estaciones)",
                format!("{SIN}: línea por estación (sin dir de máquina)"),
                l.fuente.clone(),
                l.denominador.clone(),
                v,
            ),
            l,
        );
    };
    let Ok(texto) = relay_core::rotation::read_since_epoch(&ruta, v.inicio.utc) else {
        let l = Linea::vacia(fuente, "líneas de tiempos.jsonl en la ventana (n=0)".into());
        return (
            Medida::nueva(
                "10. Línea (estaciones)",
                format!("{SIN}: línea por estación (sin tiempos.jsonl legible)"),
                l.fuente.clone(),
                l.denominador.clone(),
                v,
            ),
            l,
        );
    };
    let (regs, fuera, pruebas) = leer_registros(&texto, v);
    if regs.is_empty() {
        let mut l = Linea::vacia(
            fuente,
            format!(
                "líneas de tiempos.jsonl en la ventana (n=0; fuera de ventana {fuera}; pruebas {pruebas})"
            ),
        );
        l.fuera_ventana = fuera;
        l.pruebas = pruebas;
        return (
            Medida::nueva(
                "10. Línea (estaciones)",
                format!("{SIN}: línea por estación (sin líneas en la ventana)"),
                l.fuente.clone(),
                l.denominador.clone(),
                v,
            ),
            l,
        );
    }
    let mut l = agregar(
        &regs,
        fuente,
        format!(
            "líneas de tiempos.jsonl en la ventana (n={}; fuera de ventana {fuera}; pruebas {pruebas})",
            regs.len()
        ),
    );
    l.fuera_ventana = fuera;
    l.pruebas = pruebas;
    let trabajo: Vec<&FilaLinea> = l.filas.iter().filter(|f| f.tipo == Tipo::Trabajo).collect();
    let top_trabajo = trabajo
        .iter()
        .map(|f| format!("{} ({:.1} h)", f.estacion, f.horas))
        .next()
        .unwrap_or_else(|| format!("{SIN}: estaciones de trabajo"));
    let top_git = l
        .top_git
        .iter()
        .map(|(e, r)| format!("{e} ({r:.1})"))
        .collect::<Vec<_>>()
        .join(", ");
    let m = Medida::nueva(
        "10. Línea (estaciones)",
        format!(
            "{} estaciones · {:.1} h en {} llamadas · top trabajo: {top_trabajo} · top git/llamada: {top_git}",
            l.filas.len(),
            l.total_horas,
            l.total_llamadas,
        ),
        l.fuente.clone(),
        l.denominador.clone(),
        v,
    );
    (m, l)
}

/// Reads only the recent tail of `tiempos.jsonl`: chunks from the end until
/// the oldest complete line falls outside the window. Returns the tail text
/// plus how many bytes were scanned (so tests can prove the whole file is
/// never re-read) and whether the scan reached the start of the file. The
/// registry file grows by appends in time order, so once
/// the oldest buffered line predates the window every earlier line does too.
/// Lines without a parseable stamp never stop the scan (fail-open towards
/// reading more, never towards dropping data).
fn read_tail(path: &Path, window_start_utc: i64) -> std::io::Result<(String, u64, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    const CHUNK: u64 = 64 * 1024;
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    if len == 0 {
        return Ok((String::new(), 0, true));
    }
    let mut pos = len;
    // Chunks newest first: prepending each chunk to one buffer and
    // decoding the whole buffer per chunk was quadratic in the tail size
    // (PANEL-LIVIANO measured it as the panel's top CPU cost).
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    loop {
        let take = CHUNK.min(pos);
        pos -= take;
        let mut buf = vec![0u8; take as usize];
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut buf)?;
        if pos == 0 {
            chunks.push(buf);
            break;
        }
        // A chunk boundary may split a line: the bytes before the first
        // newline belong to a line whose start was not read yet, so the
        // oldest complete line starts right after it.
        let primera = buf
            .iter()
            .position(|&b| b == b'\n')
            .map(|i| primera_linea(&buf[i + 1..], &chunks));
        chunks.push(buf);
        let Some(first) = primera else {
            continue;
        };
        let first = String::from_utf8_lossy(&first);
        if first.trim().is_empty() {
            continue;
        }
        let older = serde_json::from_str::<Value>(&first)
            .ok()
            .and_then(|row| super::fecha::Ts::de_valor(row.get("ts").unwrap_or(&Value::Null)))
            .is_some_and(|ts| ts.utc < window_start_utc);
        if older {
            break;
        }
    }
    let scanned = len - pos;
    let mut tail = Vec::with_capacity(usize::try_from(scanned).unwrap_or(0));
    for chunk in chunks.iter().rev() {
        tail.extend_from_slice(chunk);
    }
    Ok((
        String::from_utf8_lossy(&tail).into_owned(),
        scanned,
        pos == 0,
    ))
}

/// [`read_tail`] across the rotation: when the live file is read to its
/// start without leaving the window, the rotated generation's tail comes
/// first. A missing live file counts as read to its start.
fn read_tail_rotated(path: &Path, window_start_utc: i64) -> std::io::Result<String> {
    let older = || read_tail(&relay_core::rotation::rotated(path), window_start_utc);
    let (text, whole) = match read_tail(path, window_start_utc) {
        Ok((text, _, whole)) => (text, whole),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return older().map(|(text, _, _)| text).map_err(|_| e);
        }
        Err(e) => return Err(e),
    };
    if !whole {
        return Ok(text);
    }
    let Ok((mut joined, _, _)) = older() else {
        return Ok(text);
    };
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined.push_str(&text);
    Ok(joined)
}

/// The bytes of the line that starts at `inicio` and may continue into the
/// newer chunks (`siguientes`, newest first), up to its newline.
fn primera_linea(inicio: &[u8], siguientes: &[Vec<u8>]) -> Vec<u8> {
    let mut linea = Vec::new();
    for parte in std::iter::once(inicio).chain(siguientes.iter().rev().map(Vec::as_slice)) {
        match parte.iter().position(|&b| b == b'\n') {
            Some(i) => {
                linea.extend_from_slice(&parte[..i]);
                return linea;
            }
            None => linea.extend_from_slice(parte),
        }
    }
    linea
}

/// The `trabajo` station with the most hours in the last 24 h, for the one
/// panel row. `None` without a readable file or without rows. Reads only
/// the 24 h tail of `tiempos.jsonl` (see [`read_tail_rotated`]): the panel
/// refreshes every few seconds and the full file is tens of MB.
pub fn top_trabajo_24h(dir: &Path, ahora_utc: i64) -> Option<(String, f64)> {
    use super::fecha::Ts;
    let start_utc = ahora_utc - 86_400;
    let v = Ventana {
        inicio: Ts {
            utc: start_utc,
            off: 0,
        },
        fin: Ts {
            utc: ahora_utc,
            off: 0,
        },
        dias: 1,
    };
    let texto = read_tail_rotated(&dir.join("tiempos.jsonl"), start_utc).ok()?;
    let (regs, _, _) = leer_registros(&texto, &v);
    if regs.is_empty() {
        return None;
    }
    let l = agregar(&regs, String::new(), String::new());
    l.filas
        .into_iter()
        .filter(|f| f.tipo == Tipo::Trabajo)
        .max_by(|a, b| a.horas.total_cmp(&b.horas))
        .map(|f| (f.estacion, f.horas))
}

// ---------------------------------------------------------------- pérdidas

/// One stage of the funnel: who entered, who never reached the next one
/// (by cause) and who is still in progress.
#[derive(Debug, Clone)]
pub struct Etapa {
    pub nombre: String,
    pub entraron: usize,
    pub perdidos: Vec<(String, usize)>,
    pub en_curso: usize,
    pub siguen: usize,
}

impl Etapa {
    fn perdidos_total(&self) -> usize {
        self.perdidos.iter().map(|(_, n)| n).sum()
    }

    fn json(&self) -> Value {
        json!({
            "etapa": self.nombre, "entraron": self.entraron,
            "perdidos": self.perdidos.iter().map(|(c, n)| json!([c, n])).collect::<Vec<_>>(),
            "en_curso": self.en_curso, "siguen": self.siguen,
        })
    }

    fn render(&self) -> String {
        let causa = if self.perdidos.is_empty() {
            "perdidos 0".to_string()
        } else {
            format!(
                "perdidos {} ({})",
                self.perdidos_total(),
                self.perdidos
                    .iter()
                    .map(|(c, n)| format!("{c}={n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        format!(
            "{}: entraron {} · {causa} · en curso {} · siguen {}",
            self.nombre, self.entraron, self.en_curso, self.siguen
        )
    }
}

/// The funnel over the five cycle stages, plus the discards of the window
/// grouped by day and cause.
#[derive(Debug, Clone)]
pub struct Perdidas {
    pub etapas: Vec<Etapa>,
    pub fuente: String,
    pub denominador: String,
    /// `día -> causa -> descartes`: the table the PO used to build by hand
    /// with sqlite.
    pub descartes: BTreeMap<String, BTreeMap<String, usize>>,
}

impl Perdidas {
    fn vacia(fuente: String, denominador: String) -> Perdidas {
        Perdidas {
            etapas: Vec::new(),
            fuente,
            denominador,
            descartes: BTreeMap::new(),
        }
    }

    pub fn json(&self) -> Value {
        let descartes: Vec<Value> = self
            .descartes
            .iter()
            .flat_map(|(dia, causas)| {
                causas
                    .iter()
                    .map(move |(causa, n)| json!({"dia": dia, "causa": causa, "n": n}))
            })
            .collect();
        json!({
            "etapas": self.etapas.iter().map(Etapa::json).collect::<Vec<_>>(),
            "fuente": self.fuente, "denominador": self.denominador,
            "descartes": descartes,
        })
    }

    /// Markdown section after the line section. Every stage adds up:
    /// perdidos + en curso + siguen = entraron.
    pub fn render(&self) -> String {
        if self.etapas.is_empty() {
            return format!(
                "## Pérdidas del flujo\n\n{SIN}: pérdidas por etapa (sin Lanzado en la ventana)\n\nFuente: {} · denominador: {}\n\n{}",
                self.fuente,
                self.denominador,
                self.render_descartes()
            );
        }
        let mut t = vec![
            "## Pérdidas del flujo — por etapa".to_string(),
            String::new(),
            format!(
                "Fuente: {} · denominador: {}",
                self.fuente, self.denominador
            ),
            String::new(),
        ];
        t.extend(self.etapas.iter().map(Etapa::render));
        t.push(String::new());
        t.push("Cada etapa suma: perdidos + en curso + siguen = entraron.".to_string());
        t.push(String::new());
        t.push(self.render_descartes());
        t.join("\n")
    }

    /// The discard table, one row per `(day, cause)`, latest day first.
    fn render_descartes(&self) -> String {
        let mut t = vec![
            "### Descartes por causa y día".to_string(),
            String::new(),
            "| día | causa | descartes |".to_string(),
            "|---|---|---|".to_string(),
        ];
        let filas: Vec<(&String, &BTreeMap<String, usize>)> = self.descartes.iter().collect();
        if filas.is_empty() {
            t.push(format!("| {SIN} | | 0 |"));
        }
        for (dia, causas) in filas.into_iter().rev() {
            for (causa, n) in causas {
                t.push(format!("| {dia} | {causa} | {n} |"));
            }
        }
        t.join("\n")
    }
}

/// Cause of one request's discard, derived from its typed events
/// (CAUSA-DERIVADA). The recorded fact wins over the PM's typed text: a
/// stuck sweep, a provider error or the watcher names itself. `None` means a
/// replacement: discarded before any delivery and with no death behind it,
/// the request continues as a new one, so it is neither a loss nor a second
/// entry in the funnel.
fn causa_de_descarte(eventos: &[(String, Option<String>)]) -> Option<String> {
    let kinds: BTreeSet<&str> = eventos.iter().map(|(k, _)| k.as_str()).collect();
    let textos: Vec<&str> = eventos
        .iter()
        .filter(|(k, _)| k == "Caido" || k == "Descartado" || k == "Detenido")
        .filter_map(|(_, r)| r.as_deref())
        .collect();
    // A cause the engine already derived names itself: `reemplazo` is the
    // one that leaves the funnel, the rest are real losses.
    let descarte = eventos
        .iter()
        .rev()
        .find(|(k, _)| k == "Descartado")
        .and_then(|(_, r)| r.as_deref());
    match descarte {
        Some("reemplazo") => return None,
        Some(r) if relay_log::causa_derivada::es_derivada(r) => return Some(r.to_string()),
        _ => {}
    }
    let vigia = |t: &&str| {
        let t = t.to_lowercase();
        t.contains("vigia") || t.contains("vigía")
    };
    if textos.iter().any(vigia) {
        return Some("vigia".to_string());
    }
    if textos
        .iter()
        .any(|t| relay_log::causa_derivada::es_error_de_proveedor(t))
    {
        return Some("proveedor".to_string());
    }
    if textos.iter().any(|t| t.starts_with("atascado:")) {
        return Some("atascado".to_string());
    }
    if kinds.contains("Detenido") {
        return Some("detencion".to_string());
    }
    let delivered = ["Entregado", "PrAbierta", "Approved"]
        .iter()
        .any(|k| kinds.contains(k));
    if !delivered && !kinds.contains("Caido") {
        return None;
    }
    Some(descarte.unwrap_or("(no reason recorded)").to_string())
}

/// Discards per day and cause over the window: one row per `Descartado`
/// event, its cause read from the whole request ([`causa_de_descarte`]).
/// A replacement is named `reemplazo` here because this table lists every
/// discard, not only the losses the funnel drops.
fn descartes_por_dia(
    eventos: &[TypedEvent],
    v: &Ventana,
) -> BTreeMap<String, BTreeMap<String, usize>> {
    let mut por_pedido: BTreeMap<&str, Vec<(String, Option<String>)>> = BTreeMap::new();
    for e in eventos {
        por_pedido
            .entry(e.request.as_str())
            .or_default()
            .push((e.kind.clone(), e.reason.clone()));
    }
    let mut tabla: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for e in eventos {
        if e.kind != "Descartado" || !v.dentro(e.ts) {
            continue;
        }
        let Some(ts) = e.ts else { continue };
        // The derived cause first; a discard with no death behind it keeps
        // the reason the event stored (a historical `bug-flujo` stays one,
        // never migrated), and only an empty one is named a replacement.
        let causa = por_pedido
            .get(e.request.as_str())
            .and_then(|eventos| {
                causa_de_descarte(eventos).or_else(|| {
                    eventos
                        .iter()
                        .rev()
                        .find(|(k, _)| k == "Descartado")
                        .and_then(|(_, r)| r.clone())
                })
            })
            .unwrap_or_else(|| "reemplazo".to_string());
        *tabla
            .entry(ts.fecha())
            .or_default()
            .entry(causa)
            .or_insert(0) += 1;
    }
    tabla
}

/// Funnel core over `(request, kind, reason, is_merge)` rows: the highest
/// stage each request reached. `Descartado` carries the loss cause, derived
/// from the request's events ([`causa_de_descarte`]): a replacement leaves
/// the funnel, a death names its fact and `atascado: …` groups as `atascado`.
/// Pure, so tests pin the sums without a database.
fn embudo(
    filas: &[(String, String, Option<String>)],
    merges: &BTreeSet<String>,
) -> (Vec<Etapa>, usize) {
    const NOMBRES: [&str; 5] = ["Lanzado", "Arrancado", "Entregado", "PrAbierta", "Merge"];
    let mut por_pedido: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    for (request, kind, reason) in filas {
        por_pedido
            .entry(request.clone())
            .or_default()
            .push((kind.clone(), reason.clone()));
    }
    let mut kindly: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut motivo: BTreeMap<String, String> = BTreeMap::new();
    for (request, eventos) in por_pedido {
        let kinds: BTreeSet<String> = eventos.iter().map(|(k, _)| k.clone()).collect();
        if kinds.contains("Descartado") {
            match causa_de_descarte(&eventos) {
                Some(causa) => {
                    motivo.insert(request.clone(), causa);
                }
                // Replacement: not a loss and not a second entry.
                None => continue,
            }
        }
        kindly.insert(request, kinds);
    }
    // Highest stage per request: Merge when its ticket merged or it closed.
    let mut maximo: BTreeMap<String, usize> = BTreeMap::new();
    for (request, kinds) in &kindly {
        let mut m = 0;
        for (i, k) in ["Lanzado", "Arrancado", "Entregado", "PrAbierta"]
            .iter()
            .enumerate()
        {
            if kinds.contains(*k) {
                m = m.max(i);
            }
        }
        let merged = kinds.contains("Cerrado")
            || ticket_of_request(request).is_some_and(|t| merges.contains(&t));
        if kinds.contains("PrAbierta") || merged {
            m = m.max(3);
        }
        if merged {
            m = 4;
        }
        maximo.insert(request.clone(), m);
    }
    let total = maximo.len();
    let mut etapas = Vec::new();
    for (i, nombre) in NOMBRES.iter().enumerate() {
        let entraron = maximo.values().filter(|m| **m >= i).count();
        let siguen = if i + 1 < NOMBRES.len() {
            maximo.values().filter(|m| **m > i).count()
        } else {
            0
        };
        let mut causas: BTreeMap<String, usize> = BTreeMap::new();
        let mut en_curso = 0;
        for (request, m) in &maximo {
            if *m != i {
                continue;
            }
            match motivo.get(request) {
                Some(c) => *causas.entry(c.clone()).or_insert(0) += 1,
                None => en_curso += 1,
            }
        }
        let mut perdidos: Vec<(String, usize)> = causas.into_iter().collect();
        perdidos.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        etapas.push(Etapa {
            nombre: nombre.to_string(),
            entraron,
            perdidos,
            en_curso,
            siguen,
        });
    }
    (etapas, total)
}

/// Builds measure 10 plus the structured funnel from the typed events and
/// the merge table. Requests are the ones with `Lanzado` inside the window;
/// their highest stage counts at any time, so every stage adds up.
pub fn medir_perdidas(f: &Fuentes, v: &Ventana) -> (Medida, Perdidas) {
    let fuente =
        "inbox/.relay/eventos.db eventos (Lanzado, Arrancado, Entregado, PrAbierta, Descartado, Cerrado) + git log --merges repo";
    if !f.typed_events_db {
        let p = Perdidas::vacia(
            fuente.into(),
            "pedidos con Lanzado en la ventana (n=0)".into(),
        );
        return (
            Medida::nueva(
                "11. Pérdidas del flujo (etapas)",
                format!("{SIN}: pérdidas por etapa (sin readable inbox/.relay/eventos.db)"),
                p.fuente.clone(),
                p.denominador.clone(),
                v,
            ),
            p,
        );
    }
    let descartes = descartes_por_dia(&f.typed_events, v);
    let mut pedidos: BTreeSet<String> = BTreeSet::new();
    for e in &f.typed_events {
        if e.kind == "Lanzado" && v.dentro(e.ts) {
            pedidos.insert(e.request.clone());
        }
    }
    if pedidos.is_empty() {
        let mut p = Perdidas::vacia(
            fuente.into(),
            "pedidos con Lanzado en la ventana (n=0)".into(),
        );
        p.descartes = descartes;
        return (
            Medida::nueva(
                "11. Pérdidas del flujo (etapas)",
                format!("{SIN}: pérdidas por etapa (sin Lanzado en la ventana)"),
                p.fuente.clone(),
                p.denominador.clone(),
                v,
            ),
            p,
        );
    }
    let merges: BTreeSet<String> = f.merges.iter().filter_map(|m| m.ticket.clone()).collect();
    let filas: Vec<(String, String, Option<String>)> = f
        .typed_events
        .iter()
        .filter(|e| pedidos.contains(&e.request))
        .map(|e| (e.request.clone(), e.kind.clone(), e.reason.clone()))
        .collect();
    let (etapas, _) = embudo(&filas, &merges);
    let p = Perdidas {
        denominador: format!("pedidos con Lanzado en la ventana (n={})", pedidos.len()),
        fuente: fuente.into(),
        etapas,
        descartes,
    };
    let valor = p
        .etapas
        .iter()
        .map(Etapa::render)
        .collect::<Vec<_>>()
        .join(" · ");
    (
        Medida::nueva(
            "11. Pérdidas del flujo (etapas)",
            valor,
            p.fuente.clone(),
            p.denominador.clone(),
            v,
        ),
        p,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ventana() -> Ventana {
        use super::super::fecha::Ts;
        Ventana::nueva(7, Ts::parse("2026-12-08T00:00:00+00:00").unwrap())
    }

    /// Every known subcommand of the real registry lands on a station: only
    /// a genuinely new command may read `sin estación`.
    #[test]
    fn tabla_cubre_todos_los_subcomandos_conocidos() {
        let conocidos = [
            "inbox lanzar",
            "lanzar",
            "recursos slot",
            "dev_worktree entregar",
            "dev_worktree registrar-pr",
            "dev_worktree registrar-preview",
            "dev_worktree revisar",
            "dev_worktree aprobar",
            "dev_worktree retocar",
            "dev_worktree integrar",
            "dev_worktree retener",
            "dev_worktree soltar",
            "status revisar",
            "gate_cola ejecutar",
            "gate_cola paso",
            "gate_cola estado",
            "gate_cola lista",
            "gate_cola",
            "gate",
            "gate deliver",
            "gate tests-avisar",
            "gate veredicto",
            "gate full",
            "gate inherited",
            "dev_worktree mergear",
            "dev_worktree fusionar",
            "dev_worktree linea",
            "dev_worktree cerrar",
            "dev_worktree cerrar_tras_merge",
            "dev_worktree descartar",
            "dev_worktree retirar_ticket",
            "dev_worktree retirar_restos",
            "dev_worktree migrar-descartes",
            "dev_worktree",
            "inbox retract",
            "request transition",
            "request reconcile",
            "request reparar-mergeada",
            "request comparar",
            "request",
            "inbox send",
            "inbox read",
            "inbox leer",
            "inbox ack",
            "inbox check",
            "inbox avisar",
            "inbox messages",
            "inbox mailboxes",
            "inbox reemplazar",
            "inbox sondeo",
            "inbox traza",
            "inbox relevada",
            "inbox pending",
            "inbox hook",
            "inbox lanzables",
            "inbox registrar",
            "inbox pedidos",
            "inbox pendientes",
            "inbox lista",
            "inbox list",
            "inbox",
            "avisos pasar",
            "alarma infra-interrumpida",
            "alarma",
            "mandate open",
            "mandate close",
            "mandate next",
            "mandate nudge",
            "mandate show",
            "mandate",
            "despertar",
            "wake",
            "compromiso mios",
            "compromiso",
            "turn-end",
            "notice",
            "panel",
            "estado",
            "estado inbox",
            "status alta",
            "status marcar",
            "status depende",
            "status reactivar",
            "status reasignar",
            "status sincronizar",
            "status sin-retroceso",
            "status tablero",
            "status ver",
            "status mostrar",
            "status migrar",
            "status lista",
            "status estado",
            "status reconcile",
            "status",
            "pendientes",
            "pendientes MEC_OP",
            "medir",
            "metricas",
            "db pedido",
            "db",
            "control",
            "mapa consulta",
            "mapa racha",
            "mapa preparar",
            "mapa uso",
            "mapa",
            "mapa-compactacion",
            "lanzables",
            "trinquete",
            "trinquete list",
            "trinquete suite",
            "maquina",
            "ancla",
            "quien",
            "verificar",
            "sesiones show",
            "sesiones",
            "generar",
            "dist build",
            "dist publish",
            "dist update",
            "dist install",
            "dist",
            "publicar",
            "update",
            "build",
            "skill_al_dia",
            "skill_al_dia PM-urgencias",
            "skill_al_dia inbox",
            "stale_worktrees",
            "archivar",
            "away merge",
            "away status",
            "away",
            "focus",
            "focus anchor",
            "focus ancla",
            "focus check",
            "focus claim",
            "focus hook",
            "config gate-values",
            "config",
            "despliegue",
            "motor",
            "motor instalar",
            "motor tick",
            "observar",
            "observar gates-resumen",
            "check_report",
            "costo_fondo",
            "log",
            "log verify",
            "request show",
            "reglas",
            "rules",
            "signatures",
            "pulso estado",
            "fusionar-registro",
            "recursos",
            "recursos barrer",
            "dev_worktree reubicar",
            "dev_worktree noexiste",
            "lanzar vigia",
            "pr_watch",
        ];
        for cmd in conocidos {
            let (est, _) = estacion_de(cmd);
            assert_ne!(
                est, SIN_ESTACION,
                "sin estación para un comando conocido: {cmd}"
            );
        }
        assert_eq!(estacion_de("comando totalmente nuevo").0, SIN_ESTACION);
    }

    #[test]
    fn espera_y_acompana_no_son_trabajo() {
        assert_eq!(
            estacion_de("recursos slot"),
            ("Espera de cupo", Tipo::Espera)
        );
        assert_eq!(estacion_de("lanzar vigia"), ("Vigía", Tipo::Acompana));
        assert_eq!(estacion_de("pr_watch"), ("Vigía", Tipo::Acompana));
        assert_eq!(estacion_de("dev_worktree entregar").1, Tipo::Trabajo);
        assert_eq!(estacion_de("inbox send").1, Tipo::Trabajo);
        assert_eq!(estacion_de("panel").1, Tipo::Trabajo);
    }

    fn linea_jsonl(ts: i64) -> String {
        format!(
            "{{\"ts\":{ts},\"cmd\":\"dev_worktree entregar\",\"ms\":3600000,\"code\":0,\"git\":[9,1000],\"gh\":[0,0],\"lentas\":[]}}\n\
             {{\"ts\":{ts},\"cmd\":\"recursos slot\",\"ms\":7200000,\"code\":0,\"git\":[0,0],\"gh\":[0,0],\"lentas\":[]}}\n\
             {{\"ts\":{ts},\"cmd\":\"lanzar vigia\",\"ms\":3600000,\"code\":0,\"git\":[1,10],\"gh\":[0,0],\"lentas\":[]}}\n\
             {{\"ts\":{ts},\"cmd\":\"comando nuevo\",\"ms\":1800000,\"code\":0,\"git\":[0,0],\"gh\":[0,0],\"lentas\":[]}}\n"
        )
    }

    #[test]
    fn ventana_fuera_y_pruebas_no_cuentan() {
        let v = ventana();
        let dentro = v.fin.utc - 100;
        let fuera = v.inicio.utc - 100;
        let texto = format!(
            "{}{{\"ts\":{fuera},\"cmd\":\"dev_worktree entregar\",\"ms\":3600000,\"code\":0,\"git\":[0,0],\"gh\":[0,0],\"lentas\":[]}}\n\
             {{\"ts\":{dentro},\"cmd\":\"test probe\",\"ms\":99999999,\"code\":0,\"git\":[0,0],\"gh\":[0,0],\"lentas\":[]}}\n",
            linea_jsonl(dentro)
        );
        let (regs, fuera_n, pruebas) = leer_registros(&texto, &v);
        assert_eq!(fuera_n, 1, "una línea fuera de ventana");
        assert_eq!(pruebas, 1, "una línea de prueba");
        assert_eq!(regs.len(), 4, "solo las cuatro de la ventana cuentan");
    }

    #[test]
    fn horas_suman_y_trabajo_va_aparte() {
        let v = ventana();
        let (regs, _, _) = leer_registros(&linea_jsonl(v.fin.utc - 100), &v);
        let l = agregar(&regs, "f".into(), "d".into());
        let suma: f64 = l.filas.iter().map(|f| f.horas).sum();
        assert!(
            (suma - l.total_horas).abs() < 1e-9,
            "las estaciones suman el total"
        );
        assert_eq!(l.total_llamadas, 4);
        let pos = |est: &str| l.filas.iter().position(|f| f.estacion == est).unwrap();
        assert!(pos("Entregar") < pos("Espera de cupo"));
        assert!(pos("Entregar") < pos("Vigía"));
        let sin = l.filas.iter().find(|f| f.estacion == SIN_ESTACION).unwrap();
        assert_eq!(sin.desconocidos, vec!["comando nuevo".to_string()]);
        let top: Vec<&str> = l.top_git.iter().map(|(e, _)| e.as_str()).collect();
        assert_eq!(top[0], "Entregar", "9 git en 1 llamada manda");
    }

    #[test]
    fn perdidas_suman_y_atascado_agrupa() {
        let filas = vec![
            ("P1".to_string(), "Lanzado".to_string(), None),
            ("P1".to_string(), "Arrancado".to_string(), None),
            ("P1".to_string(), "Entregado".to_string(), None),
            ("P1".to_string(), "PrAbierta".to_string(), None),
            ("P2".to_string(), "Lanzado".to_string(), None),
            (
                "P2".to_string(),
                "Caido".to_string(),
                Some("test rojo".to_string()),
            ),
            (
                "P2".to_string(),
                "Descartado".to_string(),
                Some("bug-flujo".to_string()),
            ),
            ("P3".to_string(), "Lanzado".to_string(), None),
            ("P3".to_string(), "Arrancado".to_string(), None),
            (
                "P3".to_string(),
                "Descartado".to_string(),
                Some("atascado: lanzado 21600s".to_string()),
            ),
            ("P4".to_string(), "Lanzado".to_string(), None),
            ("P4".to_string(), "Arrancado".to_string(), None),
            (
                "P4".to_string(),
                "Descartado".to_string(),
                Some("atascado: en_gate 3600s".to_string()),
            ),
            ("P5".to_string(), "Lanzado".to_string(), None),
        ];
        let (etapas, total) = embudo(&filas, &BTreeSet::from(["P1".to_string()]));
        assert_eq!(total, 5);
        let lanzado = &etapas[0];
        assert_eq!(lanzado.entraron, 5);
        assert_eq!(lanzado.perdidos, vec![("bug-flujo".to_string(), 1)]);
        assert_eq!(lanzado.en_curso, 1, "P5 sigue en curso");
        assert_eq!(lanzado.siguen, 3);
        assert_eq!(
            lanzado.perdidos.iter().map(|(_, n)| n).sum::<usize>()
                + lanzado.en_curso
                + lanzado.siguen,
            lanzado.entraron
        );
        let arrancado = &etapas[1];
        assert_eq!(arrancado.entraron, 3);
        assert_eq!(arrancado.perdidos, vec![("atascado".to_string(), 2)]);
        assert_eq!(arrancado.en_curso, 0);
        assert_eq!(arrancado.siguen, 1);
        for e in &etapas {
            assert_eq!(
                e.perdidos_total() + e.en_curso + e.siguen,
                e.entraron,
                "la etapa {} suma",
                e.nombre
            );
        }
        assert_eq!(etapas[4].entraron, 1, "P1 llegó a merge");
    }

    /// CAUSA-DERIVADA: el reemplazo sin muerte no cuenta como perdido y la
    /// pérdida se desglosa por la causa derivada del hecho (proveedor,
    /// atasco, detención), no por el texto que tipeó el PM.
    #[test]
    fn perdidas_separan_reemplazo_de_muerte_y_desglosan_la_causa() {
        let filas = vec![
            // Reemplazo: descartado sin muerte y sin entrega.
            ("R".to_string(), "Lanzado".to_string(), None),
            (
                "R".to_string(),
                "Descartado".to_string(),
                Some("bug-flujo".to_string()),
            ),
            // Muerte por error del proveedor.
            ("P".to_string(), "Lanzado".to_string(), None),
            (
                "P".to_string(),
                "Caido".to_string(),
                Some("Timed out waiting for response".to_string()),
            ),
            (
                "P".to_string(),
                "Descartado".to_string(),
                Some("bug-flujo".to_string()),
            ),
            // Muerte por atasco del vigía de plazos.
            ("A".to_string(), "Lanzado".to_string(), None),
            (
                "A".to_string(),
                "Caido".to_string(),
                Some("atascado: lanzado 600s".to_string()),
            ),
            (
                "A".to_string(),
                "Descartado".to_string(),
                Some("bug-flujo".to_string()),
            ),
            // Detención pedida.
            ("D".to_string(), "Lanzado".to_string(), None),
            (
                "D".to_string(),
                "Detenido".to_string(),
                Some("parado por el PM".to_string()),
            ),
            (
                "D".to_string(),
                "Descartado".to_string(),
                Some("bug-flujo".to_string()),
            ),
            // Causa ya derivada por el motor al descartar.
            ("V".to_string(), "Lanzado".to_string(), None),
            (
                "V".to_string(),
                "Descartado".to_string(),
                Some("vigia".to_string()),
            ),
        ];
        let (etapas, total) = embudo(&filas, &BTreeSet::new());
        assert_eq!(total, 4, "el reemplazo no entra al embudo");
        let lanzado = &etapas[0];
        assert_eq!(lanzado.entraron, 4);
        assert_eq!(
            lanzado.perdidos,
            vec![
                ("atascado".to_string(), 1),
                ("detencion".to_string(), 1),
                ("proveedor".to_string(), 1),
                ("vigia".to_string(), 1),
            ],
            "el desglose nombra el hecho, no el texto del PM"
        );
        assert_eq!(lanzado.en_curso, 0);
        assert_eq!(
            lanzado.perdidos.iter().map(|(_, n)| n).sum::<usize>(),
            4,
            "el desglose suma los perdidos"
        );
    }

    #[test]
    fn sin_tiempos_es_sin_dato() {
        let v = ventana();
        let (m, l) = medir_linea(None, &v);
        assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
        assert!(l.filas.is_empty());
        let (m, _) = medir_linea(Some(Path::new("/no/existe")), &v);
        assert!(m.valor.starts_with("sin dato:"), "{}", m.valor);
    }

    /// `n` registry lines ending at `fin`, one per minute, oldest first; the
    /// first two fall a week before the window so `fuera_ventana` counts too.
    fn registry_lines(fin: i64, n: i64) -> Vec<String> {
        let cmds = ["dev_worktree entregar", "recursos slot", "inbox lanzar"];
        (0..n)
            .map(|i| {
                let ts = if i < 2 { fin - 8 * 86_400 - i } else { fin - (n - i) * 60 };
                format!(
                    "{{\"ts\":{ts},\"cmd\":\"{}\",\"ms\":{},\"code\":0,\"git\":[{i},5],\"gh\":[0,0],\"lentas\":[]}}",
                    cmds[(i % 3) as usize],
                    60_000 + i * 1_000
                )
            })
            .collect()
    }

    fn summary(l: &Linea) -> (usize, String, usize, Vec<(String, String)>) {
        (
            l.total_llamadas,
            format!("{:.6}", l.total_horas),
            l.fuera_ventana,
            l.filas
                .iter()
                .map(|f| (f.estacion.clone(), format!("{:.6}", f.horas)))
                .collect(),
        )
    }

    #[test]
    fn a_window_across_the_rotation_measures_like_one_file() {
        // ROTAR-ARCHIVOS-RELAY: the older half of the registry sits in the
        // rotated `tiempos.jsonl.1`; the measure over a window that covers
        // both halves equals the measure over the unrotated file.
        let v = ventana();
        let lines = registry_lines(v.fin.utc, 40);
        let whole = tempfile::tempdir().expect("tempdir");
        std::fs::write(whole.path().join("tiempos.jsonl"), lines.join("\n") + "\n")
            .expect("write whole");
        let split = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            split.path().join("tiempos.jsonl.1"),
            lines[..25].join("\n") + "\n",
        )
        .expect("write rotated");
        std::fs::write(
            split.path().join("tiempos.jsonl"),
            lines[25..].join("\n") + "\n",
        )
        .expect("write current");
        let (_, a) = medir_linea(Some(whole.path()), &v);
        let (_, b) = medir_linea(Some(split.path()), &v);
        assert_eq!(a.total_llamadas, 38, "38 lines in the window");
        assert_eq!(summary(&a), summary(&b));
    }

    #[test]
    fn top_24h_reads_the_rotated_file_when_the_current_one_is_younger() {
        // The current file starts after the 24 h window opened: the panel
        // row adds the rotated tail, same answer as the unrotated file.
        let now = 1_800_000_000i64;
        let lines = registry_lines(now, 40);
        let whole = tempfile::tempdir().expect("tempdir");
        std::fs::write(whole.path().join("tiempos.jsonl"), lines.join("\n") + "\n")
            .expect("write whole");
        let split = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            split.path().join("tiempos.jsonl.1"),
            lines[..25].join("\n") + "\n",
        )
        .expect("write rotated");
        std::fs::write(
            split.path().join("tiempos.jsonl"),
            lines[25..].join("\n") + "\n",
        )
        .expect("write current");
        let a = top_trabajo_24h(whole.path(), now).expect("top whole");
        let b = top_trabajo_24h(split.path(), now).expect("top split");
        assert_eq!(a.0, b.0);
        assert!((a.1 - b.1).abs() < 1e-9, "{a:?} vs {b:?}");
    }

    #[test]
    fn top_24h_scans_only_the_tail() {
        // A large prefix outside the 24 h window plus a small recent
        // suffix: the scan answers from the tail without re-reading the
        // whole file.
        let dir = tempfile::tempdir().expect("tempdir");
        let now = 1_800_000_000i64;
        let start = now - 86_400;
        let mut body = String::new();
        for i in 0..3000 {
            body.push_str(&format!(
                "{{\"ts\":{},\"cmd\":\"panel\",\"ms\":3600000,\"code\":0,\"git\":[0,0],\"gh\":[0,0],\"lentas\":[]}}\n",
                start - 3600 - i
            ));
        }
        body.push_str(&format!(
            "{{\"ts\":{start},\"cmd\":\"dev_worktree entregar\",\"ms\":3600000,\"code\":0,\"git\":[0,0],\"gh\":[0,0],\"lentas\":[]}}\n\
             {{\"ts\":{start},\"cmd\":\"dev_worktree entregar\",\"ms\":3600000,\"code\":0,\"git\":[0,0],\"gh\":[0,0],\"lentas\":[]}}\n\
             {{\"ts\":{start},\"cmd\":\"recursos slot\",\"ms\":3600000,\"code\":0,\"git\":[0,0],\"gh\":[0,0],\"lentas\":[]}}\n"
        ));
        let path = dir.path().join("tiempos.jsonl");
        std::fs::write(&path, &body).expect("write tiempos");
        let total = std::fs::metadata(&path).expect("metadata").len();
        let (_, scanned, _) = read_tail(&path, start).expect("read tail");
        assert!(
            scanned * 2 < total,
            "tail scan read {scanned} of {total} bytes"
        );
        let top = top_trabajo_24h(dir.path(), now).expect("top station");
        assert_eq!(top.0, "Entregar");
        assert!(
            (top.1 - 2.0).abs() < 1e-9,
            "two 1 h deliveries make 2 h, got {}",
            top.1
        );
    }

    /// CAUSA-DESCARTE-SEPARADA: la tabla que antes se armaba a mano con
    /// sqlite sale de los eventos, agrupada por día y causa derivada.
    #[test]
    fn descartes_por_dia_agrupa_causa_y_dia() {
        use super::super::fecha::Ts;
        let v = ventana();
        let ev = |request: &str, kind: &str, ts: &str, reason: Option<&str>| TypedEvent {
            request: request.to_string(),
            kind: kind.to_string(),
            ts: Ts::parse(ts),
            reason: reason.map(str::to_string),
            sesion: None,
            pr: None,
            actor: String::new(),
        };
        let dentro = "2026-12-05T12:00:00+00:00";
        let fuera = "2026-11-20T12:00:00+00:00";
        let eventos = vec![
            ev("P1", "Lanzado", dentro, None),
            ev("P1", "Caido", dentro, Some("atascado: lanzado 600s")),
            ev("P1", "Descartado", dentro, Some("bug-flujo")),
            ev("P2", "Lanzado", dentro, None),
            ev("P2", "Descartado", dentro, Some("sin-sesion")),
            ev("P3", "Lanzado", fuera, None),
            ev("P3", "Descartado", fuera, Some("bug-flujo")),
        ];
        let tabla = descartes_por_dia(&eventos, &v);
        assert_eq!(tabla["2026-12-05"]["atascado"], 1);
        assert_eq!(tabla["2026-12-05"]["sin-sesion"], 1);
        assert!(
            !tabla.contains_key("2026-11-20"),
            "fuera de ventana no cuenta: {tabla:?}"
        );
    }
}
