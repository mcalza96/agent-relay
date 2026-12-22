//! Command catalog of the `relay` binary (SKILL-COMANDOS-GENERADOS).
//!
//! One definition, three uses: `relay-cli` builds its clap surface from
//! [`COMANDOS`], `relay generar` renders [`referencia`] into
//! `references/commands.md` and the daily block into `SKILL.md`, and the
//! citation check ([`verificar_citas`]) rejects any `relay <command>` the
//! skill cites that this table does not know. The group is declared next
//! to each command here — the only place — so a command without a group
//! cannot be written down: [`Comando::grupo`] is not optional.
//!
//! * `Grupo::Diario` — a human, the supervisor or a dev runs it by hand in
//!   the normal flow; these are the ones `SKILL.md` lists.
//! * `Grupo::Interno` — the motor, a hook or the launcher runs it; nobody
//!   runs it by hand. They still live in `references/commands.md` so the
//!   full `--help` surface is documented in one place.

use std::path::{Path, PathBuf};

/// Who runs a command: a person in the normal flow, or the machinery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Grupo {
    /// Run by hand (human, supervisor or dev). Listed in `SKILL.md`.
    Diario,
    /// Run by the motor, a hook or the launcher; nobody by hand.
    Interno,
}

impl Grupo {
    /// Heading of this group in the generated reference.
    #[must_use]
    pub fn titulo(self) -> &'static str {
        match self {
            Grupo::Diario => "Uso diario",
            Grupo::Interno => "Internos",
        }
    }
}

/// One `relay` command: name, its one-line use (the clap `about`, so
/// `--help` and the generated docs never diverge) and its group.
pub struct Comando {
    pub nombre: &'static str,
    pub uso: &'static str,
    pub grupo: Grupo,
}

