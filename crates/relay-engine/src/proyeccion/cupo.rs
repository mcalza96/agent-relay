//! Machine quota from file-visible counts (fair share over `tope`).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::cola_lanzar::EntradaCola;
use crate::lanzables::Cupo;

use super::recibos::{estados_cola, leer_cola, leer_recibos, leer_registro};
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
    use crate::cola_lanzar::CupoEntrada;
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
    let entradas: Vec<CupoEntrada> = gestiones
        .iter()
        .map(|g| CupoEntrada {
            gestion: g.clone(),
            nombre: crate::contexto::nombre_proyecto(g),
            vivos: cuenta(g),
            demanda: *g != real && demanda_de(entrada, memo_dir, g, turno, ahora_epoch),
        })
        .collect();
    let (puede, motivo) =
        crate::cola_lanzar::puede_lanzar(&real, crate::cupo::cupo_maquina(casa) as u64, &entradas);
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

/// States that hold a machine slot: queued to launch or with a dev or gate
/// running. A delivered or registered request whose dev already finished
/// waits for review or merge and holds no slot (owner, 2026-12-06).
fn ocupa_maquina(estado: &str) -> bool {
    estado == "encolado" || crate::cola_lanzar::VIVOS.contains(&estado)
}

/// Live count for the quota: log records that hold a slot plus claim files
/// without a log id (`records.vivos_en`, file-visible subset).
fn vivos_cuenta(raiz: &Path) -> u64 {
    let cola = leer_cola(raiz);
    let registros = leer_registro(raiz);
    let recibos = leer_recibos(raiz);
    let estados = estados_cola(raiz, &cola, &registros, &recibos, None);
    let por_id: BTreeMap<&str, &str> = estados
        .1
        .iter()
        .map(|e| (e.id.as_str(), e.estado.as_str()))
        .collect();
    let mut n = registros
        .iter()
        .filter(|e| {
            let id = e.get("id").and_then(|v| v.as_str()).unwrap_or("");
            ocupa_maquina(por_id.get(id).copied().unwrap_or("encolado"))
        })
        .count() as u64;
    let ids: BTreeSet<&str> = por_id.keys().copied().collect();
    for (nombre, _, _) in &cola {
        if !nombre.ends_with(".json.claim") {
            continue;
        }
        let pid = nombre.split(".json").next().unwrap_or(nombre);
        if !ids.contains(pid) {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::{ocupa_maquina, vivos_cuenta};

    #[test]
    fn only_queued_and_running_requests_hold_a_slot() {
        for e in ["encolado", "lanzado", "en_gate", "vivo", "desconocido"] {
            assert!(ocupa_maquina(e), "{e}");
        }
        for e in [
            "entregado",
            "registrado",
            "integrado",
            "bloqueado",
            "cerrado",
            "descartado",
        ] {
            assert!(!ocupa_maquina(e), "{e}");
        }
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
}
