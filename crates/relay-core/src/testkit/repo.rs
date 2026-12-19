//! Repos git de los tests: una plantilla por binario y una copia barata por
//! test. Es la única forma de crear un repo de prueba: `primitivas_unicas`
//! falla si un test corre `git init` fuera de este archivo.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Error armando o copiando un repo de prueba.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorFixture(pub String);

impl std::fmt::Display for ErrorFixture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "fixture git: {}", self.0)
    }
}

impl std::error::Error for ErrorFixture {}

type Resultado<T> = Result<T, ErrorFixture>;

fn fallo(e: impl std::fmt::Display) -> ErrorFixture {
    ErrorFixture(e.to_string())
}

/// Una entrada del árbol de la plantilla: un directorio (también los vacíos,
/// que git necesita: `refs/heads`, `objects/pack`, ...) o un archivo.
enum Entrada {
    Dir(PathBuf),
    Archivo(PathBuf, Vec<u8>),
}

/// La plantilla ya armada, en memoria: se construye una vez y el directorio
/// temporal se borra. Solo quedan los bytes y el sha del commit inicial.
struct Plantilla {
    entradas: Vec<Entrada>,
    head: String,
}

static PLANTILLA: OnceLock<Result<Plantilla, String>> = OnceLock::new();
static CONSTRUCCIONES: AtomicUsize = AtomicUsize::new(0);

/// Cuántas veces se armó la plantilla en este proceso: nunca más de una.
#[doc(hidden)]
pub fn plantilla_construida_veces() -> usize {
    CONSTRUCCIONES.load(Ordering::SeqCst)
}

fn plantilla() -> Resultado<&'static Plantilla> {
    PLANTILLA
        .get_or_init(|| {
            CONSTRUCCIONES.fetch_add(1, Ordering::SeqCst);
            construir_plantilla().map_err(|e| e.0)
        })
        .as_ref()
        .map_err(|e| ErrorFixture(e.clone()))
}

/// Directorio temporal único bajo el temporal del sistema.
fn dir_unico(prefijo: &str) -> Resultado<PathBuf> {
    static SIGUIENTE: AtomicUsize = AtomicUsize::new(0);
    let n = SIGUIENTE.fetch_add(1, Ordering::Relaxed);
    let ruta = crate::fs::short_temp_dir().join(format!(
        "relay-testkit-repo-{prefijo}-{}-{n}",
        std::process::id()
    ));
    if ruta.exists() {
        std::fs::remove_dir_all(&ruta).map_err(fallo)?;
    }
    std::fs::create_dir_all(&ruta).map_err(fallo)?;
    // Canónico: git compara rutas y `/tmp` es un alias de `/private/tmp`.
    crate::fs::canonical(&ruta).map_err(fallo)
}

/// Guarda de un directorio temporal: lo borra al salir del alcance. La
/// comparten los fixtures de este módulo y el constructor del binario
/// (`testkit::bin`), que necesita un registro de máquina temporal por test.
pub(crate) struct Temporal(PathBuf);

impl Temporal {
    pub(crate) fn nuevo(prefijo: &str) -> Resultado<Self> {
        dir_unico(prefijo).map(Self)
    }

