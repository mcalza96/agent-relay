//! The dev prompt the launcher hands to the harness: the close block, path
//! rewrites, and read-only instructions. Pure: every path
//! and command comes from the caller.

/// The canonical bounded-read one-liner (LECTURA-ACOTADA, CON-2): the
/// single code-side source `armar` renders. `references/prompts.md`
/// documents the same line in a fence; the equality test
/// `the_bounded_read_line_equals_the_canonical_line_in_prompts_md`
/// fails if the two copies drift.
pub const LECTURA_ACOTADA: &str = "Busca primero con `grep -n`, mcview o codegraph, y lee solo el rango que necesites (`offset`/`limit`).";

/// What the prompt needs from the request and its worktree.
pub struct Contexto<'a> {
    pub id: &'a str,
    pub ticket: &'a str,
    pub pm: &'a str,
    /// Inbox root and the project's shared checkout (rewritten to the worktree).
    pub root: &'a str,
    pub project: &'a str,
    pub gestion: &'a str,
    pub directorio: &'a str,
    pub rama: &'a str,
    pub base: &'a str,
    /// The `dev_worktree` helper invocation.
    pub helper: &'a str,
    /// Ready-made `## Mapa del área` body (MAPA-AREA-EN-ENCARGO: the
    /// cited objectives oriented with mcview, or the one-line reason the
    /// map was omitted); `None` (or blank) adds nothing.
    pub area: Option<&'a str>,
    /// Ready-made ticket point list (`- <id>: <title>` lines); `None`
    /// (or blank) adds nothing. The dev must cover every point in the
    /// report's `## Criterios` table.
    pub puntos: Option<&'a str>,
    /// Ready-made `- <id>: <texto literal>` lines of the epic results
    /// the ticket declares in `**Aporta a:**`, read by the caller from
    /// the epic's `## Resultados` at launch time (a missing id already
    /// named «no encontrado»); `None` (or blank) adds nothing, so the
    /// prompt stays byte-identical.
    pub resultados: Option<&'a str>,
    /// Route relative to the gestion of the mockup the ticket declares
    /// and the owner approved (`maquetas/<archivo>.html`), resolved by
    /// the caller through the launch verdict; `None` (or blank) adds
    /// nothing. The dev prompt names it so the dev builds against the
    /// approved mockup.
    pub maqueta: Option<&'a str>,
    /// `Some(close command)` for a read-only ticket.
    pub solo_lectura: Option<&'a str>,
    /// Absolute path of the ticket report when it already exists at
    /// prompt time. The caller resolves it with the single path owner
    /// (`report_of`) and passes it only when the file is there; `None`
    /// (the report could not be created) keeps the write-from-scratch
    /// wording.
    pub report_path: Option<&'a str>,
    /// True on a rework launch: the existing report is already
    /// filled, so the prompt orders updating what changed instead of
    /// completing pending cells.
    pub report_is_filled: bool,
    /// The project's `[entrega.mapas]`, resolved by the caller; `None`
    /// (or a section with no command) adds nothing. The first pattern
    /// of each key is the command the prompt asks the dev to run.
    pub mapas: Option<&'a relay_config::proyecto::MapasCfg>,
    /// `[entrega] dudas` resolved by the caller (absent key reads as
    /// `0`): the maximum number of doubts the delivery block asks the
    /// dev to note and test before the final commit. `0` adds nothing,
    /// so the prompt stays byte-identical to today; read-only tickets
    /// never receive the instruction.
    pub dudas: u64,
    /// Devoluciones vigentes del ticket que este lanzamiento corrige, de la
    /// más reciente a la más antigua; vacío no agrega nada. Todo lanzamiento
    /// las trae, sea `--retry` o no.
    pub devoluciones: &'a [Devolucion<'a>],
}

/// Una devolución previa del mismo ticket, ya resuelta a texto por el
/// llamador: `prompt.rs` sigue puro y solo la renderiza.
pub struct Devolucion<'a> {
    pub pedido: &'a str,
    pub por: &'a str,
    pub causa: &'a str,
    pub fecha: &'a str,
    pub motivo: &'a str,
    pub sha: &'a str,
}

