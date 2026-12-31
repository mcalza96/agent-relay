//! `relay pendientes`: read-only projection of the pending work.
//!
//! `relay pendientes [PROYECTO] [--buzon BUZON]` prints what the code already
//! derives, for the PO or one PM, without writing anything.
//!
//! The `[pendientes]` drop hint reads `relay status marcar`; line-quiet
//! rows and watchlist late rows are not projected (they stay in the
//! wake notice); the caller bounds the call itself.

use crate::args::tomar;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use relay_board::reunir;
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_engine_base::{vida, vida_lecturas};

pub(crate) fn uso() -> i32 {
    eprintln!("uso: relay pendientes [PROYECTO] [--buzon BUZON]");
    2
}

pub(crate) struct Lanz {
    pub(crate) ticket: String,
    pub(crate) motivo: Option<String>,
}

/// Casa/memo/clock from the edge, liveness resolved here through the single
/// reader (the engine never resolves the port by itself). Without
/// `estados` the file-visible subset keeps live tickets as candidates
/// (`en_vuelo` never fires), which is why the CLI must hand them over.
pub(crate) fn gather_lanzables(
    gestion: &Path,
    args: &[String],
    lecturas: &vida_lecturas::Lecturas,
) -> Vec<Lanz> {
    let root = gestion.join("inbox");
    let recibos = lecturas.recibos_por_id();
    let lanzamientos = relay_log::launches_at(&root);
    let en_log: BTreeSet<String> = lanzamientos
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let hechos = vida_lecturas::procesados(&root);
    // One queue/gate/signatures/receipts read for the whole run,
    // handed in by the caller: the free `vida_lecturas` readers
    // re-read all sources per launch (ESTADO-LENTO: ~500 launches made
    // `estado` take minutes).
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
    let casa = tomar(args, "--casa")
        .map(PathBuf::from)
        .or_else(relay_core::entorno::agent_relay_dir)
        .unwrap_or_else(|| PathBuf::from(".agent-relay"));
    let entrada = relay_engine::proyeccion::Entrada {
        gestion,
        casa: Some(&casa),
        ahora_min: relay_engine_base::lanzables::espera::minutos_de_instante(
            Sistema.ahora().as_str(),
        ),
        estados: Some(estados),
    };
    relay_engine::proyeccion::lanzables_con(&entrada, lecturas)
        .into_iter()
        .map(|f| Lanz {
            ticket: f.ticket,
            motivo: f.motivo,
        })
        .collect()
}

pub(crate) struct Abierta {
    pub(crate) pid: String,
    pub(crate) status: String,
    pub(crate) ticket: String,
}

