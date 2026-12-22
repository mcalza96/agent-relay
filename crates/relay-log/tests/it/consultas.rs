//! RUST-67: `pedidos_de_pr` y `vivos` sobre la proyeccion.
//!
//! Sin barrido cuadratico: cada consulta usa su indice de expresion
//! (`esquema.rs`) y `EXPLAIN QUERY PLAN` lo clava. La paridad con
//! `core.records` se capturo en Python sobre la misma fixture (ver
//! `paridad_*`): el Rust debe reproducirla.

use relay_log::{
    conectar, connect_if_present, delivery_rows,
    esquema::{ESQUEMA, VERSION_ESQUEMA},
    ids_eventos, ids_recibos, pedidos_de_pr, queue_rows, row_suffix, row_ts, ruta_db, vivos,
};
use serde_json::json;
use std::fmt::Debug;
use tempfile::tempdir;

/// Tests sin `unwrap`/`expect`: el lint del workspace los prohibe aqui.
fn valor<T, E: Debug>(resultado: Result<T, E>) -> T {
    match resultado {
        Ok(valor) => valor,
        Err(error) => panic!("fallo: {error:?}"),
    }
}

/// Fixture de paridad (los mismos 7 `.delivery` leidos por Python).
/// `(id, datos)`: el sufijo es `.delivery` salvo `H`, que es `.json`.
fn fixture() -> Vec<(&'static str, serde_json::Value, &'static str)> {
    vec![
        (
            "A",
            json!({"id": "A", "status": "delivered", "pr": 7, "linea": "x"}),
            ".delivery",
        ),
        (
            "B",
            json!({"id": "B", "status": "delivered", "pr": 7}),
            ".delivery",
        ),
        (
            "C",
            json!({"id": "C", "status": "delivered", "pr": 8, "linea": "x"}),
            ".delivery",
        ),
        (
            "D",
            json!({"id": "D", "status": "encolado", "pr": 7, "linea": "y"}),
            ".delivery",
        ),
        (
            "E",
            json!({"id": "E", "status": "closed", "pr": 7, "linea": "x"}),
            ".delivery",
        ),
        (
            "F",
            json!({"id": "F", "status": "descartado", "pr": 8}),
            ".delivery",
        ),
        (
            "G",
            json!({"id": "G", "status": "delivered", "pr": 7, "linea": "y"}),
            ".delivery",
        ),
        (
            "H",
            json!({"id": "H", "status": "delivered", "pr": 7}),
            ".json",
        ),
    ]
}

/// Base temporal con la fixture en `recibos` (fila por recibo vigente).
fn base() -> (tempfile::TempDir, rusqlite::Connection) {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let base = valor(conectar(&ruta_db(&raiz)));
    for (id, datos, sufijo) in fixture() {
        valor(base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, datos.to_string(), "h", sufijo, "2026-12-05T00:00:00Z"],
        ));
    }
    (temporal, base)
}

