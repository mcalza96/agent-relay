//! The dev prompt the launcher hands to the harness (RUST-91A-LANZADOR L3):
//! ports the text half of `launch._launch_entry` (close block, path
//! rewrites, isolated-delivery or read-only instructions). Pure: every path
//! and command comes from the caller.

use std::path::Path;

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
    /// `relay inbox send --to PM ...` as the dev must type it.
    pub aviso_pm: &'a str,
    /// The `dev_worktree` helper invocation.
    pub helper: &'a str,
    /// Absolute path of `references/pr-preview.md`.
    pub ref_preview: &'a str,
    /// `Some(close command)` for a read-only ticket.
    pub solo_lectura: Option<&'a str>,
}

fn tiene_cierre(texto: &str, pm: &str) -> bool {
    (texto.contains("inbox send") || texto.contains("inbox.py send"))
        && texto.contains(&format!("--to {pm}"))
}

fn es_palabra(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `_rutas_de_gestion`: a relative `head/rest` whose head is a gestion
/// folder absent from the worktree becomes absolute under gestion.
fn rutas_de_gestion(texto: &str, gestion: &str, worktree: &str) -> String {
    let cs: Vec<char> = texto.chars().collect();
    let mut out = String::with_capacity(texto.len());
    let mut i = 0;
    while i < cs.len() {
        let previo_libre = i == 0 || {
            let p = cs[i - 1];
            !(es_palabra(p) || matches!(p, '/' | '.' | '~' | ':' | '-'))
        };
        if previo_libre && (cs[i].is_ascii_alphanumeric() || cs[i] == '_') {
            let mut j = i + 1;
            while j < cs.len() && (es_palabra(cs[j]) || matches!(cs[j], '.' | '-')) {
                j += 1;
            }
            if j < cs.len() && cs[j] == '/' {
                let cabeza: String = cs[i..j].iter().collect();
                let mut k = j + 1;
                while k < cs.len() && !(cs[k].is_whitespace() || "`'\")]".contains(cs[k])) {
                    k += 1;
                }
                let ruta: String = cs[i..k].iter().collect();
                if Path::new(gestion).join(&cabeza).is_dir()
                    && !Path::new(worktree).join(&cabeza).exists()
                {
                    out.push_str(&format!("{}/{ruta}", gestion.trim_end_matches('/')));
                } else {
                    out.push_str(&ruta);
                }
                i = k;
                continue;
            }
        }
        out.push(cs[i]);
        i += 1;
    }
    out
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

/// The prompt as the dev receives it.
#[must_use]
pub fn armar(crudo: &str, c: &Contexto) -> String {
    let mut texto = if tiene_cierre(crudo, c.pm) {
        crudo.to_string()
    } else {
        format!(
            "{}\n\n5. Tell the PM: `{}`.\n",
            crudo.trim_end(),
            c.aviso_pm
        )
    };
    texto = al_worktree(&texto, c.root, c.project, c.directorio);
    texto = rutas_de_gestion(&texto, c.gestion, c.directorio);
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
             del reporte y el PO lo muestra al dueño. No hagas push, PR ni merge. El PM verifica, sube la rama y \
             abre el PR; el PO presenta localhost con los cambios al dueño y autoriza/ejecuta el merge. \
             El PO registra PR/preview mediante {helper} registrar-preview ({preview}). \
             Después ejecuta el cierre único que apaga el preview y retira worktree/rama con gate integrado verde; \
             el dev conserva su worktree hasta ese cierre y no crea previews duplicados. \
             Los stashes se comparten entre worktrees: no los uses.\n",
            rama = c.rama,
            helper = c.helper,
            root = c.root,
            preview = c.ref_preview,
        )),
    }
    texto
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// The delivery line is the helper as given, typed once: the helper
    /// already carries its interpreter, so a `python3` prefix doubled it
    /// («python3 python3 …/scripts/relay.py dev_worktree entregar», 12-12).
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
            aviso_pm: "/s/bin/relay inbox send",
            helper: "/s/bin/relay dev_worktree",
            ref_preview: "--pr N",
            solo_lectura: None,
        };
        let texto = armar("TO: dev-T\n\nhaz T\n", &c);
        assert!(
            texto.contains("\n/s/bin/relay dev_worktree entregar /g/inbox --pedido T--PM-a--1"),
            "{texto}"
        );
        assert!(!texto.contains("python3"), "{texto}");
    }
}
