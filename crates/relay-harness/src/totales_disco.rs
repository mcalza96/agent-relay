//! On-disk token totals shared by both harnesses (PANEL-TOTALES-DISCO).
//!
//! The panel no longer re-reads the whole history on every start: the token
//! sums (input, cache, output) persist under the gestion's `.relay/` per
//! harness, session, role, mailbox, model and local day, with one cursor per
//! session. A new process reads only the rows past the cursor; today, month
//! and previous month derive from the days. This is the shape #1743 gave
//! claude; both harnesses share this one store.
//!
//! A refresh adds what is new to the totals: completed days aggregate into
//! day buckets, today's rows stay raw (small, and exact for the 1h window),
//! and nothing ever clones and sorts the full history.

#![forbid(unsafe_code)]

use crate::fuente_tokens::{
    claude_nuevas, opencode_lote, unreadable_reason, CursorArchivo, MessageTokens,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// One registered session to aggregate: the caller builds this from the
/// session registry, so mailbox and role need no second source.
#[derive(Debug, Clone)]
pub struct SesionRef {
    /// Session id in its harness store.
    pub sesion: String,
    /// `dev`, `pm` or `po` (lowercase, like the old sampler rows).
    pub rol: String,
    /// Mailbox owning the session (`None` for dev launches).
    pub buzon: Option<String>,
    /// Harness owning the store (`opencode` or `claude`).
    pub harness: String,
}

/// Local-day key of one bucket: session plus the row dimensions the panel
/// groups by, plus the local-midnight epoch of the day.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ClaveDia {
    harness: String,
    sesion: String,
    rol: String,
    buzon: String,
    modelo: String,
    dia: i64,
}

/// `(input, cache, output)` sums.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Trio {
    pub entrada: i64,
    pub cache: i64,
    pub salida: i64,
}

/// One raw row of the current partial day (small, persisted so a new
/// process stays exact for today and the 1h window without re-reading).
#[derive(Debug, Clone, PartialEq)]
struct Crudo {
    harness: String,
    sesion: String,
    rol: String,
    buzon: Option<String>,
    modelo: Option<String>,
    id: String,
    ts: f64,
    dia: i64,
    trio: Trio,
}

/// Cursor of one session: the newest `time_created` already aggregated plus
/// the row ids seen exactly there. A row older than the cursor is already in
/// the totals; a row at the cursor with a known id is the overlapping
/// boundary re-read, never a double count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct CursorSesion {
    max_ms: Option<i64>,
    ids: BTreeSet<String>,
}

/// Disk format (`v = 1`): day buckets keyed by a joined string, today's raw
/// rows, one cursor per session, and the claude file offsets. Both
/// harnesses share these maps.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Disco {
    v: u32,
    dias: HashMap<String, [i64; 3]>,
    crudos: Vec<CrudoDisco>,
    cursores: HashMap<String, CursorDisco>,
    claude: HashMap<String, CursorArchivo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct CrudoDisco {
    harness: String,
    sesion: String,
    rol: String,
    buzon: Option<String>,
    modelo: Option<String>,
    id: String,
    ts: f64,
    dia: i64,
    trio: [i64; 3],
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct CursorDisco {
    max_ms: Option<i64>,
    ids: Vec<String>,
}

const SEPARADOR: &str = "\u{1f}";

/// Joined day key: `harness␟sesion␟rol␟buzon␟modelo␟dia`.
fn clave(c: &ClaveDia) -> String {
    [
        c.harness.as_str(),
        c.sesion.as_str(),
        c.rol.as_str(),
        c.buzon.as_str(),
        c.modelo.as_str(),
        &c.dia.to_string(),
    ]
    .join(SEPARADOR)
}

/// Split a day key back into its parts; `None` on a foreign shape (never
/// fails the refresh: the bucket is skipped).
fn partes(clave: &str) -> Option<ClaveDia> {
    let mut p = clave.split(SEPARADOR);
    let (harness, sesion, rol, buzon, modelo, dia) = (
        p.next()?,
        p.next()?,
        p.next()?,
        p.next()?,
        p.next()?,
        p.next()?,
    );
    if p.next().is_some() {
        return None;
    }
    Some(ClaveDia {
        harness: harness.to_string(),
        sesion: sesion.to_string(),
        rol: rol.to_string(),
        buzon: buzon.to_string(),
        modelo: modelo.to_string(),
        dia: dia.parse().ok()?,
    })
}

/// Local-midnight epoch (seconds) of the day holding `ts` under `tz`
/// seconds east of UTC (the same derivation as the panel clock).
fn inicio_dia(ts: f64, tz: f64) -> i64 {
    #[allow(clippy::cast_possible_truncation)]
    let dia = ((ts + tz) / 86_400.0).floor() as i64;
    #[allow(clippy::cast_precision_loss)]
    let inicio = dia as f64 * 86_400.0 - tz;
    inicio as i64
}

/// The on-disk token totals of one gestion (`inbox/.relay/`).
pub struct Tienda {
    ruta: PathBuf,
    dias: BTreeMap<ClaveDia, Trio>,
    crudos: Vec<Crudo>,
    cursores: HashMap<String, CursorSesion>,
    claude: HashMap<String, CursorArchivo>,
    /// Registered sessions that can never yield rows: their harness has no
    /// reader, or the opencode store itself is unreadable. Never persisted:
    /// every refresh recomputes them, so a healed source drops its blinds.
    blind: BTreeSet<Blind>,
    dirty: bool,
}

/// One blind session behind [`Tienda::blind`]: the role and mailbox the row
/// renders under, the owning harness, and the reason the token section
/// transcribes into the row's `razon`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Blind {
    rol: String,
    buzon: String,
    harness: String,
    razon: String,
}