pub(crate) fn abiertas_de(
    root: &Path,
    lecturas: &vida_lecturas::Lecturas,
) -> Vec<(Abierta, String)> {
    relay_engine::proyeccion::entregas_abiertas_con(root, lecturas.recibos_por_id())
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
    let gestion = match tomar(args, "--gestion") {
        Some(g) => PathBuf::from(g),
        None => relay_config::gestion_raiz(Path::new(proyecto.as_deref().unwrap_or("."))),
    };
    let buzon = tomar(args, "--buzon")
        .or_else(|| {
            Sistema
                .var("AGENT_RELAY_BUZON")
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| relay_config::po_de_en(&gestion));
    let root = gestion.join("inbox");
    let ahora = relay_core::entorno::epoch_now_fijo();
    let buzon = buzon.trim();
    // One read of the queue, receipts, gate and signatures for the
    // whole run, handed to every section (ESTADO-LEE-UNA-VEZ).
    let lecturas = vida_lecturas::Lecturas::leer_con_recibos(&root);
    cuerpo_run(&gestion, &root, buzon, ahora, args, &lecturas)
}

/// The PM/PO body of `pendientes`/`estado` over the run's one read.
fn cuerpo_run(
    gestion: &Path,
    root: &Path,
    buzon: &str,
    ahora: f64,
    args: &[String],
    lecturas: &vida_lecturas::Lecturas,
) -> i32 {
    let nombre = buzon.rsplit('/').next().unwrap_or(buzon);
    let es_po = relay_config::es_nombre_po(nombre)
        || nombre == "po"
        || nombre == relay_config::po_de_en(gestion);
    if !es_po {
        // The PM section reads only open deliveries and unread mail. Building the board here cost a full `tablero_de` — one
        // `git merge-tree` pair per receipt — for a result nobody used
        // (ESTADO-LENTO).
        let abiertas = abiertas_de(root, lecturas);
        let noleidos = noleidos_de(root, buzon);
        print!(
            "{}",
            crate::pendientes_secciones::seccion_pm(buzon, &abiertas, &noleidos).join("\n") + "\n"
        );
        return 0;
    }
    let lanz = gather_lanzables(gestion, args, lecturas);
    // Board rows: (epic, ticket, cells); derivados graft `estado_derivado`
    // like `mailbox._filas_status` so plans count main like Python.
    let tablero = relay_engine::tablero::tablero_con(gestion, lecturas);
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
    // PO wait (ESTADO-LENTO). The PM section never consults derivados.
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
    print!(
        "{}",
        crate::pendientes_secciones::seccion_po(
            gestion,
            root,
            ahora,
            &lanz,
            &filas_tab,
            &derivados,
            lecturas.gate_filas(),
        )
        .join("\n")
            + "\n"
    );
    0
}

/// `relay estado [INBOX|GESTION|PROYECTO] [--rol R] [--json]`: the
/// pending work of one role's mailbox, as `pendientes` projects it.
/// `--rol` resolves through the project's `[roles]` (`po` by default).
/// `--json` prints the board rows: one object per ticket with its
/// derived `state`, the written state governing it and the static row
/// cells.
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
        relay_config::gestion_raiz(ruta)
    };
    // One read of the queue, the receipts, the gate and the signatures
    // for the whole run: every section below answers from it instead
    // of re-reading (ESTADO-LEE-UNA-VEZ).
    let inbox = gestion.join("inbox");
    let lecturas = vida_lecturas::Lecturas::leer_con_recibos(&inbox);
    if args.iter().any(|a| a == "--json") {
        println!("{}", estado_json(&gestion, &lecturas));
        return 0;
    }
    let buzon = relay_config::buzon_de_rol_en(&gestion, &rol).unwrap_or_else(|| rol.clone());
    cuerpo_run(
        &gestion,
        &inbox,
        &buzon,
        relay_core::entorno::epoch_now_fijo(),
        &[],
        &lecturas,
    );
    // ESTADO-POR-HOOKS: a life nobody could verify still holds its slot;
    // the board says which and why instead of counting it silently.
    let puerto = relay_engine::recursos::puerto_real(&inbox);
    let ciegos = relay_engine::lanzador::vivos::no_verificables(&inbox, &lecturas, Some(&puerto));
    if !ciegos.is_empty() {
        let lista: Vec<String> = ciegos.iter().map(|(id, r)| format!("{id} ({r})")).collect();
        println!(
            "vida no verificable (cuenta para el cupo): {}",
            lista.join(", ")
        );
    }
    // A request refused at launch: its ticket, recorded motive and fix,
    // until it is relaunched or discarded.
    for r in relay_engine::proyeccion::rechazados_con(&inbox, lecturas.recibos_por_id()) {
        println!(
            "rechazado: {} ({}): {} — {}",
            r.ticket, r.pedido, r.motivo, r.arreglo
        );
    }
    // A request queued with no motor watching its gestion (PUE-4): the
    // durable mark its receipt carries, with its cause, while it waits.
    for (pid, ticket, causa) in esperas_sin_motor(&lecturas) {
        println!("espera-sin-motor: {ticket} ({pid}): {causa}");
    }
    // REVISORES-FUERA-DEL-CUPO: one line per lane, each against its own cap.
    let corriendo =
        |e: &serde_json::Value| relay_engine::lanzador::vivos::corriendo(Some(&puerto), e);
    let lane = |tipo| {
        let vivos =
            relay_engine::lanzador::vivos::vivos_en_con(&inbox, &lecturas, &corriendo, Some(tipo))
                .len();
        (vivos, relay_engine::lanzador::cupo_maquina::tope(tipo))
    };
    let (devs, tope_devs) = lane(relay_engine_base::cupo::Tipo::Dev);
    let (revisores, tope_revisores) = lane(relay_engine_base::cupo::Tipo::Revisor);
    println!("cupo: devs {devs}/{tope_devs} · revisores {revisores}/{tope_revisores}");
    // MERGE-ESPERA-CI: a merge row waiting on a forge check says so, with
    // the PR and the check it waits on.
    for linea in lineas_espera_ci(lecturas.gate_filas()) {
        println!("{linea}");
    }
    // GATE-DISCO-SE-REINTENTA: a gate row waiting for disk space says so,
    // with the free space and the floor it waits under.
    for linea in lineas_espera_disco(lecturas.gate_filas()) {
        println!("{linea}");
    }
    // The same motivo the motor pass logs when the motor is off and
    // requests are queued: estado says why the queue does not move.
    if let Some(linea) = linea_motor_apagado(ruta, &gestion, &lecturas) {
        println!("{linea}");
    }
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
            for linea in relay_engine_lanzador::mapa::lineas_falta(
                mapa.mapa.as_ref(),
                &proyecto,
                &crate::mapa::dir_estado(),
            ) {
                println!("{linea}");
            }
            // MAPA-USO-MEDIDO: blind exploration over the alert
            // proportion today, per role (only with the key set).
            for linea in crate::mapa::lineas_alerta_hoy(&gestion, mapa.mapa.as_ref()) {
                println!("{linea}");
            }
        }
    }
    0
}

