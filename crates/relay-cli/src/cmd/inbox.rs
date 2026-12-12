//! Native `relay inbox send|leer|ack|check|retract` (RUST-30): the only writer of mailboxes.
//!
//! Same flags as `inbox.py`, plus `--payload-json` for the Python bridge.
//! The clock is injected via `RELAY_INBOX_CUANDO` (tests) or `relay-core::Sistema`.

use crate::inbox_encargo::{self as encargo, Encargo};
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_notify::mailbox::{check, mailboxes, token_delivered, Mailbox, SendRequest};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Value flags and boolean flags of `inbox.py`.
const VALUE_FLAGS: &[&str] = &[
    "--to",
    "--from",
    "--msg",
    "--ticket",
    "--pedido",
    "--event",
    "--sesion",
    "--actor",
    "--max-hours",
    "--payload-json",
    "--re",
    "--objeto",
    "--buzon",
    "--mid",
    "--por",
];
const BOOL_FLAGS: &[&str] = &["--todos", "--closers"];

struct Args {
    pos: Vec<String>,
    flags: HashMap<String, String>,
    booleans: HashSet<String>,
}

fn parse_args(args: &[String]) -> Args {
    let mut out = Args {
        pos: Vec::new(),
        flags: HashMap::new(),
        booleans: HashSet::new(),
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if VALUE_FLAGS.contains(&a.as_str()) && i + 1 < args.len() {
            out.flags.insert(a.clone(), args[i + 1].clone());
            i += 2;
        } else if BOOL_FLAGS.contains(&a.as_str()) {
            out.booleans.insert(a.clone());
            i += 1;
        } else {
            out.pos.push(a.clone());
            i += 1;
        }
    }
    out
}

/// Timestamp in `store.py::FMT` format so the `Sent` cell never changes.
pub fn bridge_now() -> String {
    let sistema = Sistema;
    if let Some(fixed) = sistema.var("RELAY_INBOX_CUANDO") {
        return fixed;
    }
    let iso = sistema.ahora().as_str().to_string();
    match iso.get(..16) {
        Some(minutes) => format!("{} +0000", minutes.replace('T', " ")),
        None => iso,
    }
}

fn root_of(args: &Args) -> Option<&str> {
    args.pos.first().map(String::as_str)
}

fn usage() -> i32 {
    eprintln!(
        "usage: relay inbox <send|leer|ack|check|retract|avisar|messages|mailboxes|reemplazar> [root ...]"
    );
    2
}

fn fail(reason: &str) -> i32 {
    eprintln!("relay inbox: {reason}");
    1
}

/// `--to PO` is the role, not a mailbox name: it goes to the mailbox the
/// project declares for `po` (`[roles.po] buzon`), so a project whose PO is
/// another mailbox (agent-relay: `claude`) never leaves a message in a
/// `PO.md` nobody reads. Any other name, or no declaration, stays as is.
fn po_alias(root: &Path, to: &str) -> String {
    if to != relay_config::roles::PO_POR_DEFECTO {
        return to.to_string();
    }
    relay_engine::avisos_real::buzon_de_rol(root, "po").unwrap_or_else(|| to.to_string())
}

