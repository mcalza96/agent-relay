//! `relay request transition|show`: client of the event log.
//!
//! `transition --id ID --a EVENT [--data JSON] [--expected JSON]` builds the
//! `Evento`, records it and prints the new projection. `--expected`: if the
//! projection changed, it fails with the same message and writes nothing.

use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::estado::{EscalationClass, Estado, Pedido};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};
use relay_core::json::texto;
use std::path::{Path, PathBuf};

fn usage() -> i32 {
    eprintln!(
        "usage: relay request transition --id ID --a EVENT [--data JSON] \
         [--expected JSON] [--actor NAME] [--origin KEY] [--inbox DIR]"
    );
    2
}

fn inbox_root(args: &[String]) -> Result<PathBuf, String> {
    let mut flag: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--inbox" && i + 1 < args.len() {
            flag = Some(&args[i + 1]);
        }
        i += 1;
    }
    if let Some(dir) = flag {
        return relay_core::inbox::require_inbox(Path::new(dir));
    }
    let sistema = Sistema;
    if let Some(dir) = sistema.var("RELAY_INBOX") {
        return relay_core::inbox::require_inbox(Path::new(&dir));
    }
    relay_core::inbox::require_inbox(
        &std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    )
}

/// A required `--data` field: `texto` reads a missing or non-string field
/// as `""`, which fails here with the missing-field message.
fn convert<T>(
    text: &str,
    field: &str,
    f: impl Fn(String) -> Result<T, String>,
) -> Result<T, String> {
    if text.is_empty() {
        return Err(format!(
            "--data is missing {field:?} (event {field} is required)"
        ));
    }
    f(text.to_string()).map_err(|e| format!("{field} invalid: {e}"))
}

