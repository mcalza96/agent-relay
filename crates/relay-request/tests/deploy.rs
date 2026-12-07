//! Hosted deploy status and quota over the fake forge (RUST-66).
//! Replaces `scripts/tests/unit/worktree/test_despliegue.py` and the
//! `_repo` cases of `scripts/tests/test_gh_cuota.py`.
#![allow(clippy::unwrap_used)]

use relay_avisos::obligaciones::epoch_of;
use relay_core::testkit::github::FalsoGitHub;
use relay_request::deploy;
use serde_json::json;

#[test]
fn rate_limited_es_bloqueo_de_cupo() {
    let r = deploy::clasificar(&[json!({"context": "Vercel", "state": "failure",
        "description": "Deployment rate limited — retry in 24 hours."})]);
    assert_eq!(r["estado"], "bloqueado_cupo");
    assert!(r["detalle"].as_str().unwrap().contains("rate limited"));
}

#[test]
fn manda_el_ultimo_status_de_cada_contexto() {
    // GitHub lists them newest first.
    let r = deploy::clasificar(&[
        json!({"context": "Vercel", "state": "success"}),
        json!({"context": "Vercel", "state": "failure", "description": "rate limited"}),
    ]);
    assert_eq!(r["estado"], "desplegado");
}

#[test]
fn fallo_de_build_no_es_cupo() {
    let r = deploy::clasificar(&[
        json!({"context": "Vercel", "state": "failure", "description": "Build failed"}),
    ]);
    assert_eq!(r["estado"], "fallido");
}

#[test]
fn pendiente_y_sin_estado() {
    let pend = deploy::clasificar(&[json!({"context": "Vercel", "state": "pending"})]);
    assert_eq!(pend["estado"], "pendiente");
    assert_eq!(deploy::clasificar(&[])["estado"], "sin_estado");
}

#[test]
fn cuenta_solo_las_ultimas_24h() {
    let ahora = epoch_of("2026-11-10T19:00:00Z").unwrap();
    let deps = [
        json!({"created_at": "2026-11-10T18:34:37Z"}),
        json!({"created_at": "2026-11-09T19:00:01Z"}),
        json!({"created_at": "2026-11-09T18:59:59Z"}),
        json!({"sin_fecha": 1}),
    ];
    assert_eq!(deploy::contar(&deps, ahora), 2);
}

#[test]
fn cerca_desde_el_80_por_ciento() {
    assert_eq!(deploy::evaluar_cupo(79, Some(100))["cerca"], false);
    assert_eq!(deploy::evaluar_cupo(80, Some(100))["cerca"], true);
    assert_eq!(deploy::evaluar_cupo(500, None)["cerca"], false);
}

#[test]
fn tope_por_entorno() {
    assert_eq!(deploy::tope(Some("100")), Some(100));
    assert_eq!(deploy::tope(Some("x")), None);
    assert_eq!(deploy::tope(Some("0")), None);
    assert_eq!(deploy::tope(None), None);
}

#[test]
fn aviso_nombra_el_bloqueo() {
    let bloqueo =
        json!({"estado": "bloqueado_cupo", "contexto": "Vercel", "detalle": "rate limited"});
    assert!(deploy::aviso(&bloqueo)
        .unwrap()
        .contains("integrado sin desplegar"));
    assert_eq!(deploy::aviso(&json!({"estado": "desplegado"})), None);
    let cerca = json!({"ultimas_24h": 90, "tope": 100, "cerca": true});
    assert!(deploy::aviso(&cerca).unwrap().contains("Junta entregas"));
}

#[test]
fn gh_caido_no_tumba_el_flujo() {
    let gh = FalsoGitHub::default().con("repo visto", Ok("o/r"));
    assert_eq!(
        deploy::estado(&gh, "/repo", &"a".repeat(40))["estado"],
        "desconocido"
    );
    assert!(deploy::cupo(&gh, "/repo", 0, None)["ultimas_24h"].is_null());
}

#[test]
fn repo_de_github_sale_del_remoto_sin_repo_view() {
    // No "repo view" answer: calling it would fail the test.
    let gh = FalsoGitHub::default()
        .con("repo visto", Ok("o/r"))
        .con("api repos/o/r/commits/abc/statuses", Ok("[]"));
    assert_eq!(deploy::estado(&gh, "/repo", "abc")["estado"], "sin_estado");
}

#[test]
fn remoto_no_github_mantiene_repo_view() {
    let gh = FalsoGitHub::default()
        .con(
            "repo visto",
            Err("origin no identifica un repositorio owner/name"),
        )
        .con("repo view", Ok("o/r"))
        .con(
            "api repos/o/r/deployments?per_page=100",
            Ok(r#"[{"created_at": "2026-11-10T18:00:00Z"}]"#),
        );
    let ahora = epoch_of("2026-11-10T19:00:00Z").unwrap();
    assert_eq!(
        deploy::cupo(&gh, "/repo", ahora, Some(100))["ultimas_24h"],
        1
    );
}