/// Absolute paths of the shared checkout point to the worktree; the inbox
/// root (sibling gestion repo) stays.
fn al_worktree(texto: &str, root: &str, project: &str, dir: &str) -> String {
    let corta = |s: &str, desde: usize, largo: usize| {
        s[desde + largo..]
            .chars()
            .next()
            .is_none_or(|c| c == '/' || c.is_whitespace() || "\"'`".contains(c))
    };
    let mut out = String::with_capacity(texto.len());
    let mut i = 0;
    while i < texto.len() {
        let resto = &texto[i..];
        if !root.is_empty() && resto.starts_with(root) && corta(texto, i, root.len()) {
            out.push_str(root);
            i += root.len();
        } else if !project.is_empty()
            && resto.starts_with(project)
            && corta(texto, i, project.len())
        {
            out.push_str(dir);
            i += project.len();
        } else {
            let c = resto.chars().next().unwrap_or_default();
            out.push(c);
            i += c.len_utf8().max(1);
        }
    }
    out
}

/// La línea exacta de entrega: el único constructor que usan todos los
/// generadores de prompts (`armar` y el prompt auto de `auto.rs`), para
/// que un cambio de flags se haga en un solo punto (PROMPT-ENTREGAR-EXACTO).
/// `helper` ya trae el subcomando (`<relay> dev_worktree`). Sin `dir` el
/// SHA va como `$(git rev-parse HEAD)`; sin `id` (el pedido aún no existe:
/// lo acuña `encolar`) la línea va sin `--pedido`.
#[must_use]
pub fn linea_entregar(helper: &str, root: &str, id: &str, dir: &str) -> String {
    let commit = if dir.is_empty() {
        "$(git rev-parse HEAD)".to_string()
    } else {
        format!("$(git -C {dir} rev-parse HEAD)")
    };
    let pedido = if id.is_empty() {
        String::new()
    } else {
        format!(" --pedido {id}")
    };
    format!("{helper} entregar {root}{pedido} --commit {commit}")
}

/// REINTENTO-AL-DIA: the first step of a resumed tree whose merge of main
/// conflicted (the launcher aborted it). Empty adds nothing.
#[must_use]
pub fn primero_main(archivos: &[String]) -> String {
    if archivos.is_empty() {
        return String::new();
    }
    format!(
        "\n\n## Primero: pon tu rama al día con main\n\
         Tu worktree retoma trabajo anterior y main avanzó con conflicto en: {}. \
         Antes de tocar nada más corre `git fetch origin && git merge --no-edit origin/main` \
         (nunca rebase ni cherry-pick), resuelve esos archivos conservando lo de main y tu \
         cambio, y haz commit del merge. Sin esto tu entrega no se puede registrar.\n",
        archivos.join(", ")
    )
}

/// The map step for the common delivery block, from the project's
/// `[entrega.mapas]`: orient before the first edit of each pre-existing
/// code file and review the diff after the last change. Empty (no
/// section, or no command in it) adds nothing, so the prompt stays
/// byte-identical to today; without `diff` only the orientation step
/// is asked. No tool name lives here: both commands come from config.
fn linea_mapas(cfg: Option<&relay_config::proyecto::MapasCfg>) -> String {
    let Some(cfg) = cfg else {
        return String::new();
    };
    let orientar_cmd = cfg
        .orientar
        .first()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let diff_cmd = cfg.diff.first().map(|s| s.trim()).filter(|s| !s.is_empty());
    let mut pasos: Vec<String> = Vec::new();
    if let Some(orientar) = orientar_cmd {
        pasos.push(format!(
            "antes de la primera edición de cada archivo de código que ya existía, \
             consulta el mapa con `{orientar} <archivo>`"
        ));
    }
    if let Some(diff) = diff_cmd {
        pasos.push(format!(
            "después del último cambio, revisa el diff contra main con `{diff}`"
        ));
    }
    if pasos.is_empty() {
        return String::new();
    }
    let cuerpo = pasos.join("; ");
    let cuerpo = format!("{}{}", cuerpo[..1].to_uppercase(), &cuerpo[1..]);
    format!(
        "{cuerpo}. No hace falta en cambios que son solo de texto \
         y nadie pide pegar las salidas.\n"
    )
}

