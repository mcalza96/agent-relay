//! Machine quota from file-visible counts (one cap for every project).

#![forbid(unsafe_code)]

use std::path::Path;

use crate::lanzables::Cupo;
use relay_engine_base::cupo::Tipo;

use relay_engine_base::proyeccion::rutas::realpath;

/// Quota decision from file-visible counts (one cap for every project).
pub(crate) fn cupo_de(entrada: &crate::proyeccion::armar::Entrada, root: &Path) -> Cupo {
    cupo_de_con(entrada, root, None)
}

/// [`cupo_de`] reusing the read of `root`'s gestion when the caller
/// already made one (`relay estado`): the other registered gestiones
/// still read their own sources, this one does not re-read them.
pub(crate) fn cupo_de_con(
    entrada: &crate::proyeccion::armar::Entrada,
    root: &Path,
    lecturas: Option<&relay_engine_base::vida_lecturas::Lecturas>,
) -> Cupo {
    let gestion = entrada.gestion;
    let casa = entrada.casa;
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
        match (g == real).then_some(lecturas).flatten() {
            Some(leido) => {
                crate::lanzador::vivos::vivos_en_con(&raiz, leido, &viva, Some(Tipo::Dev)).len()
                    as u64
            }
            None => crate::lanzador::vivos::vivos_en(&raiz, &viva, Some(Tipo::Dev)).len() as u64,
        }
    };
    let total: u64 = gestiones.iter().map(|g| cuenta(g)).sum();
    let (puede, motivo) = relay_engine_base::cupo::hay_cupo(
        relay_engine_base::cupo::cupo_maquina(casa, Tipo::Dev),
        total as usize,
    );
    Cupo { puede, motivo }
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
        let entrada = super::super::armar::Entrada {
            gestion: &gestion,
            casa: Some(&casa),
            ahora_min: None,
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