/// The one approval reader folds the typed events: `Approved` keeps its
/// stored source and a legacy `Firmada` reads by its signer. The legacy
/// `RevisionPm` is not an approval (SU-9).
#[test]
fn aprobaciones_reads_the_approvals_and_not_the_legacy_pm_review() {
    use relay_core::evento::{Actor, ApprovalSource, Evento, Instante};
    use relay_core::ids::{PedidoId, Sha};
    let (_tmp, base) = base();
    let head = "a".repeat(40);
    let sha = valor(Sha::nuevo(&head));
    let instante = valor(Instante::nuevo("2026-12-05T00:00:00Z"));
    let actor = valor(Actor::nuevo("tec"));
    let eventos = [
        Evento::Approved {
            pedido: valor(PedidoId::nuevo("A")),
            head: sha.clone(),
            source: ApprovalSource::Supervisor,
            actor: actor.clone(),
            en: instante.clone(),
            harness: None,
            sesion: None,
            nota: Some("nota".to_string()),
            sin_revisores: None,
        },
        Evento::Firmada {
            pedido: valor(PedidoId::nuevo("B")),
            head: sha.clone(),
            actor: actor.clone(),
            en: instante.clone(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::RevisionPm {
            pedido: valor(PedidoId::nuevo("C")),
            head: sha,
            actor,
            en: instante,
        },
    ];
    for (n, evento) in eventos.iter().enumerate() {
        valor(base.execute(
            "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                evento.pedido().as_str(),
                evento.nombre(),
                valor(serde_json::to_string(evento)),
                "tec",
                "2026-12-05T00:00:00Z",
                format!("test#{n}")
            ],
        ));
    }
    let filas = valor(relay_log::aprobaciones(&base));
    assert_eq!(filas.len(), 2, "RevisionPm no aprueba: {filas:?}");
    assert_eq!(filas[0]["head"], head);
    assert_eq!(filas[0]["source"], "supervisor");
    assert_eq!(filas[0]["nota"], "nota");
    assert_eq!(
        filas[1]["source"], "pm",
        "Firmada without a signer is the PM's"
    );
    assert!(
        filas.iter().all(|f| f["pedido"] != "C"),
        "RevisionPm queda fuera: {filas:?}"
    );
}

#[test]
fn pedidos_de_pr_devuelve_los_delivered_de_la_pr() {
    let (_tmp, base) = base();
    assert_eq!(valor(pedidos_de_pr(&base, 7)), vec!["A", "B", "G"]);
    assert_eq!(valor(pedidos_de_pr(&base, 8)), vec!["C"]);
    assert_eq!(valor(pedidos_de_pr(&base, 9)), Vec::<String>::new());
}

#[test]
fn vivos_excluye_los_finales_y_el_no_vigente() {
    let (_tmp, base) = base();
    assert_eq!(valor(vivos(&base)), vec!["A", "B", "C", "D", "G"]);
}

/// Salida textual de `EXPLAIN QUERY PLAN` para la consulta dada.
fn plan(base: &rusqlite::Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> String {
    let mut consulta = valor(base.prepare(&format!("EXPLAIN QUERY PLAN {sql}")));
    let filas: Vec<String> = valor(
        consulta
            .query_map(p, |fila| {
                let detalle: String = fila.get(3)?;
                Ok(detalle)
            })
            .and_then(|filas| filas.collect::<Result<Vec<_>, _>>()),
    );
    filas.join(" | ")
}

#[test]
fn planes_tocan_como_maximo_o_resultado() {
    let (_tmp, base) = base();
    let select_pr = "SELECT id FROM recibos WHERE sufijo = '.delivery'
        AND json_extract(datos, '$.pr') = ?1
        AND json_extract(datos, '$.status') = 'delivered'";
    let select_vivos = "SELECT id FROM recibos WHERE sufijo = '.delivery'
        AND json_extract(datos, '$.status') NOT IN ('closed', 'descartado', 'superseded', 'dropped')";
    let select_causa = "SELECT substr(ts, 1, 10), json_extract(datos, '$.causa'), COUNT(*) FROM recibos
        WHERE json_extract(datos, '$.causa') IN ('rojo-dev', 'alcance-partido', 'sin-sesion', 'sin-avance', 'bug-flujo', 'choque-pr', 'premisa-falsa')
        GROUP BY 1, 2 ORDER BY 1, 2";
    for (nombre, sql, parametros) in [
        ("pr", select_pr, rusqlite::params![7i64]),
        ("vivos", select_vivos, rusqlite::params![]),
        ("causa", select_causa, rusqlite::params![]),
    ] {
        let detalle = plan(&base, sql, parametros);
        assert!(
            detalle.contains("USING INDEX"),
            "{nombre} sin indice: {detalle}"
        );
        assert!(
            !detalle.contains("SCAN recibos"),
            "{nombre} barre la tabla: {detalle}"
        );
    }
}

/// Paridad con `core.records` sobre la fixture (capturada en Python antes de
/// borrarlo; el `H.json` no vigente no sale en ninguna).
#[test]
fn paridad_con_python_sobre_la_fixture() {
    let (_tmp, base) = base();
    let texto = valor(serde_json::to_string(&json!({
        "pedidos_de_pr_7": valor(pedidos_de_pr(&base, 7)),
        "pedidos_de_pr_8": valor(pedidos_de_pr(&base, 8)),
        "pedidos_de_pr_9": valor(pedidos_de_pr(&base, 9)),
        "vivos": valor(vivos(&base)),
    })));
    insta::assert_snapshot!(texto, @r###"{"pedidos_de_pr_7":["A","B","G"],"pedidos_de_pr_8":["C"],"pedidos_de_pr_9":[],"vivos":["A","B","C","D","G"]}"###);
}

// DB-CONSULTAS-A: esquema que se descubre solo, vistas estables y migracion.

/// Nombres de columnas de `objeto` (tablas y vistas) en orden.
fn columnas_de(base: &rusqlite::Connection, objeto: &str) -> Vec<String> {
    let sql = format!("SELECT name FROM pragma_table_xinfo('{objeto}')");
    let mut consulta = valor(base.prepare(&sql));
    valor(
        consulta
            .query_map([], |fila| fila.get(0))
            .and_then(|filas| filas.collect::<Result<Vec<String>, _>>()),
    )
}

/// Columnas clavadas de cada vista: si una tabla suma columnas, la vista no se mueve.
const COLUMNAS_VISTAS: &[(&str, &str)] = &[
    (
        "v_pedido",
        "id pedido ticket intento tipo pr actor ts origen",
    ),
    (
        "v_ticket",
        "evento_id pedido ticket intento tipo pr actor ts origen estado",
    ),
    ("v_pr", "evento_id pedido pr tipo actor ts origen"),
    ("v_pendientes", "para id de abierta_ts objeto desde head"),
];

#[test]
fn esquema_cubre_todas_las_columnas() {
    let (_tmp, base) = base();
    let mut stmt = valor(base.prepare(
        "SELECT name FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%'",
    ));
    let reales: Vec<String> = valor(
        stmt.query_map([], |fila| fila.get(0))
            .and_then(|filas| filas.collect::<Result<Vec<String>, _>>()),
    );
    for nombre in &reales {
        let Some(objeto) = ESQUEMA.iter().find(|o| o.0 == nombre.as_str()) else {
            panic!("objeto sin describir: {nombre}");
        };
        let descritas: Vec<String> = objeto.2.iter().map(|c| c.0.to_string()).collect();
        assert_eq!(columnas_de(&base, nombre), descritas);
    }
    for objeto in ESQUEMA {
        assert!(reales.iter().any(|n| n == objeto.0), "falta {}", objeto.0);
    }
}

/// Valor de `cual` (`ticket` o `pr`) en la fila de `origen`.
fn generada(base: &rusqlite::Connection, cual: &str, origen: &str) -> String {
    let sql = format!("SELECT CAST({cual} AS TEXT) FROM eventos WHERE origen = ?1");
    valor(base.query_row(&sql, [origen], |f| f.get(0)))
}

#[test]
fn migracion_agrega_generadas_y_es_idempotente() {
    let temporal = valor(tempdir());
    let ruta = ruta_db(temporal.path());
    let padre = valor(ruta.parent().ok_or("la ruta no trae padre"));
    valor(std::fs::create_dir_all(padre));
    {
        let vieja = valor(rusqlite::Connection::open(&ruta));
        valor(vieja.execute_batch(
            "CREATE TABLE eventos(id INTEGER PRIMARY KEY AUTOINCREMENT, pedido TEXT NOT NULL,
             intento TEXT, tipo TEXT NOT NULL, datos TEXT NOT NULL, actor TEXT NOT NULL,
             ts TEXT NOT NULL, origen TEXT NOT NULL UNIQUE)",
        ));
        for (pedido, tipo, datos, origen) in [
            (
                "T1--PM-x--1",
                "recibo.escrito",
                r#"{"ticket":"T1","pr":7}"#,
                "a#1",
            ),
            (
                "T2--PM-x--1",
                "PrAbierta",
                r#"{"PrAbierta":{"pedido":"T2--PM-x--1","pr":9}}"#,
                "b#1",
            ),
        ] {
            valor(vieja.execute(
                "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
                 VALUES(?1, ?2, ?3, 'pm', '2026-12-01T00:00:00Z', ?4)",
                rusqlite::params![pedido, tipo, datos, origen],
            ));
        }
    }
    for _ in 0..2 {
        let base = valor(conectar(&ruta));
        assert_eq!(generada(&base, "ticket", "a#1"), "T1");
        assert_eq!(generada(&base, "pr", "a#1"), "7");
        assert_eq!(generada(&base, "ticket", "b#1"), "T2");
        assert_eq!(generada(&base, "pr", "b#1"), "9");
        let version: i64 = valor(base.query_row("PRAGMA user_version", [], |f| f.get(0)));
        assert_eq!(version, VERSION_ESQUEMA);
    }
    let base = valor(conectar(&ruta));
    let total: i64 = valor(base.query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0)));
    assert_eq!(total, 2);
    let cuantos: i64 = valor(base.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name LIKE 'idx_eventos_%'",
        [],
        |f| f.get(0),
    ));
    assert_eq!(cuantos, 5);
    // RELANZAR-MOTIVO: migrating also creates the `causa` index (schema
    // version 2 covers already-created bases).
    let causa: i64 = valor(base.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_recibos_causa'",
        [],
        |f| f.get(0),
    ));
    assert_eq!(causa, 1);
}

