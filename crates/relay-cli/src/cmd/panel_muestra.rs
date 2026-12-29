//! PO/PM session sample for `relay panel`.
//!
//! The live pulse samples the registry (`inbox/.pm-sessions.json`), the
//! harness ports and the already read mailboxes once per refresh, and the
//! photo carries it in `muestra`; `relay-observe::pulso::roles` only
//! normalizes it. Fail-closed: a corrupt or blind registry/port means a
//! blind sample, never invented states; an inbox with no registry yet is a
//! known fact (nobody attends a mailbox); `lanzables: false`
//! (availability stays out of this sample).
#![forbid(unsafe_code)]

use relay_engine::destinatario::sesion_de;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;

/// Session state the sample understands (in Spanish).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    Trabajando,
    Ocioso,
    Muerto,
}

impl Estado {
    fn nombre(self) -> &'static str {
        match self {
            Estado::Trabajando => "trabajando",
            Estado::Ocioso => "ocioso",
            Estado::Muerto => "muerto",
        }
    }
}

/// Session state over a `claude agents --json` list (read-only): the agent
/// whose `sessionId` is `sid` works unless its `status` (or `state`) is
/// missing, `idle`, `done` or `stopped`; an unknown session is
/// unobservable (`None`, which blinds the sample instead of inventing a
/// state).
pub fn estado_claude(sid: &str, agentes: &Value) -> Option<Estado> {
    let fila = agentes
        .as_array()?
        .iter()
        .find(|a| a.get("sessionId").and_then(Value::as_str) == Some(sid))?;
    let estado = {
        let status = relay_core::json::texto(fila, "status");
        if status.is_empty() {
            relay_core::json::texto(fila, "state")
        } else {
            status
        }
    };
    match estado {
        "" | "idle" | "done" | "stopped" => Some(Estado::Ocioso),
        _ => Some(Estado::Trabajando),
    }
}

/// Fail-closed empty sample: the column says blind, like `MUESTRA_VACIA`.
fn ciega() -> Value {
    json!({"ciego": true})
}

/// Harness that owns `entrada`; empty means the project's own (opencode
/// on this installation).
fn harness_de(entrada: &Value) -> &str {
    relay_core::json::texto(entrada, "harness")
}

/// Minutes since the newest already-read message: only what this refresh
/// already read, never opened or parsed here.
fn minutos(ahora: f64, filas: Option<&Vec<(f64, bool)>>) -> Value {
    let ultima = filas.and_then(|f| f.iter().map(|(t, _)| *t).reduce(f64::max));
    match ultima {
        Some(t) => Value::from((((ahora - t).max(0.0) / 60.0) * 10.0).round() / 10.0),
        None => Value::Null,
    }
}

