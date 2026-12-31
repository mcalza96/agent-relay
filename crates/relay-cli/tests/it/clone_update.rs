//! `relay update` on a git clone of the skill: one command fetches, builds,
//! swaps `bin/relay`, refreshes the registered projects and prints a summary;
//! a clone holding work of its own is refused before anything changes.
//! The build runs through a fake `cargo`, the remote is a local bare repo.

// The installed-program doubles are `#!/bin/sh` scripts, and on Windows
// a clone is not updated in place.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::{Builder, Repo};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A clone one commit behind its remote, with an installed binary built from
/// the older commit, and a registry naming one project.
struct Scene {
    repo: Repo,
    old: String,
    new: String,
    project: PathBuf,
}

/// Writes an executable that logs its arguments and declares `head`.
fn program(path: &Path, log: &Path, head: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, program_text(log, head)).unwrap();
    relay_core::fs::make_executable(path).unwrap();
}

fn program_text(log: &Path, head: &str) -> String {
    format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$1\" in\n --build-head) echo {head} ;;\n \
         --version) echo 'relay 9.9.9' ;;\n install) [ -d \"$3\" ] ;;\nesac\n",
        log.display()
    )
}

impl Scene {
    fn new() -> Self {
        let mut repo = Repo::with(
            Builder::new()
                .file(".gitignore", "/bin/\n/target/\n")
                .file("SKILL.md", "---\nname: agent-relay\n---\n")
                .file("crates/relay-cli/src/main.rs", "fn main() {}\n"),
        )
        .unwrap();
        let old = repo.head().to_string();
        repo.write("crates/relay-cli/src/main.rs", "fn main() { }\n")
            .unwrap();
        let new = repo.commit("newer").unwrap();
        repo.git(&["push", "-q", "origin", "main"]).unwrap();
        repo.git(&["reset", "-q", "--hard", &old]).unwrap();
        // The clone has not heard of the newer commit yet.
        repo.git(&["update-ref", "refs/remotes/origin/main", &old])
            .unwrap();
        let project = repo.base().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let scene = Self {
            old,
            new,
            project,
            repo,
        };
        scene.register(&[&scene.project]);
        program(&scene.binary(), &scene.log(), &scene.old);
        scene
    }

    fn register(&self, projects: &[&Path]) {
        let casa = self.repo.base().join(".agent-relay");
        std::fs::create_dir_all(&casa).unwrap();
        let rows: String = projects
            .iter()
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "[[proyecto]]\nrepo = '{}'\ngestion = '{}-{i}'\n",
                    p.display(),
                    self.repo.base().join("gestion").display()
                )
            })
            .collect();
        std::fs::write(casa.join("proyectos.toml"), rows).unwrap();
    }

    fn binary(&self) -> PathBuf {
        self.repo.app().join("bin/relay")
    }

    fn log(&self) -> PathBuf {
        self.repo.base().join("calls.txt")
    }

    fn head(&self) -> String {
        self.repo.git(&["rev-parse", "HEAD"]).unwrap()
    }

    /// Runs `cmd` isolated from the machine, building through a fake
    /// `cargo` that exits with `cargo_exit`.
    fn run(&self, mut cmd: Command, cargo_exit: i32) -> (i32, String) {
        let base = self.repo.base();
        let cargo = base.join("fake-cargo");
        std::fs::write(
            &cargo,
            format!(
                "#!/bin/sh\necho built >> '{}'\nmkdir -p target/skill\n\
                 cat > target/skill/relay <<END\n{}END\nchmod +x target/skill/relay\nexit {cargo_exit}\n",
                base.join("builds.txt").display(),
                program_text(&self.log(), "HEAD_BUILT")
                    .replace('$', "\\$")
                    .replace("HEAD_BUILT", "$RELAY_BUILD_HEAD"),
            ),
        )
        .unwrap();
        relay_core::fs::make_executable(&cargo).unwrap();
        cmd.env(relay_core::entorno::CARGO, &cargo)
            .env("AGENT_RELAY_SKILL", self.repo.app())
            .env("HOME", base.join("home"))
            .current_dir(base);
        for var in ["AGENT_RELAY_TEST_REPO", "AGENT_RELAY_BUZON", "RELAY_REPO"] {
            cmd.env_remove(var);
        }
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn update(&self, extra: &[&str], cargo_exit: i32) -> (i32, String) {
        let mut cmd = relay_core::testkit::bin::relay!(self.repo.base());
        cmd.args(["update", "--destino"])
            .arg(self.repo.app())
            .args(extra);
        self.run(cmd, cargo_exit)
    }

    fn builds(&self) -> usize {
        std::fs::read_to_string(self.repo.base().join("builds.txt"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.log()).unwrap_or_default()
    }

    fn assert_untouched(&self, out: &str) {
        assert_eq!(self.builds(), 0, "nothing is built: {out}");
        assert!(!self.calls().contains("install"), "{out}");
        assert_eq!(
            std::fs::read_to_string(self.binary()).unwrap(),
            program_text(&self.log(), &self.old),
            "{out}"
        );
    }
}

#[test]
fn a_clone_behind_main_is_brought_up_to_date_in_one_command() {
    let scene = Scene::new();
    let (code, out) = scene.update(&[], 0);
    assert_eq!(code, 0, "{out}");
    assert_eq!(scene.head(), scene.new, "{out}");
    assert_eq!(scene.builds(), 1, "one build: {out}");
    let built = Command::new(scene.binary())
        .arg("--build-head")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&built.stdout).trim(), scene.new);
    assert!(
        scene
            .calls()
            .contains(&format!("install --repo {}", scene.project.display())),
        "the project is refreshed by the new program: {}",
        scene.calls()
    );
    assert!(out.contains("9.9.9"), "the version in the summary: {out}");
    assert!(out.contains("by hand"), "what is left for a person: {out}");
    assert!(!out.contains("PENDING"), "{out}");

    let (code, out) = scene.update(&[], 0);
    assert_eq!(code, 0, "{out}");
    assert_eq!(scene.builds(), 1, "a second run builds nothing: {out}");
}

