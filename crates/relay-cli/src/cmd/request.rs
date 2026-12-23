//! `relay request transition|show`: client of the event log.
//!
//! `transition --id ID --a EVENT [--data JSON] [--expected JSON]` builds the
//! `Evento`, records it and prints the new projection. `--expected`: if the
//! projection changed, it fails with the same message and writes nothing.
//! An option outside the usage, or one without its value, is misuse.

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

/// The options of `transition`; each one takes a value.
const TRANSITION_OPTIONS: [&str; 7] = [
    "--id",
    "--a",
    "--data",
    "--expected",
    "--actor",
    "--origin",
    "--inbox",
];

/// `relay request transition ...`: 0 on record, 1 on failure, 2 on misuse.
pub fn transition(args: &[String]) -> i32 {
    if args
        .chunks(2)
        .any(|par| par.len() < 2 || !TRANSITION_OPTIONS.contains(&par[0].as_str()))
    {
        return usage();
    }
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
    let expected: Option<Pedido> = match take("--expected", args) {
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
    // An explicit `--origin` stays fixed; without it the writer numbers it
    // inside its transaction.
    let origin = match take("--origin", args) {
        Some(texto) => relay_log::Origen::fijo(texto),
        None => relay_log::Origen::numerado("relay-cli"),
    };
    match relay_log::registrar(&mut base, &evento, origin, expected.as_ref()) {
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
    match relay_engine_merge::merge_veto::registrar_mergeada_tras_devolucion(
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

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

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
}
