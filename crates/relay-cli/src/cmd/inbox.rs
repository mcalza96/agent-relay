//! `relay inbox send|leer|ack|check` (RUST-30): única escritura de buzones.
//!
//! Mismos flags que `inbox.py`, más `--payload-json` para los puentes Python.
//! El reloj se inyecta con `RELAY_INBOX_CUANDO` (tests) o `relay-core::Sistema`.

use relay_notify::buzon::{buzones, check, Buzon, Envio};
use relay_core::entorno::{Entorno, Reloj, Sistema};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Flags con valor y flags booleanos de `inbox.py`.
const CON_VALOR: &[&str] = &[
    "--to", "--from", "--msg", "--ticket", "--pedido", "--evento", "--sesion",
    "--actor", "--max-hours", "--payload-json",
];
const BOOLEANOS: &[&str] = &["--todos", "--sin-barrido"];

struct Args {
    pos: Vec<String>,
    flags: HashMap<String, String>,
    booleanas: HashSet<String>,
}

fn parsear(args: &[String]) -> Args {
    let mut salida = Args {
        pos: Vec::new(),
        flags: HashMap::new(),
        booleanas: HashSet::new(),
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if CON_VALOR.contains(&a.as_str()) && i + 1 < args.len() {
            salida.flags.insert(a.clone(), args[i + 1].clone());
            i += 2;
        } else if BOOLEANOS.contains(&a.as_str()) {
            salida.booleanas.insert(a.clone());
            i += 1;
        } else {
            salida.pos.push(a.clone());
            i += 1;
        }
    }
    salida
}

/// Hora en el formato de `store.py::FMT`, para que la celda `Sent` no cambie.
fn cuando() -> String {
    let sistema = Sistema;
    if let Some(fijo) = sistema.var("RELAY_INBOX_CUANDO") {
        return fijo;
    }
    let iso = sistema.ahora().as_str().to_string();
    match iso.get(..16) {
        Some(minutos) => format!("{} +0000", minutos.replace('T', " ")),
        None => iso,
    }
}

fn raiz_de(args: &Args) -> Option<&str> {
    args.pos.first().map(String::as_str)
}

fn usar() -> i32 {
    eprintln!("uso: relay inbox <send|leer|ack|check> [root ...]");
    2
}

fn fallar(motivo: &str) -> i32 {
    eprintln!("relay inbox: {motivo}");
    1
}

/// `send`: texto posicional o `--msg` (no ambos), `--to` y `--from`.
fn send(args: &Args) -> i32 {
    let Some(root) = raiz_de(args) else {
        return usar();
    };
    let Some(to) = args.flags.get("--to") else {
        return usar();
    };
    let Some(sender) = args.flags.get("--from") else {
        return usar();
    };
    let texto = match (args.flags.get("--msg"), args.pos.get(1)) {
        (Some(msg), None) => msg,
        (None, Some(texto)) => texto,
        _ => return usar(),
    };
    let pedido = args
        .flags
        .get("--pedido")
        .or_else(|| args.flags.get("--ticket"))
        .map_or("", String::as_str);
    let envio = Envio {
        sender,
        texto,
        when: &cuando(),
        pedido,
        evento: args.flags.get("--evento").map(String::as_str),
    };
    match Buzon::nuevo(Path::new(root), to).and_then(|b| b.send(&envio)) {
        Ok(respuesta) => {
            println!("{}", respuesta.id);
            0
        }
        Err(e) => fallar(&e.to_string()),
    }
}

/// `leer` (alias `read`): mensajes no leídos, o todos con `--todos`.
fn leer(args: &Args) -> i32 {
    let (Some(root), Some(pm)) = (raiz_de(args), args.pos.get(1)) else {
        return usar();
    };
    match Buzon::nuevo(Path::new(root), pm).and_then(|b| b.leer(args.booleanas.contains("--todos"))) {
        Ok(texto) => {
            println!("{texto}");
            0
        }
        Err(e) => fallar(&e.to_string()),
    }
}

