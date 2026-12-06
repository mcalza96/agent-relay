//! The PM projection and plan lines: rows with motive, unread mail, cutoff.
#![forbid(unsafe_code)]

/// One owned row for the PM projection.
#[derive(Debug, Clone, Default)]
pub struct FilaPm {
    pub ticket: String,
    pub archivos: Vec<String>,
    pub motivo: Option<String>,
}

/// One open delivery for the PM projection.
#[derive(Debug, Clone, Default)]
pub struct EntregaPm {
    pub pid: String,
    pub estado: String,
    pub ticket: String,
    pub linea: String,
}

/// One unread message for the PM projection.
#[derive(Debug, Clone, Default)]
pub struct NoLeido {
    pub id: String,
    pub remitente: String,
    pub texto: String,
}

/// The PM's rows with their motive, open deliveries and unread mail (`_pm`).
#[must_use]
pub fn pm_lineas(
    buzon: &str,
    mias: &[FilaPm],
    abiertas: &[EntregaPm],
    no_leidos: &[NoLeido],
) -> Vec<String> {
    let mut lineas = vec![format!("{buzon}:")];
    if mias.is_empty() {
        lineas.push("filas: ninguna sin cerrar".to_string());
    }
    for fila in mias {
        lineas.push(format!(
            "fila: {} ({}): {}",
            fila.ticket,
            fila.archivos.join(", "),
            fila.motivo.as_deref().unwrap_or("lanzable")
        ));
    }
    if abiertas.is_empty() {
        lineas.push("entregas: ninguna abierta".to_string());
    }
    for e in abiertas {
        lineas.push(
            format!(
                "entrega: {} (status {}, ticket {}) {}",
                e.pid,
                if e.estado.is_empty() { "?" } else { &e.estado },
                if e.ticket.is_empty() { "?" } else { &e.ticket },
                e.linea,
            )
            .trim_end()
            .to_string(),
        );
    }
    if no_leidos.is_empty() {
        lineas.push("no leidos: ninguno".to_string());
    }
    for m in no_leidos {
        lineas.push(format!(
            "no leido: {} from {} \u{b7} {}",
            m.id, m.remitente, m.texto
        ));
    }
    lineas
}

/// One advance line per plan (`_planes` formats over `focus.avance_plan`).
#[must_use]
pub fn linea_plan(
    nombre: &str,
    main: usize,
    total: usize,
    sigue: Option<&str>,
    motivo: &str,
) -> String {
    match sigue {
        None => format!("plan {nombre}: {main}/{total} en main; archívalo"),
        Some(s) => format!("plan {nombre}: {main}/{total} en main; sigue {s} ({motivo})"),
    }
}

/// The cutoff the projection reads, or today (`_corte`).
///
/// `corte_raw` is the stored `corte_arranque` (`%Y-%m-%d %H:%M %z`); any other
/// shape falls back to today, without ever writing the state.
#[must_use]
pub fn corte(corte_raw: Option<&str>, hoy: &str) -> String {
    if let Some(raw) = corte_raw {
        if calza_fmt(raw) {
            return raw.to_string();
        }
    }
    hoy.to_string()
}

fn calza_fmt(raw: &str) -> bool {
    // `%Y-%m-%d %H:%M %z`: shape check only, same as the `strptime` attempt.
    let b = raw.as_bytes();
    let num = |r: std::ops::Range<usize>| {
        b.get(r)
            .is_some_and(|s| s.iter().all(|c| c.is_ascii_digit()))
    };
    let ent = |r: std::ops::Range<usize>, min: u32, max: u32| {
        b.get(r).is_some_and(|s| {
            s.iter().all(|c| c.is_ascii_digit()) && {
                let v: u32 = s.iter().fold(0, |a, c| a * 10 + u32::from(*c - b'0'));
                v >= min && v <= max
            }
        })
    };
    b.len() == 22
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b' '
        && b[13] == b':'
        && b[16] == b' '
        && (b[17] == b'+' || b[17] == b'-')
        && num(0..4)
        && ent(5..7, 1, 12)
        && ent(8..10, 1, 31)
        && ent(11..13, 0, 23)
        && ent(14..16, 0, 59)
        && num(18..22)
}
