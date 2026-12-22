#![allow(clippy::expect_used)]

//! Decisions of the installed skill (RUST-56): unit tests of `relay_dist::skill`.

use relay_dist::entradas::entrada_vigente;
use relay_dist::skill::{
    atender, decidir, destino, md_cambiados, mensaje_binario_viejo, mensaje_retenida, merge_ok,
    texto_actualizada, Causa, Decision, Foto,
};
use serde_json::json;

fn foto() -> Foto {
    Foto {
        head: "a".repeat(40),
        remoto: "f".repeat(40),
        rama: "main".to_string(),
        limpio: true,
        atras: 2,
        adelante: 0,
        esperado: None,
    }
}

#[test]
fn behind_and_clean_advances() {
    assert_eq!(decidir(&foto(), None), Decision::Avanzar);
}

#[test]
fn dirty_checkout_rejects_and_warns() {
    let mut f = foto();
    f.limpio = false;
    let Decision::Rechazo(causa) = decidir(&f, None) else {
        panic!("dirty checkout must reject");
    };
    assert_eq!(causa, Causa::CambiosLocales);
    assert_eq!(
        causa.mensaje(1),
        "[bloqueo] skill atrasada en 1 commits y no se puede avanzar: cambios locales"
    );
}

#[test]
fn diverged_checkout_rejects_and_warns() {
    let mut f = foto();
    f.adelante = 1;
    let Decision::Rechazo(causa) = decidir(&f, None) else {
        panic!("diverged checkout must reject");
    };
    assert_eq!(causa, Causa::Divergencia);
    assert!(causa.mensaje(2).ends_with("divergencia"));
}

#[test]
fn other_branch_rejects_and_warns() {
    let mut f = foto();
    f.rama = "dev/T-1".to_string();
    let Decision::Rechazo(causa) = decidir(&f, None) else {
        panic!("other branch must reject");
    };
    assert_eq!(causa, Causa::OtraRama("dev/T-1".to_string()));
    assert!(causa.mensaje(1).ends_with("otra rama dev/T-1"));
}

#[test]
fn detached_head_names_itself() {
    let mut f = foto();
    f.rama = "HEAD".to_string();
    let Decision::Rechazo(causa) = decidir(&f, None) else {
        panic!("detached head must reject");
    };
    assert!(causa.mensaje(1).ends_with("otra rama detached HEAD"));
}

#[test]
fn current_checkout_runs_quiet() {
    let mut f = foto();
    f.atras = 0;
    f.head = f.remoto.clone();
    assert_eq!(
        decidir(&f, Some(&f.head.clone())),
        Decision::AlDia { recompilar: false }
    );
}

#[test]
fn ahead_without_behind_runs_quiet() {
    let mut f = foto();
    f.atras = 0;
    f.adelante = 2;
    assert_eq!(
        decidir(&f, Some(&f.head.clone())),
        Decision::AlDia { recompilar: false }
    );
}

#[test]
fn stale_binary_head_recompiles_in_place() {
    let mut f = foto();
    f.atras = 0;
    f.head = f.remoto.clone();
    assert_eq!(
        decidir(&f, Some(&"viejo".repeat(8))),
        Decision::AlDia { recompilar: true }
    );
}

#[test]
fn missing_binary_head_recompiles_in_place() {
    let mut f = foto();
    f.atras = 0;
    f.head = f.remoto.clone();
    assert_eq!(decidir(&f, None), Decision::AlDia { recompilar: true });
}

#[test]
fn invoker_branch_is_not_the_skill_branch() {
    // M-2934: the invoker runs from a dev worktree while the installed
    // skill already sits on origin/main: no lag to report, no checkout
    // of someone else's tree to touch.
    let mut f = foto();
    f.rama = "dev/T-1".to_string();
    f.esperado = Some(f.remoto.clone());
    assert_eq!(decidir(&f, None), Decision::AlDia { recompilar: false });
}

#[test]
fn local_main_behind_keeps_rejecting() {
    let mut f = foto();
    f.rama = "dev/T-1".to_string();
    f.esperado = Some("a".repeat(40));
    assert!(matches!(decidir(&f, None), Decision::Rechazo(_)));
}