/// Definicion (`sql`) de cada vista, en orden: si `migrar` las recreara,
/// `schema_version` cambiaria aunque el texto fuese identico.
fn vistas_sql(base: &rusqlite::Connection) -> Vec<(String, String)> {
    let mut consulta = valor(
        base.prepare("SELECT name, sql FROM sqlite_master WHERE type = 'view' ORDER BY name"),
    );
    valor(
        consulta
            .query_map([], |fila| Ok((fila.get(0)?, fila.get(1)?)))
            .and_then(|filas| filas.collect::<Result<Vec<(String, String)>, _>>()),
    )
}

/// Segunda apertura de una base al dia: no escribe (`total_changes() == 0`)
/// y no recrea las vistas (mismo `sql`, mismo `schema_version`).
#[test]
fn segunda_apertura_no_escribe_ni_recrea_vistas() {
    let temporal = valor(tempdir());
    let ruta = ruta_db(temporal.path());
    let primera = valor(conectar(&ruta));
    let vistas = vistas_sql(&primera);
    assert_eq!(vistas.len(), 4);
    let cookie: i64 = valor(primera.query_row("PRAGMA schema_version", [], |f| f.get(0)));
    drop(primera);
    let segunda = valor(conectar(&ruta));
    assert_eq!(segunda.total_changes(), 0);
    assert_eq!(vistas_sql(&segunda), vistas);
    let cookie2: i64 = valor(segunda.query_row("PRAGMA schema_version", [], |f| f.get(0)));
    assert_eq!(cookie2, cookie);
}

