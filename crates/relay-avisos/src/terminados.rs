//! Finished devs tell their PM through one `[encargo]` (RUST-95).
//!
//! A dev whose session ended without writing to its PM gets one notice to
//! that PM. The ticket comes from the launch registry, never the session
//! (an archived session carries none). The text depends only on the
//! receipt: a `.delivery` file means handed over, commits / a reported row
//! / an artifact without it mean unhanded work, otherwise nothing was
//! delivered. The send carries object `ticket:<T>`, so the T1e machine
//! reminds and the T1f/S1 rules close it on relaunch, discard or delivery.
//! Dedup reuses `.aviso-dev` (one sid per line, the file the Python reap
//! reads); a failed send stays in `.aviso-pendiente` for the next pass.
//! Evidence reads live in `evidencia`, worktree cleanup in `limpieza`.

use std::collections::HashSet;
use std::path::Path;

use relay_notify::mailbox::{Mailbox, SendRequest};
use rusqlite::Connection;

use crate::evidencia::{
    artefacto, escribio_a_pm, gestion_de, reportado, tope_job_ms, ultimo_mensaje, Sesiones, Tienda,
};
use crate::limpieza::limpiar;
use crate::Error;

/// Who sends the finished-dev notices.
pub const REMITENTE: &str = "lanzador";
/// Dedup of finished devs, one sid per line, shared with the Python reap.
const AVISO_DEV: &str = ".aviso-dev";
/// Sids whose send failed: retried on the next pass.
const AVISO_PENDIENTE: &str = ".aviso-pendiente";

/// One launch log row (`<inbox>/.lanzar/log`, one JSON per line).
#[derive(Debug, Clone)]
pub struct Lanzamiento {
    pub sesion: String,
    pub pm: String,
    pub ticket: Option<String>,
    pub pedido: Option<String>,
    pub directorio: Option<String>,
    pub expected: Option<String>,
}

fn texto(v: &serde_json::Value, k: &str) -> Option<String> {
    v.get(k)?.as_str().map(str::to_string)
}

/// Launch rows with a session and a PM, in log order.
#[must_use]
pub fn leer_registro(raiz: &Path) -> Vec<Lanzamiento> {
    let mut out = Vec::new();
    let log = std::fs::read_to_string(raiz.join(".lanzar").join("log")).unwrap_or_default();
    for linea in log.lines() {
        let v: serde_json::Value = match serde_json::from_str(linea) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let (Some(sesion), Some(pm)) = (texto(&v, "session"), texto(&v, "pm")) else {
            continue;
        };
        if sesion.is_empty() || pm.is_empty() {
            continue;
        }
        // Another harness owns an explicit foreign record; the opencode
        // store below would misread it as dead.
        if v.get("harness")
            .and_then(|h| h.as_str())
            .is_some_and(|h| h != "opencode")
        {
            continue;
        }
        out.push(Lanzamiento {
            sesion,
            pm,
            ticket: texto(&v, "ticket"),
            pedido: texto(&v, "id"),
            directorio: texto(&v, "directory"),
            expected: texto(&v, "expected"),
        });
    }
    out
}

/// A finished-dev send: the message id, or why it failed.
pub trait Destino {
    /// Sends `texto` to `para`; opens the `ticket:<T>` obligation with it.
    fn enviar(
        &mut self,
        para: &str,
        texto: &str,
        cuando: &str,
        clave: &str,
        objeto: Option<&str>,
    ) -> Result<String, Error>;
}

/// Mailboxes plus the obligation rows, like the stuck-ticket pass.
pub struct Buzones<'a> {
    pub base: &'a Connection,
    pub raiz: &'a Path,
}

impl Destino for Buzones<'_> {
    fn enviar(
        &mut self,
        para: &str,
        texto: &str,
        cuando: &str,
        clave: &str,
        objeto: Option<&str>,
    ) -> Result<String, Error> {
        let texto = crate::ruteo::marcado(texto);
        let r = Mailbox::new(self.raiz, para)?.send(&SendRequest {
            sender: REMITENTE,
            text: &texto,
            when: cuando,
            ticket: "",
            event: Some(clave),
        })?;
        if r.duplicated {
            return Ok(r.id);
        }
        if let Some(obj) = objeto.filter(|o| relay_log::encargos::objeto_valido(o)) {
            relay_log::encargos::abrir(self.base, para, &r.id, REMITENTE, cuando, Some(obj))?;
            self.base.execute(
                "UPDATE encargos SET origen = 'terminado' WHERE para = ?1 AND id = ?2",
                rusqlite::params![para, r.id],
            )?;
        }
        Ok(r.id)
    }
}

