//! Machine quota from file-visible counts (fair share over `tope`).

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::lanzables::Cupo;
use crate::lanzador::encolar::Puerto;

use super::rutas::realpath;

/// Quota decision from file-visible counts (fair share over `tope`).
pub(crate) fn cupo_de(entrada: &super::armar::Entrada, root: &Path) -> Cupo {
    let gestion = entrada.gestion;
    let casa = entrada.casa;
    let memo_dir = entrada.memo_dir;
    let ahora_epoch = entrada.ahora_epoch;
    let real = realpath(gestion);
    let registrados = crate::contexto::proyectos_registrados(casa);
    let mut gestiones: Vec<PathBuf> = registrados
        .iter()
        .map(|(_, g)| PathBuf::from(realpath(Path::new(g))))
        .collect();
    gestiones.sort();
    gestiones.dedup();
    if !gestiones.iter().any(|g| g == Path::new(&real)) {
        gestiones = vec![PathBuf::from(&real)];
    }
    let vivos = |g: &Path| -> Vec<Value> {
        let raiz = if g == Path::new(&real) {
            root.to_path_buf()
        } else {
            g.join("inbox")
        };
        vivos_de_con(&raiz, Some(&crate::recursos::puerto_real(&raiz)))
    };
    let turno = crate::contexto::turno_actual(casa);
    let mut con_demanda = BTreeSet::new();
    for g in &gestiones {
        let g = g.to_string_lossy().to_string();
        if g != real && demanda_de(entrada, memo_dir, &g, turno, ahora_epoch) {
            con_demanda.insert(g);
        }
    }
    // The launcher's own rule (devs share, reviewers only hold machine
    // slots), never a second copy of it here.
    let (puede, motivo) = crate::lanzador::cupo_maquina::reparto_dev(
        crate::cupo::cupo_maquina(casa),
        &gestiones,
        Path::new(&real),
        &vivos,
        &|g| con_demanda.contains(g),
    );
    Cupo { puede, motivo }
}

/// Whether another gestion has something launchable, quota aside.
///
/// A fresh memo answers. Otherwise the reader computes it (the gestion's
/// rows before the machine quota, any without a motive) and memoizes it for
/// one sweep. Unknown clock: fail-closed, demand.
fn demanda_de(
    entrada: &super::armar::Entrada,
    memo_dir: &Path,
    gestion: &str,
    turno: i64,
    ahora_epoch: Option<f64>,
) -> bool {
    demanda_de_otra(
        entrada.casa,
        entrada.ahora_min,
        memo_dir,
        gestion,
        turno,
        ahora_epoch,
    )
}

/// [`demanda_de`] for callers without a gather of their own (the native
/// launcher's machine quota): the same memo, the same computation.
pub fn demanda_de_otra(
    casa: Option<&Path>,
    ahora_min: Option<u32>,
    memo_dir: &Path,
    gestion: &str,
    turno: i64,
    ahora_epoch: Option<f64>,
) -> bool {
    if pausada(casa, gestion) {
        return false;
    }
    if let Some(d) = crate::contexto::memo_de_demanda(memo_dir, gestion, turno, ahora_epoch) {
        return d;
    }
    let Some(ahora) = ahora_epoch else {
        return true;
    };
    if !Path::new(gestion).join("inbox").is_dir() {
        // A registered gestion without a mailbox can queue nothing.
        return false;
    }
    let otra = super::armar::Entrada {
        gestion: Path::new(gestion),
        casa,
        ahora_min,
        ahora_epoch,
        memo_dir,
        estados: None,
    };
    // One refs read per repository and the on-disk main memo, not a
    // `rev-parse` per line record per other project (CPU-RELAY).
    let diffs = super::diffs::CacheDiffs::persistente(Path::new(gestion));
    // Demand is evaluated before the quota, so the other gestion's own
    // quota (and its own demand question) is never computed here.
    let proyeccion = super::armar::leer_sin_cupo(&otra, &diffs);
    let demanda = crate::lanzables::evaluar_sin_cupo(&proyeccion)
        .iter()
        .any(|f| f.motivo.is_none());
    crate::contexto::escribir_memo_demanda(memo_dir, gestion, turno, ahora, demanda);
    demanda
}

/// A paused project (`[[pausado]]` in `proyectos.toml`) launches nothing, so
/// its pending rows never claim a share of the machine.
fn pausada(casa: Option<&Path>, gestion: &str) -> bool {
    let Some(casa) = casa else { return false };
    relay_config::leer_registro(&casa.join("proyectos.toml")).is_ok_and(|r| {
        r.pausado
            .iter()
            .any(|p| realpath(Path::new(&p.gestion)) == gestion)
    })
}

