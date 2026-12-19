#![allow(clippy::expect_used)]
//! `desde_legacy` total sobre una copia de `inbox/.lanzar/`.
//!
//! Un recibo por valor: los reales copiados tal cual y los que ya no aparecen
//! (`en_gate`, `verified`, `sin_entrega`, `registrado`, `firmado`,
//! `mergeado`) reconstruidos desde un recibo real con `sintetico-`.

use relay_core::{Desconocido, Estado, Evento, Pedido};
use std::collections::HashSet;
use std::path::PathBuf;

fn dir_fixtures() -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", "recibos"]
        .iter()
        .collect()
}

fn sufijo(nombre: &str, id: &str) -> String {
    if let Some(resto) = nombre.strip_prefix(id) {
        return resto.to_string();
    }
    for candidato in [
        ".json.discarded",
        ".json.blocked",
        ".json.claim",
        ".json",
        ".delivery",
        ".discarded",
        ".blocked",
        ".claim",
    ] {
        if nombre.ends_with(candidato) {
            return candidato.to_string();
        }
    }
    String::new()
}

fn esperado(status: &str) -> Option<Estado> {
    Some(match status {
        "pending" | "encolado" => Estado::Encolado,
        "bloqueado" | "blocked" => Estado::Detenido,
        "lanzado" | "launching" | "uncertain" => Estado::Trabajando,
        "en_gate" | "delivered" | "entregado" => Estado::Entregado,
        "verified" => Estado::EnRevision,
        "registrado" => Estado::PrAbierta {
            pr: None,
            head: None,
        },
        "firmado" => Estado::Approved { head: None },
        "integrado" | "mergeado" => Estado::Mergeado,
        "superseded" => Estado::Devuelto,
        "sin_entrega" | "excepcion" => Estado::Caido,
        "cerrado" | "closed" => Estado::Cerrado,
        "descartado" | "discarded" | "dropped" => Estado::Descartado,
        _ => return None,
    })
}

#[test]
fn cubre_todos_los_status_y_sufijos() {
    let dir = dir_fixtures();
    let mut vistos_status: HashSet<String> = HashSet::new();
    let mut vistos_sufijos: HashSet<String> = HashSet::new();
    let mut recibos = 0;
    for entrada in std::fs::read_dir(&dir).expect("existen fixtures") {
        let ruta = entrada.expect("entrada legible").path();
        let nombre = ruta
            .file_name()
            .expect("con nombre")
            .to_string_lossy()
            .into_owned();
        if nombre.starts_with("pedido-") || nombre.starts_with("evento-") {
            continue;
        }
        recibos += 1;
        let texto = std::fs::read_to_string(&ruta).expect("recibo legible");
        let valor: serde_json::Value = serde_json::from_str(&texto).expect("recibo JSON valido");
        let status = valor
            .get("status")
            .and_then(|s| s.as_str())
            .expect("recibo con status")
            .to_string();
        let id = valor
            .get("id")
            .and_then(|s| s.as_str())
            .unwrap_or_default()
            .to_string();
        let suf = sufijo(&nombre, &id);
        vistos_status.insert(status.clone());
        vistos_sufijos.insert(suf.clone());
        match esperado(&status) {
            // `.json.blocked` sobre un pedido en cola lo deja detenido.
            Some(mut estado) if suf.ends_with(".blocked") && estado == Estado::Encolado => {
                estado = Estado::Detenido;
                assert_eq!(Estado::desde_legacy(&status, &suf), Ok(estado), "{nombre}");
            }
            Some(_) if suf.ends_with(".discarded") => {
                assert_eq!(
                    Estado::desde_legacy(&status, &suf),
                    Ok(Estado::Descartado),
                    "{nombre}"
                );
            }
            Some(estado) => {
                assert_eq!(Estado::desde_legacy(&status, &suf), Ok(estado), "{nombre}");
            }
            None => {
                assert!(
                    matches!(
                        Estado::desde_legacy(&status, &suf),
                        Err(Desconocido::Status(_))
                    ),
                    "{nombre}: lo desconocido es error, no default"
                );
            }
        }
    }
    assert!(recibos >= 16, "un recibo por valor, hay {recibos}");
    for exigido in [
        "pending",
        "encolado",
        "bloqueado",
        "blocked",
        "lanzado",
        "launching",
        "uncertain",
        "en_gate",
        "delivered",
        "entregado",
        "verified",
        "registrado",
        "firmado",
        "integrado",
        "mergeado",
        "superseded",
        "sin_entrega",
        "excepcion",
        "cerrado",
        "closed",
        "descartado",
        "discarded",
        "dropped",
    ] {
        assert!(
            vistos_status.contains(exigido),
            "falta fixture de {exigido}"
        );
    }
    for exigido in [
        ".delivery",
        ".json",
        ".json.blocked",
        ".json.discarded",
        ".json.claim",
    ] {
        assert!(vistos_sufijos.contains(exigido), "falta sufijo {exigido}");
    }
}

#[test]
fn desconocido_da_error_y_no_default() {
    assert!(matches!(
        Estado::desde_legacy("inexistente", ".json.blocked"),
        Err(Desconocido::Status(_))
    ));
    assert!(matches!(
        Estado::desde_legacy("encolado", ".raro"),
        Err(Desconocido::Sufijo(_))
    ));
    assert!(matches!(
        Estado::desde_legacy("", ".delivery"),
        Err(Desconocido::Status(_))
    ));
}

#[test]
fn campo_desconocido_falla_al_leer() {
    let dir = dir_fixtures();
    let lee = |nombre: &str| std::fs::read_to_string(dir.join(nombre)).expect("fixture legible");
    let pedido: Pedido =
        serde_json::from_str(&lee("pedido-ejemplo.json")).expect("pedido valido lee");
    assert_eq!(pedido.ticket().as_str(), "CANDADOS-REGISTRO-MAIN");
    assert!(serde_json::from_str::<Pedido>(&lee("pedido-campo-de-mas.json")).is_err());

    let evento: Evento =
        serde_json::from_str(&lee("evento-ejemplo.json")).expect("evento valido lee");
    assert!(matches!(evento, Evento::Lanzado { .. }));
    assert!(serde_json::from_str::<Evento>(&lee("evento-campo-de-mas.json")).is_err());
}
