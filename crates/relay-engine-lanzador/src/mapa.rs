//! Exploration map on demand (MAPA-EXPLORACION): when a dev session
//! explores blind — many reads in a row without an edit — the core runs
//! the project's `[mapa] consulta` once per streak and hands the text
//! back through the adapter.
//!
//! The core names no tool: the query template comes from config with
//! `{q}` and `{worktree}` placeholders substituted as whole argv entries,
//! never through a shell. Fail-open everywhere: no config, no program, a
//! failure, a timeout or an empty output all yield nothing and the caller
//! prints nothing and exits 0.
//!
//! The streak itself is one small JSON file per session in the state
//! directory the CLI resolves (`AGENT_RELAY_MAPA_DIR`, else
//! `~/.agent-relay/mapa-racha`): each `relay mapa racha` call is a fresh
//! process, so the count lives on disk. An edit resets it; the query
//! answers once per streak.
//!
//! Duplicate warning at delivery (MAPA-DUPLICADOS-ENTREGA): `entregar`
//! runs the `[mapa] duplicados` command of the project config over the
//! dev's diff and leaves its lines in the delivery report under
//! `## Posibles duplicados`. A plain-text output is a warning only.
//! GEMELOS-ANTES-DE-ENTREGAR: a JSON-object output carries pairs (every
//! top-level array entry with string `name`, `file` and `twin` fields);
//! each new function with a twin must then be reused or explained by one
//! line in the report's `## Gemelos` section ([`gemelos_sin_porque`]),
//! or `entregar` refuses. MAPA-FIRMA-PO copies that
//! section (or the fail-open line's motive, as `sin mapa de duplicados
//! (motivo)`) into the signature encargo and the delivery notice to the
//! PM via [`bloque_del_reporte`], without re-running the command.
//!
//! The core names no tool: the command template comes from config and
//! `{worktree}`/`{base}` become whole argv entries, never a shell string
//! (the spawn/wait/pipe draining is `lanzador::mapa::correr`, shared with
//! the map executor). Fail-open: a missing table or key, a missing program,
//! a failure, a timeout or an empty output all append one
//! `Duplicados no revisados: motivo=…` line to the report instead of the
//! section, and the delivery proceeds exactly as without this step.
//! Every run leaves one measurement event (provider, candidates, chars,
//! ms, or omitted reason) in the launcher tick log.
//!
//! Identifier search (CODEGRAPH-AL-BUSCAR): a recursive grep of one
//! identifier asks the code index already initialized in the worktree
//! (CodeGraph `query` + `callers`, else MCView `--orient`) and the answer
//! rides along the tool result. Fail-open and capped: no index, a failure,
//! a timeout or empty output add nothing, and the grep is never delayed
//! beyond the short cap. The launcher seeds that index in every dev
//! worktree from the project checkout (CODEGRAPH-SIN-INDICE), and when it
//! cannot answer the dev sees one line with the motive ([`Omitida`]) while
//! the measurement keeps it.
//!
//! Delivery diff (MCVIEW-AUTOMATICO): `entregar` runs `mcview --diff` over
//! the delivered commit against its delivery base and leaves the output in
//! the report under `## Diff contra main`; a missing program, a failure, a
//! timeout or an empty output only write their motive
//! (`Diff no revisado: motivo=…`) and the delivery proceeds. The core names
//! the program ([`DIFF_PROGRAMA`]): no config key and no adapter decides it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use relay_config::proyecto::MapaCfg;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use relay_engine_base::lanzador::mapa;
use relay_engine_base::lanzador::mapa::{correr, correr_rc, partir};

/// Post-compaction map (MAPA-COMPACTACION, MAPA-COMPACTACION-MCVIEW):
/// `[mapa] compactacion` may be one command or a list (each stdout its
/// own block, fail-open per command, one shared `max_chars`/`timeout_s`
/// total, `{principal}` = the changed file with the most changed
/// lines); the primitive lives with the map executor's spawn/wait
/// machinery; see [`relay_engine_base::lanzador::mapa::tras_compactar`].
pub use relay_engine_base::lanzador::mapa::tras_compactar;
/// Reads without an edit that fire the query when `[mapa] racha` is
/// absent or zero.
pub const RACHA_POR_DEFECTO: u64 = 6;

/// One dev session's read streak: how many reads since the last edit and
/// the objectives the exploration query already answered in it. One
/// objective at a time: after the threshold, an objective not yet queried
/// fires once and coming back to an earlier one does not fire again (the
/// query resolves a single target, never a joined list).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Racha {
    pub lecturas: u64,
    /// The objective of the last fire: what the CLI queries now.
    #[serde(default)]
    pub ultimo: Option<String>,
    /// Every objective already queried in this streak.
    #[serde(default)]
    pub consultados: BTreeSet<String>,
}

/// The streak length that fires `consulta` for this config.
#[must_use]
pub fn umbral(cfg: Option<&MapaCfg>) -> u64 {
    cfg.and_then(|c| (c.racha > 0).then_some(c.racha))
        .unwrap_or(RACHA_POR_DEFECTO)
}

/// Advance the streak with one tool call. An edit (`edit`/`write`)
/// resets the count; a read increments it and, once the count reaches
/// `umbral`, fires for an objective not yet queried in the streak (the
/// target of this query), so no objective is queried twice in a streak,
/// however often the dev alternates back to it, and a later one still is.
#[must_use]
pub fn siguiente(estado: &Racha, herramienta: &str, objetivo: &str, umbral: u64) -> (Racha, bool) {
    if herramienta == "edit" || herramienta == "write" {
        return (Racha::default(), false);
    }
    let mut nuevo = estado.clone();
    nuevo.lecturas = nuevo.lecturas.saturating_add(1);
    let objetivo = objetivo.trim();
    let dispara = !objetivo.is_empty()
        && nuevo.lecturas >= umbral.max(1)
        && !nuevo.consultados.contains(objetivo);
    if dispara {
        nuevo.consultados.insert(objetivo.to_string());
        nuevo.ultimo = Some(objetivo.to_string());
    }
    (nuevo, dispara)
}

/// Run `[mapa] consulta` for `q` in `worktree`, cut to `max_chars`:
/// the trimmed output, or `None` (fail-open: nothing to inject).
#[must_use]
pub fn consultar(cfg: Option<&MapaCfg>, q: &str, worktree: &str) -> Option<String> {
    let cfg = cfg?;
    let plantilla = cfg.consulta.as_deref().filter(|s| !s.trim().is_empty())?;
    let mut partes = mapa::partir(plantilla).into_iter();
    let programa = partes.next().filter(|p| !p.is_empty())?;
    let args: Vec<String> = partes
        .map(|p| p.replace("{q}", q).replace("{worktree}", worktree))
        .collect();
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let salida = sin_ansi(&mapa::correr(&programa, &args, worktree, tope).ok()?);
    // An objective the index does not know answers "did not resolve": an
    // error line, not a map. Injecting it only misleads the dev, so it is
    // dropped like an empty answer (the same rule the code-index search
    // applies, on ANSI-free text: a tool may colour that line).
    if sin_resolver(&salida) {
        return None;
    }
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    let recorte: String = salida.chars().take(max).collect();
    if recorte.trim().is_empty() {
        return None;
    }
    Some(recorte)
}

/// Code index the hook asks about a searched identifier: the one already
/// initialized in the worktree, never one it installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indice {
    /// CodeGraph: `query` (the definition) plus `callers`.
    Codegraph,
    /// MCView: `--orient` (the file, its symbols and who uses them).
    Mcview,
}

impl Indice {
    /// Provider name as the attached text and the measurement line show it.
    #[must_use]
    pub fn nombre(self) -> &'static str {
        match self {
            Self::Codegraph => "codegraph",
            Self::Mcview => "mcview",
        }
    }
}

/// Why a symbol lookup added nothing (CODEGRAPH-SIN-INDICE). Only the
/// ones that mean the index could not answer are shown to the dev
/// ([`Omitida::visible`]); an index that answers «unknown» is not a
/// failure, so it stays quiet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Omitida {
    /// No code index initialized in the worktree.
    SinIndice,
    /// The cap ran out before an answer.
    Timeout,
    /// A step failed (missing program, non-zero exit, unreadable output).
    Fallo,
    /// A step answered with empty output.
    Vacio,
    /// The index answered that it does not know the symbol.
    SinResolver,
}

impl Omitida {
    /// Name the visible line and the measurement event carry.
    #[must_use]
    pub fn nombre(self) -> &'static str {
        match self {
            Self::SinIndice => "sin-indice",
            Self::Timeout => "timeout",
            Self::Fallo => "fallo",
            Self::Vacio => "vacio",
            Self::SinResolver => "sin-resolver",
        }
    }

    /// Whether the dev should see it: something broke (missing index,
    /// timeout, failure), not an index that answered nothing to add.
    #[must_use]
    pub fn visible(self) -> bool {
        matches!(self, Self::SinIndice | Self::Timeout | Self::Fallo)
    }

    /// The worse of two: a timeout explains more than a failure, which
    /// explains more than an empty or unresolved answer.
    fn peor(self, otro: Self) -> Self {
        fn rango(motivo: Omitida) -> u8 {
            match motivo {
                Omitida::Vacio => 0,
                Omitida::SinResolver => 1,
                Omitida::Fallo => 2,
                Omitida::Timeout => 3,
                Omitida::SinIndice => 4,
            }
        }
        if rango(otro) > rango(self) {
            otro
        } else {
            self
        }
    }
}

/// Wall time cap of the whole symbol lookup: a slow index adds nothing and
/// must never delay the grep it accompanies.
pub const BUSQUEDA_TOPE_S: u64 = 3;

/// Chars cap of the symbol lookup when the project has no `[mapa] max_chars`.
const BUSQUEDA_MAX_CHARS: usize = 4000;

/// The code index already initialized in `worktree`, if any. CodeGraph wins
/// when both exist: its `query`/`callers` answer the definition and the
/// callers directly; MCView's orientation is the fallback.
#[must_use]
pub fn indice_en(worktree: &Path) -> Option<Indice> {
    if worktree.join(".codegraph").is_dir() {
        return Some(Indice::Codegraph);
    }
    if worktree.join("mcview.toml").is_file() || worktree.join(".mcview").is_dir() {
        return Some(Indice::Mcview);
    }
    None
}

/// The index's answer about `simbolo` in `worktree`, cut to `[mapa]
/// max_chars`. Fail-open: no index, no program, a failure, a timeout or
/// empty output all leave the grep exactly as it was; the `Err` names why,
/// so the dev sees it and the measurement keeps it.
pub fn buscar_en_indice(
    cfg: Option<&MapaCfg>,
    simbolo: &str,
    worktree: &str,
) -> Result<String, Omitida> {
    let indice = indice_en(Path::new(worktree)).ok_or(Omitida::SinIndice)?;
    let tope =
        Duration::from_secs(cfg.map_or(BUSQUEDA_TOPE_S, |c| c.timeout_s.clamp(1, BUSQUEDA_TOPE_S)));
    let max = cfg.map_or(BUSQUEDA_MAX_CHARS, |c| {
        usize::try_from(c.max_chars).unwrap_or(usize::MAX)
    });
    buscar_en_indice_con(indice, simbolo, worktree, tope, max, correr)
}