/// Live count for the quota: the launcher's own count (`vivos_en`), so the
/// projection, the panel and the launch agree. A `lanzado` request holds a
/// slot only while its session runs a turn and an `en_gate` one while its
/// gate runs.
/// Live handles for the quota: the launcher's own count (`vivos_en`), so
/// the projection, the panel and the launch agree. A `lanzado` request holds
/// a slot only while its session runs a turn and an `en_gate` one while its
/// gate runs. Live ids only in the base join through the same life machine;
/// `delivered` frees its slot and an idle `lanzado` holds none.
fn vivos_de_con(raiz: &Path, puerto: Option<&dyn Puerto>) -> Vec<Value> {
    let corriendo = |e: &Value| crate::lanzador::vivos::corriendo(puerto, e);
    let mut vivos = crate::lanzador::vivos::vivos_en(raiz, &corriendo);
    let Some(base) = crate::receipt_base::base(raiz) else {
        return vivos;
    };
    let Ok(vivos_db) = relay_log::consultas::vivos(&base) else {
        return vivos;
    };
    if vivos_db.is_empty() {
        return vivos;
    }
    let mut conocidos: BTreeSet<String> = relay_log::launches_at(raiz)
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    conocidos.extend(
        vivos
            .iter()
            .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string)),
    );
    // Unlogged claims ride `vivos_en` too; their ids come from the single
    // queue enumeration, never from a directory walk here.
    for entry in relay_log::show_queue(Some(&base), raiz) {
        if let Some(id) = entry.name.strip_suffix(".json.claim") {
            conocidos.insert(id.to_string());
        }
    }
    let extra_ids: Vec<String> = vivos_db
        .into_iter()
        .filter(|id| !conocidos.contains(id))
        .collect();
    if extra_ids.is_empty() {
        return vivos;
    }
    let pids: Vec<relay_core::ids::PedidoId> = extra_ids
        .iter()
        .filter_map(|id| relay_core::ids::PedidoId::nuevo(id).ok())
        .collect();
    let Ok(recibos) = relay_log::mostrar_recibos(Some(&base), raiz, &pids) else {
        return vivos;
    };
    let solo: Vec<Value> = extra_ids
        .iter()
        .filter_map(|id| recibos.get(id).cloned().flatten())
        .collect();
    vivos.extend(crate::lanzador::vivos::con_vida(
        raiz, &solo, &corriendo, true,
    ));
    vivos
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::vivos_de_con;
    use crate::lanzador::encolar::{Puerto, PuertoHarness};
    use serde_json::Value;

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
    fn puerto(dir: &std::path::Path, o: relay_harness::fabrica::Tienda) -> PuertoHarness {
        PuertoHarness::new(dir, Some(o))
    }

    fn lanzado_con_sesion(dir: &std::path::Path) {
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
    fn a_launched_dev_whose_session_is_idle_holds_no_slot() {
        let dir = tempfile::tempdir().unwrap();
        lanzado_con_sesion(dir.path());
        assert_eq!(vivos_de_con(dir.path(), Some(&Tienda("inactiva"))).len(), 0);
        assert_eq!(vivos_de_con(dir.path(), Some(&Tienda("ocupada"))).len(), 1);
        assert_eq!(
            vivos_de_con(dir.path(), None).len(),
            1,
            "blind store counts it"
        );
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
        assert_eq!(vivos_de_con(dir.path(), Some(&Tienda("inactiva"))).len(), 1);
        std::fs::write(lanzar.join("log"), format!("{}\n", fila(u32::MAX, 0))).unwrap();
        assert_eq!(vivos_de_con(dir.path(), Some(&Tienda("inactiva"))).len(), 0);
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
        assert_eq!(
            vivos_de_con(dir.path(), Some(&puerto(dir.path(), antes))).len(),
            0
        );
        // Pasada siguiente al lanzamiento, ya con su corrida: cuenta.
        let despues = Opencode::en(db).con_procesos(Some(vec![
            "opencode run --title \"dev B [B--PM-x--2]\"".to_string(),
        ]));
        assert_eq!(
            vivos_de_con(dir.path(), Some(&puerto(dir.path(), despues))).len(),
            1
        );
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
        assert_eq!(
            vivos_de_con(dir.path(), Some(&crate::recursos::puerto_real(dir.path()))).len(),
            1
        );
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
        assert_eq!(
            vivos_de_con(dir.path(), Some(&crate::recursos::puerto_real(dir.path()))).len(),
            1
        );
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
        assert_eq!(
            vivos_de_con(dir.path(), Some(&crate::recursos::puerto_real(dir.path()))).len(),
            2
        );
    }
}
