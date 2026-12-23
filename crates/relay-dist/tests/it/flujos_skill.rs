//! SKILL-FLUJOS: `SKILL.md` is short and English, explains the real flow end
//! to end (actor, command and closing event per step) plus a failure table,
//! and the rest lives in `references/` without losing any current rule.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

fn raiz() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn skill() -> String {
    std::fs::read_to_string(raiz().join("SKILL.md")).expect("SKILL.md")
}

/// Slice of `texto` from `desde` (included) to `hasta` (excluded).
fn entre<'a>(texto: &'a str, desde: &str, hasta: &str) -> &'a str {
    let inicio = texto.find(desde).expect(desde);
    let resto = &texto[inicio..];
    let fin = resto.find(hasta).expect(hasta);
    &resto[..fin]
}

fn verificar_flujo(skill: &str) {
    let flujo = entre(skill, "## The flow, end to end", "## If this happens");
    // The ticket sequence, in order: pedido -> dev -> entrega -> gate -> PR ->
    // lentes -> firma -> merge -> cierre.
    let pasos = [
        "Request",
        "Dev work",
        "Delivery",
        "Gate",
        "Pull request",
        "Lenses",
        "Signature",
        "Merge",
        "Close",
    ];
    let mut desde = 0;
    for paso in pasos {
        let pos = flujo[desde..]
            .find(paso)
            .unwrap_or_else(|| panic!("paso del flujo ausente o fuera de orden: {paso}"));
        desde += pos + paso.len();
    }
    for actor in ["Supervisor (PO)", "Dev", "Motor", "owner"] {
        assert!(flujo.contains(actor), "actor ausente en el flujo: {actor}");
    }
    for evento in [
        "`Lanzado`",
        "`Entregado`",
        "`ARevision`",
        "`PrAbierta`",
        "`Revisado`",
        "`Approved`",
        "`Mergeada`",
        "`Cerrado`",
    ] {
        assert!(flujo.contains(evento), "evento de cierre ausente: {evento}");
    }
    for comando in [
        "relay inbox lanzar",
        "relay dev_worktree entregar",
        "relay dev_worktree registrar-pr",
        "relay dev_worktree aprobar",
        "relay dev_worktree mergear",
        "relay dev_worktree cerrar",
    ] {
        assert!(
            flujo.contains(comando),
            "comando del flujo ausente: {comando}"
        );
    }
}

fn verificar_fallas(skill: &str) {
    let fallas = entre(skill, "## If this happens, do this", "## When to run what");
    for caso in [
        "Delivery refused or red",
        "A lens returns the head",
        "Conflict with main",
        "Deleted-assert locks (candados) brake the merge",
        "Dev silent",
        "Dev dead",
        "sin cupo",
        "espera de ranura",
    ] {
        assert!(fallas.contains(caso), "caso de falla ausente: {caso}");
    }
    // Point 5: this table covers only failures; it does not repeat the
    // «When to run what» moments.
    assert!(
        !fallas.contains("How do I deliver?"),
        "la tabla de fallas repite una fila de «When to run what»"
    );
}

fn verificar_movidas(skill: &str) {
    let reglas =
        std::fs::read_to_string(raiz().join("references/rules.md")).expect("references/rules.md");
    for titulo in [
        "## The thirteen rules",
        "1. **Evidence is literal.**",
        "8. **One-shot devs, strictly.**",
        "13. **Orient before touching code.**",
        "mcview --orient",
        "Never add a second reader",
    ] {
        assert!(reglas.contains(titulo), "regla vigente perdida: {titulo}");
    }
    let operacion = std::fs::read_to_string(raiz().join("references/operation.md"))
        .expect("references/operation.md");
    for seccion in [
        "## Equipo nuevo",
        "## When to use",
        "## Roles, never collapsed",
        "## How the board runs",
        "## Project config: what goes where",
        "## What nobody runs by hand",
        "## Ticket lifecycle (estado derivado)",
        "## Definition of Done",
        "## Ceremonies",
        "## Metrics",
        "## Index",
        "## Historia",
    ] {
        assert!(
            operacion.contains(seccion),
            "sección movida perdida: {seccion}"
        );
    }
    // Moved, not duplicated: the skill points at both references and no
    // longer carries those sections.
    assert!(
        skill.contains("`references/rules.md`"),
        "SKILL.md enlaza rules.md"
    );
    assert!(
        skill.contains("`references/operation.md`"),
        "SKILL.md enlaza operation.md"
    );
    for seccion in [
        "## Definition of Done",
        "## Ceremonies",
        "## Metrics",
        "## Historia",
    ] {
        assert!(
            !skill.contains(seccion),
            "sección duplicada en SKILL.md: {seccion}"
        );
    }
}

