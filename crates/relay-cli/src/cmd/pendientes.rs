//! `relay pendientes` (RUST-70-STATUS): read-only projection of the pending work.
//!
//! `relay pendientes [PROYECTO] [--buzon BUZON]` prints what the code already
//! derives, for the PO or one PM, without writing anything.
//!
//! Intentional differences with `board/pending.py`: the `[pendientes]`
//! drop hint now reads `relay status marcar` (native); line-quiet rows and
//! watchlist late rows are not projected (they stay in `relay pr_watch`
//! and the wake notice); the deadline thread is gone — the caller bounds
//! the call itself.

use crate::args::tomar;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use relay_board::reunir;
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_engine::{vida, vida_lecturas};

pub(crate) fn uso() -> i32 {
    eprintln!("uso: relay pendientes [PROYECTO] [--buzon BUZON]");
    2
}

pub(crate) fn gestion_arg(args: &[String], proyecto: Option<&str>) -> PathBuf {
    if let Some(g) = tomar(args, "--gestion") {
        return PathBuf::from(g);
    }
    match proyecto {
        Some(pr) => crate::status::gestion_raiz(pr),
        None => crate::status::gestion_raiz("."),
    }
}

/// `RELAY_AHORA` (tests, `store.FMT`) or the system clock.
pub(crate) fn hoy_texto() -> String {
    if let Some(fijo) = Sistema.var("RELAY_AHORA").filter(|s| !s.trim().is_empty()) {
        return fijo.trim().to_string();
    }
    let iso = Sistema.ahora().as_str().to_string();
    iso.get(..16)
        .map_or(iso.clone(), |m| format!("{} +0000", m.replace('T', " ")))
}

pub(crate) fn parse_fecha_minutos(texto: &str) -> Option<f64> {
    // `AAAA-MM-DD HH:MM +ZZZZ` → epoch seconds, best effort (UTC base).
    let t = texto.trim();
    if t.len() < 16 {
        return None;
    }
    let (fecha, resto) = (t.get(..10)?, t.get(11..)?);
    let (y, m, d) = (
        fecha.get(..4)?.parse::<i64>().ok()?,
        fecha.get(5..7)?.parse::<i64>().ok()?,
        fecha.get(8..10)?.parse::<i64>().ok()?,
    );
    let (hh, mm) = (
        resto.get(..2)?.parse::<i64>().ok()?,
        resto.get(3..5)?.parse::<i64>().ok()?,
    );
    let dias = relay_core::entorno::dias_desde_civil_checked(y, m, d)?;
    let zona: i64 = resto.get(6..11).and_then(|z| z.parse().ok()).unwrap_or(0);
    let zona_s = (zona / 100) * 3600 + (zona % 100) * 60;
    Some((dias * 86400 + hh * 3600 + mm * 60 - zona_s) as f64)
}

/// Minutes since the row's Updated (or the date inside State).
pub(crate) fn edad_fila(celdas: &[String], ahora: f64) -> Option<f64> {
    let actual = celdas.get(6).map_or("", String::as_str).trim().to_string();
    let mut minutos = if !actual.is_empty() {
        parse_fecha_minutos(&actual).map(|e| (ahora - e) / 60.0)
    } else {
        None
    };
    if minutos.is_none() {
        let estado = celdas.get(3).map_or("", String::as_str);
        let fecha = estado
            .split_whitespace()
            .find(|w| w.len() >= 10 && w.as_bytes()[4] == b'-' && w.as_bytes()[7] == b'-');
        if let Some(f) = fecha {
            let base = if f.len() == 10 {
                format!("{f} 00:00 +0000")
            } else {
                f.to_string()
            };
            minutos = parse_fecha_minutos(&base).map(|e| (ahora - e) / 60.0);
        }
    }
    minutos
}

pub(crate) struct Lanz {
    pub(crate) ticket: String,
    pub(crate) pm: String,
    pub(crate) motivo: Option<String>,
    pub(crate) linea: Option<String>,
    pub(crate) epic: String,
}

