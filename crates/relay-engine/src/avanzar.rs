#![forbid(unsafe_code)]
//! RUST-65 C: the motor pass over open receipts.
//!
//! Each open receipt of a project with `motor = true` gets the first rule that
//! applies, in order (`integrar`, `registrar`, `resume`). The shared machinery
//! lives here: a rule's `Espera` is stored with its kind and next attempt
//! (transient ones back off and become an exception after
//! [`TOPE_TRANSITORIO`]); a rule's error becomes one `excepcion` noticed once
//! per `(regla, commit)` (AVISO-MOTOR-UNA-VEZ), reminded and then escalated to
//! the PO after `gate_tope_s` each.

use std::collections::BTreeMap;
use std::path::Path;

use relay_core::json::texto_lleno;
use serde_json::{json, Value};

/// Base spacing of a transient retry, doubled per attempt.
pub const ESPACIADO_S: f64 = 60.0;
/// Transient attempts before the wait becomes an exception.
pub const TOPE_TRANSITORIO: u64 = 3;
/// Next look at a wait on another PR's merge.
pub const REVISION_MERGE_S: f64 = 600.0;
/// Notice marks cleared with the exception.
pub const MARCAS_AVISO: [&str; 3] = ["avisado_ts", "recordado_ts", "escalado_ts"];
/// Receipt mark of the no-project notice: present once the PO was told.
pub const MARCA_SIN_PROJECT: &str = "sin_project";

/// Why a rule did not finish.
#[derive(Debug, Clone, PartialEq)]
pub enum Falla {
    /// A wait the motor resolves itself (`tipo`: `transitorio`, `merge`, `firma`, …).
    Espera {
        tipo: String,
        de: Value,
        motivo: String,
    },
    /// A rejection: the supervisor must act.
    Error(String),
}

/// The motor's writes: the receipt and the mailboxes.
pub trait Efectos {
    /// Writes `campos` into the receipt, drops `quitar`, and returns it as stored.
    fn proyectar(&mut self, datos: &Value, campos: Value, quitar: &[&str])
        -> Result<Value, String>;
    /// One labeled notice to `buzon`.
    fn avisar(&mut self, buzon: &str, ticket: &str, hecho: Option<&str>, texto: &str);
    /// A consultable state notice (the JSONL constancy, never a mailbox).
    fn estado(&mut self, ticket: &str, texto: &str);
}

/// What every rule sees.
pub struct Contexto<'a> {
    pub inbox: &'a Path,
    pub ahora: f64,
    /// The PO mailbox (escalations and `decision` notices).
    pub po: &'a str,
    pub efectos: &'a mut dyn Efectos,
}

impl Contexto<'_> {
    /// Projects and returns the stored receipt (a failed write keeps the old one).
    pub fn proyectar(&mut self, datos: &Value, campos: Value, quitar: &[&str]) -> Value {
        self.efectos
            .proyectar(datos, campos, quitar)
            .unwrap_or_else(|_| datos.clone())
    }
}

/// One motor rule.
pub trait Regla {
    fn nombre(&self) -> &'static str;
    fn aplica(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<bool, Falla>;
    fn avanzar(
        &mut self,
        ctx: &mut Contexto,
        entry: &Value,
        datos: &mut Value,
    ) -> Result<(), Falla>;
}

/// A project's motor settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Proyecto {
    pub encendido: bool,
    pub tope_s: f64,
}

/// A key's value, a missing key read as `null` (Python's `dict.get`).
fn campo<'a>(datos: &'a Value, clave: &str) -> &'a Value {
    static NULO: Value = Value::Null;
    datos.get(clave).unwrap_or(&NULO)
}

fn num(datos: &Value, clave: &str) -> Option<f64> {
    datos.get(clave).and_then(Value::as_f64)
}

/// `pm` of the launch record, else of the receipt, else the PO.
pub fn pm_de<'a>(entry: &'a Value, datos: &'a Value, po: &'a str) -> &'a str {
    texto_lleno(entry, "pm")
        .or_else(|| texto_lleno(datos, "pm"))
        .unwrap_or(po)
}

/// Ticket of the launch record, else of the receipt, else its id.
pub fn ticket_de<'a>(entry: &'a Value, datos: &'a Value, id: &'a str) -> &'a str {
    texto_lleno(entry, "ticket")
        .or_else(|| texto_lleno(datos, "ticket"))
        .unwrap_or(id)
}

