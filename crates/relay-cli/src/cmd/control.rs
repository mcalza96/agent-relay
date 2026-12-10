//! `relay control <repo> [minutes]` (PY-CUT-OPENCODE): the auditor's
//! read-only check of the last N minutes, natively.
//!
//! Ports `adapters/opencode/control.sh`: the repo's recent commits, the
//! opencode store in the window (active sessions, duplicate devs, forbidden
//! commands, PO turns, untyped mail to the PO), the `.lanzar` queue, the PO
//! mailbox and the PO wake/hold tail of `.wakes.log`. Read-only throughout:
//! unlike the script, the PO glimpse does not mark messages seen, and a
//! missing store reads as empty instead of aborting the report.
//!
//! One intentional fix over the script: the untyped-mail scan also matches
//! the native `relay inbox send` shape, which the script predates.

use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};
use relay_notify::mailbox::Mailbox;

fn uso() -> i32 {
    eprintln!("uso: relay control <repo> [minutes]");
    2
}

fn fail(reason: &str) -> i32 {
    eprintln!("relay control: {reason}");
    1
}

/// Gestion of `repo`: the dir itself when it carries `inbox/`, else the
/// closest ancestor that does, else `repo` itself.
fn gestion_de(repo: &Path) -> PathBuf {
    let mut base: Option<&Path> = Some(repo);
    while let Some(dir) = base {
        if dir.join("inbox").is_dir() {
            return dir.to_path_buf();
        }
        base = dir.parent();
    }
    repo.to_path_buf()
}

/// Opencode store: `$OPENCODE_DB`, else `~/.local/share/opencode/opencode.db`.
fn ruta_db(sistema: &dyn Entorno) -> Option<PathBuf> {
    if let Some(db) = sistema.var("OPENCODE_DB").filter(|v| !v.trim().is_empty()) {
        return Some(PathBuf::from(db.trim()));
    }
    sistema
        .var("HOME")
        .filter(|v| !v.trim().is_empty())
        .map(|casa| {
            Path::new(&casa).join(".local/share/opencode/opencode.db")
        })
}

/// Now, epoch millis (the window math never reads the event log).
fn ahora_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// `HH:MM` for the header: the store's local clock when it opens, else UTC.
fn hhmm(db: Option<&rusqlite::Connection>) -> String {
    if let Some(base) = db {
        if let Ok(hora) = base.query_row(
            "select strftime('%H:%M','now','localtime')",
            [],
            |f| f.get::<_, String>(0),
        ) {
            return hora;
        }
    }
    let h = (ahora_ms() / 3_600_000 % 24 + 24) % 24;
    let m = (ahora_ms() / 60_000 % 60 + 60) % 60;
    format!("{h:02}:{m:02}")
}

