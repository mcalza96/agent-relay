//! Umbrales del proyecto (`[topes]`): defaults con aviso y caída al default.
//!
//! Espejo de `scripts/core/thresholds.py`: los defaults viven en una sola
//! tabla ([`Topes::default`], igual que `POR_DEFECTO`) y `[topes]` solo los
//! ajusta. Un valor inválido avisa por stderr y cae al default, igual que
//! Python; una clave desconocida falla (M-56: un campo mal escrito no pasa
//! en silencio). Nada de `std::env`: el TOML ya parseado entra por valor.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Origen que nombra el aviso, igual que Python (`contrato.RUTA_CONFIG`).
pub const RUTA_TOPES: &str = ".agent-relay/proyecto.toml";

/// Línea quieta, minutos (`thresholds.LINEA_QUIETA_MIN`): constante de
/// máquina, no clave de `[topes]`. Hogar único en Rust (M-92714): los
/// puertos la importan de aquí en vez de congelar cada uno su copia.
pub const LINEA_QUIETA_MIN: f64 = 30.0;

/// Default free-disk floor (GB) under which no gate compiles nor dev starts.
pub const DISCO_MIN_GB: f64 = 20.0;

/// Free-disk floor of this machine: `[topes] gate_disco_min_gb` of the
/// machine config, else [`DISCO_MIN_GB`]. Single owner (GATE-DISCO-AISLADO):
/// the gate, the launcher and the daily notice read this one function.
#[must_use]
pub fn disco_min_gb() -> f64 {
    disco_min_gb_en(relay_core::entorno::agent_relay_dir().as_deref())
}

/// [`disco_min_gb`] with the machine dir injected (tests).
#[must_use]
pub fn disco_min_gb_en(dir: Option<&Path>) -> f64 {
    dir.and_then(|d| crate::tope_maquina_en(d, "gate_disco_min_gb"))
        .filter(|gb| *gb > 0.0)
        .unwrap_or(DISCO_MIN_GB)
}

/// Umbrales efectivos: defaults históricos salvo lo declarado en `[topes]`.
///
/// Cada campo lleva su default de `POR_DEFECTO`; la deserialización es total
/// salvo clave desconocida (falla) para igualar a `thresholds.leer`.
#[derive(Debug, Clone, PartialEq, JsonSchema)]
pub struct Topes {
    pub ocupada_frescura_s: f64,
    pub idle_s: f64,
    pub stale_s: f64,
    pub recent_ms: f64,
    pub job_tope_ms: f64,
    pub inactividad_min: f64,
    pub bloqueo_stale_min: f64,
    pub detenido_min: f64,
    pub pausa_idle_s: f64,
    pub pausa_alerta_s: f64,
    pub gracia_cierre_min: f64,
    pub gate_tope_s: f64,
    pub reglas_entrega_s: f64,
    pub aviso_ventana_s: f64,
    pub ventana_wake_s: f64,
    pub ticket_p90_s: f64,
    pub gate_p90_s: f64,
    pub cita_minima: f64,
    pub activos_min: f64,
    pub dp_stop_min: f64,
    pub dp_po_tecnica_min: f64,
    pub dp_enjambre_min: f64,
    pub dp_atasco_min: f64,
    pub dp_atasco_wakes: f64,
    pub dp_turno_sin_tokens_s: f64,
    pub busy_largo_min: f64,
    pub po_espera_min: f64,
    pub cupo_ocioso_min: f64,
    pub dp_tope_reenvios: f64,
    pub dp_aviso_max_mensajes: f64,
    pub dp_aviso_max_chars: f64,
    pub pm_compactar_tokens: f64,
    pub pm_rotar_tokens: f64,
    pub al_dueno_min: f64,
    pub main_rojo_min: f64,
    pub frontera_lineas: f64,
    pub caza_max_dia: f64,
    pub delta_max_filas: f64,
    pub pt_fallos_max: f64,
    pub pt_test_max_s: f64,
    pub vigia_intervalo_s: f64,
    pub vigia_corte_gracia_s: f64,
    pub vigia_huella_mb: f64,
    pub aviso_pm_sin_leer_min: f64,
    pub pm_vivo_min: f64,
    pub vigia_lento_s: f64,
    /// Minutes of model silence before the watcher's one notice of the
    /// stretch (DEV-VIDA-INTENTO point 1): silence never interrupts.
    pub vigia_silencio_modelo_min: f64,
    pub barrido_intervalo_s: f64,
    pub kick_intervalo_s: f64,
    pub gate_disco_min_gb: f64,
    /// Hours before an orphan build dir in temp goes (`tmp_huerfano_h`):
    /// machine config key, default below. Renamed from the key so the
    /// identifier stays English; serde keeps the wire name.
    #[serde(rename = "tmp_huerfano_h")]
    pub tmp_orphan_h: f64,
    pub relay_procesos_alarma: f64,
    pub pr_quieta_min: f64,
    /// Merged PRs shown per project in the panel efficiency block.
    pub panel_prs_n: f64,
    /// Grace after a delivery before an idle, still-live dev is stopped
    /// (DEV-VIDA-INTENTO point 2), in seconds.
    pub cierre_entrega_s: f64,
    /// Hard cap of one attempt (`lanzado`) without real progress before it
    /// fails, frees its slot and escalates (DEV-VIDA-INTENTO point 4), in
    /// seconds.
    pub intento_tope_s: f64,
}