/// [`buscar_en_indice`] with the index, the caps and the executor injected:
/// the tests pin the commands and the fail-open paths without real binaries.
pub fn buscar_en_indice_con(
    indice: Indice,
    simbolo: &str,
    worktree: &str,
    tope: Duration,
    max_chars: usize,
    mut correr: impl FnMut(&str, &[String], &str, Duration) -> Result<String, &'static str>,
) -> Result<String, Omitida> {
    let simbolo = simbolo.trim();
    if simbolo.is_empty() {
        return Err(Omitida::Vacio);
    }
    let inicio = Instant::now();
    let mut bloques: Vec<String> = Vec::new();
    let mut motivo = Omitida::Vacio;
    for (etiqueta, programa, args) in pasos_del_indice(indice, simbolo, worktree) {
        let Some(restante) = tope.checked_sub(inicio.elapsed()).filter(|r| !r.is_zero()) else {
            motivo = motivo.peor(Omitida::Timeout);
            break;
        };
        match correr(programa, &args, worktree, restante) {
            Ok(salida) => {
                let texto = sin_ansi(&salida);
                let texto = texto.trim();
                if texto.is_empty() {
                    motivo = motivo.peor(Omitida::Vacio);
                } else if sin_resolver(texto) {
                    motivo = motivo.peor(Omitida::SinResolver);
                } else {
                    bloques.push(format!("{etiqueta}:\n{texto}"));
                }
            }
            Err("timeout") => motivo = motivo.peor(Omitida::Timeout),
            Err(_) => motivo = motivo.peor(Omitida::Fallo),
        }
    }
    if bloques.is_empty() {
        return Err(motivo);
    }
    let texto = format!(
        "`{simbolo}` en el índice ({}):\n{}",
        indice.nombre(),
        bloques.join("\n\n")
    );
    Ok(texto.chars().take(max_chars).collect())
}

/// The commands one index runs, in order, with the label each block gets.
fn pasos_del_indice(
    indice: Indice,
    simbolo: &str,
    worktree: &str,
) -> Vec<(&'static str, &'static str, Vec<String>)> {
    match indice {
        Indice::Codegraph => vec![
            (
                "definición",
                "codegraph",
                vec![
                    "query".to_string(),
                    simbolo.to_string(),
                    "-p".to_string(),
                    worktree.to_string(),
                    "-l".to_string(),
                    "5".to_string(),
                ],
            ),
            (
                "llamadores",
                "codegraph",
                vec![
                    "callers".to_string(),
                    simbolo.to_string(),
                    "-p".to_string(),
                    worktree.to_string(),
                    "-l".to_string(),
                    "10".to_string(),
                ],
            ),
        ],
        Indice::Mcview => vec![(
            "orientación",
            "mcview",
            vec![
                "--orient".to_string(),
                simbolo.to_string(),
                "--no-twins".to_string(),
            ],
        )],
    }
}

/// Removes terminal escapes a tool writes even when its stdout is a pipe
/// (CodeGraph does): the hook text is read by the model, not a terminal.
fn sin_ansi(texto: &str) -> String {
    let mut salida = String::with_capacity(texto.len());
    let mut chars = texto.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for n in chars.by_ref() {
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            salida.push(c);
        }
    }
    salida
}

/// MCView answers `did not resolve: X` (exit 0) for a name its index does
/// not know: that is neither a definition nor callers, so it adds nothing.
fn sin_resolver(texto: &str) -> bool {
    texto
        .lines()
        .all(|l| l.trim().is_empty() || l.trim().starts_with("did not resolve"))
}

/// File name for one session's streak: the id restricted to filename
/// characters plus a short hash, so odd ids cannot escape the directory
/// or collide after sanitizing.
fn nombre_sesion(sesion: &str) -> String {
    let limpio: String = sesion
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    let limpio = if limpio.is_empty() || limpio == "." || limpio == ".." {
        "sesion".to_string()
    } else {
        limpio
    };
    let mut hash: u32 = 2_166_136_261;
    for b in sesion.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(16_777_619);
    }
    format!("{limpio}-{hash:08x}.json")
}

/// Path of one session's streak file inside the state directory.
#[must_use]
pub fn ruta_estado(dir: &Path, sesion: &str) -> PathBuf {
    dir.join(nombre_sesion(sesion))
}

/// The stored streak for `sesion`; a missing or unreadable file is a
/// fresh streak (fail-open: the count restarts, never blocks).
#[must_use]
pub fn leer_estado(dir: &Path, sesion: &str) -> Racha {
    std::fs::read_to_string(ruta_estado(dir, sesion))
        .ok()
        .and_then(|texto| serde_json::from_str(&texto).ok())
        .unwrap_or_default()
}

/// Persist `estado` for `sesion`, creating the state directory.
/// `false` when the write fails (the injection still happens; only
/// the memory of the streak is lost).
pub fn guardar_estado(dir: &Path, sesion: &str, estado: &Racha) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let Ok(texto) = serde_json::to_string(estado) else {
        return false;
    };
    std::fs::write(ruta_estado(dir, sesion), texto).is_ok()
}

/// One injection event line (`eventos.jsonl` in the state directory):
/// session, streak length, chars injected and wall time in ms — the
/// rows the MAPA-EXPLORACION measurement compares against the baseline.
pub fn registrar_evento(dir: &Path, sesion: &str, lecturas: u64, chars: usize, ms: u128) {
    anotar_evento(
        dir,
        &serde_json::json!({
            "evento": "mapa-inyectado",
            "sesion": sesion,
            "racha": lecturas,
            "chars": chars,
            "ms": ms,
        }),
    );
}

/// One symbol-lookup event line (`eventos.jsonl`): provider, symbol, chars
/// attached and wall time in ms — the rows the CODEGRAPH-AL-BUSCAR
/// measurement compares grep searches against.
pub fn registrar_busqueda(
    dir: &Path,
    sesion: &str,
    indice: Indice,
    simbolo: &str,
    chars: usize,
    ms: u128,
) {
    anotar_evento(
        dir,
        &serde_json::json!({
            "evento": "mapa-busqueda",
            "sesion": sesion,
            "indice": indice.nombre(),
            "simbolo": simbolo,
            "chars": chars,
            "ms": ms,
        }),
    );
}

/// One omitted symbol-lookup event (`eventos.jsonl`): provider (or `-`),
/// symbol, why nothing was attached and wall time. Same `motivo` names the
/// map log lines use, so a silent fail-open leaves a trace
/// (CODEGRAPH-SIN-INDICE).
pub fn registrar_busqueda_omitida(
    dir: &Path,
    sesion: &str,
    indice: Option<Indice>,
    simbolo: &str,
    motivo: Omitida,
    ms: u128,
) {
    anotar_evento(
        dir,
        &serde_json::json!({
            "evento": "mapa-busqueda",
            "sesion": sesion,
            "indice": indice.map_or("-", Indice::nombre),
            "simbolo": simbolo,
            "motivo": motivo.nombre(),
            "ms": ms,
        }),
    );
}

/// Appends one event line to the state directory's `eventos.jsonl`; a
/// failure (no dir, no permission) only loses the measurement.
fn anotar_evento(dir: &Path, linea: &serde_json::Value) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let _ = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("eventos.jsonl"))
        .and_then(|mut f| {
            use std::io::Write as _;
            writeln!(f, "{linea}")
        });
}

/// What one duplicate-warning run measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resultado {
    /// Program the `duplicados` template names (`"-"` without config).
    pub proveedor: String,
    /// Candidate lines kept (`0` when omitted).
    pub candidatos: usize,
    /// Output chars kept (`0` when omitted).
    pub chars: usize,
    /// Why the warning was omitted (`None` when the section is written).
    pub motivo: Option<&'static str>,
    /// Wall time of the whole attempt, in milliseconds.
    pub ms: u128,
    /// Provider output kept for the report section (`None` when omitted).
    pub cuerpo: Option<String>,
    /// New functions paired with an existing twin (structured output only).
    pub gemelos: Vec<Gemelo>,
    /// Changed function bodies with callers outside the diff (structured
    /// output with `changed_symbols` only; LLAMADORES-CHANGED-SYMBOLS).
    pub llamadores: Vec<relay_engine::llamadores::Afectada>,
    /// Every changed symbol, for the shadow scope measurement
    /// (ALCANCE-SOMBRA); `None` without `changed_symbols`.
    pub cambiados: Option<Vec<relay_engine::alcance::Cambiado>>,
}

/// One new function the duplicate command paired with an existing
/// structural twin (GEMELOS-ANTES-DE-ENTREGAR).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gemelo {
    /// Name of the new function.
    pub nueva: String,
    /// File of the new function (empty when the provider omits it).
    pub archivo: String,
    /// The existing twin as the provider names it (`name (file)`).
    pub gemelo: String,
}

impl Gemelo {
    /// `nueva (archivo) → gemelo`: the pair as the report and the refusal
    /// show it.
    #[must_use]
    pub fn linea(&self) -> String {
        if self.archivo.is_empty() {
            format!("{} → {}", self.nueva, self.gemelo)
        } else {
            format!("{} ({}) → {}", self.nueva, self.archivo, self.gemelo)
        }
    }

    /// The twin's bare name (`gemelo` up to its ` (file)` suffix).
    fn nombre_gemelo(&self) -> &str {
        self.gemelo
            .split(" (")
            .next()
            .unwrap_or(&self.gemelo)
            .trim()
    }
}

/// Report body when a structured output pairs no new function.
pub const SIN_GEMELOS: &str = "ninguna función nueva con gemelo estructural";

/// Pairs of a structured provider output: every entry of a top-level
/// array that carries string `name` and `twin` fields. `None` when the
/// output is not a JSON object (a plain-text provider stays a warning).
fn gemelos_de(salida: &str) -> Option<Vec<Gemelo>> {
    let serde_json::Value::Object(raiz) = serde_json::from_str(salida.trim()).ok()? else {
        return None;
    };
    let campo =
        |e: &serde_json::Value, k: &str| e.get(k).and_then(|v| v.as_str()).map(str::to_string);
    Some(
        raiz.values()
            .filter_map(serde_json::Value::as_array)
            .flatten()
            .filter_map(|e| {
                Some(Gemelo {
                    nueva: campo(e, "name")?,
                    archivo: campo(e, "file").unwrap_or_default(),
                    gemelo: campo(e, "twin")?,
                })
            })
            .collect(),
    )
}

/// Program plus argv with `{worktree}` and `{base}` replaced by whole
/// values; `None` without a program or without a `duplicados` command.
#[must_use]
pub fn argv_duplicados(comando: &str, worktree: &str, base: &str) -> Option<(String, Vec<String>)> {
    let mut partes = partir(comando).into_iter();
    let programa = partes.next().filter(|p| !p.is_empty())?;
    let args = partes
        .map(|p| p.replace("{worktree}", worktree).replace("{base}", base))
        .collect();
    Some((programa, args))
}

/// Run `[mapa] duplicados` once over the delivery diff. Never waits past
/// `timeout_s`; the returned measurement always describes the attempt.
#[must_use]
pub fn duplicados(cfg: Option<&MapaCfg>, worktree: &str, base: &str) -> Resultado {
    let inicio = Instant::now();
    let fin = |proveedor: &str,
               candidatos: usize,
               chars: usize,
               motivo: Option<&'static str>,
               cuerpo: Option<String>|
     -> Resultado {
        Resultado {
            proveedor: proveedor.to_string(),
            candidatos,
            chars,
            motivo,
            ms: inicio.elapsed().as_millis(),
            cuerpo,
            gemelos: Vec::new(),
            llamadores: Vec::new(),
            cambiados: None,
        }
    };
    let Some(cfg) = cfg else {
        return fin("-", 0, 0, Some("sin-config"), None);
    };
    let Some(comando) = cfg.duplicados.as_deref().filter(|s| !s.trim().is_empty()) else {
        return fin("-", 0, 0, Some("sin-config"), None);
    };
    let Some((programa, args)) = argv_duplicados(comando, worktree, base) else {
        return fin("-", 0, 0, Some("vacio"), None);
    };
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let max = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
    match correr(&programa, &args, worktree, tope) {
        Ok(salida) => {
            if let Some(gemelos) = gemelos_de(&salida) {
                let cuerpo = if gemelos.is_empty() {
                    SIN_GEMELOS.to_string()
                } else {
                    gemelos
                        .iter()
                        .map(Gemelo::linea)
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let chars = cuerpo.chars().count();
                let valor: Value = serde_json::from_str(salida.trim()).unwrap_or(Value::Null);
                return Resultado {
                    candidatos: gemelos.len(),
                    gemelos,
                    llamadores: relay_engine::llamadores::de_diff(&valor),
                    cambiados: relay_engine::alcance::cambiados(&valor),
                    ..fin(&programa, 0, chars, None, Some(cuerpo))
                };
            }
            let recorte: String = salida.chars().take(max).collect();
            let recorte = recorte.trim().to_string();
            if recorte.is_empty() {
                return fin(&programa, 0, 0, Some("vacio"), None);
            }
            let candidatos = recorte.lines().filter(|l| !l.trim().is_empty()).count();
            let chars = recorte.chars().count();
            fin(&programa, candidatos, chars, None, Some(recorte))
        }
        Err(motivo) => fin(&programa, 0, 0, Some(motivo), None),
    }
}

/// Heading of the section where the dev explains each kept twin.
pub const SECCION_GEMELOS: &str = "## Gemelos";

/// The pairs `reporte` does not explain: a pair is explained by one line
/// of its `## Gemelos` section naming both the new function and its twin.
#[must_use]
pub fn gemelos_sin_porque<'a>(reporte: &str, gemelos: &'a [Gemelo]) -> Vec<&'a Gemelo> {
    let seccion = relay_engine_base::lanzador::mapa::cuerpo_de_seccion(reporte, SECCION_GEMELOS)
        .unwrap_or_default();
    gemelos
        .iter()
        .filter(|g| {
            !seccion
                .lines()
                .any(|l| l.contains(g.nueva.as_str()) && l.contains(g.nombre_gemelo()))
        })
        .collect()
}