/// One line per queued merge row waiting on a forge check
/// (`PR #<n> espera el chequeo <name>`), from the row's own `ci_espera`.
fn lineas_espera_ci(filas: &[relay_gate::cola::Entrada]) -> Vec<String> {
    filas
        .iter()
        .filter(|f| f.tipo == "merge" && matches!(f.estado.as_str(), "encolado" | "corriendo"))
        .filter_map(|f| {
            let chequeo = f
                .resto
                .get("ci_espera")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())?;
            let pr =
                f.pr.map(|n| n.to_string())
                    .or_else(|| {
                        f.resto
                            .get("origen")
                            .and_then(|o| o.get("pr"))
                            .and_then(serde_json::Value::as_u64)
                            .map(|n| n.to_string())
                    })
                    .unwrap_or_else(|| "?".to_string());
            Some(format!("PR #{pr} espera el chequeo {chequeo}"))
        })
        .collect()
}

/// The disk-wait motive of one queued row (`<libre> GB libres < <min> GB
/// mínimos`), from its own `disco_libre_gb`/`disco_min_gb` stamps; `None`
/// unless the row is `encolado` carrying both stamps.
pub(crate) fn motivo_espera_disco(fila: &relay_gate::cola::Entrada) -> Option<String> {
    if fila.estado != "encolado" {
        return None;
    }
    let libre = fila
        .resto
        .get("disco_libre_gb")
        .and_then(serde_json::Value::as_f64)?;
    let min = fila
        .resto
        .get("disco_min_gb")
        .and_then(serde_json::Value::as_f64)?;
    Some(format!("{libre:.1} GB libres < {min:.0} GB mínimos"))
}

/// One line per queued gate row waiting for disk space
/// (`gate <id> espera espacio: <libre> GB libres < <min> GB mínimos`),
/// from the row's own `disco_libre_gb`/`disco_min_gb` stamps.
fn lineas_espera_disco(filas: &[relay_gate::cola::Entrada]) -> Vec<String> {
    filas
        .iter()
        .filter_map(|f| {
            motivo_espera_disco(f).map(|motivo| format!("gate {} espera espacio: {motivo}", f.id))
        })
        .collect()
}

