#![forbid(unsafe_code)]
//! Drainer decisions: fondo-only guard, backoff wait, skill reload.
//!
//! Ports `scripts/gate/drain.py`. Everything here is pure over caller-owned
//! values: the wait itself (threads) and the spawn stay with the caller, so
//! the Python bridge, the native CLI and the tests share the rules.

use std::collections::HashMap;
use std::path::Path;

/// The background job argv flag: only the fondo drains the queue.
pub const FONDO_ARGV: &str = "--fondo";
/// Old plist entry point.
pub const FONDO_SCRIPT: &str = "barrido.py";
/// Fixed entry name (ESTRUCTURA-ENTRADAS-RELAY).
pub const FONDO_RELAY: &str = "relay.py";
/// The command name is never translated.
pub const FONDO_COMANDO: &str = "barrido";
/// Message of the core guard.
pub const MENSAJE_SOLO_FONDO: &str = "[drenar] la cola la drena solo el fondo: el job de launchd \
    `relay.py barrido --fondo`. Un dev se encola y listo; no corre avanzar ni \
    drenar desde su sesión (sus gates hijos mueren al cerrarla).";
/// Wait floor: the drainer waits for an event, it never re-reads in a loop.
pub const PLAZO_MIN_S: f64 = 0.05;
/// Child mark: the suite only runs inside the row (SUITE-UNA-VEZ).
pub const TURNO_HIJO_ENV: &str = "GATE_COLA_TURNO_HIJO";
/// What the guard teaches when it rejects the manual suite.
pub const MENSAJE_SUITE_MANUAL: &str = "[suite-completa] la suite completa no se corre a mano: la corre solo el gate \
    al llamar a `entregar`/`registrar-pr`, una vez por arbol, en los eventos del gate (`eventos.db`).\n\
    Usa `-k` o módulos afectados; `-p` con patrón ancho cuenta como suite completa; diagnóstico con `gate_cola.encolar`. Sin variable para saltarse el candado.";

/// True only for the background job argv, never for harness variables.
///
/// Accepts the old plist (`barrido.py --fondo`) and the new one
/// (`relay.py barrido --fondo`).
#[must_use]
pub fn es_fondo(argv0: &str, resto: &[String]) -> bool {
    if !resto.iter().any(|a| a == FONDO_ARGV) {
        return false;
    }
    let base = argv0.rsplit('/').next().unwrap_or(argv0);
    if base == FONDO_SCRIPT {
        return true;
    }
    base == FONDO_RELAY && resto.first().is_some_and(|a| a == FONDO_COMANDO)
}

/// Core guard: `false` (with message) when the caller is not the fondo.
#[must_use]
pub fn rechazar(fondo: bool) -> bool {
    fondo
}

/// What the wait saw: a finished child, a changed queue, or the deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evento {
    /// A child finished.
    Hijo,
    /// A queue file changed.
    Cola,
    /// Nothing happened before the deadline.
    Plazo,
}

/// Backoff state of [`esperar_evento`]: deadline doubles per idle round.
#[derive(Debug, Clone)]
pub struct Espera {
    /// Current deadline in seconds.
    pub plazo: f64,
    /// Last signatures seen.
    pub firmas: HashMap<String, Firma>,
}

/// `(inodo, tamaño, mtime_ns)` per path, with `stat`: never opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Firma {
    /// Inode.
    pub inodo: u64,
    /// Size in bytes.
    pub tamano: u64,
    /// Mtime in nanoseconds.
    pub mtime_ns: i128,
}

/// Read the signatures of the queue files.
#[must_use]
pub fn firmas(rutas: &[&Path]) -> HashMap<String, Firma> {
    use std::os::unix::fs::MetadataExt;
    rutas
        .iter()
        .map(|ruta| {
            let firma = std::fs::metadata(ruta).ok().map(|st| Firma {
                inodo: st.ino(),
                tamano: st.len(),
                mtime_ns: i128::from(st.mtime()) * 1_000_000_000 + i128::from(st.mtime_nsec()),
            });
            (ruta.to_string_lossy().to_string(), firma)
        })
        .collect::<HashMap<String, Option<Firma>>>()
        .into_iter()
        .filter_map(|(k, v)| v.map(|f| (k, f)))
        .collect()
}

