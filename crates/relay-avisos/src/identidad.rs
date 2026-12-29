//! Identity rebuilt from the session registry, in one place (RUST-31).
//!
//! Capacity is rebuilt from the session registry: the registry decides,
//! an environment claim alone never accredits. `desde_sesion` returns the
//! mailbox and session the launcher uses.
//!
//! The registry is generic per mailbox (PO, técnica, dev, … above all):
//! the historic `.pm-sessions.json` name stays only as the file name.
//! `PM-*` entries found in an old registry are inert legacy data — no
//! role resolves them any more — and removing them from a live
//! `<gestion>/inbox/.pm-sessions.json` is a maintenance script with a
//! backup, outside this code and outside the gate (RETIRO-PMS-CODIGO).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::Error;

/// Name of the session registry inside an inbox root. The registry is
/// generic per mailbox; the `pm` in the file name is historic and no new
/// entry is minted for a PM identity (see the module docs).
pub const REGISTRO_SESIONES: &str = ".pm-sessions.json";

/// Registry field carrying the agent token relay minted
/// (`AGENT_RELAY_AGENTE`, IDENTIDAD-AGENTE).
pub const CAMPO_TOKEN: &str = "token";

/// Registry field carrying the ordered provider-id lineage, oldest first.
pub const CAMPO_LINAJE: &str = "sesiones";

/// Session entries by mailbox, as read from the registry file.
#[derive(Debug, Clone, Default)]
pub struct Registro {
    entradas: BTreeMap<String, Entrada>,
}

/// One registry entry: the provider id (current), the agent token and the
/// lineage of provider ids that id went through (`/clear`, rotation,
/// relaunch). Unknown fields are kept verbatim for the next writer.
#[derive(Debug, Clone, Default)]
pub struct Entrada {
    /// Current session id holding the mailbox.
    pub id: String,
    /// The entry is being created: not usable yet.
    pub creando: bool,
    /// Token relay minted for this agent; survives a provider-id change.
    pub token: Option<String>,
    /// Provider ids of this agent, oldest first (current last).
    pub linaje: relay_core::identidad::Linaje,
    resto: Map<String, Value>,
}

impl Entrada {
    fn desde_valor(valor: &Value) -> Self {
        let mut e = Self::default();
        match valor {
            Value::String(s) => e.id = s.trim().to_string(),
            Value::Object(m) => {
                e.resto = m.clone();
                e.id = m
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                e.creando = m.get("creating").and_then(Value::as_bool).unwrap_or(false);
                e.token = m
                    .get(CAMPO_TOKEN)
                    .and_then(Value::as_str)
                    .map(|t| t.trim().to_string())
                    .filter(|t| relay_core::identidad::token_valido(t));
                if let Some(ids) = m.get(CAMPO_LINAJE).and_then(Value::as_array) {
                    e.linaje =
                        relay_core::identidad::Linaje::desde(ids.iter().filter_map(Value::as_str));
                }
            }
            _ => {}
        }
        e.linaje.anotar(&e.id);
        if e.id.is_empty() {
            e.id = e.linaje.actual().unwrap_or_default().to_string();
        }
        e
    }

    fn a_valor(&self) -> Value {
        let mut m = self.resto.clone();
        m.insert("id".to_string(), Value::String(self.id.clone()));
        if self.creando {
            m.insert("creating".to_string(), Value::Bool(true));
        }
        if let Some(t) = &self.token {
            m.insert(CAMPO_TOKEN.to_string(), Value::String(t.clone()));
        }
        if self.linaje.todas().len() > 1 {
            m.insert(
                CAMPO_LINAJE.to_string(),
                serde_json::json!(self.linaje.todas()),
            );
        }
        Value::Object(m)
    }

    /// Provider ids of this agent, oldest first (current last).
    #[must_use]
    pub fn sesiones(&self) -> &[String] {
        self.linaje.todas()
    }

    /// Whether `sesion` is the current id or an ancestor.
    #[must_use]
    pub fn conoce(&self, sesion: &str) -> bool {
        self.linaje.contiene(sesion)
    }

    /// Records `sesion` as successor; false when it was already known.
    pub fn sucesora(&mut self, sesion: &str) -> bool {
        let sesion = sesion.trim();
        // The id it leaves behind is part of the chain even on a hand-built
        // entry that never went through `desde_valor`.
        self.linaje.anotar(&self.id);
        if !self.linaje.anotar(sesion) {
            return false;
        }
        self.id = sesion.to_string();
        true
    }

    /// Binds `token` when the entry has none yet (legacy entry migration).
    pub fn vincular(&mut self, token: &str) -> bool {
        if self.token.is_some() || !relay_core::identidad::token_valido(token) {
            return false;
        }
        self.token = Some(token.trim().to_string());
        true
    }
}

