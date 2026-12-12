//! `medir buzon` y `medir rojos-post-merge`: observación solo lectura (RUST-97).
//!
//! Espejo de `scripts/observe/measure.py` (borrado en el mismo PR): `buzon`
//! mide mensajes, caracteres, tokens, lotes de `ack`, tabla por
//! emisor/etiqueta/clase y porcentaje citado; `rojos-post-merge` cuenta PRs
//! con firma y gates con `rojo_heredado` posteriores, por día. Ninguno escribe:
//! el recorrido buzón vivo + archivo mensual es el lector único (filas
//! `| M-N | emisor | sello | texto | lectura |`), y la ventana es cerrada.
//! El reloj lo pone quien llama (`--hasta` por defecto); aquí no hay reloj.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub const SIN_CLASE: &str = "sin clase";
pub const SIN_ETIQUETA: &str = "sin etiqueta";

/// Falla de validación (`medir: …`, salida 2 en el CLI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Un mensaje de buzón: las 4 celdas (+ huella de ack opcional, ignorada).
#[derive(Debug, Clone)]
pub struct Mensaje {
    pub id: String,
    pub sender: String,
    pub sent: String,
    pub text: String,
    pub read: String,
}

/// Conteo de un conjunto de mensajes (caracteres = puntos de código).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metricas {
    pub mensajes: usize,
    pub caracteres: usize,
    pub tokens: usize,
    pub lotes_ack: usize,
}

/// Una fila de la tabla por emisor / etiqueta / clase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fila {
    pub emisor: String,
    pub etiqueta: String,
    pub clase: String,
    pub mensajes: usize,
    pub tokens: usize,
}

/// Citados: recibidos cuyo `M-NNN` aparece en un envío del buzón a otro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Citados {
    pub n: usize,
    pub de: usize,
    pub pct: i64,
}

/// Medición de un buzón en la ventana cerrada `[desde, hasta]`.
#[derive(Debug, Clone)]
pub struct Buzon {
    pub buzon: String,
    pub desde: String,
    pub hasta: String,
    pub por_dia: BTreeMap<String, Metricas>,
    pub total: Metricas,
    pub filas: Vec<Fila>,
    pub citados: Citados,
}

/// Una PR mergeada: día de la primera firma y quién firmó.
#[derive(Debug, Clone)]
pub struct Merge {
    pub pr: i64,
    pub dia: String,
    pub con_ui: bool,
    pub firmas: Vec<String>,
}

/// Un gate con `rojo_heredado` en ventana y no anterior a la firma.
#[derive(Debug, Clone)]
pub struct Rojo {
    pub pr: Value,
    pub dia: String,
}

/// Conteo por día de `rojos-post-merge`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiaRojos {
    pub merges: usize,
    pub sin_ui: usize,
    pub con_ui: usize,
    pub firmas: BTreeMap<String, usize>,
    pub rojos_heredados: usize,
}

/// Medición de PRs mergeados y rojos heredados posteriores.
#[derive(Debug, Clone)]
pub struct Rojos {
    pub desde: String,
    pub hasta: String,
    pub por_dia: BTreeMap<String, DiaRojos>,
    pub total: DiaRojos,
    pub merges: Vec<Merge>,
    pub rojos: Vec<Rojo>,
}

fn digitos(s: &[u8]) -> bool {
    s.iter().all(|c| c.is_ascii_digit())
}

/// `AAAA-MM-DD` en bytes (sin validar calendario).
fn es_fecha(s: &[u8]) -> bool {
    s.len() == 10
        && s[4] == b'-'
        && s[7] == b'-'
        && digitos(&s[..4])
        && digitos(&s[5..7])
        && digitos(&s[8..10])
}

/// `AAAA-MM` en bytes (sin validar calendario).
fn es_mes(s: &[u8]) -> bool {
    s.len() == 7 && s[4] == b'-' && digitos(&s[..4]) && digitos(&s[5..])
}

fn bisiesto(a: i64) -> bool {
    a % 4 == 0 && (a % 100 != 0 || a % 400 == 0)
}

