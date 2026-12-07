//! Entorno y reloj como traits inyectables: nada de `std::env` ni reloj real
//! fuera de este modulo. Un solo doble comun en [`testkit`].

use crate::evento::Instante;

/// Reloj monotono del motor: descuenta el reposo, lo pone quien lo inyecta.
pub trait Reloj {
    /// Momento actual en RFC 3339.
    fn ahora(&self) -> Instante;
}

/// Entorno (variables, casa, sesion): se inyecta, no se hereda.
pub trait Entorno {
    /// Una variable del entorno del lanzador.
    fn var(&self, nombre: &str) -> Option<String>;
}

/// Entorno real del proceso. El unico punto con `std::env` del workspace.
pub struct Sistema;

impl Entorno for Sistema {
    fn var(&self, nombre: &str) -> Option<String> {
        std::env::var(nombre).ok()
    }
}

impl Reloj for Sistema {
    fn ahora(&self) -> Instante {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // Dias a fecha civil (algoritmo de Hinnant): sin reloj externo.
        let dias = (secs / 86_400) as i64 + 719_468;
        let era = dias.div_euclid(146_097);
        let dia_era = dias.rem_euclid(146_097);
        let anyo_era = (dia_era - dia_era / 1_460 + dia_era / 36_524 - dia_era / 146_096) / 365;
        let dia_anyo = dia_era - (365 * anyo_era + anyo_era / 4 - anyo_era / 100);
        let mes_p = (5 * dia_anyo + 2) / 153;
        let dia = (dia_anyo - (153 * mes_p + 2) / 5 + 1) as u32;
        let mes = if mes_p < 10 { mes_p + 3 } else { mes_p - 9 } as u32;
        let anyo = (era * 400 + anyo_era + i64::from(mes <= 2)) as u32;
        let resto = (secs % 86_400) as u32;
        // Válido por construcción (ASCII de 20 caracteres con `T`): la reserva
        // solo existe porque el reloj no puede fallar (M-79, sin `expect`).
        Instante::nuevo(format!(
            "{anyo:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}Z",
            resto / 3_600,
            resto % 3_600 / 60,
            resto % 60,
        ))
        .unwrap_or_else(|_| Instante::epoca())
    }
}

/// A supervised child process: a live handle with an owner, never a bare pid.
///
/// The engine spawns every dev session as a child in its own process group;
/// dropping or stopping it kills the whole group. Pid files on disk only
/// serve to adopt sessions on restart (see `relay-engine::adoptar`).
/// Unit tests use [`testkit::FalsoProceso`]: a scheduled fake `sleep` with
/// no process behind it, driven by the fake clock.
pub trait Proceso {
    /// Operating-system pid, for pid-file adoption only.
    fn pid(&self) -> u32;
    /// Still running. A zombie counts as finished: the owner reaps it.
    fn viva(&self) -> bool;
    /// Kills the whole process group; a noop when already finished.
    fn matar(&mut self);
    /// Advances the liveness clock of the handle; the live child ignores it,
    /// the double moves its fake `sleep` forward. The engine tick calls it.
    fn fijar_ahora(&mut self, _ahora: f64) {}
}

/// Spawns supervised children. The live engine wires `tokio::process` here
/// (RUST-54/55); the quota and adoption already run on this trait.
pub trait Criador {
    /// The child handle this spawner owns.
    type Hijo: Proceso;
    /// Spawns `programa` as a supervised child of the engine.
    fn lanzar(&mut self, programa: &str, args: &[&str]) -> Result<Self::Hijo, String>;
}

/// The forge seam: every `gh` call of `registrar-pr`, `open_pr` and the
/// engine rule goes through here (RUST-62). Production shells out to the
/// `gh` CLI (`relay-git::GhCli`); tests use [`testkit::FalsoGitHub`].
/// No `std::env`, no `std::process` here: the seam only moves strings.
pub trait GitHub {
    /// `owner/name` of the `origin` remote of `repo`.
    fn repo_visto(&self, repo: &str) -> Result<String, String>;
    /// `owner/name` the forge itself reports (`gh repo view`).
    fn nombre_forja(&self, repo: &str) -> Result<String, String>;
    /// Raw body of `gh api <ruta>` on `repo`.
    fn api(&self, repo: &str, ruta: &str) -> Result<String, String>;
    /// Every page of a listing route as one JSON array of pages
    /// (`gh api --paginate --slurp <ruta>`). The default asks `api` for the
    /// same route, so a double stores the already-slurped body.
    fn api_paginada(&self, repo: &str, ruta: &str) -> Result<String, String> {
        self.api(repo, ruta)
    }
    /// Opens a PR (`base` <- `head`); returns its number.
    fn crear_pr(
        &mut self,
        repo: &str,
        base: &str,
        head: &str,
        titulo: &str,
        cuerpo: &str,
    ) -> Result<u64, String>;
    /// Closes a PR with a comment.
    fn cerrar_pr(&mut self, repo: &str, numero: u64, comentario: &str) -> Result<(), String>;
    /// Comments on a PR.
    fn comentar(&self, repo: &str, numero: u64, texto: &str) -> Result<(), String>;
}
/// The local-process seam of the preview (RUST-66): what `ps`, `lsof` and
/// `kill` answer, as strings. Production shells out
/// (`relay-request::preview_sistema::Lsof`); tests use
/// [`testkit::FalsosPuertos`]. No rule lives behind it.
pub trait Puertos {
    /// `ps -o lstart=` of `pid`; `None` when the pid is gone.
    fn inicio(&self, pid: u32) -> Result<Option<String>, String>;
    /// The resolved cwd paths `lsof` reports for `pid`.
    fn cwds(&self, pid: u32) -> Result<Vec<String>, String>;
    /// Pids listening on TCP `puerto`.
    fn escuchas(&self, puerto: u16) -> Result<Vec<u32>, String>;
    /// Listen names (`host:port`, as lsof prints them) of `pid` on `puerto`.
    fn direcciones(&self, pid: u32, puerto: u16) -> Result<Vec<String>, String>;
    /// Process group of `pid`; `None` when it is gone.
    fn grupo(&self, pid: u32) -> Option<u32>;
    /// SIGTERM to `pid`, or to its whole group; `Ok(false)` when it is gone.
    fn terminar(&mut self, pid: u32, grupo: bool) -> Result<bool, String>;
    /// Waits `segundos`; the double advances its own clock instead.
    fn esperar(&mut self, segundos: f64);
}

/// Doble comun para tests: vive en [`crate::testkit`]; esta ruta se conserva
/// para los usos existentes (`relay_core::entorno::testkit`).
pub use crate::testkit;
