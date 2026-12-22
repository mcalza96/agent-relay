//! Honest metrics of a management (RUST-82): DORA, rework, reds, deployment.
//!
//! Read-only over the management tree, git and `gh` (both injected); the only
//! write is `observabilidad/METRICAS-<date>.md`. Every measure names its
//! source and denominator; a missing datum says `sin dato`, it is never
//! estimated. The clock is an argument: nothing here reads it.

pub mod actos_pm;
pub mod despertar;
pub mod despliegue;
pub mod fecha;
pub mod fuentes;
pub mod gate_tests;
pub mod linea;
pub mod medidas;
pub mod medir;
pub mod mensajes;
pub mod presupuesto;
pub mod revisores;
pub mod supervisor;
pub mod turnos;
pub mod uso;

use fecha::Ts;
use fuentes::Fuentes;
use relay_git::Git;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// Text of a missing datum.
pub const SIN: &str = "sin dato";

/// What `gh release list` answered for one repository.
#[derive(Debug, Clone, Default)]
pub struct Releases {
    /// Repository asked (`owner/name`).
    pub repo: String,
    /// Raw JSON, or `None` when the source is unavailable.
    pub list: Option<String>,
}

/// `gh release list` of the external releases repository (read-only).
pub trait Gh {
    /// Releases of the measured `project`; the caller resolves which
    /// repository publishes them.
    fn releases(&self, project: Option<&Path>) -> Releases;
}

/// One cut shared by every measure.
#[derive(Debug, Clone, Copy)]
pub struct Ventana {
    pub inicio: Ts,
    pub fin: Ts,
    pub dias: i64,
}

impl Ventana {
    pub fn nueva(dias: i64, ahora: Ts) -> Ventana {
        Ventana {
            inicio: ahora.mas(-dias * 86_400),
            fin: ahora,
            dias,
        }
    }

    pub fn dentro(&self, ts: Option<Ts>) -> bool {
        ts.is_some_and(|t| self.inicio <= t && t <= self.fin)
    }

    pub fn texto(&self) -> String {
        format!(
            "{} → {} ({} días)",
            self.inicio.iso(),
            self.fin.iso(),
            self.dias
        )
    }

    /// Calendar dates the window touches (7 rolling days are usually 8).
    pub fn calendario(&self) -> i64 {
        self.fin.dia() - self.inicio.dia() + 1
    }
}

/// One row of the table.
#[derive(Debug, Clone)]
pub struct Medida {
    pub nombre: String,
    pub valor: String,
    pub fuente: String,
    pub denominador: String,
    pub desde: String,
}

impl Medida {
    pub fn nueva(
        nombre: &str,
        valor: String,
        fuente: impl Into<String>,
        denominador: String,
        v: &Ventana,
    ) -> Medida {
        Medida {
            nombre: nombre.into(),
            valor,
            fuente: fuente.into(),
            denominador,
            desde: v.inicio.fecha(),
        }
    }

    /// The row as JSON (`relay metricas --json`).
    pub fn json(&self) -> Value {
        json!({
            "nombre": self.nombre, "valor": self.valor, "fuente": self.fuente,
            "denominador": self.denominador, "desde": self.desde,
        })
    }

    fn fila(&self) -> String {
        format!(
            "| {} | {} | {} | {} | {} |",
            self.nombre, self.valor, self.fuente, self.denominador, self.desde
        )
    }
}

/// `p%` of `parte/total`, or `sin dato` without a denominator.
pub fn porcentaje(parte: Option<i64>, total: i64) -> String {
    match parte {
        Some(p) if total != 0 => format!("{:.1} % ({p}/{total})", 100.0 * p as f64 / total as f64),
        _ => format!("{SIN}: denominador sin datos"),
    }
}

/// Unit of the samples `p50_p90` renders, with its precision.
#[derive(Debug, Clone, Copy)]
pub enum Unidad {
    /// Hour spans, two decimals.
    Horas,
    /// Minute spans, one decimal.
    Minutos,
}

/// `p50 · p90 · n` of the samples (nearest rank) in `unidad`.
pub fn p50_p90(valores: &[f64], unidad: Unidad) -> String {
    if valores.is_empty() {
        return SIN.to_string();
    }
    let mut o = valores.to_vec();
    o.sort_by(f64::total_cmp);
    let q = |q: f64| o[((q * o.len() as f64).ceil() as usize).saturating_sub(1)];
    let (p50, p90, n) = (q(0.5), q(0.9), o.len());
    match unidad {
        Unidad::Horas => format!("p50 {p50:.2} h · p90 {p90:.2} h · n={n}"),
        Unidad::Minutos => format!("p50 {p50:.1} min · p90 {p90:.1} min · n={n}"),
    }
}

/// Markdown table of `medidas`, one row each with source and denominator.
pub fn tabla(medidas: &[Medida]) -> String {
    let mut t = vec![
        "| métrica | valor | fuente | denominador | desde |".to_string(),
        "|---|---|---|---|---|".to_string(),
    ];
    t.extend(medidas.iter().map(Medida::fila));
    t.join("\n")
}