fn mds(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn without_md_changes_there_is_no_notice() {
    let sha = "f".repeat(40);
    assert_eq!(texto_actualizada(&sha, &[]), "");
    assert_eq!(texto_actualizada(&sha, &md_cambiados("dream.py\n")), "");
}

#[test]
fn skill_md_only_names_skill_md() {
    assert_eq!(
        texto_actualizada(&"f".repeat(40), &mds(&["SKILL.md"])),
        format!(
            "[aviso] skill actualizada a {}: relee SKILL.md",
            "f".repeat(40)
        )
    );
}

#[test]
fn other_md_join_after_skill_md() {
    let sha = "f".repeat(40);
    let mds = md_cambiados("SKILL.md\nreferences/inbox.md\ndream.py\n");
    let texto = texto_actualizada(&sha, &mds);
    assert!(texto.contains("relee SKILL.md y references/inbox.md"));
    assert!(!texto.contains("dream.py"));
}

#[test]
fn diff_filters_orders_and_dedups_md() {
    assert_eq!(
        md_cambiados("b.md\na.txt\nSKILL.md\nb.md\n  \n"),
        vec!["SKILL.md", "b.md"]
    );
    assert!(md_cambiados("").is_empty());
}

#[test]
fn hold_names_both_shas_short() {
    let texto = mensaje_retenida(&"a".repeat(40), &"f".repeat(40));
    assert!(texto.contains(&"a".repeat(12)));
    assert!(texto.contains(&"f".repeat(12)));
    assert!(texto.contains("`relay skill_al_dia --forzar`"));
}

#[test]
fn stale_binary_warns_with_first_line() {
    assert_eq!(
        mensaje_binario_viejo("cargo build: falló\nsegunda línea"),
        "binario de la skill viejo: cargo build: falló"
    );
    assert_eq!(
        mensaje_binario_viejo(""),
        "binario de la skill viejo: falló"
    );
}

fn fila(sha: &str, etapa: &str, resultado: &str, ticket: &str, pr: u64) -> serde_json::Value {
    json!({"sha": sha, "etapa": etapa, "resultado": resultado, "ticket": ticket, "pr": pr})
}

#[test]
fn forced_reaches_origin_main() {
    let (dest, retenida) = destino(
        &"a".repeat(40),
        &"f".repeat(40),
        true,
        &["b".repeat(40)],
        &[],
    );
    assert_eq!((dest, retenida), ("f".repeat(40), None));
}

#[test]
fn without_source_project_everything_is_p1() {
    let (dest, retenida) = destino(&"a".repeat(40), &"f".repeat(40), false, &[], &[]);
    assert_eq!((dest, retenida), ("f".repeat(40), None));
}

#[test]
fn green_head_advances_without_hold() {
    let f = "f".repeat(40);
    let filas = vec![fila(&f, "mergear", "ok", "T-1", 1)];
    let (dest, retenida) = destino(&"a".repeat(40), &f, false, std::slice::from_ref(&f), &filas);
    assert_eq!((dest, retenida), (f, None));
}

#[test]
fn green_tree_before_main_holds_the_notice() {
    let (b, f) = ("b".repeat(40), "f".repeat(40));
    let filas = vec![
        fila(&b, "mergear", "ok", "T-1", 1),
        fila(&f, "mergear", "error", "T-2", 2),
    ];
    let (dest, retenida) = destino(&"a".repeat(40), &f, false, &[f.clone(), b.clone()], &filas);
    assert_eq!(dest, b);
    assert_eq!(retenida, Some(b));
}

#[test]
fn direct_merge_without_a_row_never_counts() {
    let f = "f".repeat(40);
    let (dest, retenida) = destino(&"a".repeat(40), &f, false, std::slice::from_ref(&f), &[]);
    assert_eq!((dest, retenida), ("a".repeat(40), Some("a".repeat(40))));
}

#[test]
fn incremental_merge_advances_to_that_commit_without_hold() {
    let f = "f".repeat(40);
    let filas = vec![fila(&f, "mergear", "ok-incremental", "T-1", 1)];
    let (dest, retenida) = destino(&"a".repeat(40), &f, false, std::slice::from_ref(&f), &filas);
    assert_eq!((dest, retenida), (f, None));
}

#[test]
fn red_merge_row_still_holds() {
    let f = "f".repeat(40);
    let filas = vec![fila(&f, "mergear", "rojo", "T-1", 1)];
    let (dest, retenida) = destino(&"a".repeat(40), &f, false, std::slice::from_ref(&f), &filas);
    assert_eq!((dest, retenida), ("a".repeat(40), Some("a".repeat(40))));
}

#[test]
fn delivery_stage_row_does_not_enable_the_skill() {
    let f = "f".repeat(40);
    let filas = vec![fila(&f, "entrega", "ok-incremental", "T-1", 1)];
    assert!(!merge_ok(&filas, &f));
    let (dest, retenida) = destino(&"a".repeat(40), &f, false, std::slice::from_ref(&f), &filas);
    assert_eq!((dest, retenida), ("a".repeat(40), Some("a".repeat(40))));
}

#[test]
fn inherited_reds_do_not_pass_on_a_total_row() {
    let b = "b".repeat(40);
    let filas = vec![
        fila(&b, "mergear", "rojo", "T-1", 7),
        json!({"sha": "x", "etapa": "mergear-total", "resultado": "ok", "ticket": "T-1", "pr": 7}),
    ];
    assert!(!merge_ok(&filas, &b));
}

#[test]
fn total_row_of_another_pr_does_not_cover() {
    let b = "b".repeat(40);
    let filas = vec![
        fila(&b, "mergear", "rojo", "T-1", 7),
        json!({"sha": "x", "etapa": "mergear-total", "resultado": "ok", "ticket": "T-9", "pr": 9}),
    ];
    assert!(!merge_ok(&filas, &b));
}

#[test]
fn failed_advance_names_the_detail_once() {
    // SKILL-AL-DIA-2 semilla: el avance fallido avisa con la causa del efecto.
    let causa = Causa::NoAvanza("git merge --ff-only: fatal".to_string());
    assert_eq!(
        causa.corta(),
        "no se pudo avanzar: git merge --ff-only: fatal"
    );
    assert_eq!(
        causa.mensaje(1),
        "[bloqueo] skill atrasada en 1 commits y no se puede avanzar: \
         no se pudo avanzar: git merge --ff-only: fatal"
    );
}

#[test]
fn total_row_does_not_advance_newest_green_tree() {
    // No production code writes `mergear-total` any more: the row is ignored.
    let (nuevo, viejo) = ("c".repeat(40), "b".repeat(40));
    let filas = vec![
        fila(&nuevo, "mergear", "rojo", "RUST-22A", 1024),
        json!({"etapa": "mergear-total", "ticket": "RUST-22A", "pr": 1024, "resultado": "ok"}),
        fila(&viejo, "mergear", "error", "X", 1022),
    ];
    let (dest, retenida) = destino(
        &"a".repeat(40),
        &nuevo,
        false,
        &[nuevo.clone(), viejo.clone()],
        &filas,
    );
    assert_eq!((dest, retenida), ("a".repeat(40), Some("a".repeat(40))));
}

#[test]
fn cambio_ajeno_requires_a_clean_diff_avoiding_loaded_modules() {
    let ajeno = |cargados: &[&str], diff: &str, ok: bool| {
        atender(&json!({
            "op": "skill.cambio_ajeno",
            "cargados": cargados, "diff": diff, "ok": ok,
        }))
        .expect("op")
        .get("ajeno")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    };
    // The Python bridge (`core/installation.py::cambio_ajeno`) gathered the
    // loaded modules and the `git diff`; the decision stays fail-closed.
    assert!(ajeno(&["a.py", "b.py"], "c.py\nd.py", true));
    assert!(!ajeno(&["a.py", "b.py"], "b.py\nc.py", true));
    assert!(!ajeno(&["a.py"], "c.py", false));
}

#[test]
fn vigentes_batch_mixes_project_and_plain() {
    assert!(entrada_vigente(
        Some("ruido\nVer .agent-relay/README.md (agente).\n"),
        "otro",
        true,
        "Ver .agent-relay/README.md (agente)."
    ));
    assert!(!entrada_vigente(None, "x", false, "puntero"));
    assert!(entrada_vigente(Some(" hola \n"), "hola", false, "puntero"));
    assert!(!entrada_vigente(Some("cambio"), "hola", false, "puntero"));
    assert!(!entrada_vigente(Some(""), "hola", true, "puntero"));
}
