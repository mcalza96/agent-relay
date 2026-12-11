//! PM integration lines (`.lineas/<name>.json`): record path, reader, liveness
//! and the live destination a launch can start from.
//!
//! Port of `core.records.line`/`_line_path`, `messaging.mailbox._linea_activa`
//! and `worktree.lines.destino` (RUST-66 tramo 3a). The engine's projection
//! reads lines through this module.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Git queries a line's liveness needs.
pub trait GitLinea {
    /// `rev-parse --verify <rev>^{commit}` (None when the ref is missing).
    fn revision(&self, repo: &str, rev: &str) -> Option<String>;
    /// Whether `head` is an ancestor of `main` (`merge-base --is-ancestor`).
    fn ancestro(&self, repo: &str, head: &str, main: &str) -> bool;
    /// `rev-parse --verify origin/main` (None without git).
    fn principal(&self, repo: &str) -> Option<String>;
}

/// `^[A-Za-z0-9][A-Za-z0-9._-]*$`, like `core.records._NOMBRE_ID`.
pub fn nombre_valido(nombre: &str) -> bool {
    let mut letras = nombre.chars();
    match letras.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    letras.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `<root>/.lineas/<name>.json`; an invalid name is an error, never a path.
pub fn ruta(root: &Path, nombre: &str) -> Result<PathBuf, String> {
    if !nombre_valido(nombre) {
        return Err("id de pedido inválido".to_string());
    }
    Ok(root.join(".lineas").join(format!("{nombre}.json")))
}

/// The line record, or the error `records.line` raises.
pub fn leer(root: &Path, nombre: &str) -> Result<Value, String> {
    let path = ruta(root, nombre)?;
    if !path.is_file() {
        return Err(format!(
            "la línea {nombre} no existe; ábrela con dev_worktree.py linea abrir"
        ));
    }
    let texto = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    serde_json::from_str(&texto).map_err(|e| e.to_string())
}

/// A line with a live worktree: it exists, is not retired, and its directory is there.
pub fn destino(root: &Path, nombre: &str) -> Option<Value> {
    let linea = leer(root, nombre).ok()?;
    let estado = linea.get("status").and_then(Value::as_str);
    if matches!(estado, Some("closed" | "discarded")) {
        return None;
    }
    let directorio = linea.get("directory").and_then(Value::as_str).unwrap_or("");
    if directorio.is_empty() || !Path::new(directorio).is_dir() {
        return None;
    }
    Some(linea)
}

/// `messaging.mailbox._linea_en_main`: `None` while the line is active (or in
/// doubt), `Some("")` when its branch is gone, `Some(main)` when its head is
/// already in main.
///
/// A project that cannot be observed declares no retired branches: that is
/// doubt and fail-closes to active, like Python (and like missing git).
pub fn linea_en_main<G: GitLinea + ?Sized>(
    proyecto: &str,
    rama: &str,
    base: Option<&str>,
    git: &G,
) -> Option<String> {
    if proyecto.is_empty() || rama.is_empty() || !Path::new(proyecto).is_dir() {
        return None;
    }
    let head = git.revision(proyecto, rama).unwrap_or_default();
    if head.is_empty() {
        return Some(String::new());
    }
    if base.is_some_and(|b| !b.is_empty() && head == b) {
        return None;
    }
    let main = git.principal(proyecto).filter(|m| !m.is_empty())?;
    git.ancestro(proyecto, &head, &main).then_some(main)
}

/// `_linea_en_main is None ⇒ activa`: merged head retires the line.
pub fn linea_activa<G: GitLinea + ?Sized>(
    proyecto: &str,
    rama: &str,
    base: Option<&str>,
    git: &G,
) -> bool {
    linea_en_main(proyecto, rama, base, git).is_none()
}

/// Liveness of a line record (`project`, `branch`, `base` keys).
pub fn registro_activo<G: GitLinea + ?Sized>(linea: &Value, git: &G) -> bool {
    let campo = |k: &str| linea.get(k).and_then(Value::as_str).unwrap_or("");
    linea_activa(
        campo("project"),
        campo("branch"),
        linea.get("base").and_then(Value::as_str),
        git,
    )
}

/// `worktree.lines._registro_activo`: the record exists, parses and its line
/// is still active; anything else is `false` (fail-closed).
pub fn registro_vivo<G: GitLinea + ?Sized>(root: &Path, nombre: &str, git: &G) -> bool {
    let Ok(ruta) = ruta(root, nombre) else {
        return false;
    };
    std::fs::read_to_string(ruta)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .is_some_and(|v| registro_activo(&v, git))
}

/// `messaging.mailbox._lineas_abiertas`: active records of `.lineas/*.json`
/// (sorted by path; unreadable or branchless records are skipped).
pub fn abiertas<G: GitLinea + ?Sized>(root: &Path, git: &G) -> Vec<Value> {
    let Ok(rd) = std::fs::read_dir(root.join(".lineas")) else {
        return Vec::new();
    };
    let mut rutas: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    rutas.sort();
    rutas
        .into_iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .filter_map(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| {
            v.is_object()
                && v.get("branch")
                    .and_then(Value::as_str)
                    .is_some_and(|b| !b.is_empty())
        })
        .filter(|v| registro_activo(v, git))
        .collect()
}

fn pr_de(datos: &Value) -> Option<u64> {
    datos.get("pr").and_then(Value::as_u64)
}

/// `worktree.lines._pr_de_linea`: the PR that freezes the line, the lowest
/// one among its non-final receipts (T-CONGELA). The table answers when it
/// exists ([`relay_log::consultas::recibos_de_linea`]); without one, the
/// same filter over the files.
pub fn pr_de_linea(root: &Path, nombre: &str) -> Option<u64> {
    if let Some(base) = crate::recibos::base_si_hay(root) {
        return relay_log::recibos_de_linea(&base, nombre)
            .unwrap_or_default()
            .iter()
            .filter(|f| {
                !f.datos
                    .get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|s| {
                        crate::register_pr::FINAL.contains(&relay_log::consultas::normalizar(s))
                    })
            })
            .filter_map(|f| pr_de(&f.datos))
            .min();
    }
    crate::recibos::recibos_con_ruta(root)
        .iter()
        .filter(|(_, _, d)| d.get("linea").and_then(Value::as_str) == Some(nombre))
        .filter(|(_, _, d)| {
            !d.get("status").and_then(Value::as_str).is_some_and(|s| {
                crate::register_pr::FINAL.contains(&relay_log::consultas::normalizar(s))
            })
        })
        .filter_map(|(_, _, d)| pr_de(d))
        .min()
}