/// One line per run in the tick log: provider, candidates, chars and
/// time (or why the warning was omitted). Single line: the provider is
/// restricted to filename characters, like the other map events.
pub fn registrar(root: &Path, resultado: &Resultado) {
    let proveedor = proveedor_limpio(&resultado.proveedor);
    let linea = match resultado.motivo {
        None => format!(
            "mapa-duplicados proveedor={proveedor} candidatos={} chars={} ms={}",
            resultado.candidatos, resultado.chars, resultado.ms
        ),
        Some(motivo) => format!(
            "mapa-duplicados omitido proveedor={proveedor} motivo={motivo} ms={}",
            resultado.ms
        ),
    };
    anotar(root, &linea);
}

/// Provider name reduced to filename characters: one tick-log token.
fn proveedor_limpio(proveedor: &str) -> String {
    proveedor
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect()
}

/// Writes one measurement line in the launcher tick log.
fn anotar(root: &Path, linea: &str) {
    relay_engine_base::consumidor::linea(
        &relay_engine_base::lanzador::tick::qdir(root)
            .join(relay_engine_base::lanzador::tick::TICK_LOG),
        linea,
    );
}

/// Heading of the duplicate section [`en_el_reporte`] writes.
pub const SECCION_DUPLICADOS: &str = "## Posibles duplicados";

/// The report block for one run: the section with the provider lines, or
/// the single fail-open line naming the motive.
#[must_use]
pub fn bloque(resultado: &Resultado) -> String {
    match &resultado.cuerpo {
        Some(cuerpo) => format!("{SECCION_DUPLICADOS}\n\n{}\n", cuerpo.trim()),
        None => format!(
            "Duplicados no revisados: motivo={}\n",
            resultado.motivo.unwrap_or("fallo")
        ),
    }
}

/// `texto` with any previous duplicate block (section or fail-open line)
/// replaced by this run's, appended at the end. Re-delivering the same
/// commit therefore never stacks sections.
#[must_use]
pub fn en_el_reporte(texto: &str, resultado: &Resultado) -> String {
    reemplazar_bloque(
        texto,
        SECCION_DUPLICADOS,
        "Duplicados no revisados:",
        &bloque(resultado),
    )
}

/// `texto` with any previous block of `encabezado` (its section or the
/// fail-open line starting with `prefijo`) replaced by `bloque`, appended at
/// the end. Re-delivering the same commit therefore never stacks blocks.
fn reemplazar_bloque(texto: &str, encabezado: &str, prefijo: &str, bloque: &str) -> String {
    let mut conservado: Vec<&str> = Vec::new();
    let mut dentro = false;
    for linea in texto.lines() {
        let recorte = linea.trim();
        if recorte == encabezado {
            dentro = true;
            continue;
        }
        if dentro {
            if recorte.starts_with("## ") {
                dentro = false;
            } else {
                continue;
            }
        }
        if linea.starts_with(prefijo) {
            continue;
        }
        conservado.push(linea);
    }
    while conservado.last().is_some_and(|l| l.trim().is_empty()) {
        conservado.pop();
    }
    let base = conservado.join("\n");
    if base.is_empty() {
        bloque.to_string()
    } else {
        format!("{base}\n\n{bloque}")
    }
}

/// The duplicate section `texto` carries (the one [`en_el_reporte`]
/// wrote), heading included, or `None` without a non-empty section.
fn seccion_de(texto: &str) -> Option<String> {
    relay_engine_base::lanzador::mapa::cuerpo_de_seccion(texto, SECCION_DUPLICADOS)
        .map(|cuerpo| format!("{SECCION_DUPLICADOS}\n\n{cuerpo}"))
}

/// The motive of the fail-open line [`bloque`] wrote, or `None` when
/// `texto` carries none.
fn motivo_sin_revisar(texto: &str) -> Option<String> {
    for linea in texto.lines() {
        let Some(resto) = linea.trim_start().strip_prefix("Duplicados no revisados:") else {
            continue;
        };
        if let Some((_, motivo)) = resto.split_once("motivo=") {
            if let Some(motivo) = motivo.split_whitespace().next().filter(|m| !m.is_empty()) {
                return Some(motivo.to_string());
            }
        }
        return Some("fallo".to_string());
    }
    None
}

/// The duplicate block to copy into a notice (MAPA-FIRMA-PO): the
/// section [`en_el_reporte`] left in the report, cut to `[mapa]`
/// `max_chars` (4000 when the config omits it), or one
/// `sin mapa de duplicados (motivo)` line when the report carries no
/// section — the motive of its fail-open line, `sin-config` without a
/// `duplicados` command, or `sin-seccion` otherwise. Never re-runs the
/// command and never names the tool: it only reads what the report
/// already says.
#[must_use]
pub fn bloque_del_reporte(texto: Option<&str>, cfg: Option<&MapaCfg>) -> String {
    let max = cfg
        .and_then(|c| (c.max_chars > 0).then_some(c.max_chars))
        .unwrap_or(4000);
    let max = usize::try_from(max).unwrap_or(usize::MAX);
    if let Some(texto) = texto {
        if let Some(seccion) = seccion_de(texto) {
            return seccion
                .chars()
                .take(max)
                .collect::<String>()
                .trim_end()
                .to_string();
        }
        if let Some(motivo) = motivo_sin_revisar(texto) {
            return format!("sin mapa de duplicados ({motivo})");
        }
    }
    let motivo = match cfg {
        Some(c)
            if c.duplicados
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()) =>
        {
            "sin-seccion"
        }
        _ => "sin-config",
    };
    format!("sin mapa de duplicados ({motivo})")
}

/// Delivery diff (MCVIEW-AUTOMATICO): `entregar` runs `mcview --diff` over
/// the delivered commit against its delivery base and leaves the output in
/// the ticket report, so the PO reads it at signing. The core names the
/// program, like the area map
/// ([`relay_engine_base::lanzador::mapa::AREA_PROGRAMA`]): no config key and no adapter
/// decides it. Fail-open everywhere: a missing program, a failure, a timeout
/// or an empty output write only their motive and the delivery proceeds.
pub const DIFF_PROGRAMA: &str = "mcview";

/// Hardest wait of the delivery diff, in seconds (the `[mapa]` default
/// timeout): past it the report says `timeout` and the delivery proceeds.
pub const DIFF_TOPE_S: u64 = 15;

/// Most chars of the delivery diff kept in the report (the `[mapa]`
/// default budget): a huge diff never floods the ticket report.
pub const DIFF_MAX_CHARS: usize = 4000;

/// Heading of the delivery diff section.
pub const SECCION_DIFF: &str = "## Diff contra main";

/// Prefix of the fail-open line when the delivery diff is omitted.
pub const DIFF_SIN_REVISAR: &str = "Diff no revisado:";

/// Marker of the orphan block the delivery diff appends to its kept
/// output: `HUERFANOS-REGISTRO: <n>` followed by one `- <name> (<file>)`
/// line per mark (`0` with no mark lines). The block rides after the
/// [`DIFF_MAX_CHARS`] cut, so it survives however large the output is;
/// `registrar-pr` reads it back to print the warning without re-running.
pub const MARCA_HUERFANOS_REPORTE: &str = "HUERFANOS-REGISTRO";

/// The orphan block for one legible mcview JSON output: the count line
/// plus one line per `huerfanos_nuevos` mark (`name`, `file`). `None`
/// when the output is not that JSON or a mark lacks its name or file:
/// then the report carries no orphan datum and the reader runs the check.
fn bloque_huerfanos(salida: &str) -> Option<String> {
    let informe: Value = serde_json::from_str(salida.trim()).ok()?;
    let lista = informe.get("huerfanos_nuevos")?.as_array()?;
    let mut bloque = format!("{MARCA_HUERFANOS_REPORTE}: {}", lista.len());
    for marca in lista {
        let nombre = marca.get("name")?.as_str()?;
        let archivo = marca.get("file")?.as_str()?;
        bloque.push_str(&format!("\n- {nombre} ({archivo})"));
    }
    Some(bloque)
}

/// The orphan marks [`bloque_huerfanos`] left in a report body, as
/// `(name, file)` pairs. `None` when the block is absent or its line
/// count disagrees with its header: no datum, never a guess.
#[must_use]
pub fn huerfanos_del_cuerpo(cuerpo: &str) -> Option<Vec<(String, String)>> {
    let lineas: Vec<&str> = cuerpo.lines().collect();
    let prefijo = format!("{MARCA_HUERFANOS_REPORTE}: ");
    let pos = lineas
        .iter()
        .rposition(|l| l.trim_start().starts_with(&prefijo))?;
    let cantidad: usize = lineas[pos]
        .trim_start()
        .strip_prefix(&prefijo)?
        .trim()
        .parse()
        .ok()?;
    let mut marcas = Vec::new();
    for linea in &lineas[pos + 1..] {
        let Some(resto) = linea.trim_start().strip_prefix("- ") else {
            break;
        };
        let (nombre, resto) = resto.split_once(" (")?;
        let archivo = resto.strip_suffix(')')?;
        if nombre.is_empty() || archivo.is_empty() {
            return None;
        }
        marcas.push((nombre.to_string(), archivo.to_string()));
    }
    if marcas.len() != cantidad {
        return None;
    }
    Some(marcas)
}

/// What one delivery-diff run measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoDiff {
    /// Program the run names.
    pub proveedor: String,
    /// Output chars kept (`0` when omitted).
    pub chars: usize,
    /// Why the diff was omitted (`None` when the section is written).
    pub motivo: Option<&'static str>,
    /// Wall time of the attempt, in milliseconds.
    pub ms: u128,
    /// Provider output kept for the report (`None` when omitted).
    pub cuerpo: Option<String>,
}

impl ResultadoDiff {
    /// An attempt that never ran (no worktree at the delivered commit, ...),
    /// carrying its motive.
    #[must_use]
    pub fn omitido(motivo: &'static str) -> Self {
        Self {
            proveedor: DIFF_PROGRAMA.to_string(),
            chars: 0,
            motivo: Some(motivo),
            ms: 0,
            cuerpo: None,
        }
    }
}

/// Runs `mcview --json --diff <base>` in `worktree`, capped at
/// [`DIFF_TOPE_S`] and [`DIFF_MAX_CHARS`]: the production entry.
#[must_use]
pub fn diff_de_entrega(worktree: &str, base: &str) -> ResultadoDiff {
    diff_de_entrega_con(
        DIFF_PROGRAMA,
        worktree,
        base,
        Duration::from_secs(DIFF_TOPE_S),
        DIFF_MAX_CHARS,
    )
}

