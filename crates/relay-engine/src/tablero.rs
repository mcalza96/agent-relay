//! The board read and its one-row refresh: gathers the STATUS rows, the
//! receipts (with `en_main` from one `rev-list` per repo) and launch
//! liveness, derives the stale rows, and rewrites one ticket's row after a
//! terminal event (TABLERO-AL-DIA). The `status` command and the close,
//! discard and no-merge paths all read the board through here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use relay_board::{filas, mando, reunir};
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_git::Git as _;
use serde_json::Value;

use relay_engine_base::{vida, vida_lecturas};

/// `ahora` stamps: `RELAY_AHORA` (tests) or the system clock, `store.FMT` shape.
pub fn sellos() -> (String, String) {
    if let Some(fijo) = Sistema.var("RELAY_AHORA").filter(|s| !s.trim().is_empty()) {
        let f = fijo.trim().to_string();
        return (f.clone(), f.get(..10).unwrap_or(&f).to_string());
    }
    let iso = Sistema.ahora().as_str().to_string();
    let actualizado = iso
        .get(..16)
        .map_or(iso.clone(), |m| format!("{} +0000", m.replace('T', " ")));
    let hoy = iso.get(..10).unwrap_or(&iso).to_string();
    (actualizado, hoy)
}

/// Latest hand decisions of the gestion (`ticket.decidido` events in
/// `inbox/.relay/eventos.db`); empty while the gestion has no base yet.
pub fn cargar_decisiones(gestion: &Path) -> std::collections::BTreeMap<String, reunir::Decision> {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&gestion.join("inbox")))
    else {
        return std::collections::BTreeMap::new();
    };
    relay_log::latest_ticket_decisions(&base)
        .unwrap_or_default()
        .into_iter()
        .map(|(ticket, d)| {
            (
                ticket,
                reunir::Decision {
                    estado: d.state,
                    nota: d.note,
                    fecha: d.ts,
                },
            )
        })
        .collect()
}

/// Ancestors of `origin/main` in one read, with short-sha prefix match.
struct Main {
    repo: String,
    conjunto: Option<BTreeSet<String>>,
}

impl Main {
    fn is_on_main(&self, sha: &str) -> bool {
        if !relay_rules::trailer::sha_valido(sha) {
            return false;
        }
        if let Some(c) = &self.conjunto {
            if sha.len() < 40 {
                let bajo = sha.to_lowercase();
                return c.iter().filter(|s| s.starts_with(&bajo)).count() == 1;
            }
            return c.contains(&sha.to_lowercase());
        }
        relay_git::en_main(&relay_git::GitCli, Path::new(&self.repo), sha)
    }
}

fn main_de(repo: &str) -> Main {
    let conjunto = relay_git::GitCli
        .correr(Path::new(repo), &["rev-list", "origin/main"])
        .ok()
        .map(|s| {
            s.lines()
                .map(str::trim)
                .filter(|l| relay_rules::trailer::sha_valido(l))
                .map(|l| l.to_lowercase())
                .collect()
        });
    Main {
        repo: repo.to_string(),
        conjunto,
    }
}

fn fusion_vacia(repo: &str, sha: &str) -> bool {
    relay_rules::trailer::sha_valido(sha)
        && relay_engine_base::cierre_main::fusion_vacia(&relay_git::GitCli, Path::new(repo), sha)
}

/// Gather the board once: rows, receipts with `en_main`, launch liveness.
pub fn tablero_de(gestion: &Path) -> reunir::Tablero {
    tablero_para(gestion, None, None)
}

/// [`tablero_de`] over a read the caller already made of `gestion`'s
/// inbox (`relay estado`): receipts, queue and gate answer from it
/// instead of being enumerated again for the board.
pub fn tablero_con(gestion: &Path, lecturas: &vida_lecturas::Lecturas) -> reunir::Tablero {
    tablero_para(gestion, None, Some(lecturas))
}