#[test]
fn vistas_conservan_sus_columnas_si_la_tabla_cambia() {
    let (_tmp, base) = base();
    for (vista, cols) in COLUMNAS_VISTAS {
        assert_eq!(columnas_de(&base, vista).join(" "), cols.to_string());
    }
    valor(base.execute_batch(
        "ALTER TABLE eventos ADD COLUMN extra TEXT; ALTER TABLE pedidos ADD COLUMN extra TEXT;
         ALTER TABLE compromiso ADD COLUMN extra TEXT;",
    ));
    for (vista, cols) in COLUMNAS_VISTAS {
        assert_eq!(columnas_de(&base, vista).join(" "), cols.to_string());
    }
}

/// El plan de `nombre` usa un indice y no barre.
fn sin_barrido(nombre: &str, detalle: &str) {
    assert!(!detalle.contains("SCAN"), "{nombre} barre: {detalle}");
    assert!(detalle.contains("SEARCH"), "{nombre} sin indice: {detalle}");
}

#[test]
fn planes_de_vistas_sin_barrido() {
    let (_tmp, base) = base();
    let casos = [
        (
            "pedido",
            "SELECT * FROM v_pedido WHERE pedido = ?1 ORDER BY ts",
            "P1",
        ),
        ("ticket", "SELECT * FROM v_ticket WHERE ticket = ?1", "T1"),
        (
            "pr",
            "SELECT * FROM v_pr WHERE pr = CAST(?1 AS INTEGER)",
            "7",
        ),
        (
            "pendientes",
            "SELECT * FROM v_pendientes WHERE para = ?1",
            "PM-x",
        ),
    ];
    for (nombre, sql, p) in casos {
        sin_barrido(nombre, &plan(&base, sql, rusqlite::params![p]));
    }
}

/// FUENTE-UNICA-R1: the full id set (every suffix, live or archived) backs
/// readers that enumerate without walking, and the distinct event pedidos
/// back the `comparar` oracle without SQL outside relay-log.
#[test]
fn ids_recibos_and_ids_eventos_cover_the_table() {
    let (_tmp, base) = base();
    assert_eq!(
        valor(ids_recibos(&base)),
        vec!["A", "B", "C", "D", "E", "F", "G", "H"],
    );
    valor(base.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
             VALUES('A', NULL, 'recibo.escrito', '{}', 't', '2026-12-05T00:00:00Z', 'o#1')",
        [],
    ));
    assert_eq!(valor(ids_eventos(&base)), vec!["A"]);
}