/// Same base as `launchable._base` + `_estados_pedido`: casa/memo/clock from
/// the edge, liveness resolved here through the single reader (the engine
/// never resolves the port by itself). Without `estados` the file-visible
/// subset keeps live tickets as candidates (`en_vuelo` never fires), which
/// is why the native CLI must hand them over like Python does.
pub(crate) fn gather_lanzables(gestion: &Path, args: &[String]) -> Vec<Lanz> {
    let root = gestion.join("inbox");
    let recibos = reunir::leer_recibos(&root);
    let lanzamientos = reunir::leer_lanzamientos(&root);
    let en_log: BTreeSet<String> = lanzamientos
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let hechos = vida_lecturas::procesados(&root);
    // One queue/gate/signatures read for the whole pass: the free
    // `vida_lecturas` readers re-read all three sources per launch
    // (ESTADO-LENTO: ~500 launches made `estado` take minutes).
    let lecturas = vida_lecturas::Lecturas::leer(&root);
    let mut estados: BTreeMap<String, String> = BTreeMap::new();
    for e in &lanzamientos {
        let Some(pid) = e.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let recibo = recibos.get(pid);
        let en_cola = lecturas.en_cola(Some(pid), None);
        let en_puerta = lecturas.en_gate(Some(pid), None);
        let en_log_aqui = en_log.contains(pid);
        let firmado = recibo
            .and_then(|r| r.get("pr"))
            .filter(|pr| !pr.is_null())
            .is_some_and(|pr| lecturas.firmado(pr));
        let o = vida::Observado {
            recibo,
            en_cola: &|| en_cola,
            lanzado: &|| en_log_aqui,
            en_gate: &|| en_puerta,
            procesado: &|s: &str| hechos.contains(s),
            firmado: &|_| firmado,
            corriendo: &|| None,
            nacio_muerta: &|| false,
        };
        let (estado, _) = vida::estado(e, &o);
        estados.insert(pid.to_string(), estado.nombre().to_string());
    }
    let casa = crate::lanzables::casa_de(args);
    let memo = crate::lanzables::memo_de(args);
    let entrada = relay_engine::proyeccion::Entrada {
        gestion,
        casa: Some(&casa),
        ahora_min: relay_engine::lanzables::minutos_de_instante(Sistema.ahora().as_str()),
        ahora_epoch: Some(relay_core::entorno::epoch_now_fijo()),
        memo_dir: &memo,
        registros_linea: None,
        estados: Some(estados),
    };
    relay_engine::proyeccion::lanzables(&entrada)
        .into_iter()
        .map(|f| Lanz {
            ticket: f.ticket,
            pm: f.pm.unwrap_or_default(),
            motivo: f.motivo,
            linea: f.linea,
            epic: String::new(),
        })
        .collect()
}

pub(crate) struct Abierta {
    pub(crate) pid: String,
    pub(crate) status: String,
    pub(crate) ticket: String,
    pub(crate) linea: String,
}

pub(crate) fn abiertas_de(root: &Path) -> Vec<(Abierta, String)> {
    relay_engine::proyeccion::entregas_abiertas(root)
        .into_iter()
        .map(|e| {
            (
                Abierta {
                    pid: e.pid,
                    status: e
                        .datos
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    ticket: e.ticket.unwrap_or_default(),
                    linea: e
                        .datos
                        .get("linea")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                },
                e.pm.unwrap_or_default(),
            )
        })
        .collect()
}

pub(crate) fn noleidos_de(root: &Path, buzon: &str) -> Vec<(String, String, String)> {
    let Ok(mb) = relay_notify::mailbox::Mailbox::new(root, buzon) else {
        return Vec::new();
    };
    mb.messages()
        .unwrap_or_default()
        .into_iter()
        .filter(|m| m.unread())
        .map(|m| (m.id, m.sender, m.text))
        .collect()
}

/// `orden_drop` with the native command.
pub(crate) fn orden_drop(gestion: &Path, ticket: &str) -> String {
    format!(
        "relay status marcar {} {ticket} dropped --nota <porque>",
        gestion.display()
    )
}

