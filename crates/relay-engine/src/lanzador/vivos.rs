//! Live requests of an inbox for the machine quota (RUST-91A-LANZADOR L2c):
//! ports `records.vivos_en` over [`relay_engine_base::vida`].

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use relay_engine_base::cupo::Tipo;
use relay_engine_base::vida::{estado, vida, Estado, Observado};
use relay_engine_base::vida_lecturas::{procesados, Lecturas};

/// Lane of one launch entry: a review request (`rol = revisor`, or its
/// `REV-` id when the log kept no role) is a reviewer; everything else is a
/// dev.
#[must_use]
pub fn tipo_de(entrada: &Value) -> Tipo {
    if crate::revisores::es_revision(entrada) {
        Tipo::Revisor
    } else {
        Tipo::Dev
    }
}

/// The ONE live count of an inbox for the machine quota (CUPO-UN-CONTEO):
/// the launch-log entries whose life counts, plus the claims not logged
/// yet, plus the live rows that exist only in the event base. The
/// projection and the launcher both answer through this function, so the
/// same state gives the same number in both. `corriendo` is the harness
/// answer for one entry (`None` when it cannot observe: fail-closed, it
/// counts). `tipo` keeps one lane (`None` counts every lane): the dev and
/// the review quotas each read only their own.
pub fn vivos_en(
    root: &Path,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    tipo: Option<Tipo>,
) -> Vec<Value> {
    vivos_en_lecturas(root, None, corriendo, tipo)
}

/// [`vivos_en`] over a read the caller already made (`relay estado`
/// reads the queue, the gate and the receipts once for the whole run
/// and hands them to every section): the same count, without re-reading
/// those sources per section.
pub fn vivos_en_con(
    root: &Path,
    leido: &Lecturas,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    tipo: Option<Tipo>,
) -> Vec<Value> {
    vivos_en_lecturas(root, Some(leido), corriendo, tipo)
}

fn vivos_en_lecturas(
    root: &Path,
    lecturas: Option<&Lecturas>,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    tipo: Option<Tipo>,
) -> Vec<Value> {
    let propias;
    let leido: &Lecturas = match lecturas {
        Some(l) => l,
        None => {
            propias = Lecturas::leer(root);
            &propias
        }
    };
    let log = relay_log::launches_at(root);
    let mut vivos = con_vida_con(root, &log, leido, corriendo, true, tipo);
    let ids: Vec<&str> = log
        .iter()
        .filter_map(|e| e.get("id").and_then(Value::as_str))
        .collect();
    // Every id already accounted for by a file or a claim: a live base row
    // with one of these ids is the same request, never a second slot.
    let mut conocidos: BTreeSet<String> = ids.iter().map(|id| (*id).to_string()).collect();
    conocidos.extend(
        vivos
            .iter()
            .filter_map(|e| e.get("id").and_then(Value::as_str).map(str::to_string)),
    );
    // Claims not logged yet, served from the table queue: a fileless claim
    // row counts like its file did, in the old walk's name order.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    for entrada in leido
        .cola_entradas()
        .iter()
        .filter(|e| e.suffix == ".json.claim")
    {
        let pid = entrada
            .name
            .strip_suffix(&entrada.suffix)
            .unwrap_or(&entrada.name);
        conocidos.insert(pid.to_string());
        if !ids.contains(&pid)
            && tipo.is_none_or(|t| tipo_de(&entrada.data) == t)
            && reclamo_vigente(&entrada.data)
        {
            vivos.push(entrada.data.clone());
        }
    }
    vivos.extend(solo_base(
        root,
        base.as_ref(),
        leido,
        &conocidos,
        corriendo,
        tipo,
    ));
    vivos
}

