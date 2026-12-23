//! Keys nobody reads anymore: one list ([`RETIRED_KEYS`]).
//!
//! Both readers drop them from every file before parsing, so a project or a
//! machine that still declares one keeps loading. [`retired_notice`] names
//! them for the commands that inspect a project.

use std::path::Path;

use crate::proyecto::{leer_archivo_con_retiradas, Tabla, RUTA_CONFIG, RUTA_LOCAL};

/// Dotted paths no reader has; a table goes with everything under it.
pub const RETIRED_KEYS: [&str; 43] = [
    "app",
    "compartidos",
    "gate_reglas",
    "gate_siempre",
    "gate_sin",
    "lineas",
    "lote",
    "preview_env",
    "registros_por_linea",
    "regla",
    "relay",
    "roles.patrulla",
    "topes.activos_min",
    "topes.al_dueno_min",
    "topes.aviso_pm_sin_leer_min",
    "topes.barrido_intervalo_s",
    "topes.bloqueo_stale_min",
    "topes.caza_max_dia",
    "topes.cita_minima",
    "topes.cupo_ocioso_min",
    "topes.delta_max_filas",
    "topes.dp_atasco_wakes",
    "topes.dp_enjambre_min",
    "topes.dp_po_tecnica_min",
    "topes.dp_stop_min",
    "topes.frontera_lineas",
    "topes.gate_p90_s",
    "topes.gracia_cierre_min",
    "topes.idle_s",
    "topes.inactividad_min",
    "topes.kick_intervalo_s",
    "topes.main_rojo_min",
    "topes.panel_prs_n",
    "topes.pausa_alerta_s",
    "topes.pausa_idle_s",
    "topes.recent_ms",
    "topes.reglas_entrega_s",
    "topes.stale_s",
    "topes.ticket_p90_s",
    "topes.vigia_corte_gracia_s",
    "topes.vigia_huella_mb",
    "topes.vigia_intervalo_s",
    "topes.vigia_lento_s",
];

/// Takes the retired keys out of one file's table and returns the ones it
/// declared.
pub(crate) fn take(table: &mut Tabla) -> Vec<&'static str> {
    RETIRED_KEYS
        .into_iter()
        .filter(|path| remove(table, path))
        .collect()
}

fn remove(table: &mut Tabla, path: &str) -> bool {
    match path.split_once('.') {
        None => table.remove(path).is_some(),
        Some((key, below)) => table
            .get_mut(key)
            .and_then(toml::Value::as_table_mut)
            .is_some_and(|inner| remove(inner, below)),
    }
}

/// One line naming the retired keys the files of `project` still declare,
/// with the file of each; `None` when there are none. A file that does not
/// read is skipped: its error belongs to the reader.
#[must_use]
pub fn retired_notice(project: &Path) -> Option<String> {
    let declared: Vec<String> = [RUTA_CONFIG, RUTA_LOCAL]
        .into_iter()
        .filter_map(|file| {
            let (_, keys) = leer_archivo_con_retiradas(&project.join(file)).ok()??;
            (!keys.is_empty()).then(|| format!("{file}: {}", keys.join(", ")))
        })
        .collect();
    (!declared.is_empty()).then(|| {
        format!(
            "[aviso] retired keys, ignored (nothing reads them; delete them): {}",
            declared.join("; ")
        )
    })
}
