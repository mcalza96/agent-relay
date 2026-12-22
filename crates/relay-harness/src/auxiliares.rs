//! Which live processes are the harness's own auxiliaries, never the
//! turn's work (VIGIA-IGNORA-AUXILIARES): the watcher used to resume a
//! finished session because the harness's service, its MCP servers, its
//! terminal daemon or the CLI itself were still alive under the worktree
//! for an instant. The adapter declares them here, per process: a child
//! of an auxiliary (a build started inside a terminal of the daemon) is
//! the turn's work and still counts. The core asks through a predicate
//! and names no harness.

use relay_core::proceso::ProcesoInfo;

/// One executable basename: from the exe path, the kernel name or argv[0],
/// whichever the platform exposed, lowercased and without a `.exe`.
fn nombres(p: &ProcesoInfo) -> Vec<String> {
    let mut vistos: Vec<String> = Vec::new();
    let mut empujar = |crudo: &str| {
        let base = crudo
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(crudo)
            .trim_end_matches(".exe")
            .to_lowercase();
        if !base.is_empty() && !vistos.contains(&base) {
            vistos.push(base);
        }
    };
    if !p.exe.as_os_str().is_empty() {
        empujar(&p.exe.to_string_lossy());
    }
    empujar(&p.name);
    if let Some(argv0) = p.cmdline.first() {
        empujar(argv0);
    }
    vistos
}

/// Whether `p` is one of the harness's auxiliaries: its service or CLI
/// binary, its terminal daemon, or one of the MCP servers the launch
/// declares (`mcview`, `codegraph`), hook included. A process of the
/// turn — a build, a test run, a delivery, even one a terminal daemon
/// spawned — is never auxiliary.
#[must_use]
pub fn es_auxiliar(p: &ProcesoInfo) -> bool {
    let nombres = nombres(p);
    let es = |buscados: &[&str]| {
        buscados
            .iter()
            .any(|n| nombres.iter().any(|t| t.as_str() == *n))
    };
    // The harness binary itself: the background service (`serve`), the
    // dev's own CLI (`run`, still dying when the watcher looks) and the
    // daemon behind its terminals (`opencode-pty daemon`).
    if es(&["opencode", "opencode-real", "opencode-pty"]) {
        return true;
    }
    // The `mcview` MCP server (`mcview --mcp`) and the hook the harness
    // invokes per event. A dev's own `mcview` query is its work.
    if nombres.iter().any(|n| n == "mcview")
        && matches!(
            p.cmdline.get(1).map(String::as_str),
            Some("--mcp") | Some("hook")
        )
    {
        return true;
    }
    // The `codegraph` MCP server and its watchdog ride `node`: the server
    // (`codegraph.js serve --mcp`) and the `-e` script that kills it when
    // it wedges both name codegraph in their argv or exe path.
    if nombres.iter().any(|n| n == "node") {
        let en_codegraph = |texto: &str| texto.to_lowercase().contains("codegraph");
        return en_codegraph(&p.exe.to_string_lossy()) || p.cmdline.iter().any(|a| en_codegraph(a));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::es_auxiliar;

    fn fila(exe: &str, argv: &[&str]) -> relay_core::proceso::ProcesoInfo {
        relay_core::proceso::ProcesoInfo {
            pid: 1,
            ppid: 0,
            name: exe.rsplit('/').next().unwrap_or(exe).to_string(),
            exe: exe.into(),
            cmdline: argv.iter().map(|a| (*a).to_string()).collect(),
            cwd: std::path::PathBuf::new(),
            environ: Vec::new(),
            cpu_percent: 0.0,
            rss_bytes: 0,
            start_time: 0,
            zombie: false,
        }
    }

    #[test]
    fn es_auxiliar_reconoce_el_servicio_el_cli_el_demonio_y_los_mcp() {
        // The background service and the dev's own CLI binary.
        assert!(es_auxiliar(&fila(
            "/home/x/.opencode/bin/opencode",
            &["opencode", "serve", "--stdio", "--port", "0"],
        )));
        assert!(es_auxiliar(&fila(
            "/home/x/.opencode/bin/opencode-real",
            &["opencode-real", "--standalone", "run", "--format", "json"],
        )));
        // The daemon behind the harness's terminals.
        assert!(es_auxiliar(&fila(
            "/home/x/.cache/opencode/bin/opencode-pty/0.6/opencode-pty",
            &["opencode-pty", "daemon", "--runtime-dir", "/x"],
        )));
        // The declared MCP servers: `mcview` and `codegraph` (the latter
        // and its watchdog both ride `node`).
        assert!(es_auxiliar(&fila(
            "/home/x/.local/bin/mcview",
            &["mcview", "--mcp"],
        )));
        assert!(es_auxiliar(&fila(
            "/home/x/.local/bin/mcview",
            &["mcview", "hook"],
        )));
        assert!(es_auxiliar(&fila(
            "/home/x/.codegraph/versions/v1/node",
            &[
                "node",
                "--liftoff-only",
                "/home/x/.codegraph/versions/v1/lib/dist/bin/codegraph.js",
                "serve",
                "--mcp",
            ],
        )));
        assert!(es_auxiliar(&fila(
            "/home/x/.codegraph/versions/v1/node",
            &[
                "node",
                "-e",
                "kill(parent); // [CodeGraph] CODEGRAPH_NO_WATCHDOG=1",
                "2417",
                "60000",
            ],
        )));
    }

    #[test]
    fn es_auxiliar_deja_pasar_el_trabajo_que_lanzo_el_turno() {
        assert!(!es_auxiliar(&fila(
            "/bin/cargo",
            &["cargo", "nextest", "run"],
        )));
        assert!(!es_auxiliar(&fila(
            "/opt/rustup/bin/cargo-nextest",
            &["cargo-nextest", "nextest", "run"],
        )));
        assert!(!es_auxiliar(&fila(
            "/bin/zsh",
            &["/bin/zsh", "-c", "cargo test"],
        )));
        // A dev's own structural query is its work, not the MCP server.
        assert!(!es_auxiliar(&fila(
            "/home/x/.local/bin/mcview",
            &["mcview", "--orient", "trabajo_suelto_en"],
        )));
        // A generic `node` process is not codegraph.
        assert!(!es_auxiliar(&fila(
            "/usr/local/bin/node",
            &["node", "server.js"]
        )));
        // A delivery is the turn's own act, never an auxiliary.
        assert!(!es_auxiliar(&fila(
            "/home/x/bin/relay",
            &["relay", "dev_worktree", "entregar"],
        )));
    }
}
