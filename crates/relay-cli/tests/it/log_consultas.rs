//! DB-CONSULTAS-B: `relay db` over a test database, one JSON per command.

use serde_json::Value;

// DB-CONSULTAS-B (rework TESTS-UN-BINARIO): `relay db` sobre una base de
// prueba, un JSON por comando. La semilla es SQL directa (no el camino de
// `request transition`): los comandos `pr`/`pendientes` necesitan filas
// `Firmada` y `compromiso` que esa vía no produce. Se comparte el ayudante
// `relay!()` del testkit para no duplicarlo.

/// Inbox temporal: T1 (PR 7 firmada) y un encargo a PM-x.
fn semilla_db() -> tempfile::TempDir {
    let tmp = tempfile::TempDir::new().unwrap_or_else(|e| panic!("sin tempdir: {e:?}"));
    let base = relay_log::conectar(&relay_log::ruta_db(tmp.path()))
        .unwrap_or_else(|e| panic!("sin base: {e}"));
    base.execute_batch(
        r#"INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen) VALUES
         ('T1--PM-a--1', 'Lanzado', '{"ticket":"T1"}', 'pm', '2026-12-01T00:00:00Z', 'o1'),
         ('T1--PM-a--1', 'PrAbierta', '{"ticket":"T1","pr":7}', 'pm', '2026-12-02T00:00:00Z', 'o2'),
         ('T1--PM-a--1', 'Firmada', '{"ticket":"T1","pr":7}', 'po', '2026-12-03T00:00:00Z', 'o3');
         INSERT INTO pedidos(id, datos, ts) VALUES ('T1--PM-a--1', '{"id":"T1--PM-a--1","estado":"Firmada"}', '2026-12-03T00:00:00Z');
         INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES ('T1--PM-a--1', '{"status":"delivered","pr":7}', 'h', '.delivery', '2026-12-03T00:00:00Z');
         INSERT INTO compromiso(para, id, de, abierta_ts, objeto, head, origen) VALUES ('PM-x', 'M-1', 'PO', '2026-12-01T00:00:00Z', 'ticket:T1', 'abc', 'M-1');"#,
    )
    .unwrap_or_else(|e| panic!("sin semilla db: {e}"));
    tmp
}

/// `relay db args... --inbox DIR`: (código, stdout).
fn db(tmp: &tempfile::TempDir, args: &[&str]) -> (i32, String) {
    let salida = relay_core::testkit::bin::relay!()
        .arg("db")
        .args(args)
        .arg("--inbox")
        .arg(tmp.path())
        .output()
        .unwrap_or_else(|e| panic!("sin binario: {e:?}"));
    (
        salida.status.code().unwrap_or(99),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
    )
}

fn json(salida: &str) -> Value {
    serde_json::from_str(salida).unwrap_or_else(|e| panic!("sin JSON: {e} en {salida}"))
}

#[test]
fn pedido_imprime_linea_estado_y_recibo() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(v["estado"], "Firmada");
    assert_eq!(v["recibo"]["status"], "delivered");
    assert_eq!(
        v["eventos"]
            .as_array()
            .unwrap_or_else(|| panic!("sin eventos: {salida}"))
            .len(),
        3
    );
    let (_, truncada) = db(&tmp, &["pedido", "T1--PM-a--1", "--limite", "2"]);
    assert_eq!(
        json(&truncada)["eventos"]
            .as_array()
            .unwrap_or_else(|| panic!("sin eventos: {truncada}"))
            .len(),
        2
    );
}

#[test]
fn ticket_imprime_intentos() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["ticket", "T1"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(
        v["intentos"]
            .as_array()
            .unwrap_or_else(|| panic!("sin intentos: {salida}"))
            .len(),
        1
    );
    assert_eq!(v["intentos"][0]["prs"], serde_json::json!([7]));
}

#[test]
fn pr_imprime_firmas() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["pr", "7"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(v["pedidos"], serde_json::json!(["T1--PM-a--1"]));
    assert_eq!(v["firmas"][0]["actor"], "po");
}

#[test]
fn pendientes_exige_buzon_y_filtra() {
    let tmp = semilla_db();
    assert_eq!(db(&tmp, &["pendientes"]).0, 2);
    let (codigo, salida) = db(&tmp, &["pendientes", "--de", "PM-x"]);
    assert_eq!(codigo, 0);
    assert_eq!(
        json(&salida)["pendientes"]
            .as_array()
            .unwrap_or_else(|| panic!("sin pendientes: {salida}"))
            .len(),
        1
    );
}