/// The fact a failed rule is, for the mailbox idempotence: one notice per
/// order, commit and `paso` (the notice, its reminder, its escalation). A
/// key without the commit silenced every failure after an order's first.
#[must_use]
pub fn hecho_de_fallo(regla: &str, id: &str, datos: &Value, paso: &str) -> String {
    let commit = texto_lleno(datos, "commit").unwrap_or("");
    format!("motor:{regla}:{id}@{commit}{paso}")
}

fn aviso_excepcion(
    ctx: &mut Contexto,
    entry: &Value,
    datos: &Value,
    id: &str,
    (regla, paso): (&str, &str),
    motivo: &str,
) {
    let ticket = ticket_de(entry, datos, id).to_string();
    let pm = pm_de(entry, datos, ctx.po).to_string();
    let texto = format!(
        "[encargo] {ticket}: el motor no pudo aplicar {regla} a {id}: {motivo}. \
         Resuélvelo para desbloquear el pedido"
    );
    let hecho = hecho_de_fallo(regla, id, datos, paso);
    ctx.efectos.avisar(&pm, &ticket, Some(&hecho), &texto);
}

/// Writes the new reason; notices only when the rule or the commit changed.
pub fn excepcion(
    ctx: &mut Contexto,
    entry: &Value,
    datos: &mut Value,
    id: &str,
    regla: &str,
    motivo: &str,
) {
    let nueva = json!({"regla": regla, "motivo": motivo, "commit": datos.get("commit")});
    let avisado = datos.get("avisado_ts").is_some();
    if datos.get("excepcion") == Some(&nueva) && avisado {
        return;
    }
    let previa = datos.get("excepcion").cloned().unwrap_or(Value::Null);
    let estrena = previa.get("regla").and_then(Value::as_str) != Some(regla)
        || campo(&previa, "commit") != campo(&nueva, "commit")
        || !avisado;
    if estrena {
        *datos = ctx.proyectar(
            datos,
            json!({"excepcion": nueva, "avisado_ts": ctx.ahora}),
            &MARCAS_AVISO[1..],
        );
        if !relay_request::register_pr::es_reintentable(regla, motivo) {
            aviso_excepcion(ctx, entry, datos, id, (regla, ""), motivo);
        }
    } else {
        *datos = ctx.proyectar(datos, json!({"excepcion": nueva}), &[]);
    }
}

/// Is a reminder or an escalation due for the current exception?
pub fn vence_seguimiento(datos: &Value, ahora: f64, tope: f64) -> bool {
    let exc = datos.get("excepcion").cloned().unwrap_or(Value::Null);
    if texto_lleno(&exc, "regla").is_none() || campo(&exc, "commit") != campo(datos, "commit") {
        return false;
    }
    let Some(avisado) = num(datos, "avisado_ts") else {
        return false;
    };
    match num(datos, "recordado_ts") {
        None => ahora - avisado > tope,
        Some(recordado) => datos.get("escalado_ts").is_none() && ahora - recordado > tope,
    }
}

/// One reminder and, after another `tope`, one escalation to the PO; never repeated.
pub fn seguimiento(
    ctx: &mut Contexto,
    entry: &Value,
    datos: &mut Value,
    id: &str,
    tope: f64,
) -> bool {
    if !vence_seguimiento(datos, ctx.ahora, tope) {
        return false;
    }
    let exc = datos.get("excepcion").cloned().unwrap_or(Value::Null);
    let regla = texto_lleno(&exc, "regla").unwrap_or("").to_string();
    let motivo = texto_lleno(&exc, "motivo").unwrap_or("").to_string();
    if datos.get("recordado_ts").is_none() {
        *datos = ctx.proyectar(datos, json!({"recordado_ts": ctx.ahora}), &[]);
        let motivo = if relay_request::register_pr::es_reintentable(&regla, &motivo) {
            format!("sigue igual tras el tope: {motivo}")
        } else {
            motivo
        };
        aviso_excepcion(ctx, entry, datos, id, (&regla, "#reminder"), &motivo);
        return true;
    }
    *datos = ctx.proyectar(datos, json!({"escalado_ts": ctx.ahora}), &[]);
    let head = exc.get("commit").and_then(Value::as_str).unwrap_or("");
    let ticket = ticket_de(entry, datos, id).to_string();
    let texto = format!(
        "[encargo] {ticket}: {id} sin acción tras recordatorio ({regla}, commit {head}): {motivo}"
    );
    let po = ctx.po.to_string();
    let hecho = hecho_de_fallo(&regla, id, datos, "#escalation");
    ctx.efectos.avisar(&po, &ticket, Some(&hecho), &texto);
    true
}

