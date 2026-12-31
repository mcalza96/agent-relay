//! `relay inbox lanzar`: enqueues one dev request and fires the
//! `lanzar` event so the launcher consumer runs now.

use relay_core::entorno::Sistema;
use relay_engine::lanzador::encolar::{encolar, Pedido, PuertoHarness};
use relay_engine_base::consumidor::{asegurar, CriadorReal, Evento};
use relay_harness::sesion::Opencode;
use serde_json::json;
use std::path::{Path, PathBuf};

const VALORES: [&str; 8] = [
    "--pm",
    "--ticket",
    "--prompt",
    "--from",
    "--repo",
    "--harness",
    "--modelo",
    "--causa",
];

/// The relay that runs the consumer: the installed skill's binary, never the
/// caller's (`invoca_consumidor`). `None` while the skill has no binary (a
/// reinstall is replacing it): falling back to the caller once let a
/// `target/debug/relay` own the launcher lock for minutes (2026-12-09).
pub fn relay_instalado(skill: &Path) -> Option<PathBuf> {
    let instalado = relay_core::fs::ruta_programa_instalado(skill);
    instalado.is_file().then_some(instalado)
}

/// Receipt field that durably marks a request queued with no motor watching
/// its gestion (shown as `espera-sin-motor` by `relay estado`).
pub(crate) const MARCA_ESPERA_SIN_MOTOR: &str = "espera_sin_motor";

/// Whether a live motor watches `root`'s gestion.
enum Vigilancia {
    Vigilada {
        pid: i32,
    },
    /// `registrada`: the gestion is among the registry's valid entries (what
    /// is missing is the live motor); otherwise the queue is unwatched
    /// because the gestion is unregistered, paused or its repo is gone.
    SinVigilancia {
        registrada: bool,
    },
}

/// The daemon's valid-entry filter (`daemon.rs`): the entry's repo is a
/// directory and its gestion is not paused, and the root the daemon sweeps
/// for the entry, `raiz_inbox(&e.gestion)`, is this inbox. An entry whose
/// gestion *is* the inbox sweeps `<inbox>/inbox`, never this queue.
fn entrada_valida(registro: &relay_config::Registro, root: &Path) -> bool {
    registro.lista().iter().any(|e| {
        Path::new(&e.repo).is_dir()
            && !registro.pausada(&e.gestion)
            && relay_core::fs::misma_ruta(&relay_config::raiz_inbox(Path::new(&e.gestion)), root)
    })
}