/// [`diff_de_entrega`] with the program, wait and budget injected: the
/// tests run a stub instead of the real mcview. The one run asks for
/// `--json`: only that output names the orphan marks (`huerfanos_nuevos`
/// with `name`/`file`); the text output carries no name or path. When
/// the JSON is legible the kept body starts with `DIFF vs <base>` and
/// ends with the orphan block ([`bloque_huerfanos`]), both past the
/// `max` cut of the mcview output, so the marks — or that they are
/// zero — always survive the cut. Illegible output keeps the plain cut.
#[must_use]
pub fn diff_de_entrega_con(
    programa: &str,
    worktree: &str,
    base: &str,
    tope: Duration,
    max: usize,
) -> ResultadoDiff {
    let inicio = Instant::now();
    let args = ["--json".to_string(), "--diff".to_string(), base.to_string()];
    let (motivo, cuerpo) = match correr(programa, &args, worktree, tope) {
        Ok(salida) => {
            let recorte: String = salida.chars().take(max).collect();
            let recorte = recorte.trim().to_string();
            if recorte.is_empty() {
                (Some("vacio"), None)
            } else if let Some(bloque) = bloque_huerfanos(&salida) {
                (None, Some(format!("DIFF vs {base}\n{recorte}\n{bloque}")))
            } else {
                (None, Some(recorte))
            }
        }
        Err(motivo) => (Some(motivo), None),
    };
    ResultadoDiff {
        proveedor: programa.to_string(),
        chars: cuerpo.as_deref().map_or(0, |c| c.chars().count()),
        motivo,
        ms: inicio.elapsed().as_millis(),
        cuerpo,
    }
}

/// One line per delivery-diff run in the tick log, like [`registrar`].
pub fn registrar_diff(root: &Path, resultado: &ResultadoDiff) {
    let proveedor = proveedor_limpio(&resultado.proveedor);
    let linea = match resultado.motivo {
        None => format!(
            "mapa-diff proveedor={proveedor} chars={} ms={}",
            resultado.chars, resultado.ms
        ),
        Some(motivo) => format!(
            "mapa-diff omitido proveedor={proveedor} motivo={motivo} ms={}",
            resultado.ms
        ),
    };
    anotar(root, &linea);
}

/// The report block for one delivery diff: the section with the output, or
/// the single fail-open line naming the motive.
#[must_use]
pub fn bloque_diff(resultado: &ResultadoDiff) -> String {
    match &resultado.cuerpo {
        Some(cuerpo) => format!("{SECCION_DIFF}\n\n{}\n", cuerpo.trim()),
        None => format!(
            "Diff no revisado: motivo={}\n",
            resultado.motivo.unwrap_or("fallo")
        ),
    }
}

/// `texto` with any previous diff block (section or fail-open line)
/// replaced by this run's, appended at the end.
#[must_use]
pub fn diff_en_el_reporte(texto: &str, resultado: &ResultadoDiff) -> String {
    reemplazar_bloque(
        texto,
        SECCION_DIFF,
        DIFF_SIN_REVISAR,
        &bloque_diff(resultado),
    )
}

/// Primitive deviations at delivery (HECHOS-REGISTRO): `entregar` runs
/// `mcview --primitives --json` over the delivered tree and adds to the
/// report only the deviations the committed baseline
/// (`.agent-relay/primitivas-base.txt`, one `clave` per line) does not
/// already carry. The baseline only shrinks: `relay generar` prunes it
/// to the deviations still present, never grows it beyond the initial
/// capture. Fail-open like [`diff_de_entrega`]: a missing program, a
/// failure, a timeout or unparseable output write only their motive.
pub const SECCION_PRIMITIVAS: &str = "## Desvíos de primitiva nuevos";

/// Prefix of the fail-open line when the primitives step is omitted.
const PRIMITIVAS_SIN_REVISAR: &str = "Primitivas no revisadas:";

/// Baseline of known primitive deviations, relative to the tree root.
pub const BASE_PRIMITIVAS: &str = ".agent-relay/primitivas-base.txt";

/// One raw read outside its canonical owner (mcview `--primitives`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesvioPrimitiva {
    pub primitiva: String,
    pub archivo: String,
    pub linea: u64,
    pub nombre: String,
    pub marca: String,
    pub canonico: String,
}

impl DesvioPrimitiva {
    /// Stable identity of a deviation, ignoring its line (lines move):
    /// the baseline keys on this.
    #[must_use]
    pub fn clave(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.primitiva, self.archivo, self.nombre, self.marca
        )
    }

    /// One report line for this deviation.
    #[must_use]
    pub fn linea_reporte(&self) -> String {
        format!(
            "- {} {}:{} {} [{}] (canónico: {})",
            self.primitiva, self.archivo, self.linea, self.nombre, self.marca, self.canonico
        )
    }
}

/// The baseline lines for `desviaciones`: sorted, de-duplicated claves.
#[must_use]
pub fn lineas_base(desviaciones: &[DesvioPrimitiva]) -> Vec<String> {
    let mut lineas: Vec<String> = desviaciones.iter().map(DesvioPrimitiva::clave).collect();
    lineas.sort();
    lineas.dedup();
    lineas
}

/// Prunes a baseline to the deviations still present: the list only
/// shrinks (HECHOS-REGISTRO). Lines are kept verbatim and sorted.
#[must_use]
pub fn podar_base(base: &[String], vigentes: &[DesvioPrimitiva]) -> Vec<String> {
    let vivas: std::collections::BTreeSet<String> =
        vigentes.iter().map(DesvioPrimitiva::clave).collect();
    let mut lineas: Vec<String> = base
        .iter()
        .filter(|l| vivas.contains(l.trim()))
        .map(|l| l.trim().to_string())
        .collect();
    lineas.sort();
    lineas.dedup();
    lineas
}

/// What one delivery primitives run measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoPrimitivas {
    /// Program the run names.
    pub proveedor: String,
    /// Why the step was omitted (`None` when it ran).
    pub motivo: Option<&'static str>,
    /// Wall time of the attempt, in milliseconds.
    pub ms: u128,
    /// Deviations not in the baseline (the ones the report carries).
    pub nuevos: Vec<DesvioPrimitiva>,
    /// Total deviations in the tree (baseline included).
    pub total: usize,
    /// Baseline entries read (`0` without a baseline file).
    pub base: usize,
}

/// Module segments of `archivo` (after `src/`, with `.rs` and a
/// trailing `mod` folded) and the crate directory before `src/`.
fn modulo_del_archivo(archivo: &str) -> (Option<String>, Vec<String>) {
    let normalizado = archivo.replace('\\', "/");
    let segmentos: Vec<&str> = normalizado
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    let (caja, resto) = match segmentos.iter().position(|s| *s == "src") {
        Some(i) => (
            i.checked_sub(1).map(|j| segmentos[j].to_string()),
            &segmentos[i + 1..],
        ),
        None => (None, segmentos.as_slice()),
    };
    let mut modulo: Vec<String> = resto.iter().map(|s| s.to_string()).collect();
    if let Some(ultimo) = modulo.last_mut() {
        if let Some(sin_sufijo) = ultimo.strip_suffix(".rs") {
            *ultimo = sin_sufijo.to_string();
        }
    }
    if modulo.last().is_some_and(|s| s == "mod") {
        modulo.pop();
    }
    if modulo == ["lib"] {
        modulo.clear();
    }
    (caja, modulo)
}

/// Whether `d` reads the marker from inside its canonical owner: the
/// canonical may name a module (a read anywhere in that module tree
/// is the owner's own) or a function (only that function is). A
/// sibling function in the owner's module stays a deviation.
fn es_lectura_del_canonico(d: &DesvioPrimitiva) -> bool {
    let canonico: Vec<&str> = d.canonico.split("::").filter(|s| !s.is_empty()).collect();
    if canonico.len() < 2 {
        return false;
    }
    let (caja, modulo) = modulo_del_archivo(&d.archivo);
    if let Some(caja) = caja {
        let normal = |s: &str| s.replace('_', "-");
        if normal(&caja) != normal(canonico[0]) {
            return false;
        }
    }
    let resto = &canonico[1..];
    let empieza_con = |segmentos: &[&str]| {
        segmentos
            .iter()
            .enumerate()
            .all(|(i, s)| modulo.get(i).is_some_and(|m| m == s))
    };
    if empieza_con(resto) {
        return true;
    }
    d.nombre == *resto.last().unwrap_or(&"") && empieza_con(&resto[..resto.len() - 1])
}

/// Parses `mcview --primitives --json` output; `None` when it is not
/// that shape (fail-open: the caller names the motive). An entry
/// without `primitive` or `file` invalidates the whole reading, so a
/// changed output shape can never prune the baseline to empty.
/// Readings from inside the canonical owner are not deviations.
#[must_use]
pub fn desviaciones_de_json(texto: &str) -> Option<Vec<DesvioPrimitiva>> {
    let valor: Value = serde_json::from_str(texto).ok()?;
    let lista = valor.get("deviations")?.as_array()?;
    let mut salida = Vec::new();
    for d in lista {
        let primitiva = d
            .get("primitive")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())?;
        let archivo = d
            .get("file")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())?;
        let s = |k: &str| {
            d.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let desvio = DesvioPrimitiva {
            primitiva: primitiva.to_string(),
            archivo: archivo.to_string(),
            linea: d.get("line").and_then(Value::as_u64).unwrap_or(0),
            nombre: s("name"),
            marca: s("marker"),
            canonico: s("canonical"),
        };
        if !es_lectura_del_canonico(&desvio) {
            salida.push(desvio);
        }
    }
    Some(salida)
}

/// Runs `mcview --primitives --json` in `worktree` against the baseline
/// at `base` (relative path, read from the tree): the production entry
/// shares the delivery diff's program, wait and budget.
#[must_use]
pub fn primitivas_de_entrega(worktree: &str, base: &str) -> ResultadoPrimitivas {
    primitivas_de_entrega_con(
        DIFF_PROGRAMA,
        worktree,
        base,
        Duration::from_secs(DIFF_TOPE_S),
    )
}

