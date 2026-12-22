//! SKILL-COMANDOS-GENERADOS: la lista de comandos de la skill sale de
//! la tabla única del CLI, con grupo por comando, y ninguna cita
//! `relay <comando>` de la skill puede nombrar un comando inexistente.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_dist::comandos::{self, Grupo};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn raiz() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Cada comando declara nombre, una línea de uso y grupo; sin grupo no
/// hay fila posible (el enum no tiene «sin grupo») y ambos grupos existen.
#[test]
fn todo_comando_declara_nombre_uso_y_grupo() {
    let mut vistos = BTreeSet::new();
    let (mut diarios, mut internos) = (0, 0);
    for comando in comandos::COMANDOS {
        assert!(!comando.nombre.is_empty(), "comando sin nombre");
        assert!(!comando.uso.trim().is_empty(), "{} sin uso", comando.nombre);
        assert!(
            vistos.insert(comando.nombre),
            "comando repetido: {}",
            comando.nombre
        );
        match comando.grupo {
            Grupo::Diario => diarios += 1,
            Grupo::Interno => internos += 1,
        }
    }
    assert_eq!(vistos.len(), comandos::COMANDOS.len(), "nombres únicos");
    assert!(diarios > 0 && internos > 0, "los dos grupos existen");
    // Los que motivaron el ticket, cada uno con su grupo.
    for (nombre, grupo) in [
        ("motor", Grupo::Interno),
        ("gate", Grupo::Interno),
        ("gate_cola", Grupo::Interno),
        ("lanzables", Grupo::Interno),
        ("recursos", Grupo::Interno),
        ("avisos", Grupo::Interno),
        ("request", Grupo::Interno),
        ("sesiones", Grupo::Interno),
        ("init", Grupo::Diario),
        ("update", Grupo::Diario),
        ("verificar", Grupo::Interno),
    ] {
        let c = comandos::COMANDOS
            .iter()
            .find(|c| c.nombre == nombre)
            .unwrap_or_else(|| panic!("falta {nombre}"));
        assert_eq!(c.grupo, grupo, "{nombre}");
    }
}

/// El archivo versionado es exactamente el generado desde la tabla.
#[test]
fn el_archivo_versionado_de_comandos_es_el_generado() {
    let versionado =
        std::fs::read_to_string(raiz().join("references/commands.md")).expect("commands.md");
    assert_eq!(
        versionado,
        comandos::referencia(),
        "regenera con `relay generar`"
    );
}

/// La sección de `SKILL.md` trae solo los de uso diario, entre marcas,
/// generada, y enlaza la referencia completa.
#[test]
fn la_seccion_de_comandos_de_skill_es_la_generada() {
    let skill = std::fs::read_to_string(raiz().join("SKILL.md")).expect("SKILL.md");
    assert_eq!(
        comandos::con_bloque_diario(&skill).expect("bloque entre marcas"),
        skill,
        "el bloque diario versionado es el generado"
    );
    assert!(
        skill.contains("`references/commands.md`"),
        "SKILL.md enlaza references/commands.md"
    );
    let bloque = comandos::bloque_diario();
    assert!(bloque.contains("- `relay panel`"), "{bloque}");
    assert!(
        !bloque.contains("- `relay motor`"),
        "interno en el bloque diario:\n{bloque}"
    );
}

/// Toda cita `relay <comando>` de `SKILL.md`, `references/` y
/// `templates/` existe en el CLI.
#[test]
fn toda_cita_relay_de_la_skill_existe_en_el_cli() {
    let rotas = comandos::verificar_citas(&raiz());
    assert!(rotas.is_empty(), "citas rotas:\n{}", rotas.join("\n"));
}

/// Una cita inventada falla nombrando archivo y línea.
#[test]
fn una_cita_inventada_falla_nombrando_archivo_y_linea() {
    let texto = "## Comandos\n\nCorre `relay inventado` a mano.\n";
    let rotas = comandos::citas_rotas("SKILL.md", texto);
    assert_eq!(rotas.len(), 1, "{rotas:?}");
    assert!(rotas[0].contains("SKILL.md:3"), "{}", rotas[0]);
    assert!(rotas[0].contains("inventado"), "{}", rotas[0]);
    // Y la prosa con la palabra relay no es una cita.
    assert!(comandos::citas_rotas("notas.md", "el argv de relay llega en;\n").is_empty());
}

/// SKILL-CUANDO-USAR: todo comando de uso diario aparece en la tabla
/// «When to run what» de `SKILL.md`, y ningún interno aparece en esa
/// sección (los internos quedan solo en `references/commands.md`).
#[test]
fn todo_comando_diario_esta_en_la_tabla_cuando_usar() {
    let skill = std::fs::read_to_string(raiz().join("SKILL.md")).expect("SKILL.md");
    let inicio = skill
        .find("## When to run what")
        .expect("sección «When to run what» en SKILL.md");
    let resto = &skill[inicio..];
    let fin = resto[1..]
        .find("\n## ")
        .map(|i| i + 1)
        .unwrap_or(resto.len());
    let seccion = &resto[..fin];
    let faltan: Vec<&str> = comandos::COMANDOS
        .iter()
        .filter(|c| c.grupo == Grupo::Diario)
        .filter(|c| !seccion.contains(&format!("relay {}", c.nombre)))
        .map(|c| c.nombre)
        .collect();
    assert!(
        faltan.is_empty(),
        "comandos diarios fuera de la tabla «When to run what»: {}",
        faltan.join(", ")
    );
    let de_mas: Vec<&str> = comandos::COMANDOS
        .iter()
        .filter(|c| c.grupo == Grupo::Interno)
        .filter(|c| seccion.contains(&format!("relay {}", c.nombre)))
        .map(|c| c.nombre)
        .collect();
    assert!(
        de_mas.is_empty(),
        "comandos internos en la tabla «When to run what» (van solo en references/commands.md): {}",
        de_mas.join(", ")
    );
}

/// Punto 3: ni `relay candados` ni `relay auditoria` quedan citados.
#[test]
fn sin_candados_ni_auditoria_citados_en_la_skill() {
    for archivo in ["SKILL.md", "references/gates.md"] {
        let texto = std::fs::read_to_string(raiz().join(archivo)).expect(archivo);
        assert!(!texto.contains("`relay candados`"), "{archivo}");
        assert!(!texto.contains("`relay auditoria`"), "{archivo}");
    }
}