/// `send`: positional text or `--msg` (not both), plus `--to` and `--from`.
fn send(args: &Args) -> i32 {
    let Some(root) = root_of(args) else {
        return usage();
    };
    let Some(to) = args.flags.get("--to") else {
        return usage();
    };
    let Some(sender) = args.flags.get("--from") else {
        return usage();
    };
    let text = match (args.flags.get("--msg"), args.pos.get(1)) {
        (Some(msg), None) => msg,
        (None, Some(text)) => text,
        _ => return usage(),
    };
    let ticket = args
        .flags
        .get("--ticket")
        .or_else(|| args.flags.get("--pedido"))
        .map_or("", String::as_str);
    let request = SendRequest {
        sender,
        text,
        when: &bridge_now(),
        ticket,
        event: args.flags.get("--event").map(String::as_str),
    };
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    let to = &po_alias(&resolved, to);
    let obl = Encargo {
        re: args.flags.get("--re").map(String::as_str),
        objeto: args.flags.get("--objeto").map(String::as_str),
    };
    if let Err(e) = relay_engine::destinatario_envio::validar_para_envio(&resolved, to) {
        // OBLIGACION-DEV-TERMINADO: a `--re` reply to a terminated dev never
        // delivers, but it closes the obligation it answers.
        if let Some(re) = obl.re {
            match encargo::cerrar_para_terminado(&resolved, to, sender, re, request.when) {
                Ok(Some(linea)) => {
                    println!("{linea}");
                    return 0;
                }
                Ok(None) => {}
                Err(db) => return fail(&db),
            }
        }
        return fail(&e);
    }
    if let Err(e) = encargo::validar(&resolved, to, &request, &obl) {
        return fail(&e);
    }
    match Mailbox::new(&resolved, to).and_then(|b| b.send(&request)) {
        Ok(result) => {
            if let Err(e) = encargo::registrar(&resolved, to, &request, &result, &obl) {
                eprintln!("relay inbox: {e}");
            }
            if relay_avisos::ruteo::despierta(text, sender) {
                despertar(resolved.to_string_lossy().as_ref(), to);
            }
            println!("{}", result.id);
            0
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// DESPERTAR-POR-EVENTO: the native send wakes the addressee like
/// `messaging.store.send` did (`relay despertar <root> <to>`, detached).
/// The Python path still owns the waiting and the per-mailbox lock; under
/// the suite (`SCRUM_TEST_REPO`) nothing is launched.
fn despertar(root: &str, to: &str) {
    if std::env::var("SCRUM_TEST_REPO").is_ok_and(|v| !v.trim().is_empty()) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["despertar", root, to])
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let _ = cmd.spawn();
}

/// `retract`: close what the sender opened by mistake (NO-ACK-NEEDED).
/// `relay inbox retract <root> <M-NNN> --from <sender> <reason>`: only an
/// open `[encargo]` sent by `sender` closes, with
/// `cierre = "retirado: <reason>"`. Nothing is written to any mailbox.
fn retract(args: &Args) -> i32 {
    let (Some(root), Some(id)) = (args.pos.first(), args.pos.get(1)) else {
        return usage();
    };
    let Some(sender) = args.flags.get("--from") else {
        return usage();
    };
    let motivo = args
        .flags
        .get("--msg")
        .cloned()
        .unwrap_or_else(|| args.pos[2..].join(" "));
    if id.trim().is_empty() || sender.trim().is_empty() || motivo.trim().is_empty() {
        return usage();
    }
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    let base = match relay_log::conectar(&relay_log::ruta_db(&resolved)) {
        Ok(b) => b,
        Err(e) => return fail(&e.to_string()),
    };
    match relay_log::compromiso::retirar(&base, sender, id, motivo.trim(), &bridge_now()) {
        Ok(true) => {
            println!("{id}");
            0
        }
        Ok(false) => fail(&format!(
            "retract {id}: no open obligation {id} sent by {sender}"
        )),
        Err(e) => fail(&e.to_string()),
    }
}

/// `leer` (alias `read`): unread rows, or all of them with `--todos`.
fn read(args: &Args) -> i32 {
    let (Some(root), Some(pm)) = (root_of(args), args.pos.get(1)) else {
        return usage();
    };
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    if args.booleans.contains("--closers") {
        return closers(&resolved, pm);
    }
    match Mailbox::new(&resolved, pm).and_then(|b| b.read(args.booleans.contains("--todos"))) {
        Ok(text) => {
            crate::inbox_traza::marcar_vistos(&resolved, pm, &bridge_now());
            println!("{text}");
            0
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// `read --closers`: unread `[respuesta]` ids that already closed an
/// obligation of `pm`. A wake-up hook skips them: they are recorded and shown
/// with the next message that does need action.
fn closers(inbox: &Path, pm: &str) -> i32 {
    let mensajes = match Mailbox::new(inbox, pm).and_then(|b| b.messages()) {
        Ok(m) => m,
        Err(e) => return fail(&e.to_string()),
    };
    let ruta = relay_log::ruta_db(inbox);
    if !ruta.exists() {
        return 0;
    }
    let cierran = match relay_log::conectar(&ruta)
        .and_then(|base| relay_log::compromiso::respuestas_que_cierran(&base, pm))
    {
        Ok(ids) => ids,
        Err(e) => return fail(&e.to_string()),
    };
    for m in mensajes {
        if m.unread() && m.text.starts_with("[respuesta]") && cierran.contains(&m.id) {
            println!("{}", m.id);
        }
    }
    0
}

/// `messages`: every row of a mailbox as JSON (RUST-93B2-HUBS-OPS B4).
///
/// `relay inbox messages <root> <mailbox>` prints
/// `{"messages":[{id,sender,sent,text,unread,epoch}]}`: the live case of
/// `sweep/skill_sync`, which stops importing `messaging.mailbox` for it.
/// `epoch` is the `FMT` timestamp in seconds (null when the cell has no
/// parsable date), so no caller parses dates in Python anymore.
fn messages(args: &Args) -> i32 {
    let (Some(root), Some(pm)) = (root_of(args), args.pos.get(1)) else {
        return usage();
    };
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    match Mailbox::new(&resolved, pm).and_then(|b| b.messages()) {
        Ok(rows) => {
            let out: Vec<Value> = rows
                .iter()
                .map(|m| {
                    json!({
                        "id": m.id,
                        "sender": m.sender,
                        "sent": m.sent,
                        "text": m.text,
                        "unread": m.unread(),
                        "epoch": relay_notify::mailbox::seconds(&m.sent),
                    })
                })
                .collect();
            println!("{}", json!({ "messages": out }));
            0
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// `mailboxes`: every mailbox of an inbox as JSON (RUST-93B2-HUBS-OPS B4).
///
/// `relay inbox mailboxes <root>` prints `{"mailboxes":[...]}`: the live
/// case of `sweep/skill_sync`, without `messaging.mailbox` in Python.
fn mailboxes_cli(args: &Args) -> i32 {
    let Some(root) = root_of(args) else {
        return usage();
    };
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    match mailboxes(&resolved) {
        Ok(names) => {
            println!("{}", json!({ "mailboxes": names }));
            0
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// `reemplazar`: mark the previous skill row read and note the new one.
///
/// `relay inbox reemplazar <root> --buzon B --mid M --por N`: the live case
/// of `sweep/skill_sync` (`ruteo.reemplazar`), served by
/// [`relay_avisos::envio::reemplazar`] without `messaging.routing` in Python.
fn reemplazar(args: &Args) -> i32 {
    let (Some(root), Some(buzon), Some(mid), Some(por)) = (
        root_of(args),
        args.flags.get("--buzon"),
        args.flags.get("--mid"),
        args.flags.get("--por"),
    ) else {
        return usage();
    };
    if buzon.is_empty() || mid.is_empty() || por.is_empty() {
        return usage();
    }
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    let mut anterior = Map::new();
    anterior.insert("buzon".into(), Value::String(buzon.clone()));
    anterior.insert("mid".into(), Value::String(mid.clone()));
    relay_avisos::envio::reemplazar(&resolved, &anterior, por, &bridge_now());
    println!("ok");
    0
}
fn ack(args: &Args) -> i32 {
    let (Some(root), Some(pm)) = (root_of(args), args.pos.get(1)) else {
        return usage();
    };
    let ids: Vec<String> = args.pos[2..].to_vec();
    if ids.is_empty() {
        return usage();
    }
    let actor = args
        .flags
        .get("--actor")
        .cloned()
        .unwrap_or_else(|| args.flags.get("--sesion").cloned().unwrap_or_default());
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    match Mailbox::new(&resolved, pm).and_then(|b| b.ack(&ids, &bridge_now(), &actor)) {
        Ok(missing) => {
            if missing.is_empty() {
                println!("ok");
                0
            } else {
                eprintln!("not found: {}", missing.join(" "));
                2
            }
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// `check`: duplicates, unreadable dates and notices older than the threshold.
fn check_cli(args: &Args) -> i32 {
    let Some(root) = root_of(args) else {
        return usage();
    };
    let max_hours = args
        .flags
        .get("--max-hours")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(4.0);
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    match check(
        &resolved,
        max_hours,
        &bridge_now(),
        relay_core::entorno::agent_relay_dir().as_deref(),
    ) {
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
        Err(e) => fail(&e.to_string()),
    }
}

/// Bridge mode: `llamar("inbox send", payload)` -> JSON on stdout.
///
/// Payload keys stay in the shape the Python bridge already sends.
fn bridge_mode(args: &Args) -> i32 {
    let Some(raw) = args.flags.get("--payload-json") else {
        return usage();
    };
    let payload: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => return fail(&format!("--payload-json is not JSON ({e})")),
    };
    let field = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or("");
    let action = field("accion");
    let root = relay_core::inbox::resolve_inbox(Path::new(field("root")));
    let pm = field("pm");
    let result = match action {
        "send" => {
            let fallback = bridge_now();
            let when = field("when");
            let when = if when.is_empty() {
                fallback.as_str()
            } else {
                when
            };
            let request = SendRequest {
                sender: field("sender"),
                text: field("texto"),
                when,
                ticket: field("pedido"),
                event: payload.get("evento").and_then(Value::as_str),
            };
            let obl = Encargo {
                re: payload.get("re").and_then(Value::as_str),
                objeto: payload.get("objeto").and_then(Value::as_str),
            };
            if let Err(e) = relay_engine::destinatario_envio::validar_para_envio(&root, pm) {
                if let Some(re) = obl.re {
                    match encargo::cerrar_para_terminado(&root, pm, field("sender"), re, when) {
                        Ok(Some(linea)) => {
                            println!("{linea}");
                            return 0;
                        }
                        Ok(None) => {}
                        Err(db) => return fail(&db),
                    }
                }
                return fail(&e);
            }
            if let Err(e) = encargo::validar(&root, pm, &request, &obl) {
                return fail(&e);
            }
            Mailbox::new(&root, pm)
                .and_then(|b| b.send(&request))
                .map(|r| {
                    if let Err(e) = encargo::registrar(&root, pm, &request, &r, &obl) {
                        eprintln!("relay inbox: {e}");
                    }
                    json!({ "id": r.id, "duplicado": r.duplicated })
                })
        }
        "leer" | "read" => Mailbox::new(&root, pm)
            .and_then(|b| {
                b.read(
                    payload
                        .get("todos")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                )
            })
            .map(|text| json!({ "texto": text })),
        "ack" => {
            let ids: Vec<String> = payload
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Mailbox::new(&root, pm)
                .and_then(|b| b.ack(&ids, field("when"), field("actor")))
                .map(|missing| json!({ "faltan": missing }))
        }
        "check" => {
            let max_hours = payload
                .get("max_horas")
                .and_then(Value::as_f64)
                .unwrap_or(4.0);
            let casa = payload
                .get("casa")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .or_else(relay_core::entorno::agent_relay_dir);
            check(&root, max_hours, field("cuando"), casa.as_deref())
                .map(|flags| json!({ "flags": flags }))
        }
        "buzones" => mailboxes(&root).map(|n| json!({ "buzones": n })),
        "delivered" => token_delivered(
            &root,
            field("po"),
            field("token"),
            payload
                .get("todos")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )
        .map(|d| json!({ "delivered": d })),
        _ => return fail(&format!("unknown action: {action:?}")),
    };
    match result {
        Ok(value) => {
            println!("{value}");
            0
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// Native subcommand entry point.
/// True when `relay inbox <args>` is served natively; anything else is routed
/// to Python with argv intact.
/// `relay inbox` with no action or `--help`: the native usage (the Python
/// help it fell to listed neither `lanzar` nor `retract`).
pub const AYUDA: &str = "usage: relay inbox <action> <inbox> ...

One mailbox per PM so they can tell each other what they need to know
(references/inbox.md).

  send <inbox> --from X --to Y [--re M-N] [--objeto ticket:ID] \"[label] text\"
  read <inbox> <mailbox>            unread messages of a mailbox
  messages <inbox> <mailbox>        every row of a mailbox, as JSON
  mailboxes <inbox>                 every mailbox, as JSON
  reemplazar <inbox> --buzon B --mid M --por N
                                    mark M read, noting its replacement N
  ack <inbox> <mailbox> M-N...      mark as read, after acting
  check <inbox>                     messages left unread
  retract <inbox> M-N               withdraw an open [encargo]
  traza <inbox> <mailbox> M-N       where a message got: written, decision, wake, seen, read
  lanzar <inbox> --pm PM-x --ticket ID --prompt <path> --repo <app> [--retry --causa CAUSA] [--linea L]
                                    queue a dev; the launcher starts it, never by hand
  pending | hook | registrar        (still routed to Python)
";

fn es_ayuda(args: &[String]) -> bool {
    matches!(
        args.first().map(String::as_str),
        None | Some("-h" | "--help" | "help")
    )
}

pub fn is_native(args: &[String]) -> bool {
    let parsed = parse_args(args);
    es_ayuda(args)
        || parsed.flags.contains_key("--payload-json")
        || matches!(
            parsed.pos.first().map(String::as_str),
            Some(
                "send"
                    | "leer"
                    | "read"
                    | "ack"
                    | "check"
                    | "retract"
                    | "relevada"
                    | "lanzar"
                    | "traza"
                    | "avisar"
                    | "messages"
                    | "mailboxes"
                    | "reemplazar"
            )
        )
}

pub fn run(args: &[String]) -> i32 {
    if es_ayuda(args) {
        print!("{AYUDA}");
        return 0;
    }
    if args.first().map(String::as_str) == Some("lanzar") {
        return crate::inbox_lanzar::run(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("avisar") {
        return crate::inbox_avisar::run(&args[1..]);
    }
    let mut args = parse_args(args);
    if args.flags.contains_key("--payload-json") {
        return bridge_mode(&args);
    }
    let action = args.pos.first().cloned();
    if !args.pos.is_empty() {
        args.pos.remove(0);
    }
    match action.as_deref() {
        Some("send") => send(&args),
        Some("leer") | Some("read") => read(&args),
        Some("messages") => messages(&args),
        Some("mailboxes") => mailboxes_cli(&args),
        Some("reemplazar") => reemplazar(&args),
        Some("ack") => ack(&args),
        Some("check") => check_cli(&args),
        Some("retract") => retract(&args),
        Some("traza") => match (args.pos.first(), args.pos.get(1), args.pos.get(2)) {
            (Some(root), Some(buzon), Some(id)) => crate::inbox_traza::run(root, buzon, id),
            _ => usage(),
        },
        Some("relevada") => match (args.pos.first(), args.flags.get("--sesion")) {
            (Some(root), Some(sesion)) => crate::inbox_relevada::run(root, sesion),
            _ => usage(),
        },
        _ => usage(),
    }
}
