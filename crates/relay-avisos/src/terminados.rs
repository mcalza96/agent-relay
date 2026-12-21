//! Finished devs tell their PM through one `[encargo]` (RUST-95).
//!
//! A dev whose session ended without writing to its PM gets one notice to
//! that PM. The ticket comes from the launch registry, never the session
//! (an archived session carries none). The text depends only on the
//! receipt: a `.delivery` file means handed over, commits / a reported row
//! / an artifact without it mean unhanded work, otherwise nothing was
//! delivered. The send carries object `ticket:<T>`, so the T1e machine
//! reminds and the T1f/S1 rules close it on relaunch, discard or delivery.
//! Dedup lives in the `aviso_dev` table of `eventos.db` (FUENTE-UNICA-S7):
//! a failed send stays unmarked, so the next pass retries it.
//! Evidence reads live in `evidencia`, worktree cleanup in `limpieza`.

use std::collections::HashSet;
use std::path::Path;

use relay_notify::mailbox::{Mailbox, SendRequest};
use rusqlite::Connection;

use crate::evidencia::{
    artefacto, escribio_a_pm, reportado, tope_job_ms, ultimo_mensaje, Sesiones, Tienda,
};
use crate::limpieza::limpiar;
use crate::Error;

/// Who sends the finished-dev notices.
pub const REMITENTE: &str = "lanzador";

/// One launch log row (`<inbox>/.lanzar/log`, one JSON per line).
#[derive(Debug, Clone)]
pub struct Lanzamiento {
    pub sesion: String,
    pub pm: String,
    pub ticket: Option<String>,
    pub pedido: Option<String>,
    pub directorio: Option<String>,
    pub expected: Option<String>,
    /// The whole launch record: the liveness owner reads its harness,
    /// session and recorded dev process.
    pub datos: serde_json::Value,
}

fn texto(v: &serde_json::Value, k: &str) -> Option<String> {
    v.get(k)?.as_str().map(str::to_string)
}

/// Launch rows with a session and a PM, in log order
/// ([`relay_log::lanzamientos_todos`], FUENTE-UNICA-S6).
#[must_use]
pub fn leer_registro(raiz: &Path) -> Vec<Lanzamiento> {
    relay_log::launches_at(raiz)
        .iter()
        .filter_map(de_fila)
        .collect()
}

/// Is this launch record a review round's? `rol` when it survived, else the
/// request-id prefix (`REV-`), the same two signs the engine uses.
fn es_revision(v: &serde_json::Value) -> bool {
    v.get("rol").and_then(serde_json::Value::as_str) == Some("revisor")
        || v.get("id")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| id.starts_with("REV-"))
}

fn de_fila(v: &serde_json::Value) -> Option<Lanzamiento> {
    let (Some(sesion), Some(pm)) = (texto(v, "session"), texto(v, "pm")) else {
        return None;
    };
    if sesion.is_empty() || pm.is_empty() {
        return None;
    }
    // Another harness owns the record; the opencode store below would
    // misread it as dead and the pass would kill a live dev. A record
    // without a harness is opencode's only when its id says so.
    let foraneo = match v.get("harness").and_then(|h| h.as_str()) {
        Some(h) if !h.is_empty() => h != "opencode",
        _ => !relay_harness::lanzar_opencode::es_sesion_opencode(&sesion),
    };
    if foraneo {
        return None;
    }
    // Un revisor nunca entrega: su fin se mide por su veredicto en
    // `.lanzar/revisiones`, no por commits, y el aviso de dev terminado no
    // habla por él (CAUSA-DESCARTE-SEPARADA).
    if es_revision(v) {
        return None;
    }
    Some(Lanzamiento {
        sesion,
        pm,
        ticket: texto(v, "ticket"),
        pedido: texto(v, "id"),
        directorio: texto(v, "directory"),
        expected: texto(v, "expected"),
        datos: v.clone(),
    })
}

/// Outcome of ensuring a finished dev's ticket commitment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resultado {
    /// Message id the commitment is keyed by.
    pub id: String,
    /// True when this call opened the commitment (and notified the PM).
    pub is_new: bool,
}

/// A finished-dev destination: mailboxes plus commitment rows.
pub trait Destino {
    /// Ensures `para` owes `objeto` (when valid), merging `hechos` into
    /// the row; sends the rendered `accion` notice only when the
    /// commitment is new.
    fn asegurar(
        &mut self,
        para: &str,
        accion: &crate::siguiente::Accion,
        hechos: &crate::siguiente::Hechos,
        cuando: &str,
        clave: &str,
        objeto: Option<&str>,
    ) -> Result<Resultado, Error>;
}

/// Mailboxes plus the obligation rows, like the stuck-ticket pass.
pub struct Buzones<'a> {
    pub base: &'a Connection,
    pub raiz: &'a Path,
}