fn verificar_corta_y_en_ingles(skill: &str) {
    let lineas = skill.lines().count();
    assert!(lineas < 200, "SKILL.md tiene {lineas} líneas (máximo 199)");
    assert!(
        skill.contains("## Commands of `relay`"),
        "encabezado en inglés"
    );
    assert!(
        !skill.contains("## Comandos de"),
        "encabezado en español en SKILL.md"
    );
    assert!(
        !skill.contains("## Equipo nuevo"),
        "sección en español sin mover"
    );
}

fn verificar_cuando_usar_y_cadenas(skill: &str) {
    let cuando = entre(skill, "## When to run what", "## The thirteen rules");
    assert!(
        cuando.contains("### Dev"),
        "tabla Dev de «When to run what»"
    );
    assert!(cuando.contains("### Supervisor (PO)"), "tabla Supervisor");
    assert!(cuando.contains("### Owner (dueño)"), "tabla Owner");
    // The daily-command coverage itself is `todo_comando_diario_esta_en_la_tabla_cuando_usar`.
    let cadenas = entre(skill, "### Common chains", "## The thirteen rules");
    for cadena in [
        "**Correct a returned delivery.**",
        "**Enter a PR of my own (PO).**",
        "**Authorize deleted asserts.**",
        "**Resolve an escalated pedido.**",
    ] {
        assert!(cadenas.contains(cadena), "cadena común perdida: {cadena}");
    }
}

fn verificar_lente_sin_revisar(skill: &str) {
    let lente = entre(skill, "### Reviewer (lente)", "### Supervisor (PO)");
    assert!(
        !lente.contains("`relay dev_worktree revisar <id>"),
        "la tabla Reviewer manda correr `revisar` a la lente"
    );
    assert!(
        lente.contains("JSON verdict file"),
        "la lente no escribe su JSON"
    );
    assert!(
        lente.contains("that command is the supervisor's"),
        "`revisar … devuelve` es del supervisor"
    );
    let cadenas = entre(skill, "### Common chains", "## The thirteen rules");
    assert!(
        cadenas.contains("each writes its ONE JSON verdict file"),
        "la cadena 1 no refleja el JSON de la lente"
    );
    assert!(
        !cadenas.contains("the lens records `relay dev_worktree revisar"),
        "la cadena 1 manda correr `revisar` a la lente"
    );
}

/// Point 1: the flow, end to end, with actor, command and closing event.
#[test]
fn el_flujo_de_skill_llega_de_pedido_a_cierre_con_actor_y_evento() {
    verificar_flujo(&skill());
}

/// Point 2: one row per failure that stops a pedido.
#[test]
fn la_tabla_de_fallas_cubre_los_ocho_casos() {
    verificar_fallas(&skill());
}

/// Point 3: everything else moved to `references/`, no current rule lost.
#[test]
fn las_secciones_movidas_siguen_en_las_referencias() {
    verificar_movidas(&skill());
}

/// Point 4: under 200 lines and in English.
#[test]
fn skill_menos_de_doscientas_lineas() {
    verificar_corta_y_en_ingles(&skill());
}

/// Point 5: «When to run what» and «Common chains» stay in the skill.
#[test]
fn cuando_usar_y_cadenas_siguen_en_skill() {
    verificar_cuando_usar_y_cadenas(&skill());
}

/// Point 6: a lens never runs `revisar`; it writes one JSON verdict file and
/// the motor records it (`revisar … devuelve` belongs to the supervisor).
#[test]
fn ninguna_lente_corre_revisar_en_la_skill() {
    verificar_lente_sin_revisar(&skill());
}

/// Cierre: the six points together.
#[test]
fn skill_flujos_cumple_todos_los_puntos() {
    let skill = skill();
    verificar_flujo(&skill);
    verificar_fallas(&skill);
    verificar_movidas(&skill);
    verificar_corta_y_en_ingles(&skill);
    verificar_cuando_usar_y_cadenas(&skill);
    verificar_lente_sin_revisar(&skill);
}