/// PO/PM session state over the registry, the ports and the mailboxes read
/// this refresh. `observar(harness, sid)` answers the port; `None` blinds
/// the whole sample (fail-closed).
pub fn muestra(
    gestion: &Path,
    ahora: f64,
    buzones: &HashMap<String, Vec<(f64, bool)>>,
    observar: &dyn Fn(&str, &str) -> Option<Estado>,
) -> Value {
    let inbox = gestion.join("inbox");
    let texto = match std::fs::read_to_string(inbox.join(".pm-sessions.json")) {
        Ok(t) => t,
        // No registry yet is a known fact (nobody attends a mailbox), not a
        // failed read: the PO shows as `sin sesión`.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && inbox.is_dir() => "{}".to_string(),
        Err(_) => return ciega(),
    };
    let registro: Value = match serde_json::from_str(&texto) {
        Ok(v) => v,
        Err(_) => return ciega(),
    };
    let mapa = match registro.as_object() {
        Some(m) => m,
        None => return ciega(),
    };
    let po = relay_config::po_de_en(&inbox);
    let cfg = relay_engine::avisos_real::config_de(&inbox);
    // The PO row: without a registry entry there is no session, and that is
    // `sin sesión`, never a blind sample on its own.
    let po_dato = mapa.get(po.as_str());
    let mut estado_po = "sin sesión".to_string();
    if let Some(sid) = po_dato.and_then(sesion_de) {
        match observar(harness_de(po_dato.unwrap_or(&Value::Null)), &sid) {
            Some(e) => estado_po = e.nombre().to_string(),
            None => return ciega(),
        }
    }
    let mut orden: Vec<&String> = mapa.keys().collect();
    orden.sort();
    let mut pms = Vec::new();
    for buzon in orden {
        if *buzon == po || !relay_config::roles::es_pm(buzon, &cfg) {
            continue;
        }
        let dato = &mapa[buzon.as_str()];
        let Some(sid) = sesion_de(dato) else {
            continue;
        };
        let Some(estado) = observar(harness_de(dato), &sid) else {
            return ciega();
        };
        pms.push(json!({
            "buzon": buzon,
            "estado": estado.nombre(),
            "min": minutos(ahora, buzones.get(buzon.as_str())),
        }));
    }
    // The Rust photo contract needs the explicit flag: a sample without
    // `"ciego": false` normalizes to blind (see `pulso::roles::sesiones`).
    json!({
        "ciego": false,
        "po": {
            "buzon": po,
            "estado": estado_po,
            "min": minutos(ahora, buzones.get(po.as_str())),
        },
        "pms": pms,
        "lanzables": false,
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Declares role mailboxes in the gestion's config.
    fn declara(gestion: &std::path::Path, pares: &[(&str, &str)]) {
        let dir = gestion.join(".agent-relay");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let texto: String = pares
            .iter()
            .map(|(rol, buzon)| format!("[roles.{rol}]\nbuzon = \"{buzon}\"\n"))
            .collect();
        std::fs::write(dir.join("proyecto.toml"), texto).expect("write");
    }

    fn observar_fijo(estados: HashMap<String, Estado>) -> impl Fn(&str, &str) -> Option<Estado> {
        move |_: &str, sid: &str| estados.get(sid).copied()
    }

    #[test]
    fn sesion_de_respeta_creating_y_legado() {
        assert_eq!(sesion_de(&json!("ses_1")), Some("ses_1".to_string()));
        assert_eq!(sesion_de(&json!("")), None);
        assert_eq!(
            sesion_de(&json!({"id": "ses_2", "harness": "opencode"})),
            Some("ses_2".to_string())
        );
        assert_eq!(sesion_de(&json!({"id": "ses_3", "creating": true})), None);
        assert_eq!(sesion_de(&Value::Null), None);
    }

    #[test]
    fn sin_registro_la_muestra_es_ciega() {
        let dir = tempfile::tempdir().expect("tempdir");
        let v = muestra(
            dir.path(),
            100.0,
            &HashMap::new(),
            &observar_fijo(HashMap::new()),
        );
        assert_eq!(v, json!({"ciego": true}));
    }

    /// An inbox where nobody was assigned yet is not a failed read.
    #[test]
    fn inbox_sin_registro_muestra_al_po_sin_sesion() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("inbox")).expect("mkdir");
        let v = muestra(
            dir.path(),
            100.0,
            &HashMap::new(),
            &observar_fijo(HashMap::new()),
        );
        assert_eq!(v["ciego"], json!(false));
        assert_eq!(v["po"]["estado"], json!("sin sesión"));
    }

    #[test]
    fn registro_roto_es_ciego_sin_inventar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("mkdir");
        std::fs::write(inbox.join(".pm-sessions.json"), "{no json").expect("write");
        let v = muestra(
            dir.path(),
            100.0,
            &HashMap::new(),
            &observar_fijo(HashMap::new()),
        );
        assert_eq!(v, json!({"ciego": true}));
    }

    #[test]
    fn puerto_no_observable_ciega_toda_la_muestra() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("mkdir");
        declara(dir.path(), &[("pm-a", "PM-a")]);
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            r#"{"PM-a": {"id": "ses_a", "harness": "grok"}}"#,
        )
        .expect("write");
        // The production observer reads the opencode store and the claude
        // agent list: any other harness is unobservable.
        let v = muestra(
            dir.path(),
            100.0,
            &HashMap::new(),
            &|harness: &str, _: &str| {
                if harness == "opencode" {
                    Some(Estado::Ocioso)
                } else {
                    None
                }
            },
        );
        assert_eq!(v, json!({"ciego": true}));
    }

    #[test]
    fn estado_claude_sigue_la_regla_del_puerto() {
        let agentes = json!([
            {"sessionId": "a1", "status": "busy"},
            {"sessionId": "a2", "state": "blocked"},
            {"sessionId": "a3", "status": "idle"},
            {"sessionId": "a4", "state": "done"},
            {"sessionId": "a5"},
        ]);
        // busy/blocked work; idle/done/missing rest; unknown blinds.
        assert_eq!(estado_claude("a1", &agentes), Some(Estado::Trabajando));
        assert_eq!(estado_claude("a2", &agentes), Some(Estado::Trabajando));
        assert_eq!(estado_claude("a3", &agentes), Some(Estado::Ocioso));
        assert_eq!(estado_claude("a4", &agentes), Some(Estado::Ocioso));
        assert_eq!(estado_claude("a5", &agentes), Some(Estado::Ocioso));
        assert_eq!(estado_claude("nadie", &agentes), None);
        assert_eq!(estado_claude("a1", &Value::Null), None);
    }

    #[test]
    fn muestra_viva_con_minutos() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("mkdir");
        declara(
            dir.path(),
            &[
                ("pm-a", "PM-a"),
                ("pm-b", "PM-b"),
                ("pm-legacy", "PM-legacy"),
                ("pm-vieja", "PM-vieja"),
            ],
        );
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            r#"{"PM-b": {"id": "ses_b", "harness": "opencode"},
                "PM-a": {"id": "ses_a", "harness": "opencode"},
                "claude": {"id": "ses_c", "harness": "claude"},
                "PM-vieja": {"id": "ses_v", "harness": "opencode", "creating": true},
                "PM-legacy": "ses_l"}"#,
        )
        .expect("write");
        let mut buzones = HashMap::new();
        buzones.insert("PM-a".to_string(), vec![(90.0, true), (94.0, false)]);
        let mut estados = HashMap::new();
        estados.insert("ses_a".to_string(), Estado::Trabajando);
        estados.insert("ses_b".to_string(), Estado::Ocioso);
        estados.insert("ses_l".to_string(), Estado::Muerto);
        let v = muestra(dir.path(), 100.0, &buzones, &observar_fijo(estados));
        assert_eq!(v["ciego"], json!(false));
        // PO without a registry entry is `sin sesión`, never blind.
        assert_eq!(v["po"]["buzon"], json!("PO"));
        assert_eq!(v["po"]["estado"], json!("sin sesión"));
        // Sorted, without `creating`, with minutes.
        let pms = v["pms"].as_array().expect("pms");
        let nombres: Vec<&str> = pms
            .iter()
            .map(|f| f["buzon"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(nombres, vec!["PM-a", "PM-b", "PM-legacy"]);
        assert_eq!(pms[0]["min"], json!(0.1));
        assert_eq!(pms[1]["min"], Value::Null);
        assert_eq!(v["lanzables"], json!(false));
    }
}
