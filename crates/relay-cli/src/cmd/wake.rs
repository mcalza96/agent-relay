//! `relay wake` (RUST-55): the manual wake, natively.
//!
//! The motor rule wakes through the same [`Harness::despertar`][relay_harness::Harness]
//! effect; this command is its manual entry point and never decides on its
//! own. The bare two-argument shape and `--pm` (session registry,
//! [`crate::wake_pm`]) are the only shapes; anything else is a usage error.
#![forbid(unsafe_code)]

fn uso() -> i32 {
    eprintln!("uso: relay wake <inbox> <buzon>");
    2
}

/// Native help text, printed (stdout, exit 0) by the single dispatch when
/// `--help`/`-h` is asked, and here when it is the only argument.
pub(crate) const AYUDA: &str =
    "Manual wake (native, RUST-55): delivers the pending notice of a mailbox\n\
     through the opencode service and confirms the session turns busy.\n\
     \n\
     uso: relay wake <inbox> <buzon>\n\
          relay wake --pm <inbox> [<buzon> [--adoptar ID | --repo R] [--reemplazar ID]]";

/// Runs the manual wake; the decision log line goes to stdout, like Python.
pub fn run(args: &[String]) -> i32 {
    if args.first().is_some_and(|a| a == "--pm") {
        return crate::wake_pm::run(&args[1..]);
    }
    if args.len() == 1 && (args[0] == "--help" || args[0] == "-h") {
        println!("{AYUDA}");
        return 0;
    }
    let [root, buzon] = args else { return uso() };
    if buzon.starts_with('-') {
        return uso();
    }
    // The positional inbox goes through the single chokepoint: a flag or
    // an id answers the exact usage (exit 2) and nothing below creates a
    // directory under it.
    const USO_INBOX: &str = "uso: relay wake <inbox> <buzon>";
    let inbox = match relay_core::inbox::require_inbox_arg(Some(root), USO_INBOX) {
        Ok(resuelto) => resuelto,
        Err(texto) => return crate::salida::uso(&texto),
    };
    crate::despertar::run(&[inbox.to_string_lossy().into_owned(), buzon.clone()])
}
