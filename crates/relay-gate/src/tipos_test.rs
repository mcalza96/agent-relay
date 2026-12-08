//! Tipos de test (D-334): chequeo puro sobre el diff unificado.
//!
//! Tres rechazos sobre lo que la entrega agrega, agnóstico al lenguaje
//! (D-150): sin parser, solo patrones de ruta y de texto para `.rs`,
//! `.py`, `.ts` y `.js`. Decide sobre el diff, no sobre el árbol, y no
//! se auto-activa: expone [`revisar`] para que el gate lo llame.

/// Un rechazo del chequeo: regla, `archivo:linea` y cómo arreglarlo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rechazo {
    /// 1 = test nuevo sin módulo par, 2 = nombre con id, 3 = sleep/subproceso en unitario.
    pub regla: u8,
    /// Ruta tal como aparece en el diff (sin el `b/` del encabezado).
    pub archivo: String,
    /// Línea nueva (`+`) del diff; 1 para un archivo nuevo.
    pub linea: u32,
    /// Cita la regla, el `archivo:linea` y cómo arreglarlo.
    pub mensaje: String,
}

/// Archivo del diff: ruta y si es agregado (`new file mode` o `--- /dev/null`).
struct EntrArchivo {
    ruta: String,
    nuevo: bool,
}

/// Línea agregada (`+`, sin el `+`): archivo, número de línea nueva y texto.
struct Agregada {
    archivo: String,
    linea: u32,
    texto: String,
}

/// Ruta actual de un encabezado `diff --git a/X b/Y` (mismo corte que Python).
fn ruta_de_encabezado(linea: &str) -> String {
    let resto = linea.trim_start_matches("diff --git ");
    let tras_a = resto.strip_prefix("a/").unwrap_or(resto);
    tras_a.split(" b/").next().unwrap_or(tras_a).to_string()
}

/// Ruta con pinta de test: `test*`, `*_test.*`, `tests/`, `*.test.*`, `*.spec.*`.
fn es_ruta_test(ruta: &str) -> bool {
    let baja = ruta.to_lowercase();
    let nombre = baja.rsplit('/').next().unwrap_or(baja.as_str());
    if nombre.starts_with("test") || nombre.contains("_test.") {
        return true;
    }
    baja.starts_with("tests/")
        || baja.contains("/tests/")
        || baja.contains(".test.")
        || baja.contains(".spec.")
}

/// Ruta unitaria: `unit/`, `unitario` o `*_unit*` en el nombre.
fn es_ruta_unitaria(ruta: &str) -> bool {
    let baja = ruta.to_lowercase();
    if baja.starts_with("unit/") || baja.contains("/unit/") || baja.contains("unitario") {
        return true;
    }
    let nombre = baja.rsplit('/').next().unwrap_or(baja.as_str());
    nombre.starts_with("unit") || nombre.contains("_unit")
}

/// Extensiones con patrones (D-150): `.rs`, `.py`, `.ts`, `.js`.
fn es_extension(ruta: &str) -> bool {
    let baja = ruta.to_lowercase();
    baja.ends_with(".rs") || baja.ends_with(".py") || baja.ends_with(".ts") || baja.ends_with(".js")
}

fn es_borde_byte(b: u8) -> bool {
    !(b.is_ascii_alphanumeric() || b == b'_')
}

/// `palabra` rodeada de bordes (o extremos): `exec` no caza `execute`.
fn contiene_palabra(linea: &str, palabra: &str) -> bool {
    let bytes = linea.as_bytes();
    let mut desde = 0;
    while desde + palabra.len() <= bytes.len() {
        let Some(rel) = linea[desde..].find(palabra) else {
            return false;
        };
        let i = desde + rel;
        let antes = i == 0 || es_borde_byte(bytes[i - 1]);
        let despues = i + palabra.len() == bytes.len() || es_borde_byte(bytes[i + palabra.len()]);
        if antes && despues {
            return true;
        }
        desde = i + 1;
    }
    false
}

/// Palabras que definen un test o una función, por lenguaje relevante.
const DEFINICIONES: &[&str] = &[
    "def ",
    "fn ",
    "test(",
    "test (",
    "it(",
    "it (",
    "describe(",
    "describe (",
    "class ",
    "function ",
];

fn es_definicion(linea: &str) -> bool {
    DEFINICIONES.iter().any(|d| linea.contains(d))
}

/// Id de incidente (`M-NNN`, `CAL-NN`, `D-NNN`) con borde izquierdo.
fn id_en(linea: &str) -> Option<String> {
    for prefijo in ["M-", "CAL-", "D-"] {
        let mut resto = linea;
        let mut base = 0;
        while let Some(rel) = resto.find(prefijo) {
            let i = base + rel;
            let antes_borde = match linea[..i].chars().next_back() {
                None => true,
                Some(c) => !c.is_alphanumeric(),
            };
            let tras = &linea[i + prefijo.len()..];
            let digitos: String = tras.chars().take_while(|c| c.is_ascii_digit()).collect();
            if antes_borde && !digitos.is_empty() {
                return Some(format!("{prefijo}{digitos}"));
            }
            let avance = rel + prefijo.len();
            resto = &resto[avance..];
            base += avance;
        }
    }
    None
}