/// [`primitivas_de_entrega`] with the program and wait injected: the
/// tests run a stub instead of the real mcview.
#[must_use]
pub fn primitivas_de_entrega_con(
    programa: &str,
    worktree: &str,
    base: &str,
    tope: Duration,
) -> ResultadoPrimitivas {
    let inicio = Instant::now();
    let args = ["--primitives".to_string(), "--json".to_string()];
    let base_lineas: Vec<String> = relay_core::fs::canonical(&Path::new(worktree).join(base))
        .ok()
        .and_then(|ruta| std::fs::read_to_string(ruta).ok())
        .map(|texto| {
            texto
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let conocidas: std::collections::BTreeSet<&str> =
        base_lineas.iter().map(String::as_str).collect();
    match correr(programa, &args, worktree, tope) {
        Ok(salida) => match desviaciones_de_json(&salida) {
            Some(desviaciones) => {
                let total = desviaciones.len();
                let nuevos = desviaciones
                    .into_iter()
                    .filter(|d| !conocidas.contains(d.clave().as_str()))
                    .collect();
                ResultadoPrimitivas {
                    proveedor: programa.to_string(),
                    motivo: None,
                    ms: inicio.elapsed().as_millis(),
                    nuevos,
                    total,
                    base: base_lineas.len(),
                }
            }
            None => ResultadoPrimitivas {
                proveedor: programa.to_string(),
                motivo: Some("fallo"),
                ms: inicio.elapsed().as_millis(),
                nuevos: Vec::new(),
                total: 0,
                base: base_lineas.len(),
            },
        },
        Err(motivo) => ResultadoPrimitivas {
            proveedor: programa.to_string(),
            motivo: Some(motivo),
            ms: inicio.elapsed().as_millis(),
            nuevos: Vec::new(),
            total: 0,
            base: base_lineas.len(),
        },
    }
}

/// An attempt that never ran (no worktree at the delivered commit, ...),
/// carrying its motive.
impl ResultadoPrimitivas {
    #[must_use]
    pub fn omitido(proveedor: &str, motivo: &'static str) -> Self {
        Self {
            proveedor: proveedor.to_string(),
            motivo: Some(motivo),
            ms: 0,
            nuevos: Vec::new(),
            total: 0,
            base: 0,
        }
    }
}

/// One line per delivery primitives run in the tick log, like
/// [`registrar_diff`].
pub fn registrar_primitivas(root: &Path, resultado: &ResultadoPrimitivas) {
    let proveedor = proveedor_limpio(&resultado.proveedor);
    let linea = match resultado.motivo {
        None => format!(
            "mapa-primitivas proveedor={proveedor} nuevos={} total={} base={} ms={}",
            resultado.nuevos.len(),
            resultado.total,
            resultado.base,
            resultado.ms
        ),
        Some(motivo) => format!(
            "mapa-primitivas omitido proveedor={proveedor} motivo={motivo} ms={}",
            resultado.ms
        ),
    };
    anotar(root, &linea);
}

/// The report block for one primitives run: the new deviations against
/// the baseline, or the single fail-open line naming the motive.
#[must_use]
pub fn bloque_primitivas(resultado: &ResultadoPrimitivas) -> String {
    match resultado.motivo {
        Some(motivo) => format!("{PRIMITIVAS_SIN_REVISAR} motivo={motivo}\n"),
        None if resultado.nuevos.is_empty() => format!(
            "{SECCION_PRIMITIVAS}\n\nNingún desvío nuevo contra la línea base \
             (total {}, base {}).\n",
            resultado.total, resultado.base
        ),
        None => {
            let mut cuerpo = format!(
                "{SECCION_PRIMITIVAS}\n\nDesvíos fuera del dueño que la línea base \
                 no conoce (total {}, base {}):\n",
                resultado.total, resultado.base
            );
            for d in &resultado.nuevos {
                cuerpo.push_str(&d.linea_reporte());
                cuerpo.push('\n');
            }
            let recorte: String = cuerpo.chars().take(DIFF_MAX_CHARS).collect();
            format!("{}\n", recorte.trim_end())
        }
    }
}

/// `texto` with any previous primitives block (section or fail-open
/// line) replaced by this run's, appended at the end.
#[must_use]
pub fn primitivas_en_el_reporte(texto: &str, resultado: &ResultadoPrimitivas) -> String {
    reemplazar_bloque(
        texto,
        SECCION_PRIMITIVAS,
        PRIMITIVAS_SIN_REVISAR,
        &bloque_primitivas(resultado),
    )
}

/// Seconds between two tick-driven `preparar` attempts for one
/// project (MAPA-PREPARAR §3): the tick stats every entry on each
/// pass, but the initialization command runs at most once an hour.
pub const PREPARAR_REINTENTO_S: u64 = 3600;

/// What one `[mapa] preparar` entry attempt measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoPreparar {
    /// The entry's `listo` path (`"-"` when the entry had none).
    pub listo: String,
    /// Program the command names (`"-"` without one).
    pub proveedor: String,
    /// Why the tool is still not ready (`None` when `listo` exists
    /// after the attempt): `falta: <programa>`, `timeout`, `rc N`.
    pub motivo: Option<String>,
    /// Wall time of the attempt, in milliseconds.
    pub ms: u128,
}

/// Last-attempt memory of one project: when the last run happened
/// and, per `listo`, why it is still missing (`None` = it was ready).
/// One file per project in the mapa state directory the CLI resolves;
/// `relay estado --rol tecnica` reads it back for its `Mapa:` lines.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct EstadoPreparar {
    #[serde(default)]
    ultimo: u64,
    #[serde(default)]
    entradas: std::collections::BTreeMap<String, Option<String>>,
}

fn huella(texto: &str) -> u32 {
    let mut hash: u32 = 2_166_136_261;
    for b in texto.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

/// State and lock file names for one project: the canonical path
/// (falling back to the given one) hashed, so two checkouts of the
/// same project never share a row.
fn archivos_preparar(proyecto: &Path) -> (String, String) {
    let clave = relay_core::fs::canonical(proyecto).unwrap_or_else(|_| proyecto.to_path_buf());
    let h = huella(&clave.to_string_lossy());
    (
        format!("mapa-preparar-{h:08x}.json"),
        format!("mapa-preparar-{h:08x}.lock"),
    )
}

fn leer_estado_preparar(dir: &Path, proyecto: &Path) -> EstadoPreparar {
    let (nombre, _) = archivos_preparar(proyecto);
    std::fs::read_to_string(dir.join(nombre))
        .ok()
        .and_then(|texto| serde_json::from_str(&texto).ok())
        .unwrap_or_default()
}

fn guardar_estado_preparar(dir: &Path, proyecto: &Path, estado: &EstadoPreparar) -> bool {
    let (nombre, _) = archivos_preparar(proyecto);
    let Ok(texto) = serde_json::to_string(estado) else {
        return false;
    };
    std::fs::write(dir.join(nombre), texto).is_ok()
}

/// Program (first token) of a command template, `""` when empty.
fn programa_de(comando: &str) -> String {
    partir(comando).into_iter().next().unwrap_or_default()
}

/// Entries that can act: both `listo` and `comando` non-blank.
fn entradas_activas(cfg: &MapaCfg) -> Vec<&relay_config::proyecto::PrepararCfg> {
    cfg.preparar
        .iter()
        .filter(|e| !e.listo.trim().is_empty() && !e.comando.trim().is_empty())
        .collect()
}

/// One measurement line per attempted entry in `preparar.log` of the
/// state directory (the tick-log pattern of [`registrar`], for the
/// runs no inbox owns). Single line: whitespace in fields becomes `_`.
pub fn registrar_preparar(dir: &Path, resultado: &ResultadoPreparar) {
    let limpio = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_whitespace() { '_' } else { c })
            .collect()
    };
    let linea = match &resultado.motivo {
        None => format!(
            "mapa-preparar listo={} proveedor={} ms={}",
            limpio(&resultado.listo),
            limpio(&resultado.proveedor),
            resultado.ms
        ),
        Some(motivo) => format!(
            "mapa-preparar omitido listo={} proveedor={} motivo={} ms={}",
            limpio(&resultado.listo),
            limpio(&resultado.proveedor),
            limpio(motivo),
            resultado.ms
        ),
    };
    let _ = std::fs::create_dir_all(dir);
    relay_engine_base::consumidor::linea(&dir.join("preparar.log"), &linea);
}

fn correr_preparar(
    cfg: Option<&MapaCfg>,
    proyecto: &Path,
    dir: &Path,
    ahora: u64,
    forzar: bool,
) -> Vec<ResultadoPreparar> {
    let Some(cfg) = cfg else {
        return Vec::new();
    };
    let entradas = entradas_activas(cfg);
    if entradas.is_empty() {
        return Vec::new();
    }
    let faltan: Vec<_> = entradas
        .iter()
        .filter(|e| !proyecto.join(&e.listo).exists())
        .collect();
    if faltan.is_empty() {
        return Vec::new();
    }
    let _ = std::fs::create_dir_all(dir);
    // Candado por proyecto: non-blocking flock; a rival preparar for
    // the same project already runs the same commands, so skip.
    let (_, candado) = archivos_preparar(proyecto);
    let guardia = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(&candado))
    {
        Ok(f) => match relay_core::fs::try_acquire(&f) {
            Ok(()) => Some(f),
            Err(_) => return Vec::new(),
        },
        Err(_) => None,
    };
    let _guardia = guardia;
    let mut estado = leer_estado_preparar(dir, proyecto);
    if !forzar
        && estado.ultimo > 0
        && ahora >= estado.ultimo
        && ahora - estado.ultimo < PREPARAR_REINTENTO_S
    {
        return Vec::new();
    }
    let tope = Duration::from_secs(cfg.timeout_s.max(1));
    let dir_txt = proyecto.to_string_lossy().into_owned();
    let mut resultados = Vec::new();
    for entrada in faltan {
        let inicio = Instant::now();
        let partes = partir(&entrada.comando);
        let (programa, args) = partes.split_first().map_or_else(
            || (String::new(), Vec::new()),
            |(p, resto)| (p.clone(), resto.to_vec()),
        );
        let motivo = if programa.is_empty() {
            Some("vacio".to_string())
        } else {
            match correr_rc(&programa, &args, &dir_txt, tope) {
                Err("sin-programa") => Some(format!("falta: {programa}")),
                Err("timeout") => Some("timeout".to_string()),
                Err(_) => Some("fallo".to_string()),
                Ok(0) if proyecto.join(&entrada.listo).exists() => None,
                Ok(0) => Some("sin-listo".to_string()),
                Ok(rc) => Some(format!("rc {rc}")),
            }
        };
        let resultado = ResultadoPreparar {
            listo: entrada.listo.clone(),
            proveedor: if programa.is_empty() {
                "-".to_string()
            } else {
                programa
            },
            motivo,
            ms: inicio.elapsed().as_millis(),
        };
        registrar_preparar(dir, &resultado);
        estado
            .entradas
            .insert(resultado.listo.clone(), resultado.motivo.clone());
        resultados.push(resultado);
    }
    if !resultados.is_empty() {
        estado.ultimo = ahora;
        guardar_estado_preparar(dir, proyecto, &estado);
    }
    resultados
}

/// `relay mapa preparar` core (MAPA-PREPARAR §2): run each entry's
/// command in the project while its `listo` is missing, under the
/// per-project lock and `timeout_s`, one measurement line per entry.
/// Always returns (never errors); the CLI exits 0 either way.
#[must_use]
pub fn preparar(cfg: Option<&MapaCfg>, proyecto: &Path, dir: &Path) -> Vec<ResultadoPreparar> {
    let ahora = relay_core::entorno::epoch_now() as u64;
    correr_preparar(cfg, proyecto, dir, ahora, true)
}

/// Tick-driven twin (§3): same, but at most once per
/// [`PREPARAR_REINTENTO_S`] per project — the tick stats the entries
/// on every pass and only a missing one after the hour runs.
#[must_use]
pub fn preparar_si_toca(
    cfg: Option<&MapaCfg>,
    proyecto: &Path,
    dir: &Path,
    ahora: u64,
) -> Vec<ResultadoPreparar> {
    correr_preparar(cfg, proyecto, dir, ahora, false)
}

/// `relay estado --rol tecnica` lines (§4): one
/// `Mapa: <listo> falta (<motivo>)` per entry still missing on disk
/// after its last attempt, with that attempt's motive. Ready, or
/// never attempted, entries print nothing.
#[must_use]
pub fn lineas_falta(cfg: Option<&MapaCfg>, proyecto: &Path, dir: &Path) -> Vec<String> {
    let Some(cfg) = cfg else {
        return Vec::new();
    };
    let estado = leer_estado_preparar(dir, proyecto);
    let mut lineas = Vec::new();
    for entrada in entradas_activas(cfg) {
        if proyecto.join(&entrada.listo).exists() {
            continue;
        }
        let Some(motivo) = estado.entradas.get(&entrada.listo) else {
            continue;
        };
        let motivo = motivo.clone().unwrap_or_else(|| {
            let programa = programa_de(&entrada.comando);
            if programa.is_empty() {
                "sin-listo".to_string()
            } else {
                format!("falta: {programa}")
            }
        });
        lineas.push(format!("Mapa: {} falta ({motivo})", entrada.listo));
    }
    lineas
}

/// One tool call delivered by a harness adapter (MAPA-USO-MEDIDO):
/// role, tool name as delivered and timestamp (`YYYY-MM-DD...` or epoch
/// text). The core never reads a harness store: classification happens
/// here, over rows, against the `[mapa] herramientas` pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamadaUso {
    pub rol: String,
    pub herramienta: String,
    pub ts: String,
}

