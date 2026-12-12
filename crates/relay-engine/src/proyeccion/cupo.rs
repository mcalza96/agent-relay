//! Machine quota from file-visible counts (fair share over `tope`).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::cola_lanzar::EntradaCola;
use crate::lanzables::Cupo;
use relay_harness::sesion::ObservarSesion;

use super::rutas::{realpath, ruta_normal};

/// `registros por línea` of the project config (empty without the key).
///
/// `core.config.leer`: `.agent-relay/proyecto.toml` + `local.toml`, with the
/// `[project]` table flattened; only the `registros_por_linea` list is read.
pub(crate) fn registros_por_linea(repo: &Path) -> BTreeSet<String> {
    if repo.as_os_str().is_empty() {
        return BTreeSet::new();
    }
    let mut out = BTreeSet::new();
    for nombre in ["proyecto.toml", "local.toml"] {
        let ruta = repo.join(".agent-relay").join(nombre);
        let texto = match std::fs::read_to_string(&ruta) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let mut seccion = String::new();
        for linea in texto.lines() {
            let t = linea.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if t.starts_with('[') && t.ends_with(']') {
                seccion = t[1..t.len() - 1].trim().to_string();
                continue;
            }
            let Some((clave, mut valor)) = t.split_once('=') else {
                continue;
            };
            if clave.trim() != "registros_por_linea" {
                continue;
            }
            valor = valor.trim();
            if seccion != "project" && seccion != "proyecto" && !seccion.is_empty() {
                continue;
            }
            let lista = valor.trim_start_matches('[');
            for parte in lista.split(',') {
                let v = parte
                    .trim()
                    .trim_end_matches(']')
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'')
                    .trim();
                if !v.is_empty() {
                    out.insert(ruta_normal(v));
                }
            }
        }
    }
    out
}

/// Margin warnings (`frontera.txt` R5), like `_alertas_margen`.
pub(crate) fn alertas_margen(
    repo: &Path,
    topes: &BTreeMap<String, u64>,
    archivos: &[String],
) -> Vec<String> {
    let mut archivos = archivos.to_vec();
    archivos.sort();
    let mut alertas = Vec::new();
    for archivo in archivos {
        let ruta = archivo.trim_start_matches("./");
        let Some(tope) = topes.get(ruta) else {
            continue;
        };
        let contenido = match std::fs::read_to_string(repo.join(ruta)) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let actual = contenido.lines().count() as u64;
        if *tope >= actual && tope - actual < 25 {
            alertas.push(format!(
                "{ruta}: {actual} lineas, tope {tope} (margen {})",
                tope - actual
            ));
        } else if actual > *tope {
            alertas.push(format!("{ruta}: {actual} lineas, tope {tope} (margen 0)"));
        }
    }
    alertas
}

/// Quota decision from file-visible counts (fair share over `tope`).
pub(crate) fn cupo_de(
    entrada: &super::armar::Entrada,
    _vivos: &BTreeMap<String, Vec<serde_json::Value>>,
    _registros: &[serde_json::Value],
    _estados: &(Vec<EntradaCola>, Vec<EntradaCola>),
    root: &Path,
) -> Cupo {
    let gestion = entrada.gestion;
    let casa = entrada.casa;
    let memo_dir = entrada.memo_dir;
    let ahora_epoch = entrada.ahora_epoch;
    let real = realpath(gestion);
    let registrados = crate::contexto::proyectos_registrados(casa);
    let mut gestiones: Vec<String> = registrados
        .iter()
        .map(|(_, g)| realpath(Path::new(g)))
        .collect();
    gestiones.sort();
    gestiones.dedup();
    if !gestiones.contains(&real) {
        gestiones = vec![real.clone()];
    }
    let cuenta = |g: &str| -> u64 {
        let raiz = if g == real {
            root.to_path_buf()
        } else {
            Path::new(g).join("inbox")
        };
        vivos_cuenta(&raiz)
    };
    let turno = crate::contexto::turno_actual(casa);
    let mut conteo = std::collections::HashMap::new();
    let mut con_demanda = BTreeSet::new();
    for g in &gestiones {
        conteo.insert(g.clone(), cuenta(g) as usize);
        if *g != real && demanda_de(entrada, memo_dir, g, turno, ahora_epoch) {
            con_demanda.insert(g.clone());
        }
    }
    let (puede, motivo) =
        crate::cupo::reparto(crate::cupo::cupo_maquina(casa), &conteo, &real, &|g| {
            con_demanda.contains(g)
        });
    Cupo { puede, motivo }
}

