//! Freeze rules read from `decisiones/*.md` (`contexto::congelamientos`).

use relay_engine::contexto::congelamientos;

#[test]
fn a_line_with_a_multibyte_char_at_the_prefix_cut_does_not_panic() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let decisiones = dir.path().join("decisiones");
    std::fs::create_dir_all(&decisiones).unwrap_or_else(|e| panic!("mkdir: {e}"));
    // `Estadoñ` puts byte 7 inside `ñ`: slicing `[..7]` used to panic the planner.
    let texto = "Estadoñ: nada\nEstado: vigente\ncongela: scripts/a.py\ncongela-dueño: T-1\n";
    std::fs::write(decisiones.join("M-1.md"), texto).unwrap_or_else(|e| panic!("write: {e}"));
    let reglas = congelamientos(dir.path());
    assert_eq!(reglas.len(), 1);
    assert_eq!(reglas[0].globs, vec!["scripts/a.py".to_string()]);
    assert!(reglas[0].exentos.contains("T-1"));
}
