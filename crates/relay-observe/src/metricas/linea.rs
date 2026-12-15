//! `relay metricas`, sección «Línea»: la producción como línea (METRICAS-LINEA).
//!
//! Dos vistas sobre fuentes ya existentes, sin instrumentación nueva:
//!
//! - **Estaciones.** Cada corrida nativa de `relay` deja una línea en
//!   `tiempos.jsonl` del dir de máquina (`AGENT_RELAY_DIR` o
//!   `~/.agent-relay`): comando, ms y llamadas `git`/`gh`. La tabla
//!   [`estacion_de`] mapea cada subcomando a una estación con tipo
//!   (`trabajo`, `espera` o `acompaña`); lo que no está en la tabla cae en
//!   «sin estación» con su nombre, nunca se pierde en silencio.
//! - **Pérdidas del flujo.** Cada etapa del ciclo
//!   (Lanzado → Arrancado → Entregado → PR → merge) dice cuántos pedidos
//!   entraron, cuántos salieron sin llegar a la siguiente (por
//!   `Descartado.motivo`, con `atascado: …` agrupado como `atascado`) y
//!   cuántos siguen en curso.
//!
//! Las corridas de prueba no cuentan por construcción: la suite apunta
//! `AGENT_RELAY_DIR` a un dir temporal (TIEMPOS-SIN-TESTS), así que sus
//! líneas nunca llegan al archivo que aquí se lee.
//!
//! Solo lectura; el reloj lo pone quien llama (ventana o últimas 24 h).

use super::fuentes::Fuentes;
use super::{Medida, Ventana};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Estación que no está en la tabla: cuenta igual, con su nombre.
pub const SIN_ESTACION: &str = "sin estación";

/// Fuente común de las medidas de línea (como las demás medidas).
pub const FUENTE_TIEMPOS: &str =
    "tiempos.jsonl del dir de máquina (una línea por corrida: comando, ms, git/gh)";

const ETAPAS: [(&str, &str); 5] = [
    ("Lanzado", "Lanzado"),
    ("Arrancado", "Arrancado"),
    ("Entregado", "Entregado"),
    ("PrAbierta", "PR"),
    ("Cerrado", "merge"),
];

/// Tipo de estación: trabajo suma, espera y acompaña se muestran aparte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tipo {
    Trabajo,
    Espera,
    Acompana,
}

impl Tipo {
    /// Nombre en minúsculas para el texto de la medida.
    pub fn nombre(self) -> &'static str {
        match self {
            Tipo::Trabajo => "trabajo",
            Tipo::Espera => "espera",
            Tipo::Acompana => "acompaña",
        }
    }
}

/// (prefijo de `cmd`, estación, tipo): el primer prefijo que casa gana.
/// `cmd` es `subcomando [primera palabra]` tal como `tiempos` lo registra.
const TABLA: &[(&str, &str, Tipo)] = &[
    ("recursos slot", "Espera de cupo", Tipo::Espera),
    ("despliegue cupo", "Espera de cupo", Tipo::Espera),
    ("lanzar vigia", "Vigía", Tipo::Acompana),
    ("lanzar", "Lanzar", Tipo::Trabajo),
    ("dev_worktree entregar", "Entregar", Tipo::Trabajo),
    ("dev_worktree entregar-encolado", "Entregar", Tipo::Trabajo),
    ("dev_worktree retocar", "Entregar", Tipo::Trabajo),
    ("dev_worktree registrar-pr", "Registrar PR", Tipo::Trabajo),
    (
        "dev_worktree registrar-preview",
        "Registrar PR",
        Tipo::Trabajo,
    ),
    ("dev_worktree aprobar", "Firma y revisión", Tipo::Trabajo),
    ("dev_worktree revisar", "Firma y revisión", Tipo::Trabajo),
    ("verificar", "Firma y revisión", Tipo::Trabajo),
    ("gate_cola", "Gate y merge", Tipo::Trabajo),
    ("gate", "Gate y merge", Tipo::Trabajo),
    ("dev_worktree mergear", "Gate y merge", Tipo::Trabajo),
    ("dev_worktree fusionar", "Gate y merge", Tipo::Trabajo),
    ("dev_worktree integrar", "Gate y merge", Tipo::Trabajo),
    ("trinquete", "Gate y merge", Tipo::Trabajo),
    ("check_report", "Gate y merge", Tipo::Trabajo),
    ("dev_worktree cerrar", "Cierre y descarte", Tipo::Trabajo),
    (
        "dev_worktree cerrar_tras_merge",
        "Cierre y descarte",
        Tipo::Trabajo,
    ),
    ("dev_worktree descartar", "Cierre y descarte", Tipo::Trabajo),
    ("dev_worktree linea", "Cierre y descarte", Tipo::Trabajo),
    ("dev_worktree retener", "Cierre y descarte", Tipo::Trabajo),
    ("dev_worktree soltar", "Cierre y descarte", Tipo::Trabajo),
    (
        "dev_worktree retirar_ticket",
        "Cierre y descarte",
        Tipo::Trabajo,
    ),
    ("inbox", "Buzón y avisos", Tipo::Trabajo),
    ("avisos", "Buzón y avisos", Tipo::Trabajo),
    ("panel", "Tablero", Tipo::Trabajo),
    ("metricas", "Tablero", Tipo::Trabajo),
    ("medir", "Tablero", Tipo::Trabajo),
    ("dev_worktree reubicar", "Reubicar", Tipo::Trabajo),
];

