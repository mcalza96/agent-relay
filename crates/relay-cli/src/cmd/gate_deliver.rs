//! `relay gate deliver` and `relay gate full` (GATE-DELIVER-NATIVE,
//! GATE-FULL-NATIVE): the delivery selection and the full suite, native.
//!
//! Both run over the head in a clean tree (temporary or warm) and record one
//! row in `<gestion>/.sesiones/gates.jsonl`. `full` takes `--stage`,
//! `--reason` and `--regate`; a tree already green records a `cache` row.
//! The run output goes to stdout; `--out FILE` receives the outcome as JSON.
//! Exit: 0 green, 1 red, 3 timeout, 4 no results, 2 usage or configuration.

use relay_gate::delivery::{self, FullRequest, Outcome, Request};
use relay_git::arbol::GitCli;
use std::path::PathBuf;

const USAGE: &str = "usage: relay gate deliver --project DIR --gestion DIR --head SHA \
[--base REF] [--ticket ID] [--pr N] [--gate-base SHA] [--class C] [--wait S] [--sha-dev SHA] [--out FILE]
       relay gate full --project DIR --gestion DIR --head SHA [--stage S] [--reason R] [--regate R] \
[--ticket ID] [--pr N] [--gate-base REF] [--class C] [--wait S] [--sha-dev SHA] [--out FILE]";

fn option(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// `full` picks the full suite; otherwise the delivery selection.
pub fn ejecutar(args: &[String], full: bool) -> i32 {
    let name = if full { "full" } else { "deliver" };
    let (Some(project), Some(gestion), Some(head)) = (
        option(args, "--project"),
        option(args, "--gestion"),
        option(args, "--head"),
    ) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let class = option(args, "--class").unwrap_or_else(|| "mejora".to_string());
    let wait_s = option(args, "--wait")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let pr = option(args, "--pr").and_then(|v| v.parse().ok());
    let project = PathBuf::from(project);
    let tool = crate::enrutador::raiz_repo().unwrap_or_else(|| project.clone());
    let result = if full {
        let req = FullRequest {
            project,
            gestion: PathBuf::from(gestion),
            head,
            ticket: option(args, "--ticket"),
            pr,
            gate_base: option(args, "--gate-base"),
            class,
            wait_s,
            stage: option(args, "--stage"),
            reason: option(args, "--reason"),
            regate: option(args, "--regate"),
            sha_dev: option(args, "--sha-dev"),
        };
        delivery::full(&req, &GitCli, &tool)
    } else {
        let req = Request {
            project,
            gestion: PathBuf::from(gestion),
            head,
            base: option(args, "--base"),
            ticket: option(args, "--ticket"),
            pr,
            gate_base: option(args, "--gate-base"),
            class,
            wait_s,
            sha_dev: option(args, "--sha-dev"),
        };
        delivery::deliver(&req, &GitCli, &tool)
    };
    let report = match result {
        Ok(report) => report,
        Err(e) => {
            eprintln!("relay gate {name}: {e}");
            return 2;
        }
    };
    print!("{}", report.output);
    if let Some(out) = option(args, "--out") {
        let body = serde_json::json!({"outcome": report.outcome, "row": report.row});
        if let Err(e) = std::fs::write(&out, body.to_string()) {
            eprintln!("relay gate {name}: --out {out}: {e}");
            return 2;
        }
    }
    match report.outcome {
        Outcome::Ok => 0,
        Outcome::Red { .. } => 1,
        Outcome::Timeout { .. } => 3,
        Outcome::NoResults { .. } => 4,
    }
}

fn options(args: &[String], name: &str) -> Vec<String> {
    args.iter()
        .zip(args.iter().skip(1))
        .filter(|(a, _)| *a == name)
        .map(|(_, v)| v.clone())
        .collect()
}

/// `relay gate tree-run`: one command in a clean tree of `--head`.
///
/// For the bounded runs (red without the fix, red attribution): optional
/// `--overlay-from SHA --overlay PATH…` writes those files of SHA over the
/// tree first; `--env K=V…` reaches the command. `--out` receives
/// `{code, output, timed_out, summary, warnings}`. Exit 0, or 2 on error.
pub fn tree_run(args: &[String]) -> i32 {
    let (Some(project), Some(gestion), Some(head), Some(command), Some(out)) = (
        option(args, "--project"),
        option(args, "--gestion"),
        option(args, "--head"),
        option(args, "--command"),
        option(args, "--out"),
    ) else {
        eprintln!(
            "usage: relay gate tree-run --project DIR --gestion DIR --head SHA --command CMD --out FILE \
[--overlay-from SHA --overlay PATH...] [--env K=V...]"
        );
        return 2;
    };
    let project = PathBuf::from(project);
    let config = match relay_config::proyecto::leer(&project) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("relay gate tree-run: {e}");
            return 2;
        }
    };
    let state = match relay_gate::tree::State::from_config(config.estado.as_ref()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("relay gate tree-run: {e}");
            return 2;
        }
    };
    let extra = options(args, "--env")
        .into_iter()
        .filter_map(|kv| {
            kv.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect();
    let overlay = option(args, "--overlay-from").map(|c| (c, options(args, "--overlay")));
    let setup = relay_gate::tree::Setup {
        tool: crate::enrutador::raiz_repo().unwrap_or_else(|| project.clone()),
        project,
        gestion: PathBuf::from(gestion),
        tip: head,
        phases: vec![command],
        junit: config.junit.clone(),
        known_failures: config.fallos_conocidos.clone(),
        extra,
        overlay,
        state,
        timeout_s: config.topes.gate_tope_s,
        test_max_s: config.topes.pt_test_max_s,
        failures_max: config.topes.pt_fallos_max,
        clean_junit: false,
    };
    match relay_gate::tree::run(&setup, &GitCli) {
        Ok(ran) => {
            let body = serde_json::json!({
                "code": ran.run.code,
                "output": ran.run.output,
                "timed_out": ran.run.timed_out,
                "summary": ran.summary,
                "warnings": ran.warnings,
            });
            match std::fs::write(&out, body.to_string()) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("relay gate tree-run: --out {out}: {e}");
                    2
                }
            }
        }
        Err(e) => {
            eprintln!("relay gate tree-run: {e}");
            2
        }
    }
}

