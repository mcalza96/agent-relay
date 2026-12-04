//! Formato de `inbox/*.md`: una fila por mensaje, celda final `unread` hasta `ack`.
//!
//! Espejo de `messaging/store.py` (HEADER/ROW/CELL/Message). Lo leen los plugins
//! JS y los harness: cualquier cambio aquí rompe esa interfaz, así que el
//! formato es dato, no lógica repartida.

/// Plantilla del encabezado; el buzón se crea con ella la primera vez.
pub const HEADER: &str = "# Inbox of {pm}\n\nMessages to {pm}. Read the unread ones, act, then `inbox.py ack`. Never edit other rows.\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n";

/// Formato de fecha de `store.py::FMT`.
pub const FMT: &str = "%Y-%m-%d %H:%M %z";

/// Remitentes del sistema: sus `[bloqueo]` no escalan y no se les responde.
pub const SISTEMA: &[&str] = &[
    "check", "wake", "barrido", "lanzador", "registrar-pr", "vigilante", "vigia",
    "gate-cola", "mergear", "aprobar", "dev_worktree", "pr-watch", "motor",
    "main-rojo",
];

/// Etiquetas iniciales permitidas por `store.py::send`.
const ETIQUETAS: &[&str] = &[
    "encargo", "decisión-dueño", "decisión", "decision", "al-dueño", "aviso",
    "bloqueo", "reporte", "listo", "técnica", "aceptación", "respuesta",
    "oportunidades",
];

/// Etiquetas que despiertan por sí solas (fail-closed en Python).
const DESPIERTAN: &[&str] = &[
    "encargo", "decisión-dueño", "al-dueño", "bloqueo", "listo", "técnica",
    "aceptación", "oportunidades",
];

/// Etiquetas informativas: no despiertan salvo que traigan un imperativo.
const INFORMATIVAS: &[&str] = &["aviso", "respuesta", "reporte"];

const IMPERATIVOS: &[&str] = &["haz", "avanza", "pide", "corrige", "lanza", "revisa", "cierra"];

/// Una fila del buzón. `ack_by` es la huella del actor; ausente en filas viejas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mensaje {
    pub id: String,
    pub sender: String,
    pub sent: String,
    pub text: String,
    pub read: String,
    pub ack_by: String,
}

impl Mensaje {
    /// Celda de lectura: `unread` o la fecha en que se dio por leído.
    #[must_use]
    pub fn unread(&self) -> bool {
        self.read == "unread"
    }

    /// La fila exacta que escribe `store.py::Message.row()`.
    #[must_use]
    pub fn row(&self) -> String {
        let base = format!(
            "| {} | {} | {} | {} | {}",
            self.id, self.sender, self.sent, self.text, self.read
        );
        let con_huella = if self.ack_by.is_empty() {
            base
        } else {
            format!("{base} | {}", self.ack_by)
        };
        format!("{con_huella} |")
    }
}

/// Divide por `|` no escapados (el texto puede traer `\|`).
#[must_use]
pub fn celdas(parte: &str) -> Vec<String> {
    let mut salida = Vec::new();
    let mut actual = String::new();
    let mut escape = false;
    for c in parte.chars() {
        if escape {
            actual.push(c);
            escape = false;
        } else if c == '\\' {
            actual.push(c);
            escape = true;
        } else if c == '|' {
            salida.push(actual.trim().to_string());
            actual = String::new();
        } else {
            actual.push(c);
        }
    }
    salida.push(actual.trim().to_string());
    salida
}

/// Parsea el texto de un buzón; ignora todo lo que no sea una fila `M-NNN`.
#[must_use]
pub fn parse(texto: &str) -> Vec<Mensaje> {
    let mut encontrados = Vec::new();
    for linea in texto.lines() {
        let recortada = linea.trim();
        if !recortada.starts_with('|') || !recortada.ends_with('|') {
            continue;
        }
        let partes = celdas(recortada);
        // `celdas` devuelve una celda vacía final por el `|` de cierre.
        if partes.len() < 6 || !es_id(&partes[1]) {
            continue;
        }
        let mut celdas_fila = partes[1..].to_vec();
        celdas_fila.pop();
        if celdas_fila.len() != 4 && celdas_fila.len() != 5 {
            continue;
        }
        encontrados.push(Mensaje {
            id: celdas_fila[0].clone(),
            sender: celdas_fila[1].clone(),
            sent: celdas_fila[2].clone(),
            text: celdas_fila[3].clone(),
            read: celdas_fila[4].clone(),
            ack_by: celdas_fila.get(5).cloned().unwrap_or_default(),
        });
    }
    encontrados
}