fn casa(cmd: &str, pref: &str) -> bool {
    cmd == pref || cmd.starts_with(&format!("{pref} "))
}

/// Estación y tipo del `cmd` de una línea de `tiempos.jsonl, o `None`
/// cuando no está en la tabla (el llamador lo cuenta como «sin estación»).
pub fn estacion_de(cmd: &str) -> Option<(&'static str, Tipo)> {
    TABLA
        .iter()
        .find(|(pref, _, _)| casa(cmd, pref))
        .map(|(_, estacion, tipo)| (*estacion, *tipo))
}

/// Una corrida de `relay` según `tiempos.jsonl`: instante (epoch s),
/// comando, ms y llamadas `git`/`gh` con sus ms.
#[derive(Debug, Clone)]
pub struct Uso {
    pub ts: i64,
    pub cmd: String,
    pub ms: u64,
    pub git_n: u64,
    pub git_ms: u64,
    pub gh_n: u64,
    pub gh_ms: u64,
}

fn par_int(v: &serde_json::Value, i: usize) -> u64 {
    v.get(i).and_then(serde_json::Value::as_u64).unwrap_or(0)
}

/// Líneas de `ruta` con `ts` en `[desde_s, hasta_s]`; `None` cuando el
/// archivo no se puede leer. Las líneas rotas no adivinan: se saltan.
pub fn leer_usos(ruta: &Path, desde_s: i64, hasta_s: i64) -> Option<Vec<Uso>> {
    let texto = std::fs::read_to_string(ruta).ok()?;
    let mut out = Vec::new();
    for linea in texto.lines() {
        let v: serde_json::Value = match serde_json::from_str(linea) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let (Some(ts), Some(cmd), Some(ms)) = (
            v.get("ts").and_then(serde_json::Value::as_i64),
            v.get("cmd").and_then(serde_json::Value::as_str),
            v.get("ms").and_then(serde_json::Value::as_u64),
        ) else {
            continue;
        };
        if ts < desde_s || ts > hasta_s {
            continue;
        }
        let (git, gh) = (v.get("git"), v.get("gh"));
        out.push(Uso {
            ts,
            cmd: cmd.to_string(),
            ms,
            git_n: git.map_or(0, |g| par_int(g, 0)),
            git_ms: git.map_or(0, |g| par_int(g, 1)),
            gh_n: gh.map_or(0, |g| par_int(g, 0)),
            gh_ms: gh.map_or(0, |g| par_int(g, 1)),
        });
    }
    Some(out)
}

/// Agregado de una estación sobre la ventana.
#[derive(Debug, Clone)]
pub struct Fila {
    pub estacion: String,
    pub tipo: Tipo,
    pub llamadas: usize,
    pub horas: f64,
    pub p50: f64,
    pub p90: f64,
    pub git_n: u64,
    pub git_h: f64,
    pub gh_n: u64,
    pub gh_h: f64,
    /// Subcomando de la estación con más horas.
    pub top_cmd: String,
    pub top_horas: f64,
    /// Solo «sin estación»: los subcomandos contados, por nombre.
    pub cmds: Vec<String>,
}

fn percentil(mut vals: Vec<f64>, q: f64) -> f64 {
    vals.sort_by(f64::total_cmp);
    vals[((q * vals.len() as f64).ceil() as usize).saturating_sub(1)]
}