impl Registro {
    /// Reads the registry; a missing file is an empty registry (fail-closed).
    pub fn leer(raiz_inbox: &Path) -> Result<Self, Error> {
        let ruta = raiz_inbox.join(REGISTRO_SESIONES);
        let texto = match std::fs::read_to_string(&ruta) {
            Ok(texto) => texto,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                return Err(Error::Io {
                    path: ruta.display().to_string(),
                    reason: e.to_string(),
                });
            }
        };
        Self::parsear(&texto).map_err(|reason| Error::Json {
            path: ruta.display().to_string(),
            reason,
        })
    }

    fn parsear(texto: &str) -> Result<Self, String> {
        let valor: Value = serde_json::from_str(texto).map_err(|e| e.to_string())?;
        let mut entradas = BTreeMap::new();
        if let Some(mapa) = valor.as_object() {
            for (buzon, entrada) in mapa {
                entradas.insert(buzon.clone(), Entrada::desde_valor(entrada));
            }
        }
        Ok(Self { entradas })
    }

    /// Replaces the registry file atomically, keeping unknown fields.
    pub fn guardar(&self, raiz_inbox: &Path) -> Result<(), Error> {
        let ruta = raiz_inbox.join(REGISTRO_SESIONES);
        let mapa: BTreeMap<&str, Value> = self
            .entradas
            .iter()
            .map(|(b, e)| (b.as_str(), e.a_valor()))
            .collect();
        let mut texto = serde_json::to_string_pretty(&mapa).map_err(|e| Error::Json {
            path: ruta.display().to_string(),
            reason: e.to_string(),
        })?;
        texto.push('\n');
        relay_core::fs::write_atomic(&ruta, texto).map_err(|e| Error::Io {
            path: ruta.display().to_string(),
            reason: e.to_string(),
        })
    }

    /// Looks up the entry holding this mailbox.
    #[must_use]
    pub fn entrada(&self, buzon: &str) -> Option<&Entrada> {
        self.entradas.get(buzon)
    }

    /// Every entry, mailbox order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Entrada)> {
        self.entradas.iter()
    }

    /// The mailbox this token owns, if registered.
    #[must_use]
    pub fn por_token(&self, token: &str) -> Option<(&str, &Entrada)> {
        let token = token.trim();
        if token.is_empty() {
            return None;
        }
        self.entradas
            .iter()
            .find_map(|(b, e)| (e.token.as_deref() == Some(token)).then_some((b.as_str(), e)))
    }

    /// Records a successor id for `buzon`; false when nothing changed.
    pub fn anotar_sucesora(&mut self, buzon: &str, sesion: &str) -> bool {
        self.entradas
            .get_mut(buzon)
            .is_some_and(|e| e.sucesora(sesion))
    }

    /// Binds a token to a legacy `buzon`; false when it already has one.
    pub fn vincular_token(&mut self, buzon: &str, token: &str) -> bool {
        self.entradas
            .get_mut(buzon)
            .is_some_and(|e| e.vincular(token))
    }
}

/// Sets the token on a registry entry `Value` (any writer's shape).
pub fn poner_token(entrada: &mut Value, token: &str) {
    if !relay_core::identidad::token_valido(token) {
        return;
    }
    if let Value::Object(m) = entrada {
        if m.get(CAMPO_TOKEN)
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            m.insert(
                CAMPO_TOKEN.to_string(),
                Value::String(token.trim().to_string()),
            );
        }
    }
}

/// Records `sesion` as the successor in a registry entry `Value`.
pub fn poner_sucesora(entrada: &mut Value, sesion: &str) {
    let sesion = sesion.trim();
    if sesion.is_empty() {
        return;
    }
    let Value::Object(m) = entrada else { return };
    let mut linaje = relay_core::identidad::Linaje::desde(
        m.get(CAMPO_LINAJE)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str))
            .into_iter()
            .flatten()
            .map(str::to_string)
            .chain(m.get("id").and_then(Value::as_str).map(str::to_string)),
    );
    if linaje.anotar(sesion) || linaje.actual() != Some(sesion) {
        m.insert("id".to_string(), Value::String(sesion.to_string()));
        m.insert(CAMPO_LINAJE.to_string(), serde_json::json!(linaje.todas()));
    }
}

/// What the registry says about a session: it owns the mailbox, another
/// session holds it, or it is unknown here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolucion {
    /// The session owns this mailbox right now.
    Vigente { buzon: String, sesion: String },
    /// Another session holds the claimed mailbox.
    Relevada { buzon: String, vigente: String },
    /// Unknown session: fail-closed, no capacity.
    Ajena,
}

/// Rebuilds identity from the registry: the registry decides.
///
/// `reclamos` are the normalized mailbox claims (environment, title) already
/// filtered to managed mailboxes by the caller. The first claim with a live
/// registry entry wins; an entry being created never counts.
#[must_use]
pub fn desde_sesion(sesion: &str, reclamos: &[String], registro: &Registro) -> Resolucion {
    let sesion = sesion.trim();
    if sesion.is_empty() {
        return Resolucion::Ajena;
    }
    for (buzon, entrada) in &registro.entradas {
        if !entrada.creando && entrada.id == sesion {
            return Resolucion::Vigente {
                buzon: buzon.clone(),
                sesion: sesion.to_string(),
            };
        }
    }
    for buzon in reclamos {
        let Some(entrada) = registro.entrada(buzon) else {
            continue;
        };
        if entrada.creando || entrada.id.is_empty() {
            continue;
        }
        if entrada.id == sesion {
            return Resolucion::Vigente {
                buzon: buzon.clone(),
                sesion: sesion.to_string(),
            };
        }
        return Resolucion::Relevada {
            buzon: buzon.clone(),
            vigente: entrada.id.clone(),
        };
    }
    Resolucion::Ajena
}

