#![forbid(unsafe_code)]

//! PANEL-PAUSADO-HUERFANO: a paused gestion's frozen queues stay out of the
//! machine row (its project row reads `pausado`, not `PO✓`), and a
//! `corriendo` gate row whose owners are dead counts as an orphan, not as
//! running. The panel only reads; it never rescues or edits the queue.

use relay_observe::panel::machine::project_rows;
use relay_observe::panel::machine_table::block_machine_table;
use relay_observe::panel::summary::{foto_maquina, puertas};
use relay_observe::pulso::carga;
use relay_observe::style::Mode;
use serde_json::{json, Value};

fn plain() -> Option<Mode> {
    Some(Mode {
        color: false,
        unicode: true,
    })
}

/// One per-project detail, as `panel_live` hands it to `foto_maquina`.
fn detalle(nombre: &str, gestion: &str, gates: Value) -> Value {
    json!({
        "nombre": nombre,
        "gestion": gestion,
        "foto": {
            "ahora": {
                "carga": {"devs": 0, "suites_cola": 0, "gates": gates},
                "atascos": {"buzones": [], "lineas_quietas": [], "pedidos_varados": []},
            },
            "ventanas": {
                "1h": {"devs": {"sesiones": 0, "modelos": {}}},
                "hoy": {"devs": {"sesiones": 0, "modelos": {}}, "flujo": {"merges": 0}},
            },
        },
        "tokens": {"roles": [], "mes": {"parcial": false}},
        "lineas": {"hoy": []},
        "sesiones": {
            "po": {"buzon": "PO", "estado": "sin sesión", "min": null},
            "pms": [], "activos": 1, "registrados": 1,
            "po_vivo": true, "lanzables": true, "ciego": false, "alerta": false,
        },
        "prs": 0,
    })
}

#[test]
fn proyecto_pausado_no_suma_a_la_maquina_ni_se_muestra_activo() {
    let casa = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        casa.path().join("proyectos.toml"),
        "[[pausado]]\ngestion = \"/g/pausada-gestion\"\n",
    )
    .expect("proyectos.toml");
    std::env::set_var("AGENT_RELAY_DIR", casa.path());

    let pausada = detalle(
        "costos",
        "/g/pausada-gestion",
        json!({"corriendo": 1, "huérfanos": 0, "encolados": 2,
               "antiguo_min": 99.0, "ciego": false, "vivos": []}),
    );
    let activa = detalle(
        "app",
        "/g/activa-gestion",
        json!({"corriendo": 0, "huérfanos": 0, "encolados": 0,
               "antiguo_min": null, "ciego": false, "vivos": []}),
    );
    let foto = foto_maquina(&[pausada, activa], &json!(2));
    std::env::remove_var("AGENT_RELAY_DIR");

    // The frozen queue does not enter the machine row; it is reported apart.
    assert_eq!(foto["gates"]["corriendo"], json!(0));
    assert_eq!(foto["gates"]["encolados"], json!(0));
    assert_eq!(foto["gates"]["en_pausados"], json!(3));
    let fila = block_machine_table(&Value::Null, 200, plain(), &foto["gates"]).join("\n");
    assert!(fila.contains("0/2 corriendo"), "{fila}");
    assert!(fila.contains("3 en proyectos pausados"), "{fila}");

    // The project row reads paused, never as an active PO.
    assert_eq!(foto["proyectos"][0]["pausado"], json!(true));
    assert_eq!(foto["proyectos"][1]["pausado"], json!(false));
    let filas = project_rows(
        foto["proyectos"].as_array().expect("proyectos"),
        200,
        plain(),
    )
    .join("\n");
    let linea_pausada = filas
        .lines()
        .find(|l| l.starts_with("costos"))
        .expect("fila pausada");
    assert!(linea_pausada.contains("pausado"), "{filas}");
    assert!(!linea_pausada.contains("PO✓"), "{filas}");
    let linea_activa = filas
        .lines()
        .find(|l| l.starts_with("app"))
        .expect("fila activa");
    assert!(linea_activa.contains("PO✓"), "{filas}");
}

#[test]
fn corriendo_con_dueno_y_drenador_muertos_es_huerfano() {
    let vivo = i64::from(std::process::id());
    let payload = json!({
        "pedidos": [
            {"estado": "corriendo", "id": "G-1", "tipo": "merge", "ticket": "T-1",
             "dueno": 999_999_999, "drenador": 999_999_998, "inicio_ts": 900.0},
            {"estado": "corriendo", "id": "G-2", "tipo": "merge", "ticket": "T-2",
             "dueno": vivo, "inicio_ts": 900.0},
            {"estado": "encolado", "id": "G-3", "tipo": "merge", "ticket": "T-3",
             "encolado_ts": 900.0},
        ],
        "devs_vivos": 0,
        "gates_ciego": false,
        "carga_ultima": Value::Null,
    });
    let carga = carga::carga(&payload, 1_000.0, 0.0);
    assert_eq!(carga["gates"]["corriendo"], json!(1));
    assert_eq!(carga["gates"]["huérfanos"], json!(1));
    assert_eq!(carga["gates"]["encolados"], json!(1));
    let vivos: Vec<&str> = carga["gates"]["vivos"]
        .as_array()
        .expect("vivos")
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(vivos, vec!["G-2", "G-3"]);

    // The merged machine row keeps the orphan out of `corriendo` and names it.
    let merged = puertas(&[carga["gates"].clone()], &json!(2));
    assert_eq!(merged["corriendo"], json!(1));
    assert_eq!(merged["huérfanos"], json!(1));
    let fila = block_machine_table(&Value::Null, 200, plain(), &merged).join("\n");
    assert!(fila.contains("1/2 corriendo"), "{fila}");
    assert!(fila.contains("1 huérfanos"), "{fila}");
}

#[test]
fn corriendo_sin_pid_muestra_etiqueta_propia_y_no_se_oculta() {
    let vivo = i64::from(std::process::id());
    let payload = json!({
        "pedidos": [
            {"estado": "corriendo", "id": "G-1", "tipo": "merge", "ticket": "T-1",
             "dueno": 999_999_999, "drenador": 999_999_998, "inicio_ts": 900.0},
            {"estado": "corriendo", "id": "G-2", "tipo": "merge", "ticket": "T-2",
             "inicio_ts": 900.0},
            {"estado": "corriendo", "id": "G-3", "tipo": "merge", "ticket": "T-3",
             "dueno": vivo, "inicio_ts": 900.0},
        ],
        "devs_vivos": 0,
        "gates_ciego": false,
        "carga_ultima": Value::Null,
    });
    let carga = carga::carga(&payload, 1_000.0, 0.0);
    // Dead owners read orphan; the row with no recorded pid reads neither
    // orphan nor running.
    assert_eq!(carga["gates"]["corriendo"], json!(1));
    assert_eq!(carga["gates"]["huérfanos"], json!(1));
    let vivos = carga["gates"]["vivos"].as_array().expect("vivos");
    let ids: Vec<&str> = vivos
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["G-2", "G-3"]);
    let sin_dueno = vivos
        .iter()
        .find(|v| v.get("id") == Some(&json!("G-2")))
        .expect("G-2");
    assert_eq!(sin_dueno["estado"], json!("sin dueño registrado"));
    let en_curso = vivos
        .iter()
        .find(|v| v.get("id") == Some(&json!("G-3")))
        .expect("G-3");
    assert_eq!(en_curso["estado"], json!("corriendo"));
}
