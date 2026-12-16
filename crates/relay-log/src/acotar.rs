//! Event size cap (EVENTOS-SIN-COPIAS): no `eventos.datos` payload may
//! exceed [`TOPE_EVENTO`] bytes. Heavy detail lives in files (gate logs under
//! `.sesiones/gate-logs/`) or in projections (the `recibos` table); the event
//! keeps the verdict and a pointer.

use serde_json::{Map, Value};

/// Largest allowed `datos` payload, in bytes.
pub const TOPE_EVENTO: usize = 8 * 1024;

/// Longest string kept once a payload has to shrink.
const TEXTO_MAX: usize = 400;

/// Most elements kept of an array once a payload has to shrink.
const LISTA_MAX: usize = 20;

fn truncar(texto: &str) -> String {
    if texto.len() <= TEXTO_MAX {
        return texto.to_string();
    }
    let mut fin = TEXTO_MAX;
    while !texto.is_char_boundary(fin) {
        fin -= 1;
    }
    format!("{}…", &texto[..fin])
}

fn encoger(valor: &mut Value) {
    match valor {
        Value::String(s) => *s = truncar(s),
        Value::Array(lista) => {
            lista.truncate(LISTA_MAX);
            lista.iter_mut().for_each(encoger);
        }
        Value::Object(mapa) => mapa.values_mut().for_each(encoger),
        _ => {}
    }
}

/// Shrinks `valor` until its JSON text fits [`TOPE_EVENTO`]: strings and
/// lists are cut first; if the payload is still too big the heaviest
/// top-level keys are dropped. Small payloads are returned untouched.
pub fn acotar(valor: &mut Value) {
    if valor.to_string().len() <= TOPE_EVENTO {
        return;
    }
    encoger(valor);
    while valor.to_string().len() > TOPE_EVENTO {
        let Some(mapa) = valor.as_object_mut() else {
            *valor = Value::String(truncar(&valor.to_string()));
            return;
        };
        let Some(mayor) = mapa
            .iter()
            .max_by_key(|(_, v)| v.to_string().len())
            .map(|(k, _)| k.clone())
        else {
            return;
        };
        mapa.remove(&mayor);
    }
}

/// The keys of `actual` whose value differs from `anterior` (the previous
/// receipt of the same request): the delta stored by `recibo.escrito`.
#[must_use]
pub fn delta(anterior: &Value, actual: &Value) -> Value {
    let (Some(ant), Some(act)) = (anterior.as_object(), actual.as_object()) else {
        return actual.clone();
    };
    let cambios: Map<String, Value> = act
        .iter()
        .filter(|(k, v)| ant.get(*k) != Some(*v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Value::Object(cambios)
}
