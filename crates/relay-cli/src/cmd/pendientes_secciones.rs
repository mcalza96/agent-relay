//! `pendientes_secciones` (RUST-70-STATUS): the PM/PO projection sections over gathered launchables.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use relay_board::{focus, pendientes as p};

use super::pendientes::{edad_fila, orden_drop, Abierta, Lanz};

pub(crate) fn seccion_pm(
    gestion: &Path,
    buzon: &str,
    lanz: &[Lanz],
    abiertas: &[(Abierta, String)],
    noleidos: &[(String, String, String)],
) -> Vec<String> {
    let mias: Vec<p::FilaLanzable> = lanz
        .iter()
        .filter(|f| f.pm == buzon)
        .map(|f| p::FilaLanzable {
            ticket: f.ticket.clone(),
            pm: f.pm.clone(),
            motivo: f.motivo.clone(),
            linea: f.linea.clone(),
            files: f.files.clone(),
            epic: f.epic.clone(),
        })
        .collect();
    let abs: Vec<(String, String, String, String)> = abiertas
        .iter()
        .filter(|(_, pm)| pm == buzon)
        .map(|(a, _)| {
            (
                a.pid.clone(),
                a.status.clone(),
                a.ticket.clone(),
                a.linea.clone(),
            )
        })
        .collect();
    let _ = gestion;
    p::seccion_pm(buzon, &mias, &abs, noleidos)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn seccion_po(
    gestion: &Path,
    root: &Path,
    _hoy: &str,
    ahora: f64,
    lanz: &[Lanz],
    filas_tab: &[(String, String, Vec<String>)],
    derivados: &HashMap<String, String>,
) -> Vec<String> {
    let por_ticket: HashMap<&str, Vec<(&String, &Vec<String>)>> = {
        let mut m: HashMap<&str, Vec<(&String, &Vec<String>)>> = HashMap::new();
        for (epic, t, celdas) in filas_tab {
            m.entry(t.as_str()).or_default().push((epic, celdas));
        }
        m
    };
    let cerrados: Vec<&str> = por_ticket
        .iter()
        .filter(|(_, rows)| {
            rows.iter().all(|(_, c)| {
                c.get(3)
                    .map_or("", String::as_str)
                    .trim()
                    .to_lowercase()
                    .starts_with("closed")
            })
        })
        .map(|(t, _)| *t)
        .collect();
    // Items: launchable rows and missing-files rows (single motive source).
    let mut items: Vec<(String, String)> = Vec::new();
    for f in lanz {
        if !matches!(f.motivo.as_deref(), None | Some("sin archivos declarados")) {
            continue;
        }
        let epic = por_ticket
            .get(f.ticket.as_str())
            .and_then(|rows| rows.first().map(|(e, _)| e.as_str()))
            .unwrap_or("?");
        if f.motivo.is_none() {
            let destino = f
                .linea
                .as_ref()
                .map_or(String::new(), |l| format!(" --linea {l}"));
            items.push((
                format!(
                    "lanzable: {} ({epic}, {}). Comando: relay inbox lanzar {} --pm {}{} --ticket {} --prompt <ruta-al-prompt> --repo <repo>",
                    f.ticket,
                    f.files.join(", "),
                    root.display(),
                    f.pm,
                    destino,
                    f.ticket,
                ),
                f.ticket.clone(),
            ));
        } else {
            items.push((
                format!(
                    "sin archivos declarados: {} ({epic}) no trae `## Files`, no es lanzable. Accion: declara sus archivos en epic-*/tickets/{}.md o muevelo a dropped: {}",
                    f.ticket,
                    f.ticket,
                    orden_drop(gestion, &f.ticket),
                ),
                f.ticket.clone(),
            ));
        }
    }
    // Traps: open deps that will never deliver.
    let mut trabas: Vec<(String, String)> = Vec::new();
    for f in lanz {
        let filas_f = por_ticket.get(f.ticket.as_str());
        let deps: Vec<String> = filas_f
            .and_then(|rows| rows.first())
            .map(|(_, c)| deps_de(c, &f.ticket))
            .unwrap_or_default();
        for d in &deps {
            let Some(objetivo) = por_ticket.get(d.as_str()) else {
                continue;
            };
            if cerrados.contains(&d.as_str()) {
                continue;
            }
            let estados: Vec<String> = objetivo
                .iter()
                .map(|(_, c)| c.get(3).map_or("", String::as_str).trim().to_lowercase())
                .collect();
            if estados.iter().all(|e| {
                ["closed", "dropped", "superseded", "descartado"]
                    .iter()
                    .any(|t| e.starts_with(t))
            }) {
                let quitar: Vec<String> = deps
                    .iter()
                    .filter(|x| x.as_str() != d.as_str())
                    .cloned()
                    .collect();
                let deps_txt = if quitar.is_empty() {
                    "—".to_string()
                } else {
                    quitar.join(",")
                };
                trabas.push((
                    format!(
                        "traba: {} espera a {d} ({}), que no se va a entregar. Accion: relay status depende {} {} {deps_txt}, o mueve {} a dropped: {}",
                        f.ticket,
                        estados.join(", "),
                        gestion.display(),
                        f.ticket,
                        f.ticket,
                        orden_drop(gestion, &f.ticket),
                    ),
                    format!("{}<-{d}", f.ticket),
                ));
            }
        }
    }
    let mut lineas = vec!["PO:".to_string()];
    lineas.extend(p::lineas_oportunidades(&items, &[]));
    // Cupo: quiet launchables over the threshold.
    let umbral = 10.0;
    let quietos: Vec<&Lanz> = lanz
        .iter()
        .filter(|f| f.motivo.is_none())
        .filter(|f| {
            por_ticket
                .get(f.ticket.as_str())
                .and_then(|r| r.first().map(|(_, c)| (*c).clone()))
                .and_then(|c| edad_fila(&c, ahora))
                .is_some_and(|m| m > umbral)
        })
        .collect();
    if quietos.is_empty() {
        lineas.push(format!("cupo ocioso: ninguno > {umbral:.0} min"));
    } else {
        lineas.push(format!(
            "cupo ocioso: {} lanzables quietos > {umbral:.0} min: {}",
            quietos.len(),
            quietos
                .iter()
                .map(|f| f.ticket.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // Gate queue (`records.gate_orden`: merge first, bug first, ts, seq).
    let pedidos = relay_gate::cola_io::leer(gestion).unwrap_or_default();
    let gp: Vec<p::GatePedido> = pedidos
        .iter()
        .map(|e| p::GatePedido {
            id: e.id.clone(),
            tipo: e.tipo.clone(),
            pr: e.pr.map(|n| n.to_string()),
            clase: e.clase.clone(),
            ticket: e.ticket.clone(),
            quien: e.quien.clone(),
            estado: e.estado.clone(),
            encolado_ts: e.encolado_ts,
            seq: e.seq,
            encolado: e
                .resto
                .get("encolado")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        })
        .collect();
    lineas.extend(p::cola_gates_lineas(&gp, ahora));
    // Plans over derived states (`_filas_status` grafts `estado_derivado`):
    // a `pending` row with its delivery in main counts as `closed` here.
    let mut planes: Vec<p::Plan> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(gestion.join("decisiones")) {
        let mut rutas: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|q| q.extension().is_some_and(|x| x == "md"))
            .collect();
        rutas.sort();
        for ruta in rutas {
            let texto = std::fs::read_to_string(&ruta).unwrap_or_default();
            let tickets = focus::tickets_header(&texto);
            if tickets.is_empty() {
                continue;
            }
            let mut estados = HashMap::new();
            let mut motivos = HashMap::new();
            for t in &tickets {
                // Derived first (like `_filas_status`), written as fallback.
                if let Some(d) = derivados.get(t) {
                    estados.insert(t.clone(), d.clone());
                }
                if let Some(f) = lanz.iter().find(|f| &f.ticket == t) {
                    motivos.insert(
                        t.clone(),
                        f.motivo.clone().unwrap_or_else(|| "lanzable".to_string()),
                    );
                }
            }
            // Fill written states where no derivado exists (same shape as
            // `_estado`: the raw State cell).
            for t in &tickets {
                if !estados.contains_key(t) {
                    if let Some(c) = por_ticket
                        .get(t.as_str())
                        .and_then(|rows| rows.first().map(|(_, c)| (*c).clone()))
                    {
                        estados.insert(t.clone(), c.get(3).cloned().unwrap_or_default());
                    }
                }
            }
            planes.push((
                ruta.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                tickets,
                estados,
                motivos,
            ));
        }
    }
    lineas.extend(p::planes_lineas(&planes));
    lineas
}

pub(crate) fn deps_de(celdas: &[String], ticket: &str) -> Vec<String> {
    let raw = celdas.get(2).map_or("", String::as_str).trim();
    if raw.is_empty() || raw == "—" || raw == "-" {
        return Vec::new();
    }
    raw.split([',', ';'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != ticket)
        .collect()
}
