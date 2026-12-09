//! REGISTRO-TRAS-MERGE B/C: la reparación del registro vive en el binario.
//!
//! Puerto de `wake.reparar_registro`: una sesión que el buzón ya acredita
//! (`.pm-sessions.json`, el recibo de su pedido o su propia fila viva para
//! ese buzón) vuelve a quedar vigente con el hash actual, sin re-registrarse
//! a mano. Las muertas o archivadas no: el llamador solo pasa filas vivas, y
//! lo no acreditado nunca se toca (fail-closed). La decisión vive aquí; el
//! efecto (reescribir filas) queda en quien llama.

#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// Rol canónico: un solo rol por capitalización (`PO` y `po` son el mismo).
fn rol_normalizado(rol: &Value) -> String {
    rol.as_str().unwrap_or("").trim().to_lowercase()
}

fn texto(valor: &Value, clave: &str) -> Option<String> {
    valor.get(clave).and_then(Value::as_str).map(str::to_string)
}

/// ¿El registro acredita `sesion` para `buzon` en `harness`?
///
/// Puerto de `sessions.sesion`: plano o sin harness vale el propio.
fn acredita_registro(
    registro: &Value,
    buzon: &str,
    sesion: &str,
    harness: &str,
    propio: &str,
) -> bool {
    let entrada = match registro.get(buzon) {
        Some(e) => e,
        None => return false,
    };
    if let Some(id) = entrada.as_str() {
        return harness == propio && id == sesion && !id.is_empty();
    }
    let mapa = match entrada.as_object() {
        Some(m) => m,
        None => return false,
    };
    if mapa
        .get("creating")
        .is_some_and(|c| !c.is_null() && c.as_bool().unwrap_or(true))
    {
        return false;
    }
    let helegado = mapa
        .get("harness")
        .and_then(Value::as_str)
        .unwrap_or(propio);
    if helegado != harness {
        return false;
    }
    mapa.get("id").and_then(Value::as_str) == Some(sesion)
}

/// ¿Alguna fila viva es la propia sesión ya registrada para `buzon`?
///
/// Re-alta por buzón ya acreditado (FLUJO-REREGISTRO-HASH): el llamador ya
/// sacó muertas y archivadas, así que una fila viva con la misma sesión es
/// la sesión conocida con hash viejo y se re-emite sola con el actual. Casa
/// en plano (`PM-auditoría` vale por `PM-auditoria`); la fila sin buzón
/// (dev) solo casa con candidata sin buzón. Sin fila del mismo buzón no hay
/// re-alta (fail-closed).
fn acredita_fila(filas: &[Value], buzon: &str, sesion: &str) -> bool {
    let plano = relay_avisos::identidad::plain(buzon);
    filas.iter().any(|fila| {
        if texto(fila, "sesion").as_deref() != Some(sesion) {
            return false;
        }
        let fila_plano = texto(fila, "buzon")
            .map(|b| relay_avisos::identidad::plain(&b))
            .unwrap_or_default();
        fila_plano == plano
    })
}

/// Una reparación: reescribir la fila de (`sesion`, `rol`) con el hash actual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reparacion {
    pub sesion: String,
    pub rol: String,
    pub buzon: Option<String>,
}

/// Decide qué filas reescribir para UNA sesión candidata.
///
/// `filas` son sus filas vivas (el llamador ya sacó muertas y archivadas);
/// `declarados` los roles del buzón para el alta sin filas (regla del wake:
/// `declarados or ["pm"]`). Sin acreditación, nada. Acredita el registro, el
/// recibo del pedido o la propia fila viva del mismo buzón (re-alta sola con
/// el hash actual tras un cambio de hash).
#[allow(clippy::too_many_arguments)]
pub fn reparar_una(
    sesion: &str,
    buzon: &str,
    harness: &str,
    propio: &str,
    actual: &str,
    registro: &Value,
    recibos: &[String],
    filas: &[Value],
    declarados: &[String],
) -> Vec<Reparacion> {
    if sesion.is_empty() || actual.is_empty() {
        return Vec::new();
    }
    let acreditada = acredita_registro(registro, buzon, sesion, harness, propio)
        || recibos.iter().any(|s| s == sesion)
        || acredita_fila(filas, buzon, sesion);
    if !acreditada {
        return Vec::new();
    }
    let mut viejos: Vec<String> = Vec::new();
    for fila in filas {
        if texto(fila, "sesion").as_deref() != Some(sesion) {
            continue;
        }
        if texto(fila, "hash").as_deref() == Some(actual) {
            continue;
        }
        let rol = rol_normalizado(fila.get("rol").unwrap_or(&Value::Null));
        if !rol.is_empty() && !viejos.contains(&rol) {
            viejos.push(rol);
        }
    }
    if viejos.is_empty() {
        if filas
            .iter()
            .any(|f| texto(f, "sesion").as_deref() == Some(sesion))
        {
            return Vec::new();
        }
        viejos = if declarados.is_empty() {
            vec!["pm".to_string()]
        } else {
            declarados.to_vec()
        };
    }
    viejos
        .into_iter()
        .map(|rol| Reparacion {
            sesion: sesion.to_string(),
            rol,
            buzon: (!buzon.is_empty()).then(|| buzon.to_string()),
        })
        .collect()
}

