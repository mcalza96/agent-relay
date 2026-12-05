//! `relay gate deliver` (GATE-DELIVER-NATIVE): the delivery gate, native.
//!
//! Runs the declared `gate_entrega` over the head in a clean temporary
//! worktree and records one row in `<gestion>/.sesiones/gates.jsonl`.
//! The run output goes to stdout; `--out FILE` receives the outcome as JSON.
//! Exit: 0 green, 1 red, 3 timeout, 4 no results, 2 usage or configuration.

use relay_gate::delivery::{self, Outcome, Request};
use relay_git::arbol::GitCli;
use std::path::PathBuf;

const USAGE: &str = "usage: relay gate deliver --project DIR --gestion DIR --head SHA \
[--base REF] [--ticket ID] [--pr N] [--gate-base SHA] [--class C] [--wait S] [--sha-dev SHA] [--out FILE]";

fn option(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

pub fn ejecutar(args: &[String]) -> i32 {
    let (Some(project), Some(gestion), Some(head)) = (
        option(args, "--project"),
        option(args, "--gestion"),
        option(args, "--head"),
    ) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let req = Request {
        project: PathBuf::from(project),
        gestion: PathBuf::from(gestion),
        head,
        base: option(args, "--base"),
        ticket: option(args, "--ticket"),
        pr: option(args, "--pr").and_then(|v| v.parse().ok()),
        gate_base: option(args, "--gate-base"),
        class: option(args, "--class").unwrap_or_else(|| "mejora".to_string()),
        wait_s: option(args, "--wait")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0),
        sha_dev: option(args, "--sha-dev"),
    };
    let tool = crate::enrutador::raiz_repo().unwrap_or_else(|| req.project.clone());
    let report = match delivery::deliver(&req, &GitCli, &tool) {
        Ok(report) => report,
        Err(e) => {
            eprintln!("relay gate deliver: {e}");
            return 2;
        }
    };
    print!("{}", report.output);
    if let Some(out) = option(args, "--out") {
        let body = serde_json::json!({"outcome": report.outcome, "row": report.row});
        if let Err(e) = std::fs::write(&out, body.to_string()) {
            eprintln!("relay gate deliver: --out {out}: {e}");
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