/// A provider id worth recording: hooks default to `unknown` when the
/// payload carries none, and that is not a session.
fn id_util(sesion: &str) -> bool {
    let s = sesion.trim();
    !s.is_empty() && s != "unknown"
}

/// What the resolution proved and the registry should record: a new
/// provider id for a token's lineage, or the token of a legacy entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anotacion {
    /// A successor id joined the lineage of `buzon`.
    Sucesora { buzon: String, sesion: String },
    /// A legacy entry matched by id: bind `token` to it.
    Vincular { buzon: String, token: String },
}

/// Identity by token first: the token is the agent, the provider id an
/// attribute (IDENTIDAD-AGENTE).
///
/// With a token, the entry owning it is the agent's mailbox whatever the
/// provider id is (a `/clear` id is recorded as a successor). A mailbox
/// held by another token is never adopted: it reads `Relevada` (or `Ajena`
/// when nothing claims it). A legacy entry without a token still resolves by
/// id, and the caller binds the token to it. Without a token this is
/// exactly [`desde_sesion`].
#[must_use]
pub fn resolver(
    sesion: &str,
    token: Option<&str>,
    reclamos: &[String],
    registro: &Registro,
) -> (Resolucion, Option<Anotacion>) {
    let sesion = sesion.trim();
    let Some(token) = token
        .map(str::trim)
        .filter(|t| relay_core::identidad::token_valido(t))
    else {
        return (desde_sesion(sesion, reclamos, registro), None);
    };
    // The token's own entry decides, before any claim or id.
    if let Some((buzon, entrada)) = registro.por_token(token) {
        if !entrada.creando {
            let anot = (id_util(sesion) && !entrada.conoce(sesion)).then(|| Anotacion::Sucesora {
                buzon: buzon.to_string(),
                sesion: sesion.to_string(),
            });
            return (
                Resolucion::Vigente {
                    buzon: buzon.to_string(),
                    sesion: sesion.to_string(),
                },
                anot,
            );
        }
    }
    // A registry id hit wins over claims, but a foreign token never adopts.
    for (buzon, entrada) in registro.iter() {
        if entrada.creando || entrada.id != sesion || sesion.is_empty() {
            continue;
        }
        match entrada.token.as_deref() {
            Some(_) => continue,
            None => {
                return (
                    Resolucion::Vigente {
                        buzon: buzon.clone(),
                        sesion: sesion.to_string(),
                    },
                    Some(Anotacion::Vincular {
                        buzon: buzon.clone(),
                        token: token.to_string(),
                    }),
                );
            }
        }
    }
    for buzon in reclamos {
        let Some(entrada) = registro.entrada(buzon) else {
            continue;
        };
        if entrada.creando || entrada.id.is_empty() {
            continue;
        }
        if entrada.token.as_deref() == Some(token) {
            return (
                Resolucion::Vigente {
                    buzon: buzon.clone(),
                    sesion: sesion.to_string(),
                },
                None,
            );
        }
        return (
            Resolucion::Relevada {
                buzon: buzon.clone(),
                vigente: entrada.id.clone(),
            },
            None,
        );
    }
    (Resolucion::Ajena, None)
}

/// Records an [`Anotacion`] in `registro`; `true` when the file changed.
pub fn anotar(registro: &mut Registro, anotacion: Option<&Anotacion>) -> bool {
    match anotacion {
        Some(Anotacion::Sucesora { buzon, sesion }) => registro.anotar_sucesora(buzon, sesion),
        Some(Anotacion::Vincular { buzon, token }) => registro.vincular_token(buzon, token),
        None => false,
    }
}

/// Resolves with the token and persists what it proved (lineage or token
/// binding), under the registry lock. The read path of the guard and of
/// `relay quien` at session start.
pub fn resolver_y_anotar(
    raiz_inbox: &Path,
    sesion: &str,
    token: Option<&str>,
    reclamos: &[String],
) -> Result<Resolucion, Error> {
    let _candado =
        relay_core::fs::lock_path(&raiz_inbox.join(".pm-sessions.lock")).map_err(|e| {
            Error::Io {
                path: raiz_inbox.join(".pm-sessions.lock").display().to_string(),
                reason: e.to_string(),
            }
        })?;
    let mut registro = Registro::leer(raiz_inbox)?;
    let (resolucion, anotacion) = resolver(sesion, token, reclamos, &registro);
    if anotar(&mut registro, anotacion.as_ref()) {
        registro.guardar(raiz_inbox)?;
    }
    Ok(resolucion)
}

/// Outcome of [`asignar_buzon`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asignacion {
    /// The mailbox belongs to the requesting session now.
    Asignada { buzon: String },
    /// Another session holds the mailbox; nothing was written.
    Ocupada { buzon: String, vigente: String },
}