/// `0` always (read-only); `2` on misuse.
pub fn run(args: &[String]) -> i32 {
    let mut proyecto: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--buzon" || a == "--gestion" {
            if args.get(i + 1).is_none() {
                return uso();
            }
            i += 2;
            continue;
        }
        if a.starts_with('-') {
            return uso();
        }
        if proyecto.is_none() {
            proyecto = Some(a.clone());
        } else {
            return uso();
        }
        i += 1;
    }
    let buzon = tomar(args, "--buzon")
        .or_else(|| {
            Sistema
                .var("AGENT_RELAY_BUZON")
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "PO".to_string());
    let gestion = gestion_arg(args, proyecto.as_deref());
    let root = gestion.join("inbox");
    let hoy = hoy_texto();
    let ahora = relay_core::entorno::epoch_now_fijo();
    print!(
        "{}",
        texto_pendientes(&root, &gestion, buzon.trim(), &hoy, ahora, args)
    );
    0
}

/// `relay estado [INBOX|GESTION|PROYECTO] [--rol R] [--json]`
/// (ESTADO-NATIVO): the pending work of one role's mailbox, as
/// `pendientes` projects it. The Python `estado` died with
/// `scripts/observe` (PY-CUT-OBSERVE) and nothing replaced it; this maps
/// its arguments onto `pendientes`. `--rol` resolves through the
/// project's `[roles]` (`po` by default). `--json` prints the board
/// rows (FUENTE-UNICA step 2: the machine-readable replacement for
/// readers that used to parse `STATUS.md`): one object per ticket with
/// its derived `state`, the written state governing it and the static
/// row cells.
pub fn estado(args: &[String]) -> i32 {
    let mut ruta: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--rol" => i += 2,
            "--json" => i += 1,
            a if a.starts_with('-') => return uso_estado(),
            a if ruta.is_none() => {
                ruta = Some(a);
                i += 1;
            }
            _ => return uso_estado(),
        }
    }
    let rol = tomar(args, "--rol").unwrap_or_else(|| "po".to_string());
    let ruta = Path::new(ruta.unwrap_or("."));
    let gestion = if ruta.file_name().is_some_and(|n| n == "inbox") {
        ruta.parent().unwrap_or(ruta).to_path_buf()
    } else {
        crate::status::gestion_raiz(&ruta.to_string_lossy())
    };
    if args.iter().any(|a| a == "--json") {
        println!("{}", estado_json(&gestion));
        return 0;
    }
    let roles = relay_engine::avisos_real::config_de(Path::new(".")).roles_vigentes();
    let buzon =
        relay_config::roles::buzon_de_rol(&roles, &rol).map_or_else(|| rol.clone(), str::to_string);
    run(&[
        "--gestion".to_string(),
        gestion.to_string_lossy().into_owned(),
        "--buzon".to_string(),
        buzon,
    ]);
    // MAPA-PREPARAR §4: the technical role sees, after its section,
    // one `Mapa: <listo> falta (<motivo>)` line per map tool still
    // missing after the last attempt. The project is the one named
    // by the route when it carries config, else the cwd — the same
    // project `preparar` and the motor tick record state against.
    if rol == "tecnica" {
        let proyecto = if relay_config::proyecto::leer(ruta).is_ok_and(|c| c.mapa.is_some()) {
            ruta.to_path_buf()
        } else {
            std::path::PathBuf::from(".")
        };
        if let Ok(mapa) = relay_config::proyecto::leer(&proyecto) {
            for linea in relay_engine::mapa::lineas_falta(
                mapa.mapa.as_ref(),
                &proyecto,
                &crate::mapa::dir_estado(),
            ) {
                println!("{linea}");
            }
        }
    }
    0
}

fn uso_estado() -> i32 {
    eprintln!("uso: relay estado [INBOX|GESTION|PROYECTO] [--rol R] [--json]");
    2
}