thread_local! {
    /// Set while this thread computes another gestion's demand: the nested
    /// gather must not compute demands again (two stale gestiones would
    /// recurse into each other); it falls back to the memo, fail-closed.
    static CALCULANDO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Clears [`CALCULANDO`] even if the nested gather panics.
struct FinCalculo;

impl Drop for FinCalculo {
    fn drop(&mut self) {
        CALCULANDO.with(|c| c.set(false));
    }
}

/// Whether another gestion has something launchable, quota aside.
///
/// A fresh memo answers. Otherwise the reader computes it (the gestion's
/// rows before the machine quota, any without a motive) and memoizes it for
/// one sweep: the Python sweep that wrote the memo every 2 minutes is gone
/// (SWEEP-OFF), and a stale memo read as demand capped every project at its
/// fair share while the others sat idle. Unknown clock or a nested call:
/// fail-closed, demand.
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
    if CALCULANDO.with(std::cell::Cell::get) {
        return true;
    }
    CALCULANDO.with(|c| c.set(true));
    let _fin = FinCalculo;
    let otra = super::armar::Entrada {
        gestion: Path::new(gestion),
        casa,
        ahora_min,
        ahora_epoch,
        memo_dir,
        registros_linea: None,
        estados: None,
    };
    let proyeccion = super::armar::leer(&otra, &super::diffs::CliDiffs);
    let demanda = crate::lanzables::evaluar_sin_cupo(&proyeccion)
        .iter()
        .any(|f| f.motivo.is_none());
    crate::contexto::escribir_memo_demanda(memo_dir, gestion, turno, ahora, demanda);
    demanda
}

/// Live count for the quota: the launcher's own count (`vivos_en`), so the
/// projection, the panel and the launch agree. A `lanzado` request holds a
/// slot only while its session runs a turn and an `en_gate` one while its
/// gate runs; a store that cannot answer counts it (fail closed). Before,
/// the projection counted by written state, and dead devs left `lanzado`
/// filled the machine with nobody working (2026-12-09: 12/12, 0 alive).
fn vivos_cuenta(raiz: &Path) -> u64 {
    let store = relay_harness::sesion::Opencode::del_entorno(&relay_core::entorno::Sistema);
    vivos_cuenta_con(raiz, store.as_ref().map(|o| o as &dyn ObservarSesion))
}

fn vivos_cuenta_con(raiz: &Path, store: Option<&dyn ObservarSesion>) -> u64 {
    let hechos = crate::vida_lecturas::procesados(raiz);
    let corriendo = |e: &serde_json::Value| {
        crate::lanzador::vivos::corriendo_opencode(store?, &|sid| hechos.contains(sid), e)
    };
    let vivos = crate::lanzador::vivos::vivos_en(raiz, &corriendo);
    let cuenta = vivos.len() as u64;
    // FUENTE-UNICA-R3 item 2: the base's live ids (`consultas::vivos`) the
    // log/claim walk never judged — a native receipt whose log entry and
    // claim file are gone — join through the same life machine, disjoint
    // from the walk above by construction. A literal `vivos().len()` swap
    // would break the quota: `delivered` frees its slot and an idle
    // `lanzado` holds none (covered by the tests below), so the machine
    // keeps judging, now over the table-first documents (`mostrar_recibos`
    // inside `con_vida`) plus this base-only slice.
    let Some(base) = crate::receipt_base::base(raiz) else {
        return cuenta;
    };
    let Ok(vivos_db) = relay_log::consultas::vivos(&base) else {
        return cuenta;
    };
    if vivos_db.is_empty() {
        return cuenta;
    }
    let mut conocidos: BTreeSet<String> = crate::lanzador::cuota::registros(raiz)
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
        return cuenta;
    }
    let pids: Vec<relay_core::ids::PedidoId> = extra_ids
        .iter()
        .filter_map(|id| relay_core::ids::PedidoId::nuevo(id).ok())
        .collect();
    let Ok(recibos) = relay_log::mostrar_recibos(Some(&base), raiz, &pids) else {
        return cuenta;
    };
    let solo: Vec<serde_json::Value> = extra_ids
        .iter()
        .filter_map(|id| recibos.get(id).cloned().flatten())
        .collect();
    cuenta + crate::lanzador::vivos::con_vida(raiz, &solo, &corriendo, true).len() as u64
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::{vivos_cuenta, vivos_cuenta_con, ObservarSesion};

    struct Tienda(relay_harness::sesion::Estado);
    impl ObservarSesion for Tienda {
        fn estado(
            &self,
            _s: &str,
        ) -> Result<relay_harness::sesion::Estado, relay_harness::sesion::NoObservada> {
            Ok(self.0)
        }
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
        use relay_harness::sesion::Estado;
        let dir = tempfile::tempdir().unwrap();
        lanzado_con_sesion(dir.path());
        assert_eq!(
            vivos_cuenta_con(dir.path(), Some(&Tienda(Estado::Inactiva))),
            0
        );
        assert_eq!(
            vivos_cuenta_con(dir.path(), Some(&Tienda(Estado::Ocupada))),
            1
        );
        assert_eq!(
            vivos_cuenta_con(dir.path(), None),
            1,
            "blind store counts it"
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
        assert_eq!(vivos_cuenta(dir.path()), 1);
    }

    /// FUENTE-UNICA-R3 item 2: a base mirroring the files keeps the quota
    /// (the delivered row rides the log walk as before, never double
    /// counted); a live row the files lost counts through the same
    /// machine, and a delivered row without files frees its slot.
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
        assert_eq!(vivos_cuenta(dir.path()), 1);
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
        assert_eq!(vivos_cuenta(dir.path()), 2);
    }
}
