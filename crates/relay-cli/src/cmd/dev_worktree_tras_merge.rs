//! RUST-66 step 2: close after a merge, one notice, sweep; a failed close of a commit in main stays pending.

use crate::dev_worktree_cerrar::cerrar;
use crate::dev_worktree_cerrar_linea::cerrar_linea;
use relay_avisos::envio::{enviar, hecho_merge, Entorno, Envio};
use relay_config::roles::{buzon_de_rol, PO_POR_DEFECTO};
use relay_core::json::texto;
use relay_engine::avisos_real::{config_de, EntornoReal};
use relay_engine::proyeccion::recibos::leer_registro;
use relay_git::arbol::GitCli;
use relay_request::alarmas::retirar_rojos_mergeados;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::path::Path;

/// The merge being closed.
pub struct Merge<'a> {
    id: &'a str,
    pr: u64,
    sha: &'a str,
    candados_ok: Option<&'a str>,
}

impl<'a> Merge<'a> {
    /// The merge `cerrar_tras_merge --pedido ID --pr N --sha SHA` closes.
    #[must_use]
    pub fn nuevo(id: &'a str, pr: u64, sha: &'a str, candados_ok: Option<&'a str>) -> Self {
        Self {
            id,
            pr,
            sha,
            candados_ok,
        }
    }
}

fn recibo(root: &Path, id: &str) -> Value {
    relay_log::receipts_with_path_at(root)
        .into_iter()
        .find(|(p, _, _)| p == id)
        .map_or(Value::Null, |(_, _, d)| d)
}

/// Sends a `mergear` notice keyed by the merge fact `(pr, head, detalle)`.
fn avisar(root: &Path, base: Envio<'_>, pr: u64, head: &str, detalle: &str) {
    let (hecho, objeto, head) = hecho_merge(pr, head, detalle);
    let (hecho, objeto, head) = (
        Some(hecho.as_str()),
        Some(objeto.as_str()),
        Some(head.as_str()),
    );
    let envio = Envio {
        remitente: "mergear",
        hecho,
        objeto,
        head,
        ..base
    };
    let relay = std::env::current_exe().ok();
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay,
    };
    match enviar(root, &envio, &entorno) {
        Ok(Some(mid)) => {
            retirar_rojos_mergeados(root, pr, &mid, &entorno.cuando());
        }
        Ok(None) => {}
        Err(e) => eprintln!("cerrar_tras_merge: aviso no enviado ({e})"),
    }
}

/// Closes `m.id` after its merge in main and notifies its PM once.
pub fn cerrar_tras_merge(root: &Path, m: &Merge) -> Result<Value, String> {
    let entry = leer_registro(root)
        .into_iter()
        .rev()
        .find(|e| texto(e, "id") == m.id)
        .ok_or("el pedido no tiene lanzamiento registrado")?;
    let data = recibo(root, m.id);
    let corto = &m.sha[..m.sha.len().min(12)];
    let result = match cerrar(root, m.id, m.sha, true) {
        Ok(r) => r,
        Err(e) => return pendiente(root, m, &entry, &data, &e),
    };
    if texto(&data, "status") == "closed" || recibo(root, m.id).get("cierre-pendiente").is_some() {
        return Ok(result); // a retry: the PM was already notified
    }
    let despliegue = result
        .pointer("/despliegue/estado")
        .and_then(Value::as_str)
        .unwrap_or("desconocido");
    let cuerpo = format!(
        "[encargo] {} integrado: PR #{} mergeado en main {corto} (pedido {}); preview apagado, worktree y rama retirados, despliegue {despliegue}. ",
        m.id.split("--").next().unwrap_or(m.id), m.pr, m.id
    );
    integrado(root, m, &entry, &result, &cuerpo, texto(&data, "pr_head"));
    Ok(result)
}

