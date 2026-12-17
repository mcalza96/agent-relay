//! Daemon `relay motor`: deadlines with a sleep-discounted monotonic clock.
//!
//! Ports the Python background (`consumer` leases, `deadline_tick`, the
//! sleep clock behind `trait Reloj`, self-update) into one tokio
//! `current_thread` process under launchd. Each responsibility has a single
//! owner from here on: this crate decides, the Python modules bridge.
#![forbid(unsafe_code)]

pub mod adoptar;
pub mod alarma_harness;
pub mod alarma_merge;
pub mod aprobar;
pub mod autoexec;
pub mod avanzar;
pub mod aviso_pr;
pub mod avisos_real;
pub mod capacidades_harness;
pub mod carga_pase;
pub mod caza;
pub mod checks_registro;
pub mod cierre;
pub mod cierre_git;
pub mod cierre_linea;
pub mod cierre_main;
pub mod cierre_pasos;
pub mod cohorte_eventos;
pub mod cola_lanzar;
pub mod consumidor;
pub mod contexto;
pub mod cupo;
pub mod daemon;
pub mod decision_dueno;
pub mod decisiones_entrega;
pub mod delivery;
pub mod delivery_check;
pub mod delivery_veredicto;
pub mod despertar;
pub mod despertar_ancla;
pub mod despertar_cuota;
/// Compatibility alias: the excluded `resuelto_io.rs` still reads the log
/// through this path; new code uses `despertar::` directly.
pub use despertar as despertar_log;
pub mod destinatario;
pub mod destinatario_envio;
pub mod efectos_motor;
pub mod empujon;
pub mod firma_nativa;
pub mod firma_ops;
pub mod firmante;
pub mod firmar;
pub mod forja_memo;
pub mod gate_respaldo;
pub mod instalacion;
pub mod lanzables;
pub mod lanzador;
pub mod lanzamiento;
pub mod launch_check;
pub mod legacy_pass;
pub mod mantencion;
pub mod mapa;
pub mod merge_auto;
pub mod merge_cadena;
pub mod merge_cli;
pub mod merge_encolar;
pub mod merge_lote;
pub mod merge_previo;
pub mod merge_veto;
pub mod merged_watch;
pub mod motor_real;
pub mod novedades;
pub mod ops;
pub mod ops_worktree;
pub mod plazos;
pub mod pr_quieta;
pub mod pr_unica;
pub mod prefirma;
pub mod prefirma_aplicar;
pub mod preview_espera;
pub mod proyeccion;
pub mod reacciones;
pub(crate) mod receipt_base;
pub mod reconciliar;
pub mod recursos;
pub mod reencolar;
pub mod registro_completar;
pub mod registro_git;
pub mod registro_linea;
pub mod registro_pr;
pub mod registro_preview;
pub mod registro_reemplazo;
pub mod reglas;
pub mod reparo_registro;
pub mod reposo_macos;
pub mod resuelto_io;
pub mod retoque;
pub mod revisar;
pub mod revisar_aplicar;
pub mod rotar;
pub mod seed;
pub mod sesion_dev;
pub mod sondeo;
pub mod stuck;
pub mod supervisor;
pub mod tablero;
pub mod trabados_pase;
pub mod tras_merge;
pub mod vida;
pub mod vida_lecturas;
pub mod wakeup_config;