/// Is the blocking PR still alive (a `delivered` receipt carrying it)?
/// Wait kind of a registration refused because another live order holds the
/// ticket's open PR (`de` is that PR): re-checked, like a `merge` wait, as
/// soon as no delivered receipt holds it.
pub const ESPERA_PR_AJENA: &str = "pr-ajena";

/// Waits that end when the PR `de` names stops being held by a delivered
/// receipt.
fn espera_de_pr(tipo: Option<&str>) -> bool {
    matches!(tipo, Some("merge" | ESPERA_PR_AJENA))
}

fn viva(recibos: &[(String, Value)], de: &Value) -> bool {
    recibos
        .iter()
        .any(|(_, d)| d.get("pr") == Some(de) && texto_lleno(d, "status") == Some("delivered"))
}

/// Stores the wait; a transient one past its cap becomes an exception.
pub fn aplazar(
    ctx: &mut Contexto,
    entry: &Value,
    datos: &mut Value,
    id: &str,
    regla: &str,
    (tipo, de, motivo): (&str, &Value, &str),
) {
    let previa = datos.get("espera").cloned().unwrap_or(Value::Null);
    let repetida = texto_lleno(&previa, "tipo") == Some(tipo)
        && campo(&previa, "de") == de
        && campo(&previa, "commit") == campo(datos, "commit");
    let desde = if repetida {
        num(&previa, "desde").unwrap_or(ctx.ahora)
    } else {
        ctx.ahora
    };
    let intentos = if repetida {
        previa.get("intentos").and_then(Value::as_u64).unwrap_or(0) + 1
    } else {
        1
    };
    let proximo = if tipo == "transitorio" {
        if intentos > TOPE_TRANSITORIO {
            *datos = ctx.proyectar(datos, json!({}), &["espera"]);
            let motivo = format!("fallo transitorio tras {intentos} intentos: {motivo}");
            excepcion(ctx, entry, datos, id, regla, &motivo);
            return;
        }
        ctx.ahora + ESPACIADO_S * 2f64.powi(i32::try_from(intentos - 1).unwrap_or(30))
    } else {
        ctx.ahora + REVISION_MERGE_S
    };
    let espera = json!({"regla": regla, "motivo": motivo, "commit": datos.get("commit"),
                        "tipo": tipo, "de": de, "desde": desde,
                        "intentos": intentos, "proximo": proximo});
    *datos = ctx.proyectar(datos, json!({"espera": espera}), &[]);
    if tipo == ESPERA_PR_AJENA && !repetida {
        // Two live orders on one ticket is still the PO's to settle: told
        // once, then the wait resolves itself when one of them goes.
        let ticket = ticket_de(entry, datos, id).to_string();
        ctx.efectos.estado(&ticket, motivo);
    }
    if tipo == "merge" && !repetida {
        let ticket = ticket_de(entry, datos, id).to_string();
        let pr = de
            .as_u64()
            .map_or_else(|| de.to_string(), |n| n.to_string());
        ctx.efectos.estado(
            &ticket,
            &format!(
                "{ticket} espera el merge de la PR #{pr} (solapan archivos); \
                 el motor re-registra solo al entrar"
            ),
        );
    }
}

/// Seconds a `launching` claim may wait for its session (C3).
pub const TOPE_LANZAMIENTO_S: f64 = 900.0;