/// Una fila por estación con llamadas (más la de «sin estación» cuando hay
/// comandos fuera de tabla): `trabajo` ordenado por horas, luego `espera`,
/// luego `acompaña`, y «sin estación» al final.
pub fn agregar(usos: &[Uso]) -> Vec<Fila> {
    let mut grupos: BTreeMap<String, Vec<&Uso>> = BTreeMap::new();
    for u in usos {
        let estacion = estacion_de(&u.cmd).map_or(SIN_ESTACION, |(e, _)| e);
        grupos.entry(estacion.to_string()).or_default().push(u);
    }
    let mut filas: Vec<Fila> = grupos
        .into_iter()
        .map(|(estacion, us)| {
            let tipo = estacion_de_fila(&estacion, &us);
            let horas: f64 = us.iter().map(|u| u.ms as f64).sum::<f64>() / 3_600_000.0;
            let h_vals: Vec<f64> = us.iter().map(|u| u.ms as f64 / 3_600_000.0).collect();
            let mut por_cmd: BTreeMap<&str, f64> = BTreeMap::new();
            for u in &us {
                *por_cmd.entry(u.cmd.as_str()).or_default() += u.ms as f64 / 3_600_000.0;
            }
            let (top_cmd, top_horas) = por_cmd
                .iter()
                .max_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)))
                .map_or(("", 0.0), |(c, h)| (*c, *h));
            let mut cmds: Vec<String> = if estacion == SIN_ESTACION {
                por_cmd.keys().map(|c| c.to_string()).collect()
            } else {
                Vec::new()
            };
            cmds.sort();
            Fila {
                estacion,
                tipo,
                llamadas: us.len(),
                horas,
                p50: percentil(h_vals.clone(), 0.5),
                p90: percentil(h_vals, 0.9),
                git_n: us.iter().map(|u| u.git_n).sum(),
                git_h: us.iter().map(|u| u.git_ms as f64).sum::<f64>() / 3_600_000.0,
                gh_n: us.iter().map(|u| u.gh_n).sum(),
                gh_h: us.iter().map(|u| u.gh_ms as f64).sum::<f64>() / 3_600_000.0,
                top_cmd: top_cmd.to_string(),
                top_horas,
                cmds,
            }
        })
        .collect();
    filas.sort_by(|a, b| {
        rango(a)
            .cmp(&rango(b))
            .then(b.horas.total_cmp(&a.horas))
            .then(a.estacion.cmp(&b.estacion))
    });
    filas
}

fn estacion_de_fila(estacion: &str, us: &[&Uso]) -> Tipo {
    if estacion == SIN_ESTACION {
        return Tipo::Trabajo;
    }
    us.first()
        .and_then(|u| estacion_de(&u.cmd))
        .map_or(Tipo::Trabajo, |(_, t)| t)
}

fn rango(f: &Fila) -> u8 {
    if f.estacion == SIN_ESTACION {
        3
    } else {
        match f.tipo {
            Tipo::Trabajo => 0,
            Tipo::Espera => 1,
            Tipo::Acompana => 2,
        }
    }
}

/// `git` por llamada de cada fila, las 3 primeras (denominador > 0).
pub fn top_git(filas: &[Fila]) -> Vec<(&str, f64)> {
    let mut v: Vec<(&str, f64)> = filas
        .iter()
        .filter(|f| f.llamadas > 0)
        .map(|f| (f.estacion.as_str(), f.git_n as f64 / f.llamadas as f64))
        .collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    v.truncate(3);
    v
}

fn fila_texto(f: &Fila) -> String {
    let mut t = format!(
        "{} llamadas · {:.2} h · p50 {:.2} h · p90 {:.2} h · git {} en {:.2} h · gh {} en {:.2} h · top: {} {:.2} h",
        f.llamadas, f.horas, f.p50, f.p90, f.git_n, f.git_h, f.gh_n, f.gh_h, f.top_cmd, f.top_horas,
    );
    if f.estacion == SIN_ESTACION {
        t.push_str(&format!(" · cmds: {}", f.cmds.join(", ")));
    }
    t
}

