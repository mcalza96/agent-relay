//! Writes and bridge ops for `relay status` (second half of `status.rs`).
//!
//! Kept apart so each file stays under 400 lines: pure CLI glue over
//! [`relay_board`] writes, no derivation here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use relay_board::{derivar, escribir, filas, mando, reunir};

use crate::status::{diferencias, gestion_de, sellos, tablero_de};

fn escribe_decision(
    gestion: &Path,
    ticket: &str,
    texto: &str,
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
    let actual = filas::estado_de(celdas.get(3).map_or("", String::as_str)).unwrap_or_default();
    if derivar::DERIVADOS.contains(&actual.as_str()) && verbo == "marcar" {
        return Err(format!(
            "{ticket}: {actual} se deriva de los recibos y de main; no se escribe a mano"
        ));
    }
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
    escribir::escribir_celda(ruta, ticket, texto, &actualizado)
        .map_err(|e| format!("{ticket}: no se escribió; {e}"))?;
    Ok(format!(
        "{ticket}: {actual} → {} en {}",
        texto.split_whitespace().next().unwrap_or(texto),
        ruta.display()
    ))
}

fn tomar(args: &[String], flag: &str) -> Option<String> {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == flag {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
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
    match escribe_decision(gestion, &ticket, &texto, "marcar") {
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
    let actual = rows
        .first()
        .map(|(_, _, c)| filas::estado_de(c.get(3).map_or("", String::as_str)).unwrap_or_default())
        .unwrap_or_default();
    if let Err(e) = mando::validar_reactivar(&ticket, &actual, &nota) {
        eprintln!("error: {e}");
        return 2;
    }
    let tablero = tablero_de(gestion);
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
    match escribe_decision(gestion, &ticket, &texto, "reactivar") {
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

pub(super) fn cmd_alta(gestion: &Path, args: &[String]) -> i32 {
    let Some(ticket) = args.first().cloned() else {
        eprintln!("uso: relay status alta RAIZ TICKET --titulo T --pm PM [--depende D]");
        return 2;
    };
    let titulo = tomar(args, "--titulo").unwrap_or_default();
    let pm = tomar(args, "--pm").unwrap_or_default();
    let depende = tomar(args, "--depende").unwrap_or_else(|| "—".to_string());
    if let Err(e) = mando::validar_alta(&ticket, &titulo, &pm) {
        eprintln!("error: {e}");
        return 2;
    }
    // Same block as `cmd_depende`: format, anti-cycle (`deps_de_argumento`)
    // and existence against the derived rows, before building the row, so
    // no writer path leaves a dep without a row (RUST-68 → RUST-60-ENTREGAR).
    let ids = match mando::deps_de_argumento(&ticket, &depende) {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    for dep in &ids {
        if filas::filas(gestion, Some(dep), "STATUS.md").is_empty()
            && filas::filas(gestion, Some(dep), "STATUS-archivo.md").is_empty()
        {
            eprintln!("error: {ticket}: dependencia inexistente {dep}");
            return 2;
        }
    }
    // Normalized exactly like `cmd_depende` (`ids.join(",")`, `—` when none),
    // so the row matches a later `depende` write.
    let depende = if ids.is_empty() {
        "—".to_string()
    } else {
        ids.join(",")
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
            "# STATUS · {epica}\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n"
        );
        if let Some(padre) = ruta.parent() {
            let _ = std::fs::create_dir_all(padre);
        }
        if std::fs::write(&ruta, cabecera).is_err() {
            eprintln!("error: {ticket}: no se pudo crear {}", ruta.display());
            return 2;
        }
    }
    if !filas::filas(gestion, Some(&ticket), "STATUS.md").is_empty() {
        eprintln!("error: {ticket}: ya tiene fila en un STATUS");
        return 2;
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
    match escribir::escribir_atomico(&ruta, &antes, &lineas) {
        Ok(()) => {
            println!("{ticket}: alta en {} (pending {hoy})", ruta.display());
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
        eprintln!("uso: relay status reasignar RAIZ TICKET PM");
        return 2;
    };
    if let Err(e) = mando::validar_pm(&ticket, &pm) {
        eprintln!("error: {e}");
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

pub(super) fn cmd_sincronizar(gestion: &Path) -> i32 {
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
        let anterior = celdas.get(3).cloned().unwrap_or_default();
        match mando::texto_auto(derivado, motivo, &hoy, &anterior) {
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

pub(super) fn cmd_sin_retroceso(args: &[String]) -> i32 {
    // Single implementation: both trees would derive with this binary, so no
    // cross-version drift is possible. Derive once over the gestion snapshot.
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if pos.len() < 3 {
        eprintln!("uso: relay status sin-retroceso PROJECT HEAD ROOT [--main REF] [--estado-ok X]");
        return 2;
    }
    let root = pos[2];
    let estado_ok = tomar(args, "--estado-ok").unwrap_or_default();
    let gestion = if root.ends_with("inbox") {
        PathBuf::from(root.trim_end_matches("/inbox"))
    } else {
        gestion_de(root)
    };
    let tablero = tablero_de(&gestion);
    let tickets: BTreeSet<String> = tablero
        .filas
        .iter()
        .filter_map(|(_, _, c)| c.first().cloned())
        .map(|c| c.split_whitespace().next().unwrap_or("").to_string())
        .filter(|t| !t.is_empty() && t != "Ticket")
        .collect();
    let nota = relay_board::freno::nota_revision(
        tickets.len(),
        &[],
        None,
        (!estado_ok.is_empty()).then_some(estado_ok.as_str()),
    );
    println!("{nota}");
    0
}