/// C3: `launching` claims without a session past `tope_s` are discarded with
/// reason `launch failed`, one notice each. Returns the
/// discarded ids. The decision is [`crate::reacciones::lanzamiento_vencido`];
/// this only moves the queue stages and notifies.
///
/// FUENTE-UNICA-R3 item 4: claims are read from the single queue
/// enumeration (`relay_log::show_queue`: table queue rows unioned with the
/// live claim files by id — a claim has no `.delivery` row yet, so
/// `consultas::vivos` alone would miss it), an id the base already resolved
/// to a final state never expires again from a leftover claim, and the
/// discard is written through the single writer
/// (`lanzador::reserva::escribir`: row and `.json.discarded` file land in
/// the same step) instead of a hand `fs::write`. The clock stays the claim
/// file mtime; a fileless row falls back to its projection `ts`.
pub fn vencer_lanzamientos(root: &Path, ahora: f64, tope_s: f64) -> (Vec<String>, u64) {
    let mut vencidos = Vec::new();
    // Lock wait in milliseconds (PASADA-CUENTA-REAL): the flock blocks
    // until the holder releases, and that wait is part of the pass time.
    let marca_candado = std::time::Instant::now();
    let Ok(_candado) = relay_request::candado::candado_lanzar(root) else {
        return (vencidos, ms_de(marca_candado.elapsed()));
    };
    let ms_candado = ms_de(marca_candado.elapsed());
    let base = relay_engine_base::receipt_base::base(root);
    let dir = root.join(".lanzar");
    for entry in relay_log::show_queue(base.as_ref(), root) {
        if !entry.name.ends_with(".json.claim") {
            continue;
        }
        let datos = &entry.data;
        let id = datos
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| {
                entry
                    .name
                    .strip_suffix(".json.claim")
                    .unwrap_or("")
                    .to_string()
            });
        if id.is_empty() {
            continue;
        }
        // The base owns the verdict: a finally-resolved id never expires
        // again from a leftover claim file.
        if let Some(base) = &base {
            if relay_log::consultas::estado_fila(base, &id)
                .is_some_and(|estado| relay_log::consultas::es_final(&estado))
            {
                continue;
            }
        }
        let inicio = std::fs::metadata(&entry.path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .or_else(|| relay_core::reloj::epoch_of(&entry.ts).map(|epoch| epoch as f64));
        let entrada = crate::reacciones::Lanzamiento {
            estado: datos.get("status").and_then(Value::as_str).unwrap_or(""),
            sesion: datos.get("session").and_then(Value::as_str),
            inicio,
            ahora,
            tope_s,
        };
        if !crate::reacciones::lanzamiento_vencido(&entrada) {
            continue;
        }
        let mut nuevo = datos.as_object().cloned().unwrap_or_default();
        nuevo.insert("status".into(), json!("discarded"));
        nuevo.insert("motivo".into(), json!("launch failed"));
        // The event says it: the launch never got a session
        // (CAUSA-DESCARTE-SEPARADA), so it is not a flow bug.
        nuevo.insert("causa".into(), json!("sin-sesion"));
        let fecha = relay_engine_base::consumidor::ahora_iso();
        nuevo.insert("fecha".into(), json!(fecha.clone()));
        let destino = dir.join(format!("{id}.json.discarded"));
        if crate::lanzador::reserva::escribir(root, &destino, &Value::Object(nuevo), &fecha)
            .is_err()
        {
            continue;
        }
        if entry.path.is_file() && std::fs::remove_file(&entry.path).is_err() {
            let _ = std::fs::remove_file(&destino);
            continue;
        }
        let aviso = json!({
            "ticket": datos.get("ticket").cloned().unwrap_or(Value::Null),
            "pm": datos.get("pm").cloned().unwrap_or(Value::Null),
            "status": "launching",
            "id": id.clone(),
        });
        crate::lanzador::aviso::avisar(
            root,
            None,
            &aviso,
            &format!("launch failed: {id} launching 15 min sin sesión; descartado"),
        );
        vencidos.push(id);
    }
    (vencidos, ms_candado)
}

/// Whole milliseconds of a duration, saturating (the pass account's unit).
fn ms_de(duracion: std::time::Duration) -> u64 {
    duracion.as_millis().min(u128::from(u64::MAX)) as u64
}

/// A `delivered` receipt without `project` belongs to no project tick, so
/// the pass used to skip it with a mute `continue` and the delivery waited
/// forever (RECIBO-STUB-GATE: a red delivery gate once stripped the launch
/// identity that way). It now opens ONE commitment to the PO — worded by
/// `siguiente` like every motor notice — and marks the receipt so later
/// ticks stay silent. Returns true when the notice went out.
fn aviso_sin_project(ctx: &mut Contexto, id: &str, datos: &mut Value) -> bool {
    if datos.get(MARCA_SIN_PROJECT).is_some_and(|m| !m.is_null()) {
        return false;
    }
    let ticket = texto_lleno(datos, "ticket").unwrap_or(id).to_string();
    let objeto = format!("ticket:{ticket}");
    if !relay_log::compromiso::objeto_valido(&objeto) {
        return false;
    }
    let texto_aviso = format!(
        "[encargo] {ticket}: el recibo delivered {id} no nombra su proyecto \
         (sin `project`): el motor no puede integrarlo. Repáralo o \
         descártalo con motivo con `relay dev_worktree descartar {} \
         --pedido {id} --causa <causa>`; mientras tanto nadie lo registra.",
        ctx.inbox.display()
    );
    // COMPROMISO C4: `siguiente` words the notice from the alarm fact, and
    // the PO commitment is ensured through the single point, once.
    let facts = relay_avisos::siguiente::Hechos {
        alarm: Some(texto_aviso),
        ..Default::default()
    };
    let accion = relay_avisos::siguiente::siguiente(Some(&objeto), &facts);
    let cuando = relay_core::fmt_cuando(ctx.ahora as i64);
    let sintetica =
        relay_avisos::siguiente::fila_sintetica(ctx.po, "motor", &cuando, Some(&objeto));
    let texto =
        relay_avisos::siguiente::texto(&accion, &sintetica, &ctx.inbox.to_string_lossy(), ctx.po);
    let po = ctx.po.to_string();
    ctx.efectos
        .avisar(&po, &ticket, Some("sin-project"), &texto);
    if let Ok(base) = relay_log::conectar(&relay_log::ruta_db(ctx.inbox)) {
        let synthetic_id = format!("motor-sin-project:{id}");
        let _ = relay_avisos::compromiso::asegurar_compromiso(
            &base,
            &relay_avisos::compromiso::EnsureRequest {
                holder: &po,
                message_id: &synthetic_id,
                sender: "motor",
                when: &cuando,
                object: &objeto,
                origin: "sin-project",
                facts: &facts,
            },
        );
    }
    *datos = ctx.proyectar(
        datos,
        json!({MARCA_SIN_PROJECT: {"avisado_ts": ctx.ahora}}),
        &[],
    );
    true
}