/// Builds the `Evento` from `--a` (variant name) and `--data`.
fn build_event(
    name: &str,
    id: &PedidoId,
    data: &serde_json::Value,
    actor: &Actor,
    at: &Instante,
) -> Result<Evento, String> {
    let pedido = id.clone();
    let actor = actor.clone();
    let at = at.clone();
    match name {
        "Lanzado" => Ok(Evento::Lanzado {
            pedido,
            intento: convert(texto(data, "intento"), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            base: convert(texto(data, "base"), "base", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            rama: convert(texto(data, "rama"), "rama", Ok)?,
            actor,
            en: at,
        }),
        "Arrancado" => Ok(Evento::Arrancado {
            pedido,
            intento: convert(texto(data, "intento"), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            sesion: convert(texto(data, "sesion"), "sesion", |v| {
                SesionId::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        "Entregado" => Ok(Evento::Entregado {
            pedido,
            intento: convert(texto(data, "intento"), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            head: convert(texto(data, "head"), "head", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        "ARevision" => Ok(Evento::ARevision {
            pedido,
            arbol: convert(texto(data, "arbol"), "arbol", |v| {
                ArbolId::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        "PrAbierta" => {
            let crudo = data
                .get("pr")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "--data is missing a numeric \"pr\"".to_string())?;
            Ok(Evento::PrAbierta {
                pedido,
                pr: NumeroPr::nuevo(crudo).map_err(|e| format!("pr invalid: {e}"))?,
                head: convert(texto(data, "head"), "head", |v| {
                    Sha::nuevo(v).map_err(|e| e.to_string())
                })?,
                actor,
                en: at,
            })
        }
        "Approved" => Ok(Evento::Approved {
            pedido,
            head: convert(texto(data, "head"), "head", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            source: convert(texto(data, "source"), "source", |v| {
                serde_json::from_value(serde_json::Value::String(v.to_string()))
                    .map_err(|_| format!("{v:?} (pm, reviewers, supervisor, owner)"))
            })?,
            actor,
            en: at,
            harness: data
                .get("harness")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            sesion: data
                .get("sesion")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            nota: data
                .get("nota")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            sin_revisores: None,
        }),
        "EncoladaMerge" => Ok(Evento::EncoladaMerge {
            pedido,
            actor,
            en: at,
        }),
        "Mergeada" => Ok(Evento::Mergeada {
            pedido,
            actor,
            en: at,
            nota: data
                .get("nota")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        }),
        "Cerrado" => Ok(Evento::Cerrado {
            pedido,
            actor,
            en: at,
        }),
        "Detenido" => Ok(Evento::Detenido {
            pedido,
            motivo: convert(texto(data, "motivo"), "motivo", Ok)?,
            actor,
            en: at,
        }),
        "Caido" => Ok(Evento::Caido {
            pedido,
            intento: convert(texto(data, "intento"), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            motivo: convert(texto(data, "motivo"), "motivo", Ok)?,
            actor,
            en: at,
            causa: relay_core::evento::CausaCaida::parse(texto(data, "causa")),
        }),
        "Devuelto" => Ok(Evento::Devuelto {
            pedido,
            motivo: convert(texto(data, "motivo"), "motivo", Ok)?,
            actor,
            en: at,
            cause: None,
        }),
        "Descartado" => Ok(Evento::Descartado {
            pedido,
            motivo: convert(texto(data, "motivo"), "motivo", Ok)?,
            actor,
            en: at,
        }),
        "Escalated" => Ok(Evento::Escalated {
            pedido,
            class: convert(texto(data, "class"), "class", |v| {
                EscalationClass::parse(&v).ok_or_else(|| {
                    format!(
                        "{v:?} (reviewers_disagree, low_confidence, \
                         rework_not_converging, locks_cover_live_code, unclassified_failure)"
                    )
                })
            })?,
            detail: data
                .get("detail")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            actor,
            en: at,
        }),
        "Reintentado" => Ok(Evento::Reintentado {
            pedido,
            intento: convert(texto(data, "intento"), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            base: convert(texto(data, "base"), "base", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en: at,
        }),
        otro => Err(format!(
            "unknown event: {otro:?} (Lanzado, Arrancado, Entregado, ARevision, \
             PrAbierta, Approved, EncoladaMerge, Mergeada, Cerrado, Detenido, Caido, \
             Devuelto, Descartado, Escalated, Reintentado)"
        )),
    }
}

fn take(flag: &str, args: &[String]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag && i + 1 < args.len() {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

/// `relay request transition ...`: 0 on record, 1 on failure, 2 on misuse.
pub fn transition(args: &[String]) -> i32 {
    let Some(raw_id) = take("--id", args) else {
        return usage();
    };
    let Some(name) = take("--a", args) else {
        return usage();
    };
    let id = match PedidoId::nuevo(raw_id) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay request transition: invalid id ({e})");
            return 1;
        }
    };
    let data: serde_json::Value = match take("--data", args) {
        None => serde_json::Value::Object(Default::default()),
        Some(text) => match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("relay request transition: --data is not JSON ({e})");
                return 1;
            }
        },
    };
    let map = match data.as_object() {
        Some(map) => map.clone(),
        None => {
            eprintln!("relay request transition: --data must be a JSON object");
            return 1;
        }
    };
    let expected: Option<Pedido> = match take("--esperado", args) {
        None => None,
        Some(text) => match serde_json::from_str(&text) {
            Ok(pedido) => Some(pedido),
            Err(e) => {
                eprintln!("relay request transition: --expected is not a request ({e})");
                return 1;
            }
        },
    };
    let sistema = Sistema;
    let actor = match Actor::nuevo(
        take("--actor", args)
            .or_else(|| sistema.var("RELAY_ACTOR"))
            .unwrap_or_else(|| "relay-cli".to_string()),
    ) {
        Ok(actor) => actor,
        Err(e) => {
            eprintln!("relay request transition: invalid actor ({e})");
            return 1;
        }
    };
    let at = sistema.ahora();
    let evento = match build_event(&name, &id, &data, &actor, &at) {
        Ok(evento) => evento,
        Err(e) => {
            eprintln!("relay request transition: {e}");
            return 1;
        }
    };
    let inbox = match inbox_root(args) {
        Ok(inbox) => inbox,
        Err(e) => {
            eprintln!("relay request transition: {e}");
            return 1;
        }
    };
    let ruta = relay_log::ruta_db(&inbox);
    let mut base = match relay_log::conectar(&ruta) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request transition: no database ({e})");
            return 1;
        }
    };
    // Genesis: without a projection, the first `Lanzado` seeds it with the
    // ticket from `--data` (or the id, if that is a valid ticket).
    match relay_log::leer(&base, &id) {
        Ok(Some(_)) => {}
        Ok(None) => {
            if !matches!(evento, Evento::Lanzado { .. }) {
                eprintln!(
                    "relay request transition: unknown request {} in {}",
                    id.as_str(),
                    inbox.display()
                );
                return 1;
            }
            let ticket_raw = map
                .get("ticket")
                .and_then(|v| v.as_str())
                .unwrap_or(id.as_str())
                .to_string();
            let ticket = match Ticket::nuevo(ticket_raw) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("relay request transition: invalid ticket ({e})");
                    return 1;
                }
            };
            let rama = match &evento {
                Evento::Lanzado { rama, .. } => rama.clone(),
                _ => return usage(),
            };
            let semilla = Pedido::nuevo(id.clone(), ticket, rama);
            let tx = match base.transaction() {
                Ok(tx) => tx,
                Err(e) => {
                    eprintln!("relay request transition: no database ({e})");
                    return 1;
                }
            };
            if let Err(e) = relay_log::sembrar(&tx, &semilla, at.as_str()) {
                eprintln!("relay request transition: no database ({e})");
                return 1;
            }
            if let Err(e) = tx.commit() {
                eprintln!("relay request transition: no database ({e})");
                return 1;
            }
        }
        Err(e) => {
            eprintln!("relay request transition: no database ({e})");
            return 1;
        }
    }
    // DEVUELVE-CANCELA-MERGE: `Devuelto` nunca pasa a `Mergeada` por
    // `transition`: este camino no comprueba el head en main. La única vía
    // es `reparar-mergeada`, que sí lo exige antes de escribir.
    if matches!(evento, Evento::Mergeada { .. }) {
        match relay_log::leer(&base, &id) {
            Ok(Some(vigente)) if vigente.estado() == &Estado::Devuelto => {
                eprintln!(
                    "relay request transition: {} está Devuelto; transition no registra Mergeada \
                     (no comprueba el head en main). Usa relay request reparar-mergeada \
                     --id {} --head <sha-del-pedido>",
                    id.as_str(),
                    id.as_str()
                );
                return 1;
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("relay request transition: no database ({e})");
                return 1;
            }
        }
    }
    let origin = take("--origen", args).unwrap_or_else(|| {
        let siguiente: i64 = base
            .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |f| {
                f.get(0)
            })
            .unwrap_or(1);
        format!("relay-cli-{siguiente}")
    });
    match relay_log::registrar(&mut base, &evento, &origin, expected.as_ref()) {
        Ok(transicion) => match serde_json::to_string(transicion.nuevo_pedido()) {
            Ok(text) => {
                println!("{text}");
                0
            }
            Err(e) => {
                eprintln!("relay request transition: cannot serialize ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay request transition: {e}");
            1
        }
    }
}

/// `relay request show --id ID [--json] [--inbox DIR]`: prints the projection.
pub fn show(args: &[String]) -> i32 {
    let Some(raw_id) = take("--id", args) else {
        eprintln!("usage: relay request show --id ID [--json] [--inbox DIR]");
        return 2;
    };
    let id = match PedidoId::nuevo(raw_id) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay request show: invalid id ({e})");
            return 1;
        }
    };
    let inbox = match inbox_root(args) {
        Ok(inbox) => inbox,
        Err(e) => {
            eprintln!("relay request show: {e}");
            return 1;
        }
    };
    let ruta = relay_log::ruta_db(&inbox);
    let base = match relay_log::conectar(&ruta) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request show: no database ({e})");
            return 1;
        }
    };
    match relay_log::leer(&base, &id) {
        Ok(Some(pedido)) => {
            if args.iter().any(|a| a == "--json") {
                match serde_json::to_string(&pedido) {
                    Ok(text) => println!("{text}"),
                    Err(e) => {
                        eprintln!("relay request show: cannot serialize ({e})");
                        return 1;
                    }
                }
            } else {
                println!("{} {}", pedido.id().as_str(), pedido.estado().nombre());
            }
            0
        }
        Ok(None) => {
            eprintln!("relay request show: unknown request {}", id.as_str());
            1
        }
        Err(e) => {
            eprintln!("relay request show: no database ({e})");
            1
        }
    }
}

/// `relay request reparar-mergeada --id ID --head SHA [--actor NAME]
/// [--project DIR] [--inbox DIR]`: the one-shot DEVUELVE-CANCELA-MERGE §2
/// repair, and the only production path that moves `Devuelto` to `Mergeada`
/// (`transition` refuses it: that path never checks the head against main).
/// Records `Mergeada` with the repair note only when the order is `Devuelto`
/// and `head` is already in `origin/main` of the repo at `--project`
/// (a race the veto now stops, or an owner's hand merge); anything else
/// fails and writes nothing.
pub fn reparar_mergeada(args: &[String]) -> i32 {
    let (Some(raw_id), Some(head)) = (take("--id", args), take("--head", args)) else {
        eprintln!(
            "usage: relay request reparar-mergeada --id ID --head SHA \
             [--actor NAME] [--project DIR] [--inbox DIR]"
        );
        return 2;
    };
    let sistema = Sistema;
    let actor = match Actor::nuevo(
        take("--actor", args)
            .or_else(|| sistema.var("RELAY_ACTOR"))
            .unwrap_or_else(|| "relay-cli".to_string()),
    ) {
        Ok(actor) => actor,
        Err(e) => {
            eprintln!("relay request reparar-mergeada: invalid actor ({e})");
            return 1;
        }
    };
    let inbox = match inbox_root(args) {
        Ok(inbox) => inbox,
        Err(e) => {
            eprintln!("relay request reparar-mergeada: {e}");
            return 1;
        }
    };
    let project = take("--project", args)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let en = sistema.ahora();
    match relay_engine::merge_veto::registrar_mergeada_tras_devolucion(
        &inbox,
        &relay_git::arbol::GitCli,
        &project,
        &raw_id,
        &head,
        actor.as_str(),
        en.as_str(),
    ) {
        Ok(()) => {
            println!("reparar-mergeada: {raw_id} -> Mergeado (integrado tras devolución)");
            0
        }
        Err(e) => {
            eprintln!("relay request reparar-mergeada: {e}");
            1
        }
    }
}

/// One request whose two table sources disagree: the `recibos` row and the
/// event projection, as observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desacuerdo {
    pub id: String,
    pub tabla: Option<String>,
    pub evento: Option<String>,
}

fn mostrar(valor: &Option<String>) -> &str {
    valor.as_deref().unwrap_or("-")
}

/// True when both present sources name different states (old spellings
/// count as their canonical one; a missing source never votes).
#[must_use]
pub fn en_desacuerdo(d: &Desacuerdo) -> bool {
    let mut vistos = std::collections::BTreeSet::new();
    for fuente in [&d.tabla, &d.evento] {
        if let Some(estado) = fuente.as_deref() {
            vistos.insert(relay_log::consultas::normalizar(estado));
        }
    }
    vistos.len() > 1
}

/// The event state as a receipt `status`: the vocabulary receipts carry,
/// so that a converged pair reads the same on both sides and `destino`
/// round-trips the string back to the projected state (the reconciled
/// row then rewrites the payload, never the machine state). `EnColaMerge`
/// keeps the old `en_gate`: no receipt spelling round-trips to the merge
/// queue, so projecting it fails closed as before instead of inventing a
/// merge.
fn estado_a_recibo(nombre: &str) -> Option<&'static str> {
    match nombre {
        "Alta" | "Encolado" => Some("encolado"),
        "Trabajando" => Some("lanzado"),
        "Entregado" => Some("delivered"),
        "EnRevision" => Some("verified"),
        "EnColaMerge" => Some("en_gate"),
        "PrAbierta" => Some("registrado"),
        "Approved" => Some("firmado"),
        "Mergeado" => Some("mergeado"),
        "Cerrado" => Some("closed"),
        "Detenido" => Some("bloqueado"),
        "Caido" => Some("sin_entrega"),
        "Devuelto" => Some("superseded"),
        "Descartado" => Some("discarded"),
        _ => None,
    }
}

/// The final state a receipt `status` names, if any (old spellings count:
/// `dropped`/`descartado` are `discarded`, `cerrado` is `closed`). Built
/// on `Estado::es_terminal` through the common legacy translator, the
/// same road `relay_log::consultas::es_final` takes.
fn final_de_recibo(tabla: &str) -> Option<Estado> {
    // Sufijo neutro: el veredicto terminal no depende de él (solo la
    // traducción `blocked` sobre `Encolado` lo usa, y ambos no cierran).
    let estado = Estado::desde_legacy(relay_log::consultas::normalizar(tabla), "").ok()?;
    estado.es_terminal().then_some(estado)
}

/// Who wins a disagreement: a final receipt over a live projection
/// (historic close toward the receipt's final), a live receipt behind
/// its projection (the event projects into the row, as before), or
/// neither when both sides are final but different (manual review: a
/// final is never rewritten).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Rumbo {
    Cierre(Estado),
    Evento,
    Manual,
}

fn rumbo(tabla: &Option<String>, evento: &Option<String>) -> Rumbo {
    let tabla_final = tabla.as_deref().and_then(final_de_recibo);
    let evento_final = evento
        .as_deref()
        .is_some_and(relay_log::consultas::es_final);
    match (tabla_final, evento_final) {
        (Some(final_), false) => Rumbo::Cierre(final_),
        (Some(_), true) => Rumbo::Manual,
        (None, _) => Rumbo::Evento,
    }
}

/// Every request whose `recibos` row and event projection disagree
/// (table-only check). A missing source never votes: without an event row a
/// request simply has nothing to project against.
pub fn comparar(inbox: &Path) -> Result<Vec<Desacuerdo>, String> {
    let ruta = relay_log::ruta_db(inbox);
    let base = relay_log::conectar(&ruta).map_err(|e| format!("no database ({e})"))?;
    let mut ids = std::collections::BTreeSet::new();
    // No SQL outside relay-log: the oracle takes both id sets from
    // `consultas`. The id set is the table plus the event rows, so a
    // file-only id cannot vote.
    if let Ok(ids_tabla) = relay_log::ids_recibos(&base) {
        ids.extend(ids_tabla);
    }
    if let Ok(ids_eventos) = relay_log::ids_eventos(&base) {
        ids.extend(ids_eventos);
    }
    let mut desacuerdos = Vec::new();
    for id in ids {
        let pid = match PedidoId::nuevo(&id) {
            Ok(pid) => pid,
            Err(_) => continue,
        };
        let evento = relay_log::leer(&base, &pid)
            .ok()
            .flatten()
            .and_then(|p| estado_a_recibo(p.estado().nombre()).map(str::to_string));
        let d = Desacuerdo {
            tabla: relay_log::consultas::estado_fila(&base, &id),
            evento,
            id,
        };
        if en_desacuerdo(&d) {
            desacuerdos.push(d);
        }
    }
    Ok(desacuerdos)
}

/// `relay request reconcile [--dry-run] [--inbox DIR]`: a table-only check.
/// The dry run lists every request
/// whose `recibos` row and event projection disagree (the PO reviews it
/// first); without it, a live receipt behind its projection converges to
/// the event state as before, while a final receipt over a live projection
/// wins: the projection converges to the receipt through one historic-close
/// event (`CierreHistorico`, never `Reintentado`). Two different finals
/// never rewrite each other (manual review). A failure converges nothing
/// halfway: every id reports applied or not, and the run exits nonzero
/// when any id did not converge. Never reconciles without `--dry-run` by
/// accident: the flag is what separates listing from writing.
pub fn reconcile(args: &[String]) -> i32 {
    let seco = args.iter().any(|a| a == "--dry-run");
    let inbox = match inbox_root(args) {
        Ok(inbox) => inbox,
        Err(e) => {
            eprintln!("relay request reconcile: {e}");
            return 1;
        }
    };
    let desacuerdos = match comparar(&inbox) {
        Ok(desacuerdos) => desacuerdos,
        Err(e) => {
            eprintln!("relay request reconcile: {e}");
            return 1;
        }
    };
    if seco {
        for d in &desacuerdos {
            println!(
                "reconcile: {} tabla={} evento={}",
                d.id,
                mostrar(&d.tabla),
                mostrar(&d.evento),
            );
        }
        println!(
            "reconcile: {} desacuerdos (--dry-run, sin cambios)",
            desacuerdos.len()
        );
        return 0;
    }
    let sistema = Sistema;
    let mut base = match relay_log::conectar(&relay_log::ruta_db(&inbox)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay request reconcile: no database ({e})");
            return 1;
        }
    };
    let mut aplicados = 0;
    let mut pendientes: Vec<String> = Vec::new();
    for d in &desacuerdos {
        let (Some(evento), Ok(pid)) = (d.evento.as_deref(), PedidoId::nuevo(&d.id)) else {
            println!("reconcile: {} sin evento; no se proyecta", d.id);
            continue;
        };
        match rumbo(&d.tabla, &d.evento) {
            Rumbo::Manual => {
                eprintln!(
                    "reconcile: {} dos finales distintos (tabla={}, evento={}); revisión manual, sin cambios",
                    d.id,
                    mostrar(&d.tabla),
                    mostrar(&d.evento),
                );
                pendientes.push(d.id.clone());
            }
            Rumbo::Cierre(final_) => {
                match cierre_historico(&mut base, &inbox, &pid, &final_, d, &sistema) {
                    Ok(_) => {
                        aplicados += 1;
                        println!(
                            "reconcile: {} -> {} (cierre histórico)",
                            d.id,
                            mostrar(&d.tabla),
                        );
                    }
                    Err(e) => {
                        eprintln!("reconcile: {} no se cierra ({e})", d.id);
                        pendientes.push(d.id.clone());
                    }
                }
            }
            Rumbo::Evento => {
                // The receipt comes only from `mostrar_recibo`: the table row or an
                // empty document; `_sufijo` below tells the
                // projector which suffix the reconciled row keeps.
                let mut datos = relay_log::mostrar_recibo(&base, &inbox, &pid)
                    .ok()
                    .flatten()
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                datos.insert("id".into(), serde_json::Value::String(d.id.clone()));
                datos.insert(
                    "status".into(),
                    serde_json::Value::String(evento.to_string()),
                );
                datos.insert(
                    "_sufijo".into(),
                    serde_json::Value::String(relay_log::DELIVERY_SUFFIX.to_string()),
                );
                let cuando = sistema.ahora();
                // `origen` is UNIQUE in `eventos`: number every write (the query
                // lives in relay-log, the single SQL home).
                let n = relay_log::consultas::next_event_id(&base).unwrap_or(1);
                match relay_log::registrar_recibo(
                    &mut base,
                    &inbox,
                    &pid,
                    &serde_json::Value::Object(datos),
                    cuando.as_str(),
                    "reconcile",
                    &format!("request-reconcile/{}#{n}", d.id),
                ) {
                    Ok(_) => {
                        aplicados += 1;
                        println!("reconcile: {} -> {evento}", d.id);
                    }
                    Err(e) => {
                        eprintln!("reconcile: {} no se proyecta ({e})", d.id);
                        pendientes.push(d.id.clone());
                    }
                }
            }
        }
    }
    if pendientes.is_empty() {
        println!(
            "reconcile: {aplicados} aplicados de {} desacuerdos",
            desacuerdos.len()
        );
        0
    } else {
        println!(
            "reconcile: {aplicados} aplicados de {} desacuerdos; sin converger ({}): {}",
            desacuerdos.len(),
            pendientes.len(),
            pendientes.join(", "),
        );
        1
    }
}

/// Converges a live projection to the final the receipt already names:
/// one `CierreHistorico` through the event primitive (`registrar`), so
/// the machine re-checks inside its own transaction and the `recibos`
/// row (already final) is never rewritten by hand. The motive comes from
/// the stored receipt (`causa`/`motivo`/`error`); without one the run
/// still names what it saw.
fn cierre_historico(
    base: &mut rusqlite::Connection,
    inbox: &Path,
    pid: &PedidoId,
    final_: &Estado,
    d: &Desacuerdo,
    sistema: &Sistema,
) -> Result<(), String> {
    let fila = relay_log::mostrar_recibo(base, inbox, pid)
        .map_err(|e| e.to_string())?
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let motivo = ["causa", "motivo", "error"]
        .into_iter()
        .filter_map(|campo| fila.get(campo).and_then(|v| v.as_str()))
        .map(str::trim)
        .find(|m| !m.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "cierre histórico: el recibo ya era {} y la proyección seguía viva",
                mostrar(&d.tabla),
            )
        });
    let actor = Actor::nuevo("reconcile").map_err(|e| e.to_string())?;
    let cuando = sistema.ahora();
    let en = Instante::nuevo(cuando.as_str()).map_err(|e| e.to_string())?;
    let evento = Evento::CierreHistorico {
        pedido: pid.clone(),
        estado: final_.clone(),
        motivo,
        actor,
        en,
    };
    let n = relay_log::consultas::next_event_id(base).unwrap_or(1);
    relay_log::registrar(
        base,
        &evento,
        &format!("request-reconcile/{}#{n}", d.id),
        None,
    )
    .map_err(|e| e.to_string())
    .map(|_| ())
}

#[cfg(test)]
mod pruebas_reconcile {
    #![allow(clippy::expect_used)]

    use super::*;

    fn d(tabla: Option<&str>, evento: Option<&str>) -> Desacuerdo {
        Desacuerdo {
            id: "x".to_string(),
            tabla: tabla.map(str::to_string),
            evento: evento.map(str::to_string),
        }
    }

    #[test]
    fn el_desacuerdo_exige_dos_fuentes_distintas() {
        assert!(!en_desacuerdo(&d(None, None)));
        assert!(!en_desacuerdo(&d(Some("lanzado"), None)));
        assert!(!en_desacuerdo(&d(None, Some("lanzado"))));
        assert!(en_desacuerdo(&d(Some("descartado"), Some("lanzado"))));
    }

    #[test]
    fn las_grafias_viejas_no_desacuerdan() {
        assert!(!en_desacuerdo(&d(Some("descartado"), Some("discarded"))));
        assert!(!en_desacuerdo(&d(Some("bloqueado"), Some("blocked"))));
        assert!(!en_desacuerdo(&d(Some("cerrado"), Some("closed"))));
        assert!(!en_desacuerdo(&d(Some("dropped"), Some("discarded"))));
    }

    #[test]
    fn missing_required_data_fields_keep_the_missing_message() {
        let id = PedidoId::nuevo("pedido-1").expect("id");
        let actor = Actor::nuevo("test").expect("actor");
        let at = Sistema.ahora();
        let base = "a".repeat(40);
        let sin_intento = serde_json::json!({"base": base, "rama": "main"});
        assert_eq!(
            build_event("Lanzado", &id, &sin_intento, &actor, &at).err(),
            Some("--data is missing \"intento\" (event intento is required)".to_string())
        );
        let sin_rama = serde_json::json!({"intento": "i-1", "base": base, "rama": ""});
        assert_eq!(
            build_event("Lanzado", &id, &sin_rama, &actor, &at).err(),
            Some("--data is missing \"rama\" (event rama is required)".to_string())
        );
        let completo = serde_json::json!({"intento": "i-1", "base": base, "rama": "main"});
        assert!(build_event("Lanzado", &id, &completo, &actor, &at).is_ok());
    }

    #[test]
    fn el_evento_mapea_a_recibo_conocido() {
        assert_eq!(estado_a_recibo("Descartado"), Some("discarded"));
        assert_eq!(estado_a_recibo("Cerrado"), Some("closed"));
        assert_eq!(estado_a_recibo("Trabajando"), Some("lanzado"));
        assert_eq!(estado_a_recibo("Roto"), None);
    }

    #[test]
    fn el_final_del_recibo_manda_sobre_la_proyeccion_viva() {
        // El par que revivió 33 pedidos: recibo final, proyección viva.
        // El mapeo fiel converge los pares ya cerrados (superseded con
        // Devuelto ya no lista), así que el cierre solo corre cuando la
        // proyección de verdad sigue viva.
        assert_eq!(estado_a_recibo("Devuelto"), Some("superseded"));
        assert_eq!(estado_a_recibo("EnRevision"), Some("verified"));
        assert_eq!(
            rumbo(
                &Some("superseded".to_string()),
                &Some("encolado".to_string())
            ),
            Rumbo::Cierre(Estado::Devuelto)
        );
        assert_eq!(
            rumbo(&Some("closed".to_string()), &Some("lanzado".to_string())),
            Rumbo::Cierre(Estado::Cerrado)
        );
        assert_eq!(
            rumbo(
                &Some("descartado".to_string()),
                &Some("delivered".to_string())
            ),
            Rumbo::Cierre(Estado::Descartado)
        );
        assert_eq!(
            rumbo(&Some("dropped".to_string()), &Some("encolado".to_string())),
            Rumbo::Cierre(Estado::Descartado)
        );
    }

    #[test]
    fn dos_finales_distintos_no_se_reescriben() {
        assert_eq!(
            rumbo(&Some("superseded".to_string()), &Some("closed".to_string())),
            Rumbo::Manual
        );
    }

    #[test]
    fn el_recibo_vivo_atrasado_lo_proyecta_el_evento() {
        assert_eq!(
            rumbo(
                &Some("encolado".to_string()),
                &Some("discarded".to_string())
            ),
            Rumbo::Evento
        );
        assert_eq!(
            rumbo(
                &Some("delivered".to_string()),
                &Some("verified".to_string())
            ),
            Rumbo::Evento
        );
    }
}
