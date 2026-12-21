//! `ruteo.enviar` for system senders (RUST-66 B): the one entry that resolves
//! the class, marks it and groups the notices of one fact
//! (UN-MENSAJE-POR-HECHO, UN-AVISO-POR-ESTADO).
//!
//! Its dedup is the mailbox key store (`buzon_claves`), the same one the
//! outbox delivery writes through: a notice about `(objeto, head)` sends
//! under the event `aviso:<fact>:<objeto>@<head>#<mark>`, so the send
//! itself records where it went and no side file keeps a second record
//! (AVISOS-RESULTADO-A-EVENTO retired `.hechos.jsonl`).
//!
//! Who reads the recipients is the caller's ([`Entorno::destinos`]): the
//! `firma` class needs the signing policy, which lives above this crate.

use crate::ruteo::{self, Modo};
use relay_notify::mailbox::{Mailbox, SendRequest};
use std::path::Path;

/// One notice. `objeto` and `head` together key it; `hecho` groups emitters.
#[derive(Debug, Clone, Default)]
pub struct Envio<'a> {
    pub clase: &'a str,
    pub remitente: &'a str,
    pub texto: &'a str,
    pub ticket: Option<&'a str>,
    pub pr: Option<u64>,
    /// Explicit recipient (the PM of a line or request).
    pub pm: Option<&'a str>,
    pub objeto: Option<&'a str>,
    pub head: Option<&'a str>,
    pub hecho: Option<&'a str>,
}

/// What `enviar` needs from the world: recipients, clock and the wake.
pub trait Entorno {
    /// Mailboxes of the class' role; empty when none resolves.
    fn destinos(&self, clase: &str, ticket: Option<&str>, pr: Option<u64>) -> Vec<String>;
    /// The owner's assistant mailbox.
    fn asistente(&self) -> String;
    /// The supervisor's mailbox (the role that merges), where a technical
    /// notice goes when its own role resolves none. `None` keeps the
    /// historical owner fallback.
    fn supervisor(&self) -> Option<String> {
        None
    }
    /// Whether `buzon` is the PO mailbox. A PO-bound notice whose class
    /// has no [`crate::ruteo::PO_ROWS`] row stays a recorded fact and
    /// writes no row (PO-ONLY-ACTION); every other mailbox is unaffected.
    fn es_po(&self, _buzon: &str) -> bool {
        false
    }
    /// UN-AVISO-POR-ESTADO window, seconds.
    fn ventana_s(&self) -> f64;
    /// Epoch seconds.
    fn epoch(&self) -> f64;
    /// Mailbox timestamp.
    fn cuando(&self) -> String;
    /// Wake the mailbox's session (detached).
    fn despertar(&self, buzon: &str);
}

/// Event key of one notice of fact `k` on `(objeto, head)`. `marca` tells
/// the notices of one group apart (`<n>-<epoch>` for a fact's n-th row,
/// empty for a class keyed once per mailbox).
fn evento(k: &str, objeto: &str, head: &str, marca: &str) -> String {
    format!("aviso:{k}:{objeto}@{head}#{marca}")
}

/// One notice of a fact, as the key store recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enviado {
    /// Mailbox it reached.
    pub buzon: String,
    /// Its `M-NNN` id.
    pub mid: String,
    /// The head it was about.
    pub head: String,
    /// The group mark (see [`evento`]).
    pub marca: String,
}

/// Every notice of fact `k` on `objeto`, any head, in send order.
#[must_use]
pub fn enviados(root: &Path, k: &str, objeto: &str) -> Vec<Enviado> {
    let prefijo = format!("aviso:{k}:{objeto}@");
    relay_notify::mailbox::sent_by_event_prefix(root, &prefijo)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|s| {
            let (head, marca) = s.event.strip_prefix(&prefijo)?.rsplit_once('#')?;
            Some(Enviado {
                buzon: s.mailbox,
                mid: s.id,
                head: head.to_string(),
                marca: marca.to_string(),
            })
        })
        .collect()
}

/// Whether `clase` already went out for `(objeto, head)`.
#[must_use]
pub fn hecho_enviado(root: &Path, clase: &str, objeto: &str, head: &str) -> bool {
    enviados(root, clase, objeto).iter().any(|f| f.head == head)
}

/// The one key of a merge notice.
#[must_use]
pub fn hecho_merge(pr: u64, head: &str, desenlace: &str) -> (String, String, String) {
    (
        "merge".to_string(),
        format!("PR {pr}"),
        format!("{head} · {desenlace}"),
    )
}

/// The unread row `viejo` of `buzon` is read by the system and annotated
/// as replaced by `mid`; a read or unknown row stays as it is.
pub fn reemplazar(root: &Path, buzon: &str, viejo: &str, mid: &str, cuando: &str) {
    let Ok(mb) = Mailbox::new(root, buzon) else {
        return;
    };
    let _ = mb.anotar_no_leido(viejo, &format!("sistema: reemplazado por {mid}"), cuando);
}