/// FUENTE-UNICA-R3: queue rows are every non-`.delivery` row (the fixture's
/// `H` at `.json`), delivery rows are the `.delivery` set by id, and the
/// per-row suffix/ts readers answer the stem rows queued readers judge by.
#[test]
fn queue_and_delivery_rows_cover_the_table_by_suffix() {
    let (_tmp, base) = base();
    let queue = valor(queue_rows(&base));
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert_eq!(queue[0].id, "H");
    assert_eq!(queue[0].suffix, ".json");
    assert_eq!(queue[0].ts, "2026-12-05T00:00:00Z");
    assert_eq!(queue[0].data["status"], json!("delivered"));

    let deliveries = valor(delivery_rows(&base));
    let ids: Vec<&str> = deliveries.keys().map(String::as_str).collect();
    assert_eq!(ids, vec!["A", "B", "C", "D", "E", "F", "G"]);
    assert_eq!(deliveries["A"]["pr"], json!(7));

    assert_eq!(row_suffix(&base, "H").as_deref(), Some(".json"));
    assert_eq!(row_suffix(&base, "A").as_deref(), Some(".delivery"));
    assert_eq!(row_suffix(&base, "missing"), None);
    assert_eq!(row_ts(&base, "A").as_deref(), Some("2026-12-05T00:00:00Z"));
    assert_eq!(row_ts(&base, "missing"), None);
}

/// FUENTE-UNICA-R3: `connect_if_present` opens an existing base and answers
/// `None` (without creating anything) for a fresh inbox.
#[test]
fn connect_if_present_never_creates_the_base() {
    let temporal = valor(tempdir());
    let ruta = ruta_db(temporal.path());
    assert!(connect_if_present(&ruta).is_none());
    assert!(!ruta.is_file(), "a reader must not create the base");
    let base = valor(conectar(&ruta));
    drop(base);
    assert!(ruta.is_file());
    assert!(connect_if_present(&ruta).is_some());
}

/// FUENTE-UNICA-R1: the line query touches at most O(result) rows, like the
/// other consultas (same expression index over `sufijo` + `linea`).
#[test]
fn linea_plan_uses_the_index() {
    let (_tmp, base) = base();
    let detalle = plan(
        &base,
        "SELECT id, datos, ts FROM recibos WHERE sufijo = '.delivery'
         AND json_extract(datos, '$.linea') = ?1 ORDER BY ts, id",
        rusqlite::params!["x"],
    );
    assert!(detalle.contains("USING INDEX"), "sin indice: {detalle}");
    assert!(
        !detalle.contains("SCAN recibos"),
        "barre la tabla: {detalle}"
    );
}

/// DRENAR-MEMO-PASADA: the drain reads the open commitments of one object
/// once per commitment and pass; the partial indices keep those readers
/// off the closed history.
#[test]
fn compromisos_abiertos_no_barren_la_tabla() {
    let (_tmp, base) = base();
    for (nombre, sql, parametros) in [
        (
            "objeto",
            "SELECT id FROM compromiso WHERE objeto = ?1 AND cerrada_ts IS NULL
             ORDER BY abierta_ts, para, id",
            rusqlite::params!["pr:7"],
        ),
        (
            "para-objeto",
            "SELECT EXISTS(SELECT 1 FROM compromiso
              WHERE para = ?1 AND objeto = ?2 AND cerrada_ts IS NULL)",
            rusqlite::params!["PM-x", "pr:7"],
        ),
        (
            "abiertos",
            "SELECT id FROM compromiso WHERE cerrada_ts IS NULL ORDER BY abierta_ts, para, id",
            rusqlite::params![],
        ),
    ] {
        let detalle = plan(&base, sql, parametros);
        assert!(
            detalle.contains("idx_compromiso_abierto"),
            "{nombre} sin indice parcial: {detalle}"
        );
    }
}