/// Medidas «9. Línea»: el resumen (total que cuadra con `tiempos.jsonl` y
/// top 3 por `git`/llamada) más una por estación con llamadas. Sin usos,
/// una sola medida `sin dato` con el porqué.
pub fn medidas_linea(usos: Option<Vec<Uso>>, v: &Ventana) -> Vec<Medida> {
    let Some(usos) = usos else {
        return vec![Medida::nueva(
            "9. Línea",
            "sin dato: tiempos (sin tiempos.jsonl en el dir de máquina)".to_string(),
            FUENTE_TIEMPOS,
            "corridas de relay en la ventana (n=0)".to_string(),
            v,
        )];
    };
    if usos.is_empty() {
        return vec![Medida::nueva(
            "9. Línea",
            "sin dato: tiempos (sin corridas en la ventana)".to_string(),
            FUENTE_TIEMPOS,
            "corridas de relay en la ventana (n=0)".to_string(),
            v,
        )];
    }
    let filas = agregar(&usos);
    let total: f64 = filas.iter().map(|f| f.horas).sum();
    let top = top_git(&filas)
        .iter()
        .map(|(e, g)| format!("{e} {g:.1}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut medidas = vec![Medida::nueva(
        "9. Línea",
        format!(
            "{} llamadas · {total:.2} h en total (cuadra con tiempos.jsonl: {total:.2} h) · top git/llamada: {top}",
            usos.len()
        ),
        FUENTE_TIEMPOS,
        format!(
            "corridas de relay con ts en la ventana (n={}); fuera de ventana no cuentan y las de prueba no escriben aquí (TIEMPOS-SIN-TESTS)",
            usos.len()
        ),
        v,
    )];
    for f in &filas {
        let nombre = format!("9. Línea: {} ({})", f.estacion, f.tipo.nombre());
        medidas.push(Medida::nueva(
            &nombre,
            fila_texto(f),
            FUENTE_TIEMPOS,
            format!("corridas de la estación en la ventana (n={})", f.llamadas),
            v,
        ));
    }
    medidas
}

/// Causa de pérdida de un pedido: el `motivo` del `Descartado`, con
/// `atascado: …` agrupado como `atascado` y los dígitos normalizados
/// (igual que la medida 7); sin motivo registrado, como la medida 7.
fn causa(motivo: Option<&str>) -> String {
    match motivo {
        Some(m) if m.starts_with("atascado") => "atascado".to_string(),
        Some(m) => super::medidas::normalize_reason(m),
        None => "(no reason recorded)".to_string(),
    }
}

/// Un `Descartado`: instante (o `None` sin sello) y motivo (o `None`).
type Descarte = (Option<i64>, Option<String>);