fn sin_marca(texto: &str) -> &str {
    match texto.rfind(" {clase:") {
        Some(i) if texto.ends_with('}') => texto[..i].trim_end(),
        _ => texto.trim_end(),
    }
}

fn plano(texto: &str) -> String {
    texto.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn etiqueta_al_dueno(texto: &str) -> String {
    let resto = match (texto.starts_with('['), texto.find(']')) {
        (true, Some(i)) => texto[i + 1..].trim_start(),
        _ => texto,
    };
    format!("[al-dueño] {resto}")
}

/// The class mark at the end of a row (`{clase:X}`), if any.
fn marca_de_clase(texto: &str) -> Option<&str> {
    let i = texto.rfind(" {clase:")?;
    texto[i + " {clase:".len()..].strip_suffix('}')
}

/// One system send through the mailbox writer: under `evento` when the
/// notice is keyed (a resend reuses the row and does nothing else), else
/// under a nonce (every call writes a row). A new row wakes by class and
/// copies `[al-dueño]` to the owner. Answers the id and whether it is new.
fn mandar(
    root: &Path,
    buzon: &str,
    de: &str,
    texto: &str,
    evento: Option<&str>,
    e: &dyn Entorno,
) -> Result<(String, bool), String> {
    // Every unkeyed call writes a row, even with a repeated text (the uuid
    // nonce of Python).
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce;
    let evento = match evento {
        Some(k) => k,
        None => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            nonce = format!("{texto}#{nanos:x}-{}-{n}", std::process::id());
            &nonce
        }
    };
    let r = Mailbox::new(root, buzon)
        .and_then(|b| {
            b.send(&SendRequest {
                sender: de,
                text: texto,
                when: &e.cuando(),
                ticket: "",
                event: Some(evento),
            })
        })
        .map_err(|x| x.to_string())?;
    if r.duplicated {
        return Ok((r.id, false));
    }
    if ruteo::despierta(texto, de) {
        e.despertar(buzon);
    }
    let asistente = e.asistente();
    let decision = texto
        .to_lowercase()
        .replace('ó', "o")
        .replace('ñ', "n")
        .contains("[decision-dueno]");
    if (decision || crate::dueno::es_al_dueno(texto)) && buzon != asistente && de != asistente {
        let _ = mandar(root, &asistente, de, texto, None, e);
    }
    Ok((r.id, true))
}

/// `(n, epoch)` of a fact row's mark `<n>-<epoch>`.
fn n_y_epoch(marca: &str) -> (u64, f64) {
    let (n, t) = marca.split_once('-').unwrap_or((marca, "0"));
    (n.parse().unwrap_or(0), t.parse().unwrap_or(0.0))
}

/// One emitter of a fact (`hecho`) for `buzon`: a text the group already
/// said is never resent; the newest row of the group, unread and inside
/// the window, takes the text as a suffix (one row, one wake); else a new
/// row opens the group again. Answers the id and whether it is new.
fn agrupar(
    root: &Path,
    envio: &Envio<'_>,
    buzon: &str,
    grupo: &[&Enviado],
    marcado: &str,
    de: &str,
    e: &dyn Entorno,
) -> Result<(String, bool), String> {
    let (Some(k), Some(objeto), Some(head)) = (envio.hecho, envio.objeto, envio.head) else {
        return mandar(root, buzon, de, marcado, None, e);
    };
    let llano = plano(envio.texto);
    let filas = Mailbox::new(root, buzon)
        .and_then(|b| b.messages())
        .unwrap_or_default();
    let fila = |mid: &str| filas.iter().find(|m| m.id == mid);
    if let Some(dicho) = grupo
        .iter()
        .find(|f| fila(&f.mid).is_some_and(|m| plano(&m.text).contains(&llano)))
    {
        return Ok((dicho.mid.clone(), false));
    }
    let ultimo = grupo.iter().max_by_key(|f| n_y_epoch(&f.marca).0);
    let ahora = e.epoch();
    if let Some(f) = ultimo {
        let fresca = fila(&f.mid).filter(|m| m.unread()).filter(|_| {
            let (_, desde) = n_y_epoch(&f.marca);
            ahora - desde <= e.ventana_s()
        });
        if let Some(m) = fresca {
            let nuevo = llano.replace('|', "\\|");
            if let Ok(mb) = Mailbox::new(root, buzon) {
                let _ = mb.rewrite_unread(&f.mid, None, |texto| {
                    format!("{} · {nuevo} {{clase:{}}}", sin_marca(texto), envio.clase)
                });
            }
            // One wake per row: only a waking class over a row whose
            // last class did not wake wakes again.
            let desperto = ruteo::despierta_por_modo(marca_de_clase(&m.text));
            if !desperto && ruteo::despierta_por_modo(Some(envio.clase)) {
                e.despertar(buzon);
            }
            return Ok((f.mid.clone(), false));
        }
    }
    let n = ultimo.map_or(1, |f| n_y_epoch(&f.marca).0 + 1);
    let marca = format!("{n}-{}", ahora as i64);
    mandar(
        root,
        buzon,
        de,
        marcado,
        Some(&evento(k, objeto, head, &marca)),
        e,
    )
}

