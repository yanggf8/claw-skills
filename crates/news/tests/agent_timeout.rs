//! The agent timeout kills everything the agent started, not only the agent.
//!
//! A real `sh` stands in for `nullclaw agent`, because the case that matters is
//! a process the agent forked: `Child::kill` reaches only the direct child, and
//! a grandchild left behind is reparented to init and runs on, holding the
//! output pipes. Only a real process tree can show that it is gone.
//!
//! Its own test binary: `$HOME` is process-wide, and it is the seam the agent
//! binary is resolved through (see `tests/pipeline.rs`).

use news::agent::{run_agent_once_public, TIMEOUT_RC};
use news::select::NumberedMap;
use std::time::{Duration, Instant};

/// A fresh 0700 directory for one test, so the pid file cannot be planted.
fn private_dir(name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("news-{name}-{}-{nanos}", std::process::id()));
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    dir
}

/// Gone, or a zombie nobody has reaped yet: either way it runs no more.
fn dead(pid: &str) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) => true,
        // `pid (comm) S …`: the state follows the last `)`.
        Ok(stat) => stat
            .rsplit_once(')')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with(['Z', 'X'])),
    }
}

// Linux only: "gone" is read from /proc. Elsewhere every read fails, so the
// test would pass with the group kill removed and prove nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_grandchild_of_a_timed_out_agent_does_not_outlive_the_timeout() {
    use std::os::unix::fs::PermissionsExt;

    let home = private_dir("agent-timeout");
    std::fs::create_dir_all(home.join(".nullclaw")).unwrap();
    let bin = home.join("nullclaw/zig-out/bin");
    std::fs::create_dir_all(&bin).unwrap();
    // The stub starts a grandchild, records its pid, and waits on it — so the
    // agent itself is still running when the deadline hits, which is the
    // stalled-provider case the timeout exists for.
    std::fs::write(
        bin.join("nullclaw"),
        "#!/bin/sh\nsleep 30 &\necho $! > \"$HOME/pid\"\nwait\n",
    )
    .unwrap();
    std::fs::set_permissions(bin.join("nullclaw"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("HOME", &home);
    for k in [
        "NULLCLAW_JOB_ID",
        "NULLCLAW_SKILL_TIMEOUT",
        "NULLCLAW_SKILL_STARTED",
    ] {
        std::env::remove_var(k);
    }

    let start = Instant::now();
    let r = run_agent_once_public("p", 1, "v", &[], &NumberedMap::new());
    let elapsed = start.elapsed();
    assert_eq!(r.returncode, TIMEOUT_RC, "the stall was not timed out");
    assert!(elapsed < Duration::from_secs(4), "{elapsed:?}");

    let pid = std::fs::read_to_string(home.join("pid")).unwrap();
    let pid = pid.trim().to_string();
    assert!(!pid.is_empty());
    // Allow its new parent a moment to reap it.
    let by = Instant::now() + Duration::from_secs(2);
    while !dead(&pid) && Instant::now() < by {
        std::thread::sleep(Duration::from_millis(20));
    }
    let gone = dead(&pid);
    if !gone {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &pid])
            .status();
    }
    let _ = std::fs::remove_dir_all(&home);
    assert!(
        gone,
        "grandchild {pid} still running after the agent timeout"
    );
}