/// Assigns `buzon` to `sesion` in the registry, under its lock, with the
/// caller's agent `token` and recognized `harness` (DESPIERTA-SESION-REGISTRADA):
/// the explicit `relay registrar --rol <rol>` path, so a newly registered
/// supervisor session is the one `despertar`/`borde` wake and sign for.
///
/// A free mailbox is taken. The same session, or the same token under a new
/// provider id, keeps the entry: its lineage, `proceso` and unknown fields
/// survive, and the new id joins the lineage. A mailbox held by another
/// session is never taken silently: [`Asignacion::Ocupada`] names the current
/// id and nothing is written, unless `reemplazar` is exactly that id, which
/// hands the mailbox over as a fresh entry under the new session.
pub fn asignar_buzon(
    raiz_inbox: &Path,
    buzon: &str,
    sesion: &str,
    token: Option<&str>,
    harness: &str,
    reemplazar: Option<&str>,
) -> Result<Asignacion, Error> {
    let buzon = plain(buzon.trim());
    let sesion = sesion.trim();
    let harness = harness.trim();
    if buzon.is_empty() || !id_util(sesion) || harness.is_empty() || harness == "unknown" {
        return Err(Error::Desconocido(format!(
            "asignar el buzón {buzon:?}: sesión o harness no reconocibles"
        )));
    }
    let token = token
        .map(str::trim)
        .filter(|t| relay_core::identidad::token_valido(t));
    let _candado =
        relay_core::fs::lock_path(&raiz_inbox.join(".pm-sessions.lock")).map_err(|e| {
            Error::Io {
                path: raiz_inbox.join(".pm-sessions.lock").display().to_string(),
                reason: e.to_string(),
            }
        })?;
    let mut registro = Registro::leer(raiz_inbox)?;
    let vigente = registro
        .entrada(&buzon)
        .filter(|e| !e.id.is_empty())
        .map(|e| (e.id.clone(), e.token.clone()));
    match vigente {
        None => {
            let mut nueva = Entrada {
                id: sesion.to_string(),
                token: token.map(str::to_string),
                ..Entrada::default()
            };
            nueva.linaje.anotar(sesion);
            nueva
                .resto
                .insert("harness".to_string(), Value::String(harness.to_string()));
            registro.entradas.insert(buzon.clone(), nueva);
            registro.guardar(raiz_inbox)?;
            Ok(Asignacion::Asignada { buzon })
        }
        Some((id_actual, token_actual)) => {
            let mismo_token = token.is_some() && token_actual.as_deref() == token;
            let misma_sesion = id_actual == sesion;
            if mismo_token || misma_sesion {
                let entrada = registro.entradas.entry(buzon.clone()).or_default();
                let mut cambio = entrada.sucesora(sesion);
                if entrada.creando {
                    entrada.creando = false;
                    cambio = true;
                }
                if entrada.resto.remove("creating").is_some() {
                    cambio = true;
                }
                if let Some(t) = token {
                    if entrada.token.as_deref() != Some(t) {
                        entrada.token = Some(t.to_string());
                        cambio = true;
                    }
                }
                // The caller's harness wins: the same agent may come back
                // under another one, and a stale value refuses its signature.
                if entrada.resto.get("harness").and_then(Value::as_str) != Some(harness) {
                    entrada
                        .resto
                        .insert("harness".to_string(), Value::String(harness.to_string()));
                    cambio = true;
                }
                if cambio {
                    registro.guardar(raiz_inbox)?;
                }
                Ok(Asignacion::Asignada { buzon })
            } else if reemplazar.is_some_and(|r| r.trim() == id_actual) {
                let mut nueva = Entrada {
                    id: sesion.to_string(),
                    token: token.map(str::to_string),
                    ..Entrada::default()
                };
                nueva.linaje.anotar(sesion);
                nueva
                    .resto
                    .insert("harness".to_string(), Value::String(harness.to_string()));
                registro.entradas.insert(buzon.clone(), nueva);
                registro.guardar(raiz_inbox)?;
                Ok(Asignacion::Asignada { buzon })
            } else {
                Ok(Asignacion::Ocupada {
                    buzon,
                    vigente: id_actual,
                })
            }
        }
    }
}

/// `PM-auditoría` and `PM-auditoria` are the same mailbox: prompts bring
/// accents, files do not.
#[must_use]
pub fn plain(nombre: &str) -> String {
    let mut fuera = String::with_capacity(nombre.len());
    for c in nombre.chars() {
        if ('\u{300}'..='\u{36f}').contains(&c) {
            continue;
        }
        match precompuesta(c) {
            Some(base) => fuera.push_str(base),
            None => fuera.push(c),
        }
    }
    fuera
}

/// ASCII base of a precomposed Latin character, if any.
fn precompuesta(c: char) -> Option<&'static str> {
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => Some("a"),
        'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' | 'Ā' | 'Ă' | 'Ą' => Some("A"),
        'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => Some("e"),
        'É' | 'È' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => Some("E"),
        'í' | 'ì' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => Some("i"),
        'Í' | 'Ì' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => Some("I"),
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' | 'ŏ' | 'ő' => Some("o"),
        'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' => Some("O"),
        'ú' | 'ù' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => Some("u"),
        'Ú' | 'Ù' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => Some("U"),
        'ñ' => Some("n"),
        'Ñ' => Some("N"),
        'ý' | 'ÿ' => Some("y"),
        'Ý' | 'Ÿ' => Some("Y"),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => Some("c"),
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => Some("C"),
        'ß' => Some("ss"),
        'æ' => Some("ae"),
        'Æ' => Some("AE"),
        'œ' => Some("oe"),
        'Œ' => Some("OE"),
        _ => None,
    }
}

