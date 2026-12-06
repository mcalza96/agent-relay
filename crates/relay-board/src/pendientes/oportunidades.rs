//! The composed opportunity items and their routes (`oportunidades_items`).
#![forbid(unsafe_code)]

/// One launchable row as the projection sees it.
#[derive(Debug, Clone, Default)]
pub struct Lanzable {
    pub ticket: String,
    pub pm: String,
    pub motivo: Option<String>,
    pub linea: Option<String>,
    pub epic: String,
    pub archivos: Vec<String>,
    pub orden_drop: String,
}

/// One quiet open delivery as the projection sees it.
#[derive(Debug, Clone, Default)]
pub struct Firma {
    pub texto: String,
    pub etiqueta: String,
    pub pm: String,
    pub objeto: String,
    pub head: String,
    /// The caller already sent this head's signature: skip it here.
    pub omitir: bool,
}

/// One watched row as the projection sees it.
#[derive(Debug, Clone, Default)]
pub struct Vigilado {
    pub ticket: String,
    pub epic: String,
    pub hash_actual: String,
    pub hash_reg: String,
    pub previo_po: bool,
    pub previo_tecnico: bool,
    pub quieto: f64,
    pub asistente: String,
}

/// One launchable's dependency edge for the jam report.
#[derive(Debug, Clone, Default)]
pub struct Traba {
    pub ticket: String,
    pub epic: String,
    pub dep: String,
    pub estados_dep: Vec<String>,
    pub en_tablero: bool,
    pub cerrada: bool,
    pub resto_deps: Vec<String>,
    pub gestion: String,
    pub orden_drop: String,
}

/// The composed opportunity items and their routes (`oportunidades_items`).
#[derive(Debug, Clone, Default)]
pub struct Oportunidades {
    pub items: Vec<(String, String)>,
    pub rutas: Vec<Ruta>,
}

/// Where an opportunity item goes when it becomes a notice.
#[derive(Debug, Clone, Default)]
pub struct Ruta {
    pub clave: String,
    pub pm: String,
    pub objeto: String,
    pub head: String,
    pub categoria: String,
}

/// Whether a dependency state counts as terminal (`_empieza` over `OPO_TERMINAL`).
fn empieza_terminal(estado: &str) -> bool {
    ["closed", "dropped", "descartado", "fusionado"]
        .iter()
        .any(|t| estado.trim().starts_with(t))
}

/// Compose the opportunity items over gathered facts (no IO, no clock).
#[must_use]
pub fn oportunidades(
    root: &str,
    lanz: &[Lanzable],
    firmas: &[Firma],
    vigilados: &[Vigilado],
    trabas: &[Traba],
) -> Oportunidades {
    let mut salida = Oportunidades::default();
    for item in lanz {
        match item.motivo.as_deref() {
            None => {
                let destino = item
                    .linea
                    .as_deref()
                    .map(|l| format!(" --linea {l}"))
                    .unwrap_or_default();
                salida.items.push((
                    format!(
                        "lanzable: {} ({}, {}). Comando: python3 scripts/relay.py inbox lanzar {root} --pm {pm} --ticket {t}{destino} --prompt <ruta-al-prompt> --repo <repo>",
                        item.ticket,
                        item.epic,
                        item.archivos.join(", "),
                        root = root,
                        pm = item.pm,
                        t = item.ticket,
                    ),
                    item.ticket.clone(),
                ));
                salida.rutas.push(Ruta {
                    clave: item.ticket.clone(),
                    pm: item.pm.clone(),
                    objeto: item.ticket.clone(),
                    head: "lanzable".to_string(),
                    categoria: "lanzable".to_string(),
                });
            }
            Some("sin archivos declarados") => {
                salida.items.push((
                    format!(
                        "sin archivos declarados: {} ({}) no trae `## Files`, no es lanzable. Accion: declara sus archivos en epic-*/tickets/{}.md o muevelo a dropped: {}",
                        item.ticket, item.epic, item.ticket, item.orden_drop
                    ),
                    item.ticket.clone(),
                ));
                salida.rutas.push(Ruta {
                    clave: item.ticket.clone(),
                    pm: String::new(),
                    objeto: item.ticket.clone(),
                    head: String::new(),
                    categoria: "po".to_string(),
                });
            }
            Some(_) => continue, // blocks are reported with their motive
        }
    }
    for firma in firmas {
        let categoria = if firma.texto.starts_with("espera:") && firma.texto.contains("sin merge") {
            if firma.omitir {
                continue; // this head's signature already went out
            }
            "sin-merge"
        } else if firma.texto.starts_with("devuelta, esperando") {
            "devuelta"
        } else {
            "po" // merged PR: propose the close
        };
        salida
            .items
            .push((firma.texto.clone(), firma.etiqueta.clone()));
        salida.rutas.push(Ruta {
            clave: firma.etiqueta.clone(),
            pm: firma.pm.clone(),
            objeto: firma.objeto.clone(),
            head: firma.head.clone(),
            categoria: categoria.to_string(),
        });
    }
    for v in vigilados {
        if !(v.previo_po && v.previo_tecnico) || v.hash_actual != v.hash_reg {
            continue;
        }
        salida.items.push((
            format!(
                "plazo vencido: {} ({}) quieto hace {:.0} min pese a los avisos a PO y {}. Accion: interviene a mano (reasigna o cierra el ticket)",
                v.ticket, v.epic, v.quieto, v.asistente
            ),
            v.ticket.clone(),
        ));
        salida.rutas.push(Ruta {
            clave: v.ticket.clone(),
            pm: String::new(),
            objeto: v.ticket.clone(),
            head: String::new(),
            categoria: "po".to_string(),
        });
    }
    for t in trabas {
        if !t.en_tablero || t.cerrada {
            continue;
        }
        // The dep is terminal and will never deliver: that is the jam.
        if !t.estados_dep.iter().all(|e| empieza_terminal(e)) {
            continue;
        }
        let resto = if t.resto_deps.is_empty() {
            "—".to_string()
        } else {
            t.resto_deps.join(",")
        };
        salida.items.push((
            format!(
                "traba: {} ({}) espera a {} ({}), que no se va a entregar. Accion: python3 scripts/relay.py status depende {} {} {}, o mueve {} a dropped: {}",
                t.ticket,
                t.epic,
                t.dep,
                t.estados_dep.join(", "),
                t.gestion,
                t.ticket,
                resto,
                t.ticket,
                t.orden_drop
            ),
            format!("{}<-{}", t.ticket, t.dep),
        ));
        salida.rutas.push(Ruta {
            clave: format!("{}<-{}", t.ticket, t.dep),
            pm: String::new(),
            objeto: t.ticket.clone(),
            head: String::new(),
            categoria: "po".to_string(),
        });
    }
    salida
}
