//! `relay inbox lanzar`: enqueues one dev request and fires the
//! `lanzar` event so the launcher consumer runs now.

use relay_core::entorno::Sistema;
use relay_engine::lanzador::encolar::{encolar, Pedido, PuertoHarness};
use relay_engine_base::consumidor::{asegurar, CriadorReal, Evento};
use relay_harness::sesion::Opencode;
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

/// Fires the `lanzar` consumer event so the launcher runs now.
///
/// Without an installed binary it fires nothing: the motor's own tick takes
/// the queue.
pub fn evento_lanzar(root: &Path) {
    let Some(argv_relay) = relay_instalado(&relay_engine::lanzador::comprobar::skill()) else {
        eprintln!("relay: sin binario instalado en la skill; el motor toma la cola");
        return;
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
            evento_lanzar(&real);
            0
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
    use super::{comando_gate_en_el_prompt, relay_instalado};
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
}
