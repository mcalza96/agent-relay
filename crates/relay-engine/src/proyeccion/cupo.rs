//! Machine quota from file-visible counts (fair share over `tope`).

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::Path;

use crate::lanzables::Cupo;
use relay_engine_base::cupo::Tipo;

use relay_engine_base::proyeccion::rutas::realpath;

/// Quota decision from file-visible counts (fair share over `tope`).
pub(crate) fn cupo_de(entrada: &crate::proyeccion::armar::Entrada, root: &Path) -> Cupo {
    let gestion = entrada.gestion;
    let casa = entrada.casa;
    let memo_dir = entrada.memo_dir;
    let ahora_epoch = entrada.ahora_epoch;
    let real = realpath(gestion);
    let registrados = relay_engine_base::contexto::proyectos_registrados(casa);
    let mut gestiones: Vec<String> = registrados
        .iter()
        .map(|(_, g)| realpath(Path::new(g)))
        .collect();
    gestiones.sort();
    gestiones.dedup();
    if !gestiones.contains(&real) {
        gestiones = vec![real.clone()];
    }
    // The ONE count (`vivos_en`, dev lane: the board is the dev lane; the
    // review lane has its own cap and reads the same function with its
    // tipo in the launcher). The projection never recounts on its own.
    let cuenta = |g: &str| -> u64 {
        let raiz = if g == real {
            root.to_path_buf()
        } else {
            Path::new(g).join("inbox")
        };
        let puerto = crate::recursos::puerto_real(&raiz);
        let viva = |e: &serde_json::Value| crate::lanzador::vivos::corriendo(Some(&puerto), e);
        crate::lanzador::vivos::vivos_en(&raiz, &viva, Some(Tipo::Dev)).len() as u64
    };
    let turno = relay_engine_base::contexto::turno_actual(casa);
    let mut conteo = std::collections::HashMap::new();
    let mut con_demanda = BTreeSet::new();
    for g in &gestiones {
        conteo.insert(g.clone(), cuenta(g) as usize);
        if *g != real && demanda_de(entrada, memo_dir, g, turno, ahora_epoch) {
            con_demanda.insert(g.clone());
        }
    }
    let (puede, motivo) = relay_engine_base::cupo::reparto(
        relay_engine_base::cupo::cupo_maquina(casa, Tipo::Dev),
        &conteo,
        &real,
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
    entrada: &crate::proyeccion::armar::Entrada,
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
    if let Some(d) =
        relay_engine_base::contexto::memo_de_demanda(memo_dir, gestion, turno, ahora_epoch)
    {
        return d;
    }
    let Some(ahora) = ahora_epoch else {
        return true;
    };
    if !Path::new(gestion).join("inbox").is_dir() {
        // A registered gestion without a mailbox can queue nothing.
        return false;
    }
    let otra = crate::proyeccion::armar::Entrada {
        gestion: Path::new(gestion),
        casa,
        ahora_min,
        ahora_epoch,
        memo_dir,
        estados: None,
    };
    // One refs read per repository and the on-disk main memo, not a
    // `rev-parse` per line record per other project (CPU-RELAY).
    let diffs = crate::proyeccion::diffs::CacheDiffs::persistente(Path::new(gestion));
    // Demand is evaluated before the quota, so the other gestion's own
    // quota (and its own demand question) is never computed here.
    let proyeccion = crate::proyeccion::armar::leer_sin_cupo(&otra, &diffs);
    let demanda = crate::lanzables::evaluar_sin_cupo(&proyeccion)
        .iter()
        .any(|f| f.motivo.is_none());
    relay_engine_base::contexto::escribir_memo_demanda(memo_dir, gestion, turno, ahora, demanda);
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::cupo_de;
    use relay_engine_base::cupo::Tipo;
    use serde_json::Value;

    /// CUPO-UN-CONTEO criterion 4: for the same state (a logged live dev,
    /// a delivered one, a live row that exists only in the base and a
    /// delivered base-only row) the projection and the launcher give the
    /// same number. The launcher side is `vivos_en`; the projection side
    /// is read out of the quota motive at a cap equal to that number:
    /// `sin cupo de máquina (N/N)` only when its own count also is N.
    #[test]
    fn proyeccion_y_lanzador_cuentan_lo_mismo_para_el_mismo_estado() {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let inbox = gestion.join("inbox");
        let lanzar = inbox.join(".lanzar");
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
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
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

        // Launcher number: the one count.
        let puerto = crate::recursos::puerto_real(&inbox);
        let viva = |e: &Value| crate::lanzador::vivos::corriendo(Some(&puerto), e);
        let del_lanzador = crate::lanzador::vivos::vivos_en(&inbox, &viva, Some(Tipo::Dev)).len();
        assert_eq!(del_lanzador, 2, "B logged live + C base-only live");

        // Projection number, at a cap equal to the launcher number.
        let casa = dir.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        std::fs::write(
            casa.join("config.toml"),
            format!("[topes]\ndevs_maquina = {del_lanzador}\n"),
        )
        .unwrap();
        let memo = dir.path().join("memo");
        let entrada = super::super::armar::Entrada {
            gestion: &gestion,
            casa: Some(&casa),
            ahora_min: None,
            ahora_epoch: Some(1_700_000_000.0),
            memo_dir: &memo,
            estados: None,
        };
        let cupo = cupo_de(&entrada, &inbox);
        assert!(!cupo.puede, "{cupo:?}");
        assert_eq!(
            cupo.motivo.as_deref(),
            Some(format!("sin cupo de máquina ({del_lanzador}/{del_lanzador})").as_str()),
            "la proyección contó otro número que el lanzador"
        );
    }
}