/// [`tablero_de`] limited to the receipts and launches of `solo` when given:
/// a one-row refresh (`refrescar_ticket`, run by every `cerrar`) asks git and
/// the queues only about that ticket, not about every launch.
fn tablero_para(
    gestion: &Path,
    solo: Option<&str>,
    lecturas: Option<&vida_lecturas::Lecturas>,
) -> reunir::Tablero {
    let inbox = gestion.join("inbox");
    let de_solo = |ticket: Option<String>| solo.is_none_or(|s| ticket.as_deref() == Some(s));
    let mut filas = filas::filas(gestion, None, "STATUS.md");
    if let Some(s) = solo {
        // Header rows stay: they tell `diferencias` which tables carry a
        // State column.
        filas.retain(|(_, _, celdas)| {
            celdas.first().is_some_and(|c| {
                let c = c.split_whitespace().next().unwrap_or("");
                c == s || c.eq_ignore_ascii_case("ticket")
            })
        });
    }
    // A review round is never the ticket's work (REVISOR-MUERE-CON-PEDIDO):
    // its receipt neither decides the row nor makes it "in progress".
    let mut crudos = match lecturas {
        Some(leido) => leido.recibos_por_id().clone(),
        None => {
            relay_engine_base::proyeccion::conteo::anotar("recibos", gestion);
            relay_log::receipts_at(&inbox)
        }
    };
    crudos.retain(|_, d| !crate::revisores::es_revision(d));
    let mut lanzamientos = relay_log::launches_at(&inbox);
    lanzamientos.retain(|e| !crate::revisores::es_revision(e));
    let en_log: BTreeSet<String> = lanzamientos
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let procesados: BTreeSet<String> = relay_log::notice::devs_notified(&inbox);
    let por_id: BTreeMap<&str, &Value> = lanzamientos
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(|id| (id, e)))
        .collect();
    // Liveness per launch id, observed through the same sources as `vida`,
    // read once: per launch, the queue directory and `gate-cola.jsonl` made
    // a board pass take ~40 s with ~500 launches (2026-12-17).
    let lecturas_propias;
    let lecturas = match lecturas {
        Some(leido) => leido,
        None => {
            lecturas_propias = vida_lecturas::Lecturas::leer(&inbox);
            &lecturas_propias
        }
    };
    let mut vivos = BTreeSet::new();
    for e in &lanzamientos {
        let Some(pid) = e.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        if !de_solo(relay_core::ticket_id::ticket_de_pedido(pid)) {
            continue;
        }
        let entry = por_id.get(pid).copied().unwrap_or(e);
        let recibo = crudos.get(pid);
        let en_cola = lecturas.en_cola(Some(pid), None);
        let en_puerta = lecturas.en_gate(Some(pid), None);
        let en_log_aqui = en_log.contains(pid);
        let sin_cola: Option<vida::Estado> = None;
        let o = vida::Observado {
            recibo,
            en_cola: &|| en_cola,
            lanzado: &|| en_log_aqui,
            en_gate: &|| en_puerta,
            procesado: &|s: &str| procesados.contains(s),
            firmado: &|_: &Value| false,
            corriendo: &|| None,
            nacio_muerta: &|| false,
        };
        let _ = sin_cola;
        let (estado, observado) = vida::estado(entry, &o);
        if vida::vida(estado, observado).cuenta(false) {
            vivos.insert(pid.to_string());
        }
    }
    // One `rev-list` per project repo, shared by every receipt.
    let mut mains: BTreeMap<String, Main> = BTreeMap::new();
    let mut en_main_de = |project: &str, sha: &str| -> bool {
        if project.is_empty() || !Path::new(project).join(".git").exists() {
            return false;
        }
        let m = mains
            .entry(project.to_string())
            .or_insert_with(|| main_de(project));
        m.is_on_main(sha) || fusion_vacia(project, sha)
    };
    let mut recibos = BTreeMap::new();
    for (id, datos) in crudos {
        if !de_solo(reunir::ticket_de_datos(&id, &datos)) {
            continue;
        }
        let estado = datos.get("status").and_then(|v| v.as_str()).unwrap_or("");
        let cerrado_final = matches!(estado, "closed");
        // A discarded or superseded attempt never decides a row
        // (`derivar_ticket` drops it), so its integration is never asked:
        // no `rev-list`/`merge-tree` for the hundreds of dead receipts.
        let muerto = relay_log::consultas::es_final(estado)
            && relay_log::consultas::normalizar(estado) != "closed";
        let project = datos.get("project").and_then(|v| v.as_str()).unwrap_or("");
        let mut en_main = cerrado_final;
        if !en_main && !muerto {
            for clave in ["commit", "integrado"] {
                if let Some(sha) = datos.get(clave).and_then(|v| v.as_str()) {
                    if en_main_de(project, sha) {
                        en_main = true;
                        break;
                    }
                }
            }
        }
        if let Some(ticket) = reunir::ticket_de_datos(&id, &datos) {
            recibos.insert(
                id.clone(),
                reunir::Recibo {
                    id,
                    ticket,
                    datos,
                    en_main,
                },
            );
        }
    }
    reunir::Tablero {
        filas,
        decisiones: cargar_decisiones(gestion),
        recibos,
        lanzamientos,
        vivos,
    }
}