/// The live rows that exist only in the event base (no launch log entry,
/// no claim): through the same life machine (`con_vida`) as the logged
/// ones, so a `delivered` base row frees its slot here too. No base, an
/// unreadable one, or no unknown live ids: nothing extra.
fn solo_base(
    root: &Path,
    base: Option<&rusqlite::Connection>,
    leido: &Lecturas,
    conocidos: &BTreeSet<String>,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    tipo: Option<Tipo>,
) -> Vec<Value> {
    let Some(base) = base else {
        return Vec::new();
    };
    let Ok(vivos_db) = relay_log::consultas::vivos(base) else {
        return Vec::new();
    };
    let extra_ids: Vec<String> = vivos_db
        .into_iter()
        .filter(|id| !conocidos.contains(id))
        .collect();
    if extra_ids.is_empty() {
        return Vec::new();
    }
    let pids: Vec<relay_core::ids::PedidoId> = extra_ids
        .iter()
        .filter_map(|id| relay_core::ids::PedidoId::nuevo(id).ok())
        .collect();
    let Ok(recibos) = relay_log::mostrar_recibos(Some(base), root, &pids) else {
        return Vec::new();
    };
    let solo: Vec<Value> = extra_ids
        .iter()
        .filter_map(|id| recibos.get(id).cloned().flatten())
        .collect();
    con_vida_con(root, &solo, leido, corriendo, true, tipo)
}

/// Whether a claim not logged yet may still become a dev: its launcher is
/// alive, or it never recorded one. A claim whose launcher died is the
/// reconciler's to return, and a `pending` claim is a queue entry the old
/// launcher moved by hand and never started: neither holds a slot, or one
/// stale file blocks every project of the machine.
fn reclamo_vigente(datos: &Value) -> bool {
    if datos.get("status").and_then(Value::as_str) == Some("pending") {
        return false;
    }
    datos
        .get("launcher_pid")
        .and_then(Value::as_u64)
        .is_none_or(relay_engine_base::lanzador::reconciliar::pid_vivo)
}

/// The `log` entries of `tipo` (`None`: every lane) whose life counts
/// (`vivo_para(estado, cupo)`): with `cupo` an unknown life counts too.
pub fn con_vida(
    root: &Path,
    log: &[Value],
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    cupo: bool,
    tipo: Option<Tipo>,
) -> Vec<Value> {
    let leido = Lecturas::leer(root);
    con_vida_con(root, log, &leido, corriendo, cupo, tipo)
}

/// [`con_vida`] over a read the caller already made: the queue, gate and
/// signatures come from `leido`, and when it carries the receipts
/// enumeration (`leer_con_recibos`) the receipt of an entry comes from
/// there too instead of a per-entry lookup.
pub fn con_vida_con(
    root: &Path,
    log: &[Value],
    leido: &Lecturas,
    corriendo: &dyn Fn(&Value) -> Option<bool>,
    cupo: bool,
    tipo: Option<Tipo>,
) -> Vec<Value> {
    let hechos = procesados(root);
    // One connection for the whole log: opening the base per receipt
    // dominated the motor pass (MOTOR-UNA-CONEXION).
    let base = if leido.tiene_recibos() {
        None
    } else {
        relay_log::connect_if_present(&relay_log::ruta_db(root))
    };
    log.iter()
        .filter(|e| tipo.is_none_or(|t| tipo_de(e) == t))
        .filter(|e| {
            let campo = |k: &str| e.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
            let (pid, ticket) = (campo("id"), campo("ticket"));
            // FUENTE-UNICA-R4: through the shared reader (never creates the
            // base): no DB file yet answers from the legacy files, a base
            // answers from the table only. A read that already carries
            // the enumeration answers from it (the same `receipts_at`).
            let recibo_propio;
            let recibo: Option<&Value> = if leido.tiene_recibos() {
                pid.and_then(|p| leido.recibo_de(p))
            } else {
                recibo_propio = pid.and_then(|p| relay_log::receipt_at_en(base.as_ref(), root, p));
                recibo_propio.as_ref()
            };
            let o = Observado {
                recibo,
                en_cola: &|| leido.en_cola(pid, ticket),
                lanzado: &|| true,
                en_gate: &|| leido.en_gate(pid, ticket),
                procesado: &|s| hechos.contains(s),
                firmado: &|pr| leido.firmado(pr),
                corriendo: &|| corriendo(e),
                nacio_muerta: &|| false,
            };
            let (est, visto) = estado(e, &o);
            cuenta(est, visto, cupo, &|| leido.en_gate(pid, ticket))
        })
        .cloned()
        .collect()
}