/// `registro.reparar`: decide sobre un lote de candidatas.
///
/// Carga: `hash` actual, `propio` (harness de la config), `registro`
/// (`.pm-sessions.json`), `recibos` (ids de sesión de los pedidos
/// lanzados), `filas` (filas de sesión vivas), `declarados`
/// (`{buzon: [roles]}` para el alta sin filas) y `candidatas`
/// (`[{sesion, buzon}]`; el harness se lee del propio registro).
/// Responde `{"reparar": [...]}`.
pub fn op_reparar(payload: &Value) -> Result<Value, String> {
    let actual = payload
        .get("hash")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let propio = payload
        .get("propio")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let registro = payload.get("registro").cloned().unwrap_or(Value::Null);
    let recibos: Vec<String> = payload
        .get("recibos")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    r.as_str()
                        .map(str::to_string)
                        .or_else(|| texto(r, "session"))
                })
                .collect()
        })
        .unwrap_or_default();
    let filas: Vec<Value> = payload
        .get("filas")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let candidatas = payload
        .get("candidatas")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut reparar = Vec::new();
    for candidata in &candidatas {
        let sesion = texto(candidata, "sesion").unwrap_or_default();
        let buzon = texto(candidata, "buzon").unwrap_or_default();
        let harness = registro
            .get(&buzon)
            .and_then(|e| e.get("harness"))
            .and_then(Value::as_str)
            .unwrap_or(&propio)
            .to_string();
        let declarados: Vec<String> = payload
            .get("declarados")
            .and_then(|d| d.get(&buzon))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|r| r.trim().to_lowercase())
                    .filter(|r| !r.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        reparar.extend(
            reparar_una(
                &sesion,
                &buzon,
                &harness,
                &propio,
                &actual,
                &registro,
                &recibos,
                &filas,
                &declarados,
            )
            .into_iter()
            .map(|r| json!({"sesion": r.sesion, "rol": r.rol, "buzon": r.buzon})),
        );
    }
    Ok(json!({"reparar": reparar}))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use serde_json::json;

    fn registro() -> Value {
        json!({"PM-rust": {"harness": "opencode", "id": "s1"}})
    }

    #[test]
    fn acreditada_con_hash_viejo_repara_sus_roles() {
        let filas = vec![json!({"sesion": "s1", "rol": "PM", "hash": "viejo", "buzon": "PM-rust"})];
        let r = reparar_una(
            "s1",
            "PM-rust",
            "opencode",
            "opencode",
            "nuevo",
            &registro(),
            &[],
            &filas,
            &[],
        );
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].rol, "pm");
        assert_eq!(r[0].buzon.as_deref(), Some("PM-rust"));
    }

    #[test]
    fn no_acreditada_no_se_toca() {
        let filas = vec![json!({"sesion": "s9", "rol": "pm", "hash": "viejo"})];
        let r = reparar_una(
            "s9",
            "PM-rust",
            "opencode",
            "opencode",
            "nuevo",
            &registro(),
            &[],
            &filas,
            &[],
        );
        assert!(r.is_empty(), "sin acreditación no hay reparación: {r:?}");
    }

    #[test]
    fn recibo_del_pedido_acredita_al_dev() {
        let filas = vec![json!({"sesion": "d7", "rol": "dev", "hash": "viejo"})];
        let r = reparar_una(
            "d7",
            "PM-rust",
            "opencode",
            "opencode",
            "nuevo",
            &Value::Null,
            &["d7".to_string()],
            &filas,
            &[],
        );
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].rol, "dev");
    }

    #[test]
    fn hash_vigente_no_repara() {
        let filas = vec![json!({"sesion": "s1", "rol": "pm", "hash": "nuevo"})];
        let r = reparar_una(
            "s1",
            "PM-rust",
            "opencode",
            "opencode",
            "nuevo",
            &registro(),
            &[],
            &filas,
            &[],
        );
        assert!(r.is_empty());
    }

    #[test]
    fn sin_filas_da_de_alta_con_el_rol_declarado() {
        let r = reparar_una(
            "s1",
            "PM-rust",
            "opencode",
            "opencode",
            "nuevo",
            &registro(),
            &[],
            &[],
            &["pm".to_string()],
        );
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].rol, "pm");
    }

    // FLUJO-REREGISTRO-HASH, criterio 1: fila viva del mismo buzón con hash
    // viejo se re-emite sola, sin registro ni recibo que la respalde.
    #[test]
    fn fila_viva_del_mismo_buzon_repara_sola() {
        let filas = vec![json!({"sesion": "s1", "rol": "PM", "hash": "viejo", "buzon": "PM-rust"})];
        let r = reparar_una(
            "s1",
            "PM-rust",
            "opencode",
            "opencode",
            "nuevo",
            &Value::Null,
            &[],
            &filas,
            &[],
        );
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].rol, "pm");
        assert_eq!(r[0].buzon.as_deref(), Some("PM-rust"));
    }

    // FLUJO-REREGISTRO-HASH, criterio 2: sesión sin fila previa para el
    // buzón y sin otro respaldo se rechaza igual que hoy (nada que reparar).
    #[test]
    fn sesion_nueva_sin_filas_no_se_da_de_alta() {
        let r = reparar_una(
            "nueva",
            "PM-rust",
            "opencode",
            "opencode",
            "nuevo",
            &Value::Null,
            &[],
            &[],
            &["pm".to_string()],
        );
        assert!(r.is_empty(), "sin acreditación no hay re-alta: {r:?}");
    }

    // FLUJO-REREGISTRO-HASH, criterio 3: la fila viva es solo del buzón que
    // la escribió; para otro buzón no acredita ni revive nada (fail-closed).
    // La archivada o muerta no llega aquí: el llamador solo pasa filas vivas.
    #[test]
    fn fila_de_otro_buzon_no_revive_para_este() {
        let filas = vec![json!({"sesion": "s1", "rol": "pm", "hash": "viejo", "buzon": "PM-otro"})];
        let r = reparar_una(
            "s1",
            "PM-rust",
            "opencode",
            "opencode",
            "nuevo",
            &Value::Null,
            &[],
            &filas,
            &[],
        );
        assert!(r.is_empty(), "otro buzón no revive: {r:?}");
    }
}
