//! Muestreo nativo de tokens de PO/PM (TOKENS-MUESTREO-NATIVO).
//!
//! Porta el bucle de `wakeup/token_samples.py` (borrado): por cada sesión
//! PO/PM del registro lee los totales por el puerto del harness, diferencia
//! contra la muestra anterior con [`diferencia`] y devuelve las filas con el
//! mismo formato que el Python (`.sesiones/tokens.jsonl`). El relevo sobre
//! el tope va en el mismo paso, por el puerto ([`Puerto::relevar`]): este
//! módulo no nombra harnesses, todo lo específico llega inyectado.
//!
//! Solo cálculo puro y el [`Puerto`]: estado, archivos y relojes los pone
//! quien llama (`relay despertar` en cada pasada).

use super::formato::{entero, iso_con_offset, offset_minutos};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const CLAVES: [&str; 3] = ["entrada", "cache", "salida"];

/// Intervalo entre muestras de una sesión (paridad con el Python borrado y
/// con `wakeup_config::TOKENS_MUESTREO_CADA_S`: la paridad la fija su test).
pub const MUESTRA_CADA_S: f64 = 600.0;

/// `tokens-dif`: diferencia y hueco para una sesión.
///
/// Entrada: `{anterior: {ts, totales} | null, totales: {...} | null,
/// ts: f64, intervalo: f64, ahora_iso: str}`.
/// Salida: `{dif: {...} | null, hueco: bool, desde: str | null,
/// hasta: str | null, escribir: bool}`: `escribir` dice si la sesión deja
/// fila (la primera muestra con dato es solo línea base; el CIEGO ya
/// informado no se repite).
pub(crate) fn diferencia(p: &Value) -> Value {
    let ts = p.get("ts").and_then(Value::as_f64).unwrap_or(0.0);
    let intervalo = p.get("intervalo").and_then(Value::as_f64).unwrap_or(0.0);
    let ahora_iso = p.get("ahora_iso").and_then(Value::as_str).unwrap_or("");
    let totales = p.get("totales").unwrap_or(&Value::Null);
    let anterior = p.get("anterior").unwrap_or(&Value::Null);
    let base = anterior.get("totales").unwrap_or(&Value::Null);
    let totales_ok = CLAVES.iter().all(|c| entero(&totales[c]).is_some());
    let base_ok = base.is_object() && CLAVES.iter().all(|c| entero(&base[c]).is_some());
    let dif = if totales_ok && base_ok {
        let d: Vec<(String, i64)> = CLAVES
            .iter()
            .map(|c| {
                (
                    c.to_string(),
                    totales[c].as_i64().unwrap_or(0) - base[c].as_i64().unwrap_or(0),
                )
            })
            .collect();
        if d.iter().all(|(_, v)| *v >= 0) {
            let mut m = serde_json::Map::new();
            for (k, v) in d {
                m.insert(k, json!(v));
            }
            Value::Object(m)
        } else {
            Value::Null
        }
    } else {
        Value::Null
    };
    // El salto mira nulidad como el Python viejo (`anterior is None and
    // totales is not None`; `totales is None and base is None and anterior
    // is not None`): la validez de enteros solo decide `dif`.
    let primera_con_dato = anterior.is_null() && !totales.is_null();
    let ciego_repetido = !anterior.is_null() && totales.is_null() && base.is_null();
    let escribir = !(primera_con_dato || ciego_repetido);
    let prev_ts = anterior.get("ts").and_then(Value::as_f64);
    let hueco = prev_ts.is_some_and(|t| ts - t > 2.0 * intervalo);
    let off = offset_minutos(ahora_iso);
    let (desde, hasta) = if hueco {
        (
            Value::from(iso_con_offset(prev_ts.unwrap_or(0.0), off)),
            Value::from(iso_con_offset(ts, off)),
        )
    } else {
        (Value::Null, Value::Null)
    };
    json!({"dif": dif, "hueco": hueco, "desde": desde, "hasta": hasta, "escribir": escribir})
}

/// Totales de una sesión para el muestreo (las tres claves del panel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totales {
    /// Tokens de entrada acumulados.
    pub entrada: i64,
    /// Tokens de caché acumulados (los que disparan el relevo).
    pub cache: i64,
    /// Tokens de salida acumulados.
    pub salida: i64,
}

