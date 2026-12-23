//! RESOURCES-SLOTS in the gate: phases run with the heavy-shim PATH, so
//! gate workers take their slots from the same machine limit as the devs.
//! Without `[resources.heavy]` the PATH is untouched (criterion 4).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::{Builder, Repo};
use relay_gate::delivery::{deliver, Outcome, Request};
use relay_git::arbol::GitCli;
use std::path::Path;

const PASS: &str = r#"<testsuite tests="2" failures="0" errors="0"><testcase classname="m" name="a"/><testcase classname="m" name="b"/></testsuite>"#;

fn repo(config: &str) -> (Repo, tempfile::TempDir, String) {
    let mut project = Repo::with(Builder::new().config(config).file("fx/pass.xml", PASS)).unwrap();
    let gestion = tempfile::tempdir().unwrap();
    relay_gate::arbol_generado::escribir_vigente(project.app()).unwrap();
    project.commit("arbol").unwrap();
    let head = project.head().to_string();
    (project, gestion, head)
}

fn deliver_report(project: &Path, gestion: &Path, head: &str) -> relay_gate::delivery::Report {
    let req = Request {
        project: project.to_path_buf(),
        gestion: gestion.to_path_buf(),
        head: head.to_string(),
        class: "mejora".to_string(),
        sha_dev: Some(head.to_string()),
        ..Request::default()
    };
    deliver(&req, &GitCli, project).unwrap()
}

/// One PATH entry in a spelling both sides can compare: separators as
/// `/`, and Git Bash's MSYS drive form (`/c/...`) folded back to `c:/...`.
/// Under MSYS the phase's `$PATH` is rewritten at shell startup (`;`
/// becomes `:`, `C:\` becomes `/c/`, MSYS dirs are prepended), so the
/// ambient Windows PATH never appears verbatim in the output.
fn normalized(entry: &str) -> String {
    let e = entry.trim().replace('\\', "/");
    // Collapse separator runs: the ambient PATH can carry a doubled
    // separator (`c://ghcup/bin`, or the MSYS `/c//ghcup/bin`) that the
    // phase's own respelled PATH (`/c/ghcup/bin`) never shows, and the
    // comparison below is on spellings only.
    let mut collapsed = String::with_capacity(e.len());
    let mut prev_slash = false;
    for ch in e.chars() {
        if ch == '/' {
            if prev_slash {
                continue;
            }
            prev_slash = true;
        } else {
            prev_slash = false;
        }
        collapsed.push(ch);
    }
    let e = collapsed.trim_end_matches('/');
    let folded: String = if e.len() > 2
        && e.starts_with('/')
        && e.as_bytes()[1].is_ascii_alphabetic()
        && e.as_bytes()[2] == b'/'
    {
        format!("{}:{}", &e[1..2], &e[2..])
    } else {
        e.to_string()
    };
    // Git Bash also respells its own install dirs: the ambient
    // `<drive>:/.../Git/usr/bin` arrives as `/usr/bin` (and ucrt64/bin
    // likewise), so both spellings fold to the MSYS one here.
    let lower = folded.to_lowercase();
    for (suffix, short) in [
        ("/git/cmd", "/cmd"),
        ("/git/ucrt64/bin", "/ucrt64/bin"),
        ("/git/usr/bin", "/usr/bin"),
        ("/git/mingw64/bin", "/mingw64/bin"),
        ("/git/bin", "/bin"),
    ] {
        if let Some(i) = lower.rfind(suffix) {
            let rest = &folded[i + suffix.len()..];
            if rest.is_empty() || rest.starts_with('/') {
                return format!("{short}{rest}");
            }
        }
    }
    folded
}

/// Comparison key: Windows paths are case-insensitive.
fn key(entry: &str) -> String {
    #[cfg(windows)]
    {
        entry.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        entry.to_string()
    }
}

/// The `PATH=...` line the echo phase prints, as normalized entries.
/// Split on `:` but reassemble a native Windows drive split in two
/// (`c` + `/Program Files/...` after `C:\...` lost its backslashes to
/// the split): MSYS entries (`/c/...`) carry no inner colon.
fn seen_entries(output: &str) -> Vec<String> {
    let line = output
        .lines()
        .find(|l| l.starts_with("PATH="))
        .unwrap_or_else(|| panic!("no PATH= line in the phase output: {output}"));
    let mut entries: Vec<String> = Vec::new();
    let mut tokens = line["PATH=".len()..].split(':').peekable();
    while let Some(token) = tokens.next() {
        let junto = if token.len() == 1
            && token
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic())
            && tokens
                .peek()
                .is_some_and(|next| next.starts_with('/') || next.starts_with('\\'))
        {
            format!("{token}:{}", tokens.next().unwrap_or_default())
        } else {
            token.to_string()
        };
        let entry = normalized(&junto);
        if !entry.is_empty() {
            entries.push(entry);
        }
    }
    entries
}

/// This process's ambient PATH as normalized entries.
fn ambient_entries() -> Vec<String> {
    let previo = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&previo)
        .map(|d| normalized(&d.to_string_lossy()))
        .collect()
}

// The gate takes heavy slots through the same shim PATH as the devs: with
// `[resources.heavy]` the phases see the shims first on PATH.
#[test]
fn gate_phases_run_with_the_heavy_shim_path() {
    let (p, g, head) = repo(
        "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml && echo PATH=$PATH\"]\n\
         junit = [\"r/a.xml\"]\n\
         [resources.heavy]\n\
         commands = [\"cargo build\"]\n",
    );
    let report = deliver_report(p.app(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    // The shims live under the machine dir, which the test setup points at
    // a scratch dir: never the real `~/.agent-relay`.
    let maquina = relay_core::entorno::agent_relay_dir().expect("machine dir");
    let shims = key(&normalized(&maquina.join("shims").to_string_lossy()));
    let seen = seen_entries(&report.output);
    assert!(
        seen.iter().any(|e| key(e).starts_with(&shims)),
        "phases must inherit the slot PATH under {shims}: {}",
        report.output
    );
}

// Without `[resources.heavy]` the gate PATH is untouched: every ambient
// entry reaches the phase (under Git Bash, in MSYS spelling — see
// `normalized`) and the gate adds no shim dir of its own. The ambient
// PATH may already carry shims from an outer session; those pass through.
#[test]
fn gate_phases_without_heavy_have_no_shim_path() {
    let (p, g, head) = repo(
        "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml && echo PATH=$PATH\"]\n\
         junit = [\"r/a.xml\"]\n",
    );
    let ambient: Vec<String> = ambient_entries().iter().map(|e| key(e)).collect();
    let report = deliver_report(p.app(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    // Git Bash respells the PATH; everywhere else it arrives verbatim.
    #[cfg(not(windows))]
    {
        let before = std::env::var_os("PATH").unwrap_or_default();
        assert!(
            report
                .output
                .contains(&format!("PATH={}", before.to_string_lossy())),
            "no heavy section means the PATH is untouched: {}",
            report.output
        );
    }
    let seen: Vec<String> = seen_entries(&report.output)
        .iter()
        .map(|e| key(e))
        .collect();
    for entry in &ambient {
        assert!(
            seen.contains(entry),
            "no heavy section means the PATH is untouched: ambient {entry} missing from {}",
            report.output
        );
    }
    let maquina = relay_core::entorno::agent_relay_dir().expect("machine dir");
    let shims = key(&normalized(&maquina.join("shims").to_string_lossy()));
    for entry in &seen {
        if entry.starts_with(&shims) {
            assert!(
                ambient.contains(entry),
                "no heavy section means the gate adds no shim path: {entry} in {}",
                report.output
            );
        }
    }
}