/// The reported case: `git pull` moved the sources and left the old program.
#[test]
fn a_clone_pulled_by_hand_gets_its_binary_rebuilt() {
    let scene = Scene::new();
    scene.repo.git(&["pull", "-q", "origin", "main"]).unwrap();
    assert_eq!(scene.head(), scene.new);
    let (code, out) = scene.update(&[], 0);
    assert_eq!(code, 0, "{out}");
    assert_eq!(scene.builds(), 1, "{out}");
}

/// Run as the clone's own `bin/relay`, without `--destino`: the freshness
/// gate of every other command must not answer first.
#[test]
fn uncommitted_changes_stop_the_update_and_name_the_way_out() {
    let scene = Scene::new();
    scene.repo.git(&["fetch", "-q", "origin"]).unwrap();
    scene.repo.write("notes.txt", "mine\n").unwrap();
    let real = relay_core::testkit::bin::relay!(scene.repo.base());
    std::fs::copy(real.get_program(), scene.binary()).unwrap();
    let mut cmd = relay_core::testkit::bin::relay_in(scene.repo.base(), scene.binary());
    cmd.arg("update");
    let (code, out) = scene.run(cmd, 0);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("notes.txt"), "{out}");
    assert!(out.contains("stash push --include-untracked"), "{out}");
    assert_eq!(scene.builds(), 0, "{out}");
    assert_eq!(scene.head(), scene.old);
    assert!(scene.repo.app().join("notes.txt").is_file());
}

#[test]
fn another_branch_stops_the_update() {
    let scene = Scene::new();
    scene.repo.git(&["switch", "-qc", "experiment"]).unwrap();
    let (code, out) = scene.update(&[], 0);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("branch experiment"), "{out}");
    assert!(out.contains("switch main"), "{out}");
    scene.assert_untouched(&out);
}

#[test]
fn own_commits_stop_the_update_and_the_printed_way_out_keeps_them() {
    let mut scene = Scene::new();
    let mine = {
        scene.repo.write("mine.txt", "mine\n").unwrap();
        scene.repo.commit("my own work").unwrap()
    };
    let (code, out) = scene.update(&[], 0);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("my own work"), "{out}");
    scene.assert_untouched(&out);
    assert_eq!(scene.head(), mine);

    let way_out = out.lines().last().unwrap().trim();
    assert!(way_out.starts_with("git -C "), "{out}");
    let done = Command::new("sh").args(["-c", way_out]).status().unwrap();
    assert!(done.success(), "{way_out}");
    let (code, out) = scene.update(&[], 0);
    assert_eq!(code, 0, "{out}");
    assert_eq!(scene.head(), scene.new);
    assert_eq!(
        scene.repo.git(&["rev-parse", "my-commits"]).unwrap(),
        mine,
        "the own commit survives on its branch"
    );
}

#[test]
fn a_failed_build_leaves_the_clone_and_the_program_as_they_were() {
    let scene = Scene::new();
    let (code, out) = scene.update(&[], 1);
    assert_eq!(code, 1, "{out}");
    assert_eq!(scene.head(), scene.old, "{out}");
    assert!(out.contains("previous binary is still in place"), "{out}");
    assert_eq!(
        std::fs::read_to_string(scene.binary()).unwrap(),
        program_text(&scene.log(), &scene.old)
    );
    assert!(!scene.calls().contains("install"), "{out}");
}

#[test]
fn a_project_that_cannot_be_refreshed_is_left_pending_with_its_command() {
    let scene = Scene::new();
    // A registered path that exists but is not a directory: install
    // fails on it. (A path that no longer exists at all is the missing
    // case instead: named in the summary, never recreated.)
    let missing = scene.repo.base().join("missing");
    std::fs::write(&missing, b"not a directory\n").unwrap();
    scene.register(&[&missing, &scene.project]);
    let (code, out) = scene.update(&[], 0);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("PENDING") && out.contains(&format!("--repo {}", missing.display())),
        "{out}"
    );
    assert!(
        scene
            .calls()
            .contains(&format!("install --repo {}", scene.project.display())),
        "the other project is still refreshed"
    );
}

#[test]
fn check_and_rollback_change_nothing_in_a_clone() {
    let scene = Scene::new();
    let (code, out) = scene.update(&["--check"], 0);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("update available"), "{out}");
    assert!(out.contains(&scene.new[..12]), "{out}");
    assert_eq!(
        scene
            .repo
            .git(&["rev-parse", "refs/remotes/origin/main"])
            .unwrap(),
        scene.old,
        "no ref moves, so no other command advances on its own"
    );
    let (code, out) = scene.update(&["--rollback"], 0);
    assert_eq!(code, 1, "{out}");
    scene.assert_untouched(&out);
    assert_eq!(scene.head(), scene.old);
}