    pub(crate) fn ruta(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temporal {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Corre `git` en `dir` con el entorno hermético del workspace: el único
/// constructor de procesos git es `entorno_git`.
fn correr(dir: &Path, args: &[&str]) -> Resultado<String> {
    let salida = crate::entorno::entorno_git()
        .arg("-C")
        .arg(dir)
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@local")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@local")
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00+00:00")
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00+00:00")
        .output()
        .map_err(fallo)?;
    if !salida.status.success() {
        return Err(ErrorFixture(
            String::from_utf8_lossy(&salida.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

fn construir_plantilla() -> Resultado<Plantilla> {
    let temporal = Temporal::nuevo("plantilla")?;
    let base = temporal.ruta();
    let origin = base.join("origin.git");
    let app = base.join("app");
    std::fs::create_dir_all(&origin).map_err(fallo)?;
    std::fs::create_dir_all(&app).map_err(fallo)?;
    correr(&origin, &["init", "-q", "--bare", "-b", "main"])?;
    correr(&app, &["init", "-q", "-b", "main"])?;
    let remoto = crate::fs::url_git_local(&origin);
    for args in [
        &["config", "user.email", "t@example.test"][..],
        &["config", "user.name", "T"],
        &["config", "commit.gpgsign", "false"],
        &["config", "core.hooksPath", "/dev/null"],
        &["remote", "add", "origin", &remoto],
        &["commit", "-q", "--allow-empty", "-m", "base"],
        &["push", "-q", "origin", "main"],
    ] {
        correr(&app, args)?;
    }
    let head = correr(&app, &["rev-parse", "HEAD"])?;
    let entradas = leer_arbol(base)?;
    Ok(Plantilla { entradas, head })
}

fn leer_arbol(raiz: &Path) -> Resultado<Vec<Entrada>> {
    fn recorrer(dir: &Path, raiz: &Path, out: &mut Vec<Entrada>) -> Resultado<()> {
        let mut entradas: Vec<_> = std::fs::read_dir(dir)
            .map_err(fallo)?
            .filter_map(|e| e.ok())
            .collect();
        entradas.sort_by_key(|e| e.file_name());
        for entrada in entradas {
            let ruta = entrada.path();
            let rel = ruta.strip_prefix(raiz).map_err(fallo)?.to_path_buf();
            let meta = entrada.metadata().map_err(fallo)?;
            if meta.is_dir() {
                out.push(Entrada::Dir(rel));
                recorrer(&ruta, raiz, out)?;
            } else if meta.is_file() {
                out.push(Entrada::Archivo(rel, std::fs::read(&ruta).map_err(fallo)?));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    recorrer(raiz, raiz, &mut out)?;
    Ok(out)
}

fn escribir_arbol(entradas: &[Entrada], destino: &Path) -> Resultado<()> {
    for entrada in entradas {
        match entrada {
            Entrada::Dir(rel) => std::fs::create_dir_all(destino.join(rel)).map_err(fallo)?,
            Entrada::Archivo(rel, bytes) => {
                let ruta = destino.join(rel);
                if let Some(padre) = ruta.parent() {
                    std::fs::create_dir_all(padre).map_err(fallo)?;
                }
                std::fs::write(&ruta, bytes).map_err(fallo)?;
            }
        }
    }
    Ok(())
}

/// Constructor de la copia por test: archivos iniciales, `proyecto.toml`,
/// ramas extra y commits extra, en ese orden.
#[derive(Default, Clone)]
pub struct Constructor {
    archivos: Vec<(String, String)>,
    config: Option<String>,
    ramas: Vec<String>,
    commits: Vec<String>,
}

impl Constructor {
    #[must_use]
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// Archivo inicial, relativo a la raíz del checkout.
    #[must_use]
    pub fn archivo(mut self, ruta: impl Into<String>, contenido: impl Into<String>) -> Self {
        self.archivos.push((ruta.into(), contenido.into()));
        self
    }

    /// Varios archivos iniciales.
    #[must_use]
    pub fn archivos(mut self, archivos: &[(&str, &str)]) -> Self {
        for (ruta, contenido) in archivos {
            self = self.archivo(*ruta, *contenido);
        }
        self
    }

    /// `.agent-relay/proyecto.toml` del proyecto de prueba.
    #[must_use]
    pub fn config(mut self, texto: impl Into<String>) -> Self {
        self.config = Some(texto.into());
        self
    }

    /// Rama extra (local y empujada a `origin`) en el head del momento.
    #[must_use]
    pub fn rama(mut self, nombre: impl Into<String>) -> Self {
        self.ramas.push(nombre.into());
        self
    }

    /// Un commit más (admite árbol vacío) con ese mensaje.
    #[must_use]
    pub fn commit(mut self, mensaje: impl Into<String>) -> Self {
        self.commits.push(mensaje.into());
        self
    }

    /// Materializa una copia propia y barata en un directorio nuevo.
    pub fn construir(self) -> Resultado<Repo> {
        let plantilla = plantilla()?;
        let base = dir_unico("test")?;
        escribir_arbol(&plantilla.entradas, &base)?;
        let app = base.join("app");
        let origin = base.join("origin.git");
        correr(
            &app,
            &[
                "remote",
                "set-url",
                "origin",
                &crate::fs::url_git_local(&origin),
            ],
        )?;
        let mut repo = Repo {
            base,
            app,
            origin,
            head: plantilla.head.clone(),
        };
        if let Some(config) = &self.config {
            repo.escribir(".agent-relay/proyecto.toml", config)?;
        }
        for (ruta, contenido) in &self.archivos {
            repo.escribir(ruta, contenido)?;
        }
        if self.config.is_some() || !self.archivos.is_empty() {
            let head = repo.cometer("inicial")?;
            correr(&repo.app, &["push", "-q", "origin", "main"])?;
            repo.head = head;
        }
        for rama in &self.ramas {
            repo.rama(rama)?;
        }
        for mensaje in &self.commits {
            let head = repo.cometer(mensaje)?;
            correr(&repo.app, &["push", "-q", "origin", "main"])?;
            repo.head = head;
        }
        Ok(repo)
    }
}

/// Un repo de prueba: `origin` bare y el checkout `app` con `main`,
/// materializados desde la plantilla del proceso en un directorio propio.
///
/// Se borra al soltarlo; el test lo mantiene vivo mientras usa sus rutas.
pub struct Repo {
    base: PathBuf,
    app: PathBuf,
    origin: PathBuf,
    head: String,
}

impl Repo {
    /// Copia la plantilla con el commit inicial: `main` empujada a `origin`.
    pub fn nuevo() -> Resultado<Self> {
        Constructor::nuevo().construir()
    }

    /// Copia la plantilla y aplica el [`Constructor`] (archivos iniciales,
    /// config, ramas extra, un commit más).
    pub fn con(constructor: Constructor) -> Resultado<Self> {
        constructor.construir()
    }

    /// Raíz de la copia (ahí viven `app` y `origin.git`); el equivalente al
    /// `TempDir` que los tests ya tenían.
    pub fn base(&self) -> &Path {
        &self.base
    }

    /// Igual que [`base`](Self::base), con el nombre que usan los `TempDir`.
    pub fn path(&self) -> &Path {
        &self.base
    }

    /// Checkout de la aplicación, en `main`.
    pub fn app(&self) -> &Path {
        &self.app
    }

    /// Remoto bare al que apunta `origin`.
    pub fn origin(&self) -> &Path {
        &self.origin
    }

    /// Sha del head de `main` en el checkout.
    pub fn head(&self) -> &str {
        &self.head
    }

    /// Corre `git` en el checkout (las operaciones que no crean el repo).
    pub fn git(&self, args: &[&str]) -> Resultado<String> {
        correr(&self.app, args)
    }

    /// Escribe `ruta` (crea padres) dentro del checkout.
    pub fn escribir(&self, ruta: &str, contenido: &str) -> Resultado<()> {
        let destino = self.app.join(ruta);
        if let Some(padre) = destino.parent() {
            std::fs::create_dir_all(padre).map_err(fallo)?;
        }
        std::fs::write(destino, contenido).map_err(fallo)
    }

    /// Agrega todo y commitea (`--allow-empty`); actualiza [`head`](Self::head).
    pub fn cometer(&mut self, mensaje: &str) -> Resultado<String> {
        correr(&self.app, &["add", "-A"])?;
        correr(&self.app, &["commit", "-q", "--allow-empty", "-m", mensaje])?;
        self.head = correr(&self.app, &["rev-parse", "HEAD"])?;
        Ok(self.head.clone())
    }

    /// Crea `nombre` en el head actual y la empuja a `origin`.
    pub fn rama(&mut self, nombre: &str) -> Resultado<()> {
        correr(&self.app, &["branch", nombre])?;
        correr(&self.app, &["push", "-q", "origin", nombre]).map(|_| ())
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// `git init` en un directorio existente, para el fixture suelto que solo
/// necesita un árbol git (nunca un remoto): prefiere [`Repo`].
pub fn iniciar(dir: &Path) -> Resultado<()> {
    correr(dir, &["init", "-q", "-b", "main"]).map(|_| ())
}

/// Fixture repos de bajo nivel: `git` real en un directorio del llamador.
///
/// El doble de git sancionado del workspace (RUST-42): el criterio 2 corre la
/// cola de merge sobre estos repos. Prefiere [`Repo`], que arma la plantilla
/// una vez por binario.
pub mod git {
    use super::ErrorFixture;
    use std::path::{Path, PathBuf};

    /// Corre `git` en `dir` con el entorno hermético del workspace y devuelve
    /// su stdout recortado; panickea si el comando falla, como los helpers de
    /// los tests. Es el comando suelto sancionado (RUST-42): los helpers
    /// locales se reemplazan por este. Para crear un repo, [`super::Repo`].
    pub fn correr(dir: &Path, args: &[&str]) -> String {
        match super::correr(dir, args) {
            Ok(salida) => salida,
            Err(e) => panic!("git {args:?}: {e}"),
        }
    }

    /// Nombre con que los tests de main importan el comando suelto.
    pub use self::correr as run;

    /// Como [`correr`], con la fecha del commit en el ahora: para fixtures
    /// que miden una ventana de tiempo (p. ej. `relay control`). Se mantiene
    /// aparte de [`correr`] a propósito: `correr` fija la fecha para que los
    /// tests sean deterministas, y esto es la excepción explícita.
    pub fn correr_ahora(dir: &Path, args: &[&str]) -> String {
        let salida = crate::entorno::entorno_git()
            .arg("-C")
            .arg(dir)
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@local")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@local")
            .env_remove("GIT_AUTHOR_DATE")
            .env_remove("GIT_COMMITTER_DATE")
            .output();
        let salida = match salida {
            Ok(s) => s,
            Err(e) => panic!("git {args:?}: {e}"),
        };
        if !salida.status.success() {
            panic!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&salida.stderr).trim()
            );
        }
        String::from_utf8_lossy(&salida.stdout).trim().to_string()
    }

    /// `git init -b main` más un archivo commiteado; devuelve el sha del head.
    pub fn init(repo: &Path, archivo: &str, contenido: &str) -> Result<String, ErrorFixture> {
        std::fs::create_dir_all(repo).map_err(|e| ErrorFixture(e.to_string()))?;
        super::correr(repo, &["init", "-q", "-b", "main"])?;
        escribir(repo, archivo, contenido)?;
        super::correr(repo, &["add", "-A"])?;
        super::correr(repo, &["commit", "-qm", "base"])?;
        super::correr(repo, &["rev-parse", "HEAD"])
    }

    /// Sobrescribe `archivo`, commitea; devuelve el sha nuevo.
    pub fn cometer(
        repo: &Path,
        archivo: &str,
        contenido: &str,
        mensaje: &str,
    ) -> Result<String, ErrorFixture> {
        escribir(repo, archivo, contenido)?;
        super::correr(repo, &["add", "-A"])?;
        super::correr(repo, &["commit", "-qm", mensaje])?;
        super::correr(repo, &["rev-parse", "HEAD"])
    }

    /// Crea y cambia a `rama` desde HEAD.
    pub fn rama(repo: &Path, rama: &str) -> Result<(), ErrorFixture> {
        super::correr(repo, &["checkout", "-qb", rama]).map(|_| ())
    }

    /// Cambia a una rama o ref existente.
    pub fn ir(repo: &Path, destino: &str) -> Result<(), ErrorFixture> {
        super::correr(repo, &["checkout", "-q", destino]).map(|_| ())
    }

    /// Hash del árbol de `rev`.
    pub fn arbol(repo: &Path, rev: &str) -> Result<String, ErrorFixture> {
        super::correr(repo, &["rev-parse", &format!("{rev}^{{tree}}")])
            .map(|s| s.lines().next().unwrap_or("").to_string())
    }

    /// Sha del commit de `rev`.
    pub fn commit(repo: &Path, rev: &str) -> Result<String, ErrorFixture> {
        super::correr(repo, &["rev-parse", rev]).map(|s| s.lines().next().unwrap_or("").to_string())
    }

    /// Remoto bare con `main` empujada, más un clon; devuelve `(bare, clon)`.
    pub fn con_remoto(base: &Path, nombre: &str) -> Result<(PathBuf, PathBuf), ErrorFixture> {
        let bare = base.join(format!("{nombre}-origin"));
        let clon = base.join(format!("{nombre}-clone"));
        std::fs::create_dir_all(&bare).map_err(|e| ErrorFixture(e.to_string()))?;
        super::correr(&bare, &["init", "-q", "--bare", "-b", "main"])?;
        let semilla = base.join(format!("{nombre}-semilla"));
        let main = init(&semilla, "f.txt", "base\n")?;
        super::correr(
            &semilla,
            &["remote", "add", "origin", &crate::fs::url_git_local(&bare)],
        )?;
        super::correr(&semilla, &["push", "-q", "origin", "main"])?;
        let _ = main;
        super::correr(
            base,
            &[
                "clone",
                "-q",
                &crate::fs::url_git_local(&bare),
                &crate::fs::ruta_externa(&clon),
            ],
        )?;
        Ok((bare, clon))
    }

    fn escribir(repo: &Path, archivo: &str, contenido: &str) -> Result<(), ErrorFixture> {
        let ruta = repo.join(archivo);
        if let Some(padre) = ruta.parent() {
            std::fs::create_dir_all(padre).map_err(|e| ErrorFixture(e.to_string()))?;
        }
        std::fs::write(ruta, contenido).map_err(|e| ErrorFixture(e.to_string()))
    }
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::{plantilla_construida_veces, Constructor, Repo};

    #[test]
    fn dos_repos_son_independientes() {
        let a = Repo::nuevo().unwrap();
        let b = Repo::nuevo().unwrap();
        std::fs::write(a.app().join("solo-a.txt"), "a").unwrap();
        assert!(a.app().join("solo-a.txt").exists());
        assert!(
            !b.app().join("solo-a.txt").exists(),
            "cada test recibe su copia"
        );
    }

    #[test]
    fn la_plantilla_se_arma_una_vez_por_binario() {
        let _a = Repo::nuevo().unwrap();
        let _b = Repo::nuevo().unwrap();
        assert_eq!(
            plantilla_construida_veces(),
            1,
            "la plantilla se arma una sola vez por proceso"
        );
    }

    #[test]
    fn el_constructor_escribe_config_archivos_rama_y_commit() {
        let repo = Repo::con(
            Constructor::nuevo()
                .config("gate = \"true\"\n")
                .archivo("a.txt", "a")
                .rama("extra")
                .commit("mas"),
        )
        .unwrap();
        assert!(repo.app().join(".agent-relay/proyecto.toml").is_file());
        assert_eq!(
            std::fs::read_to_string(repo.app().join("a.txt")).unwrap(),
            "a"
        );
        assert!(repo.git(&["rev-parse", "--verify", "extra"]).is_ok());
        assert!(repo.git(&["rev-parse", "--verify", "origin/main"]).is_ok());
        let head = repo.git(&["rev-parse", "HEAD"]).unwrap();
        assert_eq!(head, repo.head());
        assert!(repo.git(&["log", "--format=%s"]).unwrap().contains("mas"));
    }

    #[test]
    fn el_repo_se_borra_al_soltarlo() {
        let ruta = {
            let repo = Repo::nuevo().unwrap();
            repo.base().to_path_buf()
        };
        assert!(!ruta.exists(), "la copia no queda en el temporal");
    }
}
