//! `relay inbox relevada <root> --sesion <id>`.
//!
//! Whether a PM/PO session was replaced: prints `relevada <mailbox>
//! <current>`, `vigente <mailbox>` or `ajena`. The registry decides
//! (`relay_avisos::identidad::desde_sesion`); this only gathers the claims:
//! the environment, the session title and the last own mailbox read. The
//! opencode guard runs it before every mutating command of a PM, so it must
//! stay a single short process.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use crate::texto_usuario::texto_usuario;
use relay_avisos::identidad::{destinatario_de, plain, resolver_y_anotar, Resolucion};
use relay_core::entorno::Entorno;
use relay_harness::reclamo::Contexto;
use relay_harness::sesion::Opencode;
use serde_json::Value;

/// A mailbox with a managed session: the PO, or a declared mailbox of a
/// role with a session (`po`, `tecnica`).
fn gestionado(root: &Path, buzon: &str) -> bool {
    if buzon.is_empty() {
        return false;
    }
    if relay_config::buzon_de_rol_en(root, "po").as_deref() == Some(buzon) {
        return true;
    }
    let config = relay_engine::avisos_real::config_de(root);
    relay_config::roles::es_pm(buzon, &config)
}

/// Sessions the registry knows (current or replaced): only their title
/// claims, as the harness port listed them.
fn conocidas(root: &Path) -> Vec<String> {
    let Ok(texto) = std::fs::read_to_string(root.join(relay_avisos::identidad::REGISTRO_SESIONES))
    else {
        return Vec::new();
    };
    let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&texto) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for entrada in mapa.values() {
        for clave in ["id", "replaces"] {
            if let Some(id) = entrada.get(clave).and_then(Value::as_str) {
                ids.push(id.to_string());
            }
        }
        // IDENTIDAD-AGENTE: every member of the lineage counts as known, so
        // a session after `/clear` still trusts its own title.
        if let Some(ids_linaje) = entrada.get("sesiones").and_then(Value::as_array) {
            ids.extend(
                ids_linaje
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string),
            );
        }
    }
    ids
}