/// What one [`pasar`] did, counted truthfully per rule (PASADA-CUENTA-REAL):
/// applied effects, failed rules and normal waits are different outcomes
/// and are never merged into one another.
#[derive(Debug, Default)]
pub struct InformePasada {
    /// True when some receipt changed (the pass's historical answer).
    pub avance: bool,
    /// Effects applied without error (a rule applied, a stale mark
    /// retired, the no-project notice opened).
    pub aplicadas: u32,
    /// Rules that returned [`Falla::Error`], one per receipt.
    pub fallidas: u32,
    /// Rules that returned [`Falla::Espera`]: a normal wait (the SHA is
    /// not on main yet, the session is still busy), never a failure.
    pub esperas: u32,
    /// Tickets acted on (applied, failed or waiting), in pass order.
    pub objetos: Vec<String>,
    /// One line per failed rule, naming rule and receipt: the motor log
    /// carries them so the failure is visible in the pass line.
    pub fallos: Vec<String>,
    /// Wall time per rule name, milliseconds.
    pub ms_regla: BTreeMap<String, u64>,
    /// Launch-lock wait of the expired-claims sweep, milliseconds.
    pub ms_candado: u64,
}

/// One pass over `recibos`; the returned [`InformePasada`] says what it
/// did. `avance` keeps the historical meaning: some receipt changed.
pub fn pasar(
    ctx: &mut Contexto,
    recibos: &[(String, Value)],
    entradas: &BTreeMap<String, Value>,
    proyecto: &dyn Fn(&str) -> Proyecto,
    reglas: &mut [&mut dyn Regla],
) -> InformePasada {
    // C3 runs with every motor pass: expired `launching` claims never reach a
    // receipt, so they are reaped here instead of in a receipt rule.
    let (_, ms_candado) = vencer_lanzamientos(ctx.inbox, ctx.ahora, TOPE_LANZAMIENTO_S);
    let mut informe = InformePasada {
        ms_candado,
        ..InformePasada::default()
    };
    let mut avance = false;
    let mut vistos: BTreeMap<String, Proyecto> = BTreeMap::new();
    for (id, original) in recibos {
        let mut datos = original.clone();
        let Some(dir) = texto_lleno(&datos, "project").map(str::to_string) else {
            // RECIBO-STUB-GATE: never skip a delivered receipt silently.
            if texto_lleno(&datos, "status") == Some("delivered")
                && aviso_sin_project(ctx, id, &mut datos)
            {
                avance = true;
                informe.aplicadas += 1;
                informe
                    .objetos
                    .push(texto_lleno(&datos, "ticket").unwrap_or(id).to_string());
            }
            continue;
        };
        if texto_lleno(&datos, "status").is_some_and(relay_log::consultas::es_final)
            || datos
                .get("retenido")
                .is_some_and(|r| r.as_bool().unwrap_or(true))
        {
            continue;
        }
        let ajustes = *vistos.entry(dir.clone()).or_insert_with(|| proyecto(&dir));
        if !ajustes.encendido {
            continue;
        }
        let Some(entry) = entradas.get(id) else {
            continue;
        };
        if let Some(previa) = datos.get("excepcion").filter(|e| !e.is_null()) {
            if campo(previa, "commit") != campo(&datos, "commit") {
                let quitar: Vec<&str> = std::iter::once("excepcion").chain(MARCAS_AVISO).collect();
                datos = ctx.proyectar(&datos, json!({}), &quitar);
                avance = true;
                informe.aplicadas += 1;
                informe
                    .objetos
                    .push(ticket_de(entry, &datos, id).to_string());
            }
        }
        if let Some(espera) = datos
            .get("espera")
            .filter(|e| !e.is_null())
            .filter(|e| campo(e, "commit") != campo(&datos, "commit"))
            .cloned()
        {
            // ENCARGO-RESUELTO-AL-ENTREGAR: a `resume` wait that no longer
            // holds (the pedido moved) also retires its mailbox notice.
            if texto_lleno(&espera, "regla") == Some(crate::reacciones::RESUME)
                && texto_lleno(&espera, "tipo") == Some("sin-causa")
            {
                let id = texto_lleno(&datos, "id").unwrap_or("");
                let ticket = ticket_de(entry, &datos, id);
                let pm = pm_de(entry, &datos, ctx.po);
                let cuando = relay_core::fmt_cuando(ctx.ahora as i64);
                crate::reglas::resolver_encargo(ctx.inbox, pm, ticket, id, &cuando);
            }
            datos = ctx.proyectar(&datos, json!({}), &["espera"]);
            avance = true;
            informe.aplicadas += 1;
            informe
                .objetos
                .push(ticket_de(entry, &datos, id).to_string());
        }
        let vigente = datos.get("excepcion").cloned().unwrap_or(Value::Null);
        let mut pendiente_pm = texto_lleno(&vigente, "regla").is_some()
            && campo(&vigente, "commit") == campo(&datos, "commit");
        let reintento = pendiente_pm && vence_seguimiento(&datos, ctx.ahora, ajustes.tope_s);
        if reintento {
            pendiente_pm = false;
        }
        if pendiente_pm {
            continue;
        }
        for regla in reglas.iter_mut() {
            let nombre = regla.nombre();
            let espera = datos.get("espera").cloned().unwrap_or(Value::Null);
            if texto_lleno(&espera, "regla") == Some(nombre)
                && texto_lleno(&espera, "tipo").is_some()
                && campo(&espera, "commit") == campo(&datos, "commit")
                && num(&espera, "proximo").is_some_and(|p| ctx.ahora < p)
                && (!espera_de_pr(texto_lleno(&espera, "tipo"))
                    || viva(recibos, espera.get("de").unwrap_or(&Value::Null)))
            {
                continue;
            }
            let antes = datos.get("espera").cloned();
            let marca_regla = std::time::Instant::now();
            let resultado = regla.aplica(ctx, entry, &mut datos).and_then(|aplica| {
                if aplica {
                    regla.avanzar(ctx, entry, &mut datos).map(|()| true)
                } else {
                    Ok(false)
                }
            });
            *informe.ms_regla.entry(nombre.to_string()).or_default() +=
                ms_de(marca_regla.elapsed());
            match resultado {
                Ok(false) => {
                    if datos.get("espera").cloned() != antes {
                        avance = true;
                        informe.aplicadas += 1;
                        informe
                            .objetos
                            .push(ticket_de(entry, &datos, id).to_string());
                    }
                    continue;
                }
                Ok(true) => {
                    avance = true;
                    informe.aplicadas += 1;
                    informe
                        .objetos
                        .push(ticket_de(entry, &datos, id).to_string());
                    // It happened: drop the wait seen before the rule, never the
                    // one the rule itself just wrote (`resume`).
                    if antes.as_ref().is_some_and(|e| !e.is_null())
                        && datos.get("espera").cloned() == antes
                    {
                        datos = ctx.proyectar(&datos, json!({}), &["espera"]);
                    }
                    if reintento {
                        let quitar: Vec<&str> =
                            std::iter::once("excepcion").chain(MARCAS_AVISO).collect();
                        datos = ctx.proyectar(&datos, json!({}), &quitar);
                    }
                }
                Err(Falla::Espera { tipo, de, motivo }) => {
                    if reintento {
                        let quitar: Vec<&str> =
                            std::iter::once("excepcion").chain(MARCAS_AVISO).collect();
                        datos = ctx.proyectar(&datos, json!({}), &quitar);
                    }
                    aplazar(ctx, entry, &mut datos, id, nombre, (&tipo, &de, &motivo));
                    avance = true;
                    // A normal wait, counted apart: never a failure.
                    informe.esperas += 1;
                    informe
                        .objetos
                        .push(ticket_de(entry, &datos, id).to_string());
                }
                Err(Falla::Error(motivo)) => {
                    informe.fallidas += 1;
                    informe.fallos.push(format!("{nombre} {id}: {motivo}"));
                    informe
                        .objetos
                        .push(ticket_de(entry, &datos, id).to_string());
                    excepcion(ctx, entry, &mut datos, id, nombre, &motivo);
                    if reintento {
                        seguimiento(ctx, entry, &mut datos, id, ajustes.tope_s);
                    }
                    avance = true;
                }
            }
            break;
        }
    }
    informe.avance = avance;
    informe
}