/// The «integrado» notice: to the PM, or to the PO when there is none and the checkout lagged.
fn integrado(root: &Path, m: &Merge, entry: &Value, result: &Value, cuerpo: &str, head: &str) {
    let aviso = result
        .get("sin-sincronizar")
        .and_then(Value::as_str)
        .map(|a| format!("Aviso: {a}. "));
    let roles = config_de(root).roles_vigentes();
    let po = buzon_de_rol(&roles, "po").unwrap_or(PO_POR_DEFECTO);
    let pm = Some(texto(entry, "pm"))
        .filter(|p| !p.is_empty())
        .or(aviso.as_ref().map(|_| po));
    let candados = m
        .candados_ok
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| format!("Candados-ok: {c}. "));
    let texto_aviso = format!(
        "{cuerpo}{}{}El tablero deriva el estado de los recibos.",
        candados.unwrap_or_default(),
        aviso.unwrap_or_default()
    );
    let envio = Envio {
        clase: "resultado",
        texto: &texto_aviso,
        pm,
        ..Envio::default()
    };
    avisar(root, envio, m.pr, head, "ok");
}

/// The line's close after its merge (`close._cerrar_merge_linea`); `m.id` is its first request.
pub fn cerrar_tras_merge_linea(
    root: &Path,
    linea: &str,
    m: &Merge,
    pr_head: Option<&str>,
) -> Result<Value, String> {
    linea_tras_merge(root, linea, m, pr_head)
}

/// The line's close after its merge (`close._cerrar_merge_linea`); `m.id` is its first request.
fn linea_tras_merge(
    root: &Path,
    linea: &str,
    m: &Merge,
    pr_head: Option<&str>,
) -> Result<Value, String> {
    let corto = &m.sha[..m.sha.len().min(12)];
    let result = cerrar_linea(root, linea, m.sha, true, pr_head).map_err(|e| format!(
        "merge hecho ({corto}) pero el cierre de la línea quedó pendiente: {e}. Cuando se resuelva: relay dev_worktree cerrar {} --linea {linea} --integrado {} --sincronizar",
        root.display(), m.sha))?;
    let Some(entry) = leer_registro(root)
        .into_iter()
        .rev()
        .find(|e| texto(e, "id") == m.id)
    else {
        return Ok(result); // a line without requests: nobody to notify
    };
    let lista = |k: &str| -> Vec<String> {
        let ids = result
            .get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        let ids = ids.filter_map(Value::as_str);
        ids.map(|i| i.split("--").next().unwrap_or(i).to_string())
            .collect()
    };
    let (sin, vivos) = (result.get("sin_integrar"), result.get("vivos"));
    let ids = |v: Option<&Value>| -> String {
        let ids = v.and_then(Value::as_array).into_iter().flatten();
        ids.filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
    };
    let sin = Some(ids(sin))
        .filter(|s| !s.is_empty())
        .map(|s| format!("; sin integrar: {s}"));
    let tras = Some(ids(vivos)).filter(|s| !s.is_empty()).map(|s| {
        format!("; queda abierta con pedidos vivos posteriores al head: {s}, su entrega entra a la línea")
    });
    let cuerpo = format!(
        "[encargo] línea {linea} integrada: PR #{} mergeado en main {corto}; cerrados {}{}{}. ",
        m.pr,
        lista("cerrados").join(", "),
        sin.unwrap_or_default(),
        tras.unwrap_or_default()
    );
    let head = recibo(root, m.id);
    integrado(root, m, &entry, &result, &cuerpo, texto(&head, "pr_head"));
    Ok(result)
}