fn dia_valido(a: i64, m: i64, d: i64) -> bool {
    let tope = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if bisiesto(a) {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    (1..=tope).contains(&d)
}

fn numeros(s: &str, r: std::ops::Range<usize>) -> Option<i64> {
    s.get(r)?.parse::<i64>().ok()
}

/// `AAAA-MM-DD` real de calendario, o `false` (como `date.fromisoformat`).
pub fn fecha_valida(s: &str) -> bool {
    if !es_fecha(s.as_bytes()) {
        return false;
    }
    matches!(
        (numeros(s, 0..4), numeros(s, 5..7), numeros(s, 8..10)),
        (Some(a), Some(m), Some(d)) if (1..=12).contains(&m) && dia_valido(a, m, d)
    )
}

/// Parte `AAAA-MM-DD` de un sello; el intento FMT normaliza, si no, el
/// prefijo crudo (como `strptime` + `re.match` de `measure.py`).
pub fn dia(sent: &str) -> Option<String> {
    if let Some(f) = fmt_fecha(sent) {
        return Some(f);
    }
    sent.get(..10)
        .filter(|p| es_fecha(p.as_bytes()))
        .map(|p| p.to_string())
}

/// `YYYY-MM-DD HH:MM ±HHMM` exacto y válido → fecha normalizada.
fn fmt_fecha(s: &str) -> Option<String> {
    let b = s.as_bytes();
    if b.len() != 22
        || !es_fecha(&b[..10])
        || b[10] != b' '
        || b[13] != b':'
        || b[16] != b' '
        || !matches!(b[17], b'+' | b'-')
        || !digitos(&b[18..22])
    {
        return None;
    }
    let (hh, mm) = (numeros(s, 11..13)?, numeros(s, 14..16)?);
    let zona = numeros(s, 18..22)?;
    if hh > 23 || mm > 59 || zona / 100 > 23 || zona % 100 > 59 {
        return None;
    }
    let (a, m, d) = (numeros(s, 0..4)?, numeros(s, 5..7)?, numeros(s, 8..10)?);
    if !(1..=12).contains(&m) || !dia_valido(a, m, d) {
        return None;
    }
    Some(format!("{a:04}-{m:02}-{d:02}"))
}

/// Minuto del sello de lectura (`AAAA-MM-DD HH:MM`); sin lectura = `None`.
pub fn minuto(read: &str) -> Option<String> {
    if read == "unread" {
        return None;
    }
    let b = read.as_bytes();
    (b.len() >= 16
        && es_fecha(&b[..10])
        && b[10] == b' '
        && b[13] == b':'
        && digitos(&b[11..13])
        && digitos(&b[14..16]))
    .then(|| read[..16].to_string())
}

/// Primera `[etiqueta]` al inicio del texto, o `sin etiqueta`.
pub fn etiqueta(texto: &str) -> String {
    let Some(r) = texto.strip_prefix('[') else {
        return SIN_ETIQUETA.to_string();
    };
    let Some(fin) = r.find(']') else {
        return SIN_ETIQUETA.to_string();
    };
    if r[..fin].is_empty() {
        return SIN_ETIQUETA.to_string();
    }
    let tras = &r[fin + 1..];
    if tras.is_empty() || tras.starts_with(char::is_whitespace) {
        r[..fin].to_string()
    } else {
        SIN_ETIQUETA.to_string()
    }
}

fn toma_grupo(baja: &[char], mut i: usize) -> Option<String> {
    let ini = i;
    while i < baja.len()
        && (relay_core::texto::es_palabra(baja[i]) || baja[i] == '.' || baja[i] == '-')
    {
        i += 1;
    }
    (i > ini).then(|| baja[ini..i].iter().collect())
}

/// Marca de clase (`[clase: X]` o `clase=X`, sin mayúsculas), o `sin clase`.
pub fn clase(texto: &str) -> String {
    let baja: Vec<char> = texto.to_lowercase().chars().collect();
    let marca = ['c', 'l', 'a', 's', 'e'];
    let mut i = 0;
    while i < baja.len() {
        if baja[i] == '[' {
            let mut j = i + 1;
            while j < baja.len() && baja[j].is_whitespace() {
                j += 1;
            }
            if baja[j..].starts_with(&marca) {
                let mut k = j + 5;
                while k < baja.len() && baja[k].is_whitespace() {
                    k += 1;
                }
                if baja.get(k) == Some(&':') {
                    k += 1;
                    while k < baja.len() && baja[k].is_whitespace() {
                        k += 1;
                    }
                    if let Some(g) = toma_grupo(&baja, k) {
                        return g;
                    }
                }
            }
            i += 1;
            continue;
        }
        if baja[i..].starts_with(&marca) && (i == 0 || !relay_core::texto::es_palabra(baja[i - 1]))
        {
            let mut k = i + 5;
            while k < baja.len() && baja[k].is_whitespace() {
                k += 1;
            }
            if baja.get(k) == Some(&'=') {
                k += 1;
                while k < baja.len() && baja[k].is_whitespace() {
                    k += 1;
                }
                if let Some(g) = toma_grupo(&baja, k) {
                    return g;
                }
            }
        }
        i += 1;
    }
    SIN_CLASE.to_string()
}

/// Conteo de mensajes: caracteres, tokens (`//4`) y lotes de `ack`.
pub fn metricas(ms: &[Mensaje]) -> Metricas {
    let caracteres: usize = ms.iter().map(|m| m.text.chars().count()).sum();
    let lotes: BTreeSet<String> = ms.iter().filter_map(|m| minuto(&m.read)).collect();
    Metricas {
        mensajes: ms.len(),
        caracteres,
        tokens: caracteres / 4,
        lotes_ack: lotes.len(),
    }
}

/// Parte por `|` no escapado (`\|` no parte, y la barra se conserva).
fn parte_celda(linea: &str) -> Vec<String> {
    let mut celdas = Vec::new();
    let mut trozo = String::new();
    let mut prev_barra = false;
    for c in linea.chars() {
        if c == '|' && !prev_barra {
            celdas.push(std::mem::take(&mut trozo));
        } else {
            trozo.push(c);
        }
        prev_barra = c == '\\';
    }
    celdas.push(trozo);
    celdas
}

/// Una fila `| M-N | emisor | sello | texto | lectura |` (+ huella opcional).
pub fn parse_fila(linea: &str) -> Option<Mensaje> {
    let r = linea.strip_prefix('|')?.trim_start();
    let r = r.strip_prefix("M-")?;
    let n = r.bytes().take_while(|c| c.is_ascii_digit()).count();
    if n == 0 {
        return None;
    }
    let id = format!("M-{}", &r[..n]);
    let resto = r[n..].trim_start().strip_prefix('|')?;
    let fin = resto.rfind('|')?;
    if !resto[fin + 1..].trim().is_empty() {
        return None;
    }
    let celdas: Vec<String> = parte_celda(&resto[..fin])
        .into_iter()
        .map(|c| c.trim().to_string())
        .collect();
    if celdas.len() != 4 && celdas.len() != 5 {
        return None;
    }
    Some(Mensaje {
        id,
        sender: celdas[0].clone(),
        sent: celdas[1].clone(),
        text: celdas[2].clone(),
        read: celdas[3].clone(),
    })
}

/// Nombre de buzón válido (`NAME` de `store.py`): sin rutas ni `..`.
pub fn nombre_valido(buzon: &str) -> bool {
    let b = buzon.as_bytes();
    !b.is_empty()
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// Mensajes de un buzón: el vivo + `inbox/archivo/<buzón>-AAAA-MM.md`.
///
/// Como `path_of` de `store.py`, el alias `PO` solo cambia el archivo vivo
/// (al buzón que declara la config, `po_buzon`); el archivo y los filtros
/// usan el nombre crudo.
pub fn lee_buzon(gestion: &Path, buzon: &str, po_buzon: &str) -> Vec<Mensaje> {
    if !nombre_valido(buzon) {
        return Vec::new();
    }
    let vivo = if buzon == "PO" { po_buzon } else { buzon };
    let raiz = gestion.join("inbox");
    let mut textos = Vec::new();
    if let Ok(t) = fs::read_to_string(raiz.join(format!("{vivo}.md"))) {
        textos.push(t);
    }
    let archivos: Vec<_> = fs::read_dir(raiz.join("archivo"))
        .map(|it| {
            let mut v: Vec<_> = it
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            v.sort();
            v
        })
        .unwrap_or_default();
    for ruta in archivos {
        let base = ruta.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if pm_archivado(base).is_some_and(|pm| pm == buzon) {
            if let Ok(t) = fs::read_to_string(&ruta) {
                textos.push(t);
            }
        }
    }
    textos
        .iter()
        .flat_map(|t| t.lines().filter_map(parse_fila))
        .collect()
}

/// `pm` de `ARCHIVED`: el más largo entre `-AAAA-MM` y `-rescate-AAAA-MM-DD`.
pub fn pm_archivado(base: &str) -> Option<String> {
    let stem = base.strip_suffix(".md")?;
    let mut mejor: Option<String> = None;
    if stem.len() >= 20 {
        if let (Some(pm), Some(suf)) = (stem.get(..stem.len() - 19), stem.get(stem.len() - 19..)) {
            if suf.starts_with("-rescate-") && es_fecha(&suf.as_bytes()[9..19]) && !pm.is_empty() {
                mejor = Some(pm.to_string());
            }
        }
    }
    if stem.len() >= 9 {
        if let (Some(pm), Some(suf)) = (stem.get(..stem.len() - 8), stem.get(stem.len() - 8..)) {
            if suf.starts_with('-')
                && es_mes(&suf.as_bytes()[1..])
                && !pm.is_empty()
                && mejor.as_ref().is_none_or(|m| pm.len() > m.len())
            {
                mejor = Some(pm.to_string());
            }
        }
    }
    mejor
}

/// Buzones con filas vivas o archivadas, salvo `excluir`.
pub fn buzones(gestion: &Path, excluir: Option<&str>) -> Vec<String> {
    let raiz = gestion.join("inbox");
    let mut nombres = BTreeSet::new();
    if let Ok(it) = fs::read_dir(&raiz) {
        for e in it.flatten() {
            let p = e.path();
            if !p.is_file() || p.extension().is_none_or(|x| x != "md") {
                continue;
            }
            if let Some(n) = p.file_stem().and_then(|n| n.to_str()) {
                nombres.insert(n.to_string());
            }
        }
    }
    if let Ok(it) = fs::read_dir(raiz.join("archivo")) {
        for e in it.flatten() {
            if let Some(n) = e.path().file_name().and_then(|n| n.to_str()) {
                if let Some(pm) = pm_archivado(n) {
                    nombres.insert(pm);
                }
            }
        }
    }
    if let Some(x) = excluir {
        nombres.remove(x);
    }
    nombres.into_iter().collect()
}

/// `M-NNN` citados: con frontera de palabra a ambos lados.
pub fn citados_en(texto: &str) -> Vec<String> {
    let b = texto.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 < b.len() {
        if b[i] == b'M' && b[i + 1] == b'-' && b[i + 2].is_ascii_digit() {
            let antes = texto.get(..i).is_some_and(|t| {
                t.chars()
                    .next_back()
                    .is_none_or(|c| !relay_core::texto::es_palabra(c))
            });
            let mut j = i + 2;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let despues = texto.get(j..).is_some_and(|t| {
                t.chars()
                    .next()
                    .is_none_or(|c| !relay_core::texto::es_palabra(c))
            });
            if antes && despues {
                if let Some(id) = texto.get(i..j) {
                    out.push(id.to_string());
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn validar_ventana(desde: &str, hasta: &str) -> Result<(), Error> {
    for fecha in [desde, hasta] {
        if !fecha_valida(fecha) {
            return Err(Error(format!("fecha inválida: {fecha}")));
        }
    }
    if desde > hasta {
        return Err(Error(format!("ventana invertida: {desde} > {hasta}")));
    }
    Ok(())
}

/// Medición de `buzon` en la ventana cerrada `[desde, hasta]`.
pub fn medir_buzon(
    gestion: &Path,
    buzon: &str,
    po_buzon: &str,
    desde: &str,
    hasta: &str,
) -> Result<Buzon, Error> {
    validar_ventana(desde, hasta)?;
    let ventana: Vec<Mensaje> = lee_buzon(gestion, buzon, po_buzon)
        .into_iter()
        .filter(|m| dia(&m.sent).is_some_and(|d| desde <= d.as_str() && d.as_str() <= hasta))
        .collect();
    let mut por_dia: BTreeMap<String, Vec<Mensaje>> = BTreeMap::new();
    for m in &ventana {
        por_dia
            .entry(dia(&m.sent).unwrap_or_default())
            .or_default()
            .push(m.clone());
    }
    let diario: BTreeMap<String, Metricas> = por_dia
        .iter()
        .map(|(d, ms)| (d.clone(), metricas(ms)))
        .collect();

    let mut tabla: BTreeMap<(String, String, String), (usize, usize)> = BTreeMap::new();
    for m in &ventana {
        let fila = tabla
            .entry((m.sender.clone(), etiqueta(&m.text), clase(&m.text)))
            .or_insert((0, 0));
        fila.0 += 1;
        fila.1 += m.text.chars().count();
    }
    let filas: Vec<Fila> = tabla
        .into_iter()
        .map(|((emisor, etiqueta, clase), (n, chars))| Fila {
            emisor,
            etiqueta,
            clase,
            mensajes: n,
            tokens: chars / 4,
        })
        .collect();

    let ids: BTreeSet<&str> = ventana.iter().map(|m| m.id.as_str()).collect();
    let mut citados = BTreeSet::new();
    for otro in buzones(gestion, Some(buzon)) {
        for m in lee_buzon(gestion, &otro, po_buzon) {
            if m.sender != buzon {
                continue;
            }
            if !dia(&m.sent).is_some_and(|d| desde <= d.as_str() && d.as_str() <= hasta) {
                continue;
            }
            citados.extend(
                citados_en(&m.text)
                    .into_iter()
                    .filter(|id| ids.contains(id.as_str())),
            );
        }
    }
    let total = ventana.len();
    let n = citados.len();
    Ok(Buzon {
        buzon: buzon.to_string(),
        desde: desde.to_string(),
        hasta: hasta.to_string(),
        por_dia: diario,
        total: metricas(&ventana),
        filas,
        citados: Citados {
            n,
            de: total,
            pct: redondeo(if total == 0 {
                0.0
            } else {
                100.0 * n as f64 / total as f64
            }),
        },
    })
}

/// `round()` de Python (banquero): mitades al par.
pub fn redondeo(x: f64) -> i64 {
    let f = x.floor();
    let d = x - f;
    if d < 0.5 {
        f as i64
    } else if d > 0.5 {
        f as i64 + 1
    } else if (f as i64) % 2 == 0 {
        f as i64
    } else {
        f as i64 + 1
    }
}

impl Buzon {
    /// Tabla de texto (`_texto` de `measure.py`, mismos anchos).
    pub fn texto(&self) -> String {
        let mut lineas = vec![
            format!("buzón: {}", self.buzon),
            format!("ventana: {} → {}", self.desde, self.hasta),
            String::new(),
            format!(
                "{:<12}{:>10}{:>12}{:>10}{:>11}",
                "día", "mensajes", "caracteres", "tokens", "lotes_ack"
            ),
        ];
        let mut dias: Vec<(&str, &Metricas)> =
            self.por_dia.iter().map(|(d, m)| (d.as_str(), m)).collect();
        dias.push(("total", &self.total));
        for (d, m) in dias {
            lineas.push(fila_metrica(d, m));
        }
        lineas.push(String::new());
        lineas.push("por emisor / etiqueta / clase:".to_string());
        lineas.push(format!(
            "{:<20}{:<16}{:<16}{:>10}{:>10}",
            "emisor", "etiqueta", "clase", "mensajes", "tokens"
        ));
        for f in &self.filas {
            lineas.push(format!(
                "{:<20}{:<16}{:<16}{:>10}{:>10}",
                f.emisor, f.etiqueta, f.clase, f.mensajes, f.tokens
            ));
        }
        lineas.push(String::new());
        lineas.push(format!(
            "citados: {}/{de} ({pct}%)",
            self.citados.n,
            de = self.citados.de,
            pct = self.citados.pct
        ));
        lineas.join("\n")
    }

    /// Superficie máquina (`json.dumps(..., sort_keys=True)`).
    pub fn json(&self) -> Value {
        serde_json::json!({
            "buzon": self.buzon,
            "citados": {"de": self.citados.de, "n": self.citados.n, "pct": self.citados.pct},
            "desde": self.desde,
            "hasta": self.hasta,
            "por_dia": self.por_dia.iter().map(|(d, m)| (d.clone(), json_metricas(m))).collect::<serde_json::Map<String, Value>>(),
            "por_emisor_etiqueta_clase": self.filas.iter().map(|f| serde_json::json!({
                "clase": f.clase, "emisor": f.emisor, "etiqueta": f.etiqueta,
                "mensajes": f.mensajes, "tokens": f.tokens,
            })).collect::<Vec<_>>(),
            "total": json_metricas(&self.total),
        })
    }
}

fn fila_metrica(d: &str, m: &Metricas) -> String {
    format!(
        "{d:<12}{:>10}{:>12}{:>10}{:>11}",
        m.mensajes, m.caracteres, m.tokens, m.lotes_ack
    )
}

fn json_metricas(m: &Metricas) -> Value {
    serde_json::json!({
        "caracteres": m.caracteres, "lotes_ack": m.lotes_ack,
        "mensajes": m.mensajes, "tokens": m.tokens,
    })
}

/// Filas dict de un jsonl; archivo ausente o roto = sin datos (solo lectura).
pub fn lee_jsonl(ruta: &Path) -> Vec<Value> {
    fs::read_to_string(ruta)
        .map(|t| {
            t.lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(Value::is_object)
                .collect()
        })
        .unwrap_or_default()
}

fn texto_o_vacio(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn verdad(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// PRs firmados y gates con `rojo_heredado` posteriores, por día.
pub fn medir_rojos(gestion: &Path, desde: &str, hasta: &str) -> Result<Rojos, Error> {
    validar_ventana(desde, hasta)?;
    let sesiones = gestion.join(".sesiones");
    let mut por_pr: BTreeMap<i64, (String, BTreeSet<String>)> = BTreeMap::new();
    for fila in lee_jsonl(&sesiones.join("aprobaciones.jsonl")) {
        let pr = fila.get("pr").and_then(Value::as_i64);
        let d = dia(&texto_o_vacio(fila.get("fecha")));
        let (Some(pr), Some(d)) = (pr, d) else {
            continue;
        };
        if !(desde <= d.as_str() && d.as_str() <= hasta) {
            continue;
        }
        let dato = por_pr
            .entry(pr)
            .or_insert_with(|| (d.clone(), BTreeSet::new()));
        if d < dato.0 {
            dato.0 = d;
        }
        if fila.get("por").is_some_and(|p| p == "po" || p == "tecnica") {
            dato.1
                .insert(fila["por"].as_str().unwrap_or_default().to_string());
        }
    }
    let merges: Vec<Merge> = por_pr
        .iter()
        .map(|(pr, (d, por))| Merge {
            pr: *pr,
            dia: d.clone(),
            con_ui: por.contains("po"),
            firmas: por.iter().cloned().collect(),
        })
        .collect();

    let mut rojos = Vec::new();
    for fila in relay_log::gate::rows_for(gestion) {
        if !verdad(fila.get("rojo_heredado")) {
            continue;
        }
        let inicio = texto_o_vacio(fila.get("inicio"));
        let fin = texto_o_vacio(fila.get("fin"));
        let stamp = if !inicio.is_empty() { inicio } else { fin };
        let Some(d) = dia(&stamp) else { continue };
        if !(desde <= d.as_str() && d.as_str() <= hasta) {
            continue;
        }
        let pr_num = fila.get("pr").and_then(Value::as_i64);
        if pr_num.is_some_and(|pr| por_pr.get(&pr).is_some_and(|(md, _)| d < *md)) {
            continue;
        }
        rojos.push(Rojo {
            pr: fila.get("pr").cloned().unwrap_or(Value::Null),
            dia: d,
        });
    }

    let dias: BTreeSet<String> = merges
        .iter()
        .map(|m| m.dia.clone())
        .chain(rojos.iter().map(|r| r.dia.clone()))
        .collect();
    let mut por_dia = BTreeMap::new();
    for d in dias {
        por_dia.insert(d.clone(), filas_del_dia(&d, &merges, &rojos));
    }
    let cuenta = |rol: &str| {
        merges
            .iter()
            .filter(|m| m.firmas.iter().any(|f| f == rol))
            .count()
    };
    let total = DiaRojos {
        merges: merges.len(),
        sin_ui: merges.iter().filter(|m| !m.con_ui).count(),
        con_ui: merges.iter().filter(|m| m.con_ui).count(),
        firmas: [
            ("po".to_string(), cuenta("po")),
            ("tecnica".to_string(), cuenta("tecnica")),
        ]
        .into_iter()
        .collect(),
        rojos_heredados: rojos.len(),
    };
    Ok(Rojos {
        desde: desde.to_string(),
        hasta: hasta.to_string(),
        por_dia,
        total,
        merges,
        rojos,
    })
}

fn filas_del_dia(d: &str, merges: &[Merge], rojos: &[Rojo]) -> DiaRojos {
    let ms: Vec<&Merge> = merges.iter().filter(|m| m.dia == d).collect();
    let mut firmas = BTreeMap::new();
    for m in &ms {
        for rol in &m.firmas {
            *firmas.entry(rol.clone()).or_insert(0) += 1;
        }
    }
    DiaRojos {
        merges: ms.len(),
        sin_ui: ms.iter().filter(|m| !m.con_ui).count(),
        con_ui: ms.iter().filter(|m| m.con_ui).count(),
        firmas,
        rojos_heredados: rojos.iter().filter(|r| r.dia == d).count(),
    }
}

impl Rojos {
    /// Tabla de texto (`_texto_rojos`, mismos anchos).
    pub fn texto(&self) -> String {
        let mut lineas = vec![
            format!("ventana: {} → {}", self.desde, self.hasta),
            String::new(),
            format!(
                "{:<12}{:>8}{:>8}{:>8}{:>17}",
                "día", "merges", "sin_ui", "con_ui", "rojos_heredados"
            ),
        ];
        let mut dias: Vec<(&str, &DiaRojos)> =
            self.por_dia.iter().map(|(d, m)| (d.as_str(), m)).collect();
        dias.push(("total", &self.total));
        for (d, m) in dias {
            lineas.push(format!(
                "{d:<12}{:>8}{:>8}{:>8}{:>17}",
                m.merges, m.sin_ui, m.con_ui, m.rojos_heredados
            ));
        }
        let firmas = ["po", "tecnica"]
            .into_iter()
            .map(|r| format!("{r}={}", self.total.firmas.get(r).copied().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(", ");
        lineas.push(String::new());
        lineas.push(format!("firmas (por PR): {firmas}"));
        lineas.join("\n")
    }

    /// Superficie máquina (`json.dumps(..., sort_keys=True)`).
    pub fn json(&self) -> Value {
        serde_json::json!({
            "desde": self.desde,
            "hasta": self.hasta,
            "merges": self.merges.iter().map(|m| serde_json::json!({
                "con_ui": m.con_ui, "dia": m.dia,
                "firmas": m.firmas, "pr": m.pr,
            })).collect::<Vec<_>>(),
            "por_dia": self.por_dia.iter().map(|(d, m)| (d.clone(), json_dia(m))).collect::<serde_json::Map<String, Value>>(),
            "rojos": self.rojos.iter().map(|r| serde_json::json!({"dia": r.dia, "pr": r.pr})).collect::<Vec<_>>(),
            "total": json_dia(&self.total),
        })
    }
}

fn json_dia(m: &DiaRojos) -> Value {
    serde_json::json!({
        "con_ui": m.con_ui,
        "firmas": m.firmas,
        "merges": m.merges,
        "rojos_heredados": m.rojos_heredados,
        "sin_ui": m.sin_ui,
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn mensaje(id: &str, sender: &str, sent: &str, text: &str, read: &str) -> Mensaje {
        Mensaje {
            id: id.into(),
            sender: sender.into(),
            sent: sent.into(),
            text: text.into(),
            read: read.into(),
        }
    }

    #[test]
    fn sellos_etiquetas_y_clases() {
        assert_eq!(dia("2026-12-08 10:00 +0000").as_deref(), Some("2026-12-08"));
        assert_eq!(
            dia("2026-12-08T10:00:00+00:00").as_deref(),
            Some("2026-12-08")
        );
        assert_eq!(dia("2026-02-31 10:00 +0000").as_deref(), Some("2026-02-31"));
        assert_eq!(dia("sin fecha"), None);
        assert_eq!(
            minuto("2026-12-08 10:00 +0000").as_deref(),
            Some("2026-12-08 10:00")
        );
        assert_eq!(minuto("unread"), None);
        assert_eq!(etiqueta("[aviso] hola"), "aviso");
        assert_eq!(etiqueta("[aviso]"), "aviso");
        assert_eq!(etiqueta("hola"), SIN_ETIQUETA);
        assert_eq!(etiqueta("[roto"), SIN_ETIQUETA);
        assert_eq!(clase("[aviso] [clase: Foo-Bar] x"), "foo-bar");
        assert_eq!(clase("harness clase=UI-1 ok"), "ui-1");
        assert_eq!(clase("[AVISO] nada"), SIN_CLASE);
        assert_eq!(clase("la subclase=x no vale"), SIN_CLASE);
    }

    #[test]
    fn cuenta_caracteres_tokens_y_lotes() {
        let ms = vec![
            mensaje("M-1", "a", "s", "abcd", "2026-12-08 10:01 +0000"),
            mensaje("M-2", "a", "s", "abcdefgh", "2026-12-08 10:01 +0000"),
            mensaje("M-3", "a", "s", "x", "unread"),
        ];
        assert_eq!(
            metricas(&ms),
            Metricas {
                mensajes: 3,
                caracteres: 13,
                tokens: 3,
                lotes_ack: 1
            }
        );
    }

    #[test]
    fn lee_vivo_y_archivo() {
        let tmp = tempfile::tempdir().unwrap();
        let g = tmp.path();
        fs::create_dir_all(g.join("inbox").join("archivo")).unwrap();
        fs::write(
            g.join("inbox").join("PM-a.md"),
            "| M-1 | a | 2026-12-08 10:00 +0000 | hola | unread |\nno es fila\n",
        )
        .unwrap();
        fs::write(
            g.join("inbox").join("archivo").join("PM-a-2026-11.md"),
            "| M-2 | a | 2026-11-08 10:00 +0000 | vieja | 2026-11-08 10:01 +0000 |\n",
        )
        .unwrap();
        fs::write(
            g.join("inbox")
                .join("archivo")
                .join("PM-a-rescate-2026-11-02.md"),
            "| M-3 | a | 2026-11-02 10:00 +0000 | rescate | unread |\n",
        )
        .unwrap();
        fs::write(
            g.join("inbox").join("archivo").join("otro-2026-11.md"),
            "| M-4 | x | 2026-11-08 10:00 +0000 | ajeno | unread |\n",
        )
        .unwrap();
        let ids: Vec<_> = lee_buzon(g, "PM-a", "claude")
            .iter()
            .map(|m| m.id.clone())
            .collect();
        assert_eq!(ids, ["M-1", "M-2", "M-3"]);
        // El alias `PO` solo cambia el vivo (como `path_of`): el archivo filtra crudo.
        fs::write(
            g.join("inbox").join("PO.md"),
            "| M-9 | x | 2026-12-08 10:00 +0000 | po | unread |\n",
        )
        .unwrap();
        fs::write(
            g.join("inbox").join("archivo").join("PO-2026-11.md"),
            "| M-5 | x | 2026-11-08 10:00 +0000 | viejo | unread |\n",
        )
        .unwrap();
        let ids: Vec<_> = lee_buzon(g, "PO", "PM-a")
            .iter()
            .map(|m| m.id.clone())
            .collect();
        assert_eq!(ids, ["M-1", "M-5"]);
        assert_eq!(pm_archivado("PM-a-2026-11.md").as_deref(), Some("PM-a"));
        assert_eq!(pm_archivado("PM-a.md"), None);
        assert_eq!(buzones(g, None), ["PM-a", "PO", "otro"]);
        assert_eq!(buzones(g, Some("otro")), ["PM-a", "PO"]);
    }

    #[test]
    fn ventana_tabla_y_errores() {
        let tmp = tempfile::tempdir().unwrap();
        let g = tmp.path();
        fs::create_dir_all(g.join("inbox")).unwrap();
        fs::write(
            g.join("inbox").join("PM-a.md"),
            "| M-1 | edo | 2026-12-08 10:00 +0000 | [aviso] [clase: X] uno | 2026-12-08 10:01 +0000 |\n\
             | M-2 | edo | 2026-12-09 10:00 +0000 | [aviso] dos | unread |\n\
             | M-9 | edo | 2026-12-20 10:00 +0000 | [aviso] fuera | unread |\n",
        )
        .unwrap();
        let r = medir_buzon(g, "PM-a", "claude", "2026-12-08", "2026-12-09").unwrap();
        assert_eq!(r.por_dia["2026-12-08"].mensajes, 1);
        assert_eq!(r.por_dia["2026-12-09"].mensajes, 1);
        assert_eq!(r.total.mensajes, 2);
        assert_eq!(
            r.filas,
            vec![
                Fila {
                    emisor: "edo".into(),
                    etiqueta: "aviso".into(),
                    clase: SIN_CLASE.into(),
                    mensajes: 1,
                    tokens: 2
                },
                Fila {
                    emisor: "edo".into(),
                    etiqueta: "aviso".into(),
                    clase: "x".into(),
                    mensajes: 1,
                    tokens: 5
                },
            ]
        );
        assert_eq!(
            r.citados,
            Citados {
                n: 0,
                de: 2,
                pct: 0
            }
        );
        assert!(medir_buzon(g, "PM-a", "claude", "2026-13-08", "2026-12-09").is_err());
        assert!(medir_buzon(g, "PM-a", "claude", "2026-12-09", "2026-12-08").is_err());
    }

    #[test]
    fn citados_solo_envios_del_buzon_en_ventana() {
        let tmp = tempfile::tempdir().unwrap();
        let g = tmp.path();
        fs::create_dir_all(g.join("inbox")).unwrap();
        fs::write(
            g.join("inbox").join("PM-a.md"),
            "| M-1 | x | 2026-12-08 10:00 +0000 | hola | unread |\n",
        )
        .unwrap();
        fs::write(
            g.join("inbox").join("PM-b.md"),
            "| M-7 | PM-a | 2026-12-08 11:00 +0000 | cita M-1 y M-9 | unread |\n\
             | M-8 | otro | 2026-12-08 11:00 +0000 | cita M-1 ajena | unread |\n\
             | M-9 | PM-a | 2026-12-20 11:00 +0000 | cita M-1 tarde | unread |\n",
        )
        .unwrap();
        let r = medir_buzon(g, "PM-a", "claude", "2026-12-08", "2026-12-08").unwrap();
        assert_eq!(
            r.citados,
            Citados {
                n: 1,
                de: 1,
                pct: 100
            }
        );
    }

    #[test]
    fn rojos_firmas_y_heredados() {
        let tmp = tempfile::tempdir().unwrap();
        let g = tmp.path();
        fs::create_dir_all(g.join(".sesiones")).unwrap();
        fs::write(
            g.join(".sesiones").join("aprobaciones.jsonl"),
            "{\"pr\": 3, \"fecha\": \"2026-12-08 10:00 +0000\", \"por\": \"tecnica\"}\n\
             {\"pr\": 3, \"fecha\": \"2026-12-08 11:00 +0000\", \"por\": \"po\"}\n\
             {\"pr\": 4, \"fecha\": \"2026-12-20 10:00 +0000\", \"por\": \"po\"}\n\
             {\"pr\": true, \"fecha\": \"2026-12-08 10:00 +0000\", \"por\": \"po\"}\n",
        )
        .unwrap();
        for fila in [
            r#"{"pr": 3, "inicio": "2026-12-07 10:00 +0000", "rojo_heredado": true}"#,
            r#"{"pr": 3, "inicio": "2026-12-08 12:00 +0000", "rojo_heredado": true}"#,
            r#"{"pr": 3, "inicio": "2026-12-08 12:00 +0000"}"#,
            r#"{"pr": 9, "inicio": "2026-12-08 12:00 +0000", "rojo_heredado": 1}"#,
        ] {
            let fila: serde_json::Value = serde_json::from_str(fila).unwrap();
            relay_log::gate::record_at(g, &fila).unwrap();
        }
        let r = medir_rojos(g, "2026-12-08", "2026-12-09").unwrap();
        assert_eq!(r.merges.len(), 1);
        assert_eq!(r.merges[0].firmas, ["po", "tecnica"]);
        assert!(r.merges[0].con_ui);
        assert_eq!(r.rojos.len(), 2);
        assert_eq!(
            r.total,
            DiaRojos {
                merges: 1,
                sin_ui: 0,
                con_ui: 1,
                firmas: [("po".to_string(), 1), ("tecnica".to_string(), 1)]
                    .into_iter()
                    .collect(),
                rojos_heredados: 2,
            }
        );
        assert_eq!(r.por_dia["2026-12-08"].rojos_heredados, 2);
        assert!(medir_rojos(g, "2026-12-09", "2026-12-08").is_err());
    }

    #[test]
    fn texto_igual_al_python() {
        let r = Buzon {
            buzon: "PM-a".into(),
            desde: "2026-12-08".into(),
            hasta: "2026-12-08".into(),
            por_dia: [(
                "2026-12-08".to_string(),
                Metricas {
                    mensajes: 1,
                    caracteres: 4,
                    tokens: 1,
                    lotes_ack: 0,
                },
            )]
            .into_iter()
            .collect(),
            total: Metricas {
                mensajes: 1,
                caracteres: 4,
                tokens: 1,
                lotes_ack: 0,
            },
            filas: vec![Fila {
                emisor: "edo".into(),
                etiqueta: "aviso".into(),
                clase: SIN_CLASE.into(),
                mensajes: 1,
                tokens: 1,
            }],
            citados: Citados {
                n: 0,
                de: 1,
                pct: 0,
            },
        };
        let texto = r.texto();
        assert!(texto.starts_with("buzón: PM-a\nventana: 2026-12-08 → 2026-12-08\n"));
        assert!(texto.contains("día           mensajes  caracteres    tokens  lotes_ack"));
        assert!(texto.ends_with("citados: 0/1 (0%)"));
        let j = Rojos {
            desde: "2026-12-08".into(),
            hasta: "2026-12-08".into(),
            por_dia: [(
                "2026-12-08".to_string(),
                DiaRojos {
                    merges: 1,
                    sin_ui: 0,
                    con_ui: 1,
                    firmas: [("po".to_string(), 1), ("tecnica".to_string(), 1)]
                        .into_iter()
                        .collect(),
                    rojos_heredados: 2,
                },
            )]
            .into_iter()
            .collect(),
            total: DiaRojos {
                merges: 1,
                sin_ui: 0,
                con_ui: 1,
                firmas: [("po".to_string(), 1), ("tecnica".to_string(), 1)]
                    .into_iter()
                    .collect(),
                rojos_heredados: 2,
            },
            merges: vec![Merge {
                pr: 3,
                dia: "2026-12-08".into(),
                con_ui: true,
                firmas: vec!["po".into(), "tecnica".into()],
            }],
            rojos: vec![],
        };
        assert!(j.texto().contains("firmas (por PR): po=1, tecnica=1"));
    }
}
