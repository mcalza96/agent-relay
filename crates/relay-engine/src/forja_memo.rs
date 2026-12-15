//! Forge memo of the motor pass (MOTOR-PASADA-BARATA §2).
//!
//! GitHub por cambios: una sola llamada por pasada lista las PRs abiertas
//! con `updated_at` y `head`; `conversacion` y `pr_de_forja` vuelven a leer
//! una PR solo si su `updated_at` avanzó desde lo guardado, y una PR que
//! ya no está en la lista de abiertas se consulta una sola vez: su estado
//! final queda guardado. El memo vive bajo `.relay/` de la gestión; un
//! `updated_at` desconocido (vacío) relee siempre (fail closed).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::Value;

/// File name of the memo under `<gestion>/.relay/`.
pub const MEMO_NOMBRE: &str = "forja-memo.json";

/// What the memo remembers of one `(repo, pr)`.
#[derive(Debug, Default, Clone)]
struct MemoPr {
    /// `updated_at` of the open listing the bodies were read under.
    actualizada: String,
    /// `issues/<pr>/comments` body, when read.
    comentarios: Option<Value>,
    /// `pulls/<pr>/commits` body, when read.
    commits: Option<Value>,
    /// Raw PR body when the PR was seen closed or merged.
    final_pr: Option<Value>,
}

/// Disk memo of forge reads, keyed `(repo, pr)`.
pub struct ForjaMemo {
    ruta: PathBuf,
    por_pr: BTreeMap<(String, u64), MemoPr>,
    sucia: bool,
}

impl ForjaMemo {
    /// Empty memo that never touches disk (tests without gestion).
    pub fn vacio() -> Self {
        ForjaMemo {
            ruta: PathBuf::new(),
            por_pr: BTreeMap::new(),
            sucia: false,
        }
    }

    /// Memo of `gestion` (an `inbox` dir resolves to its parent).
    pub fn cargar(gestion: &Path) -> Self {
        let base = if gestion.file_name().is_some_and(|n| n == "inbox") {
            gestion.parent().unwrap_or(gestion)
        } else {
            gestion
        };
        let ruta = base.join(".relay").join(MEMO_NOMBRE);
        let por_pr = std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| MemoPr::tabla_de(&v))
            .unwrap_or_default();
        ForjaMemo {
            ruta,
            por_pr,
            sucia: false,
        }
    }

    /// Cached `(comments, commits)` when they were read under this same
    /// non-empty `updated_at`. Anything else reads as a miss.
    pub fn conversacion(&self, repo: &str, pr: u64, actualizada: &str) -> Option<(Value, Value)> {
        if actualizada.is_empty() {
            return None;
        }
        let memo = self.por_pr.get(&(repo.to_string(), pr))?;
        if memo.actualizada != actualizada {
            return None;
        }
        match (&memo.comentarios, &memo.commits) {
            (Some(comentarios), Some(commits)) => Some((comentarios.clone(), commits.clone())),
            _ => None,
        }
    }

    /// Records bodies read under `actualizada`.
    pub fn record_conversacion(
        &mut self,
        repo: &str,
        pr: u64,
        actualizada: &str,
        comentarios: Value,
        commits: Value,
    ) {
        let memo = self.por_pr.entry((repo.to_string(), pr)).or_default();
        memo.actualizada = actualizada.to_string();
        memo.comentarios = Some(comentarios);
        memo.commits = Some(commits);
        self.sucia = true;
        self.guardar();
    }

    /// Raw PR body when the PR was already seen closed or merged.
    pub fn final_pr(&self, repo: &str, pr: u64) -> Option<Value> {
        self.por_pr
            .get(&(repo.to_string(), pr))
            .and_then(|m| m.final_pr.clone())
    }

    /// Records the final state of a PR no longer open.
    pub fn record_final(&mut self, repo: &str, pr: u64, pr_json: Value) {
        let memo = self.por_pr.entry((repo.to_string(), pr)).or_default();
        memo.final_pr = Some(pr_json);
        self.sucia = true;
        self.guardar();
    }

    /// Whether the raw PR body reads as no longer open.
    pub fn es_final(pr: &Value) -> bool {
        pr.get("state").and_then(Value::as_str) == Some("closed")
            || pr.get("merged_at").is_some_and(|m| !m.is_null())
            || pr
                .get("merged")
                .is_some_and(|m| m.as_bool().unwrap_or(false))
    }

    fn guardar(&self) {
        if !self.sucia || self.ruta.as_os_str().is_empty() {
            return;
        }
        let mut mapa = serde_json::Map::new();
        for ((repo, pr), memo) in &self.por_pr {
            mapa.insert(
                format!("{repo}#{pr}"),
                serde_json::json!({
                    "actualizada": memo.actualizada,
                    "comentarios": memo.comentarios,
                    "commits": memo.commits,
                    "final": memo.final_pr,
                }),
            );
        }
        if let Some(padre) = self.ruta.parent() {
            if std::fs::create_dir_all(padre).is_err() {
                return;
            }
        }
        let tmp = self.ruta.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::Value::Object(mapa).to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &self.ruta);
        }
    }
}

