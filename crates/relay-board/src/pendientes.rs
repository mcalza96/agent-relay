//! Read-only projection of what is pending (`scripts/board/pending.py`).
//!
//! Pure half of the bridge: Python gathers launchables, open deliveries, gate
//! rows and focus plans (the seams stay there); the item composition and every
//! text block live here, so the notice and the projection share one source.
#![forbid(unsafe_code)]

/// Items plus quiet lines as projection text (`oportunidades_lineas`).
#[must_use]
pub fn lineas_oportunidades(items: &[(String, String)], quietas: &[Vec<String>]) -> Vec<String> {
    if items.is_empty() && quietas.is_empty() {
        return vec!["oportunidades: ninguna".to_string()];
    }
    let mut lineas: Vec<String> = items
        .iter()
        .map(|(texto, _)| format!("oportunidad: {texto}"))
        .collect();
    lineas.extend(
        quietas
            .iter()
            .filter_map(|q| q.first().map(|t| format!("oportunidad: {t}"))),
    );
    lineas
}

/// Head of the text trimmed by BYTES; the tail tells how many lines are left.
#[must_use]
pub fn recorta(texto: &str, tope: usize) -> String {
    let plano = texto.replace("\r\n", "\n");
    let lineas: Vec<&str> = plano.split(['\n', '\r']).collect();
    let mut visibles: Vec<&str> = Vec::new();
    for linea in &lineas {
        let propuesta = if visibles.is_empty() {
            (*linea).to_string()
        } else {
            format!("{}\n{linea}", visibles.join("\n"))
        };
        if propuesta.len() > tope {
            break;
        }
        visibles.push(linea);
    }
    if visibles.len() == lineas.len() {
        return visibles.join("\n");
    }
    loop {
        let faltan = lineas.len() - visibles.len();
        let cola = format!("… y {faltan} más: `relay pendientes`");
        let propuesta = if visibles.is_empty() {
            cola.clone()
        } else {
            format!("{}\n{cola}", visibles.join("\n"))
        };
        if propuesta.len() <= tope {
            return propuesta;
        }
        if visibles.is_empty() {
            return corta_a_caracter(cola.as_str(), tope);
        }
        visibles.pop(); // the tail grows as it counts what was cut
    }
}

/// First `tope` bytes cut at a char boundary (`.encode()[:tope].decode(ignore)`).
fn corta_a_caracter(texto: &str, tope: usize) -> String {
    let mut fin = texto.len().min(tope);
    while fin > 0 && !texto.is_char_boundary(fin) {
        fin -= 1;
    }
    texto[..fin].to_string()
}

/// One gate row as the projection sees it.
#[derive(Debug, Clone, Default)]
pub struct PedidoCola {
    pub id: String,
    pub tipo: String,
    pub clase: Option<String>,
    pub quien: Option<String>,
    pub estado: String,
    pub encolado_ts: Option<f64>,
    pub encolado: Option<String>,
    pub pr: Option<u64>,
    pub ticket: Option<String>,
    pub seq: Option<i64>,
}

/// Gate queue as projection lines (`_cola_gates`).
#[must_use]
pub fn cola_gates(pedidos: &[PedidoCola], gestion: bool, ahora: f64) -> Vec<String> {
    if !gestion {
        return vec!["cola-gates: sin gestión".to_string()];
    }
    let mut vivos: Vec<&PedidoCola> = pedidos
        .iter()
        .filter(|p| p.estado == "encolado" || p.estado == "corriendo")
        .collect();
    // `gate_orden`: merge first, bug first, queued time, sequence.
    vivos.sort_by_key(|p| {
        (
            if p.tipo == "merge" { 0 } else { 1 },
            if p.clase.as_deref() == Some("bug") {
                0
            } else {
                1
            },
            p.encolado_ts.map(|t| t.to_bits()).unwrap_or(0),
            p.seq.unwrap_or(0),
        )
    });
    if vivos.is_empty() {
        return vec!["cola-gates: vacia".to_string()];
    }
    let espera_n = vivos.iter().filter(|p| p.estado == "encolado").count();
    let mut lineas = vec![format!(
        "cola-gates: {espera_n} en espera, {} corriendo",
        vivos.len() - espera_n
    )];
    for (lugar, p) in vivos.iter().enumerate() {
        let mut que = p.tipo.clone();
        if let Some(pr) = p.pr {
            que.push_str(&format!(" PR#{pr}"));
        }
        if let Some(ticket) = p.ticket.as_deref().filter(|t| !t.is_empty()) {
            que.push_str(&format!(" {ticket}"));
        }
        let clase = p
            .clase
            .as_deref()
            .map(|c| format!(" {c}"))
            .unwrap_or_default();
        let espera = (ahora - p.encolado_ts.unwrap_or(ahora)).max(0.0);
        lineas.push(format!(
            "  {} {que}{clase} {}: lugar {} de {}, {} {:.0} s (desde {})",
            p.id,
            p.quien.as_deref().unwrap_or("sin-dueno"),
            lugar + 1,
            vivos.len(),
            p.estado,
            espera,
            p.encolado.as_deref().unwrap_or("?")
        ));
    }
    lineas
}

mod oportunidades;
mod proyeccion;

pub use oportunidades::{oportunidades, Firma, Lanzable, Oportunidades, Ruta, Traba, Vigilado};
pub use proyeccion::{corte, linea_plan, pm_lineas, EntregaPm, FilaPm, NoLeido};