/// ONBOARDING-README point 3: the macOS scanner notes moved out of the README
/// into `references/macos.md`, and the README only links to them.
#[test]
fn macos_scanner_notes_live_in_references() {
    let macos =
        std::fs::read_to_string(raiz().join("references/macos.md")).expect("references/macos.md");
    for nota in [
        "Developer Tools",
        "Spotlight",
        "syspolicyd",
        "mds_stores",
        "Cmd+Shift+G",
    ] {
        assert!(macos.contains(nota), "macos note missing: {nota}");
    }
    let readme = std::fs::read_to_string(raiz().join("README.md")).expect("README.md");
    assert!(
        readme.contains("[`references/macos.md`](references/macos.md)"),
        "README does not link the macos reference"
    );
    for nota in ["Cmd+Shift+G", "Search Privacy", "### macOS:"] {
        assert!(!readme.contains(nota), "macos note still in README: {nota}");
    }
}

/// ONBOARDING-README point 4: «Equipo nuevo» no longer repeats the
/// installation; it is only a pointer to the README guide, and `SKILL.md`
/// carries no such section of its own.
#[test]
fn equipo_nuevo_is_only_a_pointer_to_the_quick_start() {
    let operacion = std::fs::read_to_string(raiz().join("references/operation.md"))
        .expect("references/operation.md");
    let seccion = entre(&operacion, "## Equipo nuevo", "## When to use");
    assert!(
        seccion.contains("../README.md#quick-start"),
        "equipo nuevo does not point at the guide: {seccion}"
    );
    for repetido in ["relay install", "Clona la skill"] {
        assert!(
            !seccion.contains(repetido),
            "equipo nuevo repeats the installation: {repetido}"
        );
    }
    assert!(
        !skill().contains("## Equipo nuevo"),
        "SKILL.md repeats the installation section"
    );
}

/// SETUP-ENCIENDE-MOTOR point 3: `references/operation.md` explains
/// the `motor` key in English: what it does, and what happens
/// without it.
#[test]
fn operation_explica_la_clave_motor() {
    let operacion = std::fs::read_to_string(raiz().join("references/operation.md"))
        .expect("references/operation.md");
    assert!(
        operacion
            .contains("`motor = true` in `proyecto.toml` tells the motor to attend this project"),
        "operation.md does not say what motor = true does"
    );
    assert!(
        operacion.contains("Without it (absent or `motor = false`), the motor ignores the project"),
        "operation.md does not say what happens without motor = true"
    );
}

/// ONBOARDING-AGENTE point 3: the setup row in «When to run what» carries
/// the agent route (`--yes` → `--check` → `--probar`, ending on `main`)
/// and points at the README Quick start without repeating its text; the
/// skill stays under 200 lines.
#[test]
fn skill_setup_row_carries_the_agent_route_to_the_readme() {
    let skill = skill();
    verificar_corta_y_en_ingles(&skill);
    let fila = skill
        .lines()
        .find(|l| l.contains("Set up a fresh project end to end"))
        .expect("setup row");
    let mut desde = 0;
    for token in [
        "relay setup --yes",
        "relay setup --check",
        "relay setup --probar",
        "`main`",
        "README.md#quick-start",
        "`human`",
    ] {
        let pos = fila[desde..]
            .find(token)
            .unwrap_or_else(|| panic!("setup row missing or out of order: {token}"));
        desde += pos + token.len();
    }
}

/// ONBOARDING-README point 5: the Signature step, rule 11 and the heavy-slot
/// row describe what the motor does — a unanimous round outside the `[firma]`
/// zones with no deleted assertions approves alone (`source: reviewers`), the
/// supervisor signs the others, and heavy jobs run up to `heavy_slots` at
/// once, not always one.
#[test]
fn skill_signature_and_heavy_slot_match_the_motor() {
    let skill = skill();
    let flujo = entre(&skill, "## The flow, end to end", "## If this happens");
    let firma = flujo
        .lines()
        .find(|l| l.contains("| Signature |"))
        .expect("signature row");
    for frase in [
        "source: reviewers",
        "[firma]",
        "supervisor signs the others",
    ] {
        assert!(firma.contains(frase), "signature row missing: {frase}");
    }
    let fallas = entre(&skill, "## If this happens, do this", "## When to run what");
    let ranura = fallas
        .lines()
        .find(|l| l.contains("Waiting for the heavy"))
        .expect("heavy slot row");
    assert!(ranura.contains("heavy_slots"), "heavy row: {ranura}");
    assert!(
        !ranura.contains("one heavy job at a time"),
        "heavy row still caps at one: {ranura}"
    );
    let reglas =
        std::fs::read_to_string(raiz().join("references/rules.md")).expect("references/rules.md");
    let regla11 = entre(&reglas, "11. **The team talks", "12. **");
    for frase in ["both deciding lenses", "[firma]", "source: reviewers"] {
        assert!(regla11.contains(frase), "rule 11 missing: {frase}");
    }
}
