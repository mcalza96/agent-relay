//! `relay sesiones` (RUST-55): the session registry, natively.
//!
//! Direct verbs read the projection (`show`) or normalize it (`migrate`).
//! The `--payload-json` bridge mode serves the Python shims in
//! `wakeup/sessions.py` and `wakeup/wake.py`: same decisions, no logic
//! left in Python. Errors answer `{"error": msg}` with code 0 (like
//! `relay config --payload-json`): the bridge raises `ValueError` with the
//! exact Python message.
#![forbid(unsafe_code)]

use relay_harness::harness_opencode::{ApiOpencode, CliApi};
use relay_harness::sesiones::{self, LegacyRow};
use relay_harness::sesiones_decision as decision;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn tomar(args: &[String], flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    args.get(i + 1).cloned()
}

fn texto(payload: &Value, clave: &str) -> String {
    payload
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn opt_texto(payload: &Value, clave: &str) -> Option<String> {
    payload
        .get(clave)
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn error(mensaje: String) -> i32 {
    println!("{}", json!({"error": mensaje}));
    0
}

/// Own harness for the inbox: `[roles.dev]` of its gestion, fail-closed.
pub(crate) fn propio(root: &Path) -> Result<String, String> {
    let gestion = root
        .parent()
        .ok_or_else(|| "sin gestión sobre el buzón".to_string())?;
    let config =
        relay_config::leer(gestion).map_err(|e| format!("sin harness propio declarado ({e})"))?;
    relay_config::roles::harness(&config.roles_vigentes(), "dev")
        .map(str::to_string)
        .ok_or_else(|| "default dev harness not declared in the project config".to_string())
}

fn stem_harness(nombre: &str) -> Option<String> {
    if !nombre.starts_with('.') || !nombre.ends_with("-sessions.json") {
        return None;
    }
    let stem = nombre[1..nombre.len() - "-sessions.json".len()].to_string();
    sesiones::valid_harness(&stem).then_some(stem)
}

/// Legacy rows plus the paths to delete, mirroring `_entradas_legado`.
fn legacy_rows(root: &Path, own: &str) -> (Vec<LegacyRow>, Vec<String>) {
    let mut rows = Vec::new();
    let mut delete = Vec::new();
    let Ok(entradas) = std::fs::read_dir(root) else {
        return (rows, delete);
    };
    for entrada in entradas.flatten() {
        let nombre = entrada.file_name().to_string_lossy().into_owned();
        let Some(stem) = stem_harness(&nombre) else {
            continue;
        };
        if nombre == sesiones::REGISTRY {
            continue;
        }
        let camino = entrada.path();
        delete.push(camino.to_string_lossy().into_owned());
        let harness = if stem == "pm" { own.to_string() } else { stem };
        let Ok(texto) = std::fs::read_to_string(&camino) else {
            continue;
        };
        let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&texto) else {
            continue;
        };
        let Ok(mtime) = entrada.metadata().and_then(|m| m.modified()).map(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
        }) else {
            continue;
        };
        let Ok(mtime_ms) = mtime else { continue };
        for (buzon, entrada) in &mapa {
            if buzon.is_empty() {
                continue;
            }
            let plano = relay_avisos::identidad::plain(buzon);
            match entrada {
                Value::String(sid) if !sid.is_empty() => rows.push(LegacyRow {
                    plain: plano,
                    harness: harness.clone(),
                    sid: sid.clone(),
                    mtime_ms,
                }),
                Value::Object(ficha)
                    if !sesiones::truthy(ficha.get("creating"))
                        && ficha
                            .get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty()) =>
                {
                    rows.push(LegacyRow {
                        plain: plano,
                        harness: harness.clone(),
                        sid: ficha["id"].as_str().unwrap_or("").to_string(),
                        mtime_ms,
                    });
                }
                _ => {}
            }
        }
    }
    (rows, delete)
}

