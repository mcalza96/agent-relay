//! Proyección pura de lo pendiente (PENDIENTES-PROYECCION, D2).
//!
//! Ports the pure projection in `scripts/board/pending.py`: `recorta`,
//! `oportunidades_lineas`, `_pm`, `_cola_gates`, `_planes` (via
//! `focus.avance_plan`) and the `bloque` label. Injected data only: no IO,
//! no threads, no clock. The caller resolves the board rows, the gate
//! queue, the plan headers and `ahora` (epoch seconds) beforehand.

#![forbid(unsafe_code)]

use std::collections::HashMap;

/// Tope de tamaño del bloque del ancla (D3, 2 KB).
pub const TOPE_BLOQUE_BYTES: usize = 2 * 1024;
/// Primera línea del bloque que `relay ancla` agrega al ancla.
pub const ETIQUETA: &str = "[pendientes]";
/// Fallback cuando el cálculo no termina a tiempo.
pub const NO_CALCULADO: &str = "[pendientes] no calculado";
/// Plantilla de la cola del recorte (`{n}` = líneas que faltan).
pub const COLA_FMT: &str = "… y {n} más: `relay pendientes`";

/// Cola del recorte con el conteo de líneas que faltan.
pub fn cola_mas(n: usize) -> String {
    COLA_FMT.replace("{n}", &n.to_string())
}

/// Cabeza del texto recortada por BYTES; la cola dice cuántas líneas faltan.
///
/// Byte semantics match `pending._recorta`: the budget counts the UTF-8
/// bytes of the `"\n"`-joined lines, and the fallback truncates the tail
/// line to `tope` bytes ignoring a trailing partial sequence.
pub fn recorta(texto: &str, tope: usize) -> String {
    let lineas: Vec<&str> = texto.lines().collect();
    let mut visibles: Vec<&str> = Vec::new();
    let mut bytes = 0usize;
    for linea in &lineas {
        let suma = if visibles.is_empty() {
            linea.len()
        } else {
            1 + linea.len()
        };
        if bytes + suma > tope {
            break;
        }
        bytes += suma;
        visibles.push(linea);
    }
    if visibles.len() == lineas.len() {
        return visibles.join("\n");
    }
    loop {
        let faltan = lineas.len() - visibles.len();
        let cola = cola_mas(faltan);
        let suma = if visibles.is_empty() {
            cola.len()
        } else {
            1 + cola.len()
        };
        if bytes + suma <= tope {
            let mut salida = visibles.join("\n");
            if !visibles.is_empty() {
                salida.push('\n');
            }
            salida.push_str(&cola);
            return salida;
        }
        let Some(quitada) = visibles.pop() else {
            return trunca_bytes(&cola, tope);
        };
        bytes -= if visibles.is_empty() {
            quitada.len()
        } else {
            1 + quitada.len()
        };
    }
}

/// Primeros `tope` bytes, sin partir un carácter (`decode(..., "ignore")`).
fn trunca_bytes(s: &str, tope: usize) -> String {
    let mut n = tope.min(s.len());
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    s[..n].to_string()
}

/// Bloque del ancla: etiqueta más texto recortado a 2 KB (`pending.bloque`).
pub fn bloque_con_texto(pendientes_texto: &str) -> String {
    recorta(
        &format!("{ETIQUETA}\n{}", pendientes_texto.trim()),
        TOPE_BLOQUE_BYTES,
    )
}

/// Una fila lanzable del PM (`launchable.lanzables`, ya filtrada por `pm`).
pub struct FilaLanzable {
    pub ticket: String,
    pub pm: String,
    pub motivo: Option<String>,
    pub linea: Option<String>,
    pub files: Vec<String>,
    pub epic: String,
}

/// Texto de los ítems de oportunidades, igual para aviso y proyección.
pub fn lineas_oportunidades(
    items: &[(String, String)],
    quietas: &[(String, String, String)],
) -> Vec<String> {
    if items.is_empty() && quietas.is_empty() {
        return vec!["oportunidades: ninguna".to_string()];
    }
    items
        .iter()
        .map(|(texto, _)| format!("oportunidad: {texto}"))
        .chain(quietas.iter().map(|(t, _, _)| format!("oportunidad: {t}")))
        .collect()
}

