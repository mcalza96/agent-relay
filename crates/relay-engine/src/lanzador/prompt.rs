//! The dev prompt the launcher hands to the harness: the close block, path
//! rewrites, and read-only instructions. Pure: every path
//! and command comes from the caller.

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
    /// Ready-made `## Mapa del código` body; `None` (or blank) adds nothing.
    pub mapa: Option<&'a str>,
    /// `Some(close command)` for a read-only ticket.
    pub solo_lectura: Option<&'a str>,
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

/// One short batching paragraph (TURNOS-AGRUPADOS): the launcher asks the
/// dev to group independent work in each turn instead of one tool call per
/// turn. Harness-neutral on purpose: it never names a harness, and the
/// nucleus enforces nothing (an unbatched dev is never rejected).
pub const PARRAFO_AGRUPADO: &str = "Agrupa tu trabajo en cada turno: busca primero y lee solo los rangos que necesites; lanza juntas en un turno las lecturas, búsquedas y ediciones independientes que no dependan entre sí, con llamadas en paralelo donde el harness lo permita.";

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

/// The prompt as the dev receives it.
#[must_use]
pub fn armar(crudo: &str, c: &Contexto) -> String {
    let mut texto = crudo.to_string();
    texto = al_worktree(&texto, c.root, c.project, c.directorio);
    texto = relay_config::rutas_de_gestion(&texto, c.gestion, c.directorio);
    if let Some(mapa) = c.mapa.map(str::trim).filter(|m| !m.is_empty()) {
        texto.push_str("\n\n## Mapa del código\n");
        texto.push_str(mapa);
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
            "\nSi al terminar tu HEAD es el SHA devuelto, no entregues: escribe [bloqueo] a tu PM.\n",
        );
    }
    let (id, dir, base) = (c.id, c.directorio, c.base);
    match c.solo_lectura {
        Some(cerrar) => texto.push_str(&format!(
            "\n\nTicket de solo lectura ({id}): lee en {dir}, base {base}. \
             No hagas commit, push, PR, merge ni preview, y no edites el código. Escribe el reporte en gestión \
             y avísale a tu PM con su ruta; el PM lo verifica y cierra con:\n{cerrar}\n\
             Los stashes se comparten entre worktrees: no los uses.\n"
        )),
        None => texto.push_str(&format!(
            "\n\nEntrega aislada obligatoria ({id}): trabaja en {dir} sobre {rama}, base {base}. \
             El checkout principal es compartido. Haz commit de los archivos de tu ticket, escribe el reporte \
             en gestión citando ese SHA y regístralo antes de declarar reported (entregar rechaza un reporte que \
             falte o no cite el SHA):\n{helper} entregar {root} --pedido {id} --commit <SHA>\n\
             No saques capturas ni verifiques con login: lo que necesite sesión va en `## Qué mirar con sesión` \
             del reporte y el PO lo muestra al dueño. No hagas push, PR, merge ni preview; conserva tu worktree. \
             Los stashes se comparten entre worktrees: no los uses.\n\
             Ahorro (12-12): no escribas texto entre herramientas, nadie lo lee; tu salida es el commit, el \
             reporte y el aviso. Corre los tests de lo que tocaste mientras iteras, pero no los repitas «para la \
             evidencia» antes de entregar: `entregar` corre la selección afectada sobre tu commit y su fila del \
             gate es la evidencia. Antes de entregar corre `{helper} entregar {root} --pedido {id} --commit <SHA> \
             --revisar`: lista todas las reglas del reporte que fallan de una vez. \
             Busca primero con `grep -n`, mcview o codegraph, y lee solo el rango que necesites (`offset`/`limit`).\n",
            rama = c.rama,
            helper = c.helper,
            root = c.root,
        )),
    }
    texto.push_str("\n\n");
    texto.push_str(PARRAFO_AGRUPADO);
    texto.push('\n');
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
            mapa: None,
            solo_lectura: None,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains("\n/s/bin/relay dev_worktree entregar /g/inbox --pedido T--PM-a--1"),
            "{texto}"
        );
        assert!(!texto.contains("python3"), "{texto}");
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
            mapa: None,
            solo_lectura: None,
            devoluciones: &[],
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains(
                "Busca primero con `grep -n`, mcview o codegraph, \
                 y lee solo el rango que necesites (`offset`/`limit`)."
            ),
            "{texto}"
        );
    }

    /// The batching paragraph (TURNOS-AGRUPADOS) rides every launch prompt:
    /// one paragraph, harness-neutral, guidance only (never a rejection).
    #[test]
    fn the_launch_prompt_carries_the_batching_paragraph() {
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
            mapa: None,
            solo_lectura: None,
            devoluciones: &[],
        };
        for solo in [None, Some("/s/bin/relay dev_worktree cerrar")] {
            let c = Contexto {
                solo_lectura: solo,
                ..c
            };
            let texto = armar("TO: dev-T\n\nhaz T\n", &c);
            assert!(
                texto.contains("lanza juntas en un turno las lecturas"),
                "{texto}"
            );
            assert!(
                texto.contains("con llamadas en paralelo donde el harness lo permita"),
                "{texto}"
            );
        }
    }
}