fn escribir_cola(tmp: &tempfile::TempDir, lineas: &str) {
    let dir = tmp.path().join(".sesiones");
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("sin .sesiones: {e}"));
    std::fs::write(dir.join("gate-cola.jsonl"), lineas).unwrap_or_else(|e| panic!("sin cola: {e}"));
}

fn ahora_epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn fila_gate(id: &str, seq: u64, estado: &str, pedido: &str, hace_s: f64, extra: Value) -> String {
    let mut valor = serde_json::json!({
        "id": id, "seq": seq, "tipo": "entrega", "estado": estado,
        "encolado_ts": ahora_epoch() - hace_s, "ticket": "T1",
        "request_id": pedido,
    });
    valor
        .as_object_mut()
        .unwrap_or_else(|| panic!("fila sin objeto"))
        .extend(extra.as_object().cloned().unwrap_or_default());
    valor.to_string()
}

#[test]
fn gate_visible_en_db_con_entrega_viva() {
    let tmp = semilla_db();
    escribir_cola(
        &tmp,
        &fila_gate(
            "G-1",
            1,
            "encolado",
            "T1--PM-a--1",
            120.0,
            serde_json::json!({}),
        ),
    );
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0, "{salida}");
    let v = json(&salida);
    assert_eq!(v["gate"]["id"], "G-1", "{v}");
    assert_eq!(v["gate"]["estado"], "encolado", "{v}");
    let segundos = v["gate"]["segundos_en_cola"]
        .as_i64()
        .unwrap_or_else(|| panic!("sin segundos_en_cola: {v}"));
    assert!((60..=300).contains(&segundos), "{v}");
    assert!(v["gate"].get("motivo").is_none(), "{v}");

    escribir_cola(
        &tmp,
        &fila_gate(
            "G-2",
            2,
            "corriendo",
            "T1--PM-a--1",
            30.0,
            serde_json::json!({}),
        ),
    );
    let (codigo, salida) = db(&tmp, &["ticket", "T1"]);
    assert_eq!(codigo, 0, "{salida}");
    let v = json(&salida);
    assert_eq!(v["intentos"][0]["gate"]["id"], "G-2", "{v}");
    assert_eq!(v["intentos"][0]["gate"]["estado"], "corriendo", "{v}");

    escribir_cola(
        &tmp,
        &fila_gate(
            "G-3",
            3,
            "encolado",
            "T1--PM-a--1",
            45.0,
            serde_json::json!({"disco_libre_gb": 5.0, "disco_min_gb": 20.0}),
        ),
    );
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0, "{salida}");
    let v = json(&salida);
    assert_eq!(v["gate"]["id"], "G-3", "{v}");
    let motivo = v["gate"]["motivo"]
        .as_str()
        .unwrap_or_else(|| panic!("sin motivo de disco: {v}"));
    assert!(motivo.contains("5.0 GB libres < 20 GB"), "{v}");

    // Two live rows for the same pedido: the most recent enqueue wins.
    let lineas = [
        fila_gate(
            "G-10",
            10,
            "encolado",
            "T1--PM-a--1",
            200.0,
            serde_json::json!({}),
        ),
        fila_gate(
            "G-11",
            11,
            "corriendo",
            "T1--PM-a--1",
            5.0,
            serde_json::json!({}),
        ),
    ]
    .join("\n");
    escribir_cola(&tmp, &lineas);
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0, "{salida}");
    assert_eq!(json(&salida)["gate"]["id"], "G-11", "{salida}");

    // A future enqueue stamp never yields negative seconds.
    escribir_cola(
        &tmp,
        &fila_gate(
            "G-12",
            12,
            "encolado",
            "T1--PM-a--1",
            -60.0,
            serde_json::json!({}),
        ),
    );
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0, "{salida}");
    assert_eq!(json(&salida)["gate"]["segundos_en_cola"], 0, "{salida}");

    // Real layout: the inbox is `<gestion>/inbox` and the queue lives
    // under `<gestion>/.sesiones`.
    let gestion = tmp.path().join("gestion-layout");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap_or_else(|e| panic!("sin inbox: {e}"));
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox))
        .unwrap_or_else(|e| panic!("sin base: {e}"));
    base.execute_batch(
        r#"INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen) VALUES
         ('T1--PM-a--1', 'Lanzado', '{"ticket":"T1"}', 'pm', '2026-12-01T00:00:00Z', 'o1');
         INSERT INTO pedidos(id, datos, ts) VALUES ('T1--PM-a--1', '{"id":"T1--PM-a--1","estado":"Trabajando"}', '2026-12-01T00:00:00Z');"#,
    )
    .unwrap_or_else(|e| panic!("sin semilla layout: {e}"));
    drop(base);
    let dir = gestion.join(".sesiones");
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("sin .sesiones: {e}"));
    std::fs::write(
        dir.join("gate-cola.jsonl"),
        fila_gate(
            "G-13",
            13,
            "encolado",
            "T1--PM-a--1",
            15.0,
            serde_json::json!({}),
        ),
    )
    .unwrap_or_else(|e| panic!("sin cola layout: {e}"));
    let salida = relay_core::testkit::bin::relay!()
        .arg("db")
        .arg("pedido")
        .arg("T1--PM-a--1")
        .arg("--inbox")
        .arg(&inbox)
        .output()
        .unwrap_or_else(|e| panic!("sin binario: {e:?}"));
    assert_eq!(salida.status.code().unwrap_or(99), 0);
    let texto = String::from_utf8_lossy(&salida.stdout).into_owned();
    let v = json(&texto);
    assert_eq!(v["gate"]["id"], "G-13", "{texto}");
    assert_eq!(v["estado"], "Trabajando", "{texto}");
}