/// Filas no cerradas con su motivo, entregas abiertas y no leídos (`_pm`).
///
/// `abiertas` trae `(pid, status, ticket, linea)` ya filtradas por buzón;
/// `noleidos` trae `(id, from, text)` de los mensajes sin leer.
pub fn seccion_pm(
    buzon: &str,
    mias: &[FilaLanzable],
    abiertas: &[(String, String, String, String)],
    noleidos: &[(String, String, String)],
) -> Vec<String> {
    let mut lineas = vec![format!("{buzon}:")];
    if mias.is_empty() {
        lineas.push("filas: ninguna sin cerrar".to_string());
    }
    for fila in mias {
        let archivos = fila.files.join(", ");
        let motivo = fila
            .motivo
            .as_deref()
            .filter(|m| !m.is_empty())
            .unwrap_or("lanzable");
        lineas.push(format!("fila: {} ({archivos}): {motivo}", fila.ticket));
    }
    if abiertas.is_empty() {
        lineas.push("entregas: ninguna abierta".to_string());
    }
    for (pid, status, ticket, linea) in abiertas {
        let estado = if status.is_empty() { "?" } else { status };
        let t = if ticket.is_empty() { "?" } else { ticket };
        lineas.push(
            format!("entrega: {pid} (status {estado}, ticket {t}) {linea}")
                .trim_end()
                .to_string(),
        );
    }
    if noleidos.is_empty() {
        lineas.push("no leidos: ninguno".to_string());
    }
    for (id, from, text) in noleidos {
        lineas.push(format!("no leido: {id} from {from} · {text}"));
    }
    lineas
}

/// Un pedido vivo de `gate-cola.jsonl` (solo lectura, ya deserializado).
pub struct GatePedido {
    pub id: String,
    pub tipo: String,
    pub pr: Option<String>,
    pub clase: Option<String>,
    pub ticket: Option<String>,
    pub quien: Option<String>,
    pub estado: String,
    pub encolado_ts: f64,
    /// Secuencia del archivo (`gate_orden`, cuarto criterio).
    pub seq: u64,
    pub encolado: Option<String>,
}

/// `records.gate_orden`: merge primero, `bug` primero.
fn es_merge(tipo: &str) -> u8 {
    if tipo == "merge" {
        0
    } else {
        1
    }
}

fn es_bug(clase: &Option<String>) -> u8 {
    if clase.as_deref() == Some("bug") {
        0
    } else {
        1
    }
}