/// `(ruta, ticket, celdas, derivado, motivo)` stale rows, with parts counted.
pub fn diferencias(
    gestion: &Path,
    tablero: &reunir::Tablero,
) -> Vec<(PathBuf, String, Vec<String>, String, String)> {
    reunir::diferencias(tablero, &|t| relay_board::partes::partes(gestion, t).len())
}

/// Ticket of a request: its receipt's ticket, else the id prefix.
#[must_use]
pub fn ticket_de(root: &Path, id: &str) -> String {
    relay_log::receipt_at(root, id)
        .and_then(|d| d.get("ticket").and_then(Value::as_str).map(str::to_string))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            relay_core::ticket_id::ticket_de_pedido(id).unwrap_or_else(|| id.to_string())
        })
}

/// Pone al día la fila de `ticket` tras un evento terminal (TABLERO-AL-DIA):
/// la misma derivación de `sincronizar`, limitada a esa fila, con el mismo
/// escritor. Fail-open: si el tablero no se puede leer o escribir se avisa
/// por stderr y el cierre/merge/descarte que lo invoca sigue igual.
pub fn refrescar_ticket(gestion: &Path, ticket: &str) {
    let tablero = tablero_para(gestion, Some(ticket), None);
    let diff = diferencias(gestion, &tablero);
    let Some((ruta, _, celdas, derivado, motivo)) =
        diff.into_iter().find(|(_, t, _, _, _)| t == ticket)
    else {
        return; // al día o sin fila: nada que escribir
    };
    let (actualizado, hoy) = sellos();
    let texto = match texto_fila(&tablero, ticket, &celdas, &derivado, &motivo, &hoy) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("aviso: tablero: {ticket} sigue como estaba ({e})");
            return;
        }
    };
    if let Err(e) = relay_board::escribir::ensure_generated_header(&ruta) {
        eprintln!("aviso: tablero: {ticket} sigue como estaba ({e})");
        return;
    }
    if let Err(e) = relay_board::escribir::escribir_celda(&ruta, ticket, &texto, &actualizado) {
        eprintln!("aviso: tablero: {ticket} sigue como estaba ({e})");
    }
}

/// The State cell text of one stale row (TABLERO-AL-DIA): a ticket governed
/// by a hand decision renders its decision text, anything else the derived
/// auto text, as `sincronizar` has always written. Single builder for the
/// full sync and the per-ticket refresh: one derivation, one writer.
pub fn texto_fila(
    tablero: &reunir::Tablero,
    ticket: &str,
    celdas: &[String],
    derivado: &str,
    motivo: &str,
    hoy: &str,
) -> Result<String, String> {
    let anterior = celdas.get(3).cloned().unwrap_or_default();
    // A ticket governed by a hand decision renders its decision
    // text (state + date + note from the event); anything else
    // renders the derived auto text, as before.
    let decision_texto = tablero
        .decisiones
        .get(ticket)
        .filter(|d| d.estado == derivado)
        .map(|d| {
            let fecha = d.fecha.get(..10).unwrap_or(hoy);
            mando::texto_decision(derivado, &d.nota, fecha, &anterior)
        });
    match decision_texto {
        Some(texto) => texto.map_err(|e| e.to_string()),
        None => mando::texto_auto(derivado, motivo, hoy, &anterior).map_err(|e| e.to_string()),
    }
}