fn show(root: &Path) -> i32 {
    match sesiones::load(root) {
        Ok(records) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&records).unwrap_or_else(|_| "{}".to_string())
            );
            0
        }
        Err(e) => {
            eprintln!("relay sesiones show: {e}");
            1
        }
    }
}

fn migrate(root: &Path) -> i32 {
    let own = match propio(root) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("relay sesiones migrate: {e}");
            return 1;
        }
    };
    let (rows, delete) = legacy_rows(root, &own);
    let mut records = match sesiones::load(root) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("relay sesiones migrate: {e}");
            return 1;
        }
    };
    if sesiones::merge_legacy(&mut records, &own, &rows) || !delete.is_empty() {
        if let Err(e) = sesiones::save(root, &records) {
            eprintln!("relay sesiones migrate: {e}");
            return 1;
        }
        for path in &delete {
            std::fs::remove_file(path).ok();
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&records).unwrap_or_else(|_| "{}".to_string())
    );
    0
}

fn payload_bool(payload: &Value, clave: &str) -> bool {
    payload.get(clave).and_then(Value::as_bool).unwrap_or(false)
}

fn bridge(payload: &Value) -> i32 {
    let op = texto(payload, "op");
    let root = PathBuf::from(texto(payload, "root"));
    let answer = match op.as_str() {
        "show" => sesiones::load(&root).map(|records| json!({"records": records})),
        "save" => payload
            .get("records")
            .and_then(|r| serde_json::from_value::<Map<String, Value>>(r.clone()).ok())
            .ok_or_else(|| sesiones::Error::Rejected("records debe ser un objeto".to_string()))
            .and_then(|m| sesiones::save(&root, &m.into_iter().collect()).map(|()| json!({}))),
        "migrate" => {
            let own = texto(payload, "own");
            let (rows, delete) = legacy_rows(&root, &own);
            sesiones::load(&root).and_then(|mut records| {
                if sesiones::merge_legacy(&mut records, &own, &rows) || !delete.is_empty() {
                    sesiones::save(&root, &records)?;
                    for path in &delete {
                        std::fs::remove_file(path).ok();
                    }
                }
                Ok(json!({"records": records}))
            })
        }
        "register" => decision::register(
            &root,
            &texto(payload, "buzon"),
            &texto(payload, "harness"),
            &texto(payload, "sid"),
            &texto(payload, "own"),
            &texto(payload, "at"),
        )
        .map(|entry| json!({"entry": entry})),
        "resolve" => sesiones::load(&root).map(|records| {
            match sesiones::resolve(&records, &texto(payload, "buzon"), &texto(payload, "own")) {
                sesiones::Resolved::Pair { harness, sid } => {
                    json!({"harness": harness, "sid": sid})
                }
                sesiones::Resolved::Missing => json!({"missing": true}),
                sesiones::Resolved::Blank => json!({"blank": true}),
            }
        }),
        "session" => sesiones::load(&root).map(|records| {
            match sesiones::session(
                &records,
                &texto(payload, "buzon"),
                &texto(payload, "harness"),
                &texto(payload, "own"),
            ) {
                Some(sid) => json!({"sid": sid}),
                None => json!({"missing": true}),
            }
        }),
        "home" => Ok(json!({
            "home": sesiones::is_home(
                payload_bool(payload, "has_git"),
                opt_texto(payload, "declared_inbox").as_deref(),
                &root,
            )
        })),
        "current" => Ok(
            match payload
                .get("entry")
                .and_then(|e| sesiones::current_id(Some(e), payload_bool(payload, "eligible")))
            {
                Some(sid) => json!({"sid": sid}),
                None => json!({"missing": true}),
            },
        ),
        "should-rotate" => Ok(json!({
            "rotate": decision::should_rotate(
                payload_bool(payload, "managed"),
                payload_bool(payload, "is_pm"),
                payload_bool(payload, "is_po"),
                payload.get("cache").and_then(Value::as_i64),
                payload.get("top").and_then(Value::as_f64).unwrap_or(f64::INFINITY),
                &texto(payload, "state"),
                payload_bool(payload, "present"),
                payload_bool(payload, "free"),
            )
        })),
        "plan" => Ok(plan_op(payload)),
        "stage" => {
            let buzon = texto(payload, "buzon");
            sesiones::load(&root).and_then(|mut records| {
                records.insert(
                    buzon,
                    decision::stage_card(
                        &texto(payload, "harness"),
                        &texto(payload, "sid"),
                        opt_texto(payload, "replace").as_deref(),
                        opt_texto(payload, "replaces").as_deref(),
                    ),
                );
                sesiones::save(&root, &records).map(|()| json!({}))
            })
        }
        "finish" => decision::finish(
            &root,
            &texto(payload, "buzon"),
            &texto(payload, "harness"),
            &texto(payload, "sid"),
            opt_texto(payload, "replace").as_deref(),
            payload_bool(payload, "eligible_now"),
            &texto(payload, "at"),
        )
        .map(|()| json!({})),
        "api" => api_op(payload),
        _ => Err(sesiones::Error::Rejected(format!("op desconocida {op:?}"))),
    };
    match answer {
        Ok(v) => {
            println!("{v}");
            0
        }
        Err(sesiones::Error::Rejected(motivo)) => error(motivo),
        Err(e) => error(e.to_string()),
    }
}