/// Whether one request holds a slot. An `en_gate` receipt holds one only
/// while its gate row runs or waits: a green gate leaves the receipt
/// `en_gate` until it is signed, and that wait runs nothing (the panel
/// already counts so, #1414). Before, two finished gates kept 2 of the 4
/// slots of the fair share and a queued request waited (2026-12-09).
fn cuenta(est: Estado, visto: bool, cupo: bool, gate_vivo: &dyn Fn() -> bool) -> bool {
    if visto && est == Estado::EnGate && !gate_vivo() {
        return false;
    }
    vida(est, visto).cuenta(cupo)
}

/// The quota answer for one launch entry (`activas`), from the one
/// liveness owner [`crate::reacciones::viveza_de`]
/// (VIVEZA-INACTIVA-NO-ES-MUERTA): a running turn holds its slot, and so
/// does an idle session whose recorded dev process still runs (a background
/// command); dead frees it; `None` when nobody can tell (fail-closed, it
/// counts).
#[must_use]
pub fn corriendo(
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    entry: &Value,
) -> Option<bool> {
    use crate::reacciones::Viveza;
    match crate::reacciones::viveza_de(
        entry,
        puerto,
        relay_core::proceso::viva,
        relay_core::proceso::sigue,
    ) {
        Viveza::Viva => Some(true),
        Viveza::Muerta => Some(false),
        Viveza::NoConsultable(_) => None,
    }
}

