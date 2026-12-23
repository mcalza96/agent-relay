//! LANZAR-CPU-PERFIL: una corrida de `relay lanzar` lee las fuentes una
//! sola vez aunque haya pedidos en espera.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::lanzador::encolar::{estado_de, Fuentes, Puerto};
use serde_json::{json, Value};
use std::collections::BTreeMap;

struct Muerto;
impl Puerto for Muerto {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        Some(false)
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        Some("muerta")
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

fn mundo(
    n_lanz: usize,
    n_tablero: usize,
    n_espera: usize,
) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let casa = base.join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(casa.join("config.toml"), "[topes]\ndevs_maquina = 100000\n").unwrap();
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let gestion = base.join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::write(epic.join("tickets/P-1.md"), "# P-1\n\nTexto.\n").unwrap();
    for i in 0..n_espera {
        let t = format!("TW-{i}");
        std::fs::write(
            epic.join("tickets").join(format!("{t}.md")),
            format!("# {t}\n\nTexto.\n"),
        )
        .unwrap();
    }
    let mut status = String::from("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n");
    status.push_str("| P-1 | pm/x |  | in progress |  |  |  |\n");
    for i in 0..n_espera {
        status.push_str(&format!("| TW-{i} | pm/x | P-1 | pending |  |  |  |\n"));
    }
    for i in 0..n_tablero {
        status.push_str(&format!("| TC-{i:04} | pm/x |  | closed |  |  |  |\n"));
    }
    std::fs::write(epic.join("STATUS.md"), status).unwrap();
    let root = gestion.join("inbox");
    let cola = root.join(".lanzar");
    std::fs::create_dir_all(&cola).unwrap();
    let mut log = String::new();
    for i in 0..n_lanz {
        let ticket = format!("TC-{:04}", i % n_tablero.max(1));
        let id = format!("TC-{:04}--PM-x--20261201000000-{i}", i % n_tablero.max(1));
        // ids únicos: el sufijo numérico distingue
        let id = format!("{ticket}--PM-x--20261201000000-{i}");
        log.push_str(&json!({"id": id, "ticket": ticket, "session": format!("ses_tc{i}"), "status": "closed", "created": "2026-12-01T00:00:00Z"}).to_string());
        log.push('\n');
        std::fs::write(cola.join(format!("{id}.delivery")), json!({"id": id, "ticket": ticket, "status": "closed", "created": "2026-12-01T00:00:00Z"}).to_string()).unwrap();
    }
    std::fs::write(cola.join("log"), log).unwrap();
    for i in 0..n_espera {
        let id = format!("TW-{i}--PM-x--20261201000000-1");
        std::fs::write(cola.join(format!("{id}.json")), json!({"id": id, "ticket": format!("TW-{i}"), "prompt": "/x/prom.md", "project": base.join("app").to_string_lossy()}).to_string()).unwrap();
    }
    // eventos.db: recibos + miles de eventos
    let base_db = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    base_db.execute("BEGIN", []).unwrap();
    for i in 0..n_lanz {
        let ticket = format!("TC-{:04}", i % n_tablero.max(1));
        let id = format!("{ticket}--PM-x--20261201000000-{i}");
        let datos = json!({"id": id, "ticket": ticket, "status": "closed", "created": "2026-12-01T00:00:00Z"}).to_string().replace('\'', "''");
        base_db.execute(&format!("INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('{id}', '{datos}', 'h{i}', '.delivery', '2026-12-01T00:00:00Z')"), []).unwrap();
        let ev =
            json!({"id": id, "ticket": ticket, "pr": i + 1, "por": "po", "sha": format!("sha{i}")})
                .to_string()
                .replace('\'', "''");
        base_db.execute(&format!("INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen) VALUES('{id}', NULL, 'Approved', '{ev}', 'po', '2026-12-01T00:00:00Z', 'origen-aprob-{i}')"), []).unwrap();
        let ev2 = json!({"id": id, "ticket": ticket})
            .to_string()
            .replace('\'', "''");
        base_db.execute(&format!("INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen) VALUES('{id}', NULL, 'Entregado', '{ev2}', 'dev', '2026-12-01T00:00:00Z', 'origen-ent-{i}')"), []).unwrap();
    }
    base_db.execute("COMMIT", []).unwrap();
    drop(base_db);
    std::fs::create_dir_all(base.join("app")).unwrap();
    (tmp, gestion, root)
}

/// LANZAR-CPU-PERFIL: una corrida de `relay lanzar` lee la proyección
/// una sola vez aunque haya pedidos en espera: la lectura con estados
/// resueltos de `lanzar_auto` siembra la pasada y el chequeo de espera
/// de cada pedido en cola reutiliza esa misma lectura (3 y 30 pedidos
/// en espera, el mismo número de `leer`). En main la segunda lectura
/// (la de la vista del chequeo) siempre ocurría.
#[test]
fn una_corrida_lee_la_proyeccion_una_vez_con_3_y_con_30_pedidos_en_espera() {
    use relay_engine_base::proyeccion::conteo;
    let mut lecturas: Vec<usize> = Vec::new();
    for n in [3_usize, 30] {
        let (_tmp, gestion, root) = mundo(3, 2, n);
        let _pasada = relay_engine::proyeccion::Pasada::abrir();
        conteo::reiniciar();
        // El tramo de `lanzar_auto`: fuentes leídas una vez, estados
        // resueltos por entrada y la proyección con esos estados.
        let log = relay_log::launches_at(&root);
        let fuentes = Fuentes::desde_log(&root, &log);
        let estados: BTreeMap<String, String> = log
            .iter()
            .filter_map(|e| {
                Some((
                    e.get("id")?.as_str()?.to_string(),
                    estado_de(e, &fuentes, &Muerto),
                ))
            })
            .collect();
        let diffs = relay_engine::proyeccion::diffs::CacheDiffs::persistente(&gestion);
        let entrada = relay_engine::proyeccion::armar::Entrada {
            gestion: &gestion,
            casa: Some(&gestion.parent().unwrap().join("casa")),
            ahora_min: None,
            estados: Some(estados),
        };
        let _proy = relay_engine::proyeccion::armar::leer(&entrada, &diffs);
        // El tramo del drain: el chequeo de espera de cada pedido en cola.
        for i in 0..n {
            let id = format!("TW-{i}--PM-x--20261201000000-1");
            let r = relay_engine::launch_check::rechazo_de_pedido(
                &gestion,
                &id,
                Some(&format!("TW-{i}")),
                false,
            );
            assert!(
                matches!(
                    r,
                    Some(relay_engine::launch_check::Rechazo::Abiertos { .. })
                ),
                "TW-{i} espera a P-1: {r:?}"
            );
        }
        lecturas.push(conteo::cuantas("leer", &gestion));
    }
    assert_eq!(
        lecturas,
        vec![1, 1],
        "una sola lectura de la proyección por corrida, con 3 y con 30 pedidos en espera"
    );
}
