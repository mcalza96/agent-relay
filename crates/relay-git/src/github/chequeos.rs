//! The one decision a merge row waits on (MERGE-ESPERA-CI): the required
//! forge checks of its exact head, read through the GitHub port
//! ([`relay_core::GitHub::api`]). Green, inherited red and an expired wait
//! let the row continue; a running or absent check waits; a red check
//! returns the PR like a merge red; a forge that does not answer waits
//! until the same expiry and then lets the row continue, annotated. The
//! single path and the batch admission share this function, so a row is
//! never read twice with two meanings.
#![forbid(unsafe_code)]

use relay_core::GitHub;
use serde_json::Value;

/// What a merge row must do about the required forge checks of its head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionCi {
    /// No check is required: nothing was read and nothing changes.
    SinClave,
    /// Every required check is green on the head.
    Verde,
    /// A required check is running or has not appeared yet, inside the wait.
    Esperando {
        /// The first required check not yet green.
        chequeo: String,
    },
    /// A required check finished red on the head and not on `main`.
    Rojo {
        /// The red required check.
        chequeo: String,
        /// The forge page of that run.
        url: String,
    },
    /// The same check finished red on the last `main` run too: inherited.
    Heredado {
        /// The inherited red check.
        chequeo: String,
        /// The forge page of the head run.
        url: String,
    },
    /// The wait expired with a check still running or absent.
    Vencido {
        /// The first required check not yet green.
        chequeo: String,
    },
    /// The forge did not answer, inside the wait.
    ForjaSinRespuesta {
        /// The first required check (the wait is counted for it).
        chequeo: String,
    },
    /// The wait expired with the forge still not answering.
    ForjaSinRespuestaVencida {
        /// The first required check.
        chequeo: String,
    },
}

impl DecisionCi {
    /// Whether the merge may spend its gate now.
    #[must_use]
    pub fn sigue(&self) -> bool {
        matches!(
            self,
            Self::SinClave
                | Self::Verde
                | Self::Heredado { .. }
                | Self::Vencido { .. }
                | Self::ForjaSinRespuestaVencida { .. }
        )
    }

    /// The row-register line of the decision: the red detail, the waiting
    /// motive or the annotation of a row that continued anyway. `None`
    /// when the decision leaves nothing to record.
    #[must_use]
    pub fn motivo(&self) -> Option<String> {
        Some(match self {
            Self::SinClave | Self::Verde => return None,
            Self::Esperando { chequeo } => {
                format!("espera el chequeo de CI `{chequeo}`")
            }
            Self::Rojo { chequeo, url } => format!("chequeo de CI en rojo: {chequeo} {url}")
                .trim()
                .to_string(),
            Self::Heredado { chequeo, url } => {
                format!("rojo heredado de main en `{chequeo}` ({url}): se integra igual")
            }
            Self::Vencido { chequeo } => {
                format!("espera de CI vencida en `{chequeo}`: se integra igual")
            }
            Self::ForjaSinRespuesta { chequeo } => {
                format!("la forja no responde; espera el chequeo de CI `{chequeo}`")
            }
            Self::ForjaSinRespuestaVencida { chequeo } => {
                format!(
                    "la forja no respondió en el plazo de espera de CI (`{chequeo}`): \
                     se integra igual"
                )
            }
        })
    }

    /// The required check the row waits on, when it waits on one.
    #[must_use]
    pub fn chequeo_en_espera(&self) -> Option<&str> {
        match self {
            Self::Esperando { chequeo }
            | Self::Vencido { chequeo }
            | Self::ForjaSinRespuesta { chequeo }
            | Self::ForjaSinRespuestaVencida { chequeo } => Some(chequeo),
            Self::SinClave | Self::Verde | Self::Rojo { .. } | Self::Heredado { .. } => None,
        }
    }
}

/// One check run as the forge reports it (`commits/<sha>/check-runs`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Corrida {
    nombre: String,
    estado: String,
    conclusion: Option<String>,
    url: String,
    inicio: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Veredicto {
    Verde,
    Rojo,
    Corriendo,
}

impl Corrida {
    fn veredicto(&self) -> Veredicto {
        if self.estado != "completed" {
            return Veredicto::Corriendo;
        }
        match self.conclusion.as_deref() {
            Some("success" | "skipped" | "neutral") => Veredicto::Verde,
            _ => Veredicto::Rojo,
        }
    }
}