/// MOTOR-SIN-PASADA T1: the event wake reads only the rows past its
/// cursor, names the tickets of order events and skips mailbox traffic
/// while still advancing over it.
#[test]
fn tickets_desde_names_order_events_past_the_cursor() {
    let dir = valor(tempdir());
    let raiz = dir.path().join("inbox");
    valor(std::fs::create_dir_all(&raiz));
    let base = valor(relay_log::conectar(&relay_log::ruta_db(&raiz)));
    let fila = |n: u32, pedido: &str, tipo: &str| {
        valor(base.execute(
            "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
             VALUES (?1, NULL, ?2, '{}', 'test', '2026-12-16T00:00:00Z', ?3)",
            rusqlite::params![pedido, tipo, format!("t#{n}")],
        ));
    };
    assert_eq!(valor(relay_log::ultimo_id_evento(&base)), 0);
    fila(1, "A--PM-x--1", "Lanzado");
    let cursor = valor(relay_log::ultimo_id_evento(&base));
    fila(2, "B--PM-x--2", "mensaje.enviado");
    fila(3, "C--PM-x--3", "aviso.visto");
    fila(4, "D--PM-x--4", "EncoladaMerge");
    fila(5, "D--PM-x--5", "gate.finished");
    let (hasta, tickets) = valor(relay_log::tickets_desde(&base, cursor));
    assert_eq!(hasta, cursor + 4, "the cursor passes the mailbox rows too");
    assert_eq!(
        tickets.into_iter().collect::<Vec<_>>(),
        vec!["D".to_string()],
        "only order events name a ticket; A is before the cursor"
    );
    let (igual, nada) = valor(relay_log::tickets_desde(&base, hasta));
    assert_eq!((igual, nada.len()), (hasta, 0), "no new rows: same cursor");
}

#[test]
fn version_esquema_en_lee_sin_migrar() {
    // UPDATE-COMPLETO rollback gate: the read reports the stored
    // version and leaves it (and the absent store) untouched.
    let tmp = valor(tempdir());
    let raiz = tmp.path().join("inbox");
    valor(std::fs::create_dir_all(&raiz));
    let db = ruta_db(&raiz);
    assert_eq!(
        relay_log::version_esquema_en(&db).expect("sin base lee"),
        None,
        "sin base no hay versión"
    );
    assert!(!db.exists(), "la lectura no crea la base");
    let base = valor(conectar(&db));
    assert_eq!(
        relay_log::version_esquema_en(&db).expect("base recién creada lee"),
        Some(VERSION_ESQUEMA),
        "recién creada queda en la versión actual"
    );
    valor(base.execute_batch("PRAGMA user_version = 99;"));
    assert_eq!(
        relay_log::version_esquema_en(&db).expect("base creada lee"),
        Some(99)
    );
    // Una base que existe y no se puede leer no cuenta como ausente.
    let rota = tmp.path().join("rota.db");
    valor(std::fs::write(&rota, b"esto no es una base sqlite"));
    let err = relay_log::version_esquema_en(&rota).expect_err("base ilegible");
    assert!(err.to_string().contains("rota.db"), "{err}");
}

/// A projection row seeded directly: `pr` registers the PR on the order.
fn pedido_proyectado(
    id: &str,
    ticket: &str,
    rama: &str,
    pr: Option<u64>,
) -> relay_core::estado::Pedido {
    let mut pedido = relay_core::estado::Pedido::nuevo(
        valor(relay_core::ids::PedidoId::nuevo(id.to_string())),
        valor(relay_core::ids::Ticket::nuevo(ticket.to_string())),
        rama.to_string(),
    );
    if let Some(pr) = pr {
        pedido.registrar_pr(valor(relay_core::ids::NumeroPr::nuevo(pr)));
    }
    pedido
}

#[test]
fn prs_of_ticket_reads_the_registered_pr_and_branch_from_the_projection() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let mut base = valor(conectar(&ruta_db(&raiz)));
    for pedido in [
        pedido_proyectado("T-1--PM-x--1", "T-1", "dev/T-1--PM-x--1", Some(277)),
        pedido_proyectado("T-1--PM-x--2", "T-1", "dev/T-1--PM-x--2", None),
        pedido_proyectado("T-2--PM-x--1", "T-2", "dev/T-2--PM-x--1", Some(99)),
    ] {
        let tx = valor(base.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate));
        valor(relay_log::guardar(&tx, &pedido, "2026-12-05T00:00:00Z"));
        valor(tx.commit());
    }
    let hallados = valor(relay_log::consultas::prs_of_ticket(&base, "T-1"));
    assert_eq!(
        hallados,
        vec![(
            "T-1--PM-x--1".to_string(),
            277,
            "dev/T-1--PM-x--1".to_string(),
            relay_core::estado::Estado::Alta,
        )],
        "only the order of the ticket that registers a PR"
    );
    assert_eq!(
        relay_log::prs_of_ticket_at(&raiz, "T-1"),
        hallados,
        "the _at reader answers the same from the inbox root"
    );
    let vacio = valor(tempdir());
    assert!(
        relay_log::prs_of_ticket_at(vacio.path(), "T-1").is_empty(),
        "without an event DB nothing is lent (and none is created)"
    );
}