/// The whole surface, in the order `relay --help` shows it.
pub const COMANDOS: &[Comando] = &[
    Comando { nombre: "log", uso: "event log (native): import [--seco] | verify", grupo: Grupo::Interno },
    Comando { nombre: "request", uso: "request state (native): transition | show | reconcile | reparar-mergeada", grupo: Grupo::Interno },
    Comando { nombre: "resolve", uso: "supervisor exit from an escalated order (native): <inbox> <pedido> approve | return \"<motivo>\" | discard \"<motivo>\"", grupo: Grupo::Diario },
    Comando { nombre: "inbox", uso: "buzones (native): send|leer|ack|check", grupo: Grupo::Diario },
    Comando { nombre: "turn-end", uso: "Stop hook (native): keep a turn that closes on a promise or with a live mandate and nothing running", grupo: Grupo::Interno },
    Comando { nombre: "pr_watch", uso: "tell the PO about open PRs once per head (native): <repo>", grupo: Grupo::Interno },
    Comando { nombre: "control", uso: "auditor's check of the last N minutes, read-only (native): <repo> [minutes]", grupo: Grupo::Diario },
    // MAPA-COMPACTACION: asked by the opencode adapter on its context hook.
    Comando { nombre: "mapa-compactacion", uso: "post-compaction code map (native, MAPA-COMPACTACION): <inbox> --sesion <sid> --worktree <dir>", grupo: Grupo::Interno },
    // COMPROMISO-C2: read by the stop hook and the opencode idle plugin.
    Comando { nombre: "compromiso", uso: "open commitments (native): mios <inbox> --buzon B", grupo: Grupo::Interno },
    Comando { nombre: "mandate", uso: "mandates (native): open|close|show --inbox DIR", grupo: Grupo::Interno },
    Comando { nombre: "recursos", uso: "request resources (native): barrer [--dry-run] [--json]", grupo: Grupo::Interno },
    Comando { nombre: "avisos", uso: "notices from transitions (native): pasar", grupo: Grupo::Interno },
    Comando { nombre: "alarma", uso: "production alarms (native): infra-interrumpida", grupo: Grupo::Interno },
    Comando { nombre: "motor", uso: "deadline daemon (native): [run] tick | instalar [--retirar-fondo] [--seco]", grupo: Grupo::Interno },
    Comando { nombre: "panel", uso: "panel: live global view (native)", grupo: Grupo::Diario },
    Comando { nombre: "ancla", uso: "session anchor (native): [<proyecto>]", grupo: Grupo::Interno },
    Comando { nombre: "maquina", uso: "machine contract (native): render docs/MAQUINA.md from the table", grupo: Grupo::Interno },
    Comando { nombre: "medir", uso: "mailbox and post-merge red metrics (native): buzon|rojos-post-merge <gestion> [...]", grupo: Grupo::Diario },
    Comando { nombre: "rendimiento", uso: "read-only snapshot of time and resource use (native): <gestion> [--dias N] [--desde FECHA] [--json]", grupo: Grupo::Diario },
    Comando { nombre: "presupuesto", uso: "tokens per dev intento and per PM per day (read-only): <gestion> [--dias N] [--json]", grupo: Grupo::Diario },
    Comando { nombre: "metricas", uso: "honest metrics of a management (native): <gestion> [--dias N] [--json]", grupo: Grupo::Diario },
    Comando { nombre: "check_report", uso: "report evidence blocks (native): <report> [--run] [--only N...] [--mask REGEX...]", grupo: Grupo::Diario },
    Comando { nombre: "dist", uso: "distribution (native): build|publish|update", grupo: Grupo::Diario },
    Comando { nombre: "db", uso: "read-only event database (native): pedido|ticket|pr|pendientes|esquema", grupo: Grupo::Diario },
    Comando { nombre: "lanzables", uso: "launchables (native): --json [--gestion DIR]", grupo: Grupo::Interno },
    Comando { nombre: "sesiones", uso: "session registry (native): show|migrate <inbox> [--json]", grupo: Grupo::Interno },
    Comando { nombre: "wake", uso: "manual wake (native): <inbox> <buzon> | --pm", grupo: Grupo::Diario },
    Comando { nombre: "stale_worktrees", uso: "stale worktree sweep (native): [repo] [--reap] [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]", grupo: Grupo::Diario },
    Comando { nombre: "skill_al_dia", uso: "installed skill freshness (native): <buzon> [--forzar]", grupo: Grupo::Diario },
    Comando { nombre: "archivar", uso: "archive (native)", grupo: Grupo::Interno },
    Comando { nombre: "away", uso: "away mode (native)", grupo: Grupo::Diario },
    Comando { nombre: "borde", uso: "inactivity edge and agent state report (native): <inbox> --sesion <sid> --estado idle|working|waiting [--pid <pid>]", grupo: Grupo::Interno },
    Comando { nombre: "build", uso: "dist alias (native)", grupo: Grupo::Diario },
    Comando { nombre: "config", uso: "project config (native): show|env-cache|cache-arbol", grupo: Grupo::Diario },
    Comando { nombre: "costo_fondo", uso: "background cost ledger (native)", grupo: Grupo::Interno },
    Comando { nombre: "despertar", uso: "wake core (native)", grupo: Grupo::Interno },
    Comando { nombre: "despliegue", uso: "deploy (native)", grupo: Grupo::Interno },
    Comando { nombre: "dev_worktree", uso: "native actions plus the native help", grupo: Grupo::Diario },
    Comando { nombre: "estado", uso: "board readout (native): [INBOX|GESTION|PROYECTO] [--rol R] [--json]", grupo: Grupo::Diario },
    Comando { nombre: "focus", uso: "focus (native)", grupo: Grupo::Diario },
    Comando { nombre: "gate", uso: "native gate: deliver|tree-run|full|inherited", grupo: Grupo::Interno },
    Comando { nombre: "gate_cola", uso: "merge queue (native): paso|ejecutar", grupo: Grupo::Interno },
    Comando { nombre: "lanzar", uso: "launcher (native)", grupo: Grupo::Interno },
    Comando { nombre: "lectura", uso: "bounded-read verdict (native): decidir", grupo: Grupo::Interno },
    Comando { nombre: "tests", uso: "dev test-run summary (native): resumen --log FILE --worktree DIR --comando CMD", grupo: Grupo::Interno },
    Comando { nombre: "mapa", uso: "exploration map query + read streak (native): consulta|racha", grupo: Grupo::Interno },
    Comando { nombre: "pendientes", uso: "pending projection (native)", grupo: Grupo::Interno },
    Comando { nombre: "publicar", uso: "dist alias (native)", grupo: Grupo::Diario },
    Comando { nombre: "install", uso: "dist alias (native): [PROJECT]", grupo: Grupo::Diario },
    Comando { nombre: "scan", uso: "bounded-scan verdict (native): decidir", grupo: Grupo::Interno },
    Comando { nombre: "status", uso: "board (native)", grupo: Grupo::Diario },
    Comando { nombre: "trinquete", uso: "ratchet (native)", grupo: Grupo::Diario },
    Comando { nombre: "update", uso: "dist alias (native)", grupo: Grupo::Diario },
    Comando { nombre: "generar", uso: "generated tree (native): [proyecto]", grupo: Grupo::Diario },
    Comando { nombre: "fusionar-registro", uso: "git merge driver (native): BASE OURS THEIRS [PATH]", grupo: Grupo::Interno },
    Comando { nombre: "quien", uso: "session mailbox (native): [cwd] [--sesion SID]", grupo: Grupo::Diario },
    Comando { nombre: "init", uso: "create a management directory (native, idempotent): <gestion>", grupo: Grupo::Diario },
    Comando { nombre: "registrar", uso: "register this session (native): --rol <rol> [--harness H] [--sesion ID]", grupo: Grupo::Diario },
    Comando { nombre: "verificar", uso: "session gate (native): [proyecto]", grupo: Grupo::Interno },
    Comando { nombre: "orca", uso: "Orca surface (native): vistas <inbox> opens one tab per registered PM session (`PM <buzon>`), idempotent", grupo: Grupo::Interno },
];