/// Una sesión PO/PM del registro para una pasada del muestreo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sesion {
    /// Buzón (`PO` o `PM-<línea>`).
    pub buzon: String,
    /// Id de la sesión registrada.
    pub sid: String,
    /// Nombre del harness (dato: el núcleo no lo interpreta).
    pub harness: String,
    /// Modelo de la tarjeta del registro, si declara uno.
    pub modelo: Option<String>,
}

/// Ficha mínima del buzón para decidir el relevo sobre el tope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ficha {
    /// El buzón tiene sesión gestionada (PO, PM o rol técnico propio).
    pub gestionada: bool,
    /// El buzón es PM (el PO nunca releva).
    pub es_pm: bool,
}

/// One store message with its token trio (TOKENS-FUENTE-UNICA): every panel
/// window filters these same rows by time, so 1h, today, month and previous
/// month can never disagree. Rows without a complete integer trio never
/// leave the harness reader (never zero, never estimated).
#[derive(Debug, Clone, PartialEq)]
pub struct FilaMensaje {
    /// Row id for dedupe across incremental refreshes.
    pub id: String,
    /// Epoch seconds of the message.
    pub ts: f64,
    /// Owning session id.
    pub sesion: String,
    /// Model of this message (`None` only when the store names none).
    pub modelo: Option<String>,
    /// Input, cache-read and output tokens of this message only.
    pub entrada: i64,
    pub cache: i64,
    pub salida: i64,
}

/// Per-session turn summary for measure 8 (TURNOS-AGRUPADOS): how many
/// assistant turns the harness store holds for one session, the context of
/// the first and the last turn, and the total tool calls across turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumenTurnos {
    /// Assistant turns in the store (`0` when none names this session).
    pub turnos: usize,
    /// Context of the first turn (`None` when the store names none).
    pub contexto_inicial: Option<i64>,
    /// Context of the last turn (`None` when the store names none).
    pub contexto_final: Option<i64>,
    /// Tool calls across every turn.
    pub llamadas: usize,
}

/// Puerto del harness para el muestreo: totales y relevo llegan inyectados;
/// el núcleo no nombra harnesses ni abre bases ni lanza procesos.
pub trait Puerto {
    /// Totales actuales de `sid` (`None` = sin dato: fila ciega una vez).
    fn totales(&self, sid: &str) -> Option<Totales>;
    /// Pide el relevo de `sid` sobre el tope; `true` si salió.
    fn relevar(&mut self, buzon: &str, sid: &str, cache: i64) -> bool;
    /// Message rows of `sid` at or after `desde_s` (`None` reads all): one
    /// row per message with its model and trio. The default answers none,
    /// so ports without a message store keep compiling and read blind.
    fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
        let _ = (sid, desde_s);
        Vec::new()
    }

    /// `(input, cache, output)` of `sid` inside `[desde_s, hasta_s]` for one
    /// window (m4 reads per-session totals, never the rows). `None` without
    /// a single window row (blind, never zero). The default sums
    /// [`Self::mensajes`], so fake ports keep their numbers; store-backed
    /// ports answer from their totals instead of re-reading the rows.
    fn totales_ventana(&self, sid: &str, desde_s: f64, hasta_s: f64) -> Option<(i64, i64, i64)> {
        let mut trio = (0i64, 0i64, 0i64);
        let mut filas = 0u32;
        for m in self.mensajes(sid, Some(desde_s)) {
            if m.ts > hasta_s {
                continue;
            }
            trio.0 += m.entrada;
            trio.1 += m.cache;
            trio.2 += m.salida;
            filas += 1;
        }
        (filas > 0).then_some(trio)
    }

    /// Distinct model names of `sid` inside `[desde_s, hasta_s]` for one
    /// window (m4 names tariff-less models, never anonymous blind counts).
    /// Empty without a single named window row (model-less rows name
    /// nothing). The default reads the bounded window rows, so fake ports
    /// keep their names; store-backed ports answer with one `DISTINCT`
    /// aggregate instead of the rows.
    fn modelos_ventana(&self, sid: &str, desde_s: f64, hasta_s: f64) -> Vec<String> {
        let mut vistos = BTreeSet::new();
        for m in self.mensajes(sid, Some(desde_s)) {
            if m.ts > hasta_s {
                continue;
            }
            if let Some(modelo) = m.modelo.as_deref() {
                if !modelo.is_empty() {
                    vistos.insert(modelo.to_string());
                }
            }
        }
        vistos.into_iter().collect()
    }

    /// Turn summary of `sid` for measure 8 (TURNOS-AGRUPADOS): turns and
    /// their first/last context straight from the harness store. `None`
    /// without a single turn row (blind, never zero). The default answers
    /// none, so ports without turn detail keep compiling and read blind.
    fn resumen_turnos(&self, _sid: &str) -> Option<ResumenTurnos> {
        None
    }

    /// `(input, cache, output)` of `sid` inside `[desde_s, hasta_s]` for one
    /// window, grouped by model (`None` when the store named none). The
    /// default groups [`Self::mensajes`], so fake ports keep their numbers;
    /// store-backed ports answer from their totals instead of re-reading the
    /// rows. Empty without a single window row (blind, never zero). The
    /// groups partition the same rows [`Self::totales_ventana`] sums, so
    /// adding them up answers the same total.
    fn ventana_por_modelo(
        &self,
        sid: &str,
        desde_s: f64,
        hasta_s: f64,
    ) -> Vec<(Option<String>, (i64, i64, i64))> {
        let mut grupos: std::collections::BTreeMap<Option<String>, (i64, i64, i64)> =
            std::collections::BTreeMap::new();
        for m in self.mensajes(sid, Some(desde_s)) {
            if m.ts > hasta_s {
                continue;
            }
            let b = grupos.entry(m.modelo.clone()).or_default();
            b.0 += m.entrada;
            b.1 += m.cache;
            b.2 += m.salida;
        }
        grupos.into_iter().collect()
    }
}