#[test]
fn sin_fila_viva_no_hay_gate() {
    let tmp = semilla_db();
    let lineas = [
        fila_gate("G-9", 9, "ok", "T1--PM-a--1", 10.0, serde_json::json!({})),
        fila_gate(
            "G-8",
            8,
            "encolado",
            "OTRO--PM-a--9",
            10.0,
            serde_json::json!({}),
        ),
    ]
    .join("\n");
    escribir_cola(&tmp, &lineas);
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0, "{salida}");
    let v = json(&salida);
    assert!(
        v.get("gate").is_none(),
        "juzgada o ajena no muestra gate: {v}"
    );
    let (codigo, salida) = db(&tmp, &["ticket", "T1"]);
    assert_eq!(codigo, 0, "{salida}");
    let v = json(&salida);
    assert!(v.get("gate").is_none(), "{v}");
    assert!(v["intentos"][0].get("gate").is_none(), "{v}");

    std::fs::remove_file(tmp.path().join(".sesiones/gate-cola.jsonl"))
        .unwrap_or_else(|e| panic!("sin cola que borrar: {e}"));
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0, "{salida}");
    assert!(json(&salida).get("gate").is_none(), "{salida}");
}

#[test]
fn cola_ilegible_gate_lo_dice_y_el_resto_igual() {
    let tmp = semilla_db();
    escribir_cola(&tmp, "{esto no es json}\n");
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0, "{salida}");
    let v = json(&salida);
    let error = v["gate"]["error"]
        .as_str()
        .unwrap_or_else(|| panic!("sin error de gate: {v}"));
    assert!(error.contains("no se pudo leer la cola"), "{v}");
    assert_eq!(v["estado"], "Firmada", "{v}");
    assert_eq!(
        v["eventos"]
            .as_array()
            .unwrap_or_else(|| panic!("sin eventos: {salida}"))
            .len(),
        3,
        "{v}"
    );

    let (codigo, salida) = db(&tmp, &["ticket", "T1"]);
    assert_eq!(codigo, 0, "{salida}");
    let v = json(&salida);
    let error = v["gate"]["error"]
        .as_str()
        .unwrap_or_else(|| panic!("sin error de gate en ticket: {v}"));
    assert!(error.contains("no se pudo leer la cola"), "{v}");
    let error_intento = v["intentos"][0]["gate"]["error"]
        .as_str()
        .unwrap_or_else(|| panic!("sin error de gate en el intento: {v}"));
    assert!(error_intento.contains("no se pudo leer la cola"), "{v}");
}

#[test]
fn esquema_lista_las_vistas() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["esquema"]);
    assert_eq!(codigo, 0);
    for vista in ["v_pedido", "v_ticket", "v_pr", "v_pendientes"] {
        assert!(salida.contains(vista), "{vista} falta en esquema");
    }
}