/// The launches holding a quota slot whose life nobody could verify, with
/// the reason (ESTADO-POR-HOOKS): `(request id, reason)`. They still count
/// (fail-closed); `relay estado` shows them so the unknown is visible.
/// Answered over a read the caller already made (the run's one read).
#[must_use]
pub fn no_verificables(
    root: &Path,
    leido: &Lecturas,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
) -> Vec<(String, &'static str)> {
    let razon = |e: &Value| match crate::reacciones::viveza_de(
        e,
        puerto,
        relay_core::proceso::viva,
        relay_core::proceso::sigue,
    ) {
        crate::reacciones::Viveza::NoConsultable(r) => Some(r.as_str()),
        _ => None,
    };
    let vivos = vivos_en_con(root, leido, &|e| corriendo(puerto, e), None);
    vivos
        .iter()
        .filter_map(|e| {
            let id = e.get("id").and_then(Value::as_str)?;
            e.get("session")?;
            Some((id.to_string(), razon(e)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::{corriendo as viva_de, cuenta, vivos_en};
    use crate::lanzador::encolar::{Puerto, PuertoHarness};
    use relay_engine_base::cupo::Tipo;
    use relay_engine_base::vida::Estado;
    use serde_json::Value;
    use std::path::Path;

    /// A store that answers one state for every session.
    struct Tienda(&'static str);
    impl Puerto for Tienda {
        fn corriendo(&self, _: &Value) -> Option<bool> {
            None
        }
        fn estado(&self, _: &str) -> Option<&'static str> {
            Some(self.0)
        }
        fn turno_ok(&self, _: &str) -> bool {
            false
        }
    }

    /// The real port over one session store.
    fn puerto(dir: &Path, o: relay_harness::fabrica::Tienda) -> PuertoHarness {
        PuertoHarness::new(dir, Some(o))
    }

    /// The ONE count of an inbox under a harness port, dev lane.
    fn conteo(dir: &Path, puerto: Option<&dyn Puerto>) -> usize {
        let viva = |e: &Value| viva_de(puerto, e);
        vivos_en(dir, &viva, Some(Tipo::Dev)).len()
    }

    /// The ONE count under the real port, dev lane.
    fn conteo_real(dir: &Path) -> usize {
        let puerto = crate::recursos::puerto_real(dir);
        conteo(dir, Some(&puerto))
    }

    fn lanzado_con_sesion(dir: &Path) {
        let lanzar = dir.join(".lanzar");
        std::fs::create_dir_all(&lanzar).unwrap();
        std::fs::write(
            lanzar.join("log"),
            "{\"id\":\"B--PM-x--2\",\"ticket\":\"B\",\"session\":\"ses_b\"}\n",
        )
        .unwrap();
        std::fs::write(
            lanzar.join("B--PM-x--2.delivery"),
            "{\"id\":\"B--PM-x--2\",\"status\":\"lanzado\",\"session\":\"ses_b\"}",
        )
        .unwrap();
    }

    #[test]
    fn an_en_gate_receipt_holds_a_slot_only_while_its_gate_runs() {
        assert!(cuenta(Estado::EnGate, true, true, &|| true));
        assert!(!cuenta(Estado::EnGate, true, true, &|| false));
        assert!(cuenta(Estado::Lanzado, true, true, &|| false));
        assert!(
            cuenta(Estado::EnGate, false, true, &|| false),
            "unknown life counts"
        );
    }

    #[test]
    fn a_launched_dev_whose_session_is_idle_holds_no_slot() {
        let dir = tempfile::tempdir().unwrap();
        lanzado_con_sesion(dir.path());
        assert_eq!(conteo(dir.path(), Some(&Tienda("inactiva"))), 0);
        assert_eq!(conteo(dir.path(), Some(&Tienda("ocupada"))), 1);
        assert_eq!(conteo(dir.path(), None), 1, "blind store counts it");
    }

    /// VIVEZA-RESTO: an idle session whose recorded dev process still runs
    /// (a background command) holds its slot; with that process gone it
    /// frees it. Before, idle freed the slot whatever the process did.
    #[test]
    fn an_idle_dev_whose_recorded_process_runs_holds_its_slot() {
        let dir = tempfile::tempdir().unwrap();
        let lanzar = dir.path().join(".lanzar");
        std::fs::create_dir_all(&lanzar).unwrap();
        let yo = std::process::id();
        let inicio = relay_core::proceso::inicio(yo).unwrap();
        let fila = |pid: u32, desde: u64| {
            serde_json::json!({
                "id": "B--PM-x--2", "ticket": "B", "session": "ses_b",
                "dev": {"pid": pid, "inicio": desde},
            })
            .to_string()
        };
        std::fs::write(
            lanzar.join("B--PM-x--2.delivery"),
            "{\"id\":\"B--PM-x--2\",\"status\":\"lanzado\",\"session\":\"ses_b\"}",
        )
        .unwrap();
        std::fs::write(lanzar.join("log"), format!("{}\n", fila(yo, inicio))).unwrap();
        assert_eq!(conteo(dir.path(), Some(&Tienda("inactiva"))), 1);
        std::fs::write(lanzar.join("log"), format!("{}\n", fila(u32::MAX, 0))).unwrap();
        assert_eq!(conteo(dir.path(), Some(&Tienda("inactiva"))), 0);
    }

    /// Lanzar un dev y contar en la pasada siguiente: sin la corrida en
    /// el `ps` de la pasada el cupo no lo cuenta; con ella, sí.
    #[test]
    fn dev_lanzado_cuenta_en_la_pasada_siguiente() {
        use relay_harness::sesion::Opencode;
        let dir = tempfile::tempdir().unwrap();
        lanzado_con_sesion(dir.path());
        let db = dir.path().join("opencode.db");
        crate::proyeccion::cupo_fixture::seed_busy_session(&db, "ses_b", "dev B [B--PM-x--2]");
        // Pasada con el `ps` anterior al lanzamiento: no cuenta.
        let antes = Opencode::en(db.clone()).con_procesos(Some(Vec::new()));
        assert_eq!(conteo(dir.path(), Some(&puerto(dir.path(), antes))), 0);
        // Pasada siguiente al lanzamiento, ya con su corrida: cuenta.
        let despues = Opencode::en(db).con_procesos(Some(vec![
            "opencode run --title \"dev B [B--PM-x--2]\"".to_string(),
        ]));
        assert_eq!(conteo(dir.path(), Some(&puerto(dir.path(), despues))), 1);
    }

    #[test]
    fn a_delivered_request_frees_its_slot() {
        let dir = tempfile::tempdir().unwrap();
        let lanzar = dir.path().join(".lanzar");
        std::fs::create_dir_all(&lanzar).unwrap();
        std::fs::write(
            lanzar.join("log"),
            "{\"id\":\"A--PM-x--1\",\"ticket\":\"A\"}\n{\"id\":\"B--PM-x--2\",\"ticket\":\"B\"}\n",
        )
        .unwrap();
        std::fs::write(
            lanzar.join("A--PM-x--1.delivery"),
            "{\"id\":\"A--PM-x--1\",\"status\":\"delivered\",\"commit\":\"abc\"}",
        )
        .unwrap();
        std::fs::write(
            lanzar.join("B--PM-x--2.delivery"),
            "{\"id\":\"B--PM-x--2\",\"status\":\"lanzado\"}",
        )
        .unwrap();
        assert_eq!(conteo_real(dir.path()), 1);
    }

    /// A fileless live row counts through the same machine, and a delivered
    /// row without files frees its slot.
    #[test]
    fn base_mirroring_files_keeps_the_count_and_a_fileless_live_row_counts() {
        let dir = tempfile::tempdir().unwrap();
        let lanzar = dir.path().join(".lanzar");
        std::fs::create_dir_all(&lanzar).unwrap();
        std::fs::write(
            lanzar.join("log"),
            "{\"id\":\"A--PM-x--1\",\"ticket\":\"A\"}\n{\"id\":\"B--PM-x--2\",\"ticket\":\"B\"}\n",
        )
        .unwrap();
        std::fs::write(
            lanzar.join("A--PM-x--1.delivery"),
            "{\"id\":\"A--PM-x--1\",\"status\":\"delivered\",\"commit\":\"abc\"}",
        )
        .unwrap();
        std::fs::write(
            lanzar.join("B--PM-x--2.delivery"),
            "{\"id\":\"B--PM-x--2\",\"status\":\"lanzado\"}",
        )
        .unwrap();
        assert_eq!(conteo_real(dir.path()), 1);
        let base = relay_log::conectar(&relay_log::ruta_db(dir.path())).unwrap();
        for (id, status) in [
            ("A--PM-x--1", "delivered"),
            ("B--PM-x--2", "lanzado"),
            ("C--PM-x--3", "lanzado"),
            ("D--PM-x--4", "delivered"),
        ] {
            base.execute(
                "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.delivery', '2026-12-10T00:00:00Z')",
                rusqlite::params![id, format!("{{\"id\":\"{id}\",\"status\":\"{status}\"}}")],
            )
            .unwrap();
        }
        drop(base);
        // A (delivered) and D (fileless delivered) free their slots; B
        // rides the log walk and fileless C joins through the base.
        assert_eq!(conteo_real(dir.path()), 2);
    }

    /// The one count receives its lane: a reviewer never takes a dev slot
    /// nor the other way round (REVISORES-FUERA-DEL-CUPO coordination).
    #[test]
    fn el_conteo_recibe_el_tipo_dev_o_revisor() {
        let dir = tempfile::tempdir().unwrap();
        let lanzar = dir.path().join(".lanzar");
        std::fs::create_dir_all(&lanzar).unwrap();
        std::fs::write(
            lanzar.join("log"),
            "{\"id\":\"B--PM-x--2\",\"ticket\":\"B\"}\n{\"id\":\"REV--PM-x--7\",\"ticket\":\"B\"}\n",
        )
        .unwrap();
        for id in ["B--PM-x--2", "REV--PM-x--7"] {
            std::fs::write(
                lanzar.join(format!("{id}.delivery")),
                format!("{{\"id\":\"{id}\",\"status\":\"lanzado\"}}"),
            )
            .unwrap();
        }
        let puerto = crate::recursos::puerto_real(dir.path());
        let viva = |e: &Value| viva_de(Some(&puerto), e);
        assert_eq!(vivos_en(dir.path(), &viva, Some(Tipo::Dev)).len(), 1);
        assert_eq!(vivos_en(dir.path(), &viva, Some(Tipo::Revisor)).len(), 1);
        assert_eq!(vivos_en(dir.path(), &viva, None).len(), 2);
    }
}
