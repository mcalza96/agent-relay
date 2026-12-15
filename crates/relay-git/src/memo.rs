//! Persistent memo of immutable git facts (MOTOR-PASADA-BARATA §1).
//!
//! «El SHA X está en `origin/main`» no cambia una vez que es cierto: el
//! positivo se guarda bajo `.relay/` de la gestión, con el SHA como clave.
//! La entrada se invalida cuando el `origin/main` que la vio ya no es el
//! actual (misma historia, mismo tip: un positivo solo vale bajo su main).
//! El negativo bajo un tip («X no está en `origin/main@M`») también es
//! inmutable mientras el tip no avance, así que se memoiza con la misma
//! clave e invalidación: sin él, cada recibo fuera de main paga su propio
//! `merge-base` y el conteo de `git` crece con los tickets (ESTADO-LENTO).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::arbol::Git;

/// File name of the memo under `<gestion>/.relay/`.
pub const MEMO_NOMBRE: &str = "git-memo.json";

/// One repo's memo: the main tip the positives were seen under, plus the
/// SHAs known inside (`dentro`) and outside (`fuera`) it. Both sets only
/// hold under `main`: when the tip moves, everything is re-verified.
#[derive(Debug, Default, Clone)]
struct RepoMemo {
    main: String,
    dentro: BTreeSet<String>,
    fuera: BTreeSet<String>,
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
    pub fn sabe_en_main(&mut self, git: &dyn Git, repo: &Path, sha: &str) -> bool {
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
            entrada.fuera.clear();
            self.sucia = true;
        }
        if entrada.dentro.contains(&sha) {
            return true;
        }
        if entrada.fuera.contains(&sha) {
            return false;
        }
        let dentro = crate::ancestro(git, repo, &sha, "origin/main").unwrap_or(false);
        if dentro {
            entrada.dentro.insert(sha);
        } else {
            entrada.fuera.insert(sha);
        }
        self.sucia = true;
        self.guardar();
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
                    "fuera": memo.fuera.iter().collect::<Vec<_>>(),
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
        // Memos written before negatives were memoized carry no `fuera`:
        // they read as "nothing known outside yet", never as corrupt.
        let fuera = memo
            .get("fuera")
            .and_then(|f| f.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(|x| x.to_ascii_lowercase()))
                    .collect()
            })
            .unwrap_or_default();
        repos.insert(
            repo.clone(),
            RepoMemo {
                main,
                dentro,
                fuera,
            },
        );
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
    /// A SHA with no scripted `merge-base` answer: the double fails it,
    /// so it reads as outside `origin/main` (the ESTADO-LENTO case: one
    /// `merge-base` per receipt sharing an unmerged commit).
    const FUERA: &str = "cccccccccccccccccccccccccccccccccccccccc";

    #[test]
    fn un_sha_ya_visto_no_vuelve_a_consultarse() {
        let tmp = tempfile::tempdir().unwrap();
        let git = doble();
        let repo = Path::new("/repo");
        let mut memo = MemoGit::cargar(tmp.path());
        assert!(memo.sabe_en_main(&git, repo, SHA));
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
        assert!(segunda.sabe_en_main(&git, repo, SHA));
        let merge_total = git
            .llamadas
            .borrow()
            .iter()
            .filter(|l| l.starts_with("merge-base"))
            .count();
        assert_eq!(merge_total, 1, "el SHA memoizado no re-pregunta merge-base");
    }

    fn merge_llamadas(git: &Contado) -> usize {
        git.llamadas
            .borrow()
            .iter()
            .filter(|l| l.starts_with("merge-base"))
            .count()
    }

    #[test]
    fn un_sha_fuera_de_main_no_vuelve_a_consultarse_bajo_el_mismo_tip() {
        let tmp = tempfile::tempdir().unwrap();
        let git = doble();
        let repo = Path::new("/repo");
        let mut memo = MemoGit::cargar(tmp.path());
        assert!(!memo.sabe_en_main(&git, repo, FUERA));
        assert_eq!(merge_llamadas(&git), 1);
        // Misma instancia, mismo SHA: el negativo sale de la memoria.
        assert!(!memo.sabe_en_main(&git, repo, FUERA));
        assert_eq!(
            merge_llamadas(&git),
            1,
            "el negativo memoizado no re-pregunta"
        );
        // Memo nuevo sobre el mismo disco: el negativo persiste bajo el tip.
        let mut segunda = MemoGit::cargar(tmp.path());
        assert!(!segunda.sabe_en_main(&git, repo, FUERA));
        assert_eq!(
            merge_llamadas(&git),
            1,
            "el negativo en disco no re-pregunta"
        );
        // `origin/main` avanzó: el negativo viejo ya no vale sin re-preguntar.
        git.respuestas.borrow_mut().insert(
            "rev-parse origin/main".into(),
            Ok("dddddddddddddddddddddddddddddddddddddddd".into()),
        );
        let mut tercera = MemoGit::cargar(tmp.path());
        assert!(!tercera.sabe_en_main(&git, repo, FUERA));
        assert_eq!(
            merge_llamadas(&git),
            2,
            "con main nuevo el SHA se verifica de nuevo"
        );
    }

    #[test]
    fn main_nuevo_invalida_el_memo() {
        let tmp = tempfile::tempdir().unwrap();
        let git = doble();
        let repo = Path::new("/repo");
        let mut memo = MemoGit::cargar(tmp.path());
        assert!(memo.sabe_en_main(&git, repo, SHA));
        // `origin/main` avanzó: el positivo viejo ya no vale sin re-preguntar.
        git.respuestas.borrow_mut().insert(
            "rev-parse origin/main".into(),
            Ok("dddddddddddddddddddddddddddddddddddddddd".into()),
        );
        let mut tercera = MemoGit::cargar(tmp.path());
        assert!(tercera.sabe_en_main(&git, repo, SHA));
        let merge_total = git
            .llamadas
            .borrow()
            .iter()
            .filter(|l| l.starts_with("merge-base"))
            .count();
        assert_eq!(merge_total, 2, "con main nuevo el SHA se verifica de nuevo");
    }

    #[test]
    fn un_memo_viejo_sin_fuera_se_lee_vacio() {
        let tmp = tempfile::tempdir().unwrap();
        // Forma que escribía el commit anterior: sin campo `fuera`.
        std::fs::create_dir_all(tmp.path().join(".relay")).unwrap();
        std::fs::write(
            tmp.path().join(".relay").join("git-memo.json"),
            r#"{"/repo":{"main":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","dentro":[]}}"#,
        )
        .unwrap();
        let git = doble();
        let repo = Path::new("/repo");
        let mut memo = MemoGit::cargar(tmp.path());
        // El memo viejo se lee (no se descarta por corrupto): el negativo
        // paga un `merge-base` y desde entonces queda memoizado.
        assert!(!memo.sabe_en_main(&git, repo, FUERA));
        assert_eq!(merge_llamadas(&git), 1);
        assert!(!memo.sabe_en_main(&git, repo, FUERA));
        assert_eq!(
            merge_llamadas(&git),
            1,
            "tras leer el memo viejo el negativo ya memoiza"
        );
    }
}
