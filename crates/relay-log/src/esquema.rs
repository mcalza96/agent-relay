//! Esquema y apertura de `eventos.db` (SQLite WAL, escritor unico).
//!
//! Tablas: `eventos` (append-only, `origen UNIQUE`), `pedidos` (proyeccion) y
//! `outbox` (avisos idempotentes por `clave`). Ningun otro crate escribe aqui.
//!
//! The retired `obligaciones` table (COMPROMISO-C1B) is no longer created:
//! existing databases keep the orphan table as inert data; nothing migrates
//! or drops it. COMPROMISO-C2 renamed the commitments table in `conectar`
//! (idempotent ALTER TABLE … RENAME, before any versioned migration).
//!
//! `ticket`/`pr` son generadas e indexadas de `eventos`; `v_pedido`,
//! `v_ticket`, `v_pr` y `v_pendientes` listan sus columnas. `ESQUEMA` las
//! describe junto al DDL (el test falla si una columna no esta aqui).
//!
//! Versionado: `VERSION_ESQUEMA` (via `PRAGMA user_version`) es la unica
//! forma de cambiar vistas en adelante. `conectar` solo corre `migrar`
//! cuando la base trae una version menor; una base al dia se abre sin
//! escribir (sin transaccion, sin recrear vistas) para no competir por el
//! lock con el escritor unico. Para cambiar una vista, subir `VERSION_ESQUEMA`
//! y extender `migrar` con el cambio detras de un `if version < N`.
//! La version se escribe recien cuando la migracion de datos termino: una
//! pasada que falla (base ocupada) se reintenta en la proxima apertura.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::Error;

/// Version actual del esquema (`PRAGMA user_version`). Subirla es la unica
/// forma de cambiar vistas en adelante: `conectar` solo migra bases con una
/// version menor y `migrar` deja la base en esta version al terminar.
/// RELANZAR-MOTIVO raised it to 2 for `idx_recibos_causa` (the per-day cause
/// reader needs the index on already-created bases too).
/// FUENTE-UNICA-S6 raised it to 3 for the `sesiones` table (the session
/// registry leaves `.sesiones/registro.jsonl` for the event store).
/// FUENTE-UNICA-S7 raises it to 4 for `buzon_claves`, `aviso_dev` and
/// `estado_avisos` (the single notice outbox leaves `<pm>.avisos.db`,
/// `.lanzar/.aviso-dev` and `.sesiones/estado-avisos.jsonl` for the store).
/// FUENTE-UNICA-S8 raises it to 5 for the `lineas` table (opened PM lines
/// leave `.lineas/*.json`) and the generated `modo` column on `eventos`
/// (the gate mode is a column of the gate event row, not a loose JSON
/// field readers dig out of `datos`).
/// FUENTE-UNICA-S9 raises it to 6 for the `estado_residual` table (the
/// residual per-gestion state files — the away window, the macOS sleep
/// cache, the token-sample baseline — leave `.sesiones/` for the event
/// store through [`crate::estado`]).
/// EVENTOS-SIN-COPIAS raises it to 8: the trim of old fat events is a
/// versioned data migration too, and 7 was already written when its trailing
/// VACUUM could not finish on a live base. 8 re-runs the trim; the freed
/// pages are returned by `incremental_vacuum` on the next openings.
/// KERNEL-PASADA-ACOTADA raises it to 9 for `buzon_contador` (the next
/// `M-NNN` of a mailbox is one counter row, not a walk over its sent events)
/// and for the one-off dev-log retention of terminal requests.
pub const VERSION_ESQUEMA: i64 = 9;

/// Nombre del archivo bajo `<raiz de inbox>/.relay/`.
pub const NOMBRE_DB: &str = "eventos.db";

/// Una columna con su descripcion: vive junto al DDL para no desfasarse.
pub struct Columna(pub &'static str, pub &'static str);

