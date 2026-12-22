//! Registro de eventos append-only (epic-rust, `MODULOS.md` §2.1).
//!
//! `relay-log` es el unico escritor de `<raiz de inbox>/.relay/eventos.db`
//! (SQLite WAL). `registrar` abre `BEGIN IMMEDIATE`, lee la proyeccion, llama
//! a `relay_core::aplicar` y en la misma transaccion inserta el evento,
//! actualiza la proyeccion y deja los avisos en `outbox` (`INSERT OR IGNORE`).
//! Un rechazo revierte todo: no queda ninguna fila nueva.
//!
//! Reserva M-26/M-95: el latido del check tiene su tipo propio
//! (`TIPO_LATIDO_CHECK`) y su propia entrada (`registrar_latido`), que no toca
//! la proyeccion. El check nunca depende de las vueltas del fondo; RUST-22
//! consume ese evento.
#![forbid(unsafe_code)]

pub mod acotar;
pub mod aviso;
pub mod buzon;
pub mod causa_derivada;
pub mod compromiso;
pub mod consultas;
pub mod decision;
pub mod esquema;
pub mod estado;
pub mod estado_agente;
pub mod gate;
pub mod importar;
pub mod importar_chain;
mod importar_derivar;
pub mod mandato;
pub mod merge_auto;
pub mod notice;
pub mod objeto;
pub mod origen;
pub mod proyeccion;
pub mod proyectar_recibo;
mod reducir;
pub mod registrar;
pub mod relaunch_cause;
pub mod retencion;
pub mod retiro;
pub mod sesiones;

pub use consultas::{
    aprobaciones, aprobada_cubre, begin_launches_pass, delivery_rows, detenido_at,
    detenido_ticket_at, end_launches_pass, firmas, firmas_todas, gate_rows, gate_rows_modo,
    gate_rows_resumen, gate_rows_resumen_tras, head_vigente, head_vigente_at, huellas_recibos,
    ids_eventos, ids_recibos, lanzamientos, lanzamientos_todos, launch_read_count, launches_at,
    linea_pedido, mergeada_registrada, pedidos_de_pr, pendientes_de, prs_of_ticket,
    prs_of_ticket_at, queue_rows, registered_pr_at, reset_launch_read_counts, resumen_pr,
    resumen_ticket, rojos_merge, row_suffix, row_ts, sesiones, sesiones_todas, tickets_desde,
    ultimo_evento, ultimo_gate_terminado, ultimo_id_evento, vivos, QueueRow, RegisteredPr,
};
pub use decision::{latest_ticket_decisions, record_ticket_decision, TicketDecision};
pub use esquema::{abrir_lectura, conectar, connect_if_present, ruta_db, version_esquema_en};
pub use importar::{importar, importar_recibo, importar_seco, Informe, SinMapear};
pub use origen::Origen;
pub use proyeccion::{guardar, leer, sembrar};
pub use proyectar_recibo::{
    live_receipt_path, mostrar_recibo, mostrar_recibos, mostrar_todos, proyectos_cola, queue_at,
    queue_at_strict, queue_entry_at, queue_sustains, receipt_at, receipt_at_en, receipts_at,
    receipts_at_strict, receipts_with_path_at, receipts_with_paths, recibos_cerrados_con_ruta,
    recibos_con_ruta, recibos_de_pasada_con_ruta, recibos_vivos_con_ruta, show_deliveries,
    show_queue, verificar, Informe as InformeVerificacion, QueueEntry, CLAIM_SUFFIX,
    DELIVERY_SUFFIX, DISCARDED_SUFFIX,
};
pub use registrar::{registrar, registrar_latido, registrar_recibo, registrar_recibo_con_quitar};
pub use relaunch_cause::{
    discard_usage, launch_usage, parse_revision_cause, review_usage, revision_choice_syntax,
    REVISION_CAUSES,
};

/// Tipo reservado al latido del check (M-26/M-95, BUGS.md).
///
/// Ningun evento del fondo usa este tipo y `registrar` lo rechaza: el latido
/// entra solo por `registrar_latido`, sin pasar por la tabla de transiciones.
pub const TIPO_LATIDO_CHECK: &str = "check.tick";

/// Canonical UTC stamp for a written `ts`: the one normalizer lives in
/// `relay_core::tiempo::utc`, so no writer stores the machine's local
/// offset. An unparseable legacy stamp passes through unchanged (history
/// keeps its text and readers normalize it).
#[must_use]
pub fn ts_utc(texto: &str) -> String {
    relay_core::tiempo::utc(texto).unwrap_or_else(|| texto.to_string())
}

/// ¿Es un tipo reservado (hoy solo el latido del check)?
#[must_use]
pub fn es_reservado(tipo: &str) -> bool {
    tipo == TIPO_LATIDO_CHECK
}

/// Lo que puede fallar al registrar o leer (biblioteca: `thiserror`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// SQLite (apertura, transaccion, SQL).
    #[error("sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    /// E/S al crear la carpeta de la base.
    #[error("E/S en {ruta}: {motivo}")]
    Io { ruta: String, motivo: String },
    /// La tabla rechazo el evento: la transaccion se revierte sin filas.
    #[error("el evento fue rechazado: {0}")]
    Rechazo(#[from] relay_core::transicion::Rechazo),
    /// La proyeccion cambio desde la foto `--esperado` (igual que Python).
    #[error("el recibo cambió durante la transición; reintenta")]
    ReciboCambiado,
    /// Sin proyeccion y sin genesis: el primer evento debe ser `Lanzado`.
    #[error("pedido desconocido: {0}")]
    SinBase(String),
    /// El fondo intento usar un tipo reservado (latido del check).
    #[error("tipo reservado para el latido del check: {0}")]
    TipoReservado(String),
    /// El evento o la proyeccion no serializa a JSON.
    #[error("JSON: {motivo}")]
    Json { motivo: String },
    /// Una línea legacy no pudo mapearse: va al informe, nunca se adivina.
    #[error("importar {origen}: {motivo}")]
    Importacion { origen: String, motivo: String },
    /// The owning root is not an inbox root: nothing was created.
    #[error("not an inbox root: {ruta}: {motivo}")]
    NoInbox { ruta: String, motivo: String },
    /// A binary other than the installed skill found an existing database
    /// at an older schema: migrating it would apply unmerged code to the
    /// live store, so nothing was written.
    #[error(
        "schema {version} at {ruta} needs migration to {esperada}, but only the installed \
         relay ({instalado}) migrates an existing database; this is {exe}"
    )]
    MigracionAjena {
        ruta: String,
        version: i64,
        esperada: i64,
        instalado: String,
        exe: String,
    },
    /// A live receipt write that needs more than one transition from the
    /// stored state, or whose single transition lacks a required field in
    /// the document: nothing was written. Carries the order, the stored
    /// state and the requested state (CONS-MAQUINA R2, fail-closed).
    #[error("el recibo de {pedido} no puede pasar de {vigente} a {destino}: {motivo}")]
    ReceiptJump {
        pedido: String,
        vigente: String,
        destino: String,
        motivo: String,
    },
}

/// The event store of the gestion or inbox at `root`, when it exists: the
/// one opener every root-keyed reader shares.
#[must_use]
pub fn connection_for(root: &std::path::Path) -> Option<rusqlite::Connection> {
    let inbox = relay_core::inbox::resolve_inbox(root);
    connect_if_present(&ruta_db(&inbox))
}