/// Merge in main with a failed close: pending in the receipt and one notice per fact.
fn pendiente(
    root: &Path,
    m: &Merge,
    entry: &Value,
    data: &Value,
    error: &str,
) -> Result<Value, String> {
    let corto = &m.sha[..m.sha.len().min(12)];
    if !relay_git::en_main(&GitCli, Path::new(texto(entry, "project")), m.sha) {
        return Err(format!(
            "merge hecho ({corto}) pero el cierre quedó pendiente: {error}. Cuando se resuelva: relay dev_worktree cerrar {} --pedido {} --integrado {} --sincronizar",
            root.display(), m.id, m.sha));
    }
    let head = Some(texto(data, "pr_head"))
        .filter(|h| !h.is_empty())
        .unwrap_or(texto(data, "commit"));
    let clave = format!("{}:{head}:{}", m.pr, m.sha);
    if let Some(p) = relay_log::receipts_with_path_at(root)
        .into_iter()
        .filter_map(|(_, _, d)| d.get("cierre-pendiente").cloned())
        .find(|p| p.get("hecho").and_then(Value::as_str) == Some(clave.as_str()))
    {
        return Ok(json!({"estado": "ok", "cierre-pendiente": p}));
    }
    let motivo = error.trim();
    let pend = json!({"hecho": clave, "pr": m.pr, "head": head, "main": m.sha, "motivo": motivo});
    let ahora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let datos: Map<String, Value> =
        serde_json::from_value(json!({"cierre-pendiente": pend, "avisado_ts": ahora,
        "excepcion": {"regla": "reconciliar", "motivo": motivo, "commit": data.get("commit")}}))
        .unwrap_or_default();
    recibo_escritor::actualizar(
        root,
        m.id,
        &Cambio {
            datos,
            ..Cambio::default()
        },
        "mergear",
    )?;
    let ticket = Some(texto(entry, "ticket"))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| m.id.split("--").next().unwrap_or(m.id));
    let texto_aviso = format!(
        "[encargo] {ticket}: merge de PR #{} en main {corto} con cierre pendiente: {motivo}. El cierre se reintenta solo; no se repite el gate del merge.", m.pr);
    let pm = Some(texto(entry, "pm")).filter(|p| !p.is_empty());
    let (ticket, pr) = (Some(ticket), Some(m.pr));
    let envio = Envio {
        clase: "tecnico",
        texto: &texto_aviso,
        pm,
        ticket,
        pr,
        ..Envio::default()
    };
    avisar(
        root,
        envio,
        m.pr,
        head,
        &format!("cierre pendiente en {corto}"),
    );
    Ok(json!({"estado": "ok", "cierre-pendiente": pend}))
}

/// `relay dev_worktree cerrar_tras_merge <root> [--linea X [--pr-head H]] --pedido ID --pr N --sha SHA [--candados-ok M]`.
pub fn run(args: &[String]) -> i32 {
    let f = |n: &str| args.windows(2).find(|w| w[0] == n).map(|w| w[1].as_str());
    let root = match args.get(1) {
        Some(r) => match relay_core::inbox::require_inbox(Path::new(r)) {
            Ok(buzon) => buzon,
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        },
        None => {
            eprintln!("uso: relay dev_worktree cerrar_tras_merge <root> --pedido ID --pr N --sha SHA [--candados-ok M]");
            return 2;
        }
    };
    let (Some(id), Some(pr), Some(sha)) = (
        f("--pedido"),
        f("--pr").and_then(|p| p.parse().ok()),
        f("--sha"),
    ) else {
        eprintln!("uso: relay dev_worktree cerrar_tras_merge <root> --pedido ID --pr N --sha SHA [--candados-ok M]");
        return 2;
    };
    let candados_ok = f("--candados-ok");
    if let Some(linea) = f("--linea") {
        let m = Merge {
            id,
            pr,
            sha,
            candados_ok,
        };
        return terminar(linea_tras_merge(&root, linea, &m, f("--pr-head")));
    }
    let hecho = cerrar_tras_merge(
        &root,
        &Merge {
            id,
            pr,
            sha,
            candados_ok,
        },
    );
    terminar(hecho)
}

fn terminar(hecho: Result<Value, String>) -> i32 {
    match &hecho {
        Ok(v) => println!("{v}"),
        Err(e) => eprintln!("error: {e}"),
    }
    2 * i32::from(hecho.is_err())
}