/// Sids in a one-per-line dedup file (a missing file reads empty).
fn leer_marcas(ruta: &Path) -> HashSet<String> {
    std::fs::read_to_string(ruta)
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// Adds `sid` under an exclusive lock (the lock the Python writers take).
fn anotar(ruta: &Path, sid: &str) {
    use std::io::{Read, Seek, SeekFrom, Write};
    if ruta
        .parent()
        .is_some_and(|d| std::fs::create_dir_all(d).is_err())
    {
        return;
    }
    let Ok(mut arch) = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(ruta)
    else {
        return;
    };
    if arch.lock().is_err() {
        return;
    }
    let mut viejo = String::new();
    let _ = arch.read_to_string(&mut viejo);
    if !viejo.lines().any(|l| l.trim() == sid) {
        let _ = arch.seek(SeekFrom::End(0));
        let _ = writeln!(arch, "{sid}");
    }
    let _ = arch.unlock();
}

/// Drops `sid` from a dedup file, locked.
fn desanotar(ruta: &Path, sid: &str) {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Ok(mut arch) = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(ruta)
    else {
        return;
    };
    if arch.lock().is_err() {
        return;
    }
    let mut viejo = String::new();
    let _ = arch.read_to_string(&mut viejo);
    let quedan: Vec<&str> = viejo.lines().filter(|l| l.trim() != sid).collect();
    let _ = arch.seek(SeekFrom::Start(0));
    let _ = arch.set_len(0);
    for l in quedan {
        let _ = writeln!(arch, "{l}");
    }
    let _ = arch.unlock();
}

/// One pass over the finished devs: a notice per dev that ended silent.
pub fn pasar_terminados(
    raiz: &Path,
    ahora_ms: i64,
    sesiones: &dyn Sesiones,
    destino: &mut dyn Destino,
) -> Vec<String> {
    let mut lineas = Vec::new();
    let mut registros = leer_registro(raiz);
    if registros.is_empty() {
        return lineas;
    }
    registros.sort_by(|a, b| a.sesion.cmp(&b.sesion));
    let gestion = gestion_de(raiz);
    let tope = tope_job_ms(raiz);
    let cuando = crate::obligaciones::fmt_cuando(ahora_ms.div_euclid(1000));
    let dia = cuando.get(..10).unwrap_or(&cuando).to_string();
    let cola = raiz.join(".lanzar");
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
    let mut hechos: HashSet<String> = leer_marcas(&cola.join(AVISO_DEV));
    for r in &registros {
        if hechos.contains(&r.sesion) {
            continue;
        }
        let Some(estado) = sesiones.estado(&r.sesion) else {
            continue;
        };
        if estado == relay_harness::sesion::Estado::Ocupada {
            continue;
        }
        let turno = sesiones.turno(&r.sesion);
        let con_recibo = r.pedido.as_deref().is_some_and(|p| entregadas.contains(p));
        if estado == relay_harness::sesion::Estado::Inactiva && (!turno.vivo || con_recibo) {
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
            anotar(&cola.join(AVISO_DEV), &r.sesion);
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
        let texto = format!(
            "[encargo] {nombre} {que}: {evidencia} | session {} | reported: {} | último mensaje: {}. Verifica y cierra o devuelve.{colgado}",
            r.sesion, if reportada { "sí" } else { "no" }, ultimo_mensaje(&turno));
        let objeto = r.ticket.as_deref().and_then(|t| {
            let obj = format!("ticket:{t}");
            relay_log::encargos::objeto_valido(&obj).then_some(obj)
        });
        let clave = format!("terminado:{}:{dia}", r.sesion);
        match destino.enviar(&r.pm, &texto, &cuando, &clave, objeto.as_deref()) {
            Ok(_) => {
                limpiar(raiz, &r.pm, &r.sesion, r.directorio.as_deref(), &cuando);
                anotar(&cola.join(AVISO_DEV), &r.sesion);
                desanotar(&cola.join(AVISO_PENDIENTE), &r.sesion);
                hechos.insert(r.sesion.clone());
                lineas.push(format!("{} {} {nombre}{AVISADO}", r.pm, r.sesion));
            }
            Err(_) => anotar(&cola.join(AVISO_PENDIENTE), &r.sesion),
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
pub fn pasar_si_toca(base: &Connection, raiz: &Path, ahora_s: i64) -> Vec<String> {
    if leer_registro(raiz).is_empty() {
        return Vec::new();
    }
    let Some(tienda) = Tienda::del_entorno(&relay_core::entorno::Sistema) else {
        return Vec::new();
    };
    let mut buzones = Buzones { base, raiz };
    pasar_terminados(raiz, ahora_s.saturating_mul(1000), &tienda, &mut buzones)
}