impl Default for Topes {
    /// `POR_DEFECTO` de `thresholds.py`: valores históricos, sin decisión nueva.
    fn default() -> Self {
        Self {
            ocupada_frescura_s: 900.0,
            idle_s: 1200.0,
            stale_s: 43200.0,
            recent_ms: 1800000.0,
            job_tope_ms: 1800000.0,
            inactividad_min: 60.0,
            bloqueo_stale_min: 10.0,
            detenido_min: 30.0,
            pausa_idle_s: 300.0,
            pausa_alerta_s: 900.0,
            gracia_cierre_min: 30.0,
            gate_tope_s: 900.0,
            reglas_entrega_s: 120.0,
            aviso_ventana_s: 120.0,
            ventana_wake_s: 300.0,
            ticket_p90_s: 0.0,
            gate_p90_s: 0.0,
            cita_minima: 20.0,
            activos_min: 10.0,
            dp_stop_min: 30.0,
            dp_po_tecnica_min: 60.0,
            dp_enjambre_min: 10.0,
            dp_atasco_min: 15.0,
            dp_atasco_wakes: 3.0,
            dp_turno_sin_tokens_s: 300.0,
            busy_largo_min: 20.0,
            po_espera_min: 10.0,
            cupo_ocioso_min: 10.0,
            dp_tope_reenvios: 5.0,
            dp_aviso_max_mensajes: 10.0,
            dp_aviso_max_chars: 8000.0,
            pm_compactar_tokens: 120000.0,
            pm_rotar_tokens: 150000000.0,
            al_dueno_min: 10.0,
            main_rojo_min: 10.0,
            frontera_lineas: 0.0,
            caza_max_dia: 1.0,
            delta_max_filas: 200.0,
            pt_fallos_max: 0.0,
            pt_test_max_s: 10.0,
            vigia_intervalo_s: 60.0,
            vigia_corte_gracia_s: 300.0,
            vigia_huella_mb: 2048.0,
            aviso_pm_sin_leer_min: 30.0,
            pm_vivo_min: 10.0,
            vigia_lento_s: 2.0,
            vigia_silencio_modelo_min: 10.0,
            barrido_intervalo_s: 120.0,
            kick_intervalo_s: 300.0,
            gate_disco_min_gb: 20.0,
            tmp_orphan_h: 6.0,
            relay_procesos_alarma: 200.0,
            pr_quieta_min: 30.0,
            panel_prs_n: 10.0,
            cierre_entrega_s: 120.0,
            intento_tope_s: 21600.0,
        }
    }
}

/// Claves conocidas de `[topes]`: lo que no está aquí es desconocido (M-56).
pub const CLAVES: &[&str] = &[
    "ocupada_frescura_s",
    "idle_s",
    "stale_s",
    "recent_ms",
    "job_tope_ms",
    "inactividad_min",
    "bloqueo_stale_min",
    "detenido_min",
    "pausa_idle_s",
    "pausa_alerta_s",
    "gracia_cierre_min",
    "gate_tope_s",
    "reglas_entrega_s",
    "aviso_ventana_s",
    "ventana_wake_s",
    "ticket_p90_s",
    "gate_p90_s",
    "cita_minima",
    "activos_min",
    "dp_stop_min",
    "dp_po_tecnica_min",
    "dp_enjambre_min",
    "dp_atasco_min",
    "dp_atasco_wakes",
    "dp_turno_sin_tokens_s",
    "busy_largo_min",
    "po_espera_min",
    "cupo_ocioso_min",
    "dp_tope_reenvios",
    "dp_aviso_max_mensajes",
    "dp_aviso_max_chars",
    "pm_compactar_tokens",
    "pm_rotar_tokens",
    "al_dueno_min",
    "main_rojo_min",
    "frontera_lineas",
    "caza_max_dia",
    "delta_max_filas",
    "pt_fallos_max",
    "pt_test_max_s",
    "vigia_intervalo_s",
    "vigia_corte_gracia_s",
    "vigia_huella_mb",
    "aviso_pm_sin_leer_min",
    "pm_vivo_min",
    "vigia_lento_s",
    "vigia_silencio_modelo_min",
    "barrido_intervalo_s",
    "kick_intervalo_s",
    "gate_disco_min_gb",
    "tmp_huerfano_h",
    "relay_procesos_alarma",
    "pr_quieta_min",
    "panel_prs_n",
    "cierre_entrega_s",
    "intento_tope_s",
];