/// One wait round: the event plus the next deadline.
///
/// The deadline doubles per `Plazo` up to `tope_s` and returns to the
/// floor on `Hijo` or `Cola`. Mirrors `drain.esperar`.
#[must_use]
pub fn esperar_evento(
    espera: &mut Espera,
    hijo_listo: bool,
    vistas: HashMap<String, Firma>,
    tope_s: f64,
) -> Evento {
    let evento = if hijo_listo {
        Evento::Hijo
    } else if vistas != espera.firmas {
        Evento::Cola
    } else {
        Evento::Plazo
    };
    espera.firmas = vistas;
    espera.plazo = if evento == Evento::Plazo {
        (espera.plazo * 2.0).min(tope_s)
    } else {
        PLAZO_MIN_S
    };
    evento
}

/// New backoff state.
#[must_use]
pub fn espera_nueva() -> Espera {
    Espera {
        plazo: PLAZO_MIN_S,
        firmas: HashMap::new(),
    }
}

/// Clamp of the drainer quota: at least 1, invalid fails closed to 1.
#[must_use]
pub fn normaliza_concurrencia(valor: Option<i64>, defecto: i64) -> usize {
    valor.unwrap_or(defecto).max(1) as usize
}

/// Which skill the child runs with (GATE-HIJO-SKILL-AL-DIA).
///
/// `viejo` is the import-time photo, `actual` the installed HEAD, `ajeno`
/// whether the diff touches someone else's code.
#[must_use]
pub fn cabeza_hijo(viejo: Option<&str>, actual: Option<&str>, ajeno: bool) -> Option<String> {
    match (viejo, actual) {
        (None, actual) => actual.map(str::to_string),
        (Some(v), None) => Some(v.to_string()),
        (Some(v), Some(a)) if a == v => Some(v.to_string()),
        (Some(_), Some(a)) if ajeno => Some(a.to_string()),
        (Some(v), Some(_)) => Some(v.to_string()),
    }
}

/// Whether the old drainer yields: the skill changed in loaded code.
#[must_use]
pub fn debe_relevar(viejo: Option<&str>, actual: Option<&str>, ajeno: bool) -> bool {
    match (viejo, actual) {
        (Some(v), Some(a)) => v != a && !ajeno,
        _ => false,
    }
}

/// True when the invocation shows no bounded selection (fail-closed).
///
/// `inventario` holds the test file stems under the tests dir.
#[must_use]
pub fn es_suite_completa(argv: &[String], comando: &str, inventario: &[String]) -> bool {
    let resto: Vec<&str> = argv.iter().skip(1).map(String::as_str).collect();
    if resto.contains(&"-k")
        || !(resto
            .iter()
            .any(|a| ["discover", "unittest", "afectados", "pytest"].contains(a))
            || comando.contains("pytest"))
    {
        return false;
    }
    let anchos: Vec<&str> = resto
        .iter()
        .filter(|a| a.ends_with(".py") || a.contains("::") || (!a.contains('/') && a.contains('.')))
        .copied()
        .collect();
    let con_patron = resto.contains(&"discover")
        && resto
            .iter()
            .position(|a| *a == "-p")
            .is_some_and(|i| i + 1 < resto.len());
    if con_patron {
        let i = resto.iter().position(|a| *a == "-p").unwrap_or(0);
        let patron = resto.get(i + 1).copied().unwrap_or("");
        let n = inventario
            .iter()
            .filter(|f| coincidencia(patron, f))
            .count();
        return n * 2 >= inventario.len();
    }
    if anchos.is_empty() {
        return true;
    }
    anchos.len() * 2 >= inventario.len()
}

fn coincidencia(patron: &str, nombre: &str) -> bool {
    glob(patron.as_bytes(), nombre.as_bytes())
}

/// `*` and `?` over bytes, like the `fnmatch` uses of the suite guard.
fn glob(patron: &[u8], nombre: &[u8]) -> bool {
    let (mut px, mut nx, mut estrella, mut marca) = (0usize, 0usize, None, 0usize);
    while nx < nombre.len() {
        if px < patron.len() && (patron[px] == b'?' || patron[px] == nombre[nx]) {
            px += 1;
            nx += 1;
        } else if px < patron.len() && patron[px] == b'*' {
            estrella = Some(px);
            marca = nx;
            px += 1;
        } else if estrella.is_some() {
            px = estrella.unwrap_or(0) + 1;
            marca += 1;
            nx = marca;
        } else {
            return false;
        }
    }
    while px < patron.len() && patron[px] == b'*' {
        px += 1;
    }
    px == patron.len()
}