/// One injected-or-omitted map measurement (MAPA-USO-MEDIDO), already
/// attributed to a role by whoever parsed the existing measurements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InyeccionUso {
    pub rol: String,
    pub dia: String,
    pub omitida: bool,
}

/// Measured map use of one role on one day.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResumenUso {
    pub rol: String,
    pub dia: String,
    pub inyectados: u64,
    pub omitidos: u64,
    pub propias: u64,
    pub ciegas: u64,
}

impl ResumenUso {
    /// Omitted over every injection attempt (`0.0` with none).
    #[must_use]
    pub fn tasa_omision(&self) -> f64 {
        let total = self.inyectados + self.omitidos;
        if total == 0 {
            0.0
        } else {
            self.omitidos as f64 / total as f64
        }
    }

    /// Blind calls over own plus blind calls (`0.0` with none).
    #[must_use]
    pub fn prop_ciegas(&self) -> f64 {
        let total = self.propias + self.ciegas;
        if total == 0 {
            0.0
        } else {
            self.ciegas as f64 / total as f64
        }
    }
}

/// `YYYY-MM-DD` prefix of an ISO timestamp text, `None` on other shapes.
fn dia_de(ts: &str) -> Option<String> {
    let bytes = ts.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !ts[..10]
        .bytes()
        .enumerate()
        .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return None;
    }
    Some(ts[..10].to_string())
}

/// Whether `herramienta` is an own map call under the config pattern:
/// any non-blank `[mapa] herramientas` entry contained in the name,
/// case-insensitively, or its MCP form. The core names no tool; the
/// pattern is config.
///
/// The MCP form reads `_` as a space and drops a leading `-`, so a
/// pattern `prog --flag` also matches the harness tool `prog_flag`:
/// `mcview --orient` credits `mcview_orient` like the CLI.
#[must_use]
pub fn es_propia(herramienta: &str, patrones: &[String]) -> bool {
    let nombre = herramienta.trim().to_lowercase();
    let mcp = nombre.replace('_', " ");
    patrones
        .iter()
        .map(|p| p.trim().to_lowercase())
        .filter(|p| !p.is_empty())
        .any(|p| nombre.contains(&p) || mcp.contains(&sin_guiones(&p)))
}

/// `mcview --orient x` → `mcview orient x`: the shape an MCP tool name
/// takes once `_` reads as a space.
fn sin_guiones(patron: &str) -> String {
    patron
        .split_whitespace()
        .map(|t| t.trim_start_matches('-'))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `herramienta` is blind exploration: the generic read/search
/// verbs the adapters deliver under those canonical names.
#[must_use]
pub fn es_ciega(herramienta: &str) -> bool {
    matches!(
        herramienta.trim().to_lowercase().as_str(),
        "grep" | "glob" | "read"
    )
}

fn rango_rol(rol: &str) -> u8 {
    match rol {
        "dev" => 0,
        "PM" => 1,
        "PO" => 2,
        _ => 3,
    }
}

/// Aggregate delivered calls and injections per role and day, from
/// `desde` (`YYYY-MM-DD`, inclusive; empty keeps every day). Calls the
/// pattern does not claim and that are not blind (edits, shells, ...)
/// count nowhere; rows with no counted call and no injection do not
/// appear.
#[must_use]
pub fn resumir(
    cfg: Option<&MapaCfg>,
    llamadas: &[LlamadaUso],
    inyecciones: &[InyeccionUso],
    desde: &str,
) -> Vec<ResumenUso> {
    let patrones: &[String] = cfg.map_or(&[], |c| &c.herramientas);
    let mut mapa: std::collections::BTreeMap<(String, String), ResumenUso> =
        std::collections::BTreeMap::new();
    fn fila<'a>(
        mapa: &'a mut std::collections::BTreeMap<(String, String), ResumenUso>,
        rol: &str,
        dia: &str,
    ) -> &'a mut ResumenUso {
        mapa.entry((dia.to_string(), rol.to_string()))
            .or_insert_with(|| ResumenUso {
                rol: rol.to_string(),
                dia: dia.to_string(),
                ..ResumenUso::default()
            })
    }
    for llamada in llamadas {
        let Some(dia) = dia_de(&llamada.ts) else {
            continue;
        };
        if !desde.is_empty() && dia.as_str() < desde {
            continue;
        }
        if es_propia(&llamada.herramienta, patrones) {
            fila(&mut mapa, &llamada.rol, &dia).propias += 1;
        } else if es_ciega(&llamada.herramienta) {
            fila(&mut mapa, &llamada.rol, &dia).ciegas += 1;
        }
    }
    for inyeccion in inyecciones {
        if dia_de(&inyeccion.dia).is_none() || (!desde.is_empty() && inyeccion.dia.as_str() < desde)
        {
            continue;
        }
        let fila = fila(&mut mapa, &inyeccion.rol, &inyeccion.dia);
        if inyeccion.omitida {
            fila.omitidos += 1;
        } else {
            fila.inyectados += 1;
        }
    }
    let mut resumenes: Vec<ResumenUso> = mapa.into_values().collect();
    resumenes.sort_by(|a, b| {
        (a.dia.as_str(), rango_rol(&a.rol), a.rol.as_str()).cmp(&(
            b.dia.as_str(),
            rango_rol(&b.rol),
            b.rol.as_str(),
        ))
    });
    resumenes
}

