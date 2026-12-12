//! `relay inbox relevada <root> --sesion <id>` (SESSION-REPLACED, native).
//!
//! Whether a PM/PO session was replaced: prints `relevada <mailbox>
//! <current>`, `vigente <mailbox>` or `ajena`. The registry decides
//! (`relay_avisos::identidad::desde_sesion`); this only gathers the claims:
//! the environment, the session title and the last own mailbox read. The
//! opencode guard runs it before every mutating command of a PM, so it must
//! stay a single short process (the Python version spawned the binary once
//! per name it normalized and cost ~4 s of CPU per call).
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use relay_avisos::identidad::{desde_sesion, destinatario_de, plain, Registro, Resolucion};
use relay_core::entorno::Entorno;
use relay_harness::reclamo::Contexto;
use relay_harness::sesion::Opencode;
use serde_json::Value;

/// A mailbox with a managed session: a `PM-` line, the PO, or a declared
/// mailbox of a role with a session (`po`, `tecnica`).
fn gestionado(root: &Path, buzon: &str) -> bool {
    if buzon.is_empty() {
        return false;
    }
    if buzon.starts_with("PM-") {
        return true;
    }
    if relay_engine::avisos_real::buzon_de_rol(root, "po").as_deref() == Some(buzon) {
        return true;
    }
    let config = relay_engine::avisos_real::config_de(root);
    ["po", "tecnica"].iter().any(|rol| {
        config
            .roles
            .get(*rol)
            .and_then(|e| e.buzon.as_deref())
            .is_some_and(|b| b == buzon)
    })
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

/// Text the person wrote in one stored user message.
pub(crate) fn texto_usuario(data: &str) -> String {
    let Ok(valor) = serde_json::from_str::<Value>(data) else {
        return data.to_string();
    };
    if let Some(t) = valor.get("text").and_then(Value::as_str) {
        if !t.is_empty() {
            return t.to_string();
        }
    }
    valor
        .get("content")
        .and_then(Value::as_array)
        .map(|partes| {
            partes
                .iter()
                .filter_map(|c| c.get("text").and_then(Value::as_str))
                .collect::<String>()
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
/// previous word is `relay` (bare or as a path), so older `inbox.py` forms
/// and bare inbox paths never match.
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

pub(crate) fn expandir(ruta: &str) -> PathBuf {
    match (ruta.strip_prefix("~/"), relay_core::entorno::casa()) {
        (Some(resto), Some(casa)) => Path::new(&casa).join(resto),
        _ => PathBuf::from(ruta),
    }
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
    let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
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
            let ruta = Path::new(&ctx.directorio).join(expandir(raiz.trim_matches(['"', '\''])));
            let ruta = std::fs::canonicalize(&ruta).unwrap_or(ruta);
            let nombrada = relay_core::inbox::resolve_inbox(&ruta);
            let nombrada = std::fs::canonicalize(&nombrada).unwrap_or(nombrada);
            if ruta == real || nombrada == real {
                return Some(pm);
            }
        }
    }
    None
}

/// Claims in the Python order: environment, title, last own read.
fn reclamos(root: &Path, sesion: &str, entorno: &dyn Entorno) -> Vec<String> {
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
        return out;
    };
    if conocidas(root).iter().any(|id| id == sesion) {
        if let Some(titulo) = ctx.titulo.as_deref() {
            let t = titulo.trim_start();
            let fin = t
                .find(|c: char| !relay_core::texto::es_palabra_extendida(c))
                .unwrap_or(t.len());
            let nombre = &t[..fin];
            if nombre == "PO" || nombre.starts_with("PM-") {
                suma(plain(nombre));
            }
        }
    }
    if let Some(leido) = ultima_lectura(root, &ctx) {
        suma(leido);
    }
    out
}

/// Entry point: `relevada <root> --sesion <id>`.
pub fn run(root: &str, sesion: &str) -> i32 {
    let root = relay_core::inbox::resolve_inbox(Path::new(root));
    let sesion = sesion.trim();
    let entorno = relay_core::entorno::Sistema;
    let resolucion = if sesion.is_empty() {
        Resolucion::Ajena
    } else {
        match Registro::leer(&root) {
            Ok(registro) => desde_sesion(sesion, &reclamos(&root, sesion, &entorno), &registro),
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
    use super::{comandos, firmas, lecturas, texto_usuario};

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

    /// Characterization of the Python readers in the deleted
    /// `scripts/wakeup/sessions.py` (`_texto_usuario`, `_commands`):
    /// stored user-message text and the shell commands it ran.
    #[test]
    fn stored_message_text_and_commands_match_the_python_readers() {
        // `text` wins; an empty `text` falls back to the content parts.
        assert_eq!(
            texto_usuario(r#"{"text":"hola","content":[{"text":"x"}]}"#),
            "hola"
        );
        assert_eq!(
            texto_usuario(r#"{"text":"","content":[{"text":"a"},{"text":"b"},7]}"#),
            "ab"
        );
        // Not JSON: the raw row text, like the Python fallback.
        assert_eq!(texto_usuario("plain prompt"), "plain prompt");
        // JSON that is not an object reads as empty.
        assert_eq!(texto_usuario("[1,2]"), "");
        assert_eq!(texto_usuario("{}"), "");

        // Only string tool-input commands of content parts are collected.
        assert_eq!(
            comandos(
                r#"{"content":[{"state":{"input":{"command":"ls"}}},{"state":{}},"x",{"state":{"input":{"command":3}}}]}"#
            ),
            vec!["ls".to_string()]
        );
        assert!(comandos("not json").is_empty());
        assert!(comandos(r#"{"content":{}}"#).is_empty());
    }
}