/// Start marker of the generated daily block in `SKILL.md`: everything
/// between the markers is derived from [`COMANDOS`] and rewritten by
/// `relay generar`; hand edits there are lost on the next run, by design.
pub const MARCA_INI: &str = "<!-- >>> generado por `relay generar` desde la definición de comandos del CLI (SKILL-COMANDOS-GENERADOS); no editar entre marcas. -->";

/// End marker of the generated daily block in `SKILL.md`.
pub const MARCA_FIN: &str =
    "<!-- <<< generado desde la definición de comandos del CLI (SKILL-COMANDOS-GENERADOS) -->";

/// Whether `nombre` is a command of the CLI.
#[must_use]
pub fn existe(nombre: &str) -> bool {
    COMANDOS.iter().any(|c| c.nombre == nombre)
}

fn linea(comando: &Comando) -> String {
    format!("- `relay {}` — {}", comando.nombre, comando.uso)
}

fn bloque(grupo: Grupo) -> String {
    COMANDOS
        .iter()
        .filter(|c| c.grupo == grupo)
        .map(linea)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The daily block that goes between the markers in `SKILL.md`.
#[must_use]
pub fn bloque_diario() -> String {
    bloque(Grupo::Diario)
}

/// `references/commands.md`: every command, name, one-line use and group.
#[must_use]
pub fn referencia() -> String {
    format!(
        "# Comandos de `relay`\n\n\
         > Generado por `relay generar` desde la definición de comandos del CLI. \
         No editar a mano: el nombre, la línea de uso y el grupo de cada comando \
         se declaran juntos en `crates/relay-dist/src/comandos.rs`, la misma \
         tabla que construye `relay --help`.\n\n\
         ## {}\n\n{}\n\n\
         ## {}\n\n\
         Los comandos internos los corre el motor, un hook o el lanzador: \
         nadie los corre a mano. Si una tarea te pide uno, el planteo está \
         mal: escálalo al supervisor en vez de correrlo.\n\n\
         {}\n",
        Grupo::Diario.titulo(),
        bloque(Grupo::Diario),
        Grupo::Interno.titulo(),
        bloque(Grupo::Interno),
    )
}

/// `texto` with the block between [`MARCA_INI`] and [`MARCA_FIN`] replaced
/// by [`bloque_diario`]. Fails naming the missing marker.
pub fn con_bloque_diario(texto: &str) -> Result<String, String> {
    let ini = texto
        .find(MARCA_INI)
        .ok_or_else(|| format!("comandos: falta la marca inicial en SKILL.md: {MARCA_INI}"))?;
    let fin = texto
        .find(MARCA_FIN)
        .ok_or_else(|| format!("comandos: falta la marca final en SKILL.md: {MARCA_FIN}"))?;
    if fin < ini {
        return Err("comandos: la marca final va antes que la inicial en SKILL.md".to_string());
    }
    let hasta_ini = texto[..ini].len() + MARCA_INI.len();
    Ok(format!(
        "{}\n{}\n{}",
        &texto[..hasta_ini],
        bloque_diario(),
        &texto[fin..]
    ))
}

/// One broken `relay <command>` citation per error, naming `archivo:línea`.
///
/// A citation is `relay <word>` where a command can be cited: in a code
/// span (`` `relay …` ``), after `$` in a command block, quoted in a
/// config/JSON string, or alone at the start of a fenced line. Prose that
/// merely says «relay llega» is not a citation and never matches.
#[must_use]
pub fn citas_rotas(archivo: &str, texto: &str) -> Vec<String> {
    let mut rotas = Vec::new();
    for (n, linea_doc) in texto.lines().enumerate() {
        for nombre in citas_en_linea(linea_doc) {
            if !existe(&nombre) {
                rotas.push(format!(
                    "{archivo}:{}: `relay {nombre}` no existe en el CLI",
                    n + 1
                ));
            }
        }
    }
    rotas
}

fn citas_en_linea(linea_doc: &str) -> Vec<String> {
    let mut nombres = Vec::new();
    let mut desde = 0;
    while let Some(rel) = linea_doc[desde..].find("relay ") {
        let i = desde + rel;
        desde = i + "relay ".len();
        if !es_cita(linea_doc, i) {
            continue;
        }
        let resto = &linea_doc[desde..];
        let nombre: String = resto
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if nombre
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            nombres.push(nombre);
        }
    }
    nombres
}