/// `ruteo.enviar`: the id of the first row written or reused, or `None`.
pub fn enviar(root: &Path, envio: &Envio<'_>, e: &dyn Entorno) -> Result<Option<String>, String> {
    let modo = ruteo::modo_de(envio.clase).map_err(|x| x.to_string())?;
    if modo == Modo::Consultable {
        // FUENTE-UNICA-S7: the consultable `estado` constancy lives in the
        // `estado_avisos` table keyed by (clase, objeto, head); the retired
        // `.sesiones/estado-avisos.jsonl` moves in once.
        if let Ok(base) = relay_log::conectar(&relay_log::ruta_db(root)) {
            let _ = relay_log::notice::import_state_notices(&base, root);
            let _ = relay_log::notice::record_state(
                &base,
                &relay_log::notice::StateNotice {
                    clase: envio.clase,
                    objeto: envio.objeto.unwrap_or(""),
                    head: envio.head.unwrap_or(""),
                    texto: envio.texto,
                    ticket: envio.ticket.filter(|t| !t.is_empty()),
                    pr: envio.pr.map(|p| p as i64),
                    ts: &e.cuando(),
                },
            );
        }
        return Ok(None);
    }
    // AVISO-HEAD-VIGENTE: the one filter at the send point. A notice about a
    // head the order already left (newer `PrAbierta`, `Devuelto`, retry)
    // writes nothing; the events that produced it stay in the log.
    if !crate::vigencia::aviso_vigente(root, envio) {
        return Ok(None);
    }
    let mut destinos: Vec<String> = match envio.pm {
        Some(pm) => vec![pm.to_string()],
        None => e.destinos(envio.clase, envio.ticket, envio.pr),
    };
    let mut texto = envio.texto.to_string();
    let sin_destino = destinos.is_empty();
    let mut de = envio.remitente;
    if sin_destino {
        // A dev result with no recipient stays a fact for the engine
        // (RELANZAR-ACOTADO reads it there): never the owner fallback.
        if matches!(
            ruteo::validar_clase(envio.clase),
            Ok(ruteo::Clase::Resultado)
        ) {
            return Ok(None);
        }
        // A technical class with no mailbox of its own goes to the
        // supervisor (the role that merges), never to the owner by
        // default; the owner fallback stays for every other class.
        match (ruteo::validar_clase(envio.clase), e.supervisor()) {
            (Ok(ruteo::Clase::Tecnico), Some(supervisor)) => destinos = vec![supervisor],
            _ => {
                destinos = vec![e.asistente()];
                texto = format!(
                    "{} (sin destinatario para {}; se envía por al-dueno)",
                    etiqueta_al_dueno(&texto),
                    envio.clase
                );
                de = "check";
            }
        }
    }
    // PO-ONLY-ACTION: the PO mailbox takes only the classes of
    // `ruteo::PO_ROWS` (decision, escalation, authorization). A notice bound only for
    // the PO mailbox with any other class stays the fact already in the
    // event log and writes nothing; other mailboxes still receive it.
    destinos.retain(|b| !e.es_po(b) || ruteo::po_allows(envio.clase));
    if destinos.is_empty() {
        return Ok(None);
    }
    let mut vistos = std::collections::BTreeSet::new();
    destinos.retain(|b| vistos.insert(b.clone()));
    let marcado = format!("{texto} {{clase:{}}}", envio.clase);
    let (Some(objeto), Some(head)) = (envio.objeto, envio.head) else {
        let mut primero = None;
        for buzon in &destinos {
            let (mid, _) = mandar(root, buzon, de, &marcado, None, e)?;
            primero.get_or_insert(mid);
        }
        return Ok(primero);
    };
    let k = envio.hecho.unwrap_or(envio.clase);
    let previos = enviados(root, k, objeto);
    let mut primero = None;
    let mut nuevos: Vec<(String, String)> = Vec::new();
    for buzon in &destinos {
        let (mid, nuevo) = if envio.hecho.is_some() {
            let grupo: Vec<&Enviado> = previos
                .iter()
                .filter(|f| f.buzon == *buzon && f.head == head)
                .collect();
            agrupar(root, envio, buzon, &grupo, &marcado, de, e)?
        } else {
            let clave = evento(k, objeto, head, "");
            mandar(root, buzon, de, &marcado, Some(&clave), e)?
        };
        if nuevo {
            nuevos.push((buzon.clone(), mid.clone()));
        }
        primero.get_or_insert(mid);
    }
    // A new head replaces the unread rows the older heads left.
    let cuando = e.cuando();
    for (buzon, mid) in &nuevos {
        for viejo in previos
            .iter()
            .filter(|f| f.buzon == *buzon && f.head != head)
        {
            reemplazar(root, buzon, &viejo.mid, mid, &cuando);
        }
    }
    Ok(primero)
}
