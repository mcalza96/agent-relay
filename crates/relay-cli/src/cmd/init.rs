//! `relay init <gestion> [--repo DIR]`: create a management directory from
//! nothing and register the pair in the machine registry.
//!
//! Native and idempotent. It makes `inbox/`, the event store
//! (`inbox/.relay/eventos.db`, schema included) and the mailbox of every role
//! declared in `proyecto.toml` (plus the PO and technical ones). When the
//! management already exists it touches nothing in it and says so. It then
//! registers `(repo, gestion)` in `<casa>/proyectos.toml` through
//! [`relay_config::registrar_proyecto`] (append-only, never duplicated):
//! the repo comes from `--repo` or, failing that, from the inferred sibling
//! checkout (`<nombre>-gestion` -> `../<nombre>` when it carries
//! `.agent-relay/`). With no resolvable repo it warns and registers nothing.

use std::path::{Path, PathBuf};

const USO: &str = "uso: relay init <gestion> [--repo DIR]";

/// Mailbox names to create: every declared role mailbox, PO and technical included.
fn buzones(config: &relay_config::ProyectoConfig) -> Vec<String> {
    let roles = config.roles_vigentes();
    let mut nombres: Vec<String> = ["po", "tecnica"]
        .iter()
        .filter_map(|r| relay_config::roles::buzon_de_rol(&roles, r).map(str::to_string))
        .collect();
    nombres.extend(roles.values().filter_map(|e| e.buzon.clone()));
    nombres.sort();
    nombres.dedup();
    nombres
}

/// Sibling checkout inferred for `<nombre>-gestion`: `../<nombre>` when it
/// exists as a repo (it carries `.agent-relay/`).
fn repo_hermano(gestion: &Path) -> Option<PathBuf> {
    let nombre = gestion.file_name()?.to_str()?;
    let stem = nombre.strip_suffix("-gestion")?;
    if stem.is_empty() {
        return None;
    }
    let hermano = gestion
        .parent()
        .map(|padre| padre.join(stem))
        .unwrap_or_else(|| PathBuf::from(stem));
    hermano.join(".agent-relay").is_dir().then_some(hermano)
}

/// `ruta` spelled as it will be registered/shown: canonical when it exists.
fn ruta_para_mostrar(ruta: &Path) -> PathBuf {
    relay_core::fs::canonical(ruta).unwrap_or_else(|_| ruta.to_path_buf())
}

/// Registers `(repo, gestion)` in `<casa>/proyectos.toml` and prints the
/// three first-run facts: the registry path touched, that the motor takes
/// it on the next tick without a restart, and the exact PO registration
/// command. An existing entry with the same basename at a different path
/// is named (never deleted or replaced) and the local pair is still
/// appended: registration stays append-only. The one case that cannot
/// append is the repo itself already registered with another gestion
/// ([`relay_config::registrar_proyecto`] refuses it): then nothing is
/// promised or registered, the already-registered gestion is named and
/// the caller is told a repo has a single gestion (use it, or remove
/// that entry by hand). With no resolvable repo it warns, invents no
/// path and registers nothing (exit 0: the management itself was
/// created). A registry error is reported and exits 1.
fn registrar_par(gestion: &Path, repo: Option<PathBuf>) -> i32 {
    let Some(casa) = relay_core::entorno::agent_relay_dir() else {
        eprintln!(
            "relay init: aviso: sin casa de máquina (AGENT_RELAY_DIR ni ~/.agent-relay); \
             no se registró en proyectos.toml; el motor no vigilará esta gestión \
             hasta registrar el par (repo, gestion)"
        );
        return 0;
    };
    let registro = casa.join("proyectos.toml");
    let Some(repo) = repo.or_else(|| repo_hermano(gestion)) else {
        eprintln!(
            "relay init: aviso: sin repo resoluble para {}; no se inventó ninguna ruta \
             y nada se registró en {}; el motor no vigilará esta gestión: \
             re-run `relay init {} --repo <repo>`",
            gestion.display(),
            registro.display(),
            relay_core::citar(&gestion.display().to_string())
        );
        return 0;
    };
    if let Ok(leido) = relay_config::leer_registro(&registro) {
        // Same repo, different gestion: `registrar_proyecto` will refuse
        // this pair, so do not promise the append below. Name the gestion
        // already registered for the repo and stop (exit 1, as the
        // registry error did): a repo has a single gestion.
        for entrada in &leido.proyecto {
            if relay_core::fs::misma_ruta(Path::new(&entrada.repo), &repo)
                && !relay_core::fs::misma_ruta(Path::new(&entrada.gestion), gestion)
            {
                eprintln!(
                    "relay init: aviso: el repo {} ya está registrado en {} con la \
                     gestión {}; un repo tiene una sola gestión: usa esa gestión ya \
                     registrada (`relay init {} --repo {}`) o quita esa entrada a \
                     mano de {}; no se registró el par local ({}, {})",
                    repo.display(),
                    registro.display(),
                    entrada.gestion,
                    relay_core::citar(&entrada.gestion),
                    relay_core::citar(&entrada.repo),
                    registro.display(),
                    repo.display(),
                    gestion.display()
                );
                return 1;
            }
        }
        // The basename aviso promises the append, so only print it when
        // the pair could actually be registered (both paths absolute or
        // canonicalizable, as `registrar_proyecto` requires); otherwise
        // the error branch below reports that nothing was registered.
        let registrable =
            |ruta: &Path| relay_core::fs::canonical(ruta).is_ok() || ruta.is_absolute();
        for entrada in &leido.proyecto {
            let mismo_basename = |otra: &Path, propia: &Path| {
                otra.file_name().is_some()
                    && otra.file_name() == propia.file_name()
                    && !relay_core::fs::misma_ruta(otra, propia)
            };
            if registrable(&repo)
                && registrable(gestion)
                && (mismo_basename(Path::new(&entrada.repo), &repo)
                    || mismo_basename(Path::new(&entrada.gestion), gestion))
            {
                eprintln!(
                    "relay init: aviso: ya hay una entrada con el mismo basename y otro \
                     path en {}: repo={} gestion={}; se registra además el par local \
                     (append-only: nada se borra ni se reemplaza)",
                    registro.display(),
                    entrada.repo,
                    entrada.gestion
                );
            }
        }
    }
    let repo_abs = ruta_para_mostrar(&repo);
    let gestion_abs = ruta_para_mostrar(gestion);
    match relay_config::registrar_proyecto(&registro, &repo, gestion) {
        Ok(true) => println!(
            "relay init: registrado en {} (repo {} gestion {})",
            registro.display(),
            repo_abs.display(),
            gestion_abs.display()
        ),
        Ok(false) => println!(
            "relay init: ya registrado en {} (repo {} gestion {})",
            registro.display(),
            repo_abs.display(),
            gestion_abs.display()
        ),
        Err(e) => {
            eprintln!(
                "relay init: aviso: no se pudo registrar el par en {}: {e}; \
                 no se registró nada: corrige esa entrada o el registro (un repo \
                 tiene una sola gestión: usa la ya registrada o quita esa \
                 entrada a mano de {})",
                registro.display(),
                registro.display()
            );
            return 1;
        }
    }
    println!("relay init: el motor lo toma en el próximo tick (~10 min), sin reinicio");
    println!(
        "relay init: registro del PO: cd {} && AGENT_RELAY_GESTION={} relay registrar --rol po",
        relay_core::citar(&repo_abs.display().to_string()),
        relay_core::citar(&gestion_abs.display().to_string())
    );
    0
}

pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_interno(args, true)
}

/// `init` as called by `relay setup`: setup registers the pair itself,
/// against the casa its own `--casa` resolves to, so the inner `init`
/// must not register against `AGENT_RELAY_DIR` on its own.
pub fn ejecutar_desde_setup(args: &[String]) -> i32 {
    ejecutar_interno(args, false)
}

fn ejecutar_interno(args: &[String], registrar: bool) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return crate::salida::uso(USO);
    }
    // `--repo` goes through the validated primitive (`tomar_validado`):
    // a flag-shaped next token (`--repo --otra`) is uso, never a repo
    // path swallowed as a flag. The `--repo=DIR` spelling keeps working
    // with the same validation: empty or flag-shaped (`--repo=--otra`)
    // is uso too.
    let repo_igual = args
        .iter()
        .find_map(|a| a.strip_prefix("--repo="))
        .map(str::to_string);
    if let Some(valor) = &repo_igual {
        if valor.trim().is_empty() || valor.starts_with('-') {
            return crate::salida::uso(USO);
        }
    }
    let validado = match crate::args::tomar_validado(args, "--repo") {
        Ok(valor) => valor,
        Err(_) => return crate::salida::uso(USO),
    };
    if let Some(valor) = &validado {
        if valor.trim().is_empty() {
            return crate::salida::uso(USO);
        }
    }
    let repo = repo_igual.or(validado).map(PathBuf::from);
    let Some(destino) = crate::args::posicional(args, &["--repo"]) else {
        return crate::salida::uso(USO);
    };
    let gestion = Path::new(&destino);
    let inbox = gestion.join("inbox");
    let db = relay_log::ruta_db(&inbox);
    // Una sola lectura de la config: los buzones y el aviso de
    // AVISO-SIN-GATE-ENTREGA salen de ella. El aviso va a stderr y no
    // cambia el código de salida.
    let config =
        relay_config::leer(gestion).unwrap_or_else(|_| relay_config::ProyectoConfig::vacia());
    let nombres = buzones(&config);
    let aviso = relay_config::aviso_sin_gate_entrega(&config);
    if db.exists() {
        if let Some(aviso) = &aviso {
            eprintln!("{aviso}");
        }
        println!(
            "relay init: {} already initialised; nothing touched",
            gestion.display()
        );
        // Re-running init with a repo registers the pair then (idempotent:
        // registrar_proyecto never duplicates an existing entry).
        return if registrar {
            registrar_par(gestion, repo)
        } else {
            0
        };
    }
    if let Err(e) = std::fs::create_dir_all(inbox.join(".relay")) {
        return crate::salida::falla(
            "relay init",
            &format!("cannot create {}: {e}", inbox.display()),
        );
    }
    if let Err(e) = relay_log::conectar(&db) {
        return crate::salida::falla("relay init", &format!("cannot create the event store: {e}"));
    }
    for nombre in &nombres {
        let dir = inbox.join(nombre);
        if dir.exists() {
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(dir.join(".relay")) {
            return crate::salida::falla(
                "relay init",
                &format!("cannot create mailbox {nombre}: {e}"),
            );
        }
    }
    if let Some(aviso) = &aviso {
        eprintln!("{aviso}");
    }
    println!(
        "relay init: created {} (event store + mailboxes: {})",
        gestion.display(),
        nombres.join(", ")
    );
    if registrar {
        return registrar_par(gestion, repo);
    }
    0
}

pub fn run(args: &[String]) -> i32 {
    ejecutar(args)
}