/// Una tabla o vista con su descripcion y sus columnas.
pub struct Objeto(pub &'static str, pub &'static str, pub &'static [Columna]);

/// Tablas y vistas con cada columna descrita. `relay db esquema` (tajada B)
/// imprime esto; el test de cobertura falla si el DDL trae algo fuera de aqui.
pub const ESQUEMA: &[Objeto] = &[
    Objeto(
        "eventos",
        "hechos append-only",
        &[
            Columna("id", "orden de llegada"),
            Columna("pedido", "id del pedido"),
            Columna("intento", "intento emisor"),
            Columna("tipo", "variante del hecho"),
            Columna("datos", "hecho en JSON"),
            Columna("actor", "emisor"),
            Columna("ts", "RFC 3339 del motor"),
            Columna("origen", "origen unico"),
            Columna("ticket", "generada ($.ticket o pedido)"),
            Columna("pr", "generada ($.pr)"),
            Columna("modo", "generada ($.modo, gate rows)"),
        ],
    ),
    Objeto(
        "pedidos",
        "proyeccion actual",
        &[
            Columna("id", "pedido (PK)"),
            Columna("datos", "Pedido en JSON"),
            Columna("ts", "ultima transicion"),
        ],
    ),
    Objeto(
        "outbox",
        "avisos idempotentes",
        &[
            Columna("clave", "idempotencia (PK)"),
            Columna("destinatario", "destino"),
            Columna("cuerpo", "aviso en JSON"),
            Columna("entregado_ts", "NULL si pendiente"),
        ],
    ),
    Objeto(
        "buzon_claves",
        "mailbox idempotence keys (FUENTE-UNICA-S7: single outbox)",
        &[
            Columna("clave", "idempotencia (PK)"),
            Columna("buzon", "mailbox holding the id"),
            Columna("id", "stable M-NNN row"),
        ],
    ),
    Objeto(
        "buzon_contador",
        "last M-NNN number handed out per mailbox (KERNEL-PASADA-ACOTADA)",
        &[
            Columna("buzon", "mailbox (PK)"),
            Columna("ultimo", "highest number reserved so far"),
        ],
    ),
    Objeto(
        "aviso_dev",
        "finished devs already notified (FUENTE-UNICA-S7)",
        &[
            Columna("sesion", "session id (PK)"),
            Columna("ts", "when it was marked"),
        ],
    ),
    Objeto(
        "estado_avisos",
        "consultable estado notices (FUENTE-UNICA-S7: keyed by clase/objeto/head)",
        &[
            Columna("clase", "notice class (PK with objeto, head)"),
            Columna("objeto", "notified object (PK with clase, head)"),
            Columna("head", "notified head (PK with clase, objeto)"),
            Columna("texto", "notice text"),
            Columna("ticket", "ticket or NULL"),
            Columna("pr", "PR number or NULL"),
            Columna("ts", "when it was recorded"),
        ],
    ),
    Objeto(
        "compromiso",
        "open commitments",
        &[
            Columna("para", "buzon que responde"),
            Columna("id", "mensaje M-NNN"),
            Columna("de", "quien envio"),
            Columna("abierta_ts", "apertura"),
            Columna("cerrada_ts", "NULL si abierto"),
            Columna("cierre", "como cerro"),
            Columna("objeto", "pr:<n> o ticket:<id>"),
            Columna("desde", "eventos.id al abrir"),
            Columna("head", "head al abrir"),
            Columna("origen", "mensaje que abrio"),
            Columna("progreso_ts", "ultimo avance del objeto"),
            Columna("empujes", "empujes del escalon dev (COMPROMISO C3)"),
            Columna(
                "hechos",
                "producer facts JSON for siguiente (COMPROMISO C4)",
            ),
            Columna("huella", "push fingerprint (COMPROMISO C4)"),
            Columna("huella_n", "consecutive pushes with the same fingerprint"),
            Columna("huella_ts", "when the last fingerprint push was counted"),
            Columna("raiz", "generating mandate MD-N (COMPROMISO-C2)"),
            Columna(
                "vence_ts",
                "epoch seconds when the commitment next needs attention (quiet-since + plazo)",
            ),
        ],
    ),
    Objeto(
        "recibos",
        "compatibilidad",
        &[
            Columna("id", "pedido (PK)"),
            Columna("datos", "recibo en JSON"),
            Columna("huella", "FNV del texto"),
            Columna("sufijo", ".delivery u otro"),
            Columna("ts", "proyeccion"),
        ],
    ),
    Objeto(
        "sesiones",
        "session registry (FUENTE-UNICA-S6: replaces registro.jsonl)",
        &[
            Columna("sesion", "session id (PK with rol)"),
            Columna("rol", "role that launched (PK with sesion)"),
            Columna("hash", "tree hash at launch"),
            Columna("buzon", "mailbox, NULL for dev launches"),
            Columna("harness", "launching harness"),
            Columna("ts", "launch time"),
            Columna(
                "token",
                "agent token relay minted (survives /clear); NULL when unknown",
            ),
        ],
    ),
    Objeto(
        "estado_agente",
        "latest state each agent reported through its hooks (ESTADO-POR-HOOKS)",
        &[
            Columna("sesion", "provider session id (PK)"),
            Columna("estado", "working, idle, waiting or ended"),
            Columna("pid", "reporting agent process; NULL when unnamed"),
            Columna(
                "inicio",
                "start time of pid (epoch seconds); NULL when unread",
            ),
            Columna("ts", "report time"),
        ],
    ),
    Objeto(
        "lineas",
        "open PM lines (FUENTE-UNICA-S8: replaces .lineas/*.json)",
        &[
            Columna("nombre", "line name (PK)"),
            Columna("datos", "line record in JSON"),
            Columna("ts", "last update"),
        ],
    ),
    Objeto(
        "estado_residual",
        "residual .sesiones state (FUENTE-UNICA-S9)",
        &[
            Columna("clave", "state key (PK)"),
            Columna("datos", "state payload in JSON"),
            Columna("ts", "last update"),
        ],
    ),
    Objeto(
        "v_pedido",
        "linea del pedido",
        &[
            Columna("id", "evento"),
            Columna("pedido", "pedido"),
            Columna("ticket", "ticket"),
            Columna("intento", "intento"),
            Columna("tipo", "tipo del evento"),
            Columna("pr", "PR del evento"),
            Columna("actor", "quien emitio"),
            Columna("ts", "momento del hecho"),
            Columna("origen", "origen del hecho"),
        ],
    ),
    Objeto(
        "v_ticket",
        "eventos del ticket",
        &[
            Columna("evento_id", "evento"),
            Columna("pedido", "pedido"),
            Columna("ticket", "ticket"),
            Columna("intento", "intento"),
            Columna("tipo", "tipo del evento"),
            Columna("pr", "PR del evento"),
            Columna("actor", "quien emitio"),
            Columna("ts", "momento del hecho"),
            Columna("origen", "origen del hecho"),
            Columna("estado", "estado del pedido"),
        ],
    ),
    Objeto(
        "v_pr",
        "eventos de la PR",
        &[
            Columna("evento_id", "evento"),
            Columna("pedido", "pedido"),
            Columna("pr", "PR"),
            Columna("tipo", "tipo del evento"),
            Columna("actor", "quien emitio"),
            Columna("ts", "momento del hecho"),
            Columna("origen", "origen del hecho"),
        ],
    ),
    Objeto(
        "v_pendientes",
        "open commitments",
        &[
            Columna("para", "buzon que responde"),
            Columna("id", "mensaje M-NNN"),
            Columna("de", "quien envio"),
            Columna("abierta_ts", "apertura"),
            Columna("objeto", "pr o ticket"),
            Columna("desde", "eventos.id al abrir"),
            Columna("head", "head al abrir"),
        ],
    ),
];

/// Tablas frescas (`eventos` con `ticket`/`pr` generadas). La migracion
/// reejecuta los dos DDL sobre bases viejas: todo es `IF NOT EXISTS`.
const DDL_TABLAS: &str = "
CREATE TABLE IF NOT EXISTS eventos(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pedido TEXT NOT NULL,
  intento TEXT,
  tipo TEXT NOT NULL,
  datos TEXT NOT NULL,
  actor TEXT NOT NULL,
  ts TEXT NOT NULL,
  origen TEXT NOT NULL UNIQUE,
  ticket TEXT GENERATED ALWAYS AS (COALESCE(json_extract(datos, '$.ticket'), CASE WHEN instr(pedido, '--') > 0 THEN substr(pedido, 1, instr(pedido, '--') - 1) ELSE pedido END)) STORED,
  pr INTEGER GENERATED ALWAYS AS (COALESCE(CAST(json_extract(datos, '$.pr') AS INTEGER), CAST(json_extract(datos, '$.PrAbierta.pr') AS INTEGER))) STORED,
  modo TEXT GENERATED ALWAYS AS (json_extract(datos, '$.modo')) STORED
);
CREATE TABLE IF NOT EXISTS pedidos(
  id TEXT PRIMARY KEY,
  datos TEXT NOT NULL,
  ts TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS outbox(
  clave TEXT PRIMARY KEY,
  destinatario TEXT NOT NULL,
  cuerpo TEXT NOT NULL,
  entregado_ts TEXT
);
CREATE TABLE IF NOT EXISTS buzon_claves(
  clave TEXT PRIMARY KEY,
  buzon TEXT NOT NULL,
  id TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS buzon_contador(
  buzon TEXT PRIMARY KEY,
  ultimo INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS aviso_dev(
  sesion TEXT PRIMARY KEY,
  ts TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS estado_avisos(
  clase TEXT NOT NULL,
  objeto TEXT NOT NULL,
  head TEXT NOT NULL,
  texto TEXT NOT NULL,
  ticket TEXT,
  pr INTEGER,
  ts TEXT NOT NULL,
  PRIMARY KEY(clase, objeto, head)
);
CREATE TABLE IF NOT EXISTS compromiso(
  para TEXT NOT NULL,
  id TEXT NOT NULL,
  de TEXT NOT NULL,
  abierta_ts TEXT NOT NULL,
  cerrada_ts TEXT,
  cierre TEXT,
  objeto TEXT,
  desde INTEGER NOT NULL DEFAULT 0,
  head TEXT,
  origen TEXT,
  progreso_ts TEXT,
  empujes INTEGER NOT NULL DEFAULT 0,
  hechos TEXT,
  huella TEXT,
  huella_n INTEGER NOT NULL DEFAULT 0,
  huella_ts TEXT,
  raiz TEXT,
  vence_ts INTEGER,
  PRIMARY KEY(para, id)
);
CREATE TABLE IF NOT EXISTS recibos(
  id TEXT PRIMARY KEY,
  datos TEXT NOT NULL,
  huella TEXT NOT NULL,
  sufijo TEXT NOT NULL,
  ts TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sesiones(
  sesion TEXT NOT NULL,
  rol TEXT NOT NULL,
  hash TEXT,
  buzon TEXT,
  harness TEXT,
  ts TEXT NOT NULL,
  token TEXT,
  PRIMARY KEY(sesion, rol)
);
CREATE TABLE IF NOT EXISTS lineas(
  nombre TEXT PRIMARY KEY,
  datos TEXT NOT NULL,
  ts TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS estado_residual(
  clave TEXT PRIMARY KEY,
  datos TEXT NOT NULL,
  ts TEXT NOT NULL
);
";

/// Indices nuevos (`ticket`/`pr` generadas, `(pedido, ts)`, `(tipo, ts)`)
/// mas RUST-67. `idx_eventos_pedido` queda absorbido y se retira.
const DDL_INDICES: &str = "
CREATE INDEX IF NOT EXISTS idx_eventos_pedido_ts ON eventos(pedido, ts);
CREATE INDEX IF NOT EXISTS idx_eventos_tipo_ts ON eventos(tipo, ts);
CREATE INDEX IF NOT EXISTS idx_eventos_ticket ON eventos(ticket);
CREATE INDEX IF NOT EXISTS idx_eventos_pr ON eventos(pr);
CREATE INDEX IF NOT EXISTS idx_eventos_modo ON eventos(tipo, modo, ts);
DROP INDEX IF EXISTS idx_eventos_pedido;
-- RUST-67: las consultas leen la proyeccion sin barrerla. Cada indice cubre
-- una consulta (`EXPLAIN QUERY PLAN` en `tests/consultas.rs`): igualdad de
-- sufijo mas expresion para no tocar mas de O(resultado) filas.
CREATE INDEX IF NOT EXISTS idx_recibos_pr
  ON recibos(sufijo, json_extract(datos, '$.pr'), json_extract(datos, '$.status'));
CREATE INDEX IF NOT EXISTS idx_recibos_estado
  ON recibos(sufijo, json_extract(datos, '$.status'));
CREATE INDEX IF NOT EXISTS idx_recibos_linea
  ON recibos(sufijo, json_extract(datos, '$.linea'), json_extract(datos, '$.status'));
-- RELANZAR-MOTIVO: `cause_counts_by_day` counts `causa` under any live
-- suffix, so the expression index keeps the reader from sweeping the table.
CREATE INDEX IF NOT EXISTS idx_recibos_causa
  ON recibos(json_extract(datos, '$.causa'));
";

/// Vistas estables: columnas explicitas para que un cambio en las tablas no
/// las mueva (lo clava el test de columnas).
const DDL_VISTAS: &str = "
CREATE VIEW v_pedido AS SELECT id, pedido, ticket, intento, tipo, pr, actor, ts, origen FROM eventos;
CREATE VIEW v_ticket AS SELECT e.id AS evento_id, e.pedido AS pedido, e.ticket AS ticket, e.intento AS intento, e.tipo AS tipo, e.pr AS pr, e.actor AS actor, e.ts AS ts, e.origen AS origen, json_extract(p.datos, '$.estado') AS estado FROM eventos e LEFT JOIN pedidos p ON p.id = e.pedido;
CREATE VIEW v_pr AS SELECT e.id AS evento_id, e.pedido AS pedido, e.pr AS pr, e.tipo AS tipo, e.actor AS actor, e.ts AS ts, e.origen AS origen FROM eventos e WHERE e.pr IS NOT NULL;
CREATE VIEW v_pendientes AS SELECT para, id, de, abierta_ts, objeto, desde, head FROM compromiso WHERE cerrada_ts IS NULL;
";

/// Borra las vistas para recrearlas (su definicion puede haber cambiado).
const DROP_VISTAS: &str = "DROP VIEW IF EXISTS v_pedido; DROP VIEW IF EXISTS v_ticket; DROP VIEW IF EXISTS v_pr; DROP VIEW IF EXISTS v_pendientes;";

/// `eventos` para reconstruir una base vieja (misma definicion que en `DDL`,
/// con otro nombre: SQLite no deja añadir una STORED con ALTER).
const DDL_EVENTOS_NUEVA: &str = "CREATE TABLE eventos_nueva(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pedido TEXT NOT NULL,
  intento TEXT,
  tipo TEXT NOT NULL,
  datos TEXT NOT NULL,
  actor TEXT NOT NULL,
  ts TEXT NOT NULL,
  origen TEXT NOT NULL UNIQUE,
  ticket TEXT GENERATED ALWAYS AS (COALESCE(json_extract(datos, '$.ticket'), CASE WHEN instr(pedido, '--') > 0 THEN substr(pedido, 1, instr(pedido, '--') - 1) ELSE pedido END)) STORED,
  pr INTEGER GENERATED ALWAYS AS (COALESCE(CAST(json_extract(datos, '$.pr') AS INTEGER), CAST(json_extract(datos, '$.PrAbierta.pr') AS INTEGER))) STORED,
  modo TEXT GENERATED ALWAYS AS (json_extract(datos, '$.modo')) STORED
);";

/// Columnas actuales de `tabla`, generadas incluidas (`table_xinfo`).
fn columnas(base: &Connection, tabla: &str) -> Result<Vec<String>, Error> {
    let consulta = format!("SELECT name FROM pragma_table_xinfo('{tabla}')");
    let mut stmt = base.prepare(&consulta)?;
    let filas = stmt.query_map([], |fila| fila.get(0))?;
    filas
        .collect::<Result<Vec<String>, _>>()
        .map_err(Error::Sql)
}

/// Lleva una base vieja al esquema actual: reconstruye `eventos` si le
/// faltan las generadas, asegura indices y recrea las vistas. Idempotente.
/// No fija `user_version`: `conectar` lo hace cuando la migracion de datos
/// tambien termino, asi una pasada fallida se reintenta.
pub(crate) fn migrar(base: &mut Connection) -> Result<(), Error> {
    let cols = columnas(base, "eventos")?;
    let completa = ["ticket", "pr", "modo"]
        .iter()
        .all(|c| cols.iter().any(|x| x == c));
    let existe: i64 = base.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'eventos'",
        [],
        |fila| fila.get(0),
    )?;
    let tx = base.transaction()?;
    tx.execute_batch(DROP_VISTAS)?;
    if !completa && existe > 0 {
        tx.execute_batch("DROP TABLE IF EXISTS eventos_nueva;")?;
        tx.execute_batch(DDL_EVENTOS_NUEVA)?;
        tx.execute_batch(
            "INSERT INTO eventos_nueva(id, pedido, intento, tipo, datos, actor, ts, origen)
             SELECT id, pedido, intento, tipo, datos, actor, ts, origen FROM eventos;
             DROP TABLE eventos;
             ALTER TABLE eventos_nueva RENAME TO eventos;",
        )?;
    }
    tx.execute_batch(DDL_TABLAS)?;
    tx.execute_batch(DDL_INDICES)?;
    tx.execute_batch(DDL_VISTAS)?;
    tx.commit()?;
    Ok(())
}

/// `<raiz de inbox>/.relay/eventos.db`.
#[must_use]
pub fn ruta_db(raiz_inbox: &Path) -> PathBuf {
    raiz_inbox.join(".relay").join(NOMBRE_DB)
}

/// Inbox root owning `ruta`: the grandparent when the database sits in
/// `<inbox>/.relay/`, else the parent directory.
fn raiz_de_ruta(ruta: &Path) -> &Path {
    match ruta.parent() {
        Some(padre) if padre.file_name().and_then(|n| n.to_str()) == Some(".relay") => {
            padre.parent().unwrap_or(padre)
        }
        Some(padre) => padre,
        None => ruta,
    }
}

/// How long a writer waits for the other one: two writers take turns on
/// the event store, and a Windows CI disk can hold the write lock past the
/// old 5 s (antivirus scanning the WAL), which surfaced as «database is
/// locked». A real deadlock still fails, only later.
pub const ESPERA_ESCRITURA: std::time::Duration = std::time::Duration::from_secs(30);

/// Abre (o crea) la base en modo WAL con espera ante contienda.
///
/// `busy_timeout` hace que dos escritores se turnen en vez de fallar al
/// primer `SQLITE_BUSY`: el criterio de 2×500 hilos se apoya en esto mas
/// `BEGIN IMMEDIATE` en `registrar`.
///
/// Fail-closed: the owning root must look like an inbox
/// (`relay_core::inbox::not_inbox_reason`); otherwise no directory and no
/// database file is created and the error names the root.
pub fn conectar(ruta: &Path) -> Result<Connection, Error> {
    let raiz = raiz_de_ruta(ruta);
    if let Some(motivo) = relay_core::inbox::not_inbox_reason(raiz) {
        return Err(Error::NoInbox {
            ruta: raiz.display().to_string(),
            motivo,
        });
    }
    if let Some(padre) = ruta.parent() {
        std::fs::create_dir_all(padre).map_err(|e| Error::Io {
            ruta: padre.display().to_string(),
            motivo: e.to_string(),
        })?;
    }
    let existia = ruta.is_file();
    let mut base = Connection::open(ruta)?;
    base.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         PRAGMA cache_size=-512;
         PRAGMA mmap_size=0;
         PRAGMA journal_size_limit=4194304;",
    )?;
    base.busy_timeout(ESPERA_ESCRITURA)?;
    // Only the installed relay migrates a live database: a binary built
    // from a branch would otherwise apply its unmerged schema (and its
    // `VACUUM`) to the shared store before any gate or merge saw it.
    let version: i64 = base.query_row("PRAGMA user_version", [], |fila| fila.get(0))?;
    if existia && version < VERSION_ESQUEMA && !puede_migrar(ruta) {
        return Err(migracion_ajena(ruta, version));
    }
    // COMPROMISO-C2: the commitments table takes its new name on every
    // connect, before any migration can create an empty table beside the
    // old one. Idempotent: only a lone pre-rename table is renamed; an
    // up-to-date database is opened without writes.
    let hay: Vec<String> = {
        let mut stmt = base.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('encargos', 'compromiso')",
        )?;
        let filas = stmt.query_map([], |f| f.get::<_, String>(0))?;
        filas.collect::<Result<Vec<_>, _>>()?
    };
    if hay.iter().any(|n| n == "encargos") && !hay.iter().any(|n| n == "compromiso") {
        base.execute_batch("ALTER TABLE encargos RENAME TO compromiso;")?;
    }
    if version < VERSION_ESQUEMA {
        migrar(&mut base)?;
        crate::reducir::reducir(&mut base)?;
        if version < 9 {
            crate::retencion::migrar_logs(&base, raiz)?;
        }
        base.execute_batch(&format!("PRAGMA user_version = {VERSION_ESQUEMA}"))?;
    }
    crate::compromiso::migrar(&base)?;
    crate::sesiones::migrar(&base)?;
    crate::estado_agente::migrar(&base)?;
    if !existia || puede_migrar(ruta) {
        activar_vacio_incremental(&base);
    }
    Ok(base)
}

/// Whether this process may migrate the existing database at `ruta`: the
/// installed relay (under [`relay_core::fs::skill_dir`]) always may; any
/// other binary only on a database under the system temp dir, where tests
/// build their stores. Unknown paths fail closed.
fn puede_migrar(ruta: &Path) -> bool {
    let real = |p: &Path| relay_core::fs::canonical(p).ok();
    migra(
        relay_core::entorno::exe_actual()
            .and_then(|e| real(&e))
            .as_deref(),
        real(&relay_core::fs::skill_dir()).as_deref(),
        real(ruta).as_deref(),
        real(&std::env::temp_dir()).as_deref(),
    )
}

/// The rule of [`puede_migrar`] over resolved paths (`None`: unknown).
fn migra(exe: Option<&Path>, skill: Option<&Path>, db: Option<&Path>, tmp: Option<&Path>) -> bool {
    let instalado = exe.zip(skill).is_some_and(|(e, s)| e.starts_with(s));
    let de_prueba = db.zip(tmp).is_some_and(|(d, t)| d.starts_with(t));
    instalado || de_prueba
}

fn migracion_ajena(ruta: &Path, version: i64) -> Error {
    Error::MigracionAjena {
        ruta: ruta.display().to_string(),
        version,
        esperada: VERSION_ESQUEMA,
        instalado: relay_core::fs::ruta_programa_instalado(&relay_core::fs::skill_dir())
            .display()
            .to_string(),
        exe: relay_core::entorno::exe_actual()
            .map(|e| e.display().to_string())
            .unwrap_or_default(),
    }
}

/// Free pages (4 KiB each, so 4 MiB) a connect tolerates before it
/// reclaims them with `incremental_vacuum`.
const LIBRES_MINIMAS: i64 = 1024;

/// EVENTOS-RETENCION: turns on `auto_vacuum=INCREMENTAL` once on a database
/// created without it (the mode only takes effect after a `VACUUM`). Best
/// effort: a busy database keeps its mode and the next connect retries.
/// Then returns the pages a trim left on the freelist (EVENTOS-SIN-COPIAS):
/// `incremental_vacuum` needs no exclusive lock, unlike the full `VACUUM`
/// that used to fail on the live base. Only past [`LIBRES_MINIMAS`]: the
/// reclaim takes the write lock, and every connect of the installed relay
/// runs here, so a few stray free pages never turn an open into a write.
fn activar_vacio_incremental(base: &Connection) {
    let modo: i64 = base
        .query_row("PRAGMA auto_vacuum", [], |f| f.get(0))
        .unwrap_or(2);
    if modo != 2 {
        let _ = base.execute_batch("PRAGMA auto_vacuum = INCREMENTAL; VACUUM;");
    }
    let libres: i64 = base
        .query_row("PRAGMA freelist_count", [], |f| f.get(0))
        .unwrap_or(0);
    if libres > LIBRES_MINIMAS {
        let _ = crate::reducir::vaciar_libre(base);
    }
}

/// The one read-only open of the store at `ruta` (`ruta_db` of the inbox
/// root): the file must already exist (readers never create, migrate nor
/// write), `query_only` on top of the read-only flag, and a busy wait so a
/// reader takes its turn behind the writer instead of failing. Writers go
/// through [`conectar`]; no other crate opens the store.
pub fn abrir_lectura(ruta: &Path) -> Result<Connection, Error> {
    if !ruta.is_file() {
        return Err(Error::Io {
            ruta: ruta.display().to_string(),
            motivo: "no store yet".into(),
        });
    }
    let base = Connection::open_with_flags(ruta, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    base.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=5000;")?;
    Ok(base)
}

/// `PRAGMA user_version` of the store at `ruta`, read through
/// [`abrir_lectura`] so the check neither creates nor migrates the
/// base (`relay update --rollback` asks before reopening it with an
/// older program, UPDATE-COMPLETO). `Ok(None)` only when no store
/// file is present; a store that exists but cannot be read is an
/// error naming `ruta`, never a silent absence.
pub fn version_esquema_en(ruta: &Path) -> Result<Option<i64>, Error> {
    if !ruta.is_file() {
        return Ok(None);
    }
    let envuelve = |e: Error| Error::Io {
        ruta: ruta.display().to_string(),
        motivo: e.to_string(),
    };
    let base = abrir_lectura(ruta).map_err(envuelve)?;
    let version = base
        .query_row("PRAGMA user_version", [], |fila| fila.get(0))
        .map_err(|e| envuelve(Error::Sql(e)))?;
    Ok(Some(version))
}

/// Opens the DB at `ruta` only when the file already exists (FUENTE-UNICA-R3:
/// readers never create the base, so a fresh inbox or a file-only fixture
/// answers `None` and the caller falls back to the relay-log file readers).
/// `ruta` is the DB path itself (`ruta_db` of the inbox root).
pub fn connect_if_present(ruta: &Path) -> Option<Connection> {
    if !ruta.is_file() {
        return None;
    }
    conectar(ruta).ok()
}

#[cfg(test)]
mod migra_tests {
    use super::migra;
    use std::path::Path;

    #[test]
    fn only_the_installed_relay_or_a_temp_store_migrates() {
        let skill = Some(Path::new("/h/.claude/skills/sk"));
        let tmp = Some(Path::new("/private/var/folders/x/T"));
        let vivo = Some(Path::new("/h/gestion/inbox/.relay/eventos.db"));
        let rama =
            relay_core::fs::worktrees_root(Path::new("/h/p")).join("dev-1/target/debug/relay");
        let rama = Some(rama.as_path());
        let instalado = Some(Path::new("/h/.claude/skills/sk/bin/relay"));
        assert!(
            migra(instalado, skill, vivo, tmp),
            "the installed relay migrates the live store"
        );
        assert!(
            !migra(rama, skill, vivo, tmp),
            "a branch build never migrates the live store"
        );
        let prueba = Some(Path::new(
            "/private/var/folders/x/T/.tmpA/inbox/.relay/eventos.db",
        ));
        assert!(
            migra(rama, skill, prueba, tmp),
            "tests migrate their own temp stores"
        );
        assert!(!migra(None, None, vivo, None), "unknown paths fail closed");
    }
}