/// `ack`: marca leídos; imprime `not found:` si algún ID no existía.
fn ack(args: &Args) -> i32 {
    let (Some(root), Some(pm)) = (raiz_de(args), args.pos.get(1)) else {
        return usar();
    };
    let ids: Vec<String> = args.pos[2..].to_vec();
    if ids.is_empty() {
        return usar();
    }
    let actor = args
        .flags
        .get("--actor")
        .cloned()
        .unwrap_or_else(|| args.flags.get("--sesion").cloned().unwrap_or_default());
    match Buzon::nuevo(Path::new(root), pm).and_then(|b| {
        b.ack(&ids, &cuando(), &actor)
    }) {
        Ok(faltan) => {
            if faltan.is_empty() {
                println!("ok");
                0
            } else {
                eprintln!("not found: {}", faltan.join(" "));
                2
            }
        }
        Err(e) => fallar(&e.to_string()),
    }
}

/// `check`: duplicados, fechas ilegibles y avisos sin leer demasiado viejos.
fn check_cli(args: &Args) -> i32 {
    let Some(root) = raiz_de(args) else {
        return usar();
    };
    let max_horas = args
        .flags
        .get("--max-hours")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(4.0);
    match check(Path::new(root), max_horas, &cuando()) {
        Ok(flags) => {
            for f in &flags {
                println!("FLAG {f}");
            }
            if flags.is_empty() {
                println!("ok");
                0
            } else {
                1
            }
        }
        Err(e) => fallar(&e.to_string()),
    }
}

/// Modo puente: `llamar("inbox send", payload)` → JSON por stdout.
fn plano(args: &Args) -> i32 {
    let Some(crudo) = args.flags.get("--payload-json") else {
        return usar();
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(v) => v,
        Err(e) => return fallar(&format!("--payload-json no es JSON ({e})")),
    };
    let texto = |clave: &str| payload.get(clave).and_then(Value::as_str).unwrap_or("");
    let accion = texto("accion");
    let root = Path::new(texto("root"));
    let pm = texto("pm");
    let resultado = match accion {
        "send" => {
            let fijado = cuando();
            let when = texto("when");
            let when = if when.is_empty() { fijado.as_str() } else { when };
            let envio = Envio {
                sender: texto("sender"),
                texto: texto("texto"),
                when,
                pedido: texto("pedido"),
                evento: payload.get("evento").and_then(Value::as_str),
            };
            Buzon::nuevo(root, pm)
                .and_then(|b| b.send(&envio))
                .map(|r| json!({ "id": r.id, "duplicado": r.duplicado }))
        }
        "leer" | "read" => Buzon::nuevo(root, pm)
            .and_then(|b| b.leer(payload.get("todos").and_then(Value::as_bool).unwrap_or(false)))
            .map(|texto| json!({ "texto": texto })),
        "ack" => {
            let ids: Vec<String> = payload
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            Buzon::nuevo(root, pm)
                .and_then(|b| b.ack(&ids, texto("when"), texto("actor")))
                .map(|faltan| json!({ "faltan": faltan }))
        }
        "check" => {
            let max_horas = payload
                .get("max_horas")
                .and_then(Value::as_f64)
                .unwrap_or(4.0);
            check(root, max_horas, texto("cuando"))
                .map(|flags| json!({ "flags": flags }))
        }
        "buzones" => buzones(root).map(|n| json!({ "buzones": n })),
        _ => return fallar(&format!("accion desconocida: {accion:?}")),
    };
    match resultado {
        Ok(valor) => {
            println!("{valor}");
            0
        }
        Err(e) => fallar(&e.to_string()),
    }
}

/// Punto de entrada del subcomando nativo.
pub fn ejecutar(args: &[String]) -> i32 {
    let mut args = parsear(args);
    if args.flags.contains_key("--payload-json") {
        return plano(&args);
    }
    let accion = args.pos.first().cloned();
    if !args.pos.is_empty() {
        args.pos.remove(0);
    }
    match accion.as_deref() {
        Some("send") => send(&args),
        Some("leer") | Some("read") => leer(&args),
        Some("ack") => ack(&args),
        Some("check") => check_cli(&args),
        _ => usar(),
    }
}
