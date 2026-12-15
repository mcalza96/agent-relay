//! Native `relay inbox send|leer|ack|check|retract`: the only writer of
//! mailboxes. The stamp clock is injected via `RELAY_INBOX_CUANDO`
//! (tests) or `relay-core::Sistema` (see `crate::salida::ahora_sello`).

use crate::inbox_encargo::{self as encargo, Encargo};
use relay_core::entorno::exe_real;
use relay_notify::mailbox::{check, mailboxes, Mailbox, SendRequest};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Value flags and boolean flags of `relay inbox`.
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
    "--re",
    "--objeto",
    "--buzon",
    "--mid",
    "--por",
    "--pide",
    "--head",
    "--comando",
];
const BOOL_FLAGS: &[&str] = &["--todos", "--closers", "--silenciosos"];
const USO: &str = "usage: relay inbox <send|leer|ack|check|retract|avisar|messages|mailboxes|reemplazar> [root ...]";

type Args = crate::args::Parseados;

fn parsear(args: &[String]) -> Args {
    crate::args::parsear(args, VALUE_FLAGS, BOOL_FLAGS, Some("--reemplazo"), &[])
}

fn root_of(args: &Args) -> Option<&str> {
    args.pos.first().map(String::as_str)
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

/// `send --pide <tipo> --ticket <ID> [--head <SHA>] [--reemplazo <test::nombre>]… "<motivo>"`:
/// the sender names only the type, with no `--to`. Validation and the
/// destination come from `relay_avisos::autorizacion` (`validar` refuses an
/// unknown type — `--pide files` included — a missing ticket or motive;
/// `destino` resolves the mailbox holding `autoriza:<tipo>`, and
/// `candados-ok` without replacements). With no destination the request
/// goes to the owner's assistant (`al-dueno`, fail-closed), never assumed
/// authorized. The fixed mark carries type, ticket, head, sender and
/// motive, plus the replacements when declared.
fn send_pide(args: &Args, resolved: PathBuf) -> i32 {
    let Some(pide) = args.flags.get("--pide") else {
        return crate::salida::uso(USO);
    };
    let Some(sender) = args.flags.get("--from") else {
        return crate::salida::uso(USO);
    };
    // The motive is the positional text (every remaining word, so the form
    // `registrar-pr` prints runs as-is) or `--msg`, never both.
    let motivo: Option<String> = match (args.flags.get("--msg"), args.pos.get(1)) {
        (Some(msg), None) => Some(msg.clone()),
        (None, Some(_)) => Some(args.pos[1..].join(" ")),
        (None, None) => None,
        (Some(_), Some(_)) => return crate::salida::uso(USO),
    };
    let ticket = args
        .flags
        .get("--ticket")
        .or_else(|| args.flags.get("--pedido"))
        .map(String::as_str);
    let (tipo, ticket, motivo) =
        match relay_avisos::autorizacion::validar(pide, ticket, motivo.as_deref()) {
            Ok(validado) => validado,
            Err(denegado) => {
                eprintln!("relay inbox: {denegado}");
                return 2;
            }
        };
    let con_autoriza = relay_engine::decision_dueno::roles_con_autoriza(
        &format!("autoriza:{}", tipo.nombre()),
        &resolved,
    );
    let reemplazos: Vec<&str> = args.multiples.iter().map(String::as_str).collect();
    let destino =
        relay_avisos::autorizacion::destino(tipo, &reemplazos, &con_autoriza).map(str::to_string);
    let head = args.flags.get("--head").map_or("-", String::as_str);
    let motivo_plano: String = motivo.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut fija = format!(
        "autorizacion tipo={} ticket={} head={} PM={} motivo={}",
        tipo.nombre(),
        ticket,
        head,
        sender,
        motivo_plano
    );
    if !args.multiples.is_empty() {
        fija.push_str(&format!(" · reemplazos: {}", args.multiples.join("; ")));
    }
    let (clase, texto, pm) = match destino {
        Some(destino) => ("autorizacion", format!("[encargo] {fija}"), Some(destino)),
        None => {
            let mut texto = format!("[al-dueño] {fija}");
            if tipo == relay_avisos::autorizacion::Tipo::CandadosOk && args.multiples.is_empty() {
                texto.push_str(" (sin reemplazo por assert borrado)");
            }
            if tipo == relay_avisos::autorizacion::Tipo::Tope {
                texto.push_str(
                    " (pide mover la lógica a un módulo nuevo o agregar el archivo \
                     nuevo a Files; no se sube el tope de frontera.txt)",
                );
            }
            ("al-dueno", texto, None)
        }
    };
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: resolved.clone(),
        relay: crate::alarma::relay_para_despertar(),
    };
    let envio = relay_avisos::envio::Envio {
        clase,
        remitente: sender,
        texto: &texto,
        ticket: Some(&ticket),
        pr: None,
        pm: pm.as_deref(),
        objeto: None,
        head: None,
        hecho: None,
    };
    match relay_avisos::envio::enviar(&resolved, &envio, &entorno) {
        Ok(Some(mid)) => {
            println!("{mid}");
            0
        }
        Ok(None) => 0,
        Err(e) => crate::salida::falla("relay inbox", &e),
    }
}

