//! El árbol generado como check del árbol (REGISTRO-TRAS-MERGE A).
//!
//! Puerto de `fuente`/`contenidos`/`limpiar`/`hash_fuente`/`hash_archivos`/
//! `vigente` de `scripts/cli/relay.py`: el texto es función pura de archivos
//! commiteados (config y roles versionados) y el hash es reproducible en
//! cualquier clon. El gate (selección y completa de `mergear`) lo verifica
//! sobre el árbol que prueba y rechaza con el arreglo en el mensaje cuando
//! difiere del versionado; main nunca recibe un árbol no vigente.
//!
//! Sin `regex` (el workspace no la trae y no se toca): `limpiar` implementa
//! las tres expresiones a mano, en el mismo orden que Python (UUID, sesión,
//! ruta) y con el mismo colapso de blancos.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// Archivos generados, en el orden del hash (igual que `sorted()` en Python).
pub const ARCHIVOS_GENERADOS: [&str; 3] = ["FLUJO.md", "ORG.md", "README.md"];

/// Versión mínima de la skill cuando la config no la declara.
pub const SKILL_MIN: &str = "0.10.0";

/// Nombres de la config en el árbol (misma precedencia que `config.leer`).
const RUTA_CONFIG: &str = ".agent-relay/proyecto.toml";
const RUTA_LOCAL: &str = ".agent-relay/local.toml";
const RUTA_LEGACY: &str = ".scrum.toml";
const TABLA_PROYECTO: &str = "project";

fn es_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

fn es_palabra(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Quita un UUID `8-4-4-4-12` con frontera de palabra, como `\b…\b`.
fn sin_uuid(texto: &str) -> String {
    let b = texto.as_bytes();
    let mut out = String::with_capacity(texto.len());
    let mut i = 0;
    while i < b.len() {
        let resto = &b[i..];
        let es_uuid = resto.len() >= 36
            && resto[..8].iter().all(|c| es_hex(*c))
            && resto[8] == b'-'
            && resto[9..13].iter().all(|c| es_hex(*c))
            && resto[13] == b'-'
            && resto[14..18].iter().all(|c| es_hex(*c))
            && resto[18] == b'-'
            && resto[19..23].iter().all(|c| es_hex(*c))
            && resto[23] == b'-'
            && resto[24..36].iter().all(|c| es_hex(*c))
            && (i == 0 || !es_palabra(b[i - 1]))
            && (i + 36 >= b.len() || !es_palabra(b[i + 36]));
        if es_uuid {
            i += 36;
        } else {
            // Copia un carácter UTF-8 completo.
            let c = texto[i..].chars().next().unwrap_or('\0');
            out.push(c);
            i += c.len_utf8().max(1);
        }
    }
    out
}

/// Quita `ses_<id>` con frontera inicial, como `\bses_[A-Za-z0-9_-]+\b`.
fn sin_sesion(texto: &str) -> String {
    let b = texto.as_bytes();
    let mut out = String::with_capacity(texto.len());
    let mut i = 0;
    while i < b.len() {
        let resto = &b[i..];
        let marca =
            resto.len() > 4 && resto.starts_with(b"ses_") && (i == 0 || !es_palabra(b[i - 1]));
        if marca {
            let mut j = i + 4;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || b[j] == b'-') {
                j += 1;
            }
            if j > i + 4 {
                i = j;
                continue;
            }
        }
        let c = texto[i..].chars().next().unwrap_or('\0');
        out.push(c);
        i += c.len_utf8().max(1);
    }
    out
}

fn inicio_ruta(b: &[u8]) -> Option<usize> {
    for prefijo in ["/Users", "/home", "/private", "/var/folders"] {
        if b.starts_with(prefijo.as_bytes()) {
            return Some(prefijo.len());
        }
    }
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
        return Some(3);
    }
    None
}

fn fin_ruta(c: char) -> bool {
    !(c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ';' | ')' | ','))
}

/// Quita rutas de máquina (`/Users…`, `/home…`, `/private…`,
/// `/var/folders…`, `X:\…`) hasta el blanco o signo, como en Python.
fn sin_rutas(texto: &str) -> String {
    let mut out = String::with_capacity(texto.len());
    let mut resto = texto;
    while !resto.is_empty() {
        let b = resto.as_bytes();
        if inicio_ruta(b).is_some() {
            let mut fin = 0;
            for c in resto.chars() {
                if !fin_ruta(c) {
                    break;
                }
                fin += c.len_utf8();
            }
            resto = &resto[fin..];
        } else {
            let c = resto.chars().next().unwrap_or('\0');
            out.push(c);
            resto = &resto[c.len_utf8().max(1)..];
        }
    }
    out
}