/// The motor-off motivo when `gestion` has requests queued and the
/// project behind them has its motor off: the project is the one a
/// queued request names, else the repo the registry pairs with the
/// gestion, else `ruta` itself when it carries the project config.
pub(crate) fn linea_motor_apagado(
    ruta: &Path,
    gestion: &Path,
    lecturas: &vida_lecturas::Lecturas,
) -> Option<String> {
    let cola = relay_engine::lanzador::elegir::cola_pendiente_con(lecturas.cola_entradas());
    if cola.is_empty() {
        return None;
    }
    let proyecto = cola
        .iter()
        .find_map(|c| {
            c.campo("project")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            relay_core::entorno::agent_relay_dir()
                .and_then(|casa| relay_config::repo_de_registro(gestion, &casa).map(PathBuf::from))
        })
        .or_else(|| {
            let tiene_config = ruta.join(relay_config::proyecto::RUTA_CONFIG).is_file()
                || ruta.join(relay_config::proyecto::RUTA_LOCAL).is_file()
                || ruta.join(".agent-relay").is_dir();
            tiene_config.then(|| ruta.to_path_buf())
        })?;
    (!relay_config::motor_encendido(&proyecto))
        .then(|| relay_config::motivo_motor_apagado(&proyecto))
}

fn uso_estado() -> i32 {
    eprintln!("uso: relay estado [INBOX|GESTION|PROYECTO] [--rol R] [--json]");
    2
}

/// Queued receipts carrying the durable no-motor-surveillance mark
/// (PUE-4): `(pedido, ticket, causa)` per still-`encolado` receipt, the
/// single source for both the text line and the `--json` field.
fn esperas_sin_motor(lecturas: &vida_lecturas::Lecturas) -> Vec<(String, String, String)> {
    lecturas
        .recibos_por_id()
        .iter()
        .filter(|(_, datos)| {
            datos
                .get("status")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| relay_log::consultas::normalizar(s) == "encolado")
        })
        .filter_map(|(pid, datos)| {
            let causa = datos
                .get(crate::inbox_lanzar::MARCA_ESPERA_SIN_MOTOR)
                .and_then(serde_json::Value::as_str)
                .filter(|c| !c.is_empty())?;
            let ticket = datos
                .get("ticket")
                .and_then(serde_json::Value::as_str)
                .filter(|t| !t.is_empty())
                .unwrap_or(pid);
            Some((pid.clone(), ticket.to_string(), causa.to_string()))
        })
        .collect()
}