/// `M-` seguido de al menos un dígito.
#[must_use]
pub fn es_id(texto: &str) -> bool {
    texto.starts_with("M-")
        && texto.len() > 2
        && texto[2..].bytes().all(|b| b.is_ascii_digit())
}

/// Nombre de buzón: primera letra/dígito, luego `[A-Za-z0-9._-]`.
#[must_use]
pub fn nombre_valido(nombre: &str) -> bool {
    let mut chars = nombre.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Normaliza el texto igual que Python: colapsa espacios y escapa `|`.
#[must_use]
pub fn normalizar(texto: &str) -> String {
    texto.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "\\|")
}

/// Etiqueta inicial del mensaje, si la trae.
#[must_use]
pub fn etiqueta(texto: &str) -> Option<&str> {
    let resto = texto.strip_prefix('[')?;
    let fin = resto.find(']')?;
    let et = &resto[..fin];
    let despues = &resto[fin + 1..];
    if despues.is_empty() || despues.starts_with(char::is_whitespace) {
        Some(et)
    } else {
        None
    }
}

/// `send` exige que el texto arranque con una etiqueta permitida.
#[must_use]
pub fn etiqueta_valida(texto: &str) -> bool {
    etiqueta(texto).is_some_and(|et| ETIQUETAS.contains(&et))
}

/// `[aviso]` con imperativo en las primeras cuatro palabras (M-2381).
#[must_use]
pub fn aviso_imperativo(texto: &str) -> Option<String> {
    let resto = texto.to_ascii_lowercase();
    let resto = resto.strip_prefix("[aviso]")?.trim();
    for palabra in resto.split_whitespace().take(4) {
        let limpio: String = palabra
            .chars()
            .filter(|c| c.is_ascii_lowercase() || "áéíóúñ".contains(*c))
            .collect();
        if IMPERATIVOS.contains(&limpio.as_str()) {
            return Some(limpio);
        }
    }
    None
}

/// Sufijo de los remitentes de sistema, compartido por `read` y el hook.
#[must_use]
pub fn aviso_no_respuesta(sender: &str) -> &'static str {
    if SISTEMA.contains(&sender) {
        " (sistema: no se responde; consultas a PO)"
    } else {
        ""
    }
}

/// ¿Este mensaje despierta al destinatario? Misma regla que `store.py::despierta`.
#[must_use]
pub fn despierta(texto: &str, sender: &str, clase: Option<&str>) -> bool {
    if SISTEMA.contains(&sender) {
        return clase.is_none_or(|c| DESPIERTAN.contains(&c));
    }
    match etiqueta(texto) {
        Some(et) if INFORMATIVAS.contains(&et) => aviso_imperativo(texto).is_some(),
        _ => true,
    }
}

/// La línea que imprimen `read` y el hook: un solo formato para los dos.
#[must_use]
pub fn linea_mensaje(mensaje: &Mensaje, _root: &str) -> String {
    let texto = mensaje.text.replace("\\|", "|");
    format!(
        "{} · from {} · {}\n  {}{}",
        mensaje.id,
        mensaje.sender,
        mensaje.sent,
        texto,
        aviso_no_respuesta(&mensaje.sender)
    )
}

/// Salida de `inbox.py read`: un mensaje por bloque y la línea de `ack`.
#[must_use]
pub fn formatear_lectura(mensajes: &[Mensaje], root: &str, pm: &str, todos: bool) -> String {
    let visibles: Vec<&Mensaje> = mensajes
        .iter()
        .filter(|m| todos || m.unread())
        .collect();
    if visibles.is_empty() {
        return if todos {
            format!("{pm}: no messages.")
        } else {
            format!("{pm}: no unread messages.")
        };
    }
    let lineas: Vec<String> = visibles.iter().map(|m| linea_mensaje(m, root)).collect();
    let ids: Vec<&str> = visibles.iter().map(|m| m.id.as_str()).collect();
    format!(
        "{}\nAfter acting on them: inbox.py ack {root} {pm} {}",
        lineas.join("\n"),
        ids.join(" ")
    )
}