impl Tienda {
    /// Opens the store at `ruta` (missing or corrupt reads as empty: the
    /// first refresh is a cold start, never an error).
    #[must_use]
    pub fn abrir(ruta: impl Into<PathBuf>) -> Self {
        let ruta = ruta.into();
        let mut tienda = Self {
            ruta,
            dias: BTreeMap::new(),
            crudos: Vec::new(),
            cursores: HashMap::new(),
            claude: HashMap::new(),
            blind: BTreeSet::new(),
            dirty: false,
        };
        let Ok(texto) = std::fs::read_to_string(&tienda.ruta) else {
            return tienda;
        };
        let Ok(disco): Result<Disco, _> = serde_json::from_str(&texto) else {
            return tienda;
        };
        if disco.v != 1 {
            return tienda;
        }
        for (k, trio) in disco.dias {
            let Some(c) = partes(&k) else { continue };
            tienda.dias.insert(
                c,
                Trio {
                    entrada: trio[0],
                    cache: trio[1],
                    salida: trio[2],
                },
            );
        }
        for c in disco.crudos {
            tienda.crudos.push(Crudo {
                harness: c.harness,
                sesion: c.sesion,
                rol: c.rol,
                buzon: c.buzon,
                modelo: c.modelo,
                id: c.id,
                ts: c.ts,
                dia: c.dia,
                trio: Trio {
                    entrada: c.trio[0],
                    cache: c.trio[1],
                    salida: c.trio[2],
                },
            });
        }
        for (k, c) in disco.cursores {
            tienda.cursores.insert(
                k,
                CursorSesion {
                    max_ms: c.max_ms,
                    ids: c.ids.into_iter().collect(),
                },
            );
        }
        tienda.claude = disco.claude;
        tienda
    }

