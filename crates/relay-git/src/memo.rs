//! Persistent memo of immutable git facts (MOTOR-PASADA-BARATA §1).
//!
//! «El SHA X está en `origin/main`» no cambia una vez que es cierto: el
//! positivo se guarda bajo `.relay/` de la gestión, con el SHA como clave.
//! La entrada se invalida cuando el `origin/main` que la vio ya no es el
//! actual (misma historia, mismo tip: un positivo solo vale bajo su main).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::arbol::Git;

/// File name of the memo under `<gestion>/.relay/`.
pub const MEMO_NOMBRE: &str = "git-memo.json";

/// One repo's memo: the main tip the positives were seen under, plus the
/// SHAs known inside it.
#[derive(Debug, Default, Clone)]
struct RepoMemo {
    main: String,
    dentro: BTreeSet<String>,
}

/// Persistent positive cache of `sha ∈ origin/main`, per repo.
pub struct MemoGit {
    ruta: PathBuf,
    repos: BTreeMap<String, RepoMemo>,
    /// `origin/main` tips already resolved by this instance: one
    /// `rev-parse` per repo per instance, shared by every reader.
    mains: HashMap<String, String>,
    sucia: bool,
}

impl MemoGit {
    /// Memo of `base`: `base` itself when it is not an `inbox` dir, else its
    /// parent (the gestion). Missing or corrupt files read as empty.
    pub fn cargar(base: &Path) -> Self {
        let ruta = ruta_memo(base);
        let repos = std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| repos_de(&v))
            .unwrap_or_default();
        MemoGit {
            ruta,
            repos,
            mains: HashMap::new(),
            sucia: false,
        }
    }

    /// Whether `sha` is in `origin/main` of `repo`, consulting the memo
    /// before git. Only positives persist; anything else answers `false`
    /// without writing.
    pub fn en_main(&mut self, git: &dyn Git, repo: &Path, sha: &str) -> bool {
        let sha = sha.trim().to_ascii_lowercase();
        if sha.is_empty() {
            return false;
        }
        let clave = repo.to_string_lossy().into_owned();
        let main = match self.mains.get(&clave).cloned() {
            Some(m) => m,
            None => {
                let m = git
                    .correr(repo, &["rev-parse", "origin/main"])
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                self.mains.insert(clave.clone(), m.clone());
                m
            }
        };
        if main.is_empty() {
            return false;
        }
        let entrada = self.repos.entry(clave).or_default();
        if entrada.main != main {
            entrada.main = main;
            entrada.dentro.clear();
            self.sucia = true;
        }
        if entrada.dentro.contains(&sha) {
            return true;
        }
        let dentro = crate::ancestro(git, repo, &sha, "origin/main").unwrap_or(false);
        if dentro {
            entrada.dentro.insert(sha);
            self.sucia = true;
            self.guardar();
        }
        dentro
    }

    /// Persists the memo when it changed. Best-effort: a failure never
    /// fails the caller.
    pub fn guardar(&self) {
        if !self.sucia {
            return;
        }
        let mut mapa = serde_json::Map::new();
        for (repo, memo) in &self.repos {
            mapa.insert(
                repo.clone(),
                serde_json::json!({
                    "main": memo.main,
                    "dentro": memo.dentro.iter().collect::<Vec<_>>(),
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

/// Memo path for `base` (an `inbox` dir or the gestion itself).
pub fn ruta_memo(base: &Path) -> PathBuf {
    let gestion = if base.file_name().is_some_and(|n| n == "inbox") {
        base.parent().unwrap_or(base)
    } else {
        base
    };
    gestion.join(".relay").join(MEMO_NOMBRE)
}

fn repos_de(v: &serde_json::Value) -> Option<BTreeMap<String, RepoMemo>> {
    let mapa = v.as_object()?;
    let mut repos = BTreeMap::new();
    for (repo, memo) in mapa {
        let main = memo.get("main")?.as_str()?.to_string();
        let dentro = memo
            .get("dentro")?
            .as_array()?
            .iter()
            .filter_map(|s| s.as_str().map(|x| x.to_ascii_lowercase()))
            .collect();
        repos.insert(repo.clone(), RepoMemo { main, dentro });
    }
    Some(repos)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::Error;
    use std::cell::RefCell;

    /// Counting double over scripted answers.
    struct Contado {
        respuestas: RefCell<HashMap<String, Result<String, String>>>,
        llamadas: RefCell<Vec<String>>,
    }

    impl Git for Contado {
        fn correr(&self, _repo: &Path, args: &[&str]) -> Result<String, Error> {
            let clave = args.join(" ");
            self.llamadas.borrow_mut().push(clave.clone());
            match self.respuestas.borrow().get(&clave) {
                Some(Ok(s)) => Ok(s.clone()),
                Some(Err(d)) => Err(Error::Git {
                    args: clave,
                    detalle: d.clone(),
                }),
                None => Err(Error::Git {
                    args: clave,
                    detalle: "sin respuesta del doble".into(),
                }),
            }
        }
    }

    fn doble() -> Contado {
        let mut respuestas = HashMap::new();
        respuestas.insert(
            "rev-parse origin/main".into(),
            Ok("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
        );
        respuestas.insert(
            "merge-base --is-ancestor bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb origin/main".into(),
            Ok(String::new()),
        );
        Contado {
            respuestas: RefCell::new(respuestas),
            llamadas: RefCell::new(Vec::new()),
        }
    }

    const SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn un_sha_ya_visto_no_vuelve_a_consultarse() {
        let tmp = tempfile::tempdir().unwrap();
        let git = doble();
        let repo = Path::new("/repo");
        let mut memo = MemoGit::cargar(tmp.path());
        assert!(memo.en_main(&git, repo, SHA));
        let merge_primera = git
            .llamadas
            .borrow()
            .iter()
            .filter(|l| l.starts_with("merge-base"))
            .count();
        assert_eq!(merge_primera, 1);
        // Segunda pasada, memo nuevo sobre el mismo disco: el SHA sale del
        // memo sin volver a preguntar `merge-base`.
        let mut segunda = MemoGit::cargar(tmp.path());
        assert!(segunda.en_main(&git, repo, SHA));
        let merge_total = git
            .llamadas
            .borrow()
            .iter()
            .filter(|l| l.starts_with("merge-base"))
            .count();
        assert_eq!(merge_total, 1, "el SHA memoizado no re-pregunta merge-base");
    }

    #[test]
    fn main_nuevo_invalida_el_memo() {
        let tmp = tempfile::tempdir().unwrap();
        let git = doble();
        let repo = Path::new("/repo");
        let mut memo = MemoGit::cargar(tmp.path());
        assert!(memo.en_main(&git, repo, SHA));
        // `origin/main` avanzó: el positivo viejo ya no vale sin re-preguntar.
        git.respuestas.borrow_mut().insert(
            "rev-parse origin/main".into(),
            Ok("dddddddddddddddddddddddddddddddddddddddd".into()),
        );
        let mut tercera = MemoGit::cargar(tmp.path());
        assert!(tercera.en_main(&git, repo, SHA));
        let merge_total = git
            .llamadas
            .borrow()
            .iter()
            .filter(|l| l.starts_with("merge-base"))
            .count();
        assert_eq!(merge_total, 2, "con main nuevo el SHA se verifica de nuevo");
    }
}