/// The check runs of `sha` as the forge reports them; a read failure or an
/// odd body is `Err` (the caller counts it as the forge not answering).
fn corridas(
    forge: &dyn GitHub,
    repo: &str,
    nombre: &str,
    sha: &str,
) -> Result<Vec<Corrida>, String> {
    let crudo = forge.api(
        repo,
        &format!("repos/{nombre}/commits/{sha}/check-runs?per_page=100"),
    )?;
    let cuerpo: Value =
        serde_json::from_str(&crudo).map_err(|e| format!("respuesta de chequeos inválida: {e}"))?;
    let lista = cuerpo
        .get("check_runs")
        .and_then(Value::as_array)
        .ok_or_else(|| "respuesta de chequeos sin check_runs".to_string())?;
    Ok(lista
        .iter()
        .filter_map(|c| {
            Some(Corrida {
                nombre: c.get("name")?.as_str()?.to_string(),
                estado: c.get("status")?.as_str().unwrap_or("").to_string(),
                conclusion: c
                    .get("conclusion")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                url: c
                    .get("html_url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                inicio: c
                    .get("started_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect())
}

/// The latest run of `nombre` (by `started_at`; a later entry wins a tie).
fn ultima<'a>(corridas: &'a [Corrida], nombre: &str) -> Option<&'a Corrida> {
    corridas
        .iter()
        .filter(|c| c.nombre == nombre)
        .max_by(|a, b| a.inicio.cmp(&b.inicio))
}

/// First-parent commits of `main` the inherited-red probe may walk: the
/// tip keeps running its checks for a while after each merge, so the
/// last *finished* run usually sits a few commits back; the cap keeps
/// the probe a short walk.
const MAX_PASOS_HEREDADO: usize = 10;

/// First parent of `sha` as the forge reports it (`commits/<sha>`); any
/// read failure or odd body is `None` (the walk stops there).
fn primer_padre(forge: &dyn GitHub, repo: &str, nombre: &str, sha: &str) -> Option<String> {
    let crudo = forge
        .api(repo, &format!("repos/{nombre}/commits/{sha}"))
        .ok()?;
    let cuerpo: Value = serde_json::from_str(&crudo).ok()?;
    cuerpo
        .get("parents")?
        .as_array()?
        .first()?
        .get("sha")?
        .as_str()
        .map(str::to_string)
}

/// Whether `chequeo` finished red on the last finished `main` run:
/// walking first-parents from the tip `base` (at most
/// [`MAX_PASOS_HEREDADO`] commits), the first commit whose run of the
/// check has completed decides — red there is inherited, green there
/// (or no completed run in the walk) is the row's own red.
fn heredado_de_main(
    forge: &dyn GitHub,
    repo: &str,
    nombre: &str,
    base: &str,
    head: &str,
    chequeo: &str,
) -> bool {
    let mut sha = base.to_string();
    for _ in 0..MAX_PASOS_HEREDADO {
        if sha == head {
            return false;
        }
        match corridas(forge, repo, nombre, &sha) {
            Ok(del_sha) => {
                if let Some(m) = ultima(&del_sha, chequeo) {
                    match m.veredicto() {
                        Veredicto::Rojo => return true,
                        Veredicto::Verde => return false,
                        Veredicto::Corriendo => {}
                    }
                }
            }
            Err(_) => return false,
        }
        match primer_padre(forge, repo, nombre, &sha) {
            Some(padre) if padre != sha => sha = padre,
            _ => break,
        }
    }
    false
}

/// Whether the wait already expired at `ahora` (`desde` is its first stamp).
fn vencio(desde: Option<f64>, espera_min: u64, ahora: f64) -> bool {
    desde.is_some_and(|d| ahora - d >= espera_min.max(1) as f64 * 60.0)
}

/// One head to decide over: the required checks, the `main` tip sha the
/// inherited-red walk starts from, and the wait bounds (`desde` is the
/// first waiting stamp, `ahora` the current time, epoch seconds).
pub struct Consulta<'a> {
    pub head: &'a str,
    pub base: &'a str,
    pub checks: &'a [String],
    pub espera_min: u64,
    pub desde: Option<f64>,
    pub ahora: f64,
}

/// Decide over the required checks of the exact head. With no check
/// required the forge is not consulted at all.
#[must_use]
pub fn decision(forge: &dyn GitHub, repo: &str, q: &Consulta) -> DecisionCi {
    let (head, base, checks, espera_min, desde, ahora) =
        (q.head, q.base, q.checks, q.espera_min, q.desde, q.ahora);
    let Some(primero) = checks.first() else {
        return DecisionCi::SinClave;
    };
    let sin_respuesta = |chequeo: &str| {
        if vencio(desde, espera_min, ahora) {
            DecisionCi::ForjaSinRespuestaVencida {
                chequeo: chequeo.to_string(),
            }
        } else {
            DecisionCi::ForjaSinRespuesta {
                chequeo: chequeo.to_string(),
            }
        }
    };
    let nombre = match forge.nombre_forja(repo) {
        Ok(n) if !n.trim().is_empty() => n.trim().to_string(),
        _ => return sin_respuesta(primero),
    };
    let del_head = match corridas(forge, repo, &nombre, head) {
        Ok(c) => c,
        Err(_) => return sin_respuesta(primero),
    };
    // Every declared check is judged before answering, by priority and
    // never by declaration order: an own red outranks a wait, a wait
    // outranks an inherited red or an expired wait, and only an
    // all-green head is green. A `sigue()` verdict on one check must
    // never hide a blocking verdict on another.
    let mut veredictos: Vec<DecisionCi> = Vec::with_capacity(checks.len());
    for chequeo in checks {
        let veredicto = match ultima(&del_head, chequeo) {
            None => esperando(chequeo, desde, espera_min, ahora),
            Some(c) if c.veredicto() == Veredicto::Corriendo => {
                esperando(chequeo, desde, espera_min, ahora)
            }
            Some(c) if c.veredicto() == Veredicto::Verde => continue,
            Some(c) => {
                // Red on the head: inherited only when the same check also
                // finished red on the last finished `main` run (the tip
                // may still be running after a merge; see
                // `heredado_de_main`).
                if !base.is_empty()
                    && base != head
                    && heredado_de_main(forge, repo, &nombre, base, head, chequeo)
                {
                    DecisionCi::Heredado {
                        chequeo: chequeo.clone(),
                        url: c.url.clone(),
                    }
                } else {
                    DecisionCi::Rojo {
                        chequeo: chequeo.clone(),
                        url: c.url.clone(),
                    }
                }
            }
        };
        veredictos.push(veredicto);
    }
    if let Some(d) = veredictos
        .iter()
        .find(|d| matches!(d, DecisionCi::Rojo { .. }))
    {
        return d.clone();
    }
    if let Some(d) = veredictos
        .iter()
        .find(|d| matches!(d, DecisionCi::Esperando { .. }))
    {
        return d.clone();
    }
    veredictos.into_iter().next().unwrap_or(DecisionCi::Verde)
}

fn esperando(chequeo: &str, desde: Option<f64>, espera_min: u64, ahora: f64) -> DecisionCi {
    if vencio(desde, espera_min, ahora) {
        DecisionCi::Vencido {
            chequeo: chequeo.to_string(),
        }
    } else {
        DecisionCi::Esperando {
            chequeo: chequeo.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use relay_core::testkit::github::FakeGitHub;

    const HEAD: &str = "1111111111111111111111111111111111111111";
    const MAIN: &str = "2222222222222222222222222222222222222222";
    const PREV: &str = "3333333333333333333333333333333333333333";
    const AHORA: f64 = 1_800_000_000.0;

    fn corrida(nombre: &str, estado: &str, conclusion: Option<&str>) -> Value {
        serde_json::json!({
            "name": nombre,
            "status": estado,
            "conclusion": conclusion,
            "html_url": format!("https://forge.example/runs/{nombre}"),
            "started_at": "2026-12-23T00:00:00Z",
        })
    }

    fn forja_con(head: Vec<Value>, main: Vec<Value>) -> FakeGitHub {
        let mut forge = FakeGitHub::default().with("repo view", Ok("o/a"));
        for (sha, runs) in [(HEAD, &head), (MAIN, &main)] {
            let cuerpo = serde_json::json!({"check_runs": runs}).to_string();
            forge.responses.insert(
                format!("api repos/o/a/commits/{sha}/check-runs?per_page=100"),
                Ok(cuerpo),
            );
        }
        forge
    }

    /// Head red, `main` tip still running, and the tip's first parent
    /// finished with `prev_conclusion`: the walk decides on the parent.
    fn forja_con_paseo(prev_conclusion: &str) -> FakeGitHub {
        let mut forge = forja_con(
            vec![corrida("demo", "completed", Some("failure"))],
            vec![corrida("demo", "in_progress", None)],
        );
        let cuerpo_prev =
            serde_json::json!({"check_runs": [corrida("demo", "completed", Some(prev_conclusion))]})
                .to_string();
        forge.responses.insert(
            format!("api repos/o/a/commits/{PREV}/check-runs?per_page=100"),
            Ok(cuerpo_prev),
        );
        forge.responses.insert(
            format!("api repos/o/a/commits/{MAIN}"),
            Ok(serde_json::json!({"parents": [{"sha": PREV}]}).to_string()),
        );
        forge
    }

    fn decide(forge: &FakeGitHub, checks: &[&str], desde: Option<f64>) -> DecisionCi {
        let checks: Vec<String> = checks.iter().map(|s| s.to_string()).collect();
        decision(
            forge,
            "/repo",
            &Consulta {
                head: HEAD,
                base: MAIN,
                checks: &checks,
                espera_min: 45,
                desde,
                ahora: AHORA,
            },
        )
    }

    #[test]
    fn sin_clave_no_consulta_la_forja() {
        let forge = FakeGitHub::default();
        assert_eq!(decide(&forge, &[], None), DecisionCi::SinClave);
    }

    #[test]
    fn verde_sigue_y_no_anota() {
        let forge = forja_con(vec![corrida("demo", "completed", Some("success"))], vec![]);
        let d = decide(&forge, &["demo"], None);
        assert_eq!(d, DecisionCi::Verde);
        assert!(d.sigue());
        assert_eq!(d.motivo(), None);
    }

    #[test]
    fn corriendo_espera_dentro_del_plazo() {
        let forge = forja_con(vec![corrida("demo", "in_progress", None)], vec![]);
        let d = decide(&forge, &["demo"], Some(AHORA - 60.0));
        assert_eq!(
            d,
            DecisionCi::Esperando {
                chequeo: "demo".to_string()
            }
        );
        assert!(!d.sigue());
        assert_eq!(d.chequeo_en_espera(), Some("demo"));
    }

    #[test]
    fn ausente_espera_y_vencida_sigue_anotada() {
        let forge = forja_con(vec![], vec![]);
        let d = decide(&forge, &["demo"], Some(AHORA - 60.0));
        assert_eq!(
            d,
            DecisionCi::Esperando {
                chequeo: "demo".to_string()
            }
        );
        let d = decide(&forge, &["demo"], Some(AHORA - 46.0 * 60.0));
        assert_eq!(
            d,
            DecisionCi::Vencido {
                chequeo: "demo".to_string()
            }
        );
        assert!(d.sigue());
        assert!(d
            .motivo()
            .is_some_and(|m| m.contains("vencida") && m.contains("demo")));
    }

    #[test]
    fn rojo_vuelve_con_nombre_y_enlace() {
        let forge = forja_con(
            vec![corrida("demo", "completed", Some("failure"))],
            vec![corrida("demo", "completed", Some("success"))],
        );
        let d = decide(&forge, &["demo"], None);
        assert_eq!(
            d,
            DecisionCi::Rojo {
                chequeo: "demo".to_string(),
                url: "https://forge.example/runs/demo".to_string(),
            }
        );
        assert!(!d.sigue());
        assert!(d
            .motivo()
            .is_some_and(|m| m.contains("demo") && m.contains("runs/demo")));
    }

    #[test]
    fn rojo_heredado_de_main_sigue_anotado() {
        let forge = forja_con(
            vec![corrida("demo", "completed", Some("failure"))],
            vec![corrida("demo", "completed", Some("failure"))],
        );
        let d = decide(&forge, &["demo"], None);
        assert_eq!(
            d,
            DecisionCi::Heredado {
                chequeo: "demo".to_string(),
                url: "https://forge.example/runs/demo".to_string(),
            }
        );
        assert!(d.sigue());
        assert!(d.motivo().is_some_and(|m| m.contains("heredado")));
    }

    #[test]
    fn punta_corriendo_y_anterior_rojo_es_heredado() {
        let forge = forja_con_paseo("failure");
        let d = decide(&forge, &["demo"], None);
        assert!(matches!(d, DecisionCi::Heredado { ref chequeo, .. } if chequeo == "demo"));
        assert!(d.sigue());
    }

    #[test]
    fn punta_corriendo_y_anterior_verde_es_rojo_propio() {
        let forge = forja_con_paseo("success");
        let d = decide(&forge, &["demo"], None);
        assert!(matches!(d, DecisionCi::Rojo { ref chequeo, .. } if chequeo == "demo"));
        assert!(!d.sigue());
    }

    #[test]
    fn forja_que_no_responde_espera_y_vencida_sigue() {
        let forge = FakeGitHub::default().with("repo view", Ok("o/a"));
        let d = decide(&forge, &["demo"], Some(AHORA - 60.0));
        assert_eq!(
            d,
            DecisionCi::ForjaSinRespuesta {
                chequeo: "demo".to_string()
            }
        );
        assert!(!d.sigue());
        let d = decide(&forge, &["demo"], Some(AHORA - 46.0 * 60.0));
        assert_eq!(
            d,
            DecisionCi::ForjaSinRespuestaVencida {
                chequeo: "demo".to_string()
            }
        );
        assert!(d.sigue());
        assert!(d.motivo().is_some_and(|m| m.contains("no respondió")));
    }

    #[test]
    fn el_ultimo_chequeo_manda() {
        let forge = forja_con(
            vec![
                corrida("demo", "completed", Some("success")),
                corrida("otra", "completed", Some("failure")),
            ],
            vec![corrida("otra", "completed", Some("success"))],
        );
        let d = decide(&forge, &["demo", "otra"], None);
        assert!(matches!(d, DecisionCi::Rojo { ref chequeo, .. } if chequeo == "otra"));
    }

    #[test]
    fn un_rojo_heredado_no_esconde_un_rojo_propio() {
        for checks in [["heredado-ci", "propio-ci"], ["propio-ci", "heredado-ci"]] {
            let forge = forja_con(
                vec![
                    corrida("heredado-ci", "completed", Some("failure")),
                    corrida("propio-ci", "completed", Some("failure")),
                ],
                vec![
                    corrida("heredado-ci", "completed", Some("failure")),
                    corrida("propio-ci", "completed", Some("success")),
                ],
            );
            let d = decide(&forge, &checks, None);
            assert!(
                matches!(d, DecisionCi::Rojo { ref chequeo, .. } if chequeo == "propio-ci"),
                "{checks:?}: {d:?}"
            );
            assert!(!d.sigue());
        }
    }

    #[test]
    fn una_espera_vencida_no_esconde_un_rojo_propio() {
        for checks in [["lento-ci", "propio-ci"], ["propio-ci", "lento-ci"]] {
            let forge = forja_con(
                vec![
                    corrida("lento-ci", "in_progress", None),
                    corrida("propio-ci", "completed", Some("failure")),
                ],
                vec![corrida("propio-ci", "completed", Some("success"))],
            );
            let d = decide(&forge, &checks, Some(AHORA - 46.0 * 60.0));
            assert!(
                matches!(d, DecisionCi::Rojo { ref chequeo, .. } if chequeo == "propio-ci"),
                "{checks:?}: {d:?}"
            );
            assert!(!d.sigue());
        }
    }

    #[test]
    fn un_rojo_heredado_no_esconde_un_chequeo_corriendo() {
        for checks in [
            ["heredado-ci", "corriendo-ci"],
            ["corriendo-ci", "heredado-ci"],
        ] {
            let forge = forja_con(
                vec![
                    corrida("heredado-ci", "completed", Some("failure")),
                    corrida("corriendo-ci", "in_progress", None),
                ],
                vec![corrida("heredado-ci", "completed", Some("failure"))],
            );
            let d = decide(&forge, &checks, Some(AHORA - 60.0));
            assert_eq!(
                d,
                DecisionCi::Esperando {
                    chequeo: "corriendo-ci".to_string()
                },
                "{checks:?}"
            );
            assert!(!d.sigue());
        }
    }
}