/// `relay estado --json`: the board as JSON. Rows come from the
/// generated `STATUS.md` view (static cells); `state` is the derived
/// state with hand decisions applied (`ticket.decidido` events), the
/// same computation `relay status migrar` reports.
fn estado_json(gestion: &Path, lecturas: &vida_lecturas::Lecturas) -> String {
    let tablero = relay_engine::tablero::tablero_con(gestion, lecturas);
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
    // Requests refused at launch, from their blocked receipts: ticket,
    // recorded motive and fix, until relaunched or discarded.
    let rechazados: Vec<serde_json::Value> =
        relay_engine::proyeccion::rechazados_con(&gestion.join("inbox"), lecturas.recibos_por_id())
            .into_iter()
            .map(|r| {
                serde_json::json!({
                    "ticket": r.ticket, "pedido": r.pedido,
                    "motivo": r.motivo, "arreglo": r.arreglo,
                })
            })
            .collect();
    // Queued with no motor watching its gestion (PUE-4), same mark and
    // causes as the text `espera-sin-motor` lines.
    let espera_sin_motor: Vec<serde_json::Value> = esperas_sin_motor(lecturas)
        .into_iter()
        .map(|(pedido, ticket, causa)| {
            serde_json::json!({"ticket": ticket, "pedido": pedido, "causa": causa})
        })
        .collect();
    serde_json::json!({"tickets": tickets, "rechazados": rechazados, "espera_sin_motor": espera_sin_motor}).to_string()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use relay_gate::cola::Entrada;

    fn fila(id: &str, pr: u64, estado: &str, extra: serde_json::Value) -> Entrada {
        let mut valor = serde_json::json!({
            "id": id, "seq": pr, "tipo": "merge", "pr": pr,
            "estado": estado, "encolado_ts": 1.0,
        });
        valor
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(valor).unwrap()
    }

    #[test]
    fn estado_nombra_la_pr_que_espera_el_chequeo() {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        std::fs::create_dir_all(gestion.join("inbox")).unwrap();
        let filas = vec![
            fila(
                "G-1",
                11,
                "encolado",
                serde_json::json!({"ci_espera": "demo-ci"}),
            ),
            fila("G-2", 12, "encolado", serde_json::json!({})),
            fila(
                "G-3",
                13,
                "rojo",
                serde_json::json!({"ci_espera": "demo-ci"}),
            ),
            fila(
                "G-4",
                14,
                "encolado",
                serde_json::json!({"ci_espera": null}),
            ),
        ];
        assert_eq!(
            lineas_espera_ci(&filas),
            ["PR #11 espera el chequeo demo-ci"]
        );
    }

    #[test]
    fn estado_nombra_el_gate_que_espera_espacio() {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        std::fs::create_dir_all(gestion.join("inbox")).unwrap();
        let filas = vec![
            fila(
                "G-1",
                11,
                "encolado",
                serde_json::json!({"disco_libre_gb": 5.0, "disco_min_gb": 20.0}),
            ),
            fila("G-2", 12, "encolado", serde_json::json!({})),
            fila(
                "G-3",
                13,
                "ok",
                serde_json::json!({"disco_libre_gb": 5.0, "disco_min_gb": 20.0}),
            ),
            fila(
                "G-4",
                14,
                "encolado",
                serde_json::json!({"disco_libre_gb": null, "disco_min_gb": null}),
            ),
        ];
        assert_eq!(
            lineas_espera_disco(&filas),
            ["gate G-1 espera espacio: 5.0 GB libres < 20 GB mínimos"]
        );
    }

    fn mundo(config: &str, encolar: bool) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = tmp.path().join("repo");
        let gestion = tmp.path().join("repo-gestion");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(repo.join(".agent-relay")).expect("config dir");
        std::fs::write(repo.join(".agent-relay/proyecto.toml"), config).expect("config");
        std::fs::create_dir_all(inbox.join(".lanzar")).expect("inbox");
        if encolar {
            let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
            let datos = serde_json::json!({
                "id": "synth-9--20261221000000-1", "ticket": "synth-9",
                "status": "pending", "retry": false,
                "project": repo.to_string_lossy(),
            });
            base.execute(
                "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.json', '2026-12-21T00:00:10Z')",
                rusqlite::params!["synth-9--20261221000000-1", datos.to_string()],
            )
            .expect("fila");
        }
        (tmp, repo, gestion)
    }

    /// ESTADO-LEE-UNA-VEZ: one full `estado` run reads the queue, the
    /// receipts and the gate once each (conteo), however many sections
    /// ask for them.
    #[test]
    fn estado_lee_cola_recibos_y_gate_una_sola_vez() {
        use relay_engine_base::proyeccion::conteo;
        let dir = tempfile::tempdir().unwrap();
        let casa = dir.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        std::fs::write(casa.join("config.toml"), "[topes]\ndevs_maquina = 4\n").unwrap();
        std::env::set_var("AGENT_RELAY_DIR", &casa);
        let gestion = dir.path().join("gestion");
        let epic = gestion.join("epic-x");
        std::fs::create_dir_all(epic.join("tickets")).unwrap();
        let root = gestion.join("inbox");
        let cola = root.join(".lanzar");
        std::fs::create_dir_all(&cola).unwrap();
        std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
        std::fs::write(
            epic.join("STATUS.md"),
            "# STATUS\n\n\
             | Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
             |---|---|---|---|---|---|---|\n\
             | T-1 titulo | PM-a |  | pending 2026-12-09 |  |  | 2026-12-09 |\n\
             | T-2 titulo | PM-a |  | closed 2026-12-09 |  |  | 2026-12-09 |\n",
        )
        .unwrap();
        std::fs::write(
            cola.join("log"),
            "{\"id\":\"T-1--PM-a--1\",\"ticket\":\"T-1\",\"pm\":\"PM-a\",\"session\":\"ses_1\"}\n\
             {\"id\":\"T-2--PM-a--2\",\"ticket\":\"T-2\",\"pm\":\"PM-a\"}\n",
        )
        .unwrap();
        std::fs::write(
            cola.join("T-1--PM-a--1.delivery"),
            "{\"id\":\"T-1--PM-a--1\",\"ticket\":\"T-1\",\"status\":\"lanzado\"}",
        )
        .unwrap();
        std::fs::write(
            cola.join("T-2--PM-a--2.delivery"),
            "{\"id\":\"T-2--PM-a--2\",\"ticket\":\"T-2\",\"status\":\"closed\"}",
        )
        .unwrap();
        std::fs::write(
            cola.join("T-1--PM-a--1.json"),
            "{\"id\":\"T-1--PM-a--1\",\"ticket\":\"T-1\"}",
        )
        .unwrap();
        std::fs::write(
            gestion.join(".sesiones/gate-cola.jsonl"),
            "{\"id\":\"G-1\",\"seq\":1,\"tipo\":\"entrega\",\"estado\":\"corriendo\",\"ticket\":\"T-1\",\"request_id\":\"T-1--PM-a--1\"}\n",
        )
        .unwrap();
        conteo::reiniciar();
        let codigo = estado(&[gestion.to_string_lossy().into_owned()]);
        assert_eq!(codigo, 0);
        assert_eq!(
            conteo::cuantas("cola", &gestion),
            1,
            "la cola se lee una sola vez por corrida de estado"
        );
        assert_eq!(
            conteo::cuantas("recibos", &gestion),
            1,
            "los recibos se leen una sola vez por corrida de estado"
        );
        assert_eq!(
            conteo::cuantas("gate", &gestion),
            1,
            "el gate se lee una sola vez por corrida de estado"
        );
    }

    /// With requests queued and the motor off, estado shows the same
    /// motivo the motor pass logs; with the motor on, or with an empty
    /// queue, it shows nothing.
    #[test]
    fn linea_motor_apagado_solo_con_cola_y_motor_apagado() {
        let (_tmp, repo, gestion) = mundo("gate = \"true\"\n", true);
        let lecturas = vida_lecturas::Lecturas::leer(&gestion.join("inbox"));
        let linea = linea_motor_apagado(&repo, &gestion, &lecturas).expect("motivo");
        assert!(linea.contains("motor apagado"), "{linea}");
        assert!(linea.contains("motor = true"), "{linea}");
        assert!(
            linea.contains(
                &repo
                    .join(".agent-relay/proyecto.toml")
                    .display()
                    .to_string()
            ),
            "{linea}"
        );
        std::fs::write(repo.join(".agent-relay/proyecto.toml"), "motor = true\n").unwrap();
        assert_eq!(linea_motor_apagado(&repo, &gestion, &lecturas), None);
        let (_tmp2, repo2, gestion2) = mundo("gate = \"true\"\n", false);
        let lecturas2 = vida_lecturas::Lecturas::leer(&gestion2.join("inbox"));
        assert_eq!(linea_motor_apagado(&repo2, &gestion2, &lecturas2), None);
    }
}