/// La cola de gates sin el aviso de tope (`_cola_gates`).
///
/// Solo `encolado`/`corriendo` (GATE_VIVOS), ordenados como
/// `records.gate_orden`: merge primero, `bug` primero, `encolado_ts`,
/// `seq` (estable por `id` en el desempate final); `ahora_epoch` es el
/// `today.timestamp()` del llamador para la espera en segundos.
pub fn cola_gates_lineas(pedidos: &[GatePedido], ahora_epoch: f64) -> Vec<String> {
    let mut vivos: Vec<&GatePedido> = pedidos
        .iter()
        .filter(|p| p.estado == "encolado" || p.estado == "corriendo")
        .collect();
    vivos.sort_by(|a, b| {
        (es_merge(&a.tipo), es_bug(&a.clase))
            .cmp(&(es_merge(&b.tipo), es_bug(&b.clase)))
            .then_with(|| {
                a.encolado_ts
                    .partial_cmp(&b.encolado_ts)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.seq.cmp(&b.seq))
        // Sin desempate por `id`: `sort_by` es estable y conserva el orden
        // del archivo, como el `sorted(..., key=gate_orden)` de Python.
    });
    if vivos.is_empty() {
        return vec!["cola-gates: vacia".to_string()];
    }
    let espera_n = vivos.iter().filter(|p| p.estado == "encolado").count();
    let corriendo = vivos.len() - espera_n;
    let mut lineas = vec![format!(
        "cola-gates: {espera_n} en espera, {corriendo} corriendo"
    )];
    for (i, p) in vivos.iter().enumerate() {
        let quien = p
            .quien
            .as_deref()
            .filter(|q| !q.is_empty())
            .unwrap_or("sin-dueno");
        let mut que = if p.tipo.is_empty() {
            "?".to_string()
        } else {
            p.tipo.clone()
        };
        if let Some(pr) = p.pr.as_deref().filter(|s| !s.is_empty()) {
            que.push_str(&format!(" PR#{pr}"));
        }
        if let Some(t) = p.ticket.as_deref().filter(|s| !s.is_empty()) {
            que.push_str(&format!(" {t}"));
        }
        let clase = p
            .clase
            .as_deref()
            .filter(|s| !s.is_empty())
            .map_or(String::new(), |c| format!(" {c}"));
        let espera = (ahora_epoch - p.encolado_ts).max(0.0);
        let desde = p
            .encolado
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("?");
        lineas.push(format!(
            "  {} {que}{clase} {quien}: lugar {} de {}, {} {espera:.0} s (desde {desde})",
            p.id,
            i + 1,
            vivos.len(),
            p.estado,
        ));
    }
    lineas
}

/// ¿La celda del tablero dice que la entrega está en origin/main?
pub(crate) fn is_closed(estado: &str) -> bool {
    estado.trim().to_lowercase().starts_with("closed")
}

/// Avance de los planes declarados en `decisiones/` (`focus.avance_plan`).
///
/// Cada plan trae `(nombre, tickets, estados, motivos)`; un ticket sin
/// fila cuenta como no cerrado y su motivo es `"sin fila"`.
pub type Plan = (
    String,
    Vec<String>,
    HashMap<String, String>,
    HashMap<String, String>,
);

/// Avance de los planes declarados en `decisiones/` (`focus.avance_plan`).
pub fn planes_lineas(planes: &[Plan]) -> Vec<String> {
    let mut lineas = Vec::new();
    for (nombre, tickets, estados, motivos) in planes {
        let main = tickets
            .iter()
            .filter(|t| is_closed(estados.get(*t).map_or("", String::as_str)))
            .count();
        let total = tickets.len();
        let sigue = tickets
            .iter()
            .find(|t| !is_closed(estados.get(*t).map_or("", String::as_str)));
        match sigue {
            None => lineas.push(format!("plan {nombre}: {main}/{total} en main; archívalo")),
            Some(t) => {
                let motivo = motivos
                    .get(t)
                    .map(String::as_str)
                    .filter(|m| !m.is_empty())
                    .or_else(|| estados.get(t).map(String::as_str).filter(|m| !m.is_empty()))
                    .unwrap_or("sin fila");
                lineas.push(format!(
                    "plan {nombre}: {main}/{total} en main; sigue {t} ({motivo})"
                ));
            }
        }
    }
    lineas
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn recorta_respeta_bytes_y_cola() {
        assert_eq!(recorta("a\nb", 4), "a\nb");
        // "aaa\nbbb" llena 7 bytes; la tercera línea no cabe y la cola
        // tampoco, así que cae a la cola truncada a 7 bytes ("…" = 3 bytes):
        // igual que `pending._recorta` (`cola.encode()[:7]` = "… y 3").
        assert_eq!(recorta("aaa\nbbb\nccc", 7), "… y 3");
    }

    #[test]
    fn recorta_cabe_cola_exacta() {
        // Con tope para dos líneas más la cola de 2, las tres líneas caben
        // enteras y no hay recorte (Python devuelve el texto intacto).
        let texto = "aa\nbb\ncc";
        let salida = recorta(texto, 2 + 1 + cola_mas(2).len());
        assert_eq!(salida, texto);
    }

    #[test]
    fn bloque_lleva_etiqueta() {
        assert_eq!(bloque_con_texto("PO:\n  x\n"), "[pendientes]\nPO:\n  x");
    }

    #[test]
    fn pm_vacio() {
        assert_eq!(
            seccion_pm("PM-x", &[], &[], &[]),
            vec![
                "PM-x:",
                "filas: ninguna sin cerrar",
                "entregas: ninguna abierta",
                "no leidos: ninguno",
            ]
        );
    }

    #[test]
    fn cola_vacia() {
        assert_eq!(cola_gates_lineas(&[], 0.0), vec!["cola-gates: vacia"]);
    }

    #[test]
    fn plan_archivable_y_sigue() {
        let mut estados = HashMap::new();
        estados.insert("A-1".to_string(), "closed (auto)".to_string());
        estados.insert("A-2".to_string(), "pending".to_string());
        let motivos = HashMap::new();
        assert_eq!(
            planes_lineas(&[(
                "p.md".to_string(),
                vec!["A-1".to_string()],
                {
                    let mut e = HashMap::new();
                    e.insert("A-1".to_string(), "closed".to_string());
                    e
                },
                HashMap::new()
            )]),
            vec!["plan p.md: 1/1 en main; archívalo"]
        );
        assert_eq!(
            planes_lineas(&[(
                "p.md".to_string(),
                vec!["A-1".to_string(), "A-2".to_string()],
                estados,
                motivos
            )]),
            vec!["plan p.md: 1/2 en main; sigue A-2 (pending)"]
        );
    }
}
