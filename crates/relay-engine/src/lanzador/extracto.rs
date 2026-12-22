//! El extracto para devs dentro del prompt de lanzamiento
//! (SKILL-DEV-EXTRACTO): el archivo que dejó `relay generar` en
//! `.agent-relay/` cuando existe, si no el mismo generador sobre la skill
//! instalada. Un extracto ausente o sucio nunca frena un lanzamiento.

use relay_dist::extracto;
use std::path::Path;

/// Texto del extracto para este lanzamiento, o `None` si ninguna fuente da
/// uno limpio (sin nombrar la skill completa).
#[must_use]
pub fn del_lanzamiento(project: Option<&Path>, skill: &Path) -> Option<String> {
    let del_proyecto = project
        .and_then(|p| std::fs::read_to_string(p.join(".agent-relay").join(extracto::ARCHIVO)).ok());
    del_proyecto
        .filter(|texto| limpio(texto))
        .or_else(|| extracto::dev(skill).ok().filter(|texto| limpio(texto)))
}

fn limpio(texto: &str) -> bool {
    !texto.trim().is_empty() && extracto::nombre_vetado(texto).is_none()
}

/// El prompt del dev con el extracto al final: el único punto que compone
/// los dos textos, y el candado se prueba sobre su salida. Con extracto, la
/// instrucción de leer la skill completa se va con él (el extracto la
/// reemplaza); sin extracto el prompt queda intacto y el dev puede leerla.
#[must_use]
pub fn con_extracto(crudo: &str, extracto: Option<&str>) -> String {
    match extracto.map(str::trim).filter(|e| !e.is_empty()) {
        Some(extracto) => format!("{}\n\n{extracto}", extracto::sin_punteros(crudo).trim_end()),
        None => crudo.to_string(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod pruebas {
    use super::*;

    /// The project's generated file wins; without it, the skill generates
    /// the same extract.
    #[test]
    fn usa_el_archivo_del_proyecto_y_si_no_la_skill() {
        let proyecto = tempfile::tempdir().expect("proyecto");
        let skill = tempfile::tempdir().expect("skill");
        std::fs::create_dir_all(proyecto.path().join(".agent-relay")).expect("mkdir");
        std::fs::write(
            proyecto.path().join(".agent-relay").join(extracto::ARCHIVO),
            "# Extracto para devs\n\n## Entrega\n\nDel proyecto.\n",
        )
        .expect("archivo");
        let texto = del_lanzamiento(Some(proyecto.path()), skill.path()).expect("extracto");
        assert!(texto.contains("Del proyecto."), "{texto}");

        std::fs::remove_file(proyecto.path().join(".agent-relay").join(extracto::ARCHIVO))
            .expect("rm");
        std::fs::create_dir_all(skill.path().join("references")).expect("mkdir");
        std::fs::write(
            skill.path().join("references/rules.md"),
            "## The thirteen rules\n\n1. **Evidencia.** Literal.\n2. **x**\n3. **x**\n4. **x**\n5. **x**\n6. **Tests.** Rápidos.\n7. **x**\n8. **Uno.** Un encargo.\n9. **x**\n10. **x**\n11. **x**\n12. **x**\n13. **Orientar.** mcview.\n",
        )
        .expect("rules");
        for (archivo, titulo) in [
            ("references/file-mode.md", "Dev: commit y entrega"),
            ("references/traceability.md", "2. The logbook"),
            ("references/evidence.md", "Report format (the dev)"),
            ("references/evidence.md", "Evidencia visual"),
            ("references/gates.md", "Forbidden tests"),
            (
                "references/test-speed.md",
                "Protocol: unit and integration tests",
            ),
            ("references/test-speed.md", "Run once, then filter"),
            ("references/test-speed.md", "Don't repeat, don't poll"),
        ] {
            let ruta = skill.path().join(archivo);
            std::fs::create_dir_all(ruta.parent().unwrap_or(skill.path())).expect("mkdir");
            let previo = std::fs::read_to_string(&ruta).unwrap_or_default();
            std::fs::write(ruta, format!("{previo}## {titulo}\n\nCuerpo.\n")).expect("ref");
        }
        let texto = del_lanzamiento(Some(proyecto.path()), skill.path()).expect("de la skill");
        assert!(texto.contains("mcview"), "{texto}");
    }

    /// A file that names the full skill is not used, and neither is an empty
    /// generation.
    #[test]
    fn un_archivo_que_nombra_la_skill_no_entra_al_prompt() {
        let proyecto = tempfile::tempdir().expect("proyecto");
        let skill = tempfile::tempdir().expect("skill");
        std::fs::create_dir_all(proyecto.path().join(".agent-relay")).expect("mkdir");
        std::fs::write(
            proyecto.path().join(".agent-relay").join(extracto::ARCHIVO),
            "Lee SKILL.md antes de empezar.\n",
        )
        .expect("archivo");
        assert_eq!(del_lanzamiento(Some(proyecto.path()), skill.path()), None);
        assert_eq!(del_lanzamiento(None, skill.path()), None);
    }

    /// The lock, at the composition point: the dev prompt with the real
    /// extract never names the full skill, even when the PM's prompt did.
    #[test]
    fn el_prompt_con_extracto_no_nombra_la_skill_completa() {
        let skill = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let extracto = relay_dist::extracto::dev(&skill).expect("extracto de la skill");
        let crudo = "TO: dev-T\n\nhaz T\n\nLee las reglas en /s/SKILL.md y /s/references/prompts.md antes de empezar.";
        let prompt = con_extracto(crudo, Some(&extracto));
        assert_eq!(
            relay_dist::extracto::nombre_vetado(&prompt),
            None,
            "{prompt}"
        );
        assert!(prompt.starts_with("TO: dev-T\n\nhaz T"), "{prompt}");
        // Sin extracto no se toca el prompt: el dev todavía puede leer la skill.
        assert_eq!(con_extracto(crudo, None), crudo);
    }
}
