//! Lectura de las fuentes de sesión (RUST-21): firmas y libro del gate.
//!
//! Solo lee: ninguna línea se reescribe ni se normaliza. Una fila que no
//! mapea se devuelve para el informe; nunca se inventa un resultado.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use relay_core::evento::Evento;
use relay_core::ids::{ArbolId, Sha};
use serde_json::Value;

use crate::importar::{
    actor_de, fallo, instante_de, nuevo, pedido_de, sha_de, texto, Importada, SinMapear,
};
use crate::Error;

/// Una línea de un `.jsonl`, con su origen estable `ruta#línea`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linea {
    pub origen: String,
    pub numero: usize,
    pub fila: Value,
}

/// Lee un `.jsonl` sin modificarlo. Las líneas en blanco o ilegibles se
/// omiten (no son un resultado); las filas que no son objeto también.
pub fn lineas(ruta: &Path, nombre: &str) -> Result<Vec<Linea>, Error> {
    let texto = match fs::read_to_string(ruta) {
        Ok(texto) => texto,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(Error::Io {
                ruta: ruta.display().to_string(),
                motivo: e.to_string(),
            })
        }
    };
    let mut out = Vec::new();
    for (n, texto_linea) in texto.lines().enumerate() {
        if texto_linea.trim().is_empty() {
            continue;
        }
        let Ok(fila) = serde_json::from_str::<Value>(texto_linea) else {
            continue;
        };
        if !fila.is_object() {
            continue;
        }
        out.push(Linea {
            origen: format!("{nombre}#{}", n + 1),
            numero: n + 1,
            fila,
        });
    }
    Ok(out)
}

/// Campo numérico `pr` de una fila (o `None` si no es un entero positivo).
#[must_use]
pub fn pr(fila: &Value) -> Option<u64> {
    fila.get("pr").and_then(Value::as_u64).filter(|n| *n > 0)
}

/// Los 13 valores de `resultado` del libro, con traducción explícita:
/// verde (`ARevision`) o no verde (`Devuelto`). Cualquier valor nuevo va al
/// informe; `sin-resultados`, `sin-conteo` y `conteo-ambiguo` son motivos,
/// no resultados, y tampoco se adivinan.
#[must_use]
pub fn traducir_resultado(resultado: &str) -> Option<&'static str> {
    match resultado {
        "ok" | "ok-incremental" | "verde" | "cache" | "total" => Some("ARevision"),
        "rojo" | "tope" | "excepcion" | "vacia" | "carga" | "error" | "rechazo" | "reemplazado" => {
            Some("Devuelto")
        }
        _ => None,
    }
}

/// Una firma cuenta solo si la dio uno de los roles que Python acepta.
/// Python mira `pr` y `por`; el `sha` se usa para enriquecer el evento.
#[must_use]
pub fn firma_valida(fila: &Value) -> bool {
    fila.get("por")
        .and_then(Value::as_str)
        .is_some_and(|rol| rol == "po" || rol == "tecnica")
}

/// Firma y gate: dos fuentes `.jsonl` con `origen = ruta#línea`.
pub(crate) fn anadir_sesiones(
    plan: &mut crate::importar::Plan,
    firmas: &[Linea],
    gates: &[Linea],
    por_pr: &BTreeMap<u64, (String, Value)>,
) -> Result<(), Error> {
    for linea in firmas {
        let Some(pr) = pr(&linea.fila) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "firma sin pr".to_string(),
            });
            continue;
        };
        if !firma_valida(&linea.fila) {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "firma de rol no aceptado".to_string(),
            });
            continue;
        }
        let Some((id, recibo)) = por_pr.get(&pr) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: format!("pr {pr} sin recibo"),
            });
            continue;
        };
        let Some(sha) = texto(&linea.fila, "sha").and_then(|s| Sha::nuevo(s.to_string()).ok())
        else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "firma sin sha válido".to_string(),
            });
            continue;
        };
        let evento = Evento::Firmada {
            pedido: pedido_de(recibo, &linea.origen)?,
            head: sha,
            actor: actor_de(&linea.fila)?,
            en: instante_de(&linea.fila)?,
        };
        plan.lineas.push(Importada {
            origen: linea.origen.clone(),
            pedido: id.clone(),
            evento,
        });
        plan.informe.lineas += 1;
    }

    for linea in gates {
        let Some(pr) = pr(&linea.fila) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "gate sin pr".to_string(),
            });
            continue;
        };
        let Some(resultado) = texto(&linea.fila, "resultado") else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "gate sin resultado".to_string(),
            });
            continue;
        };
        let Some(tipo) = traducir_resultado(resultado) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: format!("resultado sin mapear: {resultado}"),
            });
            continue;
        };
        let Some((id, recibo)) = por_pr.get(&pr) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: format!("pr {pr} sin recibo"),
            });
            continue;
        };
        let pedido = pedido_de(recibo, &linea.origen)?;
        let actor = actor_de(&linea.fila)?;
        let en = instante_de(&linea.fila)?;
        let evento = match tipo {
            "ARevision" => Evento::ARevision {
                pedido,
                arbol: {
                    let sha = sha_de(&linea.fila, &["sha", "head"])
                        .ok_or_else(|| fallo(&linea.origen, "gate sin sha"))?;
                    nuevo(&linea.origen, sha.as_str(), ArbolId::nuevo)?
                },
                actor,
                en,
            },
            _ => Evento::Devuelto {
                pedido,
                motivo: format!("gate {resultado}"),
                actor,
                en,
            },
        };
        plan.lineas.push(Importada {
            origen: linea.origen.clone(),
            pedido: id.clone(),
            evento,
        });
        plan.informe.lineas += 1;
    }

    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn resultados_y_firmas() {
        assert_eq!(traducir_resultado("ok"), Some("ARevision"));
        assert_eq!(traducir_resultado("rojo"), Some("Devuelto"));
        assert_eq!(traducir_resultado("cache"), Some("ARevision"));
        assert_eq!(traducir_resultado("vacia"), Some("Devuelto"));
        assert_eq!(traducir_resultado("sin-resultados"), None);
        let fila = serde_json::json!({"pr": 9, "sha": "abc1234", "por": "po"});
        assert!(firma_valida(&fila));
        assert_eq!(pr(&fila), Some(9));
    }
}