/// `git log --since` of `repo`, one trimmed line per commit.
fn commits(repo: &Path, minutos: f64) -> Vec<String> {
    let out = std::process::Command::new("git")
        .args([
            "-C",
            &repo.to_string_lossy(),
            "log",
            &format!("--since={minutos} minutes ago"),
            "--format=%h %cd %s",
            "--date=format:%H:%M",
        ])
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|l| {
                let mut l = l.to_string();
                l.truncate(120);
                l
            })
            .filter(|l| !l.trim().is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// One-column text rows of a store query over `[desde_ms]`, else empty.
fn filas(
    db: Option<&rusqlite::Connection>,
    sql: &str,
    desde_ms: i64,
    columnas: usize,
) -> Vec<String> {
    let Some(base) = db else { return Vec::new() };
    let mut st = match base.prepare(sql) {
        Ok(st) => st,
        Err(_) => return Vec::new(),
    };
    st.query_map([desde_ms], |f| {
        let mut celdas = Vec::with_capacity(columnas);
        for i in 0..columnas {
            celdas.push(f.get::<_, String>(i).unwrap_or_default());
        }
        Ok(celdas.join(" | "))
    })
    .map(|filas| filas.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

/// Forbidden or suspicious shell of the window: the script's GLOB list,
/// plus the native send shape, which the script predates.
fn prohibidos(db: Option<&rusqlite::Connection>, desde_ms: i64) -> Vec<String> {
    filas(db,
        "select datetime(m.time_created/1000,'unixepoch','localtime'), s.title, \
         substr(replace(c,char(10),' '),1,150) from (select m.*, \
         json_extract(p.value,'$.state.input.command') c from session_message m, \
         json_each(json_extract(m.data,'$.content')) p where m.time_created > ?1 \
         and json_extract(p.value,'$.type')='tool') m \
         join session_v2 s on s.id=m.session_id where c glob '*git stash*' \
         or c glob '*git reset*' or c glob '*git checkout *--*' or c glob '*git restore*' \
         or c glob '*add -A*' or c glob '*--amend*' or c glob '*git push*' \
         or c glob '*pkill*' or c glob '*killall*' or c glob '*kill [0-9]*' \
         or c glob '*kill -9*' or c glob '*npm run build *' or c glob '*npm install*' \
         or (c glob '*sleep*' and (c glob '*while*' or c glob '*until*'))",
        desde_ms, 3)
}

/// `(total, untyped)` mail sent to the PO mailbox in the window.
fn correo_po(db: Option<&rusqlite::Connection>, desde_ms: i64) -> (i64, i64) {
    let Some(base) = db else { return (0, 0) };
    base.query_row(
        "select count(*), sum(c like '%[bloqueo]%' or c like '%[decision]%' \
         or c like '%[aviso]%') from (select json_extract(p.value,'$.state.input.command') c \
         from session_message m, json_each(json_extract(m.data,'$.content')) p \
         where m.time_created > ?1 and json_extract(p.value,'$.type')='tool') \
         where c like '%inbox.py send%--to PO %' or c like '%relay.py inbox send%--to PO %' \
         or c like '%relay.pyz inbox send%--to PO %' or c like '%relay inbox send%--to PO %'",
        [desde_ms],
        |f| Ok((f.get(0).unwrap_or(0), f.get(1).unwrap_or(0))),
    )
    .unwrap_or((0, 0))
}

/// Last lines of `.wakes.log` naming a PO wake or hold.
fn cola_po(inbox: &Path) -> Vec<String> {
    let Ok(texto) = std::fs::read_to_string(inbox.join(".wakes.log")) else {
        return Vec::new();
    };
    texto
        .lines()
        .filter(|l| l.contains(" PO woke") || l.contains(" PO held"))
        .map(str::to_string)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

/// The audit report; `db` is the opencode store (missing reads as empty).
fn informe(
    repo: &Path,
    minutos: f64,
    db: Option<&rusqlite::Connection>,
    ahora_ms: i64,
) -> String {
    let desde_ms = ahora_ms - (minutos * 60_000.0).round() as i64;
    let gestion = gestion_de(repo);
    let inbox = gestion.join("inbox");
    let mut out = format!("== {} · últimos {minutos} min ==\n", hhmm(db));
    out.push_str("-- commits\n");
    for l in commits(repo, minutos) {
        out.push_str(&l);
        out.push('\n');
    }
    out.push_str("-- sesiones activas (título | mensajes | último)\n");
    for l in filas(db,
        "select s.title, cast(count(*) as text), datetime(max(m.time_created)/1000,'unixepoch','localtime') \
         from session_message m join session_v2 s on s.id=m.session_id \
         where m.time_created > ?1 group by s.id order by 3 desc",
        desde_ms, 3) {
        out.push_str(&l);
        out.push('\n');
    }
    out.push_str("-- devs duplicados (mismo ticket, varias sesiones activas)\n");
    for l in filas(db,
        "select t, cast(n as text) from (select upper(substr(s.title, instr(upper(s.title),'-')-3, 7)) t, \
         count(distinct s.id) n from session_message m join session_v2 s on s.id=m.session_id \
         where m.time_created > ?1 and lower(s.title) like '%dev%' group by t) where n>1",
        desde_ms, 2) {
        out.push_str(&l);
        out.push('\n');
    }
    out.push_str("-- comandos prohibidos o sospechosos\n");
    for l in prohibidos(db, desde_ms) {
        out.push_str(&l);
        out.push('\n');
    }
    out.push_str(&format!("-- pedidos en {}\n", inbox.join(".lanzar").display()));
    if let Ok(entries) = std::fs::read_dir(inbox.join(".lanzar")) {
        let mut nombres: Vec<String> = entries
            .filter_map(|e| {
                e.ok().and_then(|e| {
                    e.file_name().into_string().ok()
                })
            })
            .collect();
        nombres.sort();
        for n in nombres {
            out.push_str(&n);
            out.push('\n');
        }
    }
    let buzon_po = relay_engine::avisos_real::buzon_de_rol(&inbox, "po")
        .unwrap_or_else(|| relay_config::roles::PO_POR_DEFECTO.to_string());
    let mensajes = Mailbox::new(&inbox, &buzon_po)
        .and_then(|b| b.messages())
        .unwrap_or_default();
    let sin_leer = mensajes.iter().filter(|m| m.unread()).count();
    out.push_str(&format!(
        "-- buzón PO: {} filas y {} sin leer\n",
        mensajes.len(),
        sin_leer
    ));
    if let Ok(texto) = Mailbox::new(&inbox, &buzon_po).and_then(|b| b.read(false)) {
        for l in texto.lines().take(5) {
            out.push_str(l);
            out.push('\n');
        }
    }
    out.push_str("-- D-282: turnos del PO en la ventana, despertares y retenciones\n");
    for l in filas(db,
        "select cast(count(*) as text) from session_message m join session_v2 s on s.id=m.session_id \
         where s.title like '%PO%' and s.parent_id is null and m.type='user' and m.time_created > ?1",
        desde_ms, 1) {
        out.push_str(&l);
        out.push('\n');
    }
    for l in cola_po(&inbox) {
        out.push_str(&l);
        out.push('\n');
    }
    let (total, tipados) = correo_po(db, desde_ms);
    out.push_str("-- mensajes al PO sin tipo (deberían bajar)\n");
    out.push_str(&format!("{total} | {}\n", tipados.max(0)));
    out
}

/// Runs the auditor; `0` on report, `2` on misuse.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("uso: relay control <repo> [minutes]");
        return 0;
    }
    let Some(repo) = args.first() else {
        return uso();
    };
    if repo.starts_with('-') {
        return uso();
    }
    let resto = &args[1..];
    let minutos: f64 = match resto.first() {
        None => 10.0,
        Some(m) => match m.parse() {
            Ok(m) if m > 0.0 => m,
            _ => return uso(),
        },
    };
    if resto.len() > 1 {
        return uso();
    }
    let repo = PathBuf::from(repo);
    if !repo.is_dir() {
        return fail(&format!("{}: no existe el repo", repo.display()));
    }
    let sistema = Sistema;
    let db = ruta_db(&sistema).filter(|p| p.is_file()).and_then(|p| {
        rusqlite::Connection::open_with_flags(
            p,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .ok()
    });
    if db.is_none() {
        eprintln!("relay control: sin base de opencode, esas secciones salen vacías");
    }
    print!("{}", informe(&repo, minutos, db.as_ref(), ahora_ms()));
    0
}