impl Destino for Buzones<'_> {
    fn asegurar(
        &mut self,
        para: &str,
        accion: &crate::siguiente::Accion,
        hechos: &crate::siguiente::Hechos,
        cuando: &str,
        clave: &str,
        objeto: Option<&str>,
    ) -> Result<Resultado, Error> {
        let valido = objeto.filter(|o| relay_log::compromiso::objeto_valido(o));
        if let Some(obj) = valido {
            if let Some(existing) = relay_log::compromiso::abierta_en(self.base, para, obj)? {
                // COMPROMISO C4: the PM already owes this ticket (another
                // producer ensured it): merge the fact, send nothing new.
                crate::compromiso::asegurar_compromiso(
                    self.base,
                    &crate::compromiso::EnsureRequest {
                        holder: para,
                        message_id: "",
                        sender: REMITENTE,
                        when: cuando,
                        object: obj,
                        origin: "",
                        facts: hechos,
                    },
                )?;
                return Ok(Resultado {
                    id: existing.id,
                    is_new: false,
                });
            }
        }
        let sintetica = crate::siguiente::fila_sintetica(para, REMITENTE, cuando, objeto);
        let texto = crate::ruteo::marcado(&crate::siguiente::texto(accion, &sintetica, "", ""));
        let r = Mailbox::new(self.raiz, para)?.send(&SendRequest {
            sender: REMITENTE,
            text: &texto,
            when: cuando,
            ticket: "",
            event: Some(clave),
        })?;
        let Some(obj) = valido else {
            return Ok(Resultado {
                id: r.id,
                is_new: !r.duplicated,
            });
        };
        let asegurado = crate::compromiso::asegurar_compromiso(
            self.base,
            &crate::compromiso::EnsureRequest {
                holder: para,
                message_id: &r.id,
                sender: REMITENTE,
                when: cuando,
                object: obj,
                origin: "terminado",
                facts: hechos,
            },
        )?;
        Ok(Resultado {
            id: asegurado.encargo.id,
            is_new: asegurado.is_new && !r.duplicated,
        })
    }
}