/// The finished report.
pub struct Informe {
    pub gestion: PathBuf,
    pub repo: Option<PathBuf>,
    pub ventana: Ventana,
    pub comando: String,
    pub medidas: Vec<Medida>,
    /// Per-project gate report (time split, slow tests, flaky tests).
    pub gate_tests: Vec<gate_tests::ProjectReport>,
    pub linea: linea::Linea,
    pub perdidas: linea::Perdidas,
}

impl Informe {
    pub fn tabla(&self) -> String {
        tabla(&self.medidas)
    }

    pub fn repo_texto(&self) -> String {
        self.repo
            .as_ref()
            .map_or(SIN.to_string(), |r| r.display().to_string())
    }

    pub fn markdown(&self) -> String {
        format!(
            "# Métricas sinceras — {}\n\n- Comando: `{}`\n- Ventana: {}\n- Repo: `{}`\n\n{}\n\n{}\n\n{}\n\n\
             Regla: cada métrica declara fuente y denominador; lo que no está registrado se dice \
             `sin dato`, nunca se estima.\n",
            self.ventana.fin.fecha(),
            self.comando,
            self.ventana.texto(),
            self.repo.as_ref().map_or_else(
                || format!("{SIN}: repo de la gestión"),
                |r| r.display().to_string()
            ),
            self.tabla(),
            self.linea.render(),
            self.perdidas.render()
        )
    }

    /// Machine-readable surface (`relay metricas --json`).
    pub fn json(&self) -> Value {
        json!({
            "comando": self.comando,
            "ventana": self.ventana.texto(),
            "repo": self.repo_texto(),
            "medidas": self.medidas.iter().map(Medida::json).collect::<Vec<_>>(),
            "gate_tests": serde_json::to_value(&self.gate_tests).unwrap_or(Value::Null),
            "linea": self.linea.json(),
            "perdidas": self.perdidas.json(),
        })
    }
}

/// Measures a management. Single injection point for tests. The token
/// reader comes from the harness adapter of the caller (the core only sums
/// and attributes); `None` leaves measure 4 without a reader. `tiempos` is
/// the machine registry dir holding `tiempos.jsonl` (`AGENT_RELAY_DIR`,
/// else `~/.agent-relay`); `None` leaves measure 9 without a source.
#[allow(clippy::too_many_arguments)]
pub fn medir(
    gestion: &Path,
    dias: i64,
    ahora: Ts,
    git: &dyn Git,
    gh: &dyn Gh,
    skill_root: Option<&Path>,
    lector: Option<despliegue::LectorTokens>,
    tiempos: Option<&Path>,
) -> Informe {
    let ventana = Ventana::nueva(dias, ahora);
    let f = Fuentes::reunir(gestion, None, &ventana, git, gh);
    let m8 = turnos::m8_turnos(&f, &ventana, lector.as_ref());
    let mut medidas = vec![
        medidas::m1_lead_time(&f, &ventana),
        medidas::m2_rondas(&f, &ventana),
        medidas::m3_rojos(&f, &ventana),
        despliegue::m4_costo(&f, &ventana, lector),
    ];
    medidas.extend(despliegue::m5_despliegue(&f, &ventana, skill_root));
    medidas.push(despliegue::m6_decisiones(&f, &ventana));
    medidas.push(medidas::m7_relaunches(&f, &ventana));
    medidas.push(m8);
    let gate_tests = gate_tests::analyze_en(&f.gates, &ventana, git, f.repo.as_deref());
    medidas.extend(gate_tests::measures(&gate_tests, &ventana));
    let (m9, linea) = linea::medir_linea(tiempos, &ventana);
    let (m10, perdidas) = linea::medir_perdidas(&f, &ventana);
    medidas.push(m9);
    medidas.push(m10);
    medidas.push(despertar::m11_latencia_despertar(&f, &ventana));
    let voces = revisores::Voces::leer(gestion, f.repo.as_deref());
    let es_pm = |actor: &str| voces.de(actor) == Some(revisores::Voice::Pm);
    medidas.extend(actos_pm::measures(
        &actos_pm::Fuente::leer(gestion, &f.typed_events),
        &es_pm,
        &ventana,
    ));
    Informe {
        gestion: gestion.to_path_buf(),
        repo: f.repo.clone(),
        ventana,
        comando: format!("relay metricas {} --dias {dias}", gestion.display()),
        medidas,
        gate_tests,
        linea,
        perdidas,
    }
}

/// The only write: `observabilidad/METRICAS-<date>.md` inside the management.
pub fn escribir(informe: &Informe) -> std::io::Result<PathBuf> {
    let destino = informe
        .gestion
        .join("observabilidad")
        .join(format!("METRICAS-{}.md", informe.ventana.fin.fecha()));
    if let Some(dir) = destino.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&destino, informe.markdown())?;
    Ok(destino)
}