/// The motor's pid from `<casa>/motor.pid` (written when it takes the lock).
fn pid_motor(casa: &Path) -> Option<i32> {
    std::fs::read_to_string(casa.join("motor.pid"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn vigilancia(root: &Path) -> Vigilancia {
    let Some(casa) = relay_core::entorno::agent_relay_dir() else {
        return Vigilancia::SinVigilancia { registrada: false };
    };
    let registro = relay_config::leer_registro(&casa.join("proyectos.toml")).unwrap_or_default();
    if !entrada_valida(&registro, root) {
        return Vigilancia::SinVigilancia { registrada: false };
    }
    match pid_motor(&casa).filter(|pid| relay_core::proceso::viva(*pid)) {
        Some(pid) => Vigilancia::Vigilada { pid },
        None => Vigilancia::SinVigilancia { registrada: true },
    }
}

/// The durable BD mark of an unwatched enqueue: the queued receipt gains
/// [`MARCA_ESPERA_SIN_MOTOR`] through the single queue writer, so
/// `relay estado` shows the wait and its cause. Best-effort: the launch
/// already failed loudly (exit ≠ 0); a mark that cannot land changes
/// nothing about that.
fn marcar_espera_sin_motor(root: &Path, id: &str, causa: &str) {
    let ruta = relay_engine_base::lanzador::tick::qdir(root).join(format!("{id}.json"));
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(root)) else {
        return;
    };
    let Some(mut datos) = relay_log::receipt_at_en(Some(&base), root, id) else {
        return;
    };
    let Some(objeto) = datos.as_object_mut() else {
        return;
    };
    objeto.insert(MARCA_ESPERA_SIN_MOTOR.into(), json!(causa));
    let _ = relay_engine::lanzador::reserva::escribir(
        root,
        &ruta,
        &datos,
        &relay_engine_base::consumidor::ahora_iso(),
    );
}

/// The no-installed-binary branch of [`evento_lanzar`]: never the caller's
/// binary. Watched: say so precisely and answer 0. Unwatched: mark the
/// receipt, name both causes and the fix, and answer 1 — an enqueue never
/// exits 0 without verified surveillance.
fn sin_binario(root: &Path, id: Option<&str>) -> i32 {
    match vigilancia(root) {
        Vigilancia::Vigilada { pid } => {
            eprintln!(
                "relay: sin binario instalado en la skill; el motor (pid {pid}) vigila esta gestión y toma la cola en su próximo tick (~10 min)"
            );
            0
        }
        Vigilancia::SinVigilancia { registrada } => {
            let gestion = relay_config::gestion_de(root);
            let detalle = if registrada {
                format!(
                    "la gestión {} figura en el registro pero el motor no está vivo",
                    gestion.display()
                )
            } else {
                format!(
                    "la gestión {} no está registrada como válida en el registro de la casa (proyectos.toml)",
                    gestion.display()
                )
            };
            if let Some(id) = id {
                marcar_espera_sin_motor(
                    root,
                    id,
                    &format!("sin binario en la skill y gestión sin motor: {detalle}"),
                );
            }
            eprintln!(
                "error: el pedido quedó encolado pero ningún motor lo va a tomar: sin binario instalado en la skill y {detalle}; instala el binario (relay update) o registra la gestión con relay init y arranca el motor (relay motor); el pedido ya está en cola, no se perdió"
            );
            1
        }
    }
}

/// Fires the `lanzar` consumer event so the launcher runs now; returns the
/// exit code the enqueue contributes.
///
/// With an installed binary it fires the consumer and answers 0. Without
/// one, [`sin_binario`] verifies that a live motor watches this gestion:
/// the motor's own tick takes the queue only when watched.
pub fn evento_lanzar(root: &Path, id: Option<&str>) -> i32 {
    let Some(argv_relay) = relay_instalado(&relay_engine::lanzador::comprobar::skill()) else {
        return sin_binario(root, id);
    };
    let argv = vec![
        argv_relay.to_string_lossy().into_owned(),
        "lanzar".into(),
        root.to_string_lossy().into_owned(),
    ];
    let qd = relay_engine_base::lanzador::tick::qdir(root);
    let candado = qd.join(relay_engine_base::lanzador::tick::TICK_LOCK);
    let log = relay_engine_base::consumidor::ruta(root, "lanzar", "log");
    // The caller's environment minus its identity (IDENTIDAD-NO-SE-HEREDA):
    // an empty env left the tick without HOME, PATH and AGENT_RELAY_SELF_HOSTED.
    let env = relay_engine_base::consumidor::entorno_sin_identidad(&argv_relay);
    let e = Evento {
        nombre: "lanzar",
        raiz: root,
        argv: &argv,
        log: Some(&log),
        candado: Some(&candado),
    };
    let mut criador = CriadorReal {
        env: &env,
        cwd: root,
    };
    let _ = asegurar(&e, relay_core::entorno::epoch_now(), &mut criador);
    0
}

/// Whitespace-insensitive shape of a text: every run of whitespace
/// (spaces, tabs, newlines) collapses to a single space.
fn normalizar(texto: &str) -> String {
    texto.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The declared `gate` commands that are not also declared in
/// `gate_entrega`: those are the ones the dev may run, so asking for them
/// is never the full suite (AVISO-PROMPT-SUITE-COMPLETA, point 4).
fn comandos_gate_solo(config: &relay_config::ProyectoConfig) -> Vec<String> {
    let declarados: Vec<String> = match &config.gate {
        None => Vec::new(),
        Some(relay_config::StrOLista::Texto(texto)) => vec![texto.clone()],
        Some(relay_config::StrOLista::Lista(lista)) => lista.clone(),
    };
    let de_entrega: Vec<String> = config.gate_entrega.as_ref().map_or_else(Vec::new, |fases| {
        fases
            .fases()
            .into_iter()
            .map(|(cmd, _quick)| normalizar(&cmd))
            .collect()
    });
    declarados
        .into_iter()
        .filter(|cmd| !cmd.trim().is_empty() && !de_entrega.contains(&normalizar(cmd)))
        .collect()
}

/// The declared `gate` command (not in `gate_entrega`) that `texto` names
/// complete, ignoring whitespace differences, or `None`.
///
/// Only declared commands are compared: a phrase like «suite completa»
/// never counts, because it also appears in instructions not to run it
/// (point 3). A project without `gate` declares nothing, so it never
/// warns.
pub fn comando_gate_en_el_prompt(
    texto: &str,
    config: &relay_config::ProyectoConfig,
) -> Option<String> {
    let buscado = normalizar(texto);
    if buscado.is_empty() {
        return None;
    }
    comandos_gate_solo(config)
        .into_iter()
        .find(|cmd| buscado.contains(&normalizar(cmd)))
}

/// A leading `~` expands: `~` alone or `~/…` (mirrors the prompt path
/// `encolar` validates).
fn ruta_del_prompt(prompt: &str) -> PathBuf {
    let casa = relay_core::entorno::casa().unwrap_or_default();
    if prompt == "~" {
        casa
    } else if let Some(resto) = prompt
        .strip_prefix("~/")
        .or_else(|| prompt.strip_prefix("~\\"))
    {
        casa.join(resto)
    } else {
        PathBuf::from(prompt)
    }
}

/// The `gate` command the prompt file at `prompt` asks the dev to run, or
/// `None`. The project is `--repo` when given, else the cwd's git
/// toplevel (the same resolution `encolar` validates). Best-effort: an
/// unreadable prompt or config warns about nothing.
fn comando_de_gate_en_prompt(prompt: &str, project: Option<&str>) -> Option<String> {
    let texto = std::fs::read_to_string(ruta_del_prompt(prompt)).ok()?;
    let raiz = match project {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(
            relay_git::arbol::Git::correr(
                &relay_git::arbol::GitCli,
                Path::new("."),
                &["rev-parse", "--show-toplevel"],
            )
            .ok()
            .filter(|s| !s.trim().is_empty())?,
        ),
    };
    let config = relay_config::proyecto::leer(&relay_config::resolver_base(&raiz)).ok()?;
    comando_gate_en_el_prompt(&texto, &config)
}

/// Warns on stderr when the prompt asks the dev for a declared `gate`
/// command (point 2). It is only a warning: the request is enqueued the
/// same and the exit code does not change (point 5).
pub fn avisar_si_el_prompt_pide_la_suite(prompt: &str, project: Option<&str>) {
    let Some(cmd) = comando_de_gate_en_prompt(prompt, project) else {
        return;
    };
    eprintln!(
        "aviso: el prompt pide correr `{cmd}`, un comando de `gate` del proyecto; el dev debe correr solo lo afectado, porque la suite completa la corre el gate al mergear"
    );
}

pub fn run(args: &[String]) -> i32 {
    let parsed = crate::args::parsear(args, &VALORES, &[], None, &["--retry"]);
    let (pos, flags) = (&parsed.pos, &parsed.flags);
    let retry_sha: Option<&str> = parsed.opcionales.get("--retry").and_then(|v| v.as_deref());
    let retry = parsed.opcionales.contains_key("--retry");
    let (Some(root), Some(ticket), Some(prompt)) =
        (pos.first(), flags.get("--ticket"), flags.get("--prompt"))
    else {
        return crate::salida::uso(&relay_log::launch_usage());
    };
    // A lane is a grouping, not an owner: --pm is accepted and
    // ignored.
    if flags.contains_key("--pm") {
        eprintln!("relay: --pm es obsoleto y se ignora");
    }
    // A retry relaunches with a closed cause from the review list
    // (RETRY-CAUSA-REVISION): without `--causa` the previous request's
    // `Devuelto` cause is inherited inside `encolar`, whose refusal is the
    // exact usage below.
    let cause = match (retry, flags.get("--causa")) {
        (true, Some(raw)) => match relay_log::parse_revision_cause(raw) {
            Some(cause) => Some(cause),
            None => return crate::salida::uso(&relay_log::launch_usage()),
        },
        (true, None) => None,
        (false, Some(_)) => {
            return crate::salida::uso(&relay_log::launch_usage());
        }
        (false, None) => None,
    };
    // The positional root goes through the single chokepoint: a flag or an
    // id answers the exact usage (exit 2) and nothing below creates a
    // queue directory under it.
    let uso = relay_log::launch_usage();
    let real = match relay_core::inbox::require_inbox_arg(Some(root.as_str()), &uso) {
        Ok(resuelto) => resuelto,
        Err(texto) => return crate::salida::uso(&texto),
    };
    let root: &Path = &real;
    let q = Pedido {
        root,
        ticket,
        prompt,
        sender: flags.get("--from").map(String::as_str),
        retry,
        cause,
        retry_sha,
        project: flags.get("--repo").map(String::as_str),
        harness: flags.get("--harness").map(String::as_str),
        modelo: flags.get("--modelo").map(String::as_str),
        rework: None,
    };
    // AVISO-PROMPT-SUITE-COMPLETA: warn (never refuse) when the prompt
    // hands the dev a declared `gate` command; the queueing below is
    // unchanged either way.
    avisar_si_el_prompt_pide_la_suite(prompt, flags.get("--repo").map(String::as_str));
    // Before enqueueing, the checks that do not depend on the turn (board
    // row, files not yet uploaded) with the launcher's own functions: a
    // refusal here says its motive and enqueues nothing.
    if let Err(e) = relay_engine::lanzador::encolar::comprobar_previo(&q) {
        if e == relay_log::launch_usage() {
            return crate::salida::uso(&e);
        }
        eprintln!("error: {e}");
        return 2;
    }
    let puerto = PuertoHarness::new(&real, Opencode::del_entorno(&Sistema));
    match encolar(&q, &puerto) {
        Ok(id) => {
            println!("{id}");
            evento_lanzar(&real, Some(&id))
        }
        Err(e) => {
            // The retry-cause refusal is the exact usage (same shape and
            // exit as the gate above), not an `error:` line.
            if e == relay_log::launch_usage() {
                return crate::salida::uso(&e);
            }
            eprintln!("error: {e}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{comando_gate_en_el_prompt, entrada_valida, pid_motor, relay_instalado};
    use relay_config::proyecto::{ListaFases, ProyectoConfig, StrOLista};

    const GATE: &str = "cargo nextest run --workspace --profile ci";

    fn config_con_gate() -> ProyectoConfig {
        let mut config = ProyectoConfig::vacia();
        config.gate = Some(StrOLista::Texto(GATE.to_string()));
        config
    }

    /// Point 1: the declared `gate` command, named complete in the prompt
    /// modulo whitespace (extra spaces, a line break), is found.
    #[test]
    fn el_comando_de_gate_en_el_prompt_se_detecta_ignorando_espacios() {
        let texto = "corre esto:\ncargo   nextest run\n  --workspace --profile ci   y listo";
        assert_eq!(
            comando_gate_en_el_prompt(texto, &config_con_gate()).as_deref(),
            Some(GATE)
        );
    }

    /// Point 3: only declared commands count; the phrase «suite completa»
    /// in an instruction not to run it names no command.
    #[test]
    fn una_frase_de_suite_sin_el_comando_no_dispara_el_aviso() {
        let texto = "no corras la suite completa; solo lo afectado";
        assert_eq!(comando_gate_en_el_prompt(texto, &config_con_gate()), None);
    }

    /// Point 4: a `gate` command also declared in `gate_entrega` does not
    /// count, but another `gate`-only command in the same prompt does.
    #[test]
    fn un_comando_tambien_en_gate_entrega_no_cuenta() {
        let otro = "cargo deny check";
        let mut config = ProyectoConfig::vacia();
        config.gate = Some(StrOLista::Lista(vec![GATE.to_string(), otro.to_string()]));
        config.gate_entrega = Some(ListaFases::Uno(GATE.to_string()));
        assert_eq!(
            comando_gate_en_el_prompt(&format!("corre {GATE}"), &config),
            None
        );
        assert_eq!(
            comando_gate_en_el_prompt(otro, &config).as_deref(),
            Some(otro)
        );
    }

    /// A project without `gate` declares no command to find.
    #[test]
    fn sin_gate_no_hay_comando_que_detectar() {
        assert_eq!(
            comando_gate_en_el_prompt(&format!("corre {GATE}"), &ProyectoConfig::vacia()),
            None
        );
    }

    #[test]
    fn a_skill_without_binary_fires_no_consumer() {
        let dir = std::env::temp_dir().join(format!("relay-sin-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        assert_eq!(relay_instalado(&dir), None);
        let instalado = relay_core::fs::ruta_programa_instalado(&dir);
        std::fs::write(&instalado, "").unwrap();
        assert_eq!(relay_instalado(&dir), Some(instalado));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The daemon's valid-entry filter decides surveillance: existing repo,
    /// this gestion, not paused — each failure alone unwatches the queue.
    #[test]
    fn la_entrada_valida_exige_repo_gestion_propia_sin_pausa() {
        use relay_config::{EntradaRegistro, Pausado, Registro};
        let dir = std::env::temp_dir().join(format!("relay-vigilancia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        let gestion = dir.join("gestion");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(gestion.join("inbox")).unwrap();
        let root = gestion.join("inbox");
        let registro =
            |repo_r: &std::path::Path, gestion_r: &std::path::Path, pausada: bool| Registro {
                proyecto: vec![EntradaRegistro {
                    repo: repo_r.to_string_lossy().into_owned(),
                    gestion: gestion_r.to_string_lossy().into_owned(),
                }],
                pausado: pausada
                    .then(|| Pausado {
                        gestion: gestion_r.to_string_lossy().into_owned(),
                    })
                    .into_iter()
                    .collect(),
            };
        assert!(entrada_valida(&registro(&repo, &gestion, false), &root));
        assert!(
            !entrada_valida(&registro(&repo, &gestion, true), &root),
            "pausada no vigila"
        );
        assert!(
            !entrada_valida(
                &registro(&dir.join("repo-fantasma"), &gestion, false),
                &root
            ),
            "sin repo en disco el daemon tampoco la barre"
        );
        assert!(
            !entrada_valida(&registro(&repo, &dir.join("otra-gestion"), false), &root),
            "otra gestión no vigila esta"
        );
        assert!(
            !entrada_valida(&registro(&repo, &root, false), &root),
            "gestion=inbox barre <inbox>/inbox, nunca esta cola"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pid_motor_lee_el_numero_y_tolera_ausencia_o_basura() {
        let dir = std::env::temp_dir().join(format!("relay-pidmotor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(pid_motor(&dir), None);
        std::fs::write(dir.join("motor.pid"), " 4242\n").unwrap();
        assert_eq!(pid_motor(&dir), Some(4242));
        std::fs::write(dir.join("motor.pid"), "no-es-un-pid").unwrap();
        assert_eq!(pid_motor(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