/// Whether the `relay` at byte `i` sits where a command is cited.
fn es_cita(linea_doc: &str, i: usize) -> bool {
    let antes = &linea_doc[..i];
    antes.ends_with('`')
        || antes.ends_with('"')
        || antes.trim_end().is_empty()
        || antes.ends_with("$ ")
        || antes.ends_with("$")
        || antes.ends_with("($ ")
}

/// Every `relay <command>` cited in `SKILL.md`, `references/` and
/// `templates/` under `raiz` that the CLI does not have.
#[must_use]
pub fn verificar_citas(raiz: &Path) -> Vec<String> {
    let mut archivos: Vec<PathBuf> = Vec::new();
    let skill = raiz.join("SKILL.md");
    if skill.is_file() {
        archivos.push(skill);
    }
    for sub in ["references", "templates"] {
        recoger(&raiz.join(sub), &mut archivos);
    }
    archivos.sort();
    let mut rotas = Vec::new();
    for archivo in archivos {
        let Ok(texto) = std::fs::read_to_string(&archivo) else {
            continue;
        };
        let nombre = archivo
            .strip_prefix(raiz)
            .unwrap_or(&archivo)
            .display()
            .to_string();
        rotas.extend(citas_rotas(&nombre, &texto));
    }
    rotas
}

fn recoger(dir: &Path, archivos: &mut Vec<PathBuf>) {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return;
    };
    for entrada in entradas.flatten() {
        let ruta = entrada.path();
        if ruta.is_dir() {
            recoger(&ruta, archivos);
        } else if ruta.is_file() {
            archivos.push(ruta);
        }
    }
}
