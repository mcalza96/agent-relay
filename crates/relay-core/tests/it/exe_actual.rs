//! Linux end-to-end: a process started from a copy of a binary still
//! resolves its own live path after the copy is replaced by rename —
//! the install shape that made `current_exe()` end in ` (deleted)` for
//! long-running processes.
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[allow(dead_code)]
const CHILD_OUT: &str = "RELAY_EXE_ACTUAL_CHILD_OUT";
#[allow(dead_code)]
const CHILD_GO: &str = "RELAY_EXE_ACTUAL_CHILD_GO";
#[allow(dead_code)]
const TEST_NAME: &str = "exe_actual::running_process_finds_its_binary_after_replace_by_rename";

/// Polls until `path` exists or the child dies; bounded so a broken
/// child fails the test instead of hanging it.
#[allow(dead_code)]
fn poll_until_exists_exe_actual(path: &Path, child: &mut std::process::Child, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if path.exists() {
            return;
        }
        if let Some(status) = child.try_wait().expect("poll child") {
            panic!("child exited ({status}) before {what}");
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what} at {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn running_process_finds_its_binary_after_replace_by_rename() {
    if let Ok(out) = std::env::var(CHILD_OUT) {
        let out_path = PathBuf::from(&out);
        let ready = PathBuf::from(format!("{out}.ready"));
        std::fs::write(&ready, b"ready").expect("child signals ready");
        let go = std::env::var(CHILD_GO).expect("child go path");
        let deadline = Instant::now() + Duration::from_secs(120);
        while !Path::new(&go).exists() {
            assert!(
                Instant::now() < deadline,
                "child timed out waiting for the go signal"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let exe = relay_core::entorno::exe_actual().expect("child knows its binary");
        std::fs::write(&out_path, exe.display().to_string()).expect("child writes its exe");
        return;
    }

    let dir = std::env::temp_dir().join(format!("relay-exe-actual-linux-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create exe-actual test dir");
    let copy = dir.join("relay-copy");
    std::fs::copy(
        std::env::current_exe().expect("path of this test binary"),
        &copy,
    )
    .expect("copy the test binary");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o755))
            .expect("make the copy executable");
    }
    let out = dir.join("exe.txt");
    let ready = PathBuf::from(format!("{}.ready", out.display()));
    let go = dir.join("go");
    let mut child = Command::new(&copy)
        .args([TEST_NAME, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_OUT, &out)
        .env(CHILD_GO, &go)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the copy");
    poll_until_exists_exe_actual(&ready, &mut child, "the child to be ready");

    // Replace the running copy by rename, as an install does: the old
    // inode is unlinked underneath the child, whose reported path now
    // ends in ` (deleted)`.
    let replacement = dir.join("relay-new");
    std::fs::write(&replacement, b"new binary").expect("write replacement");
    std::fs::rename(&replacement, &copy).expect("replace the copy by rename");

    std::fs::write(&go, b"go").expect("signal the child");
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll child exit") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("child did not exit after the go signal");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success(), "child copy failed: {status}");

    let reported = std::fs::read_to_string(&out).expect("child wrote its exe");
    let reported_canonical = std::fs::canonicalize(&reported).expect("reported path canonicalizes");
    let copy_canonical = std::fs::canonicalize(&copy).expect("copy canonicalizes");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        !reported.ends_with(" (deleted)"),
        "child kept the deleted suffix: {reported}"
    );
    assert_eq!(
        reported_canonical, copy_canonical,
        "child resolved a different binary than the installed copy"
    );
}