/// `worktree.lines._pr_abierta_de_linea`: the PR of the line's most recently
/// written receipt that registered one (ties: the higher PR). Recency is the
/// row timestamp with a table, the file mtime without one.
pub fn pr_abierta_de_linea(root: &Path, nombre: &str) -> Option<u64> {
    if let Some(base) = crate::recibos::base_si_hay(root) {
        return relay_log::recibos_de_linea(&base, nombre)
            .unwrap_or_default()
            .iter()
            .filter_map(|f| Some((f.ts.clone(), pr_de(&f.datos)?)))
            .max()
            .map(|(_, pr)| pr);
    }
    crate::recibos::recibos_con_ruta(root)
        .iter()
        .filter(|(_, _, d)| d.get("linea").and_then(Value::as_str) == Some(nombre))
        .filter_map(|(_, ruta, d)| {
            let mtime = std::fs::metadata(ruta).and_then(|m| m.modified()).ok()?;
            Some((mtime, pr_de(d)?))
        })
        .max()
        .map(|(_, pr)| pr)
}

/// The real CLI git behind a line's liveness.
pub struct GitCliLinea;

impl GitLinea for GitCliLinea {
    fn revision(&self, repo: &str, rev: &str) -> Option<String> {
        use relay_git::Git;
        relay_git::GitCli
            .correr(
                Path::new(repo),
                &["rev-parse", "--verify", &format!("{rev}^{{commit}}")],
            )
            .ok()
            .map(|s| s.lines().next().unwrap_or("").trim().to_string())
            .filter(|s| !s.is_empty())
    }
    fn ancestro(&self, repo: &str, head: &str, main: &str) -> bool {
        use relay_git::Git;
        relay_git::GitCli
            .correr(
                Path::new(repo),
                &["merge-base", "--is-ancestor", head, main],
            )
            .is_ok()
    }
    fn principal(&self, repo: &str) -> Option<String> {
        use relay_git::Git;
        relay_git::GitCli
            .correr(Path::new(repo), &["rev-parse", "--verify", "origin/main"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }
}

/// [`GitCliLinea`] with the refs read once per repository (PANEL-RAPIDO-LINEAS):
/// one `git for-each-ref` replaces a `rev-parse` per line record, so a
/// management dir with hundreds of closed lines costs one process per
/// project. Names resolve in `rev-parse`'s order (`refs/<r>`, tags, heads,
/// remotes, `remotes/<r>/HEAD`); anything that is not a plain ref name
/// (a sha, `HEAD`, `x^`, `x~1`) goes to the CLI, as before. Built per call,
/// never kept: the cache lives as long as one reading.
#[derive(Default)]
pub struct GitRefsLinea {
    refs: std::cell::RefCell<
        std::collections::HashMap<String, Option<std::collections::HashMap<String, String>>>,
    >,
    ancestros: std::cell::RefCell<std::collections::HashMap<(String, String, String), bool>>,
}

impl GitRefsLinea {
    fn tabla(&self, repo: &str) -> Option<std::collections::HashMap<String, String>> {
        if let Some(t) = self.refs.borrow().get(repo) {
            return t.clone();
        }
        use relay_git::Git;
        let leida = relay_git::GitCli
            .correr(
                Path::new(repo),
                &[
                    "for-each-ref",
                    "--format=%(refname)%09%(objectname)%09%(*objectname)",
                ],
            )
            .ok()
            .map(|s| {
                s.lines()
                    .filter_map(|l| {
                        let mut p = l.split('\t');
                        let nombre = p.next()?;
                        let objeto = p.next()?;
                        let pelado = p.next().unwrap_or("");
                        let sha = if pelado.is_empty() { objeto } else { pelado };
                        Some((nombre.to_string(), sha.to_string()))
                    })
                    .collect()
            });
        self.refs
            .borrow_mut()
            .insert(repo.to_string(), leida.clone());
        leida
    }
}

/// A plain ref name (`pm/x`, `origin/main`), not a sha or a revision expression.
fn nombre_de_ref(rev: &str) -> bool {
    let hex = rev.len() >= 4 && rev.len() <= 64 && rev.chars().all(|c| c.is_ascii_hexdigit());
    !rev.is_empty()
        && rev != "HEAD"
        && !hex
        && !rev.contains(['^', '~', '@', ':', ' ', '*', '?', '['])
}

impl GitLinea for GitRefsLinea {
    fn revision(&self, repo: &str, rev: &str) -> Option<String> {
        if !nombre_de_ref(rev) {
            return GitCliLinea.revision(repo, rev);
        }
        let tabla = self.tabla(repo)?;
        let candidatos = [
            rev.to_string(),
            format!("refs/{rev}"),
            format!("refs/tags/{rev}"),
            format!("refs/heads/{rev}"),
            format!("refs/remotes/{rev}"),
            format!("refs/remotes/{rev}/HEAD"),
        ];
        candidatos
            .iter()
            .filter(|c| c.starts_with("refs/"))
            .find_map(|c| tabla.get(c).cloned())
    }
    fn ancestro(&self, repo: &str, head: &str, main: &str) -> bool {
        let clave = (repo.to_string(), head.to_string(), main.to_string());
        if let Some(v) = self.ancestros.borrow().get(&clave) {
            return *v;
        }
        let v = GitCliLinea.ancestro(repo, head, main);
        self.ancestros.borrow_mut().insert(clave, v);
        v
    }
    fn principal(&self, repo: &str) -> Option<String> {
        self.revision(repo, "origin/main")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod pruebas {
    use super::*;

    struct GitFijo {
        head: Option<&'static str>,
        main: Option<&'static str>,
        fusionada: bool,
    }

    impl GitLinea for GitFijo {
        fn revision(&self, _repo: &str, _rev: &str) -> Option<String> {
            self.head.map(str::to_string)
        }
        fn ancestro(&self, _repo: &str, _head: &str, _main: &str) -> bool {
            self.fusionada
        }
        fn principal(&self, _repo: &str) -> Option<String> {
            self.main.map(str::to_string)
        }
    }

    #[test]
    fn nombre_valido_sigue_el_patron_de_records() {
        for bueno in ["lote-rust", "a", "R.1_x-2"] {
            assert!(nombre_valido(bueno), "{bueno}");
        }
        for malo in ["", "-x", ".x", "a/b", "../x", "a b", "ñ"] {
            assert!(!nombre_valido(malo), "{malo}");
        }
    }

    #[test]
    fn ruta_rechaza_un_nombre_que_escapa() {
        let raiz = Path::new("/r");
        assert_eq!(
            ruta(raiz, "lote-rust").unwrap(),
            PathBuf::from("/r/.lineas/lote-rust.json")
        );
        assert_eq!(ruta(raiz, "../x").unwrap_err(), "id de pedido inválido");
    }

    #[test]
    fn leer_sin_registro_dice_como_abrirla() {
        let tmp = tempfile::tempdir().unwrap();
        let error = leer(tmp.path(), "nada").unwrap_err();
        assert!(error.contains("la línea nada no existe"), "{error}");
    }

    #[test]
    fn destino_exige_directorio_vivo_y_linea_no_retirada() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("wt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(tmp.path().join(".lineas")).unwrap();
        let escribir = |nombre: &str, status: Option<&str>, directorio: &str| {
            let mut datos = serde_json::json!({"linea": nombre, "directory": directorio});
            if let Some(s) = status {
                datos["status"] = Value::from(s);
            }
            std::fs::write(
                tmp.path().join(".lineas").join(format!("{nombre}.json")),
                datos.to_string(),
            )
            .unwrap();
        };
        let vivo = dir.to_str().unwrap();
        escribir("viva", Some("open"), vivo);
        escribir("legado", None, vivo);
        escribir("cerrada", Some("closed"), vivo);
        escribir("descartada", Some("discarded"), vivo);
        escribir("sin-dir", Some("open"), "/no/existe");
        assert!(destino(tmp.path(), "viva").is_some());
        assert!(destino(tmp.path(), "legado").is_some());
        for nombre in ["cerrada", "descartada", "sin-dir", "nada"] {
            assert!(destino(tmp.path(), nombre).is_none(), "{nombre}");
        }
    }

    #[test]
    fn linea_activa_falla_cerrado_ante_la_duda() {
        let tmp = tempfile::tempdir().unwrap();
        let proyecto = tmp.path().to_str().unwrap();
        let git = |head, main, fusionada| GitFijo {
            head,
            main,
            fusionada,
        };
        // Sin proyecto, rama o directorio observables: activa.
        assert!(linea_activa("", "pm/x", None, &git(None, None, false)));
        assert!(linea_activa(proyecto, "", None, &git(None, None, false)));
        assert!(linea_activa(
            "/no/existe",
            "pm/x",
            None,
            &git(None, None, false)
        ));
        // Sin la rama: retirada.
        assert!(!linea_activa(
            proyecto,
            "pm/x",
            None,
            &git(None, Some("m"), false)
        ));
        // Cabeza igual a la base: activa aunque esté en main.
        assert!(linea_activa(
            proyecto,
            "pm/x",
            Some("h"),
            &git(Some("h"), Some("m"), true)
        ));
        // Sin origin/main: activa.
        assert!(linea_activa(
            proyecto,
            "pm/x",
            None,
            &git(Some("h"), None, true)
        ));
        // Fusionada en main: retirada; sin fusionar: activa.
        assert!(!linea_activa(
            proyecto,
            "pm/x",
            None,
            &git(Some("h"), Some("m"), true)
        ));
        assert!(linea_activa(
            proyecto,
            "pm/x",
            None,
            &git(Some("h"), Some("m"), false)
        ));
    }

    #[test]
    fn linea_en_main_distingue_rama_ausente_y_head_en_main() {
        // Port of test_main_una_fuente::test_linea_en_main_ignora_el_main_local's values.
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().to_str().unwrap();
        let sin_rama = GitFijo {
            head: None,
            main: Some("m"),
            fusionada: false,
        };
        assert_eq!(
            linea_en_main(p, "pm/x", None, &sin_rama),
            Some(String::new())
        );
        let en_main = GitFijo {
            head: Some("h"),
            main: Some("m"),
            fusionada: true,
        };
        assert_eq!(
            linea_en_main(p, "pm/x", None, &en_main),
            Some("m".to_string())
        );
        let viva = GitFijo {
            head: Some("h"),
            main: Some("m"),
            fusionada: false,
        };
        assert_eq!(linea_en_main(p, "pm/x", None, &viva), None);
        assert_eq!(
            linea_en_main(p, "pm/x", Some("h"), &en_main),
            None,
            "recién abierta"
        );
        assert_eq!(
            linea_en_main("/no/existe", "pm/x", None, &en_main),
            None,
            "duda"
        );
    }

    #[test]
    fn abiertas_lista_solo_registros_activos_con_rama() {
        let tmp = tempfile::tempdir().unwrap();
        let lineas = tmp.path().join(".lineas");
        std::fs::create_dir_all(&lineas).unwrap();
        let proyecto = tmp.path().to_str().unwrap();
        for (nombre, datos) in [
            (
                "b",
                serde_json::json!({"linea": "b", "branch": "pm/b", "project": proyecto}),
            ),
            (
                "a",
                serde_json::json!({"linea": "a", "branch": "pm/a", "project": proyecto}),
            ),
            (
                "sin-rama",
                serde_json::json!({"linea": "sin-rama", "project": proyecto}),
            ),
        ] {
            std::fs::write(lineas.join(format!("{nombre}.json")), datos.to_string()).unwrap();
        }
        std::fs::write(lineas.join("roto.json"), "{no es json").unwrap();
        std::fs::write(lineas.join("nota.txt"), "{}").unwrap();
        let viva = GitFijo {
            head: Some("h"),
            main: Some("m"),
            fusionada: false,
        };
        let nombres: Vec<&str> = abiertas(tmp.path(), &viva)
            .iter()
            .filter_map(|v| v.get("linea").and_then(Value::as_str))
            .map(|s| if s == "a" { "a" } else { "b" })
            .collect();
        assert_eq!(nombres, ["a", "b"], "ordenadas por ruta");
        let fusionada = GitFijo {
            head: Some("h"),
            main: Some("m"),
            fusionada: true,
        };
        assert!(abiertas(tmp.path(), &fusionada).is_empty());
        assert!(abiertas(&tmp.path().join("nada"), &viva).is_empty());
    }

    #[test]
    fn pr_de_linea_es_la_menor_no_final_y_pr_abierta_la_mas_reciente() {
        let tmp = tempfile::tempdir().unwrap();
        let lanzar = tmp.path().join(".lanzar");
        std::fs::create_dir_all(&lanzar).unwrap();
        let escribir = |id: &str, datos: Value| {
            std::fs::write(lanzar.join(format!("{id}.delivery")), datos.to_string()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(15));
        };
        escribir(
            "a",
            serde_json::json!({"id": "a", "linea": "n", "pr": 9, "status": "delivered"}),
        );
        escribir(
            "b",
            serde_json::json!({"id": "b", "linea": "n", "pr": 4, "status": "closed"}),
        );
        escribir(
            "c",
            serde_json::json!({"id": "c", "linea": "n", "pr": 7, "status": "delivered"}),
        );
        escribir(
            "d",
            serde_json::json!({"id": "d", "linea": "otra", "pr": 1}),
        );
        escribir(
            "e",
            serde_json::json!({"id": "e", "linea": "n", "pr": true}),
        );
        assert_eq!(pr_de_linea(tmp.path(), "n"), Some(7), "closed no congela");
        assert_eq!(
            pr_abierta_de_linea(tmp.path(), "n"),
            Some(7),
            "el más reciente con pr entero"
        );
        assert_eq!(pr_de_linea(tmp.path(), "nada"), None);
        assert_eq!(pr_abierta_de_linea(tmp.path(), "nada"), None);
    }

    #[test]
    fn registro_vivo_falla_cerrado_sin_registro_legible() {
        let tmp = tempfile::tempdir().unwrap();
        let lineas = tmp.path().join(".lineas");
        std::fs::create_dir_all(&lineas).unwrap();
        let proyecto = tmp.path().to_str().unwrap();
        let datos = serde_json::json!({"linea": "n", "branch": "pm/n", "project": proyecto});
        std::fs::write(lineas.join("n.json"), datos.to_string()).unwrap();
        std::fs::write(lineas.join("roto.json"), "{").unwrap();
        let viva = GitFijo {
            head: Some("h"),
            main: Some("m"),
            fusionada: false,
        };
        let fusionada = GitFijo {
            head: Some("h"),
            main: Some("m"),
            fusionada: true,
        };
        assert!(registro_vivo(tmp.path(), "n", &viva));
        assert!(!registro_vivo(tmp.path(), "n", &fusionada));
        for nombre in ["roto", "nada", "../x"] {
            assert!(!registro_vivo(tmp.path(), nombre, &viva), "{nombre}");
        }
    }

    #[test]
    fn git_refs_resuelve_como_rev_parse_con_un_proceso_por_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().to_str().unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(repo)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                ok.status.success(),
                "{}",
                String::from_utf8_lossy(&ok.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "0"]);
        git(&["branch", "pm/l"]);
        git(&["tag", "-a", "v1", "-m", "t"]);
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(&["commit", "-q", "--allow-empty", "-m", "1"]);
        let cache = GitRefsLinea::default();
        for rev in [
            "pm/l",
            "main",
            "v1",
            "origin/main",
            "refs/heads/pm/l",
            "nada",
            "HEAD",
            "HEAD~1",
        ] {
            assert_eq!(
                cache.revision(repo, rev),
                GitCliLinea.revision(repo, rev),
                "{rev}"
            );
        }
        assert_eq!(cache.principal(repo), GitCliLinea.principal(repo));
        let sha = GitCliLinea.revision(repo, "pm/l").unwrap();
        assert_eq!(cache.revision(repo, &sha), Some(sha.clone()));
        let main = cache.revision(repo, "main").unwrap();
        assert!(cache.ancestro(repo, &sha, &main));
        assert!(!cache.ancestro(repo, &main, &sha));
        assert_eq!(cache.refs.borrow().len(), 1);
    }
}