/// Texto de la fuente sin IDs de sesión, rutas de máquina ni buzones.
#[must_use]
pub fn limpiar(texto: &str) -> String {
    sin_rutas(&sin_sesion(&sin_uuid(texto)))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `str()` de Python para los escalares que la config admite.
fn py_str(valor: &Value) -> String {
    match valor {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        resto => serde_json::to_string(resto).unwrap_or_default(),
    }
}

/// Falsedad como en Python (vacío, nulo, falso o cero): no entra al papel.
fn veraz(valor: &Value) -> bool {
    match valor {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn acciones_de(lista: &Value) -> Option<String> {
    if !veraz(lista) {
        return None;
    }
    match lista {
        Value::Array(items) => Some(items.iter().map(py_str).collect::<Vec<_>>().join(", ")),
        // Config patológica (un escalar donde va una lista): Python uniría
        // sus caracteres; aquí se toma el valor entero.
        otro => Some(py_str(otro)),
    }
}

/// Foto sanitizada de la fuente real: config y roles versionados.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fuente {
    pub papeles: Vec<String>,
    pub po: String,
    pub portavoz: String,
    pub skill_min: String,
}

/// Arma la fuente desde la config ya fusionada (tabla `roles`, `skill_min`).
#[must_use]
pub fn fuente_de(
    roles: &BTreeMap<String, Value>,
    po: &str,
    portavoz: &str,
    skill_min: Option<&str>,
) -> Fuente {
    let mut papeles = Vec::new();
    let mut nombres: Vec<&String> = roles.keys().collect();
    nombres.sort();
    for rol in nombres {
        let entrada = roles.get(rol).cloned().unwrap_or(Value::Null);
        let mapa = entrada.as_object();
        let campo = |k: &str| mapa.and_then(|m| m.get(k));
        let mut partes = vec![rol.clone()];
        if let Some(h) = campo("harness").filter(|v| veraz(v)) {
            partes.push(format!("harness {}", py_str(h)));
        }
        if let Some(b) = campo("buzon").filter(|v| veraz(v)) {
            partes.push(format!("buzón {}", py_str(b)));
        }
        if let Some(a) = campo("acciones").and_then(acciones_de) {
            partes.push(a);
        }
        papeles.push(format!("- {}", limpiar(&partes.join(" · "))));
    }
    Fuente {
        papeles,
        po: po.to_string(),
        portavoz: portavoz.to_string(),
        skill_min: skill_min
            .filter(|s| !s.is_empty())
            .unwrap_or(SKILL_MIN)
            .to_string(),
    }
}

/// Los tres archivos generados, como texto determinista de lo versionado.
#[must_use]
pub fn contenidos(f: &Fuente) -> BTreeMap<String, String> {
    let minimo = f.skill_min.as_str();
    let po = f.po.as_str();
    let portavoz = f.portavoz.as_str();
    let aviso = "Generado por `relay generar` desde la fuente real (config y roles \
                 versionados). No editar a mano: se regenera en una PR cuando cambia \
                 la config. Sin datos privados: ni IDs de sesión, ni rutas de máquina, \
                 ni contenido de buzones.";
    let readme = format!(
        "# .agent-relay\n\nEste proyecto usa **agent-relay** (skill \
         `scrum-kanban-agents`, versión mínima `{minimo}`).\n\nAntes de tocar \
         nada:\n\n1. Carga la skill (versión mínima `{minimo}`).\n2. Regístrate: \
         `relay registrar --rol <rol>`.\n3. Lee `ORG.md` y `FLUJO.md`.\n\n{aviso}\n\n"
    );
    let mut org = format!(
        "# ORG.md (generado)\n\n> {aviso}\n\n## Dueño\n\nEl dueño del proyecto. \
         Decide diseño, releases y prioridades; su palabra (vía portavoz o \
         directa) rige sobre este archivo.\n\n## Portavoz del dueño: {portavoz} \
         (cuenta maestra)\n\nDecide en nombre del dueño SOLO lo delegado: \
         técnica de PRs (veredicto merge/no-merge) y candados con reemplazo \
         verificado. Escala al dueño todo lo demás (diseño, releases, \
         prioridades, conflictos entre líneas).\n\n## PO (product owner): \
         {po}\n\nCoordina las líneas y presenta localhost + cambios al dueño. \
         Es el cuello secuencial: cada PR se anuncia al PO; solo si aprueba \
         pasa a técnica. Lleva el backlog y fija el orden de \
         lanzamiento.\n\n## Roles declarados\n\n"
    );
    for papel in &f.papeles {
        org.push_str(papel);
        org.push('\n');
    }
    org.push_str(
        "\nPMs, líneas y decisiones vivas: `relay panel` / gestión.\n\n## Cómo \
         escalar\n\n1. Dev trabado o decisión fuera de su ticket → su PM por \
         buzón (`[bloqueo]`).\n2. Choque entre líneas o duda de diseño → PO; \
         el PO escala al dueño vía portavoz.\n3. `[decisión-dueño]` o veredicto \
         → solo del dueño (vía portavoz); nadie la inventa.\n4. Urgencia (bug \
         validado) → fila de urgencias, el PM avisa al PO.\n\n",
    );
    let flujo = format!(
        "# FLUJO.md (generado)\n\n> {aviso}\n\nTicket → worktree → gate → PR → \
         aceptación del PO → técnica de {portavoz} → merge.\n\n1. **Ticket:** \
         una tarea por sesión; el dev trabaja en su propio worktree.\n2. \
         **Worktree:** el dev entrega un commit; no hace push, PR ni \
         merge.\n3. **Gate:** la suite completa corre una vez por árbol en \
         `entregar`, `registrar-pr` y `mergear`; el dev corre solo los tests \
         de sus Files.\n4. **PR:** el PM verifica con evidencia y abre una \
         PR por línea; la técnica firma sobre el head exacto.\n5. \
         **Aceptación:** el PO presenta los cambios al dueño; {portavoz} \
         decide la técnica delegada y escala el resto.\n\n## Qué impone el \
         código\n\n- `relay registrar --rol …` exige el hash vigente de esta \
         carpeta; sin `.agent-relay/` o con hash viejo rechaza con los 3 \
         pasos del README.\n- Regeneración idempotente: misma fuente, mismo \
         hash. Solo `relay generar` escribe, en una PR y cuando cambia la \
         config; el barrido no toca el checkout.\n- Sin datos privados en \
         esta carpeta; la ruta de la gestión sigue en \
         `.agent-relay/local.toml`.\n\n"
    );
    BTreeMap::from([
        ("README.md".to_string(), readme),
        ("ORG.md".to_string(), org),
        ("FLUJO.md".to_string(), flujo),
    ])
}

/// Hash del árbol generado vigente, con la regla única del hash.
#[must_use]
pub fn hash_de(textos: &BTreeMap<String, String>) -> String {
    use sha2::{Digest, Sha256};
    let mut suma = Sha256::new();
    let mut nombres: Vec<&String> = textos.keys().collect();
    nombres.sort();
    for nombre in nombres {
        suma.update(textos[nombre].as_bytes());
        suma.update(b"\x00");
    }
    suma.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Escribe los tres archivos desde la config en disco; devuelve lo cambiado.
///
/// Como `generar` de Python menos la parte de instalación (completar la
/// config y la gestión ajena las decide quien llama): misma fuente, mismo
/// texto, misma idempotencia. Los tests la usan para montar árboles vigentes.
pub fn escribir_vigente(arbol: &Path) -> Result<Vec<String>, String> {
    let propio = std::fs::read_to_string(arbol.join(RUTA_CONFIG)).ok();
    let local = std::fs::read_to_string(arbol.join(RUTA_LOCAL)).ok();
    let legacy = std::fs::read_to_string(arbol.join(RUTA_LEGACY)).ok();
    let valor = fusionar_config(propio.as_deref(), local.as_deref(), legacy.as_deref())?;
    let textos = contenidos(&fuente_de_config(&valor));
    let base = arbol.join(".agent-relay");
    std::fs::create_dir_all(&base).map_err(|e| format!("no se crea .agent-relay: {e}"))?;
    let mut cambios = Vec::new();
    let mut nombres: Vec<&String> = textos.keys().collect();
    nombres.sort();
    for nombre in nombres {
        let ruta = base.join(nombre);
        let previo = std::fs::read_to_string(&ruta).ok();
        if previo.as_deref() != Some(textos[nombre].as_str()) {
            std::fs::write(&ruta, &textos[nombre])
                .map_err(|e| format!("no se escribe {nombre}: {e}"))?;
            cambios.push(nombre.clone());
        }
    }
    Ok(cambios)
}

/// Lee un archivo del árbol en disco; `None` si falta o no se lee.
fn leer_archivo(arbol: &Path, nombre: &str) -> Option<String> {
    std::fs::read_to_string(arbol.join(".agent-relay").join(nombre)).ok()
}

/// Hash vigente del árbol en disco, o `None` si falta algún archivo.
#[must_use]
pub fn hash_archivos(arbol: &Path) -> Option<String> {
    let mut textos = BTreeMap::new();
    for nombre in ARCHIVOS_GENERADOS {
        textos.insert(nombre.to_string(), leer_archivo(arbol, nombre)?);
    }
    Some(hash_de(&textos))
}

/// Fusiona la tabla `[project]` sobre la raíz (la raíz manda), como en Python.
fn aplanar(mut mapa: toml::map::Map<String, toml::Value>) -> toml::map::Map<String, toml::Value> {
    if let Some(toml::Value::Table(tabla)) = mapa.remove(TABLA_PROYECTO) {
        for (k, v) in tabla {
            mapa.entry(k).or_insert(v);
        }
    }
    mapa
}

/// La config fusionada (versionado manda, local sigue, legacy rellena) desde
/// textos ya leídos; el TOML roto se propaga (fail-closed, como en Python).
fn fusionar_config(
    propio: Option<&str>,
    local: Option<&str>,
    legacy: Option<&str>,
) -> Result<toml::map::Map<String, toml::Value>, String> {
    let mut capas: Vec<toml::map::Map<String, toml::Value>> = Vec::new();
    for texto in [legacy, local, propio].into_iter().flatten() {
        let valor: toml::Value = toml::from_str(texto).map_err(|e| format!("TOML roto: {e}"))?;
        match valor {
            toml::Value::Table(mapa) => capas.push(aplanar(mapa)),
            _ => return Err("la raíz debe ser una tabla".to_string()),
        }
    }
    let mut fusionado = toml::map::Map::new();
    for capa in capas {
        for (k, v) in capa {
            fusionado.insert(k, v);
        }
    }
    Ok(fusionado)
}

fn roles_de(valor: &toml::map::Map<String, toml::Value>) -> BTreeMap<String, Value> {
    match valor.get("roles") {
        Some(toml::Value::Table(roles)) => roles
            .iter()
            .map(|(k, v)| {
                let json: Value = serde_json::to_value(v).unwrap_or(Value::Null);
                (k.clone(), json)
            })
            .collect(),
        _ => BTreeMap::new(),
    }
}

fn skill_min_de(valor: &toml::map::Map<String, toml::Value>) -> Option<String> {
    valor
        .get("skill_min")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn po_y_portavoz(roles: &BTreeMap<String, Value>) -> (String, String) {
    let buzon = |rol: &str, historico: &str| {
        roles
            .get(rol)
            .and_then(|e| e.get("buzon"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(historico)
            .to_string()
    };
    (
        buzon("po", relay_config::roles::PO_POR_DEFECTO),
        buzon("tecnica", relay_config::roles::BUZON_TECNICO_HISTORICO),
    )
}

fn fuente_de_config(valor: &toml::map::Map<String, toml::Value>) -> Fuente {
    let roles = roles_de(valor);
    let (po, portavoz) = po_y_portavoz(&roles);
    fuente_de(&roles, &po, &portavoz, skill_min_de(valor).as_deref())
}

/// Hash que DEBERÍA tener el árbol con la fuente versionada dada.
#[must_use]
pub fn hash_fuente_de(valor: &toml::map::Map<String, toml::Value>) -> String {
    hash_de(&contenidos(&fuente_de_config(valor)))
}

/// Rechazo con el arreglo, o `None` cuando el árbol está vigente.
fn divergencia(
    esperados: &BTreeMap<String, String>,
    reales: &BTreeMap<String, String>,
) -> Option<String> {
    let mut mal: Vec<&str> = Vec::new();
    for nombre in ARCHIVOS_GENERADOS {
        if esperados.get(nombre) != reales.get(nombre) {
            mal.push(nombre);
        }
    }
    if mal.is_empty() {
        return None;
    }
    Some(format!(
        ".agent-relay/ no vigente (difieren: {}): corre `relay generar .` y commitea",
        mal.join(", ")
    ))
}

/// Verifica el árbol en disco: `Ok(hash)` vigente, `Err(motivo)` si no.
pub fn verificar(arbol: &Path) -> Result<String, String> {
    let propio = std::fs::read_to_string(arbol.join(RUTA_CONFIG)).ok();
    let local = std::fs::read_to_string(arbol.join(RUTA_LOCAL)).ok();
    let legacy = std::fs::read_to_string(arbol.join(RUTA_LEGACY)).ok();
    let valor = fusionar_config(propio.as_deref(), local.as_deref(), legacy.as_deref())?;
    let esperados = contenidos(&fuente_de_config(&valor));
    let mut reales = BTreeMap::new();
    for nombre in ARCHIVOS_GENERADOS {
        match leer_archivo(arbol, nombre) {
            Some(texto) => {
                reales.insert(nombre.to_string(), texto);
            }
            None => {
                return Err(format!(
                    ".agent-relay/ no vigente (falta {nombre}): corre `relay generar .` y commitea"
                ));
            }
        }
    }
    if let Some(motivo) = divergencia(&esperados, &reales) {
        return Err(motivo);
    }
    Ok(hash_de(&reales))
}

/// Lee un archivo versionado en `commit`, byte a byte (`git show` sin
/// recorte: `Git::correr` recorta los blancos y rompería la igualdad con lo
/// generado). `None` si ausente o si git falla.
fn mostrar(project: &Path, commit: &str, ruta: &str) -> Option<String> {
    let salida = std::process::Command::new("git")
        .arg("-C")
        .arg(project)
        .args(["show", &format!("{commit}:{ruta}")])
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    String::from_utf8(salida.stdout).ok()
}

/// Verifica el árbol versionado en `commit`: lo que el gate va a probar.
pub fn verificar_commit(project: &Path, commit: &str) -> Result<String, String> {
    let propio = mostrar(project, commit, RUTA_CONFIG);
    let local = mostrar(project, commit, RUTA_LOCAL);
    let legacy = mostrar(project, commit, RUTA_LEGACY);
    if propio.is_none() && local.is_none() && legacy.is_none() {
        return Err(format!(
            ".agent-relay/ no vigente (sin config versionada en {commit}): corre `relay generar .` y commitea"
        ));
    }
    let valor = fusionar_config(propio.as_deref(), local.as_deref(), legacy.as_deref())?;
    let esperados = contenidos(&fuente_de_config(&valor));
    let mut reales = BTreeMap::new();
    for nombre in ARCHIVOS_GENERADOS {
        match mostrar(project, commit, &format!(".agent-relay/{nombre}")) {
            Some(texto) => {
                reales.insert(nombre.to_string(), texto);
            }
            None => {
                return Err(format!(
                    ".agent-relay/ no vigente (falta {nombre}): corre `relay generar .` y commitea"
                ));
            }
        }
    }
    if let Some(motivo) = divergencia(&esperados, &reales) {
        return Err(motivo);
    }
    Ok(hash_de(&reales))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn fuente_vacia() -> Fuente {
        fuente_de(&BTreeMap::new(), "PO", "claude", None)
    }

    #[test]
    fn limpiar_quita_uuid_sesion_y_ruta() {
        let texto = "hola ses_abc123 mundo 12345678-1234-1234-1234-1234567890ab fin /Users/yo/x";
        assert_eq!(limpiar(texto), "hola mundo fin");
    }

    #[test]
    fn limpiar_no_toca_palabras_normales() {
        assert_eq!(limpiar("sesión abierta"), "sesión abierta");
        assert_eq!(limpiar("a  b\n c"), "a b c");
    }

    #[test]
    fn contenidos_cierran_con_linea_en_blanco() {
        // Python: `"\n".join([...]) + "\n"` con `""` final: cada archivo
        // cierra con línea en blanco.
        let textos = contenidos(&fuente_vacia());
        assert_eq!(textos.len(), 3);
        for texto in textos.values() {
            assert!(texto.ends_with("\n\n"), "{texto:?}");
        }
    }

    #[test]
    fn hash_ordena_por_nombre() {
        let mut a = BTreeMap::new();
        a.insert("README.md".to_string(), "r".to_string());
        a.insert("ORG.md".to_string(), "o".to_string());
        a.insert("FLUJO.md".to_string(), "f".to_string());
        let mut b = BTreeMap::new();
        b.insert("FLUJO.md".to_string(), "f".to_string());
        b.insert("ORG.md".to_string(), "o".to_string());
        b.insert("README.md".to_string(), "r".to_string());
        assert_eq!(hash_de(&a), hash_de(&b));
    }
}