/// One pass over the finished devs: a notice per dev that ended silent.
/// `vivo` answers whether the dev of a launch record still lives (the
/// engine's `reacciones::viveza_de`, VIVEZA-RESTO): a living dev, an idle
/// one whose recorded process still runs included, is never noticed.
pub fn pasar_terminados(
    base: &Connection,
    raiz: &Path,
    ahora_ms: i64,
    sesiones: &dyn Sesiones,
    vivo: &dyn Fn(&serde_json::Value) -> bool,
    destino: &mut dyn Destino,
) -> Vec<String> {
    let mut lineas = Vec::new();
    let mut registros = leer_registro(raiz);
    if registros.is_empty() {
        return lineas;
    }
    registros.sort_by(|a, b| a.sesion.cmp(&b.sesion));
    let gestion = relay_config::gestion_de(raiz);
    let tope = tope_job_ms(raiz);
    let cuando = relay_core::fmt_cuando(ahora_ms.div_euclid(1000));
    let dia = cuando.get(..10).unwrap_or(&cuando).to_string();
    // FUENTE-UNICA-R3 item 14: handed over means a `.delivery` document in
    // the single relay-log enumeration (table rows plus live/archived file
    // gaps), never a hand-built `{p}.delivery` path here. The launch log
    // above stays: it is step 6 territory.
    let entregadas: HashSet<String> = relay_log::show_deliveries(
        relay_log::connect_if_present(&relay_log::ruta_db(raiz)).as_ref(),
        raiz,
    )
    .into_iter()
    .map(|(id, _)| id)
    .collect();
    // FUENTE-UNICA-S7: the retired `.aviso-dev` file moves in once; the
    // `aviso_dev` table dedups from here on.
    let _ = relay_log::notice::import_dev_marks(base, raiz);
    let mut hechos: HashSet<String> = relay_log::notice::dev_marks(base)
        .unwrap_or_default()
        .into_iter()
        .collect();
    for r in &registros {
        if hechos.contains(&r.sesion) {
            continue;
        }
        let Some(estado) = sesiones.estado(&r.sesion) else {
            continue;
        };
        if vivo(&r.datos) {
            continue;
        }
        let con_recibo = r.pedido.as_deref().is_some_and(|p| entregadas.contains(p));
        // An idle session that already handed over is done: mark it so no
        // later pass reads its store turn again. Before, it was skipped
        // after loading the whole turn, every pass, for every past launch.
        if estado == relay_harness::sesion::Estado::Inactiva && con_recibo {
            let _ = relay_log::notice::mark_dev(base, &r.sesion, &cuando);
            hechos.insert(r.sesion.clone());
            continue;
        }
        let turno = sesiones.turno(&r.sesion);
        if estado == relay_harness::sesion::Estado::Inactiva && !turno.vivo {
            continue;
        }
        let shas = sesiones.commits(&r.sesion);
        let reportada = reportado(&gestion, r.ticket.as_deref());
        let hay_artefacto = artefacto(r.ticket.as_deref(), &gestion, r.expected.as_deref());
        let mut colgado = String::new();
        if let Some((job, ultima)) = sesiones.trabajo(&r.sesion) {
            if ahora_ms - ultima <= tope {
                continue;
            }
            colgado = format!(
                " Job {job} sin cierre hace {} min (tope {} min): se da por colgado.",
                (ahora_ms - ultima).div_euclid(60_000),
                tope.div_euclid(60_000)
            );
        }
        // TERMINADO-SIN-ENTREGAR: a message to the PM only replaces this
        // notice when nothing is left unhanded. Commits, a reported row or an
        // artifact without a receipt still notify: the dev's own `[reporte]`
        // is informational and wakes nobody (2026-12-11, PY-CUT-R1B and
        // RUST-94 sat committed but undelivered for an hour).
        let trabajo = !shas.is_empty() || reportada || hay_artefacto;
        if escribio_a_pm(&turno.shell, &r.pm) && (con_recibo || !trabajo) {
            limpiar(raiz, &r.pm, &r.sesion, r.directorio.as_deref(), &cuando);
            let _ = relay_log::notice::mark_dev(base, &r.sesion, &cuando);
            hechos.insert(r.sesion.clone());
            continue;
        }
        let nombre = r
            .ticket
            .clone()
            .unwrap_or_else(|| format!("pedido {}", r.pedido.as_deref().unwrap_or(&r.sesion)));
        let muerta = estado == relay_harness::sesion::Estado::Muerta;
        let que = if con_recibo {
            "terminó y entregó sin avisarte"
        } else if trabajo {
            "terminó con trabajo sin `entregar`"
        } else {
            "terminó sin entregar"
        };
        let causa = if !turno.vivo {
            "muerte infantil, sin turno"
        } else if muerta {
            "sesión muerta sin commits observables"
        } else {
            "sesión inactiva sin commits observables"
        };
        let evidencia = if shas.is_empty() {
            format!("sin commits ({causa})")
        } else {
            format!("commits {}", shas.join(" "))
        };
        // COMPROMISO C4: the evidence becomes facts; `siguiente` words it.
        let facts = crate::siguiente::Hechos {
            finished_dev: Some(crate::siguiente::FinishedDev {
                name: nombre.clone(),
                phrase: que.to_string(),
                evidence: evidencia,
                session: r.sesion.clone(),
                reported: reportada,
                last_message: ultimo_mensaje(&turno),
                hanging_note: colgado.clone(),
            }),
            ..Default::default()
        };
        let objeto = r.ticket.as_deref().and_then(|t| {
            let obj = format!("ticket:{t}");
            relay_log::compromiso::objeto_valido(&obj).then_some(obj)
        });
        let accion = crate::siguiente::siguiente(objeto.as_deref(), &facts);
        let clave = format!("terminado:{}:{dia}", r.sesion);
        // A failed send stays unmarked: the next pass retries it.
        if destino
            .asegurar(&r.pm, &accion, &facts, &cuando, &clave, objeto.as_deref())
            .is_ok()
        {
            limpiar(raiz, &r.pm, &r.sesion, r.directorio.as_deref(), &cuando);
            let _ = relay_log::notice::mark_dev(base, &r.sesion, &cuando);
            hechos.insert(r.sesion.clone());
            lineas.push(format!("{} {} {nombre}{AVISADO}", r.pm, r.sesion));
        }
    }
    lineas
}

/// Tail of a line whose finished-dev notice reached its PM.
const AVISADO: &str = ": aviso lanzador";

/// The PM a [`pasar_terminados`] line notified, if it notified one.
#[must_use]
pub fn avisado(linea: &str) -> Option<&str> {
    linea
        .ends_with(AVISADO)
        .then(|| linea.split_whitespace().next())
        .flatten()
}

/// The finished-dev step of `drenar::pasar`: silent without a store.
#[must_use]
pub fn pasar_si_toca(
    base: &Connection,
    raiz: &Path,
    ahora_s: i64,
    vivo: &dyn Fn(&serde_json::Value) -> bool,
) -> Vec<String> {
    if leer_registro(raiz).is_empty() {
        return Vec::new();
    }
    let Some(tienda) = Tienda::del_entorno(&relay_core::entorno::Sistema) else {
        return Vec::new();
    };
    let mut buzones = Buzones { base, raiz };
    pasar_terminados(
        base,
        raiz,
        ahora_s.saturating_mul(1000),
        &tienda,
        vivo,
        &mut buzones,
    )
}