/// DUDAS-ANTES-DE-ENTREGAR: before the final commit, note up to `n`
/// concrete situations where the change could fail and test each one.
/// Empty (`n == 0`: key absent or explicit `0`) adds nothing, so the
/// prompt stays byte-identical to today. Only the delivery block
/// (`armar`'s non-read-only branch) carries it: a read-only ticket
/// receives no instruction.
fn linea_dudas(dudas: u64) -> String {
    if dudas == 0 {
        return String::new();
    }
    format!(
        "Antes del commit final, anota hasta {dudas} situaciones concretas \
         donde tu cambio podría fallar y prueba cada una: si falla, corrige \
         y deja la prueba; si no falla o el ticket acepta ese límite, no \
         toques código. Deja las dudas en el reporte bajo `## Dudas`, una \
         línea por duda con la situación y el resultado (`corregida: <test>`, \
         `no se reprodujo` o `límite aceptado`); «Ninguna» es una respuesta \
         válida.\n"
    )
}

/// The prompt as the dev receives it.
#[must_use]
pub fn armar(crudo: &str, c: &Contexto) -> String {
    let mut texto = crudo.to_string();
    texto = al_worktree(&texto, c.root, c.project, c.directorio);
    texto = relay_config::rutas_de_gestion(&texto, c.gestion, c.directorio);
    if let Some(area) = c.area.map(str::trim).filter(|a| !a.is_empty()) {
        texto.push_str("\n\n## Mapa del área\n");
        texto.push_str(area);
    }
    if let Some(puntos) = c.puntos.map(str::trim).filter(|p| !p.is_empty()) {
        texto.push_str("\n\n## Criterios que debes cubrir\nEl ticket pide estos puntos:\n");
        texto.push_str(puntos);
        texto.push_str(
            "\nEn tu reporte incluye `## Criterios` con una fila por punto: \
             `punto · qué lo hace (archivo::símbolo) · test que lo cubre (archivo::nombre)`. \
             Un punto que dejas fuera a propósito va con `fuera: <motivo>`; ningún punto se omite. \
             `entregar` rechaza la entrega si falta la tabla o una fila, si un `archivo::símbolo` o \
             test citado no existe en tu commit, o si un test citado no está en tu diff ni existía \
             en la base.",
        );
    }
    // A rework prompt is armed here once and again at launch: skip the
    // section when the raw prompt already carries it, never duplicate.
    if let Some(resultados) = c.resultados.map(str::trim).filter(|r| !r.is_empty()) {
        if !texto.contains("## Resultados de la épica que cubre este ticket") {
            texto.push_str("\n\n## Resultados de la épica que cubre este ticket\n");
            texto.push_str(resultados);
            texto.push_str(
                "\nEl alcance es el del ticket, que puede cubrir solo una parte del \
                 resultado. Si el ticket contradice el resultado, anótalo en tu reporte \
                 citando las dos frases.\n",
            );
        }
    }
    if let Some(maqueta) = c.maqueta.map(str::trim).filter(|m| !m.is_empty()) {
        let ruta = if c.gestion.trim().is_empty() {
            maqueta.to_string()
        } else {
            format!("{}/{}", c.gestion.trim_end_matches('/'), maqueta)
        };
        texto.push_str(&format!(
            "\n\nMaqueta aprobada: {ruta} (la cabecera del ticket declara \
             `**Maqueta:** {maqueta}` y el dueño la aprobó sin cambios). \
             Úsala como referencia visual de lo que debes construir.\n"
        ));
    }
    if !c.devoluciones.is_empty() {
        texto.push_str("\n\n## Devolución que corriges\n");
        for d in c.devoluciones {
            texto.push_str(&format!(
                "\n### {} — lo devolvió {} el {} (causa: {})\nSHA devuelto: {}\nMotivo literal:\n{}\n",
                d.pedido, d.por, d.fecha, d.causa, d.sha, d.motivo
            ));
        }
        texto.push_str(
            "\nSi al terminar tu HEAD es el SHA devuelto, no entregues: escribe [bloqueo] al supervisor.\n",
        );
    }
    let (id, dir, base) = (c.id, c.directorio, c.base);
    let entrega = linea_entregar(c.helper, c.root, id, dir);
    // The report already exists when the caller passed its path: the
    // prompt replaces the write-from-scratch wording with the order to
    // complete (or, on a rework, update) that file, in the same lines.
    let reporte_existente = c.report_path.map(|ruta| {
        if c.report_is_filled {
            format!(
                "el reporte ya está creado y lleno en {ruta}: actualiza lo que cambió, \
                 no empieces de nuevo ni cambies los ids de los puntos ni los títulos"
            )
        } else {
            format!(
                "el reporte ya está creado en {ruta}: léelo y edita solo las celdas y \
                 marcas pendientes, sin reescribir el archivo ni cambiar los ids de los \
                 puntos ni los títulos"
            )
        }
    });
    let accion_reporte = match &reporte_existente {
        Some(f) => format!(
            "{f}, citando ese SHA, y regístralo antes de declarar reported (entregar \
             rechaza un reporte que falte o no cite el SHA)"
        ),
        None => "escribe el reporte en gestión citando ese SHA y regístralo antes de \
                 declarar reported (entregar rechaza un reporte que falte o no cite el SHA)"
            .to_string(),
    };
    let accion_solo_lectura = match &reporte_existente {
        Some(f) => {
            let capital = format!("{}{}", f[..1].to_uppercase(), &f[1..]);
            format!("{capital} y avísale al supervisor con su ruta")
        }
        None => "Escribe el reporte en gestión y avísale al supervisor con su ruta".to_string(),
    };
    let mapas = linea_mapas(c.mapas);
    let dudas = linea_dudas(c.dudas);
    match c.solo_lectura {
        Some(cerrar) => texto.push_str(&format!(
            "\n\nTicket de solo lectura ({id}): lee en {dir}, base {base}. \
             No hagas commit, push, PR, merge ni preview, y no edites el código. {accion_solo_lectura}; \
             él lo verifica y cierra con:\n{cerrar}\n\
             Los stashes se comparten entre worktrees: no los uses.\n"
        )),
        None => texto.push_str(&format!(
            "\n\nEntrega aislada obligatoria ({id}): trabaja en {dir} sobre {rama}, base {base}. \
             El checkout principal es compartido. Haz commit de los archivos de tu ticket, {accion}:\n{entrega}\n\
             No saques capturas ni verifiques con login: lo que necesite sesión va en `## Qué mirar con sesión` \
             del reporte y el supervisor lo muestra al dueño. No hagas push, PR, merge ni preview; conserva tu worktree. \
             Los stashes se comparten entre worktrees: no los uses.\n\
             Agrupa tu trabajo por turnos: lecturas, búsquedas y ediciones independientes van juntas en un mismo \
             turno, con llamadas en paralelo donde el harness lo permita.\n\
             Ahorro (12-12): no escribas texto entre herramientas, nadie lo lee; tu salida es el commit, el \
             reporte y el aviso. Corre los tests de lo que tocaste mientras iteras, pero no los repitas «para la \
             evidencia»: cuando el commit está listo, haz un solo `{entrega}` y declara reported. \
             No subas el timeout: lo que pase de ~2 min (`entregar`, tests, clippy) va solo al segundo plano; \
             sigue con lo que no dependa del resultado (reporte, siguiente edición) y, si no queda nada, \
             termina el turno: la sesión se reanuda con el resultado. La ranura pesada ya serializa. \
             {lectura}\n\
             {mapas}{dudas}",
            rama = c.rama,
            accion = accion_reporte,
            lectura = LECTURA_ACOTADA,
        )),
    }
    texto
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// The delivery line is the helper as given, typed once: the helper
    /// already carries its interpreter, so a `python3` prefix doubled it.
    #[test]
    fn the_delivery_command_is_the_native_helper_without_a_python_prefix() {
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains("\n/s/bin/relay dev_worktree entregar /g/inbox --pedido T--PM-a--1"),
            "{texto}"
        );
        assert!(!texto.contains("python3"), "{texto}");
    }

    /// ENTREGAR-UNA-VEZ: the prompt shows the exact `entregar` line, order
    /// and HEAD already filled as a copy-pasteable command, so `uso:` errors
    /// cannot happen (the base is known at launch but delivering it would
    /// always refuse as "not the new HEAD", hence `rev-parse HEAD`).
    #[test]
    fn the_delivery_lines_carry_the_exact_runnable_command() {
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains(
                "/s/bin/relay dev_worktree entregar /g/inbox \
                 --pedido T--PM-a--1 --commit $(git -C /w rev-parse HEAD)"
            ),
            "{texto}"
        );
        // ENTREGAR-UNA-PASADA: one `entregar` when the commit is ready;
        // `--revisar`/`--probar` stay available but the prompt no longer
        // asks for those extra passes.
        assert!(!texto.contains("--revisar"), "{texto}");
        assert!(!texto.contains("--probar"), "{texto}");
        assert!(texto.contains("haz un solo"), "{texto}");
        assert!(!texto.contains("--commit <SHA>"), "{texto}");
    }

    /// PROMPT-ENTREGAR-EXACTO: `armar` renders the shared builder's line
    /// (the same one `auto.rs` writes into the auto prompt), and the
    /// builder's no-worktree variant stays runnable from the dev's cwd.
    #[test]
    fn armar_renders_the_shared_delivery_line_builder() {
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let linea = linea_entregar(c.helper, c.root, c.id, c.directorio);
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(texto.contains(&linea), "{texto}");
        assert!(!texto.contains(&format!("{linea} --revisar")), "{texto}");
        assert!(!texto.contains(&format!("{linea} --probar")), "{texto}");
        assert_eq!(
            linea_entregar("/s/bin/relay dev_worktree", "/g/inbox", "T--PM-a--1", ""),
            "/s/bin/relay dev_worktree entregar /g/inbox \
             --pedido T--PM-a--1 --commit $(git rev-parse HEAD)"
        );
        assert_eq!(
            linea_entregar("/s/bin/relay dev_worktree", "/g/inbox", "", ""),
            "/s/bin/relay dev_worktree entregar /g/inbox --commit $(git rev-parse HEAD)"
        );
    }

    /// The read guidance is one line, verbatim from
    /// `references/prompts.md` (LECTURA-ACOTADA): search first, then read
    /// the range. The nucleus enforces it in every harness.
    #[test]
    fn the_launch_prompt_guides_bounded_reads_in_one_line() {
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(texto.contains(LECTURA_ACOTADA), "{texto}");
    }

    /// CON-2: the code-side bounded-read line and the canonical fenced
    /// line in `references/prompts.md` are the same text; editing either
    /// without the other fails here instead of drifting silently.
    #[test]
    fn the_bounded_read_line_equals_the_canonical_line_in_prompts_md() {
        let ruta =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../references/prompts.md");
        let md = std::fs::read_to_string(&ruta).expect("prompts.md");
        let seccion = md
            .split("## Canonical one-liners (LECTURA-ACOTADA)")
            .nth(1)
            .expect("seccion LECTURA-ACOTADA");
        let mut lineas = seccion.lines();
        lineas
            .by_ref()
            .find(|l| l.trim() == "```")
            .expect("apertura de la cerca canonica");
        let canonica = lineas.next().expect("linea canonica");
        assert_eq!(canonica, LECTURA_ACOTADA);
    }

    /// The ticket's point list reaches the dev with the table it must fill.
    #[test]
    fn the_ticket_point_list_reaches_the_dev_as_a_criteria_section() {
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: Some("- 1: tabla de criterios\n- C1: el prompt lleva la lista"),
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(texto.contains("## Criterios que debes cubrir"), "{texto}");
        assert!(texto.contains("- 1: tabla de criterios"), "{texto}");
        assert!(texto.contains("- C1: el prompt lleva la lista"), "{texto}");
        assert!(texto.contains("## Criterios"), "{texto}");
        assert!(texto.contains("fuera: <motivo>"), "{texto}");
    }

    /// Without points the prompt carries no criteria section.
    #[test]
    fn without_points_the_prompt_carries_no_criteria_section() {
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(!texto.contains("Criterios que debes cubrir"), "{texto}");
    }

    fn contexto_base() -> Contexto<'static> {
        Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        }
    }

    /// The epic results the ticket contributes to reach the dev verbatim,
    /// with how to use them (scope is the ticket's; note a contradiction).
    #[test]
    fn the_epic_results_reach_the_dev_with_how_to_use_them() {
        let mut c = contexto_base();
        c.resultados = Some(
            "- SINT-R1: Primera condición sintética con informe | adjunto\n\
             - SINT-R9: no encontrado en la `## Resultados` de la épica",
        );
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains("## Resultados de la épica que cubre este ticket"),
            "{texto}"
        );
        assert!(
            texto.contains("- SINT-R1: Primera condición sintética con informe | adjunto"),
            "{texto}"
        );
        assert!(
            texto.contains("- SINT-R9: no encontrado en la `## Resultados` de la épica"),
            "un id que no existe se nombra, no detiene: {texto}"
        );
        assert!(
            texto.contains("puede cubrir solo una parte del resultado"),
            "{texto}"
        );
        assert!(
            texto.contains("anótalo en tu reporte citando las dos frases"),
            "{texto}"
        );
        // Arming an already-armed prompt (rework relaunched at launch)
        // never duplicates the section.
        let otra_vez = armar(&texto, &c);
        assert_eq!(
            otra_vez
                .matches("## Resultados de la épica que cubre este ticket")
                .count(),
            1,
            "{otra_vez}"
        );
    }

    /// Without the header (or with a blank section) the prompt is the
    /// same byte for byte as without the field at all.
    #[test]
    fn without_results_the_prompt_is_byte_identical() {
        let sin = contexto_base();
        let mut vacio = contexto_base();
        vacio.resultados = Some("  \n");
        assert_eq!(
            armar("TO: dev-T\n\nhaz T\n", &sin),
            armar("TO: dev-T\n\nhaz T\n", &vacio)
        );
    }

    /// DEV-LARGO-EN-BACKGROUND: the one-shot dev is told not to raise the
    /// timeout; work past ~2 min goes only to the background and the turn
    /// may end — the session resumes with the result.
    #[test]
    fn the_launch_prompt_sends_long_work_to_the_background() {
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            !texto.contains("espera su resultado en el mismo turno"),
            "{texto}"
        );
        assert!(texto.contains("No subas el timeout"), "{texto}");
        assert!(texto.contains("va solo al segundo plano"), "{texto}");
    }

    /// The launcher creates the report before `armar`: the prompt names
    /// its absolute path and orders completing it in place, instead of
    /// writing a new report over it. Same wording for a read-only dev.
    #[test]
    fn an_existing_report_is_named_and_completed_in_place() {
        let mut c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: Some("/g/epic-x/reports/T.md"),
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(texto.contains("/g/epic-x/reports/T.md"), "{texto}");
        assert!(
            texto.contains("ya está creado en /g/epic-x/reports/T.md"),
            "{texto}"
        );
        assert!(
            texto.contains("léelo y edita solo las celdas y marcas pendientes"),
            "{texto}"
        );
        assert!(texto.contains("sin reescribir el archivo"), "{texto}");
        assert!(
            texto.contains("ni cambiar los ids de los puntos ni los títulos"),
            "{texto}"
        );
        assert!(!texto.contains("escribe el reporte"), "{texto}");
        assert!(!texto.contains("Escribe el reporte"), "{texto}");
        // Replacing the sentence adds no line to the prompt.
        c.report_path = None;
        let sin_reporte = armar("TO: dev-T\n\nhaz T\n", &c);
        assert_eq!(
            texto.lines().count(),
            sin_reporte.lines().count(),
            "{texto}"
        );
        c.report_path = Some("/g/epic-x/reports/T.md");
        c.solo_lectura = Some("cerrar T");
        let solo = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            solo.contains("ya está creado en /g/epic-x/reports/T.md"),
            "{solo}"
        );
        assert!(!solo.contains("Escribe el reporte"), "{solo}");
    }

    /// On a rework the report exists already filled: the prompt orders
    /// updating what changed, not starting over.
    #[test]
    fn a_rework_prompt_orders_updating_the_filled_report() {
        let devolucion = Devolucion {
            pedido: "T--PM-a--0",
            por: "PM-a",
            causa: "revision-calidad",
            fecha: "2026-12-22T10:00:00+00:00",
            motivo: "falta evidencia",
            sha: "abc1234",
        };
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: Some("/g/epic-x/reports/T.md"),
            report_is_filled: true,
            mapas: None,
            dudas: 0,
            devoluciones: &[devolucion],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains("ya está creado y lleno en /g/epic-x/reports/T.md"),
            "{texto}"
        );
        assert!(texto.contains("actualiza lo que cambió"), "{texto}");
        assert!(texto.contains("no empieces de nuevo"), "{texto}");
        assert!(!texto.contains("celdas y marcas pendientes"), "{texto}");
        assert!(!texto.contains("escribe el reporte"), "{texto}");
    }

    /// Without a created report (creation failed) the prompt keeps
    /// today's write-the-report wording.
    #[test]
    fn without_an_existing_report_the_prompt_keeps_the_write_wording() {
        let c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains("escribe el reporte en gestión citando ese SHA"),
            "{texto}"
        );
        assert!(!texto.contains("ya está creado"), "{texto}");
    }

    fn contexto_con_mapa(mapas: Option<&relay_config::proyecto::MapasCfg>) -> Contexto<'_> {
        Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: None,
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas,
            dudas: 0,
            devoluciones: &[],
        }
    }

    /// With `[entrega.mapas]` declared, the common block asks once to
    /// orient before the first edit and to review the diff after the
    /// last change, with the project's own commands (here invented, so
    /// no tool name can be hardcoded), and says text-only changes do
    /// not need it and nobody is asked to paste the outputs.
    #[test]
    fn with_declared_maps_the_prompt_asks_to_orient_and_review_the_diff_once() {
        let cfg = relay_config::proyecto::MapasCfg {
            orientar: vec!["herramienta-sintetica --orientar".into()],
            diff: vec!["herramienta-sintetica --diff main".into()],
            ..Default::default()
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &contexto_con_mapa(Some(&cfg)));
        assert_eq!(
            texto
                .matches("Antes de la primera edición de cada archivo de código que ya existía")
                .count(),
            1,
            "{texto}"
        );
        assert!(
            texto.contains("herramienta-sintetica --orientar <archivo>"),
            "{texto}"
        );
        assert!(
            texto.contains("después del último cambio, revisa el diff contra main"),
            "{texto}"
        );
        assert!(
            texto.contains("herramienta-sintetica --diff main"),
            "{texto}"
        );
        assert_eq!(texto.matches("herramienta-sintetica").count(), 2, "{texto}");
        assert!(texto.contains("solo de texto"), "{texto}");
        assert!(texto.contains("nadie pide pegar las salidas"), "{texto}");
        assert!(texto.contains("Entrega aislada obligatoria"), "{texto}");
    }

    /// Without `diff` only the orientation query is asked.
    #[test]
    fn without_diff_the_prompt_asks_only_to_orient() {
        let cfg = relay_config::proyecto::MapasCfg {
            orientar: vec!["herramienta-sintetica --orientar".into()],
            ..Default::default()
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &contexto_con_mapa(Some(&cfg)));
        assert!(
            texto.contains("herramienta-sintetica --orientar <archivo>"),
            "{texto}"
        );
        assert!(!texto.contains("--diff main"), "{texto}");
        assert!(texto.contains("solo de texto"), "{texto}");
        assert!(texto.contains("nadie pide pegar las salidas"), "{texto}");
    }

    /// Without `[entrega.mapas]` (or with an empty section) the prompt
    /// is identical: no map step at all.
    #[test]
    fn without_declared_maps_the_prompt_is_unchanged() {
        let sin_seccion = armar("TO: dev-T\n\nhaz T\n", &contexto_con_mapa(None));
        let vacia = relay_config::proyecto::MapasCfg::default();
        let con_vacia = armar("TO: dev-T\n\nhaz T\n", &contexto_con_mapa(Some(&vacia)));
        assert_eq!(sin_seccion, con_vacia);
        assert!(!sin_seccion.contains("consulta el mapa"), "{sin_seccion}");
        assert!(!sin_seccion.contains("solo de texto"), "{sin_seccion}");
    }

    /// An approved mockup travels with the dev prompt by its route under
    /// the gestion; without one the prompt names no mockup.
    #[test]
    fn the_prompt_names_the_approved_maqueta_route() {
        let mut c = Contexto {
            id: "T--PM-a--1",
            ticket: "T",
            pm: "PM-a",
            root: "/g/inbox",
            project: "/p",
            gestion: "/g",
            directorio: "/w",
            rama: "dev/T",
            base: "main",
            helper: "/s/bin/relay dev_worktree",
            area: None,
            puntos: None,
            resultados: None,
            maqueta: Some("maquetas/ejemplo.html"),
            solo_lectura: None,
            report_path: None,
            report_is_filled: false,
            mapas: None,
            dudas: 0,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains("Maqueta aprobada: /g/maquetas/ejemplo.html"),
            "{texto}"
        );
        c.maqueta = None;
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(!texto.contains("Maqueta aprobada"), "{texto}");
    }

    /// DUDAS-ANTES-DE-ENTREGAR: with `dudas = N` the delivery block asks
    /// once, before the final commit, to note and test up to N concrete
    /// failure situations, and to leave them in the report's `## Dudas`
    /// (one line each, with its result; «Ninguna» is valid).
    #[test]
    fn with_dudas_the_prompt_asks_to_note_and_test_them_once_before_committing() {
        let mut c = contexto_con_mapa(None);
        c.dudas = 3;
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert_eq!(texto.matches("situaciones concretas").count(), 1, "{texto}");
        assert!(texto.contains("Antes del commit final"), "{texto}");
        assert!(texto.contains("hasta 3 situaciones concretas"), "{texto}");
        assert!(texto.contains("si falla, corrige"), "{texto}");
        assert!(texto.contains("no toques código"), "{texto}");
        assert!(texto.contains("`## Dudas`"), "{texto}");
        assert!(texto.contains("corregida: <test>"), "{texto}");
        assert!(texto.contains("no se reprodujo"), "{texto}");
        assert!(texto.contains("límite aceptado"), "{texto}");
        assert!(
            texto.contains("«Ninguna» es una respuesta válida"),
            "{texto}"
        );
    }

    /// Without the key (or with `0`) the prompt carries no doubt
    /// instruction at all and ends exactly where it ended before.
    #[test]
    fn without_dudas_the_prompt_is_unchanged() {
        let mut c = contexto_con_mapa(None);
        let sin_clave = armar("TO: dev-T\n\nhaz T\n", &c);
        c.dudas = 0;
        let con_cero = armar("TO: dev-T\n\nhaz T\n", &c);
        assert_eq!(sin_clave, con_cero);
        assert!(!sin_clave.contains("## Dudas"), "{sin_clave}");
        assert!(!sin_clave.contains("situaciones concretas"), "{sin_clave}");
        assert!(
            sin_clave.ends_with("lee solo el rango que necesites (`offset`/`limit`).\n"),
            "{sin_clave}"
        );
    }

    /// A read-only ticket never receives the doubt instruction, even
    /// with `dudas` set.
    #[test]
    fn a_read_only_prompt_never_asks_for_dudas() {
        let mut c = contexto_con_mapa(None);
        c.dudas = 3;
        c.solo_lectura = Some("cerrar T");
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(texto.contains("solo lectura"), "{texto}");
        assert!(!texto.contains("## Dudas"), "{texto}");
        assert!(!texto.contains("situaciones concretas"), "{texto}");
    }
}