/// Espera o subproceso en la línea (lo específico primero: `sleep` cazaría
/// `Thread::sleep` antes de citarlo).
fn disparador(linea: &str) -> Option<&'static str> {
    [
        "Thread::sleep",
        "thread::sleep",
        "tokio::time::sleep",
        "sleep",
        "Command::new",
        "subprocess",
        "child_process",
        "exec",
    ]
    .into_iter()
    .find(|patron| contiene_palabra(linea, patron))
}

/// Número de línea nueva de un hunk `@@ -a,b +n,m @@`.
fn linea_nueva_hunk(cabecera: &str) -> Option<u32> {
    let tras = cabecera.split('+').nth(1)?;
    tras.chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

/// Archivos del diff + líneas agregadas con su número de línea nueva.
fn parsear(diff: &str) -> (Vec<EntrArchivo>, Vec<Agregada>) {
    let mut archivos = Vec::new();
    let mut agregadas = Vec::new();
    let mut actual: Option<usize> = None;
    let mut nueva: u32 = 0;
    let mut en_hunk = false;
    for linea in diff.lines() {
        if linea.starts_with("diff --git ") {
            archivos.push(EntrArchivo {
                ruta: ruta_de_encabezado(linea),
                nuevo: false,
            });
            actual = Some(archivos.len() - 1);
            en_hunk = false;
        } else if linea.starts_with("new file mode") || linea.starts_with("--- /dev/null") {
            if let Some(i) = actual {
                archivos[i].nuevo = true;
            }
        } else if linea.starts_with("@@") {
            match linea_nueva_hunk(linea) {
                Some(n) => {
                    nueva = n;
                    en_hunk = true;
                }
                None => en_hunk = false,
            }
        } else if linea.starts_with('+') && !linea.starts_with("+++") {
            if en_hunk {
                if let Some(i) = actual {
                    agregadas.push(Agregada {
                        archivo: archivos[i].ruta.clone(),
                        linea: nueva,
                        texto: linea[1..].to_string(),
                    });
                }
                nueva = nueva.saturating_add(1);
            }
        } else if linea.starts_with('\\') {
            // `\ No newline at end of file`: no avanza.
        } else if !linea.starts_with('-') {
            // Contexto (los `---` ya quedaron fuera): avanza la línea nueva.
            // Una línea borrada (`-`) no la mueve.
            if en_hunk {
                nueva = nueva.saturating_add(1);
            }
        }
    }
    (archivos, agregadas)
}

fn mensaje(regla: u8, detalle: &str, archivo: &str, linea: u32, arreglo: &str) -> String {
    format!("tipos-test regla {regla} (D-334): {detalle} en {archivo}:{linea}. {arreglo}")
}

/// Los tres rechazos de D-334 sobre `diff` (unificado) y `cambiados`.
///
/// `cambiados` son las rutas tocadas por la entrega; el par no-test de la
/// regla 1 se busca en la unión del diff y esa lista. No lee el árbol.
#[must_use]
pub fn revisar(diff: &str, cambiados: &[String]) -> Vec<Rechazo> {
    let (archivos, agregadas) = parsear(diff);
    let mut tocados: Vec<&str> = archivos.iter().map(|a| a.ruta.as_str()).collect();
    for ruta in cambiados {
        tocados.push(ruta.as_str());
    }
    let mut fuera = Vec::new();
    for archivo in &archivos {
        if archivo.nuevo
            && es_ruta_test(&archivo.ruta)
            && !tocados
                .iter()
                .any(|t| *t != archivo.ruta && !es_ruta_test(t))
        {
            fuera.push(Rechazo {
                regla: 1,
                archivo: archivo.ruta.clone(),
                linea: 1,
                mensaje: mensaje(
                    1,
                    "test nuevo sin módulo par",
                    &archivo.ruta,
                    1,
                    "Agrega el caso al test del contrato existente en vez de crear un archivo nuevo.",
                ),
            });
        }
    }
    for agregada in &agregadas {
        if !es_extension(&agregada.archivo) {
            continue;
        }
        if es_definicion(&agregada.texto) {
            if let Some(id) = id_en(&agregada.texto) {
                fuera.push(Rechazo {
                    regla: 2,
                    archivo: agregada.archivo.clone(),
                    linea: agregada.linea,
                    mensaje: mensaje(
                        2,
                        &format!("nombre con id de incidente ({id})"),
                        &agregada.archivo,
                        agregada.linea,
                        "Renombra sin el id y pon el M-NNN en el commit.",
                    ),
                });
            }
        }
        if es_ruta_unitaria(&agregada.archivo) {
            if let Some(token) = disparador(&agregada.texto) {
                fuera.push(Rechazo {
                    regla: 3,
                    archivo: agregada.archivo.clone(),
                    linea: agregada.linea,
                    mensaje: mensaje(
                        3,
                        &format!("`{token}` en test unitario"),
                        &agregada.archivo,
                        agregada.linea,
                        "Quita la espera o el subproceso, o mueve el test fuera de unitario.",
                    ),
                });
            }
        }
    }
    fuera
}
