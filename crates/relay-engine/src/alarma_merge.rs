//! The red-merge alarm with its real world (EVENTOS-T1c, ports
//! `approvals.alarma_merge_rojo` and `_atribuir_merge`): attribution over
//! the gate base, the current main, the status line with the queue and the
//! book, and waking the drainer. Bridge ops `merge.alarma` (the legacy
//! notice) and `gate.veredicto_merge` (the cohort event).

use crate::avisos_real::EntornoReal;
use relay_avisos::envio::Entorno;
use relay_gate::cola::Entrada;
use relay_gate::evidencia::{self, FilaJuez};
use relay_gate::{atribucion, cola_reintento, heredado};
use relay_git::arbol::{Git, GitCli};
use relay_request::alarmas::Mundo;
use serde_json::Value;
use std::path::{Path, PathBuf};

const MAIN: &str = "refs/remotes/origin/main";

/// The alarm world over the real mailboxes, git and queue.
pub struct MundoAlarma {
    entorno: EntornoReal,
    tool: PathBuf,
}

impl MundoAlarma {
    #[must_use]
    pub fn nuevo(root: &Path, relay: Option<PathBuf>, tool: PathBuf) -> Self {
        Self {
            entorno: EntornoReal {
                root: root.to_path_buf(),
                relay,
            },
            tool,
        }
    }

    fn git(project: &Path, args: &[&str]) -> Option<String> {
        let salida = GitCli.correr(project, args).ok()?;
        Some(salida.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn resto<'a>(p: &'a Entrada, k: &str) -> Option<&'a str> {
        p.resto
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    }

    /// The gate base: `gate_base`, else merge-base(base | main, fusion).
    ///
    /// # Errors
    /// When main cannot be read and the row declares no base.
    pub fn base(p: &Entrada, project: &Path) -> Result<String, String> {
        if let Some(b) = Self::resto(p, "gate_base") {
            return Ok(b.to_string());
        }
        let base = Self::resto(p, "base")
            .map(str::to_string)
            .or_else(|| Self::git(project, &["rev-parse", MAIN]))
            .ok_or("no se pudo leer main")?;
        Ok(match Self::resto(p, "fusion") {
            Some(f) => Self::git(project, &["merge-base", &base, f]).unwrap_or(base),
            None => base,
        })
    }
}

impl Mundo for MundoAlarma {
    fn entorno(&self) -> &dyn Entorno {
        &self.entorno
    }

    fn gestion(&self, p: &Entrada) -> PathBuf {
        let project = cola_reintento::proyecto(p);
        if project.is_empty() {
            let root = &self.entorno.root;
            return root
                .parent()
                .map_or_else(|| root.clone(), Path::to_path_buf);
        }
        relay_config::gestion_declarada(Path::new(project))
    }

    fn atribuir(&self, p: &Entrada, tests: &[String]) -> (String, String, String) {
        let project = PathBuf::from(cola_reintento::proyecto(p));
        let no = |r: String| (atribucion::NO_CONCLUYENTE.to_string(), r, String::new());
        let base = match Self::base(p, &project) {
            Ok(b) => b,
            Err(r) => return no(r),
        };
        let gestion = self.gestion(p);
        match heredado::pedido(&project, &gestion, &self.tool, &base, tests) {
            Ok(pedido) => {
                let (veredicto, razon) = atribucion::atribuir_rojo(&pedido, &GitCli);
                (veredicto, razon, base)
            }
            Err(r) => no(r),
        }
    }

    fn main_actual(&self, p: &Entrada) -> Option<String> {
        let project = cola_reintento::proyecto(p);
        (!project.is_empty())
            .then(|| Self::git(Path::new(project), &["rev-parse", MAIN]))
            .flatten()
    }

    fn despertar_cola(&self, gestion: &Path) {
        if let Some(relay) = &self.entorno.relay {
            crate::merge_encolar::despertar_drenador(gestion, relay);
        }
    }

    fn epoch_and_stamp(&self) -> (f64, String) {
        (self.entorno.epoch(), self.entorno.cuando())
    }
}

/// The gate book (`.sesiones/gates.jsonl`), one value per row.
fn libro(gestion: &Path) -> Vec<Value> {
    std::fs::read_to_string(relay_gate::delivery::book_path(gestion))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Tests main fails today in `project`, by the book's judge (MAIN-ROJO-UNA-REGLA);
/// `[]` when its tree has current green or no data.
fn fallos_de_main(gestion: &Path, project: &str) -> Vec<String> {
    let raiz = Path::new(project);
    let Some(arbol) = MundoAlarma::git(raiz, &["rev-parse", &format!("{MAIN}^{{tree}}")]) else {
        return Vec::new();
    };
    let nombre = raiz.file_name().map(|n| n.to_string_lossy().into_owned());
    let filas: Vec<FilaJuez> = libro(gestion)
        .iter()
        .filter_map(Value::as_object)
        .filter(|r| r.get("proyecto").and_then(Value::as_str) == nombre.as_deref())
        .map(|r| FilaJuez {
            verde: relay_gate::delivery::green(r),
            ..FilaJuez::desde_valor(&Value::Object(r.clone()))
        })
        .collect();
    evidencia::fallos_en(&filas, &arbol)
}

/// `gate.veredicto_merge` as a direct call: records the typed cohort
/// event for the verdict and returns how many cohort orders took it
/// (0 → legacy path).
pub fn veredicto(root: &Path, pr: u64, head: &str, verde: bool) -> Result<usize, String> {
    use relay_core::evento::Evento;
    let head = relay_core::ids::Sha::nuevo(head).map_err(|e| e.to_string())?;
    let ahora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let en = relay_gate::delivery::iso_utc(ahora);
    let hecho = |pedido, actor, en| Evento::GateTerminado {
        pedido,
        head: head.clone(),
        verde,
        actor,
        en,
    };
    crate::cohorte_eventos::registrar(root, pr, "gate-cola", &en, hecho)
}

/// `cola.reencolar_espera` as a direct call: the waiting rows whose main
/// moved and no longer fails their tests.
pub fn reencolar_espera(gestion: &Path, main_sha: Option<&str>) -> Result<Vec<String>, String> {
    let main_de = |project: &str| match main_sha {
        Some(s) => Some(s.to_string()),
        None => MundoAlarma::git(Path::new(project), &["rev-parse", MAIN]),
    };
    let fallos = |project: &str| fallos_de_main(gestion, project);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let iso = crate::consumidor::ahora_iso();
    cola_reintento::reencolar_espera(gestion, &main_de, &fallos, ts, &iso)
        .map_err(|e| e.to_string())
}