/// Explicit identity in the first prompt: `TO: <mailbox>` or `Eres PO`.
/// A PM identity is never minted from a prompt (RETIRO-PMS-CODIGO).
#[must_use]
pub fn destinatario_de(prompt: &str) -> Option<String> {
    let recorte = prompt.trim_start_matches(|c: char| c.is_whitespace() || "\"'".contains(c));
    if let Some(resto) = recorte.strip_prefix("TO:") {
        let ficha = resto.trim_start();
        let fin = ficha
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
            .unwrap_or(ficha.len());
        if fin > 0 {
            return Some(plain(&ficha[..fin]));
        }
        return None;
    }
    let mut resto = quita_prefijo_insensible(recorte, "eres")?;
    resto = resto
        .strip_prefix(|c: char| c.is_whitespace())
        .map(str::trim_start)?;
    resto = quita_prefijo_insensible(resto, "el ")
        .or_else(|| quita_prefijo_insensible(resto, "la "))
        .unwrap_or(resto);
    if let Some(cola) = resto.strip_prefix("Director-") {
        let fin = cola
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
            .unwrap_or(cola.len());
        if fin > 0 {
            return Some(plain(&format!("Director-{}", &cola[..fin])));
        }
        return None;
    }
    if let Some(cola) = resto.strip_prefix("PO") {
        if termina(cola.chars().next()) {
            return Some("PO".to_string());
        }
    }
    if let Some(cola) = resto.strip_prefix("po") {
        if termina(cola.chars().next()) {
            return Some("PO".to_string());
        }
    }
    None
}

/// Strips an ASCII prefix ignoring case, without touching byte offsets.
fn quita_prefijo_insensible<'a>(texto: &'a str, prefijo: &str) -> Option<&'a str> {
    if texto.len() >= prefijo.len() && texto[..prefijo.len()].eq_ignore_ascii_case(prefijo) {
        Some(&texto[prefijo.len()..])
    } else {
        None
    }
}

