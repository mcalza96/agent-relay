//! Writes and bridge ops for `relay status` (second half of `status.rs`).
//!
//! Kept apart so each file stays under 400 lines: pure CLI glue over
//! [`relay_board`] writes, no derivation here.

use crate::args::tomar;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use relay_board::{escribir, filas, mando, reunir};

use crate::status::{cargar_decisiones, diferencias, sellos, tablero_de};
use relay_engine::tablero::texto_fila;

/// Records one hand decision as a `ticket.decidido` event (FUENTE-UNICA
/// step 2): the event is the decision; the STATUS cell is regenerated
/// from it below, never written by hand as a second source.
fn registrar_decision(
    gestion: &Path,
    ticket: &str,
    estado: &str,
    nota: &str,
    origen: &str,
) -> Result<(), String> {
    let mut base = relay_log::conectar(&relay_log::ruta_db(&gestion.join("inbox")))
        .map_err(|e| format!("{ticket}: no se pudo abrir el registro de decisiones; {e}"))?;
    relay_log::record_ticket_decision(
        &mut base,
        ticket,
        estado,
        nota,
        &relay_core::entorno::now_stamp(),
        "relay-status",
        relay_log::Origen::numerado(origen),
    )
    .map_err(|e| format!("{ticket}: no se registró la decisión; {e}"))?;
    Ok(())
}

/// The governing written state of a ticket: its latest decision when
/// one exists, else the State cell (legacy fallback).
fn estado_vigente(gestion: &Path, ticket: &str, celda: &str) -> String {
    cargar_decisiones(gestion)
        .get(ticket)
        .and_then(|d| relay_core::names::board_state_of(&d.estado).map(str::to_string))
        .unwrap_or_else(|| {
            relay_core::names::board_state_of(celda)
                .unwrap_or_default()
                .to_string()
        })
}

fn escribe_decision(
    gestion: &Path,
    ticket: &str,
    texto: &str,
    estado: &str,
    nota: &str,
    verbo: &str,
) -> Result<String, String> {
    let (actualizado, _) = sellos();
    let rows = filas::filas(gestion, Some(ticket), "STATUS.md");
    if rows.is_empty() {
        return Err(format!("{ticket}: sin fila en los epic-*/STATUS.md"));
    }
    if rows.len() > 1 {
        let rutas = rows
            .iter()
            .map(|(r, _, _)| r.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!("{ticket}: fila duplicada en {rutas}"));
    }
    let (ruta, _, celdas) = &rows[0];
    // Only the NEW state is checked against the derived ones
    // (`mando::validar_marcar`): a derived row (pending, in progress…) is
    // exactly what a manual decision (dropped, deferred) moves out of.
    // The current state is the governing one (decision event, else the
    // generated cell).
    let actual = estado_vigente(gestion, ticket, celdas.get(3).map_or("", String::as_str));
    if actual == "dropped" {
        return Err(format!(
            "{ticket}: dropped es final (los derivados se recalculan, no se escriben)"
        ));
    }
    if verbo == "reactivar" && actual != "deferred" {
        return Err(format!(
            "{ticket}: reactivar solo sale de deferred (la fila está en «{actual}»)"
        ));
    }
    registrar_decision(gestion, ticket, estado, nota, "status.marcar")?;
    escribir::ensure_generated_header(ruta)
        .map_err(|e| format!("{ticket}: no se escribió; {e}"))?;
    escribir::escribir_celda(ruta, ticket, texto, &actualizado)
        .map_err(|e| format!("{ticket}: no se escribió; {e}"))?;
    Ok(format!(
        "{ticket}: {actual} → {} en {}",
        texto.split_whitespace().next().unwrap_or(texto),
        ruta.display()
    ))
}