/// `relay estado --json`: the board as JSON. Rows come from the
/// generated `STATUS.md` view (static cells); `state` is the derived
/// state with hand decisions applied (`ticket.decidido` events), the
/// same computation `relay status migrar` reports.
fn estado_json(gestion: &Path) -> String {
    let tablero = crate::status::tablero_de(gestion);
    let mut tickets = Vec::new();
    for (ruta, _, celdas) in &tablero.filas {
        let epic = ruta
            .parent()
            .and_then(|q| q.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let primera = celdas.first().map_or("", String::as_str);
        let ticket = primera.split_whitespace().next().unwrap_or("");
        if ticket.is_empty()
            || ticket.to_lowercase() == "ticket"
            || !ticket
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric())
        {
            continue;
        }
        let title = primera[ticket.len()..].trim().to_string();
        let celda = |i: usize| celdas.get(i).cloned().unwrap_or_default();
        let (state, motivo) = reunir::derivar_ticket(&tablero, ticket, &celda(3), &|t| {
            relay_board::partes::partes(gestion, t).len()
        });
        tickets.push(serde_json::json!({
            "epic": epic,
            "ticket": ticket,
            "title": title,
            "lane": celda(1),
            "depends_on": celda(2),
            "state": state,
            "motivo": motivo,
            "written_state": celda(3),
            "agent": celda(4),
            "report": celda(5),
            "updated": celda(6),
        }));
    }
    serde_json::json!({"tickets": tickets}).to_string()
}

/// The read-only pending-work text for one mailbox (PO or one PM).
pub(crate) fn texto_pendientes(
    root: &Path,
    gestion: &Path,
    buzon: &str,
    hoy: &str,
    ahora: f64,
    args: &[String],
) -> String {
    let lanz = gather_lanzables(gestion, args);
    let es_po = buzon == "PO" || buzon.ends_with("/PO") || buzon == "po";
    if !es_po {
        // The PM section reads only launchables/open deliveries/unread
        // mail. Building the board here cost a full `tablero_de` — one
        // `git merge-tree` pair per receipt — for a result nobody used
        // (ESTADO-LENTO).
        let abiertas = abiertas_de(root);
        let noleidos = noleidos_de(root, buzon);
        return crate::pendientes_secciones::seccion_pm(
            gestion, buzon, &lanz, &abiertas, &noleidos,
        )
        .join("\n")
            + "\n";
    }
    // Board rows: (epic, ticket, cells); derivados graft `estado_derivado`
    // like `mailbox._filas_status` so plans count main like Python.
    let tablero = crate::status::tablero_de(gestion);
    let mut filas_tab: Vec<(String, String, Vec<String>)> = Vec::new();
    for (ruta, _, celdas) in &tablero.filas {
        let epic = ruta
            .parent()
            .and_then(|q| q.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ticket = celdas.first().cloned().unwrap_or_default();
        let ticket = ticket.split_whitespace().next().unwrap_or("").to_string();
        // Header and separator rows carry no ticket (old `TICKET_RE.match`).
        if ticket.is_empty()
            || ticket.to_lowercase() == "ticket"
            || !ticket
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric())
        {
            continue;
        }
        filas_tab.push((epic, ticket, celdas.clone()));
    }
    // `seccion_po` only consults derivados for the tickets named in the
    // decision plans (`gestion/decisiones/*.md` headers); deriving every
    // board row — each with its own `partes` file scan — was most of the
    // PO wait (ESTADO-LENTO).
    let en_planes: BTreeSet<String> = {
        let mut set = BTreeSet::new();
        if let Ok(rd) = std::fs::read_dir(gestion.join("decisiones")) {
            for entrada in rd.filter_map(Result::ok) {
                let ruta = entrada.path();
                if ruta.extension().is_some_and(|x| x == "md") {
                    let texto = std::fs::read_to_string(&ruta).unwrap_or_default();
                    set.extend(relay_board::focus::tickets_header(&texto));
                }
            }
        }
        set
    };
    let mut derivados: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (_, ticket, celdas) in &filas_tab {
        if derivados.contains_key(ticket) || !en_planes.contains(ticket) {
            continue;
        }
        let celda = celdas.get(3).map_or("", String::as_str);
        let (derivado, _) = reunir::derivar_ticket(&tablero, ticket, celda, &|t| {
            relay_board::partes::partes(gestion, t).len()
        });
        derivados.insert(ticket.clone(), derivado);
    }
    crate::pendientes_secciones::seccion_po(
        gestion, root, hoy, ahora, &lanz, &filas_tab, &derivados,
    )
    .join("\n")
        + "\n"
}