fn plan_op(payload: &Value) -> Value {
    let ev = decision::PlanEvidence {
        managed: payload_bool(payload, "managed"),
        previous: opt_texto(payload, "previous"),
        creating: payload_bool(payload, "creating"),
        replaces: opt_texto(payload, "replaces"),
        adopt: opt_texto(payload, "adopt"),
        replace: opt_texto(payload, "replace"),
        replace_exists: payload_bool(payload, "replace_exists"),
        replace_busy: payload_bool(payload, "replace_busy"),
        previous_eligible: payload_bool(payload, "previous_eligible"),
        eligible_readers: payload
            .get("eligible_readers")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default(),
        taken: payload_bool(payload, "taken"),
        adopt_eligible: payload_bool(payload, "adopt_eligible"),
        candidates: payload
            .get("candidates")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default(),
    };
    match decision::plan(&texto(payload, "buzon"), &ev, &texto(payload, "fresh")) {
        decision::Plan::Keep { sid } => json!({"decision": "keep", "sid": sid}),
        decision::Plan::Stage { sid } => json!({"decision": "stage", "sid": sid}),
        decision::Plan::Adopt { sid } => json!({"decision": "adopt", "sid": sid}),
        decision::Plan::Refuse(motivo) => json!({"error": motivo}),
    }
}

fn api_op(payload: &Value) -> Result<Value, sesiones::Error> {
    let params: Vec<(String, String)> = payload
        .get("params")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let refs: Vec<(&str, &str)> = params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut api = CliApi::nuevo(PathBuf::from(texto(payload, "binary")));
    api.api(
        &texto(payload, "operation"),
        opt_texto(payload, "sid").as_deref(),
        opt_texto(payload, "data").as_deref(),
        &refs,
    )
    .map(|datos| json!({"data": datos.and_then(|d| serde_json::from_str::<Value>(&d).ok())}))
    .map_err(sesiones::Error::Rejected)
}

pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--payload-json") {
        let crudo = tomar(args, "--payload-json").unwrap_or_default();
        let Ok(payload): Result<Value, _> = serde_json::from_str(&crudo) else {
            eprintln!("uso: relay sesiones <op> --payload-json '{{...}}'");
            return 2;
        };
        return bridge(&payload);
    }
    let mut resto: Vec<&str> = args.iter().map(String::as_str).collect();
    resto.retain(|a| *a != "--json");
    match resto.as_slice() {
        ["show", root] | [root] => show(Path::new(root)),
        ["migrate", root] => migrate(Path::new(root)),
        _ => {
            eprintln!("uso: relay sesiones <show|migrate> <inbox> [--json]");
            2
        }
    }
}
