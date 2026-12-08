//! `relay signatures <op> --payload-json` (RUST-84B): friction detectors.
#![forbid(unsafe_code)]
use relay_observe::firmas::ejecutar;
use serde_json::Value;
fn tomar(args: &[String], flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    args.get(i + 1).cloned()
}
pub fn run(args: &[String]) -> i32 {
    const OPS: &str = " repetition tool_error turn_error compaction guard_block guard_first_seen ";
    let sub = args.first().map(String::as_str).unwrap_or("");
    if !OPS.contains(&format!(" {sub} ")) {
        eprintln!("uso: relay signatures <op> --payload-json '{{...}}'");
        return 2;
    }
    let crudo = tomar(args, "--payload-json").unwrap_or_default();
    let Ok(v): Result<Value, _> = serde_json::from_str(&crudo) else {
        eprintln!("uso: relay signatures <op> --payload-json '{{...}}'");
        return 2;
    };
    let v = match ejecutar(sub, &v) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("relay signatures: {e}");
            return 1;
        }
    };
    println!("{v}");
    0
}