/// Shell commands one stored message ran (`content[].state.input.command`).
pub(crate) fn comandos(data: &str) -> Vec<String> {
    let Ok(valor) = serde_json::from_str::<Value>(data) else {
        return Vec::new();
    };
    valor
        .get("content")
        .and_then(Value::as_array)
        .map(|partes| {
            partes
                .iter()
                .filter_map(|c| c.pointer("/state/input/command").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Next shell token after `s` (quoted or bare) and the rest.
fn ficha(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    let mut chars = s.chars();
    match chars.next()? {
        q @ ('"' | '\'') => {
            let fin = s[1..].find(q)? + 2;
            Some((&s[..fin], &s[fin..]))
        }
        _ => {
            let fin = s.find(char::is_whitespace).unwrap_or(s.len());
            Some((&s[..fin], &s[fin..]))
        }
    }
}

/// `resto` after `inbox` when it is the native `relay inbox` shape: the
/// previous word is `relay` (bare or as a path), so a bare inbox path
/// never matches.
fn tras_relay(cmd: &str, i: usize) -> Option<&str> {
    let previo = cmd[..i].trim_end();
    let token = previo.split_whitespace().next_back()?;
    let base = token
        .trim_matches(['"', '\''])
        .rsplit('/')
        .next()
        .unwrap_or("");
    if base != "relay" {
        return None;
    }
    let resto = &cmd[i + "inbox".len()..];
    resto.strip_prefix(char::is_whitespace)
}

/// Every `relay inbox read <root> <pm>` in `cmd`, as (root, pm).
fn lecturas(cmd: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (i, _) in cmd.match_indices("inbox") {
        let Some(resto) = tras_relay(cmd, i) else {
            continue;
        };
        let Some(resto) = resto.strip_prefix("read") else {
            continue;
        };
        if !resto.starts_with(char::is_whitespace) {
            continue;
        }
        let Some((raiz, resto)) = ficha(resto) else {
            continue;
        };
        if !resto.starts_with(char::is_whitespace) {
            continue;
        }
        let resto = resto.trim_start();
        let fin = resto
            .find(|c: char| !relay_core::texto::es_palabra_extendida(c))
            .unwrap_or(resto.len());
        if fin > 0 {
            out.push((raiz.to_string(), resto[..fin].to_string()));
        }
    }
    out
}

/// Names a session signs its sends with (`relay inbox send … --from <name>`).
pub(crate) fn firmas(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, _) in cmd.match_indices("inbox") {
        let Some(resto) = tras_relay(cmd, i) else {
            continue;
        };
        let resto = resto.trim_start();
        let Some(resto) = resto.strip_prefix("send") else {
            continue;
        };
        if resto.starts_with(relay_core::texto::es_palabra_extendida) {
            continue;
        }
        let tramo = &resto[..resto.find(['\n', ';', '&', '|']).unwrap_or(resto.len())];
        let Some(j) = tramo.find("--from") else {
            continue;
        };
        let valor = tramo[j + "--from".len()..]
            .trim_start_matches(|c: char| c == '=' || c.is_whitespace())
            .trim_start_matches(['"', '\'']);
        let fin = valor
            .find(|c: char| !relay_core::texto::es_palabra_extendida(c))
            .unwrap_or(valor.len());
        if fin > 0 {
            out.push(plain(&valor[..fin]));
        }
    }
    out
}

/// The last own mailbox the session read (`_buzon_por_sesion`): a read of
/// someone else's mailbox does not count once the session has an identity.
fn ultima_lectura(root: &Path, ctx: &Contexto) -> Option<String> {
    let primera = ctx
        .primera
        .as_deref()
        .map(texto_usuario)
        .unwrap_or_default();
    let ultima = ctx.ultima.as_deref().map(texto_usuario).unwrap_or_default();
    let prompt = if primera.is_empty() { ultima } else { primera };
    let mut permitidos: Vec<String> = destinatario_de(&prompt).into_iter().collect();
    for fila in &ctx.firmantes {
        for cmd in comandos(fila) {
            if cmd.contains("--from") {
                permitidos.extend(firmas(&cmd));
            }
        }
    }
    let real = relay_core::fs::canonical(root).unwrap_or_else(|_| root.to_path_buf());
    let cajas: Vec<String> = std::fs::read_dir(root)
        .map(|it| {
            it.filter_map(Result::ok)
                .filter_map(|e| {
                    e.file_name()
                        .to_str()
                        .and_then(|n| n.strip_suffix(".md"))
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    let cmds: Vec<String> = ctx.lecturas.iter().flat_map(|f| comandos(f)).collect();
    for cmd in cmds.iter().rev() {
        for (raiz, pm) in lecturas(cmd).into_iter().rev() {
            let pm = plain(&pm);
            if !cajas.contains(&pm) {
                continue;
            }
            if !permitidos.is_empty() && !permitidos.contains(&pm) {
                continue;
            }
            let raiz = raiz.trim_matches(['"', '\'']);
            let expandida = match raiz.strip_prefix("~/") {
                Some(resto) if let Some(casa) = relay_core::entorno::casa() => casa.join(resto),
                _ => PathBuf::from(raiz),
            };
            let ruta = Path::new(&ctx.directorio).join(expandida);
            let ruta = relay_core::fs::canonical(&ruta).unwrap_or(ruta);
            let nombrada = relay_core::inbox::resolve_inbox(&ruta);
            let nombrada = relay_core::fs::canonical(&nombrada).unwrap_or(nombrada);
            if ruta == real || nombrada == real {
                return Some(pm);
            }
        }
    }
    None
}

/// Claims in order: environment, title, last own read; plus the token the
/// title carries (opencode serve shares one process, so no per-session env).
fn reclamos(root: &Path, sesion: &str, entorno: &dyn Entorno) -> (Vec<String>, Option<String>) {
    let mut out: Vec<String> = Vec::new();
    let mut suma = |b: String| {
        if gestionado(root, &b) && !out.contains(&b) {
            out.push(b);
        }
    };
    if let Some(env) = entorno.var("AGENT_RELAY_BUZON") {
        let env = plain(env.trim());
        if !env.is_empty() {
            suma(env);
        }
    }
    let Some(ctx) = Opencode::del_entorno(entorno).and_then(|o| o.contexto_reclamo(sesion)) else {
        return (out, None);
    };
    let token = ctx
        .titulo
        .as_deref()
        .and_then(relay_core::identidad::token_del_titulo);
    if conocidas(root).iter().any(|id| id == sesion) {
        if let Some(titulo) = ctx.titulo.as_deref() {
            let t = titulo.trim_start();
            let fin = t
                .find(|c: char| !relay_core::texto::es_palabra_extendida(c))
                .unwrap_or(t.len());
            let nombre = &t[..fin];
            if relay_config::es_nombre_po(nombre) {
                suma(plain(nombre));
            }
        }
    }
    if let Some(leido) = ultima_lectura(root, &ctx) {
        suma(leido);
    }
    (out, token)
}

/// Entry point: `relevada <root> --sesion <id>`. The root arrives already
/// resolved through the single chokepoint (`inbox` command), so this only
/// reads and never creates directories. The token comes from the agent's
/// environment or, in a shared server, from the session title; with it the
/// provider id is an attribute and a new one joins the lineage.
pub fn run(root: &Path, sesion: &str) -> i32 {
    let sesion = sesion.trim();
    let entorno = relay_core::entorno::Sistema;
    let resolucion = if sesion.is_empty() {
        Resolucion::Ajena
    } else {
        let (claims, token_titulo) = reclamos(root, sesion, &entorno);
        let token = relay_core::identidad::token_de(&entorno).or(token_titulo);
        match resolver_y_anotar(root, sesion, token.as_deref(), &claims) {
            Ok(resolucion) => resolucion,
            Err(_) => Resolucion::Ajena,
        }
    };
    match resolucion {
        Resolucion::Relevada { buzon, vigente } => println!("relevada {buzon} {vigente}"),
        Resolucion::Vigente { buzon, .. } => println!("vigente {buzon}"),
        Resolucion::Ajena => println!("ajena"),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::{comandos, firmas, lecturas};

    #[test]
    fn reads_and_signatures_parse_the_native_shape_only() {
        assert_eq!(
            lecturas("relay inbox read '/g/inbox' PM-rust; ls"),
            vec![("'/g/inbox'".to_string(), "PM-rust".to_string())]
        );
        assert!(lecturas("relay inbox reader /g PM-x").is_empty());
        assert_eq!(
            firmas("relay inbox send /g --to PO --from=PM-calidad \"[aviso] x\" | tee"),
            vec!["PM-calidad".to_string()]
        );
        assert!(firmas("relay inbox sender --from PM-x").is_empty());
    }

    /// Only string tool-input commands of content parts are collected.
    #[test]
    fn stored_message_commands_are_collected() {
        assert_eq!(
            comandos(
                r#"{"content":[{"state":{"input":{"command":"ls"}}},{"state":{}},"x",{"state":{"input":{"command":3}}}]}"#
            ),
            vec!["ls".to_string()]
        );
        assert!(comandos("not json").is_empty());
        assert!(comandos(r#"{"content":{}}"#).is_empty());
    }

    /// A tool part delivered as a one-part message (the shape
    /// `filas_normalizadas` produces) reads through the same `comandos`.
    #[test]
    fn normalized_part_commands_are_read_by_comandos() {
        assert_eq!(
            comandos(
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-sintetica"}}}]}"#
            ),
            vec!["relay inbox read '/g/inbox' PM-sintetica".to_string()]
        );
    }
}