/// `send`: positional text or `--msg` (not both), plus `--to` and `--from`.
fn send(args: &Args, resolved: PathBuf) -> i32 {
    if root_of(args).is_none() {
        return crate::salida::uso(USO);
    }
    if args.flags.contains_key("--pide") {
        return send_pide(args, resolved);
    }
    let Some(to) = args.flags.get("--to") else {
        return crate::salida::uso(USO);
    };
    let Some(sender) = args.flags.get("--from") else {
        return crate::salida::uso(USO);
    };
    let text = match (args.flags.get("--msg"), args.pos.get(1)) {
        (Some(msg), None) => msg,
        (None, Some(text)) => text,
        _ => return crate::salida::uso(USO),
    };
    let ticket = args
        .flags
        .get("--ticket")
        .or_else(|| args.flags.get("--pedido"))
        .map_or("", String::as_str);
    let request = SendRequest {
        sender,
        text,
        when: &crate::salida::ahora_sello(),
        ticket,
        event: args.flags.get("--event").map(String::as_str),
    };
    let to = &po_alias(&resolved, to);
    let obl = Encargo {
        re: args.flags.get("--re").map(String::as_str),
        objeto: args.flags.get("--objeto").map(String::as_str),
    };
    // `--re` to the sender of an open obligation is accepted even without a
    // registered session (RESPONDER-REMITENTE-SIN-SESION); the terminated-dev
    // refusal below still closes without delivering.
    let respuesta_re = obl.re.map(|id| (sender.as_str(), id));
    if let Err(e) =
        relay_engine::destinatario_envio::validar_para_envio_con_re(&resolved, to, respuesta_re)
    {
        // OBLIGACION-DEV-TERMINADO: a `--re` reply to a terminated dev never
        // delivers, but it closes the obligation it answers.
        if let Some(re) = obl.re {
            match encargo::cerrar_para_terminado(&resolved, to, sender, re, request.when) {
                Ok(Some(linea)) => {
                    println!("{linea}");
                    return 0;
                }
                Ok(None) => {}
                Err(db) => return crate::salida::falla("relay inbox", &db),
            }
        }
        return crate::salida::falla("relay inbox", &e);
    }
    if let Err(e) = encargo::validar(&resolved, to, &request, &obl) {
        return crate::salida::falla("relay inbox", &e);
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
        Err(e) => crate::salida::falla("relay inbox", &e.to_string()),
    }
}

