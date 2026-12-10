//! `relay wake` (RUST-55): the manual wake, natively.
//!
//! The motor rule wakes through the same [`Harness::despertar`][relay_harness::Harness]
//! effect; this command is its manual entry point and never decides on its
//! own. The bare two-argument shape and `--pm` (session registry,
//! [`crate::wake_pm`]) are native; `--activos`, `--instala-barrido` and
//! `--reap` still route to the Python adapter driver (RUST-91B owns it).
#![forbid(unsafe_code)]

/// Whether the binary answers here; anything else routes to Python.
#[must_use]
pub fn is_native(args: &[String]) -> bool {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--help"] | ["-h"] | [] => true,
        ["--pm", ..] => true,
        [root, buzon] => !root.starts_with('-') && !buzon.starts_with('-'),
        _ => false,
    }
}

fn uso() -> i32 {
    eprintln!("uso: relay wake <inbox> <buzon>");
    2
}

/// Runs the manual wake; the decision log line goes to stdout, like Python.
pub fn run(args: &[String]) -> i32 {
    if args.first().is_some_and(|a| a == "--pm") {
        return crate::wake_pm::run(&args[1..]);
    }
    if args.len() == 1 && (args[0] == "--help" || args[0] == "-h") {
        println!(
            "Manual wake (native, RUST-55): delivers the pending notice of a mailbox\n\
             through the opencode service and confirms the session turns busy.\n\
             \n\
             uso: relay wake <inbox> <buzon>\n\
                  relay wake --pm <inbox> [<buzon> [--adoptar ID | --repo R] [--reemplazar ID]]\n\
             \n\
             `--activos`, `--instala-barrido` and `--reap` still run in Python\n\
             (adapter driver, RUST-91B)."
        );
        return 0;
    }
    let [root, buzon] = args else { return uso() };
    if root.starts_with('-') || buzon.starts_with('-') {
        return uso();
    }
    let inbox = relay_core::inbox::resolve_inbox(std::path::Path::new(root));
    crate::despertar::run(&[inbox.to_string_lossy().into_owned(), buzon.clone()])
}
