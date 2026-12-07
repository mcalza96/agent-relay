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

/// `_linea_en_main is None ⇒ activa`: merged head retires the line.
///
/// A project that cannot be observed declares no retired branches: that is
/// doubt and fail-closes to active, like Python (and like missing git).
pub fn linea_activa<G: GitLinea + ?Sized>(
    proyecto: &str,
    rama: &str,
    base: Option<&str>,
    git: &G,
) -> bool {
    if proyecto.is_empty() || rama.is_empty() {
        return true;
    }
    if !Path::new(proyecto).is_dir() {
        return true;
    }
    let Some(head) = git.revision(proyecto, rama) else {
        return false;
    };
    if head.is_empty() {
        return false;
    }
    if let Some(b) = base {
        if !b.is_empty() && head == b {
            return true;
        }
    }
    let Some(main) = git.principal(proyecto) else {
        return true;
    };
    if main.is_empty() {
        return true;
    }
    !git.ancestro(proyecto, &head, &main)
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
}