pub(super) fn cmd_marcar(gestion: &Path, args: &[String]) -> i32 {
    let (Some(ticket), Some(nuevo)) = (args.first().cloned(), args.get(1).cloned()) else {
        eprintln!("uso: relay status marcar RAIZ TICKET ESTADO [--nota TEXTO]");
        return 2;
    };
    let nota = tomar(args, "--nota").unwrap_or_default();
    if let Err(e) = mando::validar_marcar(&ticket, &nuevo, &nota) {
        eprintln!("error: {e}");
        return 2;
    }
    // PUE-3 (issue #2566 falla 4): a RAIZ naming the inbox itself resolves
    // to a nested root (`<gestion>/inbox/inbox`); refuse before opening
    // any database there, naming the gestion root and the exact fix.
    let raiz_db = gestion.join("inbox");
    if relay_core::inbox::not_inbox_reason(&raiz_db)
        .is_some_and(|m| m.contains("nested in an inbox"))
    {
        let raiz_gestion = gestion.parent().unwrap_or(gestion);
        eprintln!(
            "error: la raíz ({}) está anidada dentro de su buzón; pasa la \
             gestión raíz ({}) como RAIZ, no su inbox: {}",
            gestion.display(),
            raiz_gestion.display(),
            relay_core::inbox::arreglo_gestion_anidada(None)
        );
        return 2;
    }
    let (_, hoy) = sellos();
    let rows = filas::filas(gestion, Some(&ticket), "STATUS.md");
    let anterior = rows
        .first()
        .map(|(_, _, c)| c.get(3).cloned().unwrap_or_default())
        .unwrap_or_default();
    let base = nota.split_whitespace().collect::<Vec<_>>().join(" ");
    let texto = match mando::texto_decision(&nuevo, &base, &hoy, &anterior) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    match escribe_decision(gestion, &ticket, &texto, &nuevo, &base, "marcar") {
        Ok(linea) => {
            println!("{linea}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

pub(super) fn cmd_reactivar(gestion: &Path, args: &[String]) -> i32 {
    let Some(ticket) = args.first().cloned() else {
        eprintln!("uso: relay status reactivar RAIZ TICKET --nota PORQUE");
        return 2;
    };
    let nota = tomar(args, "--nota").unwrap_or_default();
    let rows = filas::filas(gestion, Some(&ticket), "STATUS.md");
    let celda_actual = rows
        .first()
        .map(|(_, _, c)| c.get(3).cloned().unwrap_or_default())
        .unwrap_or_default();
    let actual = estado_vigente(gestion, &ticket, &celda_actual);
    if let Err(e) = mando::validar_reactivar(&ticket, &actual, &nota) {
        eprintln!("error: {e}");
        return 2;
    }
    let mut tablero = tablero_de(gestion);
    // The governing `deferred` decision must not govern this derivation,
    // or it derives `deferred` again and the event below repeats it.
    // Drop it from the gathered board: receipts and main decide, and
    // the decision recorded afterwards (the derived state) supersedes it.
    tablero.decisiones.remove(&ticket);
    let (derivado, _) = reunir::derivar_ticket(&tablero, &ticket, "pending", &|t| {
        relay_board::partes::partes(gestion, t).len()
    });
    let (_, hoy) = sellos();
    let base = format!(
        "reactivado: {}",
        nota.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    let texto = match mando::texto_decision(&derivado, &base, &hoy, "") {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    match escribe_decision(gestion, &ticket, &texto, &derivado, &base, "reactivar") {
        Ok(linea) => {
            println!("{linea}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

/// `[mapa] alta` over the files the alta commands themselves name,
/// printed for whoever registers the ticket (ALTA-MAPA): fail-open, so a
/// missing config, a failed or timed-out command or no discovered file
/// leaves the alta exactly as already printed, with only the measurement
/// line in the tick log. The project is the one `repo_de` resolves for
/// this gestion, the same checkout the launcher's `{proyecto}` names.
fn mapa_del_alta(gestion: &Path, titulo: &str) {
    let proyecto = relay_config::repo_de(gestion, gestion.parent().unwrap_or(gestion));
    let cfg = relay_config::proyecto::leer(&proyecto)
        .ok()
        .and_then(|c| c.mapa);
    let proyecto = proyecto.to_string_lossy().into_owned();
    let (cuerpo, medicion) =
        relay_engine_base::lanzador::mapa::generar_alta(cfg.as_ref(), titulo, &proyecto);
    relay_engine_base::lanzador::mapa::registrar_alta(&gestion.join("inbox"), &medicion);
    if let Some(cuerpo) = cuerpo {
        println!();
        println!("Mapa de los Files: revisa quién los usa fuera de Files y sus gemelos");
        println!("{cuerpo}");
    }
}

/// `Some(message)` when `buzon` is no declared role's mailbox in this
/// gestion's project: the wake path (`efectos_motor::board_rows`, via
/// `es_pm`) only wakes a Lane cell naming a declared mailbox, so an alta
/// or reasignar to an undeclared one orphans the ticket silently. The
/// project resolves exactly like [`mapa_del_alta`] (`repo_de`, then the
/// gestion's own config overlaid by `roles_efectivos_en`); a mailbox
/// that cannot be read counts as the empty config, whose PO default
/// still passes. Declaration is all that is required: a declared
/// mailbox whose folder/session is created later stays valid, so no
/// existence on disk is ever demanded here.
fn lane_no_declarada(gestion: &Path, ticket: &str, buzon: &str) -> Option<String> {
    let buzon = buzon.trim();
    let proyecto = relay_config::repo_de(gestion, gestion.parent().unwrap_or(gestion));
    let cfg = relay_config::proyecto::leer(&proyecto)
        .unwrap_or_else(|_| relay_config::ProyectoConfig::vacia());
    let roles = relay_config::roles_efectivos_en(&cfg, gestion);
    if relay_config::roles::es_buzon_de_rol(&roles, buzon) {
        return None;
    }
    Some(format!(
        "{ticket}: buzón «{buzon}» no declarado: ningún rol de \
         .agent-relay/proyecto.toml lo usa y nadie lo despertará; declara \
         el rol ([roles.<rol>] buzon = \"{buzon}\") o usa el buzón del PO \
         ({})",
        relay_config::po_de(&cfg)
    ))
}

pub(super) fn cmd_alta(gestion: &Path, args: &[String]) -> i32 {
    let Some(ticket) = args.first().cloned() else {
        eprintln!("uso: relay status alta RAIZ TICKET --titulo T --pm BUZON [--depende|--deps D]");
        return 2;
    };
    let titulo = tomar(args, "--titulo").unwrap_or_default();
    let pm = tomar(args, "--pm").unwrap_or_default();
    // `--depende` is the flag alta has always taken; `--deps` is the
    // alias the tickets name for the same argument.
    let argumento = tomar(args, "--depende").or_else(|| tomar(args, "--deps"));
    if let Err(e) = mando::validar_alta(&ticket, &titulo, &pm) {
        eprintln!("error: {e}");
        return 2;
    }
    if let Some(aviso) = lane_no_declarada(gestion, &ticket, &pm) {
        eprintln!("error: {aviso}");
        return 2;
    }
    // Same format/anti-cycle block as `cmd_depende` (`deps_de_argumento`);
    // existence against the derived rows is checked below, once the
    // final list (argument or body) is known.
    let ids_argumento = match argumento.as_deref() {
        None => None,
        Some(dep) => match mando::deps_de_argumento(&ticket, dep) {
            Ok(ids) => Some(ids),
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        },
    };
    let mut candidatas: Vec<PathBuf> = Vec::new();
    if let Ok(epicas) = std::fs::read_dir(gestion) {
        let mut epicas: Vec<PathBuf> = epicas
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
            })
            .collect();
        epicas.sort();
        for epica in epicas {
            let p = epica.join("tickets").join(format!("{ticket}.md"));
            if p.is_file() {
                candidatas.push(p);
            }
        }
    }
    if candidatas.is_empty() {
        eprintln!("error: {ticket}: sin archivo epic-*/tickets/{ticket}.md");
        return 2;
    }
    if candidatas.len() > 1 {
        eprintln!("error: {ticket}: ticket duplicado");
        return 2;
    }
    // Dependencies declared in the ticket body (`**Depends on:**` /
    // `**Deps:**` / `**Depende de:**`, read by the one ticket reader):
    // without an argument they fill the column, with a different
    // argument the alta is refused naming both lists.
    let texto_ticket = std::fs::read_to_string(&candidatas[0]).unwrap_or_default();
    let del_cuerpo = match relay_rules::ticket::deps_declaradas(&texto_ticket) {
        None => None,
        Some(declaradas) => match mando::deps_de_argumento(&ticket, &declaradas.join(",")) {
            Ok(ids) => Some(ids),
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        },
    };
    let mut copiadas_del_cuerpo: Option<Vec<String>> = None;
    let ids = match (&del_cuerpo, &ids_argumento) {
        (Some(cuerpo), Some(arg)) => {
            let mut cuerpo_ord = cuerpo.clone();
            cuerpo_ord.sort();
            cuerpo_ord.dedup();
            let mut arg_ord = arg.clone();
            arg_ord.sort();
            arg_ord.dedup();
            if cuerpo_ord != arg_ord {
                let fmt = |v: &Vec<String>| {
                    if v.is_empty() {
                        "—".to_string()
                    } else {
                        v.join(",")
                    }
                };
                eprintln!(
                    "error: {ticket}: --deps/--depende «{}» distinto de las dependencias del cuerpo «{}»",
                    fmt(arg),
                    fmt(cuerpo)
                );
                return 2;
            }
            arg.clone()
        }
        (Some(cuerpo), None) => {
            copiadas_del_cuerpo = Some(cuerpo.clone());
            cuerpo.clone()
        }
        (None, Some(arg)) => arg.clone(),
        (None, None) => Vec::new(),
    };
    for dep in &ids {
        if filas::filas(gestion, Some(dep), "STATUS.md").is_empty()
            && filas::filas(gestion, Some(dep), "STATUS-archivo.md").is_empty()
        {
            eprintln!("error: {ticket}: dependencia inexistente {dep}");
            return 2;
        }
    }
    if !filas::filas(gestion, Some(&ticket), "STATUS.md").is_empty() {
        eprintln!("error: {ticket}: ya tiene fila en un STATUS");
        return 2;
    }
    // Ticket-only focus rules reach whoever creates a ticket here, not
    // every anchor: unseen since this mailbox's last `relay ancla`
    // (marker fingerprint), print them whole, write nothing, exit 1.
    // The marker is updated now, so repeating this command goes
    // through; `relay ancla` clears it and a new rule changes the
    // fingerprint, so either one shows them again.
    {
        let buzon_env = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
        let buzon_marca = crate::ancla::buzon_de_marca(gestion, &buzon_env);
        let filas_ticket = crate::ancla::filas_reglas_ticket(&gestion.join("focus"), gestion);
        if !filas_ticket.is_empty() {
            let huella = crate::ancla::huella_reglas_ticket(&filas_ticket);
            if crate::ancla::marca_reglas_ticket(gestion, &buzon_marca).as_deref()
                != Some(huella.as_str())
            {
                crate::ancla::guardar_marca_reglas_ticket(gestion, &buzon_marca, &huella);
                println!("{}", crate::ancla::texto_reglas_ticket(&filas_ticket));
                eprintln!(
                    "{ticket}: no se creó la fila. Revisa el ticket contra las reglas de arriba y repite el mismo comando para crearla."
                );
                return 1;
            }
        }
    }
    // DICE-RESULTADO: warn (never refuse) when the epic has `## Resultados`
    // and the ticket names none, a missing one, or one that already
    // `cumple`. The epic is the ticket file's own (`EPIC.md` beside
    // `tickets/`); the rows come from the one reader, `resultados_de`.
    let avisos_resultados: Vec<String> = candidatas[0]
        .parent()
        .and_then(|p| p.parent())
        .and_then(|epica| std::fs::read_to_string(epica.join("EPIC.md")).ok())
        .and_then(|texto_epica| relay_board::focus::resultados_de(&texto_epica))
        .map(|filas| {
            relay_board::focus::avisos_resultados(
                &filas,
                relay_rules::ticket::aporta_a_declarados(&texto_ticket).as_deref(),
            )
        })
        .unwrap_or_default();
    // Normalized exactly like `cmd_depende` (`ids.join(",")`, `—` when none),
    // so the row matches a later `depende` write.
    let depende = if ids.is_empty() {
        "—".to_string()
    } else {
        ids.join(",")
    };
    let ruta = candidatas[0]
        .parent()
        .and_then(|p| p.parent())
        .map(|e| e.join("STATUS.md"))
        .unwrap_or_else(|| gestion.join("STATUS.md"));
    if !ruta.is_file() {
        let epica = ruta
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cabecera = format!(
            "# STATUS · {epica}\n{}\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n",
            escribir::GENERATED_HEADER
        );
        if let Some(padre) = ruta.parent() {
            let _ = std::fs::create_dir_all(padre);
        }
        if std::fs::write(&ruta, cabecera).is_err() {
            eprintln!("error: {ticket}: no se pudo crear {}", ruta.display());
            return 2;
        }
    }
    let (actualizado, hoy) = sellos();
    let rel = candidatas[0]
        .strip_prefix(gestion)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| format!("tickets/{ticket}.md"));
    let fila = mando::texto_fila_alta(&ticket, &titulo, &pm, &depende, &hoy, &actualizado, &rel);
    let antes = std::fs::read_to_string(&ruta).unwrap_or_default();
    let mut lineas: Vec<String> = antes.split('\n').map(str::to_string).collect();
    if lineas.last().is_some_and(|l| l.is_empty()) {
        lineas.insert(lineas.len() - 1, fila);
    } else {
        lineas.push(fila);
    }
    let lineas = escribir::with_generated_header(&lineas);
    match escribir::escribir_atomico(&ruta, &antes, &lineas) {
        Ok(()) => {
            if let Some(copias) = &copiadas_del_cuerpo {
                if !copias.is_empty() {
                    println!("{ticket}: dependencias del cuerpo: {}", copias.join(","));
                }
            }
            for aviso in &avisos_resultados {
                println!("aviso: {ticket}: {aviso}");
            }
            println!("{ticket}: alta en {} (pending {hoy})", ruta.display());
            mapa_del_alta(gestion, &titulo);
            0
        }
        Err(e) => {
            eprintln!("error: {ticket}: no se escribió; {e}");
            2
        }
    }
}

pub(super) fn cmd_depende(gestion: &Path, args: &[String]) -> i32 {
    let (Some(ticket), Some(deps)) = (args.first().cloned(), args.get(1).cloned()) else {
        eprintln!("uso: relay status depende RAIZ TICKET DEPS");
        return 2;
    };
    let ids = match mando::deps_de_argumento(&ticket, &deps) {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let rows = filas::filas(gestion, Some(&ticket), "STATUS.md");
    if rows.is_empty() {
        eprintln!("error: {ticket}: sin fila en los epic-*/STATUS.md");
        return 2;
    }
    if rows.len() > 1 {
        eprintln!("error: {ticket}: fila duplicada");
        return 2;
    }
    for dep in &ids {
        if filas::filas(gestion, Some(dep), "STATUS.md").is_empty()
            && filas::filas(gestion, Some(dep), "STATUS-archivo.md").is_empty()
        {
            eprintln!("error: {ticket}: dependencia inexistente {dep}");
            return 2;
        }
    }
    let valor = if ids.is_empty() {
        "—".to_string()
    } else {
        ids.join(",")
    };
    match escribir::escribir_columna(&rows[0].0, &ticket, 2, &valor) {
        Ok(()) => {
            println!("{ticket}: Depende → «{valor}» en {}", rows[0].0.display());
            0
        }
        Err(e) => {
            eprintln!("error: {ticket}: no se escribió; {e}");
            2
        }
    }
}

pub(super) fn cmd_reasignar(gestion: &Path, args: &[String]) -> i32 {
    let (Some(ticket), Some(pm)) = (args.first().cloned(), args.get(1).cloned()) else {
        eprintln!("uso: relay status reasignar RAIZ TICKET BUZON");
        return 2;
    };
    if let Err(e) = mando::validar_pm(&ticket, &pm) {
        eprintln!("error: {e}");
        return 2;
    }
    if let Some(aviso) = lane_no_declarada(gestion, &ticket, &pm) {
        eprintln!("error: {aviso}");
        return 2;
    }
    let rows = filas::filas(gestion, Some(&ticket), "STATUS.md");
    if rows.is_empty() {
        eprintln!("error: {ticket}: sin fila en los epic-*/STATUS.md");
        return 2;
    }
    if rows.len() > 1 {
        eprintln!("error: {ticket}: fila duplicada");
        return 2;
    }
    match escribir::escribir_columna(&rows[0].0, &ticket, 1, pm.trim()) {
        Ok(()) => {
            println!(
                "{ticket}: Lane → «{}» en {}",
                pm.trim(),
                rows[0].0.display()
            );
            0
        }
        Err(e) => {
            eprintln!("error: {ticket}: no se escribió; {e}");
            2
        }
    }
}

/// Splits a legacy hand-written cell (`<estado> <fecha> (<nota>)`) into
/// its date and note for seeding (`seed_legacy_decisions`).
fn split_decision_cell(estado: &str, celda: &str) -> (String, String) {
    let resto = celda.trim().trim_matches('*').trim();
    let resto = resto.strip_prefix(estado).unwrap_or(resto).trim();
    let es_fecha = |t: &str| {
        let b = t.as_bytes();
        b.len() == 10
            && b[4] == b'-'
            && b[7] == b'-'
            && b.iter()
                .enumerate()
                .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    };
    let (fecha, resto) = match resto.get(..10) {
        Some(f) if es_fecha(f) => (f.to_string(), resto[10..].trim()),
        _ => (String::new(), resto),
    };
    let nota = resto
        .strip_prefix('(')
        .and_then(|r| r.strip_suffix(')'))
        .unwrap_or(resto)
        .trim()
        .to_string();
    (fecha, nota)
}

/// One-time migration (FUENTE-UNICA step 2): hand decisions still only
/// written in State cells (`deferred`/`dropped`/`returned` + note)
/// become `ticket.decidido` events, once per ticket. After seeding the
/// event governs and the generated view renders it back; a hand edit of
/// the cell no longer creates a decision.
fn seed_legacy_decisions(gestion: &Path) -> Result<(), String> {
    let tablero = tablero_de(gestion);
    let mut candidatas: Vec<(String, String, String)> = Vec::new();
    for (_, _, celdas) in &tablero.filas {
        let ticket = celdas
            .first()
            .map(|c| c.split_whitespace().next().unwrap_or("").to_string())
            .unwrap_or_default();
        if ticket.is_empty() || ticket.to_lowercase() == "ticket" {
            continue;
        }
        if tablero.decisiones.contains_key(&ticket) {
            continue;
        }
        let celda = celdas.get(3).map_or("", String::as_str);
        let Some(estado) = relay_core::names::board_state_of(celda) else {
            continue;
        };
        if !relay_board::derivar::MANUALES.contains(&estado) {
            continue;
        }
        candidatas.push((ticket, estado.to_string(), celda.to_string()));
    }
    if candidatas.is_empty() {
        return Ok(());
    }
    let mut base = relay_log::conectar(&relay_log::ruta_db(&gestion.join("inbox")))
        .map_err(|e| format!("sembrar decisiones: {e}"))?;
    for (ticket, estado, celda) in &candidatas {
        let (fecha, nota) = split_decision_cell(estado, celda);
        let ts = if fecha.is_empty() {
            relay_core::entorno::now_stamp()
        } else {
            format!("{fecha}T00:00:00Z")
        };
        relay_log::record_ticket_decision(
            &mut base,
            ticket,
            estado,
            &nota,
            &ts,
            "relay-status",
            relay_log::Origen::numerado(format!("ticket.decidido.seed:{ticket}")),
        )
        .map_err(|e| format!("sembrar decisiones: {e}"))?;
    }
    Ok(())
}

pub(super) fn cmd_sincronizar(gestion: &Path) -> i32 {
    if let Err(e) = seed_legacy_decisions(gestion) {
        eprintln!("error: sincronizar: {e}");
        return 2;
    }
    for ruta in filas::tableros(gestion, "STATUS.md") {
        if let Err(e) = escribir::ensure_generated_header(&ruta) {
            eprintln!("error: sincronizar: no se escribió {}; {e}", ruta.display());
            return 2;
        }
    }
    let tablero = tablero_de(gestion);
    let diff = diferencias(gestion, &tablero);
    if diff.is_empty() {
        println!("ok");
        return 0;
    }
    let (actualizado, hoy) = sellos();
    let mut por_ruta: BTreeMap<PathBuf, Vec<(String, String, String)>> = BTreeMap::new();
    let mut lineas = Vec::new();
    for (ruta, ticket, celdas, derivado, motivo) in &diff {
        let resultado = texto_fila(&tablero, ticket, celdas, derivado, motivo, &hoy);
        match resultado {
            Ok(texto) => {
                por_ruta.entry(ruta.clone()).or_default().push((
                    ticket.clone(),
                    texto,
                    actualizado.clone(),
                ));
                lineas.push(reunir::linea_migrar(ruta, ticket, celdas, derivado, motivo));
            }
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        }
    }
    for (ruta, cambios) in &por_ruta {
        if let Err(e) = escribir::escribir_celdas(ruta, cambios) {
            eprintln!("error: sincronizar: no se escribió {}; {e}", ruta.display());
            return 2;
        }
    }
    for linea in lineas {
        println!("{linea}");
    }
    0
}