impl MemoPr {
    fn tabla_de(v: &Value) -> Option<BTreeMap<(String, u64), MemoPr>> {
        let mapa = v.as_object()?;
        let mut tabla = BTreeMap::new();
        for (clave, memo) in mapa {
            let (repo, pr) = clave.rsplit_once('#')?;
            let pr: u64 = pr.parse().ok()?;
            let objeto = memo.as_object()?;
            let valor = |k: &str| objeto.get(k).cloned().filter(|x| !x.is_null());
            tabla.insert(
                (repo.to_string(), pr),
                MemoPr {
                    actualizada: objeto
                        .get("actualizada")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    comentarios: valor("comentarios"),
                    commits: valor("commits"),
                    final_pr: valor("final"),
                },
            );
        }
        Some(tabla)
    }
}

/// Open-PR listing of one motor pass, shared by every reader of the
/// pass: `conversacion`, `pr_de_forja` and `relevo` ask through it, so each
/// project lists once per pass however many phases read it. The daemon tick
/// builds one per project and hands the same [`Rc`] to both steps; a step
/// used alone falls back to its own listing.
#[derive(Default)]
pub struct ListadoForja {
    por_proyecto: std::cell::RefCell<BTreeMap<String, Option<Vec<relay_git::PullResumida>>>>,
}

impl ListadoForja {
    /// Empty listing: the first read of each project lists, the rest share.
    #[must_use]
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// Shareable handle to an empty listing.
    #[must_use]
    pub fn compartido() -> Rc<Self> {
        Rc::new(Self::nuevo())
    }

    /// Open PRs of `proyecto`: the pass's cached answer, or `listar` on
    /// the first read of the pass.
    pub fn de(
        &self,
        proyecto: &str,
        listar: impl FnOnce() -> Option<Vec<relay_git::PullResumida>>,
    ) -> Option<Vec<relay_git::PullResumida>> {
        if let Some(v) = self.por_proyecto.borrow().get(proyecto) {
            return v.clone();
        }
        let lista = listar();
        self.por_proyecto
            .borrow_mut()
            .insert(proyecto.to_string(), lista.clone());
        lista
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    fn memo_en(tmp: &std::path::Path) -> ForjaMemo {
        ForjaMemo::cargar(&tmp.join("inbox"))
    }

    #[test]
    fn conversacion_sale_del_memo_sin_updated_at_nuevo() {
        let tmp = tempfile::tempdir().unwrap();
        let comentarios = json!([{"id": 1}]);
        let commits = json!([{"sha": "abc"}]);
        let mut memo = memo_en(tmp.path());
        assert_eq!(memo.conversacion("o/a", 7, "2026-12-14T00:00:00Z"), None);
        memo.record_conversacion(
            "o/a",
            7,
            "2026-12-14T00:00:00Z",
            comentarios.clone(),
            commits.clone(),
        );
        // Segunda pasada, memo recargado del disco: misma `updated_at`.
        let segunda = memo_en(tmp.path());
        assert_eq!(
            segunda.conversacion("o/a", 7, "2026-12-14T00:00:00Z"),
            Some((comentarios, commits))
        );
    }

    #[test]
    fn updated_at_nuevo_invalida_la_conversacion_guardada() {
        let tmp = tempfile::tempdir().unwrap();
        let mut memo = memo_en(tmp.path());
        memo.record_conversacion("o/a", 7, "vieja", json!([]), json!([]));
        let segunda = memo_en(tmp.path());
        assert_eq!(segunda.conversacion("o/a", 7, "nueva"), None);
        assert_eq!(segunda.conversacion("o/a", 7, ""), None);
    }

    #[test]
    fn pr_cerrada_queda_guardada_una_sola_vez() {
        let tmp = tempfile::tempdir().unwrap();
        let mut memo = memo_en(tmp.path());
        assert_eq!(memo.final_pr("o/a", 9), None);
        memo.record_final("o/a", 9, json!({"state": "closed", "number": 9}));
        let segunda = memo_en(tmp.path());
        assert_eq!(
            segunda
                .final_pr("o/a", 9)
                .and_then(|v| v.get("number").and_then(Value::as_u64)),
            Some(9)
        );
    }
}
