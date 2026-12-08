//! The red-merge alarm with its real world (EVENTOS-T1c, ports
//! `approvals.alarma_merge_rojo` and `_atribuir_merge`): attribution over
//! the gate base, the current main, the status line with the queue and the
//! book, and waking the drainer. Bridge ops `merge.alarma` (the legacy
//! notice) and `gate.veredicto_merge` (the cohort event).

use crate::avisos_real::EntornoReal;
use crate::lanzamiento::gestion_de;
use relay_avisos::envio::Entorno;
use relay_gate::cola::Entrada;
use relay_gate::evidencia::{self, FilaJuez};
use relay_gate::{atribucion, cola_io, cola_reintento, heredado};
use relay_git::arbol::{Git, GitCli};
use relay_request::alarmas::{self, Mundo};
use serde_json::{json, Value};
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
        gestion_de(Path::new(project))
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

    fn linea(&self, p: &Entrada) -> String {
        let gestion = self.gestion(p);
        let cola = cola_io::leer(&gestion).unwrap_or_default();
        let libro = libro(&gestion);
        let reposo = relay_core::reloj::SinReposo;
        relay_gate::cola_linea::linea_estado(
            p,
            &relay_gate::cola_linea::Contexto {
                cola: &cola,
                libro: &libro,
                ahora: self.entorno.ahora(),
                reposo: &reposo,
                motor_integra: false,
            },
        )
    }

    fn despertar_cola(&self, gestion: &Path) {
        if let Some(relay) = &self.entorno.relay {
            crate::merge_encolar::despertar_drenador(gestion, relay);
        }
    }

    fn ahora(&self) -> (f64, String) {
        (self.entorno.ahora(), self.entorno.cuando())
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

/// `cola.reencolar_espera`: `{gestion, main_sha?}` → `{ids}`, the waiting
/// rows whose main moved and no longer fails their tests.
pub fn op_reencolar_espera(payload: &Value) -> Result<Value, String> {
    let gestion = PathBuf::from(texto(payload, "gestion")?);
    let fijo = payload.get("main_sha").and_then(Value::as_str);
    let main_de = |project: &str| match fijo {
        Some(s) => Some(s.to_string()),
        None => MundoAlarma::git(Path::new(project), &["rev-parse", MAIN]),
    };
    let fallos = |project: &str| fallos_de_main(&gestion, project);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let iso = crate::consumidor::ahora_iso();
    let ids = cola_reintento::reencolar_espera(&gestion, &main_de, &fallos, ts, &iso)
        .map_err(|e| e.to_string())?;
    Ok(json!({ "ids": ids }))
}

fn texto<'a>(payload: &'a Value, k: &str) -> Result<&'a str, String> {
    payload
        .get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("falta {k}"))
}

/// `merge.alarma`: `{root, tool, fila, estado, detalle?}` → `{texto}` (null
/// when the fact was already noticed). `tool` is the agent-relay checkout
/// whose gate runs the attribution.
pub fn op_alarma(payload: &Value) -> Result<Value, String> {
    let root = PathBuf::from(texto(payload, "root")?);
    let estado = texto(payload, "estado")?;
    let detalle = payload.get("detalle").and_then(Value::as_str).unwrap_or("");
    let fila: Entrada = serde_json::from_value(payload.get("fila").cloned().unwrap_or_default())
        .map_err(|e| format!("fila: {e}"))?;
    let tool = PathBuf::from(texto(payload, "tool")?);
    let mundo = MundoAlarma::nuevo(&root, std::env::current_exe().ok(), tool);
    let texto = alarmas::alarma_merge_rojo(&root, &fila, estado, detalle, &mundo)?;
    Ok(json!({ "texto": texto }))
}

/// `gate.veredicto_merge`: `{root, pr, head, verde}` → `{cohorte}`, the
/// cohort orders that took the verdict as a typed event (0 → legacy path).
pub fn op_veredicto(payload: &Value) -> Result<Value, String> {
    use relay_core::evento::Evento;
    let root = PathBuf::from(texto(payload, "root")?);
    let pr = payload
        .get("pr")
        .and_then(Value::as_u64)
        .ok_or("falta pr")?;
    let head = relay_core::ids::Sha::nuevo(texto(payload, "head")?).map_err(|e| e.to_string())?;
    let verde = payload
        .get("verde")
        .and_then(Value::as_bool)
        .ok_or("falta verde")?;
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
    let n = crate::cohorte_eventos::registrar(&root, pr, "gate-cola", &en, hecho)?;
    Ok(json!({ "cohorte": n }))
}