/// Contexto de una pasada del muestreador.
#[derive(Debug, Clone, PartialEq)]
pub struct Contexto {
    /// Ahora en segundos epoch (sello del estado).
    pub ts: f64,
    /// Ahora en ISO con segundos (`ts` de cada fila).
    pub ahora_iso: String,
    /// Segundos mínimos entre muestras de una sesión.
    pub intervalo: f64,
    /// Tope de caché que dispara el relevo (`[topes].pm_rotar_tokens`).
    pub tope: f64,
    /// Buzón del rol PO (las filas de los demás son `pm`).
    pub po: String,
}

/// `ahora_iso` del muestreo en UTC (`+00:00`): el workspace no tiene reloj
/// local y el hueco se calcula con el mismo desplazamiento que se escribe,
/// así que la ventana no depende de la zona.
#[must_use]
pub fn ahora_iso_utc(ts: f64) -> String {
    iso_con_offset(ts, 0)
}

/// Una pasada del muestreador: por cada sesión con muestra vencida lee los
/// totales por el puerto, diferencia con [`diferencia`], actualiza `estado`
/// (`{sid: {ts, totales}}`, el formato del Python) y devuelve las filas
/// nuevas con el mismo formato de `.sesiones/tokens.jsonl`.
///
/// El relevo sobre el tope va en el mismo paso: caché sobre el tope en un
/// buzón gestionado que sea PM (nunca el PO) marca `rotar` y pide el relevo
/// una vez por el puerto. Best-effort: el resultado del relevo no cambia
/// la fila. `sesiones` llega ordenada por buzón (el registro ya ordena).
pub fn pasada<P: Puerto>(
    sesiones: &[Sesion],
    fichas: &BTreeMap<String, Ficha>,
    estado: &mut serde_json::Map<String, Value>,
    ctx: &Contexto,
    puerto: &mut P,
) -> (Vec<Value>, bool) {
    let mut filas: Vec<Value> = Vec::new();
    let mut toco_estado = false;
    for s in sesiones {
        let anterior = estado.get(&s.sid).cloned().unwrap_or(Value::Null);
        let previo = anterior.get("ts").and_then(Value::as_f64).unwrap_or(0.0);
        if ctx.ts - previo < ctx.intervalo {
            continue;
        }
        let leidos = puerto.totales(&s.sid);
        let totales = leidos.map_or(
            Value::Null,
            |t| json!({"entrada": t.entrada, "cache": t.cache, "salida": t.salida}),
        );
        let calc = diferencia(&json!({
            "anterior": anterior, "totales": totales,
            "ts": ctx.ts, "intervalo": ctx.intervalo,
            "ahora_iso": ctx.ahora_iso,
        }));
        estado.insert(s.sid.clone(), json!({"ts": ctx.ts, "totales": totales}));
        toco_estado = true;
        if !calc
            .get("escribir")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let mut fila = serde_json::Map::new();
        fila.insert("ts".to_string(), Value::from(ctx.ahora_iso.clone()));
        fila.insert(
            "rol".to_string(),
            Value::from(if s.buzon == ctx.po { "po" } else { "pm" }.to_string()),
        );
        fila.insert("buzon".to_string(), Value::from(s.buzon.clone()));
        fila.insert("harness".to_string(), Value::from(s.harness.clone()));
        fila.insert(
            "modelo".to_string(),
            s.modelo.clone().map_or(Value::Null, Value::from),
        );
        fila.insert("sesion".to_string(), Value::from(s.sid.clone()));
        fila.insert(
            "tokens".to_string(),
            calc.get("dif").cloned().unwrap_or(Value::Null),
        );
        fila.insert("totales".to_string(), totales);
        if let Some(t) = leidos {
            let releva = (t.cache as f64) > ctx.tope
                && s.buzon != ctx.po
                && fichas
                    .get(&s.buzon)
                    .is_some_and(|f| f.gestionada && f.es_pm);
            if releva {
                fila.insert("rotar".to_string(), Value::Bool(true));
                if let Some(Value::Object(previa)) = estado.get_mut(&s.sid) {
                    previa.insert("rotar".to_string(), json!(t.cache));
                }
                puerto.relevar(&s.buzon, &s.sid, t.cache);
            }
        }
        if calc.get("hueco").and_then(Value::as_bool).unwrap_or(false) {
            fila.insert("hueco".to_string(), Value::Bool(true));
            fila.insert(
                "desde".to_string(),
                calc.get("desde").cloned().unwrap_or(Value::Null),
            );
            fila.insert(
                "hasta".to_string(),
                calc.get("hasta").cloned().unwrap_or(Value::Null),
            );
        }
        filas.push(Value::Object(fila));
    }
    (filas, toco_estado)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::path::PathBuf;

    fn lee(nombre: &str) -> String {
        let ruta = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("observar")
            .join(nombre);
        std::fs::read_to_string(ruta).expect("fixture")
    }

    #[test]
    fn tokens_casos_reproducen_al_python() {
        let casos: Value = serde_json::from_str(&lee("tokens-casos.json")).expect("casos");
        for caso in casos.as_array().expect("casos") {
            let sal = diferencia(&caso["payload"]);
            assert_eq!(sal["dif"], caso["esperado"]["dif"], "{}", caso["nombre"]);
            assert_eq!(
                sal["hueco"], caso["esperado"]["hueco"],
                "{}",
                caso["nombre"]
            );
            assert_eq!(
                sal["desde"], caso["esperado"]["desde"],
                "{}",
                caso["nombre"]
            );
            assert_eq!(
                sal["hasta"], caso["esperado"]["hasta"],
                "{}",
                caso["nombre"]
            );
            assert_eq!(
                sal["escribir"], caso["esperado"]["escribir"],
                "{}",
                caso["nombre"]
            );
        }
    }

    #[test]
    fn tokens_primera_muestra_es_solo_linea_base() {
        let sal = diferencia(&json!({
            "op": "tokens-dif", "anterior": null,
            "totales": {"entrada": 1, "cache": 2, "salida": 3},
            "ts": 1700000000.0, "intervalo": 600.0,
            "ahora_iso": "2026-11-30T11:10:00-03:00",
        }));
        assert_eq!(sal["escribir"], Value::Bool(false));
        assert_eq!(sal["hueco"], Value::Bool(false));
    }

    #[test]
    fn tokens_ciego_repetido_no_escribe() {
        let sal = diferencia(&json!({
            "op": "tokens-dif",
            "anterior": {"ts": 1699999000.0, "totales": null},
            "totales": null,
            "ts": 1700000000.0, "intervalo": 600.0,
            "ahora_iso": "2026-11-30T11:10:00-03:00",
        }));
        assert_eq!(sal["escribir"], Value::Bool(false));
    }

    #[test]
    fn tokens_dif_negativa_se_anula() {
        let sal = diferencia(&json!({
            "op": "tokens-dif",
            "anterior": {"ts": 1699999000.0, "totales": {"entrada": 5, "cache": 5, "salida": 5}},
            "totales": {"entrada": 6, "cache": 1, "salida": 6},
            "ts": 1700000000.0, "intervalo": 600.0,
            "ahora_iso": "2026-11-30T11:10:00-03:00",
        }));
        assert!(sal["dif"].is_null());
        assert_eq!(sal["escribir"], Value::Bool(true));
    }
}
