//! `proceso::sigue`: a recorded process (pid + start time) still runs only
//! while that same process lives; a reused pid or a dead one does not.
#![allow(clippy::expect_used)]

use relay_core::proceso::{inicio, sigue};

#[test]
fn the_recorded_process_runs_only_while_it_is_the_same_one() {
    let yo = std::process::id();
    let desde = inicio(yo).expect("own start time");
    assert!(sigue(yo, desde));
    assert!(
        !sigue(yo, desde + 1),
        "another start time is another process"
    );
    let mut hijo = std::process::Command::new("true").spawn().expect("spawns");
    let pid = hijo.id();
    hijo.wait().expect("waits");
    assert!(!sigue(pid, desde), "an ended process does not run");
    assert_eq!(inicio(0), None);
}