/// Medida «10. Flujo»: por etapa del ciclo, cuántos pedidos entraron,
/// cuántos llegaron a la siguiente, cuántos se perdieron (por causa) y
/// cuántos siguen en curso. La cohorte son los pedidos con `Lanzado` en la
/// ventana; las etapas siguientes valen en cualquier instante posterior.
/// `entered == llegado + perdidos + en curso` por construcción.
pub fn medida_flujo(f: &Fuentes, v: &Ventana) -> Medida {
    const FUENTE: &str =
        "inbox/.relay/eventos.db eventos (Lanzado, Arrancado, Entregado, PrAbierta, Cerrado, Descartado)";
    if !f.typed_events_db {
        return Medida::nueva(
            "10. Flujo: pérdidas por etapa",
            "sin dato: flujo (no readable inbox/.relay/eventos.db)".to_string(),
            FUENTE,
            "pedidos con Lanzado en la ventana (n=0)".to_string(),
            v,
        );
    }
    let mut primero: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut presentes: BTreeSet<(String, String)> = BTreeSet::new();
    let mut descartados: BTreeMap<String, Vec<Descarte>> = BTreeMap::new();
    for e in &f.typed_events {
        let es_etapa = ETAPAS.iter().any(|(k, _)| *k == e.kind);
        if !es_etapa && e.kind != "Descartado" {
            continue;
        }
        presentes.insert((e.request.clone(), e.kind.clone()));
        if e.kind == "Descartado" {
            descartados
                .entry(e.request.clone())
                .or_default()
                .push((e.ts.map(|t| t.utc), e.reason.clone()));
            continue;
        }
        if let Some(ts) = e.ts {
            primero
                .entry((e.request.clone(), e.kind.clone()))
                .and_modify(|t| *t = (*t).min(ts.utc))
                .or_insert(ts.utc);
        }
    }
    let cohorte: BTreeSet<String> = presentes
        .iter()
        .filter(|(_, k)| k == "Lanzado")
        .map(|(r, _)| r.clone())
        .filter(|r| {
            primero
                .get(&(r.clone(), "Lanzado".to_string()))
                .is_some_and(|t| v.inicio.utc <= *t && *t <= v.fin.utc)
        })
        .collect();
    if cohorte.is_empty() {
        return Medida::nueva(
            "10. Flujo: pérdidas por etapa",
            "sin dato: flujo (no Lanzado events in the window)".to_string(),
            FUENTE,
            "pedidos con Lanzado en la ventana (n=0)".to_string(),
            v,
        );
    }
    let mut tramos = Vec::new();
    for w in ETAPAS.windows(2) {
        let [(ek, enombre), (nk, nnombre)] = w else {
            continue;
        };
        let (mut llegados, mut en_curso, mut causas): (usize, usize, BTreeMap<String, usize>) =
            (0, 0, BTreeMap::new());
        let cohorte_etapa: Vec<&String> = cohorte
            .iter()
            .filter(|r| presentes.contains(&((*r).clone(), ek.to_string())))
            .collect();
        let entrados = cohorte_etapa.len();
        for r in cohorte_etapa {
            let s_ts = primero.get(&(r.clone(), ek.to_string())).copied();
            let n_visto = presentes.contains(&(r.clone(), nk.to_string()));
            let n_ts = primero.get(&(r.clone(), nk.to_string())).copied();
            // Observado cuenta como llegado salvo que ambos sellos
            // parseen y el siguiente sea anterior.
            let llega = n_visto
                && match (s_ts, n_ts) {
                    (Some(s), Some(n)) => n >= s,
                    _ => true,
                };
            if llega {
                llegados += 1;
                continue;
            }
            let motivo = descartados
                .get(r)
                .and_then(|ds| {
                    ds.iter()
                        .filter(|(t, _)| match (s_ts, *t) {
                            (Some(s), Some(dt)) => dt >= s,
                            _ => true,
                        })
                        .min_by_key(|(t, _)| *t)
                })
                .map(|(_, m)| causa(m.as_deref()));
            match motivo {
                Some(c) => *causas.entry(c).or_insert(0) += 1,
                None => en_curso += 1,
            }
        }
        let perdidos: usize = causas.values().sum();
        let detalle = if perdidos == 0 {
            "pierden 0".to_string()
        } else {
            let mut por_causa: Vec<(&String, &usize)> = causas.iter().collect();
            por_causa.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            format!(
                "pierden {perdidos} ({})",
                por_causa
                    .iter()
                    .map(|(c, n)| format!("{c}={n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        tramos.push(format!(
            "{enombre} n={entrados} → {nnombre} {llegados} · {detalle} · en curso {en_curso}"
        ));
    }
    Medida::nueva(
        "10. Flujo: pérdidas por etapa",
        tramos.join("; "),
        FUENTE,
        format!("pedidos con Lanzado en la ventana (n={})", cohorte.len()),
        v,
    )
}

/// Estación de `trabajo` con más horas en `usos` (ya acotados a 24 h por
/// quien llama) y sus horas: la fila del panel. `None` sin trabajo.
pub fn cima_trabajo(usos: &[Uso]) -> Option<(String, f64)> {
    let mut por_estacion: BTreeMap<String, f64> = BTreeMap::new();
    for u in usos {
        if estacion_de(&u.cmd).is_none_or(|(_, t)| t != Tipo::Trabajo) {
            continue;
        }
        let (e, _) = estacion_de(&u.cmd).unwrap_or((SIN_ESTACION, Tipo::Trabajo));
        *por_estacion.entry(e.to_string()).or_default() += u.ms as f64 / 3_600_000.0;
    }
    por_estacion
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .filter(|(_, h)| *h > 0.0)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn uso(cmd: &str, ts: i64, ms: u64, git_n: u64, git_ms: u64) -> Uso {
        Uso {
            ts,
            cmd: cmd.into(),
            ms,
            git_n,
            git_ms,
            gh_n: 0,
            gh_ms: 0,
        }
    }

    #[test]
    fn la_tabla_cubre_las_once_estaciones() {
        let mut vistas = BTreeSet::new();
        for (_, e, _) in TABLA {
            vistas.insert(*e);
        }
        for e in [
            "Lanzar",
            "Espera de cupo",
            "Entregar",
            "Registrar PR",
            "Firma y revisión",
            "Gate y merge",
            "Cierre y descarte",
            "Buzón y avisos",
            "Tablero",
            "Reubicar",
            "Vigía",
        ] {
            assert!(vistas.contains(e), "{e}");
        }
    }

    #[test]
    fn cada_subcomando_conocido_tiene_tipo() {
        assert_eq!(estacion_de("lanzar"), Some(("Lanzar", Tipo::Trabajo)));
        assert_eq!(
            estacion_de("recursos slot"),
            Some(("Espera de cupo", Tipo::Espera))
        );
        assert_eq!(
            estacion_de("despliegue cupo"),
            Some(("Espera de cupo", Tipo::Espera))
        );
        assert_eq!(
            estacion_de("dev_worktree entregar"),
            Some(("Entregar", Tipo::Trabajo))
        );
        assert_eq!(
            estacion_de("dev_worktree registrar-pr"),
            Some(("Registrar PR", Tipo::Trabajo))
        );
        assert_eq!(
            estacion_de("gate_cola ejecutar"),
            Some(("Gate y merge", Tipo::Trabajo))
        );
        assert_eq!(
            estacion_de("dev_worktree mergear"),
            Some(("Gate y merge", Tipo::Trabajo))
        );
        assert_eq!(
            estacion_de("dev_worktree cerrar"),
            Some(("Cierre y descarte", Tipo::Trabajo))
        );
        assert_eq!(
            estacion_de("dev_worktree linea descartar"),
            Some(("Cierre y descarte", Tipo::Trabajo))
        );
        assert_eq!(
            estacion_de("inbox avisar"),
            Some(("Buzón y avisos", Tipo::Trabajo))
        );
        assert_eq!(estacion_de("panel"), Some(("Tablero", Tipo::Trabajo)));
        assert_eq!(estacion_de("metricas"), Some(("Tablero", Tipo::Trabajo)));
        assert_eq!(
            estacion_de("dev_worktree reubicar"),
            Some(("Reubicar", Tipo::Trabajo))
        );
        assert_eq!(estacion_de("lanzar vigia"), Some(("Vigía", Tipo::Acompana)));
        // Lo desconocido no se pierde: el llamador lo cuenta como sin estación.
        assert_eq!(estacion_de("frobnicar algo"), None);
        assert_eq!(estacion_de("despertar"), None);
    }

    #[test]
    fn el_vigia_no_casa_como_lanzar() {
        // El orden de la tabla gana el prefijo largo antes que el corto.
        assert_ne!(estacion_de("lanzar vigia"), estacion_de("lanzar inbox"));
    }

    #[test]
    fn leer_usos_recorta_ventana_y_salta_lo_roto() {
        let dir = tempfile::tempdir().unwrap();
        let ruta = dir.path().join("tiempos.jsonl");
        std::fs::write(
            &ruta,
            "{\"ts\":100,\"cmd\":\"panel\",\"ms\":1000,\"code\":0,\"git\":[2,50],\"gh\":[0,0]}\n\
             rota\n\
             {\"ts\":50,\"cmd\":\"panel\",\"ms\":1000}\n\
             {\"ts\":200,\"cmd\":\"panel\",\"ms\":1000}\n\
             {\"ts\":100,\"cmd\":7,\"ms\":1000}\n",
        )
        .unwrap();
        let usos = leer_usos(&ruta, 100, 150).unwrap();
        assert_eq!(usos.len(), 1);
        assert_eq!(usos[0].cmd, "panel");
        assert_eq!((usos[0].git_n, usos[0].git_ms), (2, 50));
        assert!(leer_usos(&dir.path().join("noexiste"), 0, 9).is_none());
    }

    #[test]
    fn agregar_aparta_trabajo_de_espera_y_acompana() {
        let us = vec![
            uso("lanzar vigia", 1, 90 * 3_600_000, 0, 0),
            uso("recursos slot", 1, 20 * 3_600_000, 0, 0),
            uso("dev_worktree entregar", 1, 5 * 3_600_000, 10, 3_600_000),
            uso("panel", 1, 3 * 3_600_000, 0, 0),
            uso("frobnicar algo", 1, 60_000, 0, 0),
        ];
        let filas = agregar(&us);
        let nombres: Vec<&str> = filas.iter().map(|f| f.estacion.as_str()).collect();
        assert_eq!(
            nombres,
            [
                "Entregar",
                "Tablero",
                "Espera de cupo",
                "Vigía",
                SIN_ESTACION
            ]
        );
        let espera = filas
            .iter()
            .find(|f| f.estacion == "Espera de cupo")
            .unwrap();
        assert_eq!((espera.tipo, espera.horas), (Tipo::Espera, 20.0));
        let sin = filas.iter().find(|f| f.estacion == SIN_ESTACION).unwrap();
        assert_eq!(sin.cmds, ["frobnicar algo"]);
        let top = top_git(&filas);
        assert_eq!(top[0].0, "Entregar");
        assert!((top[0].1 - 10.0).abs() < 1e-9);
    }
}