/// `relay gate red`: the PR's tests must fail on the base (red without the fix).
pub fn red(args: &[String]) -> i32 {
    let (Some(project), Some(gestion), Some(base), Some(head), Some(out)) = (
        option(args, "--project"),
        option(args, "--gestion"),
        option(args, "--base"),
        option(args, "--head"),
        option(args, "--out"),
    ) else {
        eprintln!(
            "usage: relay gate red --project DIR --gestion DIR --base SHA --head SHA --out FILE \
[--ticket ID] [--pr N] [--sin-rojo REASON]"
        );
        return 2;
    };
    let project = PathBuf::from(project);
    let fail = |e: &dyn std::fmt::Display| {
        eprintln!("relay gate red: {e}");
        2
    };
    let config = match relay_config::proyecto::leer(&project) {
        Ok(c) => c,
        Err(e) => return fail(&e),
    };
    let state = match relay_gate::tree::State::from_config(config.estado.as_ref()) {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };
    let req = relay_gate::red::Request {
        tool: crate::enrutador::raiz_repo().unwrap_or_else(|| project.clone()),
        project,
        gestion: PathBuf::from(gestion),
        base,
        head,
        ticket: option(args, "--ticket"),
        pr: option(args, "--pr").and_then(|p| p.parse().ok()),
        exception: option(args, "--sin-rojo"),
        command: config.rojo.clone(),
        renounced: config.gate_sin.contains_key("rojo"),
        tests_glob: config.tests_glob.clone(),
        junit: config.junit.clone(),
        known_failures: config.fallos_conocidos.clone(),
        state,
        timeout_s: config.topes.gate_tope_s,
        test_max_s: config.topes.pt_test_max_s,
        failures_max: config.topes.pt_fallos_max,
    };
    match relay_gate::red::red(&req, &GitCli) {
        Ok(exception) => {
            let body = serde_json::json!({ "exception": exception });
            match std::fs::write(&out, body.to_string()) {
                Ok(()) => 0,
                Err(e) => fail(&format!("--out {out}: {e}")),
            }
        }
        Err(relay_gate::Error::Payload(message)) => fail(&message),
        Err(e) => fail(&e),
    }
}

/// `relay gate inherited --project DIR --base SHA --test NAME...`: the reds
/// that also fail on the base (JSON list), `null` when one is new or unclear.
pub fn inherited(args: &[String]) -> i32 {
    use relay_gate::heredado::{fallan_en_base, heredados, pedido};
    let (Some(project), Some(base)) = (option(args, "--project"), option(args, "--base")) else {
        eprintln!("usage: relay gate inherited --project DIR --base SHA --test NAME...");
        return 2;
    };
    let project = PathBuf::from(project);
    let tests = options(args, "--test");
    let gestion = relay_engine::lanzamiento::gestion_de(&project);
    let tool = crate::enrutador::raiz_repo().unwrap_or_else(|| project.clone());
    let p = pedido(&project, &gestion, &tool, &base, &tests);
    let en_base = p.ok().and_then(|p| fallan_en_base(&p, &GitCli));
    println!("{}", serde_json::json!(heredados(&tests, en_base.as_ref())));
    0
}