/// Número no negativo desde un valor TOML, o el motivo para el aviso.
fn numero(clave: &str, valor: toml::Value) -> Result<f64, String> {
    match valor {
        toml::Value::Integer(n) if n >= 0 => Ok(n as f64),
        toml::Value::Float(f) if f.is_finite() && f >= 0.0 => Ok(f),
        otro => Err(format!("{clave} debe ser numero no negativo, no {otro:?}")),
    }
}

macro_rules! tope {
    ($mapa:expr, $salida:expr, $campo:ident) => {
        if let Some(valor) = $mapa.remove(stringify!($campo)) {
            match numero(stringify!($campo), valor) {
                Ok(n) => $salida.$campo = n,
                Err(motivo) => eprintln!("[bloqueo] {RUTA_TOPES}: {motivo}; rigen los defaults"),
            }
        }
    };
}

impl<'de> Deserialize<'de> for Topes {
    /// Total salvo clave desconocida: lo inválido avisa y cae al default.
    fn deserialize<D>(deserializador: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let mut mapa = HashMap::<String, toml::Value>::deserialize(deserializador)?;
        let mut salida = Self::default();
        tope!(mapa, salida, ocupada_frescura_s);
        tope!(mapa, salida, idle_s);
        tope!(mapa, salida, stale_s);
        tope!(mapa, salida, recent_ms);
        tope!(mapa, salida, job_tope_ms);
        tope!(mapa, salida, inactividad_min);
        tope!(mapa, salida, bloqueo_stale_min);
        tope!(mapa, salida, detenido_min);
        tope!(mapa, salida, pausa_idle_s);
        tope!(mapa, salida, pausa_alerta_s);
        tope!(mapa, salida, gracia_cierre_min);
        tope!(mapa, salida, gate_tope_s);
        tope!(mapa, salida, reglas_entrega_s);
        tope!(mapa, salida, aviso_ventana_s);
        tope!(mapa, salida, ventana_wake_s);
        tope!(mapa, salida, ticket_p90_s);
        tope!(mapa, salida, gate_p90_s);
        tope!(mapa, salida, cita_minima);
        tope!(mapa, salida, activos_min);
        tope!(mapa, salida, dp_stop_min);
        tope!(mapa, salida, dp_po_tecnica_min);
        tope!(mapa, salida, dp_enjambre_min);
        tope!(mapa, salida, dp_atasco_min);
        tope!(mapa, salida, dp_atasco_wakes);
        tope!(mapa, salida, dp_turno_sin_tokens_s);
        tope!(mapa, salida, busy_largo_min);
        tope!(mapa, salida, po_espera_min);
        tope!(mapa, salida, cupo_ocioso_min);
        tope!(mapa, salida, dp_tope_reenvios);
        tope!(mapa, salida, dp_aviso_max_mensajes);
        tope!(mapa, salida, dp_aviso_max_chars);
        tope!(mapa, salida, pm_compactar_tokens);
        tope!(mapa, salida, pm_rotar_tokens);
        tope!(mapa, salida, al_dueno_min);
        tope!(mapa, salida, main_rojo_min);
        tope!(mapa, salida, frontera_lineas);
        tope!(mapa, salida, caza_max_dia);
        tope!(mapa, salida, delta_max_filas);
        tope!(mapa, salida, pt_fallos_max);
        tope!(mapa, salida, pt_test_max_s);
        tope!(mapa, salida, vigia_intervalo_s);
        tope!(mapa, salida, vigia_corte_gracia_s);
        tope!(mapa, salida, vigia_huella_mb);
        tope!(mapa, salida, aviso_pm_sin_leer_min);
        tope!(mapa, salida, pm_vivo_min);
        tope!(mapa, salida, vigia_lento_s);
        tope!(mapa, salida, vigia_silencio_modelo_min);
        tope!(mapa, salida, barrido_intervalo_s);
        tope!(mapa, salida, kick_intervalo_s);
        tope!(mapa, salida, gate_disco_min_gb);
        // The field is renamed to English, so the macro's `stringify!`
        // would look up the wrong key; this arm reads the wire key.
        if let Some(valor) = mapa.remove("tmp_huerfano_h") {
            match numero("tmp_huerfano_h", valor) {
                Ok(n) => salida.tmp_orphan_h = n,
                Err(motivo) => eprintln!("[bloqueo] {RUTA_TOPES}: {motivo}; rigen los defaults"),
            }
        }
        tope!(mapa, salida, relay_procesos_alarma);
        tope!(mapa, salida, pr_quieta_min);
        tope!(mapa, salida, panel_prs_n);
        tope!(mapa, salida, cierre_entrega_s);
        tope!(mapa, salida, intento_tope_s);
        if let Some(clave) = mapa.keys().next() {
            return Err(D::Error::custom(format!("umbral desconocido {clave:?}")));
        }
        Ok(salida)
    }
}

