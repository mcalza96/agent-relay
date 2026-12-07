//! The `registrar-pr` presign hook (RUST-66 B): ports `prefirma.aplicar`,
//! `routing.marca_prefirma`, `texto_con_prefirma` and `devolucion_prefirma`.

use relay_avisos::envio::{enviar, Entorno, Envio};
use relay_core::ids::PedidoId;
use relay_git::arbol::Git;
use relay_request::recibo_escritor::{self, ruta_recibo, Cambio};
use relay_rules::presign::Salida;
use serde_json::{json, Map, Value};
use std::path::Path;

/// The ONLY mark that fits the mailbox (M-92207); details go to the receipt.
/// Without a real check (nothing found, nothing detailed) there is no mark.
pub fn marca(s: &Salida) -> Option<String> {
    if s.detalles.is_empty() && s.avisos.is_empty() && s.devoluciones.is_empty() {
        return None;
    }
    Some(match s.avisos.len() {
        0 => "prefirma: ok".to_string(),
        n => format!("prefirma: ok, {n} avisos"),
    })
}

/// Appends the compact mark with ` · `; one line, never details.
pub fn texto_con(texto: &str, s: &Salida) -> String {
    let Some(m) = marca(s) else {
        return texto.to_string();
    };
    let t = texto.trim();
    if t.is_empty() {
        m
    } else {
        format!("{t} · {m}")
    }
}

fn campo<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The PR returns to its PM with the literal finding; never to the PO.
pub fn devolucion(
    root: &Path,
    entry: &Value,
    data: &Value,
    s: &Salida,
    e: &dyn Entorno,
) -> Result<Option<String>, String> {
    if s.devoluciones.is_empty() {
        return Ok(None);
    }
    let pr = data.get("pr").and_then(Value::as_u64);
    let pr_txt = data.get("pr").map_or("None".to_string(), |v| match v {
        Value::String(t) => t.clone(),
        otro => otro.to_string(),
    });
    let texto = format!(
        "[bloqueo] prefirma: la PR #{pr_txt} vuelve al PM; {}",
        s.devoluciones.join(" · ")
    );
    let objeto = campo(data, "objeto").map_or(format!("#{pr_txt}"), str::to_string);
    let envio = Envio {
        clase: "tecnico",
        remitente: "registrar-pr",
        texto: &texto,
        ticket: campo(entry, "id"),
        pr,
        pm: campo(data, "pm").or_else(|| campo(entry, "pm")),
        objeto: Some(&objeto),
        head: campo(data, "pr_head").or_else(|| campo(data, "commit")),
        hecho: None,
    };
    enviar(root, &envio, e)
}

/// Runs the presign, records details and notices on the receipt (when it
/// exists) and, with findings that return the PR, sends it back to the PM
/// and answers `None`: the notice to the PO is not emitted.
pub fn aplicar(
    root: &Path,
    entry: &Value,
    data: &Value,
    git: &dyn Git,
    e: &dyn Entorno,
) -> Result<Option<Salida>, String> {
    let s = crate::prefirma::prefirma_de_pr(git, entry, data);
    if !(s.detalles.is_empty() && s.avisos.is_empty()) {
        if let Some(id) = campo(entry, "id") {
            let pid = PedidoId::nuevo(id).map_err(|x| format!("id inválido ({x})"))?;
            if ruta_recibo(root, &pid).is_file() {
                let mut datos = Map::new();
                datos.insert(
                    "prefirma".into(),
                    json!({"detalles": s.detalles, "avisos": s.avisos}),
                );
                let cambio = Cambio {
                    datos,
                    ..Cambio::default()
                };
                recibo_escritor::actualizar(root, id, &cambio, "registrar-pr")?;
            }
        }
    }
    if !s.devoluciones.is_empty() {
        devolucion(root, entry, data, &s, e)?;
        return Ok(None);
    }
    Ok(Some(s))
}
