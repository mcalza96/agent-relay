#![forbid(unsafe_code)]
//! Doble de la forja para tests: `FalsoGitHub` (RUST-62).

/// Scripted forge double (RUST-62): `respuestas` keys are the `gh`
/// invocation after the repo (`"api repos/o/a/pulls/7"`, `"pr view 7"`,
/// `"pr create --base main …"`); unknown calls fail closed, like a
/// broken network. Mirrors the receipts the RETRY-* seeds replay.
#[derive(Default)]
pub struct FalsoGitHub {
    /// Command text to stdout (or `Err` text on failure).
    pub respuestas: std::collections::HashMap<String, Result<String, String>>,
    /// Closed PRs, in order (the `cerrar_pr` calls the test asserts).
    pub cerradas: Vec<u64>,
    /// `(number, comment)` of every `cerrar_pr` call, in order.
    pub comentarios: Vec<(u64, String)>,
    /// Created PRs, in order (`base`, `head`).
    pub creadas: Vec<(String, String)>,
    /// Next number handed out by `crear_pr` when unscripted.
    pub proxima: u64,
}

impl FalsoGitHub {
    /// A scripted answer.
    pub fn con(mut self, args: &str, salida: Result<&str, &str>) -> Self {
        self.respuestas.insert(
            args.to_string(),
            salida.map(str::to_string).map_err(str::to_string),
        );
        self
    }

    fn buscar(&self, clave: &str) -> Result<String, String> {
        match self.respuestas.get(clave) {
            Some(Ok(salida)) => Ok(salida.clone()),
            Some(Err(detalle)) => Err(detalle.clone()),
            None => Err(format!("sin respuesta del doble: {clave}")),
        }
    }
}

impl crate::entorno::GitHub for FalsoGitHub {
    fn repo_visto(&self, _repo: &str) -> Result<String, String> {
        self.buscar("repo visto")
    }

    fn nombre_forja(&self, _repo: &str) -> Result<String, String> {
        self.buscar("repo view")
    }

    fn api(&self, _repo: &str, ruta: &str) -> Result<String, String> {
        self.buscar(&format!("api {ruta}"))
    }

    fn pr_view(&self, _repo: &str, number: u64) -> Result<String, String> {
        self.buscar(&format!("pr view {number}"))
    }

    fn crear_pr(
        &mut self,
        _repo: &str,
        base: &str,
        head: &str,
        _titulo: &str,
        _cuerpo: &str,
    ) -> Result<u64, String> {
        let clave = format!("pr create --base {base} --head {head}");
        if let Some(respuesta) = self.respuestas.get(&clave) {
            return match respuesta {
                Ok(salida) => salida
                    .trim()
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .parse::<u64>()
                    .map_err(|_| format!("numero de PR ilegible: {salida}")),
                Err(detalle) => Err(detalle.clone()),
            };
        }
        self.creadas.push((base.to_string(), head.to_string()));
        let numero = self.proxima;
        self.proxima += 1;
        Ok(numero)
    }

    fn cerrar_pr(&mut self, _repo: &str, numero: u64, comentario: &str) -> Result<(), String> {
        let clave = format!("pr close {numero}");
        if let Some(respuesta) = self.respuestas.get(&clave) {
            return match respuesta {
                Ok(_) => {
                    self.comentarios.push((numero, comentario.to_string()));
                    Ok(())
                }
                Err(detalle) => Err(detalle.clone()),
            };
        }
        self.cerradas.push(numero);
        self.comentarios.push((numero, comentario.to_string()));
        Ok(())
    }

    fn comentar(&self, _repo: &str, numero: u64, _texto: &str) -> Result<(), String> {
        let clave = format!("pr comment {numero}");
        if self.respuestas.contains_key(&clave) {
            return self.buscar(&clave).map(|_| ());
        }
        Ok(())
    }
}