/// Claim the single turn: with a mark the child runs, else reject.
///
/// Returns `Some("heredado")` for the child, `None` for a bounded call,
/// `Some("rechazado")` for a manual full suite.
#[must_use]
pub fn reclamar_turno(
    argv: &[String],
    comando: &str,
    inventario: &[String],
    marca: bool,
) -> Option<&'static str> {
    if !es_suite_completa(argv, comando, inventario) {
        return None;
    }
    if marca {
        Some("heredado")
    } else {
        Some("rechazado")
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn fondo(argv0: &str, resto: &[&str]) -> bool {
        es_fondo(
            argv0,
            &resto.iter().map(ToString::to_string).collect::<Vec<_>>(),
        )
    }

    #[test]
    fn fondo_solo_con_flag_y_entrada_fija() {
        assert!(fondo("barrido.py", &["--fondo"]));
        assert!(fondo("relay.py", &["barrido", "--fondo"]));
        assert!(!fondo("relay.py", &["gate_cola", "drenar", "0"]));
        assert!(!fondo("relay.py", &["barrido"]));
        assert!(!fondo("pytest", &["--fondo"]));
    }

    #[test]
    fn rechazar_deja_pasar_solo_al_fondo() {
        assert!(rechazar(true));
        assert!(!rechazar(false));
    }

    #[test]
    fn espera_duplica_hasta_el_tope_y_vuelve_al_minimo() {
        let mut espera = espera_nueva();
        let vacias = HashMap::new();
        assert_eq!(
            esperar_evento(&mut espera, false, vacias.clone(), 0.2),
            Evento::Plazo
        );
        assert_eq!(espera.plazo, 0.1);
        assert_eq!(
            esperar_evento(&mut espera, false, vacias.clone(), 0.2),
            Evento::Plazo
        );
        assert_eq!(espera.plazo, 0.2);
        assert_eq!(
            esperar_evento(&mut espera, false, vacias.clone(), 0.2),
            Evento::Plazo
        );
        assert_eq!(espera.plazo, 0.2);
        assert_eq!(
            esperar_evento(&mut espera, true, vacias.clone(), 0.2),
            Evento::Hijo
        );
        assert_eq!(espera.plazo, PLAZO_MIN_S);
    }

    #[test]
    fn espera_detecta_cola_cambiada() {
        let mut espera = espera_nueva();
        let mut vistas = HashMap::new();
        vistas.insert(
            "c".to_string(),
            Firma {
                inodo: 1,
                tamano: 2,
                mtime_ns: 3,
            },
        );
        assert_eq!(
            esperar_evento(&mut espera, false, vistas, 1.0),
            Evento::Cola
        );
        assert_eq!(espera.plazo, PLAZO_MIN_S);
    }

    #[test]
    fn concurrencia_minimo_uno() {
        assert_eq!(normaliza_concurrencia(Some(3), 1), 3);
        assert_eq!(normaliza_concurrencia(Some(0), 5), 1);
        assert_eq!(normaliza_concurrencia(Some(-2), 5), 1);
        assert_eq!(normaliza_concurrencia(None, 2), 2);
    }

    #[test]
    fn cabeza_hijo_sigue_la_regla_del_relevo() {
        assert_eq!(
            cabeza_hijo(Some("a"), Some("a"), false).as_deref(),
            Some("a")
        );
        assert_eq!(
            cabeza_hijo(Some("a"), Some("b"), false).as_deref(),
            Some("a")
        );
        assert_eq!(
            cabeza_hijo(Some("a"), Some("b"), true).as_deref(),
            Some("b")
        );
        assert_eq!(cabeza_hijo(None, Some("b"), false).as_deref(), Some("b"));
        assert_eq!(cabeza_hijo(Some("a"), None, false).as_deref(), Some("a"));
        assert_eq!(cabeza_hijo(None, None, false), None);
    }

    #[test]
    fn relevo_solo_con_cambio_propio() {
        assert!(debe_relevar(Some("a"), Some("b"), false));
        assert!(!debe_relevar(Some("a"), Some("b"), true));
        assert!(!debe_relevar(Some("a"), Some("a"), false));
        assert!(!debe_relevar(None, Some("b"), false));
        assert!(!debe_relevar(Some("a"), None, false));
    }
}