fn termina(siguiente: Option<char>) -> bool {
    siguiente.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod pruebas {
    use super::*;

    fn registro(pares: &[(&str, &str, bool)]) -> Registro {
        let mut entradas = BTreeMap::new();
        for (buzon, id, creando) in pares {
            entradas.insert(
                (*buzon).to_string(),
                Entrada {
                    id: (*id).to_string(),
                    creando: *creando,
                    ..Entrada::default()
                },
            );
        }
        Registro { entradas }
    }

    fn con_token(mut reg: Registro, buzon: &str, token: &str) -> Registro {
        reg.vincular_token(buzon, token);
        reg
    }

    /// Family E seeds from MAQUINA-ESTADOS §1, one case each.
    #[test]
    fn semillas_familia_e() {
        // REGISTRO-RECHAZO-REPARA: an entry being created never counts.
        let reg = registro(&[("PM-x", "ses_1", true)]);
        assert_eq!(desde_sesion("ses_1", &[], &reg), Resolucion::Ajena);
        // REGISTRO-ROL-Y-BUZON: the registry maps the mailbox to its session.
        let reg = registro(&[("PM-x", "ses_1", false)]);
        assert_eq!(
            desde_sesion("ses_1", &[], &reg),
            Resolucion::Vigente {
                buzon: "PM-x".to_string(),
                sesion: "ses_1".to_string(),
            }
        );
        // REGISTRAR-SESION-TEXTO: the session id in text is what matches.
        let reg = registro(&[("PM-x", "  ses_1  ".trim(), false)]);
        assert!(matches!(
            desde_sesion("ses_1", &[], &reg),
            Resolucion::Vigente { .. }
        ));
        // IDENTIDAD-NO-SE-HEREDA: an env claim alone never accredits.
        let reg = registro(&[("PM-x", "ses_otra", false)]);
        assert_eq!(
            desde_sesion("ses_1", &["PM-x".to_string()], &reg),
            Resolucion::Relevada {
                buzon: "PM-x".to_string(),
                vigente: "ses_otra".to_string(),
            }
        );
        // BUZON-RELAY-SESION: the registry hit wins over any claim.
        let reg = registro(&[("PM-x", "ses_1", false), ("PO", "ses_2", false)]);
        assert_eq!(
            desde_sesion("ses_1", &["PO".to_string()], &reg),
            Resolucion::Vigente {
                buzon: "PM-x".to_string(),
                sesion: "ses_1".to_string(),
            }
        );
        // PANEL-SIN-REGISTRO: no registry means no identity (fail-closed).
        assert_eq!(
            desde_sesion("ses_1", &["PM-x".to_string()], &Registro::default()),
            Resolucion::Ajena
        );
        // ANCLA-RELAY-PUENTE: a live resolution carries mailbox and session.
        let res = desde_sesion("ses_1", &[], &registro(&[("PM-x", "ses_1", false)]));
        assert!(matches!(res, Resolucion::Vigente { .. }));
        assert_eq!(
            desde_sesion("", &["PM-x".to_string()], &reg),
            Resolucion::Ajena
        );
    }

    /// IDENTIDAD-AGENTE (a): the same token after `/clear` stays current and
    /// the new provider id joins the lineage without touching the file.
    #[test]
    fn token_sobrevive_al_cambio_de_id() {
        let reg = con_token(registro(&[("PM-x", "ses_1", false)]), "PM-x", "tok-1");
        let (res, anot) = resolver("ses_2", Some("tok-1"), &[], &reg);
        assert_eq!(
            res,
            Resolucion::Vigente {
                buzon: "PM-x".to_string(),
                sesion: "ses_2".to_string(),
            }
        );
        assert_eq!(
            anot,
            Some(Anotacion::Sucesora {
                buzon: "PM-x".to_string(),
                sesion: "ses_2".to_string(),
            })
        );
        // Ya anotada: nada que escribir.
        let mut reg = reg;
        assert!(anotar(&mut reg, anot.as_ref()));
        let (_, otra) = resolver("ses_2", Some("tok-1"), &[], &reg);
        assert_eq!(otra, None);
        let entrada = reg.entrada("PM-x").expect("entrada");
        assert_eq!(
            entrada.sesiones(),
            ["ses_1".to_string(), "ses_2".to_string()]
        );
        assert_eq!(entrada.id, "ses_2");
    }

    /// IDENTIDAD-AGENTE (c): a token that is not the mailbox's never adopts it.
    #[test]
    fn token_ajeno_no_adopta_un_buzon() {
        let reg = con_token(registro(&[("PM-x", "ses_1", false)]), "PM-x", "tok-1");
        let (res, anot) = resolver("ses_1", Some("tok-2"), &["PM-x".to_string()], &reg);
        assert_eq!(
            res,
            Resolucion::Relevada {
                buzon: "PM-x".to_string(),
                vigente: "ses_1".to_string(),
            }
        );
        assert_eq!(anot, None);
        // Ni siquiera con el id exacto del registro.
        let (res, _) = resolver("ses_1", Some("tok-2"), &[], &reg);
        assert_eq!(res, Resolucion::Ajena);
    }

    /// A legacy entry without a token still resolves by id and gets bound.
    #[test]
    fn entrada_legada_se_vuelve_a_vincular() {
        let reg = registro(&[("PM-x", "ses_1", false)]);
        let (res, anot) = resolver("ses_1", Some("tok-1"), &[], &reg);
        assert!(matches!(res, Resolucion::Vigente { .. }));
        assert_eq!(
            anot,
            Some(Anotacion::Vincular {
                buzon: "PM-x".to_string(),
                token: "tok-1".to_string(),
            })
        );
    }

    /// Sin token, el camino actual no cambia.
    #[test]
    fn sin_token_es_el_camino_actual() {
        let reg = registro(&[("PM-x", "ses_otra", false)]);
        assert_eq!(
            resolver("ses_1", None, &["PM-x".to_string()], &reg),
            (
                Resolucion::Relevada {
                    buzon: "PM-x".to_string(),
                    vigente: "ses_otra".to_string(),
                },
                None
            )
        );
    }

    /// The file keeps unknown fields and the lineage survives a re-read.
    #[test]
    fn guardar_conserva_campos_y_linaje() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(REGISTRO_SESIONES),
            r#"{"PM-x": {"id": "ses_1", "harness": "opencode", "token": "tok-1",
                 "creating": false}, "PO": "ses_po"}"#,
        )
        .expect("write");
        let res =
            resolver_y_anotar(dir.path(), "ses_2", Some("tok-1"), &[]).expect("resuelve y anota");
        assert!(matches!(res, Resolucion::Vigente { .. }));
        let texto = std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read");
        let valor: Value = serde_json::from_str(&texto).expect("json");
        assert_eq!(valor["PM-x"]["harness"], "opencode");
        assert_eq!(valor["PM-x"]["id"], "ses_2");
        assert_eq!(valor["PM-x"]["token"], "tok-1");
        assert_eq!(
            valor["PM-x"]["sesiones"],
            serde_json::json!(["ses_1", "ses_2"])
        );
        // La entrada sin token no se toca.
        assert_eq!(valor["PO"]["id"], "ses_po");
        let reg = Registro::leer(dir.path()).expect("relee");
        assert!(reg.entrada("PM-x").expect("PM-x").conoce("ses_1"));
    }

    #[test]
    fn poner_en_value_legado() {
        let mut v = serde_json::json!({"id": "ses_1", "harness": "claude"});
        poner_token(&mut v, "tok-1");
        poner_sucesora(&mut v, "ses_2");
        assert_eq!(v["token"], "tok-1");
        assert_eq!(v["id"], "ses_2");
        assert_eq!(v["sesiones"], serde_json::json!(["ses_1", "ses_2"]));
        assert_eq!(v["harness"], "claude");
    }

    /// DESPIERTA-SESION-REGISTRADA 1-2: a free mailbox is taken with token
    /// and harness; repeating the same session writes nothing.
    #[test]
    fn asignar_buzon_libre_toma_el_buzon_y_repetir_no_cambia_el_archivo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let asignacion = asignar_buzon(dir.path(), "PO", "ses_1", Some("tok-1"), "opencode", None)
            .expect("asigna");
        assert_eq!(
            asignacion,
            Asignacion::Asignada {
                buzon: "PO".to_string()
            }
        );
        let reg = Registro::leer(dir.path()).expect("relee");
        let entrada = reg.entrada("PO").expect("entrada PO");
        assert_eq!(entrada.id, "ses_1");
        assert_eq!(entrada.token.as_deref(), Some("tok-1"));
        let texto = std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read");
        let valor: Value = serde_json::from_str(&texto).expect("json");
        assert_eq!(valor["PO"]["harness"], "opencode");
        // Repetir: el archivo queda byte a byte igual.
        let otra = asignar_buzon(dir.path(), "PO", "ses_1", Some("tok-1"), "opencode", None)
            .expect("reasigna");
        assert!(matches!(otra, Asignacion::Asignada { .. }));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read"),
            texto
        );
    }

    /// DESPIERTA-SESION-REGISTRADA 2: the same token under a new provider id
    /// keeps the entry, its lineage and `proceso`.
    #[test]
    fn asignar_buzon_con_el_mismo_token_conserva_la_entrada() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(REGISTRO_SESIONES),
            r#"{"PO": {"id": "ses_1", "harness": "opencode", "token": "tok-1",
                 "proceso": {"pid": 4242, "inicio": "x"}}}"#,
        )
        .expect("write");
        let asignacion = asignar_buzon(dir.path(), "PO", "ses_2", Some("tok-1"), "opencode", None)
            .expect("asigna");
        assert!(matches!(asignacion, Asignacion::Asignada { .. }));
        let texto = std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read");
        let valor: Value = serde_json::from_str(&texto).expect("json");
        assert_eq!(valor["PO"]["id"], "ses_2");
        assert_eq!(valor["PO"]["token"], "tok-1");
        assert_eq!(
            valor["PO"]["sesiones"],
            serde_json::json!(["ses_1", "ses_2"])
        );
        assert_eq!(valor["PO"]["proceso"]["pid"], 4242);
    }

    /// A session that took over a card from another harness repairs it by
    /// registering again: the signer matches harness and id together.
    #[test]
    fn asignar_buzon_actualiza_el_harness_de_la_ficha() {
        for (sesion, token) in [("ses_1", None), ("ses_2", Some("tok-1"))] {
            let dir = tempfile::tempdir().expect("tempdir");
            std::fs::write(
                dir.path().join(REGISTRO_SESIONES),
                r#"{"PO": {"id": "ses_1", "harness": "claude", "token": "tok-1"}}"#,
            )
            .expect("write");
            asignar_buzon(dir.path(), "PO", sesion, token, "opencode", None).expect("asigna");
            let texto = std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read");
            let valor: Value = serde_json::from_str(&texto).expect("json");
            assert_eq!(valor["PO"]["id"], sesion);
            assert_eq!(valor["PO"]["harness"], "opencode");
            assert_eq!(valor["PO"]["token"], "tok-1");
        }
    }

    /// DESPIERTA-SESION-REGISTRADA 3: another session holding the mailbox
    /// blocks the assignment without writing; only `--reemplazar <id actual>`
    /// hands it over, and a wrong id does not.
    #[test]
    fn asignar_buzon_ocupado_no_escribe_y_solo_reemplaza_con_el_id_actual() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(REGISTRO_SESIONES),
            r#"{"PO": {"id": "ses_1", "harness": "opencode", "token": "tok-1"}}"#,
        )
        .expect("write");
        let antes = std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read");
        let ocupada = asignar_buzon(dir.path(), "PO", "ses_2", Some("tok-2"), "opencode", None)
            .expect("resuelve");
        assert_eq!(
            ocupada,
            Asignacion::Ocupada {
                buzon: "PO".to_string(),
                vigente: "ses_1".to_string()
            }
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read"),
            antes
        );
        // Un id de reemplazo que no es el actual tampoco entra.
        let ocupada = asignar_buzon(
            dir.path(),
            "PO",
            "ses_2",
            Some("tok-2"),
            "opencode",
            Some("ses_otra"),
        )
        .expect("resuelve");
        assert!(matches!(ocupada, Asignacion::Ocupada { .. }));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read"),
            antes
        );
        // El id actual sí: la entrada pasa a la sesión nueva con su token.
        let asignada = asignar_buzon(
            dir.path(),
            "PO",
            "ses_2",
            Some("tok-2"),
            "opencode",
            Some("ses_1"),
        )
        .expect("asigna");
        assert!(matches!(asignada, Asignacion::Asignada { .. }));
        let reg = Registro::leer(dir.path()).expect("relee");
        let entrada = reg.entrada("PO").expect("entrada PO");
        assert_eq!(entrada.id, "ses_2");
        assert_eq!(entrada.token.as_deref(), Some("tok-2"));
    }

    /// Una entrada legada en texto plano (`"PO": "ses_1"`): la misma sesión
    /// la conserva y le vincula token y harness; otra sesión no la toma sin
    /// el id actual. Una entrada `creating` de otra sesión tampoco se toma,
    /// pero `--reemplazar <su id>` la entrega como entrada usable.
    #[test]
    fn asignar_buzon_entrada_legada_y_creando() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(REGISTRO_SESIONES),
            r#"{"PO": "ses_1", "TEC": {"id": "ses_x", "harness": "claude", "creating": true}}"#,
        )
        .expect("write");
        let ocupada = asignar_buzon(dir.path(), "PO", "ses_2", Some("tok-2"), "opencode", None)
            .expect("resuelve");
        assert!(matches!(ocupada, Asignacion::Ocupada { .. }));
        let asignada = asignar_buzon(dir.path(), "PO", "ses_1", Some("tok-1"), "opencode", None)
            .expect("asigna");
        assert!(matches!(asignada, Asignacion::Asignada { .. }));
        let reg = Registro::leer(dir.path()).expect("relee");
        let entrada = reg.entrada("PO").expect("entrada PO");
        assert_eq!(entrada.id, "ses_1");
        assert_eq!(entrada.token.as_deref(), Some("tok-1"));
        let ocupada =
            asignar_buzon(dir.path(), "TEC", "ses_2", None, "opencode", None).expect("resuelve");
        assert_eq!(
            ocupada,
            Asignacion::Ocupada {
                buzon: "TEC".to_string(),
                vigente: "ses_x".to_string()
            }
        );
        let asignada = asignar_buzon(dir.path(), "TEC", "ses_2", None, "opencode", Some("ses_x"))
            .expect("asigna");
        assert!(matches!(asignada, Asignacion::Asignada { .. }));
        let reg = Registro::leer(dir.path()).expect("relee");
        assert!(!reg.entrada("TEC").expect("entrada TEC").creando);
    }

    /// Ronda 2: una entrada `creating` de la propia sesión queda utilizable
    /// al asignarla en la misma rama: `creando=false` y sin la clave
    /// `creating` en el archivo.
    #[test]
    fn asignar_buzon_creando_de_la_propia_sesion_queda_utilizable() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(REGISTRO_SESIONES),
            r#"{"PO": {"id": "ses_1", "harness": "opencode", "token": "tok-1", "creating": true}}"#,
        )
        .expect("write");
        let asignada = asignar_buzon(dir.path(), "PO", "ses_1", Some("tok-1"), "opencode", None)
            .expect("asigna");
        assert!(matches!(asignada, Asignacion::Asignada { .. }));
        let reg = Registro::leer(dir.path()).expect("relee");
        let entrada = reg.entrada("PO").expect("entrada PO");
        assert!(!entrada.creando);
        let texto = std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read");
        let valor: Value = serde_json::from_str(&texto).expect("json");
        assert!(valor["PO"].get("creating").is_none(), "{texto}");
        // La misma rama por mismo token con id nuevo también la limpia.
        std::fs::write(
            dir.path().join(REGISTRO_SESIONES),
            r#"{"TEC": {"id": "ses_x", "harness": "opencode", "token": "tok-9", "creating": true}}"#,
        )
        .expect("write");
        let asignada = asignar_buzon(dir.path(), "TEC", "ses_2", Some("tok-9"), "opencode", None)
            .expect("asigna");
        assert!(matches!(asignada, Asignacion::Asignada { .. }));
        let texto = std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read");
        let valor: Value = serde_json::from_str(&texto).expect("json");
        assert_eq!(valor["TEC"]["id"], "ses_2");
        assert!(valor["TEC"].get("creating").is_none(), "{texto}");
    }

    /// Ronda 2: el mismo id de sesión es siempre la misma sesión, aunque
    /// traiga otro token: conserva entrada, linaje y `proceso`, guarda el
    /// token nuevo y no pide `--reemplazar` con su propio id.
    #[test]
    fn asignar_buzon_mismo_id_con_otro_token_conserva_linaje_y_proceso() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(REGISTRO_SESIONES),
            r#"{"PO": {"id": "ses_1", "harness": "opencode", "token": "tok-1",
                 "sesiones": ["ses_0", "ses_1"], "proceso": {"pid": 4242, "inicio": "x"}}}"#,
        )
        .expect("write");
        let asignada = asignar_buzon(dir.path(), "PO", "ses_1", Some("tok-2"), "opencode", None)
            .expect("asigna");
        assert!(matches!(asignada, Asignacion::Asignada { .. }));
        let reg = Registro::leer(dir.path()).expect("relee");
        let entrada = reg.entrada("PO").expect("entrada PO");
        assert_eq!(entrada.id, "ses_1");
        assert_eq!(entrada.token.as_deref(), Some("tok-2"));
        assert_eq!(
            entrada.sesiones(),
            ["ses_0".to_string(), "ses_1".to_string()]
        );
        let texto = std::fs::read_to_string(dir.path().join(REGISTRO_SESIONES)).expect("read");
        let valor: Value = serde_json::from_str(&texto).expect("json");
        assert_eq!(valor["PO"]["token"], "tok-2");
        assert_eq!(valor["PO"]["proceso"]["pid"], 4242);
        assert_eq!(
            valor["PO"]["sesiones"],
            serde_json::json!(["ses_0", "ses_1"])
        );
        // Sin token entrante, el token vigente se conserva.
        let asignada =
            asignar_buzon(dir.path(), "PO", "ses_1", None, "opencode", None).expect("asigna");
        assert!(matches!(asignada, Asignacion::Asignada { .. }));
        let reg = Registro::leer(dir.path()).expect("relee");
        assert_eq!(
            reg.entrada("PO").expect("entrada PO").token.as_deref(),
            Some("tok-2")
        );
    }

    #[test]
    fn plain_quita_tildes() {
        assert_eq!(plain("PM-auditoría"), "PM-auditoria");
        assert_eq!(plain("al-dueño"), "al-dueno");
        assert_eq!(plain("decisión"), "decision");
    }

    #[test]
    fn destinatario_del_primer_prompt() {
        assert_eq!(destinatario_de("TO: PO haz esto"), Some("PO".to_string()));
        // Candado RETIRO-PMS-CODIGO: `Eres PM-<línea>` no longer mints a
        // PM identity; the supervisor prompt is `Eres PO`.
        assert_eq!(destinatario_de("Eres PM-ui"), None);
        assert_eq!(destinatario_de("Eres PO"), Some("PO".to_string()));
        assert_eq!(destinatario_de("hola"), None);
    }
}
