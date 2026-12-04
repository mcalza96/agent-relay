//! Identity rebuilt from the session registry, in one place (RUST-31).
//!
//! While the launcher is Python, capacity is rebuilt from the session
//! registry: the registry decides, an environment claim alone never
//! accredits. `desde_sesion` returns the mailbox and session so the launcher
//! (or its bridge) can emit the [`Capacidad`]; the port fallback for harness
//! transcripts stays in the Python harness layer.

use std::collections::HashMap;
use std::path::Path;

use relay_core::Capacidad;
use serde_json::Value;

use crate::Error;

/// Name of the session registry inside an inbox root.
pub const REGISTRO_SESIONES: &str = ".pm-sessions.json";

/// Session entries by mailbox, as read from the registry file.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Registro {
    entradas: HashMap<String, Entrada>,
}

/// One registry entry.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Entrada {
    /// Session id holding the mailbox.
    pub id: String,
    /// The entry is being created: not usable yet.
    pub creando: bool,
}

impl Registro {
    /// Builds a registry from mailbox entries (bridge payloads).
    #[must_use]
    pub fn desde_mapa(entries: HashMap<String, Entrada>) -> Self {
        Self { entradas: entries }
    }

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
        let mut entradas = HashMap::new();
        if let Some(mapa) = valor.as_object() {
            for (buzon, entrada) in mapa {
                let id = entrada
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let creando = entrada
                    .get("creating")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                entradas.insert(buzon.clone(), Entrada { id, creando });
            }
        }
        Ok(Self { entradas })
    }

    /// Looks up the entry holding this mailbox.
    #[must_use]
    pub fn entrada(&self, buzon: &str) -> Option<&Entrada> {
        self.entradas.get(buzon)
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

/// Explicit identity in the first prompt: `TO: <mailbox>` or `Eres PM-<line>`.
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
    for prefijo in ["PM-", "Director-"] {
        if let Some(cola) = resto.strip_prefix(prefijo) {
            let fin = cola
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
                .unwrap_or(cola.len());
            if fin > 0 {
                return Some(plain(&format!("{prefijo}{}", &cola[..fin])));
            }
            return None;
        }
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

/// Builds the capacity the launcher hands out; only from a live resolution.
#[must_use]
pub fn capacidad_de(resolucion: &Resolucion, rol: relay_core::Rol) -> Option<Capacidad> {
    match resolucion {
        Resolucion::Vigente { buzon, sesion } => Some(Capacidad::nueva(
            rol,
            relay_core::Alcance::Buzon(buzon.parse().ok()?),
            sesion.parse().ok()?,
        )),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod pruebas {
    use super::*;

    fn registro(pares: &[(&str, &str, bool)]) -> Registro {
        let mut entradas = HashMap::new();
        for (buzon, id, creando) in pares {
            entradas.insert(
                (*buzon).to_string(),
                Entrada {
                    id: (*id).to_string(),
                    creando: *creando,
                },
            );
        }
        Registro { entradas }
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

    #[test]
    fn plain_quita_tildes() {
        assert_eq!(plain("PM-auditoría"), "PM-auditoria");
        assert_eq!(plain("al-dueño"), "al-dueno");
        assert_eq!(plain("decisión"), "decision");
    }

    #[test]
    fn destinatario_del_primer_prompt() {
        assert_eq!(
            destinatario_de("TO: PM-x haz esto"),
            Some("PM-x".to_string())
        );
        assert_eq!(destinatario_de("Eres PM-ui"), Some("PM-ui".to_string()));
        assert_eq!(destinatario_de("hola"), None);
    }
}