impl Serialize for Topes {
    /// Emite entero cuando el valor es entero: `tomllib` distingue `30` de
    /// `30.0` y la paridad con el dict Python lo exige (`show --json`).
    fn serialize<S>(&self, salida: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct as _;
        let mut estado = salida.serialize_struct("Topes", 56)?;
        macro_rules! campo {
            ($f:ident) => {{
                let v = self.$f;
                if v.fract() == 0.0 && v.abs() < 9.0e18 {
                    estado.serialize_field(stringify!($f), &(v as i64))?;
                } else {
                    estado.serialize_field(stringify!($f), &v)?;
                }
            }};
        }
        campo!(ocupada_frescura_s);
        campo!(idle_s);
        campo!(stale_s);
        campo!(recent_ms);
        campo!(job_tope_ms);
        campo!(inactividad_min);
        campo!(bloqueo_stale_min);
        campo!(detenido_min);
        campo!(pausa_idle_s);
        campo!(pausa_alerta_s);
        campo!(gracia_cierre_min);
        campo!(gate_tope_s);
        campo!(reglas_entrega_s);
        campo!(aviso_ventana_s);
        campo!(ventana_wake_s);
        campo!(ticket_p90_s);
        campo!(gate_p90_s);
        campo!(cita_minima);
        campo!(activos_min);
        campo!(dp_stop_min);
        campo!(dp_po_tecnica_min);
        campo!(dp_enjambre_min);
        campo!(dp_atasco_min);
        campo!(dp_atasco_wakes);
        campo!(dp_turno_sin_tokens_s);
        campo!(busy_largo_min);
        campo!(po_espera_min);
        campo!(cupo_ocioso_min);
        campo!(dp_tope_reenvios);
        campo!(dp_aviso_max_mensajes);
        campo!(dp_aviso_max_chars);
        campo!(pm_compactar_tokens);
        campo!(pm_rotar_tokens);
        campo!(al_dueno_min);
        campo!(main_rojo_min);
        campo!(frontera_lineas);
        campo!(caza_max_dia);
        campo!(delta_max_filas);
        campo!(pt_fallos_max);
        campo!(pt_test_max_s);
        campo!(vigia_intervalo_s);
        campo!(vigia_corte_gracia_s);
        campo!(vigia_huella_mb);
        campo!(aviso_pm_sin_leer_min);
        campo!(pm_vivo_min);
        campo!(vigia_lento_s);
        campo!(vigia_silencio_modelo_min);
        campo!(barrido_intervalo_s);
        campo!(kick_intervalo_s);
        campo!(gate_disco_min_gb);
        // Renamed field: emit under the config key, like the rest.
        {
            let v = self.tmp_orphan_h;
            if v.fract() == 0.0 && v.abs() < 9.0e18 {
                estado.serialize_field("tmp_huerfano_h", &(v as i64))?;
            } else {
                estado.serialize_field("tmp_huerfano_h", &v)?;
            }
        }
        campo!(relay_procesos_alarma);
        campo!(pr_quieta_min);
        campo!(panel_prs_n);
        campo!(cierre_entrega_s);
        campo!(intento_tope_s);
        estado.end()
    }
}