    /// Whether the store changed since the last [`Tienda::guardar`].
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Persists the buckets, today's rows, the cursors and the claude
    /// offsets (best effort: a cache write never fails the panel). A clean
    /// store skips the write; a successful write clears the flag.
    pub fn guardar(&mut self) {
        if !self.dirty {
            return;
        }
        let disco = Disco {
            v: 1,
            dias: self
                .dias
                .iter()
                .map(|(c, t)| (clave(c), [t.entrada, t.cache, t.salida]))
                .collect(),
            crudos: self
                .crudos
                .iter()
                .map(|c| CrudoDisco {
                    harness: c.harness.clone(),
                    sesion: c.sesion.clone(),
                    rol: c.rol.clone(),
                    buzon: c.buzon.clone(),
                    modelo: c.modelo.clone(),
                    id: c.id.clone(),
                    ts: c.ts,
                    dia: c.dia,
                    trio: [c.trio.entrada, c.trio.cache, c.trio.salida],
                })
                .collect(),
            cursores: self
                .cursores
                .iter()
                .map(|(k, c)| {
                    (
                        k.clone(),
                        CursorDisco {
                            max_ms: c.max_ms,
                            ids: c.ids.iter().cloned().collect(),
                        },
                    )
                })
                .collect(),
            claude: self.claude.clone(),
        };
        let Ok(texto) = serde_json::to_string(&disco) else {
            return;
        };
        if let Some(padre) = self.ruta.parent() {
            let _ = std::fs::create_dir_all(padre);
        }
        let tmp = self.ruta.with_extension(format!(
            "json.tmp.{}.{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        if std::fs::write(&tmp, texto).is_ok() && std::fs::rename(&tmp, &self.ruta).is_ok() {
            self.dirty = false;
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Cursor key of one session.
    fn cursor_de(harness: &str, sesion: &str) -> String {
        format!("{harness}{SEPARADOR}{sesion}")
    }

    /// Folds `fila` into the totals: rows before the session cursor are
    /// already aggregated, rows at the cursor dedupe by id, and completed
    /// days aggregate into buckets while today's rows stay raw. `hoy` is
    /// the local-midnight epoch of today.
    fn agregar(&mut self, s: &SesionRef, fila: &MessageTokens, ms: i64, hoy: i64, tz: f64) {
        let cursor = self
            .cursores
            .entry(Self::cursor_de(&s.harness, &s.sesion))
            .or_default();
        match cursor.max_ms {
            Some(max) if ms < max => return,
            Some(max) if ms == max => {
                if !cursor.ids.insert(fila.id.clone()) {
                    return;
                }
            }
            _ => {
                cursor.max_ms = Some(ms);
                cursor.ids.clear();
                cursor.ids.insert(fila.id.clone());
            }
        }
        let trio = Trio {
            entrada: fila.input,
            cache: fila.cache,
            salida: fila.output,
        };
        let dia = inicio_dia(fila.ts, tz);
        if dia < hoy {
            let bucket = self.dias.entry(ClaveDia {
                harness: s.harness.clone(),
                sesion: s.sesion.clone(),
                rol: s.rol.clone(),
                buzon: s.buzon.clone().unwrap_or_default(),
                modelo: fila.model.clone().unwrap_or_default(),
                dia,
            });
            let b = bucket.or_default();
            b.entrada += trio.entrada;
            b.cache += trio.cache;
            b.salida += trio.salida;
        } else {
            self.crudos.push(Crudo {
                harness: s.harness.clone(),
                sesion: s.sesion.clone(),
                rol: s.rol.clone(),
                buzon: s.buzon.clone(),
                modelo: fila.model.clone(),
                id: fila.id.clone(),
                ts: fila.ts,
                dia,
                trio,
            });
        }
        self.dirty = true;
    }

    /// Moves raw rows of completed days into day buckets once the local day
    /// rolls over (a new process restored mid-day keeps its raws).
    fn replegar(&mut self, hoy: i64) {
        if !self.crudos.iter().any(|c| c.dia < hoy) {
            return;
        }
        let viejos: Vec<Crudo> = std::mem::take(&mut self.crudos);
        let mut quedan = Vec::with_capacity(viejos.len());
        for c in viejos {
            if c.dia < hoy {
                let bucket = self.dias.entry(ClaveDia {
                    harness: c.harness.clone(),
                    sesion: c.sesion.clone(),
                    rol: c.rol.clone(),
                    buzon: c.buzon.clone().unwrap_or_default(),
                    modelo: c.modelo.clone().unwrap_or_default(),
                    dia: c.dia,
                });
                let b = bucket.or_default();
                b.entrada += c.trio.entrada;
                b.cache += c.trio.cache;
                b.salida += c.trio.salida;
            } else {
                quedan.push(c);
            }
        }
        self.crudos = quedan;
        self.dirty = true;
    }

    /// Refreshes both harnesses past their cursors: one read-only SQLite
    /// connection for every opencode session plus one claude tail scan.
    /// `hoy` is the local-midnight epoch of today, `tz` the UTC offset.
    pub fn refrescar(
        &mut self,
        db: &Path,
        raiz_claude: &Path,
        sesiones: &[SesionRef],
        hoy: f64,
        tz: f64,
    ) {
        self.refrescar_opencode(db, sesiones, hoy, tz, false);
        if raiz_claude.is_dir() {
            let nuevas = claude_nuevas(raiz_claude, &mut self.claude);
            if !nuevas.is_empty() {
                self.dirty = true;
            }
            self.plegar_claude(&nuevas, sesiones, hoy, tz);
        }
    }

    /// Whether `sesion` of `harness` already has a cursor (the quiet-store
    /// fast path still reads sessions without one: a new session is itself
    /// a store write).
    #[must_use]
    pub fn tiene_cursor(&self, harness: &str, sesion: &str) -> bool {
        self.cursores
            .get(&Self::cursor_de(harness, sesion))
            .and_then(|c| c.max_ms)
            .is_some()
    }

    /// Recomputes the blind set from the registry and the store probe: a
    /// session whose harness has no reader reads `harness {h} sin lector`
    /// (`opencode` and `claude` are the only harnesses with one; empty
    /// defaults to `opencode` like the registry), and every opencode
    /// session reads `almacén ilegible: …` while the store file exists but
    /// does not query. Runs on every refresh so a healed source drops its
    /// blind rows with no stale state.
    fn mark_blind(&mut self, db: &Path, sesiones: &[SesionRef]) {
        self.blind.clear();
        for s in sesiones {
            if !matches!(s.harness.as_str(), "" | "opencode" | "claude") {
                self.blind.insert(Blind {
                    rol: s.rol.clone(),
                    buzon: s.buzon.clone().unwrap_or_default(),
                    harness: s.harness.clone(),
                    razon: format!("harness {} sin lector", s.harness),
                });
            }
        }
        if let Some(detail) = unreadable_reason(db) {
            let razon = format!("almacén ilegible: {detail}");
            for s in sesiones.iter().filter(|s| s.harness == "opencode") {
                self.blind.insert(Blind {
                    rol: s.rol.clone(),
                    buzon: s.buzon.clone().unwrap_or_default(),
                    harness: s.harness.clone(),
                    razon: razon.clone(),
                });
            }
        }
    }

    /// Refreshes the opencode sessions past their cursors with one read-only
    /// connection. When `quieto` the store took no write since the last
    /// refresh (`PRAGMA data_version` unchanged), so sessions with a cursor
    /// cannot have grown and only cursor-less sessions are probed.
    pub fn refrescar_opencode(
        &mut self,
        db: &Path,
        sesiones: &[SesionRef],
        hoy: f64,
        tz: f64,
        quieto: bool,
    ) {
        #[allow(clippy::cast_possible_truncation)]
        let hoy = hoy as i64;
        self.replegar(hoy);
        // One owner per session: the registry names a live-bound session
        // twice (its mailbox role plus its launch role, e.g. `pm` and
        // `pm-calidad`), and the retired row cache read both entries through
        // one shared cursor, so the first entry owned every row but the
        // newest. The first entry keeps that ownership here.
        let mut por_sesion: HashMap<(&str, &str), &SesionRef> = HashMap::new();
        for s in sesiones {
            por_sesion
                .entry((s.harness.as_str(), s.sesion.as_str()))
                .or_insert(s);
        }
        let peticiones: Vec<(String, Option<i64>)> = sesiones
            .iter()
            .filter(|s| s.harness == "opencode")
            .filter(|s| !quieto || !self.tiene_cursor(&s.harness, &s.sesion))
            .map(|s| {
                let desde = self
                    .cursores
                    .get(&Self::cursor_de(&s.harness, &s.sesion))
                    .and_then(|c| c.max_ms);
                (s.sesion.clone(), desde)
            })
            .collect();
        for (sid, filas) in &opencode_lote(db, &peticiones) {
            let Some(s) = por_sesion.get(&("opencode", sid.as_str())) else {
                continue;
            };
            for f in filas {
                self.agregar(
                    s,
                    &MessageTokens {
                        id: f.id.clone(),
                        ts: f.ts,
                        session: sid.clone(),
                        model: f.modelo.clone(),
                        input: f.entrada,
                        cache: f.cache,
                        output: f.salida,
                    },
                    f.ms,
                    hoy,
                    tz,
                );
            }
        }
        self.mark_blind(db, sesiones);
    }

    /// Offsets of the claude scan: the panel merges every project's map
    /// (per-file minimum, missing files read from zero) and scans the tree
    /// once per refresh instead of once per project.
    #[must_use]
    pub fn offsets_claude(&self) -> HashMap<String, CursorArchivo> {
        self.claude.clone()
    }

    /// Adopts the offsets of the shared scan (marks the store dirty when
    /// they moved, so the next process still starts past the rows).
    pub fn fijar_claude(&mut self, offsets: HashMap<String, CursorArchivo>) {
        if self.claude != offsets {
            self.claude = offsets;
            self.dirty = true;
        }
    }

    /// Folds shared-scan claude rows into the totals: only this store's own
    /// claude sessions count, and the per-session cursor still dedupes the
    /// boundary, so sharing the scan never double counts. Rows fold oldest
    /// first: one session lives in several project files (worktrees) with
    /// overlapping time ranges, and folding in scan order would let the
    /// first file's late rows hide earlier rows from the other files behind
    /// the cursor. The old row cache deduped by id; the cursor keeps the
    /// same totals without retaining history.
    pub fn plegar_claude(
        &mut self,
        nuevas: &[MessageTokens],
        sesiones: &[SesionRef],
        hoy: f64,
        tz: f64,
    ) {
        #[allow(clippy::cast_possible_truncation)]
        let hoy = hoy as i64;
        // Same first-entry ownership as the opencode half: a claude session
        // bound to a mailbox and launched under an agent role appears twice,
        // and the retired row cache let the first entry own the rows.
        let mut por_sesion: HashMap<&str, &SesionRef> = HashMap::new();
        for s in sesiones {
            if s.harness == "claude" {
                por_sesion.entry(s.sesion.as_str()).or_insert(s);
            }
        }
        let mut ordenadas: Vec<&MessageTokens> = nuevas.iter().collect();
        ordenadas.sort_by(|a, b| {
            a.ts.partial_cmp(&b.ts)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
        for fila in ordenadas {
            let Some(s) = por_sesion.get(fila.session.as_str()) else {
                continue;
            };
            #[allow(clippy::cast_possible_truncation)]
            let ms = (fila.ts * 1000.0) as i64;
            self.agregar(s, fila, ms, hoy, tz);
        }
    }

    /// Every total as `[ts, row]` pairs for the photo: one pair per day
    /// bucket per session (`ts` is a second after the local midnight, so
    /// month windows keep the same boundaries as the raw rows), folded by
    /// role, mailbox, model and harness, plus today's raw rows.
    /// Small by construction: buckets aggregate the history, raws cover
    /// only the current partial day.
    ///
    /// Blind sessions ride along as `ciego: true` sentinels with their
    /// `razon`: they carry no trio, so the token section turns them into
    /// blind rows instead of data rows (any other section reading trios
    /// skips them, exactly like it skips trio-less rows).
    #[must_use]
    pub fn pares(&self) -> Vec<serde_json::Value> {
        let mut grupos: BTreeMap<(String, String, String, String, i64), Trio> = BTreeMap::new();
        for (c, t) in &self.dias {
            let b = grupos
                .entry((
                    c.harness.clone(),
                    c.rol.clone(),
                    c.buzon.clone(),
                    c.modelo.clone(),
                    c.dia,
                ))
                .or_default();
            b.entrada += t.entrada;
            b.cache += t.cache;
            b.salida += t.salida;
        }
        let mut out = Vec::with_capacity(grupos.len() + self.crudos.len());
        for ((harness, rol, buzon, modelo, dia), t) in grupos {
            out.push(serde_json::json!([
                dia + 1,
                {
                    "rol": rol,
                    "buzon": if buzon.is_empty() { serde_json::Value::Null } else { serde_json::Value::from(buzon) },
                    "harness": harness,
                    "modelo": if modelo.is_empty() { serde_json::Value::Null } else { serde_json::Value::from(modelo) },
                    "entrada": t.entrada, "cache": t.cache, "salida": t.salida,
                }
            ]));
        }
        for c in &self.crudos {
            out.push(serde_json::json!([
                c.ts,
                {
                    "sesion": c.sesion,
                    "rol": c.rol,
                    "buzon": c.buzon.clone().map_or(serde_json::Value::Null, serde_json::Value::from),
                    "harness": c.harness.clone(),
                    "modelo": c.modelo.clone().map_or(serde_json::Value::Null, serde_json::Value::from),
                    "entrada": c.trio.entrada, "cache": c.trio.cache, "salida": c.trio.salida,
                }
            ]));
        }
        // Blind sentinels sort first (`ts` 0 predates every window): the
        // token section intercepts them by the `ciego` flag before any
        // window filtering, so the stamp never reads as data.
        for b in &self.blind {
            out.push(serde_json::json!([
                0.0,
                {
                    "rol": b.rol,
                    "buzon": if b.buzon.is_empty() { serde_json::Value::Null } else { serde_json::Value::from(b.buzon.clone()) },
                    "harness": b.harness,
                    "modelo": serde_json::Value::Null,
                    "ciego": true,
                    "razon": b.razon,
                }
            ]));
        }
        out.sort_by(|a, b| {
            let (ta, tb) = (
                a.get(0).and_then(serde_json::Value::as_f64).unwrap_or(0.0),
                b.get(0).and_then(serde_json::Value::as_f64).unwrap_or(0.0),
            );
            ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
        });
        out
    }

    /// Lifetime `(input, cache, output)` of one session for the per-session
    /// totals readers (m4, PANEL-EFICIENCIA-PR). `None` without a single
    /// aggregated row (blind, never zero).
    #[must_use]
    pub fn totales_sesion(&self, harness: &str, sesion: &str) -> Option<Trio> {
        self.cursores
            .get(&Self::cursor_de(harness, sesion))?
            .max_ms?;
        let mut total = Trio::default();
        for (c, t) in &self.dias {
            if c.harness == harness && c.sesion == sesion {
                total.entrada += t.entrada;
                total.cache += t.cache;
                total.salida += t.salida;
            }
        }
        for c in &self.crudos {
            if c.harness == harness && c.sesion == sesion {
                total.entrada += c.trio.entrada;
                total.cache += c.trio.cache;
                total.salida += c.trio.salida;
            }
        }
        Some(total)
    }

    /// `(input, cache, output)` of one session inside `[desde_s, hasta_s]`
    /// for one window. Day buckets fully inside count whole; edge days come
    /// from today's raw rows exactly, older edge days count whole when they
    /// overlap (day granularity, exact when windows align to local days like
    /// the panel ones). `None` without a single window row.
    #[must_use]
    pub fn suma_ventana(
        &self,
        harness: &str,
        sesion: &str,
        desde_s: f64,
        hasta_s: f64,
    ) -> Option<Trio> {
        let mut total = Trio::default();
        let mut hay = false;
        for (c, t) in &self.dias {
            if c.harness != harness || c.sesion != sesion {
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let (ini, fin) = (c.dia as f64, c.dia as f64 + 86_400.0);
            if fin <= desde_s || ini >= hasta_s {
                continue;
            }
            total.entrada += t.entrada;
            total.cache += t.cache;
            total.salida += t.salida;
            hay = true;
        }
        for c in &self.crudos {
            if c.harness != harness || c.sesion != sesion {
                continue;
            }
            if desde_s <= c.ts && c.ts <= hasta_s {
                total.entrada += c.trio.entrada;
                total.cache += c.trio.cache;
                total.salida += c.trio.salida;
                hay = true;
            }
        }
        hay.then_some(total)
    }

    /// `(input, cache, output)` of one session inside `[desde_s, hasta_s]`
    /// for one window, grouped by model (empty string when the store named
    /// none). Same rows as [`Tienda::suma_ventana`], only partitioned, so a
    /// caller needing per-model tariffs (the panel PR block) sums the groups
    /// and gets the same total. Sorted by model; empty without a single
    /// window row.
    #[must_use]
    pub fn suma_ventana_por_modelo(
        &self,
        harness: &str,
        sesion: &str,
        desde_s: f64,
        hasta_s: f64,
    ) -> Vec<(String, Trio)> {
        let mut grupos: BTreeMap<String, Trio> = BTreeMap::new();
        for (c, t) in &self.dias {
            if c.harness != harness || c.sesion != sesion {
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let (ini, fin) = (c.dia as f64, c.dia as f64 + 86_400.0);
            if fin <= desde_s || ini >= hasta_s {
                continue;
            }
            let b = grupos.entry(c.modelo.clone()).or_default();
            b.entrada += t.entrada;
            b.cache += t.cache;
            b.salida += t.salida;
        }
        for c in &self.crudos {
            if c.harness != harness || c.sesion != sesion {
                continue;
            }
            if desde_s <= c.ts && c.ts <= hasta_s {
                let b = grupos
                    .entry(c.modelo.clone().unwrap_or_default())
                    .or_default();
                b.entrada += c.trio.entrada;
                b.cache += c.trio.cache;
                b.salida += c.trio.salida;
            }
        }
        grupos.into_iter().collect()
    }

    /// Oldest aggregated stamp, or `None` without totals (coverage floor).
    #[must_use]
    pub fn desde_min(&self) -> Option<f64> {
        #[allow(clippy::cast_precision_loss)]
        let dias = self.dias.keys().map(|c| c.dia as f64 + 1.0);
        let crudos = self.crudos.iter().map(|c| c.ts);
        dias.chain(crudos).reduce(f64::min)
    }
}