#[cfg(test)]
mod tests {
    //! RECIBO-STUB-GATE: a `delivered` receipt without `project` gets one
    //! PO commitment, never a mute skip; later ticks stay silent.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Efe {
        recibo: Value,
        avisos: Vec<(String, String)>,
    }

    impl Efectos for Efe {
        fn proyectar(
            &mut self,
            datos: &Value,
            campos: Value,
            quitar: &[&str],
        ) -> Result<Value, String> {
            let mut d = datos.clone();
            for (k, v) in campos.as_object().unwrap() {
                d[k] = v.clone();
            }
            for k in quitar {
                d.as_object_mut().unwrap().remove(*k);
            }
            self.recibo = d.clone();
            Ok(d)
        }

        fn avisar(&mut self, buzon: &str, _ticket: &str, _hecho: Option<&str>, texto: &str) {
            self.avisos.push((buzon.to_string(), texto.to_string()));
        }

        fn estado(&mut self, _ticket: &str, _texto: &str) {}
    }

    #[test]
    fn delivered_sin_project_avisa_una_vez_al_po() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
        let id = "T-9--PM-x--001";
        let mut efe = Efe {
            recibo: json!({"id": id, "ticket": "T-9", "status": "delivered",
                           "commit": "abc123"}),
            ..Efe::default()
        };
        let entradas: BTreeMap<String, Value> = BTreeMap::new();
        for _ in 0..2 {
            let recibos = vec![(id.to_string(), efe.recibo.clone())];
            let mut reglas: [&mut dyn Regla; 0] = [];
            let mut ctx = Contexto {
                inbox: &inbox,
                ahora: 1_700_000_100.0,
                po: "po",
                efectos: &mut efe,
            };
            let cambio = pasar(
                &mut ctx,
                &recibos,
                &entradas,
                &|_| Proyecto {
                    encendido: true,
                    tope_s: 900.0,
                },
                &mut reglas,
            )
            .avance;
            assert!(cambio || !efe.avisos.is_empty());
        }
        assert_eq!(
            efe.avisos.len(),
            1,
            "exactly one PO notice: {:?}",
            efe.avisos
        );
        assert_eq!(efe.avisos[0].0, "po");
        assert!(
            efe.avisos[0].1.contains(id),
            "the notice names the receipt: {}",
            efe.avisos[0].1
        );
        let comando = format!(
            "relay dev_worktree descartar {} --pedido {id} --causa <causa>",
            inbox.display()
        );
        assert!(
            efe.avisos[0].1.contains(&comando),
            "the notice names the exact discard command: {}",
            efe.avisos[0].1
        );
        assert!(
            efe.recibo.get(MARCA_SIN_PROJECT).is_some(),
            "the receipt carries the one-time mark: {}",
            efe.recibo
        );
        // The commitment is open for the PO on the ticket object.
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let abierto = relay_log::compromiso::abierta_en(&base, "po", "ticket:T-9")
            .unwrap()
            .expect("the PO commitment stays open");
        assert_eq!(abierto.para, "po");
    }

    #[test]
    fn sin_project_no_delivered_no_avisa() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
        let id = "T-10--PM-x--001";
        let mut efe = Efe {
            recibo: json!({"id": id, "ticket": "T-10", "status": "lanzado"}),
            ..Efe::default()
        };
        let entradas: BTreeMap<String, Value> = BTreeMap::new();
        let recibos = vec![(id.to_string(), efe.recibo.clone())];
        let mut reglas: [&mut dyn Regla; 0] = [];
        let mut ctx = Contexto {
            inbox: &inbox,
            ahora: 1_700_000_100.0,
            po: "po",
            efectos: &mut efe,
        };
        pasar(
            &mut ctx,
            &recibos,
            &entradas,
            &|_| Proyecto {
                encendido: true,
                tope_s: 900.0,
            },
            &mut reglas,
        );
        assert!(efe.avisos.is_empty(), "only delivered orphans are noticed");
    }

    /// A scripted rule for the pass account (PASADA-CUENTA-REAL).
    #[derive(Clone, Copy)]
    enum ModoRegla {
        NoAplica,
        Aplica,
        Espera,
        Falla,
    }

    struct ReglaGuion {
        nombre: &'static str,
        modo: ModoRegla,
    }

    impl Regla for ReglaGuion {
        fn nombre(&self) -> &'static str {
            self.nombre
        }

        fn aplica(
            &mut self,
            _ctx: &mut Contexto,
            _entry: &Value,
            _datos: &mut Value,
        ) -> Result<bool, Falla> {
            Ok(!matches!(self.modo, ModoRegla::NoAplica))
        }

        fn avanzar(
            &mut self,
            _ctx: &mut Contexto,
            _entry: &Value,
            _datos: &mut Value,
        ) -> Result<(), Falla> {
            match self.modo {
                ModoRegla::Aplica | ModoRegla::NoAplica => Ok(()),
                ModoRegla::Espera => Err(Falla::Espera {
                    tipo: "merge".into(),
                    de: Value::Null,
                    motivo: "sha not on main yet".into(),
                }),
                ModoRegla::Falla => Err(Falla::Error("rojo de prueba".into())),
            }
        }
    }

    /// One delivered receipt over one scripted rule: the pass account.
    fn informe_de(modo: ModoRegla) -> InformePasada {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
        let id = "T-1--PM-x--001";
        let mut efe = Efe::default();
        let datos = json!({"id": id, "ticket": "T-1", "status": "delivered",
                           "project": "/repo", "commit": "abc123"});
        let recibos = vec![(id.to_string(), datos)];
        let entradas: BTreeMap<String, Value> = BTreeMap::from([(
            id.to_string(),
            json!({"id": id, "ticket": "T-1", "pm": "PM-x"}),
        )]);
        let mut regla = ReglaGuion {
            nombre: "guion-x",
            modo,
        };
        let mut reglas: [&mut dyn Regla; 1] = [&mut regla];
        let mut ctx = Contexto {
            inbox: &inbox,
            ahora: 1_700_000_100.0,
            po: "po",
            efectos: &mut efe,
        };
        pasar(
            &mut ctx,
            &recibos,
            &entradas,
            &|_| Proyecto {
                encendido: true,
                tope_s: 900.0,
            },
            &mut reglas,
        )
    }

    #[test]
    fn a_failed_rule_sums_a_failure_and_names_rule_and_receipt() {
        let informe = informe_de(ModoRegla::Falla);
        assert_eq!(informe.fallidas, 1, "{informe:?}");
        assert_eq!(informe.aplicadas, 0, "{informe:?}");
        assert_eq!(informe.esperas, 0, "{informe:?}");
        assert_eq!(informe.fallos.len(), 1, "{informe:?}");
        assert!(
            informe.fallos[0].contains("guion-x") && informe.fallos[0].contains("T-1--PM-x--001"),
            "the failure line names rule and receipt: {}",
            informe.fallos[0]
        );
        assert_eq!(informe.objetos, vec!["T-1".to_string()], "{informe:?}");
        assert!(informe.ms_regla.contains_key("guion-x"), "{informe:?}");
    }

    #[test]
    fn a_normal_wait_is_counted_apart_not_as_failure() {
        let informe = informe_de(ModoRegla::Espera);
        assert_eq!(informe.esperas, 1, "{informe:?}");
        assert_eq!(informe.fallidas, 0, "{informe:?}");
        assert_eq!(informe.aplicadas, 0, "{informe:?}");
        assert!(informe.fallos.is_empty(), "{informe:?}");
        assert_eq!(informe.objetos, vec!["T-1".to_string()], "{informe:?}");
    }

    #[test]
    fn an_applied_rule_counts_applied() {
        let informe = informe_de(ModoRegla::Aplica);
        assert_eq!(informe.aplicadas, 1, "{informe:?}");
        assert_eq!(informe.fallidas, 0, "{informe:?}");
        assert_eq!(informe.esperas, 0, "{informe:?}");
        assert!(informe.avance, "{informe:?}");
    }

    #[test]
    fn a_pass_without_effects_counts_zero() {
        let informe = informe_de(ModoRegla::NoAplica);
        assert_eq!(informe.aplicadas, 0, "{informe:?}");
        assert_eq!(informe.fallidas, 0, "{informe:?}");
        assert_eq!(informe.esperas, 0, "{informe:?}");
        assert!(!informe.avance, "{informe:?}");
        assert!(informe.objetos.is_empty(), "{informe:?}");
    }
}
