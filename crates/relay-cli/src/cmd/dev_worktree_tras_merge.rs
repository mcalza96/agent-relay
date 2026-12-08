//! RUST-66 step 2: close after a merge, one notice, sweep; a failed close of a commit in main stays pending.

use crate::dev_worktree_cerrar::{cerrar, soltar};
use crate::dev_worktree_cerrar_pasos::texto;
use relay_avisos::envio::{enviar, hecho_merge, Envio};
use relay_config::roles::{buzon_de_rol, PO_POR_DEFECTO};
use relay_engine::avisos_real::{config_de, EntornoReal};
use relay_engine::cierre_main::en_main;
use relay_engine::proyeccion::recibos::leer_registro;
use relay_git::arbol::GitCli;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::recibos::recibos_con_ruta;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The merge being closed.
pub struct Merge<'a> {
    id: &'a str,
    pr: u64,
    sha: &'a str,
    candados_ok: Option<&'a str>,
}

fn recibo(root: &Path, id: &str) -> Value {
    recibos_con_ruta(root)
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
    if let Err(e) = enviar(root, &envio, &entorno) {
        eprintln!("cerrar_tras_merge: aviso no enviado ({e})");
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
    soltar(root, "barrido_maquina", None);
    if texto(&data, "status") == "closed" || recibo(root, m.id).get("cierre-pendiente").is_some() {
        return Ok(result); // a retry: the PM was already notified
    }
    let despliegue = result
        .pointer("/despliegue/estado")
        .and_then(Value::as_str)
        .unwrap_or("desconocido");
    let aviso = result
        .get("sin-sincronizar")
        .and_then(Value::as_str)
        .map(|a| format!("Aviso: {a}. "));
    let roles = config_de(root).roles_vigentes();
    let po = buzon_de_rol(&roles, "po").unwrap_or(PO_POR_DEFECTO);
    let pm = Some(texto(&entry, "pm"))
        .filter(|p| !p.is_empty())
        .or(aviso.as_ref().map(|_| po));
    let candados = m
        .candados_ok
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| format!("Candados-ok: {c}. "));
    let texto_aviso = format!(
        "[encargo] {} integrado: PR #{} mergeado en main {corto} (pedido {}); preview apagado, worktree y rama retirados, despliegue {despliegue}. {}{}El tablero deriva el estado de los recibos.",
        m.id.split("--").next().unwrap_or(m.id), m.pr, m.id,
        candados.unwrap_or_default(), aviso.clone().unwrap_or_default()
    );
    let envio = Envio {
        clase: "resultado",
        texto: &texto_aviso,
        pm,
        ..Envio::default()
    };
    avisar(root, envio, m.pr, texto(&data, "pr_head"), "ok");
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
    if !en_main(&GitCli, Path::new(texto(entry, "project")), m.sha) {
        return Err(format!(
            "merge hecho ({corto}) pero el cierre quedó pendiente: {error}. Cuando se resuelva: relay dev_worktree cerrar {} --pedido {} --integrado {} --sincronizar",
            root.display(), m.id, m.sha));
    }
    let head = Some(texto(data, "pr_head"))
        .filter(|h| !h.is_empty())
        .unwrap_or(texto(data, "commit"));
    let clave = format!("{}:{head}:{}", m.pr, m.sha);
    if let Some(p) = recibos_con_ruta(root)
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

/// `relay dev_worktree cerrar_tras_merge <root> --pedido ID --pr N --sha SHA [--candados-ok M]`.
pub fn run(args: &[String]) -> i32 {
    let f = |n: &str| args.windows(2).find(|w| w[0] == n).map(|w| w[1].as_str());
    let root = args
        .get(1)
        .map(|r| std::path::absolute(r).unwrap_or_else(|_| PathBuf::from(r)));
    let (Some(root), Some(id), Some(pr), Some(sha)) = (
        root,
        f("--pedido"),
        f("--pr").and_then(|p| p.parse().ok()),
        f("--sha"),
    ) else {
        eprintln!("uso: relay dev_worktree cerrar_tras_merge <root> --pedido ID --pr N --sha SHA [--candados-ok M]");
        return 2;
    };
    let candados_ok = f("--candados-ok");
    let hecho = cerrar_tras_merge(
        &root,
        &Merge {
            id,
            pr,
            sha,
            candados_ok,
        },
    );
    match &hecho {
        Ok(v) => println!("{v}"),
        Err(e) => eprintln!("error: {e}"),
    }
    2 * i32::from(hecho.is_err())
}