/// The native send wakes the addressee (`relay despertar <root> <to>`,
/// detached); under the suite (`SCRUM_TEST_REPO`) nothing is launched.
fn despertar(root: &str, to: &str) {
    if std::env::var("SCRUM_TEST_REPO").is_ok_and(|v| !v.trim().is_empty()) {
        return;
    }
    let Some(exe) = exe_real() else {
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
fn retract(args: &Args, resolved: PathBuf) -> i32 {
    let (Some(_root), Some(id)) = (args.pos.first(), args.pos.get(1)) else {
        return crate::salida::uso(USO);
    };
    let Some(sender) = args.flags.get("--from") else {
        return crate::salida::uso(USO);
    };
    let motivo = args
        .flags
        .get("--msg")
        .cloned()
        .unwrap_or_else(|| args.pos[2..].join(" "));
    if id.trim().is_empty() || sender.trim().is_empty() || motivo.trim().is_empty() {
        return crate::salida::uso(USO);
    }
    let base = match relay_log::conectar(&relay_log::ruta_db(&resolved)) {
        Ok(b) => b,
        Err(e) => return crate::salida::falla("relay inbox", &e.to_string()),
    };
    match relay_log::compromiso::retirar(
        &base,
        sender,
        id,
        motivo.trim(),
        &crate::salida::ahora_sello(),
    ) {
        Ok(true) => {
            println!("{id}");
            0
        }
        Ok(false) => crate::salida::falla(
            "relay inbox",
            &format!("retract {id}: no open obligation {id} sent by {sender}"),
        ),
        Err(e) => crate::salida::falla("relay inbox", &e.to_string()),
    }
}

/// `leer` (alias `read`): unread rows, or all of them with `--todos`.
fn read(args: &Args, resolved: PathBuf) -> i32 {
    let (Some(_root), Some(pm)) = (root_of(args), args.pos.get(1)) else {
        return crate::salida::uso(USO);
    };
    if args.booleans.contains("--closers") {
        return closers(&resolved, pm);
    }
    if args.booleans.contains("--silenciosos") {
        return silenciosos(&resolved, pm);
    }
    match Mailbox::new(&resolved, pm).and_then(|b| b.read(args.booleans.contains("--todos"))) {
        Ok(text) => {
            crate::inbox_traza::marcar_vistos(&resolved, pm, &crate::salida::ahora_sello());
            println!("{text}");
            0
        }
        Err(e) => crate::salida::falla("relay inbox", &e.to_string()),
    }
}

/// `read --closers`: unread `[respuesta]` ids that already closed an
/// obligation of `pm`. A wake-up hook skips them: they are recorded and shown
/// with the next message that does need action.
fn closers(inbox: &Path, pm: &str) -> i32 {
    let mensajes = match Mailbox::new(inbox, pm).and_then(|b| b.messages()) {
        Ok(m) => m,
        Err(e) => return crate::salida::falla("relay inbox", &e.to_string()),
    };
    let ruta = relay_log::ruta_db(inbox);
    if !ruta.exists() {
        return 0;
    }
    let cierran = match relay_log::conectar(&ruta)
        .and_then(|base| relay_log::compromiso::respuestas_que_cierran(&base, pm))
    {
        Ok(ids) => ids,
        Err(e) => return crate::salida::falla("relay inbox", &e.to_string()),
    };
    for m in mensajes {
        if m.unread() && m.text.starts_with("[respuesta]") && cierran.contains(&m.id) {
            println!("{}", m.id);
        }
    }
    0
}

/// `read --silenciosos`: unread ids of system senders whose class does not
/// wake by mode (`relay_avisos::ruteo::es_silencioso`). A wake-up hook skips
/// them: they stay unread and ride with the next message that does wake.
fn silenciosos(inbox: &Path, pm: &str) -> i32 {
    let mensajes = match Mailbox::new(inbox, pm).and_then(|b| b.messages()) {
        Ok(m) => m,
        Err(e) => return crate::salida::falla("relay inbox", &e.to_string()),
    };
    for m in mensajes {
        if m.unread() && relay_avisos::ruteo::es_silencioso(&m.text, &m.sender) {
            println!("{}", m.id);
        }
    }
    0
}

/// `messages`: every row of a mailbox as JSON (RUST-93B2-HUBS-OPS B4).
///
/// `relay inbox messages <root> <mailbox>` prints
/// `{"messages":[{id,sender,sent,text,unread,epoch}]}`. `epoch` is the
/// stamp in seconds (null when the cell has no parsable date), so no
/// caller parses dates itself.
fn messages(args: &Args, resolved: PathBuf) -> i32 {
    let (Some(_root), Some(pm)) = (root_of(args), args.pos.get(1)) else {
        return crate::salida::uso(USO);
    };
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
        Err(e) => crate::salida::falla("relay inbox", &e.to_string()),
    }
}

/// `mailboxes`: every mailbox of an inbox as JSON.
///
/// `relay inbox mailboxes <root>` prints `{"mailboxes":[...]}`.
fn mailboxes_cli(args: &Args, resolved: PathBuf) -> i32 {
    let Some(_root) = root_of(args) else {
        return crate::salida::uso(USO);
    };
    match mailboxes(&resolved) {
        Ok(names) => {
            println!("{}", json!({ "mailboxes": names }));
            0
        }
        Err(e) => crate::salida::falla("relay inbox", &e.to_string()),
    }
}

/// `reemplazar`: mark the previous skill row read and note the new one.
///
/// `relay inbox reemplazar <root> --buzon B --mid M --por N`, served by
/// [`relay_avisos::envio::reemplazar`].
fn reemplazar(args: &Args, resolved: PathBuf) -> i32 {
    let (Some(_root), Some(buzon), Some(mid), Some(por)) = (
        root_of(args),
        args.flags.get("--buzon"),
        args.flags.get("--mid"),
        args.flags.get("--por"),
    ) else {
        return crate::salida::uso(USO);
    };
    if buzon.is_empty() || mid.is_empty() || por.is_empty() {
        return crate::salida::uso(USO);
    }
    let mut anterior = Map::new();
    anterior.insert("buzon".into(), Value::String(buzon.clone()));
    anterior.insert("mid".into(), Value::String(mid.clone()));
    relay_avisos::envio::reemplazar(&resolved, &anterior, por, &crate::salida::ahora_sello());
    println!("ok");
    0
}
fn ack(args: &Args, resolved: PathBuf) -> i32 {
    let (Some(_root), Some(pm)) = (root_of(args), args.pos.get(1)) else {
        return crate::salida::uso(USO);
    };
    let ids: Vec<String> = args.pos[2..].to_vec();
    if ids.is_empty() {
        return crate::salida::uso(USO);
    }
    let actor = args
        .flags
        .get("--actor")
        .cloned()
        .unwrap_or_else(|| args.flags.get("--sesion").cloned().unwrap_or_default());
    match Mailbox::new(&resolved, pm)
        .and_then(|b| b.ack(&ids, &crate::salida::ahora_sello(), &actor))
    {
        Ok(hechos) => {
            for (id, estado) in &hechos {
                println!("{id}: {estado}");
            }
            if hechos
                .iter()
                .any(|(_, estado)| *estado == relay_notify::AckEstado::NoExiste)
            {
                2
            } else {
                0
            }
        }
        Err(e) => crate::salida::falla("relay inbox", &e.to_string()),
    }
}

/// `check`: duplicates, unreadable dates and notices older than the threshold.
fn check_cli(args: &Args, resolved: PathBuf) -> i32 {
    let Some(_root) = root_of(args) else {
        return crate::salida::uso(USO);
    };
    let max_hours = args
        .flags
        .get("--max-hours")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(4.0);
    match check(
        &resolved,
        max_hours,
        &crate::salida::ahora_sello(),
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
        Err(e) => crate::salida::falla("relay inbox", &e.to_string()),
    }
}

/// Native subcommand entry point. True when `relay inbox <args>` is
/// served natively; `relay inbox` with no action or `--help` prints the
/// usage below.
pub const AYUDA: &str = "usage: relay inbox <action> <inbox> ...

One mailbox per PM so they can tell each other what they need to know
(references/inbox.md).

  send <inbox> --from X --to Y [--re M-N] [--objeto ticket:ID] \"[label] text\"
  send <inbox> --from X --pide TIPO --ticket ID [--head SHA] [--reemplazo test::nombre]… \"motivo\"
                                      typed authorization; the type picks the mailbox
  read <inbox> <mailbox>            unread messages of a mailbox
  messages <inbox> <mailbox>        every row of a mailbox, as JSON
  mailboxes <inbox>                 every mailbox, as JSON
  reemplazar <inbox> --buzon B --mid M --por N
                                    mark M read, noting its replacement N
  ack <inbox> <mailbox> M-N...      mark as read, after acting
  check <inbox>                     messages left unread
  retract <inbox> M-N               withdraw an open [encargo]
  sondeo <inbox> --sesion S --comando CMD
                                    ok, or `sondeo <s>`: same state probe, no news (guard)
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
    let parsed = parsear(args);
    es_ayuda(args)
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
                    | "sondeo"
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
    let mut args = parsear(args);
    let action = args.pos.first().cloned();
    if !args.pos.is_empty() {
        args.pos.remove(0);
    }
    // One resolve for every action of this command: the positional root
    // goes through the single chokepoint, so a flag (`--help`) or an id
    // (`G-1`) answers the exact usage (exit 2) and no writer below ever
    // creates a directory under it. `avisar` and `lanzar` re-parse their
    // own root from the rest, so they skip this resolve.
    let resolved = match args.pos.first() {
        Some(root)
            if !matches!(action.as_deref(), Some("avisar" | "lanzar")) =>
        {
            match relay_core::inbox::require_inbox_arg(Some(root), USO) {
                Ok(resuelto) => resuelto,
                Err(texto) => return crate::salida::uso(&texto),
            }
        }
        Some(_) => PathBuf::new(),
        None => PathBuf::new(),
    };
    match action.as_deref() {
        Some("send") => send(&args, resolved),
        Some("leer") | Some("read") => read(&args, resolved),
        Some("messages") => messages(&args, resolved),
        Some("mailboxes") => mailboxes_cli(&args, resolved),
        Some("reemplazar") => reemplazar(&args, resolved),
        Some("ack") => ack(&args, resolved),
        Some("check") => check_cli(&args, resolved),
        Some("retract") => retract(&args, resolved),
        Some("traza") => match (args.pos.first(), args.pos.get(1), args.pos.get(2)) {
            (Some(_root), Some(buzon), Some(id)) => crate::inbox_traza::run(&resolved, buzon, id),
            _ => crate::salida::uso(USO),
        },
        Some("relevada") => match (args.pos.first(), args.flags.get("--sesion")) {
            (Some(_), Some(sesion)) => crate::inbox_relevada::run(&resolved, sesion),
            _ => crate::salida::uso(USO),
        },
        Some("sondeo") => match (
            args.pos.first(),
            args.flags.get("--sesion"),
            args.flags.get("--comando"),
        ) {
            (Some(_), Some(sesion), Some(cmd)) => sondeo(&resolved, sesion, cmd),
            _ => crate::salida::uso(USO),
        },
        _ => crate::salida::uso(USO),
    }
}

/// `inbox sondeo <inbox> --sesion S --comando CMD`: `ok`, or `sondeo <s>`
/// when the session repeats a state probe with no news (SONDEO).
fn sondeo(root: &Path, sesion: &str, cmd: &str) -> i32 {
    let ahora = relay_core::entorno::epoch_now();
    match relay_engine::sondeo::revisar(root, sesion, cmd, ahora) {
        relay_engine::sondeo::Veredicto::Pasa => println!("ok"),
        relay_engine::sondeo::Veredicto::Repetida { hace } => println!("sondeo {hace:.0}"),
    }
    0
}

#[cfg(test)]
mod positional_guard {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn flag_or_id_as_inbox_answers_usage_and_creates_nothing() {
        for resto in [["--help"], ["G-1"]] {
            let mut argv = vec!["check"];
            argv.extend(resto);
            assert_eq!(run(&args(&argv)), 2);
        }
        assert!(
            !Path::new("--help").exists() && !Path::new("G-1").exists(),
            "a flag or an id as <inbox> must not create directories"
        );
    }
}