/// One line per role-day: injections with their omission rate, own map
/// calls against blind exploration with the blind share.
#[must_use]
pub fn formatear_uso(resumenes: &[ResumenUso]) -> String {
    if resumenes.is_empty() {
        return "sin datos".to_string();
    }
    resumenes
        .iter()
        .map(|r| {
            format!(
                "rol={} dia={} inyectados={} omitidos={} omision={:.1}% propias={} ciegas={} ciegas_pct={:.1}%",
                r.rol,
                r.dia,
                r.inyectados,
                r.omitidos,
                r.tasa_omision() * 100.0,
                r.propias,
                r.ciegas,
                r.prop_ciegas() * 100.0,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `relay estado --rol tecnica` alert lines (MAPA-USO-MEDIDO): one
/// `Mapa: <rol> exploró a ciegas N veces sin mapa hoy` per role whose
/// blind share today exceeds `[mapa] alerta_ciegas`. Without the key
/// (or without config) there is no alert, whatever the use was.
#[must_use]
pub fn lineas_alerta(cfg: Option<&MapaCfg>, resumenes: &[ResumenUso], hoy: &str) -> Vec<String> {
    let Some(umbral) = cfg.and_then(|c| c.alerta_ciegas) else {
        return Vec::new();
    };
    resumenes
        .iter()
        .filter(|r| r.dia == hoy && r.prop_ciegas() > umbral)
        .map(|r| {
            format!(
                "Mapa: {} exploró a ciegas {} veces sin mapa hoy",
                r.rol, r.ciegas
            )
        })
        .collect()
}

/// Parse the existing tick-log measurements into injections
/// (MAPA-USO-MEDIDO). Only the injected-map kinds count: launch maps
/// (`mapa`, the dev prompt) and registration maps (`mapa-alta`, who
/// registers the ticket) carry no session, so they attribute to `dev`
/// and `PM` by construction; post-compaction maps carry `sesion=` and
/// attribute through `rol_sesion` (unknown sessions are skipped). The
/// duplicate warning and preparar attempts are not injected maps.
#[must_use]
pub fn inyecciones_desde_log(
    texto: &str,
    rol_sesion: &std::collections::BTreeMap<String, String>,
) -> Vec<InyeccionUso> {
    let mut salida = Vec::new();
    for linea in texto.lines() {
        let mut tokens = linea.split_whitespace();
        let (Some(ts), Some(kind)) = (tokens.next(), tokens.next()) else {
            continue;
        };
        let Some(dia) = dia_de(ts) else {
            continue;
        };
        let resto: Vec<&str> = tokens.collect();
        let omitida = resto.first() == Some(&"omitido");
        let rol = match kind {
            "mapa" => Some("dev".to_string()),
            "mapa-alta" => Some("PM".to_string()),
            "mapa-compactacion" => resto
                .iter()
                .find_map(|t| t.strip_prefix("sesion="))
                .and_then(|sesion| rol_sesion.get(sesion).cloned()),
            _ => None,
        };
        if let Some(rol) = rol {
            salida.push(InyeccionUso { rol, dia, omitida });
        }
    }
    salida
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_racha_consulta_un_objetivo_a_la_vez_y_solo_cuando_cambia() {
        let mut estado = Racha::default();
        let mut dispara = false;
        for _ in 0..6 {
            (estado, dispara) = siguiente(&estado, "read", "src/a.rs", 6);
        }
        assert!(dispara, "la sexta lectura dispara por el objetivo");
        assert_eq!(estado.ultimo.as_deref(), Some("src/a.rs"));
        (estado, dispara) = siguiente(&estado, "read", "src/a.rs", 6);
        assert!(!dispara, "repetir el mismo objetivo no vuelve a disparar");
        (estado, dispara) = siguiente(&estado, "read", "src/b.rs", 6);
        assert!(dispara, "un objetivo nuevo vuelve a disparar");
        assert_eq!(estado.ultimo.as_deref(), Some("src/b.rs"));
        // Alternar de vuelta no re-dispara: el conjunto recuerda toda la racha.
        (estado, dispara) = siguiente(&estado, "read", "src/a.rs", 6);
        assert!(
            !dispara,
            "volver a un objetivo ya consultado en la racha no dispara"
        );
        (estado, dispara) = siguiente(&estado, "read", "src/b.rs", 6);
        assert!(!dispara, "ninguno de los dos se repite");
        (estado, dispara) = siguiente(&estado, "read", "src/c.rs", 6);
        assert!(dispara, "uno que la racha aún no vio sí dispara");
        assert_eq!(
            estado
                .consultados
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["src/a.rs", "src/b.rs", "src/c.rs"],
            "el conjunto guarda cada objetivo consultado"
        );
        let (estado, dispara) = siguiente(&estado, "edit", "src/b.rs", 6);
        assert!(
            !dispara && estado == Racha::default(),
            "una edición reinicia"
        );
    }

    // The doubles are `#!/bin/sh` scripts; Windows has no `sh`
    // (WIN-CI-BLOQUEANTE).
    #[cfg(unix)]
    #[test]
    fn la_salida_que_no_resuelve_no_se_inyecta_ni_coloreada(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let d = tempfile::tempdir()?;
        let guion = d.path().join("orient.sh");
        std::fs::write(
            &guion,
            "#!/bin/sh\nprintf '\\033[31mdid not resolve: nada\\033[0m\\n'\n",
        )?;
        relay_core::fs::make_executable(&guion)?;
        let cfg = relay_config::proyecto::desde_texto(
            &format!("[mapa]\nconsulta = \"{}\"\n", guion.display()),
            std::path::Path::new("proyecto.toml"),
        )
        .ok()
        .and_then(|c| c.mapa);
        assert_eq!(
            consultar(cfg.as_ref(), "nada", ""),
            None,
            "el error del índice no es un mapa, ni con ANSI"
        );
        std::fs::write(&guion, "#!/bin/sh\necho 'ORIENT nada'\n")?;
        assert_eq!(
            consultar(cfg.as_ref(), "nada", "").as_deref(),
            Some("ORIENT nada"),
            "una respuesta real sí se inyecta"
        );
        Ok(())
    }

    fn resultado(cuerpo: Option<&str>, motivo: Option<&'static str>) -> Resultado {
        Resultado {
            proveedor: "doble".to_string(),
            candidatos: cuerpo.map_or(0, |c| c.lines().count()),
            chars: cuerpo.map_or(0, str::len),
            motivo,
            ms: 1,
            cuerpo: cuerpo.map(str::to_string),
            gemelos: Vec::new(),
            llamadores: Vec::new(),
            cambiados: None,
        }
    }

    #[test]
    fn el_reporte_reemplaza_el_bloque_sin_apilarlo() {
        let texto = "# R\n\n## Decisiones fuera del ticket\n\nNinguna.\n";
        let ok = resultado(Some("nuevo a -> b.rs:1"), None);
        let una = en_el_reporte(texto, &ok);
        let dos = en_el_reporte(&una, &ok);
        assert_eq!(una, dos, "{una}");
        assert_eq!(una.matches("## Posibles duplicados").count(), 1, "{una}");
        let fallo = resultado(None, Some("fallo"));
        let tres = en_el_reporte(&dos, &fallo);
        assert!(!tres.contains("## Posibles duplicados"), "{tres}");
        assert!(
            tres.contains("Duplicados no revisados: motivo=fallo"),
            "{tres}"
        );
        assert_eq!(en_el_reporte(&tres, &fallo), tres, "{tres}");
    }

    fn diff(cuerpo: Option<&str>, motivo: Option<&'static str>) -> ResultadoDiff {
        ResultadoDiff {
            proveedor: "doble".to_string(),
            chars: cuerpo.map_or(0, str::len),
            motivo,
            ms: 1,
            cuerpo: cuerpo.map(str::to_string),
        }
    }

    #[test]
    fn el_diff_reemplaza_su_bloque_sin_apilarlo() {
        let texto = "# R\n\n## Decisiones fuera del ticket\n\nNinguna.\n";
        let ok = diff(Some("DIFF vs main"), None);
        let una = diff_en_el_reporte(texto, &ok);
        let dos = diff_en_el_reporte(&una, &ok);
        assert_eq!(una, dos, "{una}");
        assert_eq!(una.matches("## Diff contra main").count(), 1, "{una}");
        let fallo = diff(None, Some("timeout"));
        let tres = diff_en_el_reporte(&dos, &fallo);
        assert!(!tres.contains("## Diff contra main"), "{tres}");
        assert!(tres.contains("Diff no revisado: motivo=timeout"), "{tres}");
        assert_eq!(diff_en_el_reporte(&tres, &fallo), tres, "{tres}");
    }

    // The doubles are `#!/bin/sh` scripts; Windows has no `sh`
    // (WIN-CI-BLOQUEANTE).
    #[cfg(unix)]
    #[test]
    fn el_diff_corre_el_programa_acotado() -> Result<(), Box<dyn std::error::Error>> {
        let d = tempfile::tempdir()?;
        let guion = d.path().join("mcview-doble.sh");
        std::fs::write(&guion, "#!/bin/sh\necho \"DIFF $@\"\nseq 1 50\n")?;
        relay_core::fs::make_executable(&guion)?;
        let r = diff_de_entrega_con(
            &guion.to_string_lossy(),
            "",
            "abc123",
            Duration::from_secs(5),
            40,
        );
        assert_eq!(r.motivo, None);
        let cuerpo = r.cuerpo.unwrap_or_default();
        assert!(cuerpo.starts_with("DIFF --json --diff abc123"), "{cuerpo}");
        assert!(cuerpo.chars().count() <= 40, "{cuerpo}");
        assert_eq!(r.chars, cuerpo.chars().count());

        let lento = d.path().join("lento.sh");
        std::fs::write(&lento, "#!/bin/sh\nsleep 5\n")?;
        relay_core::fs::make_executable(&lento)?;
        let r = diff_de_entrega_con(
            &lento.to_string_lossy(),
            "",
            "abc123",
            Duration::from_millis(50),
            10,
        );
        assert_eq!(r.motivo, Some("timeout"));

        let falta = diff_de_entrega_con("/no/existe/mcview", "", "b", Duration::from_secs(1), 10);
        assert_eq!(falta.motivo, Some("sin-programa"));
        Ok(())
    }

    // The orphan block rides past the cut: with the mcview output cut
    // at a few dozen chars, both marks (name and file) still survive at
    // the end of the kept body, under the `DIFF vs <base>` first line.
    #[cfg(unix)]
    #[test]
    fn el_diff_conserva_las_marcas_de_huerfanos_tras_el_corte(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let d = tempfile::tempdir()?;
        let guion = d.path().join("mcview-doble.sh");
        std::fs::write(
            &guion,
            "#!/bin/sh\necho '{\"huerfanos_nuevos\":[{\"name\":\"sintetico_uno\",\
             \"file\":\"crates/ficticio/src/uno.rs\"},{\"name\":\"sintetico_dos\",\
             \"file\":\"crates/ficticio/src/dos.rs\"}],\"relleno\":\"aaaaaaaaaaaaaaaaaaaa\"}'\n",
        )?;
        relay_core::fs::make_executable(&guion)?;
        let r = diff_de_entrega_con(
            &guion.to_string_lossy(),
            "",
            "abc123def",
            Duration::from_secs(5),
            40,
        );
        assert_eq!(r.motivo, None);
        let cuerpo = r.cuerpo.unwrap_or_default();
        assert!(cuerpo.starts_with("DIFF vs abc123def\n{"), "{cuerpo}");
        assert!(cuerpo.contains("HUERFANOS-REGISTRO: 2"), "{cuerpo}");
        assert!(
            cuerpo.contains("- sintetico_uno (crates/ficticio/src/uno.rs)"),
            "{cuerpo}"
        );
        assert!(
            cuerpo.contains("- sintetico_dos (crates/ficticio/src/dos.rs)"),
            "{cuerpo}"
        );
        assert_eq!(
            huerfanos_del_cuerpo(&cuerpo),
            Some(vec![
                (
                    "sintetico_uno".to_string(),
                    "crates/ficticio/src/uno.rs".to_string()
                ),
                (
                    "sintetico_dos".to_string(),
                    "crates/ficticio/src/dos.rs".to_string()
                ),
            ]),
            "{cuerpo}"
        );

        // Cero marcas: el bloque lo dice igual, y se lee como cero.
        let vacio = d.path().join("mcview-vacio.sh");
        std::fs::write(&vacio, "#!/bin/sh\necho '{\"huerfanos_nuevos\":[]}'\n")?;
        relay_core::fs::make_executable(&vacio)?;
        let r = diff_de_entrega_con(
            &vacio.to_string_lossy(),
            "",
            "abc123def",
            Duration::from_secs(5),
            40,
        );
        let cuerpo = r.cuerpo.unwrap_or_default();
        assert!(cuerpo.contains("HUERFANOS-REGISTRO: 0"), "{cuerpo}");
        assert_eq!(huerfanos_del_cuerpo(&cuerpo), Some(Vec::new()), "{cuerpo}");
        Ok(())
    }

    fn desvio(primitiva: &str, archivo: &str, nombre: &str, marca: &str) -> DesvioPrimitiva {
        DesvioPrimitiva {
            primitiva: primitiva.to_string(),
            archivo: archivo.to_string(),
            linea: 7,
            nombre: nombre.to_string(),
            marca: marca.to_string(),
            canonico: "mod_x::dueno".to_string(),
        }
    }

    #[test]
    fn las_primitivas_nuevas_son_las_fuera_de_la_base() {
        let base = desvio("p1", "a.rs", "vieja", "m1");
        let nueva = desvio("p2", "b.rs", "recien", "m2");
        let texto_json = "{\"declared\":[],\"deviations\":[\
            {\"primitive\":\"p1\",\"file\":\"a.rs\",\"line\":3,\"name\":\"vieja\",\
             \"marker\":\"m1\",\"canonical\":\"mod_x::dueno\"},\
            {\"primitive\":\"p2\",\"file\":\"b.rs\",\"line\":7,\"name\":\"recien\",\
             \"marker\":\"m2\",\"canonical\":\"mod_x::dueno\"}]}";
        let Some(leidas) = desviaciones_de_json(texto_json) else {
            panic!("json de primitivas legible: {texto_json}");
        };
        assert_eq!(leidas.len(), 2);
        let lineas = lineas_base(std::slice::from_ref(&base));
        assert_eq!(
            podar_base(&lineas, &leidas),
            lineas,
            "la base no crece sola"
        );
        assert_eq!(
            podar_base(&lineas, std::slice::from_ref(&nueva)),
            Vec::<String>::new(),
            "podar retira lo que ya no existe"
        );
        let reporte = "# R\n";
        let corrida = ResultadoPrimitivas {
            proveedor: "mcview".to_string(),
            motivo: None,
            ms: 1,
            nuevos: vec![nueva],
            total: 2,
            base: 1,
        };
        let una = primitivas_en_el_reporte(reporte, &corrida);
        assert!(
            una.contains(SECCION_PRIMITIVAS) && una.contains("recien"),
            "{una}"
        );
        assert_eq!(primitivas_en_el_reporte(&una, &corrida), una, "{una}");
        let fallo = ResultadoPrimitivas::omitido("mcview", "timeout");
        let sin = primitivas_en_el_reporte(reporte, &fallo);
        assert!(
            sin.contains("Primitivas no revisadas: motivo=timeout"),
            "{sin}"
        );
        assert_eq!(primitivas_en_el_reporte(&sin, &fallo), sin, "{sin}");
    }

    #[test]
    fn una_lectura_dentro_del_modulo_canonico_no_es_desvio() {
        let texto_json = "{\"deviations\":[\
            {\"primitive\":\"marca_inventada\",\"file\":\"crates/caja-inventada/src/lector_inventado.rs\",\
             \"line\":3,\"name\":\"fn_inventada\",\"marker\":\"m\",\"canonical\":\"caja_inventada::lector_inventado\"},\
            {\"primitive\":\"marca_inventada\",\"file\":\"crates/caja-inventada/src/lector_inventado/parte.rs\",\
             \"line\":4,\"name\":\"otra_fn\",\"marker\":\"m\",\"canonical\":\"caja_inventada::lector_inventado\"},\
            {\"primitive\":\"marca_inventada\",\"file\":\"crates/caja-inventada/src/lector_inventado.rs\",\
             \"line\":5,\"name\":\"duena\",\"marker\":\"m\",\"canonical\":\"caja_inventada::lector_inventado::duena\"},\
            {\"primitive\":\"marca_inventada\",\"file\":\"crates/caja-inventada/src/lector_inventado.rs\",\
             \"line\":6,\"name\":\"vecina\",\"marker\":\"m\",\"canonical\":\"caja_inventada::lector_inventado::duena\"},\
            {\"primitive\":\"marca_inventada\",\"file\":\"crates/otra-caja/src/lector_inventado.rs\",\
             \"line\":7,\"name\":\"fn_inventada\",\"marker\":\"m\",\"canonical\":\"caja_inventada::lector_inventado\"}]}";
        let leidas = desviaciones_de_json(texto_json)
            .unwrap_or_else(|| panic!("lectura legible: {texto_json}"));
        let nombres: Vec<&str> = leidas.iter().map(|d| d.nombre.as_str()).collect();
        assert_eq!(
            nombres,
            ["vecina", "fn_inventada"],
            "solo la hermana de la función dueña y la misma ruta en otra caja quedan: {leidas:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn una_entrada_sin_primitiva_ni_archivo_invalida_toda_la_lectura(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let sin_primitiva = "{\"deviations\":[\
            {\"file\":\"b.rs\",\"name\":\"x\",\"marker\":\"m\",\"canonical\":\"c::d\"}]}";
        assert_eq!(
            desviaciones_de_json(sin_primitiva),
            None,
            "sin primitive no hay lectura válida"
        );
        let sin_archivo = "{\"deviations\":[\
            {\"primitive\":\"p\",\"name\":\"x\",\"marker\":\"m\",\"canonical\":\"c::d\"}]}";
        assert_eq!(
            desviaciones_de_json(sin_archivo),
            None,
            "sin file no hay lectura válida"
        );
        let d = tempfile::tempdir()?;
        let guion = d.path().join("mcview-doble.sh");
        std::fs::write(
            &guion,
            "#!/bin/sh\nprintf '%s' '{\"deviations\":[{\"primitive\":\"p\"}]}'\n",
        )?;
        relay_core::fs::make_executable(&guion)?;
        let r = primitivas_de_entrega_con(
            &guion.to_string_lossy(),
            "",
            "primitivas-base.txt.inexistente",
            Duration::from_secs(5),
        );
        assert_eq!(
            r.motivo,
            Some("fallo"),
            "la corrida queda omitida con motivo, como un fallo superior: {r:?}"
        );
        assert!(r.nuevos.is_empty() && r.total == 0, "{r:?}");
        Ok(())
    }

    fn llamada(rol: &str, herramienta: &str, ts: &str) -> LlamadaUso {
        LlamadaUso {
            rol: rol.to_string(),
            herramienta: herramienta.to_string(),
            ts: ts.to_string(),
        }
    }

    #[test]
    fn el_resumen_clasifica_por_patron_y_la_alerta_solo_sobre_el_umbral() {
        // Built from TOML: compiles without naming the new fields.
        let cfg = relay_config::proyecto::desde_texto(
            "[mapa]\nherramientas = [\"mcview\", \"codegraph\"]\nalerta_ciegas = 0.5\n",
            std::path::Path::new("proyecto.toml"),
        )
        .ok()
        .and_then(|c| c.mapa);
        let cfg = cfg.as_ref();
        let hoy = "2026-12-13T09:00:00-03:00";
        let llamadas = vec![
            llamada("dev", "mcview", hoy),
            llamada("dev", "codegraph_context", hoy),
            llamada("dev", "read", hoy),
            llamada("dev", "grep", hoy),
            llamada("dev", "read", hoy),
            llamada("dev", "edit", hoy),
            llamada("PM", "mcview_orient", hoy),
            llamada("PM", "glob", hoy),
            llamada("PM", "mcview", "2026-12-12T09:00:00-03:00"),
        ];
        let inyecciones = vec![
            InyeccionUso {
                rol: "dev".to_string(),
                dia: "2026-12-13".to_string(),
                omitida: false,
            },
            InyeccionUso {
                rol: "dev".to_string(),
                dia: "2026-12-13".to_string(),
                omitida: true,
            },
        ];
        let resumenes = resumir(cfg, &llamadas, &inyecciones, "2026-12-13");
        assert_eq!(resumenes.len(), 2, "{resumenes:?}");
        let dev = &resumenes[0];
        assert_eq!(
            (
                dev.rol.as_str(),
                dev.propias,
                dev.ciegas,
                dev.inyectados,
                dev.omitidos
            ),
            ("dev", 2, 3, 1, 1)
        );
        assert!((dev.prop_ciegas() - 0.6).abs() < f64::EPSILON);
        assert!((dev.tasa_omision() - 0.5).abs() < f64::EPSILON);
        let texto = formatear_uso(&resumenes);
        assert!(
            texto.contains("rol=dev dia=2026-12-13 inyectados=1 omitidos=1")
                && texto.contains("propias=2 ciegas=3 ciegas_pct=60.0%"),
            "{texto}"
        );
        // dev is over 0.5 today; PM sits exactly at 0.5 (not over).
        let alertas = lineas_alerta(cfg, &resumenes, "2026-12-13");
        assert_eq!(
            alertas,
            vec!["Mapa: dev exploró a ciegas 3 veces sin mapa hoy".to_string()]
        );
        // Without the key there is no alert, and without the pattern no
        // own calls are claimed.
        let sin_claves = relay_config::proyecto::desde_texto(
            "[mapa]\nconsulta = \"true\"\n",
            std::path::Path::new("proyecto.toml"),
        )
        .ok()
        .and_then(|c| c.mapa);
        assert!(lineas_alerta(sin_claves.as_ref(), &resumenes, "2026-12-13").is_empty());
        let sin_propias = resumir(sin_claves.as_ref(), &llamadas, &[], "2026-12-13");
        assert!(
            sin_propias.iter().all(|r| r.propias == 0),
            "{sin_propias:?}"
        );
    }

    /// MAPA-COMO-HERRAMIENTA: the MCP tool credits like its CLI: `_` reads
    /// as a space and a leading `-` is dropped, so `mcview --orient` covers
    /// `mcview_orient`, and the bare program still covers both.
    #[test]
    fn la_llamada_mcp_cuenta_como_su_cli() {
        let patron = |p: &str| vec![p.to_string()];
        assert!(es_propia("mcview_orient", &patron("mcview --orient")));
        assert!(es_propia(
            "mcview --orient src/a.rs",
            &patron("mcview --orient")
        ));
        assert!(es_propia("codegraph_context", &patron("codegraph context")));
        assert!(es_propia("mcview", &patron("mcview")));
        // Another flag or another program never matches.
        assert!(!es_propia("mcview_diff", &patron("mcview --orient")));
        assert!(!es_propia("codegraph_query", &patron("mcview --orient")));
        assert!(!es_propia("read", &patron("mcview --orient")));
    }

    #[test]
    fn las_mediciones_del_log_se_atribuyen_por_tipo_y_sesion() {
        let mut rol_sesion = std::collections::BTreeMap::new();
        rol_sesion.insert("ses-po".to_string(), "PO".to_string());
        let texto = "\
2026-12-13T08:00:00-03:00 mapa proveedor=codegraph chars=10 truncado=4100 ms=1\n\
2026-12-13T08:01:00-03:00 mapa omitido proveedor=codegraph motivo=fallo ms=1\n\
2026-12-13T08:02:00-03:00 mapa-alta proveedor=mcview archivos=2 chars=3 ms=1\n\
2026-12-13T08:03:00-03:00 mapa-compactacion sesion=ses-po proveedor=mcview archivos=a.rs chars=4 truncado=99 ms=1\n\
2026-12-13T08:04:00-03:00 mapa-compactacion omitido sesion=ses-x proveedor=mcview archivos=a.rs motivo=vacio ms=1\n\
2026-12-13T08:05:00-03:00 mapa-duplicados proveedor=mcview candidatos=1 chars=2 ms=1\n\
2026-12-13T08:06:00-03:00 tick omitido: cupo lleno\n";
        let inyecciones = inyecciones_desde_log(texto, &rol_sesion);
        let resumenes = resumir(None, &[], &inyecciones, "");
        assert_eq!(resumenes.len(), 3, "{resumenes:?}");
        assert_eq!(
            (
                resumenes[0].rol.as_str(),
                resumenes[0].inyectados,
                resumenes[0].omitidos
            ),
            ("dev", 1, 1)
        );
        assert_eq!(
            (resumenes[1].rol.as_str(), resumenes[1].inyectados),
            ("PM", 1)
        );
        assert_eq!(
            (resumenes[2].rol.as_str(), resumenes[2].inyectados),
            ("PO", 1)
        );
    }

    #[test]
    fn el_indice_es_el_que_ya_esta_en_el_worktree() -> Result<(), Box<dyn std::error::Error>> {
        let d = tempfile::tempdir()?;
        assert_eq!(indice_en(d.path()), None);
        std::fs::write(d.path().join("mcview.toml"), "")?;
        assert_eq!(indice_en(d.path()), Some(Indice::Mcview));
        std::fs::create_dir(d.path().join(".codegraph"))?;
        assert_eq!(indice_en(d.path()), Some(Indice::Codegraph));
        Ok(())
    }

    #[test]
    fn la_busqueda_pide_definicion_y_llamadores_y_recorta() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut llamadas: Vec<Vec<String>> = Vec::new();
        let texto = buscar_en_indice_con(
            Indice::Codegraph,
            "Racha",
            "/wt",
            Duration::from_secs(3),
            4000,
            |programa, args, dir, tope| {
                assert_eq!(programa, "codegraph");
                assert_eq!(dir, "/wt");
                assert!(!tope.is_zero());
                llamadas.push(args.to_vec());
                Ok(match args[0].as_str() {
                    "query" => "struct Racha · mapa.rs:72".to_string(),
                    _ => "siguiente · mapa.rs:92".to_string(),
                })
            },
        )
        .ok()
        .ok_or("la búsqueda debía contestar")?;
        assert!(texto.contains("(codegraph)"), "{texto}");
        assert!(
            texto.contains("definición:") && texto.contains("Racha · mapa.rs:72"),
            "{texto}"
        );
        assert!(
            texto.contains("llamadores:") && texto.contains("siguiente · mapa.rs:92"),
            "{texto}"
        );
        assert_eq!(llamadas.len(), 2, "{llamadas:?}");
        assert_eq!(llamadas[0][0], "query");
        assert_eq!(llamadas[1][0], "callers");
        assert!(llamadas[0].contains(&"Racha".to_string()), "{llamadas:?}");

        let mut args_mcview: Vec<String> = Vec::new();
        let texto = buscar_en_indice_con(
            Indice::Mcview,
            "Racha",
            "/wt",
            Duration::from_secs(3),
            4000,
            |_, args, _, _| {
                args_mcview = args.to_vec();
                Ok("\u{1b}[36mORIENTACION\u{1b}[0m".to_string())
            },
        )
        .ok()
        .ok_or("mcview debía contestar")?;
        assert!(
            texto.contains("(mcview)") && texto.contains("ORIENTACION"),
            "{texto}"
        );
        assert!(!texto.contains('\u{1b}'), "sin escapes: {texto:?}");
        let vistos: Vec<&str> = args_mcview.iter().map(String::as_str).collect();
        assert_eq!(vistos, ["--orient", "Racha", "--no-twins"]);

        assert_eq!(
            buscar_en_indice_con(
                Indice::Mcview,
                "foo",
                "/wt",
                Duration::from_secs(1),
                100,
                |_, _, _, _| Ok("  did not resolve: foo".to_string()),
            ),
            Err(Omitida::SinResolver),
            "una respuesta sin resolución no agrega nada"
        );

        let corto = buscar_en_indice_con(
            Indice::Mcview,
            "Racha",
            "/wt",
            Duration::from_secs(3),
            10,
            |_, _, _, _| Ok("0123456789ABCDEF".to_string()),
        )
        .ok()
        .ok_or("debía contestar")?;
        assert_eq!(corto.chars().count(), 10, "{corto}");
        // Un paso que contesta gana aunque el siguiente se corte.
        let parcial = buscar_en_indice_con(
            Indice::Codegraph,
            "Racha",
            "/wt",
            Duration::from_secs(3),
            4000,
            |_, args, _, _| {
                if args[0] == "query" {
                    Ok("struct Racha".to_string())
                } else {
                    Err("timeout")
                }
            },
        )
        .ok()
        .ok_or("la respuesta parcial debía conservarse")?;
        assert!(parcial.contains("struct Racha"), "{parcial}");
        Ok(())
    }

    #[test]
    fn una_busqueda_sin_indice_o_sin_respuesta_no_agrega_nada() {
        let llamadas = std::cell::Cell::new(0);
        let mut correr = |_: &str, _: &[String], _: &str, _: Duration| {
            llamadas.set(llamadas.get() + 1);
            Err("fallo")
        };
        assert_eq!(
            buscar_en_indice_con(
                Indice::Codegraph,
                "x",
                "/wt",
                Duration::from_secs(1),
                100,
                &mut correr,
            ),
            Err(Omitida::Fallo)
        );
        assert_eq!(llamadas.get(), 2, "ambos pasos se intentan aunque fallen");
        assert_eq!(
            buscar_en_indice_con(
                Indice::Mcview,
                "  ",
                "/wt",
                Duration::from_secs(1),
                100,
                &mut correr,
            ),
            Err(Omitida::Vacio),
            "sin símbolo no corre"
        );
        assert_eq!(
            buscar_en_indice_con(Indice::Mcview, "x", "/wt", Duration::ZERO, 100, &mut correr,),
            Err(Omitida::Timeout),
            "sin tiempo no corre"
        );
        assert_eq!(llamadas.get(), 2);
        // Solo lo que impide contestar se muestra al dev.
        assert!(
            Omitida::SinIndice.visible() && Omitida::Timeout.visible() && Omitida::Fallo.visible()
        );
        assert!(!Omitida::Vacio.visible() && !Omitida::SinResolver.visible());
        assert_eq!(Omitida::SinIndice.nombre(), "sin-indice");
    }
}
