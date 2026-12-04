//! The reviewer's timeout bounds the whole call, draining included.
//!
//! The first test drives `wait_bounded` with a fake child, no process at all.
//! The second runs a real `sh`, because the case that matters is composition:
//! a child that exits at once but leaves a background process holding its
//! stdout. A fake cannot show that the pipes really stay open.

use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant};

use liko_finance_weekly::proc::{run_bounded, wait_bounded, Exiting};

struct Exited {
    killed: bool,
}

impl Exiting for Exited {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        Ok(Some(ExitStatus::from_raw(0)))
    }
    fn kill(&mut self) {
        self.killed = true;
    }
}

#[test]
fn an_exited_child_whose_pipes_never_drain_times_out() {
    let mut child = Exited { killed: false };
    let timeout = Duration::from_millis(100);
    let start = Instant::now();
    let got = wait_bounded(&mut child, || false, start + timeout, timeout);
    let e = got.unwrap_err();
    assert!(e.contains("timed out"), "{e}");
    assert!(e.contains("output pipes stayed open"), "{e}");
    assert!(child.killed);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn an_exited_child_whose_pipes_drained_returns_its_status() {
    let mut child = Exited { killed: false };
    let timeout = Duration::from_secs(5);
    let got = wait_bounded(&mut child, || true, Instant::now() + timeout, timeout);
    assert_eq!(got, Ok(ExitStatus::from_raw(0)));
    assert!(!child.killed);
}

/// A fresh 0700 directory for one test, so the pid file cannot be planted.
fn private_dir(name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("liko-{name}-{}-{nanos}", std::process::id()));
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

#[test]
fn a_grandchild_holding_stdout_does_not_outlive_the_timeout() {
    let dir = private_dir("grandchild");
    let pid_file = dir.join("pid");
    let mut cmd = Command::new("sh");
    // The shell exits at once; `sleep` inherits its stdout and keeps the pipe
    // open for thirty seconds, and records its pid so the test can look it up.
    cmd.args(["-c", r#"sleep 30 & echo $! > "$1"; echo started"#, "sh"])
        .arg(&pid_file);
    let start = Instant::now();
    let got = run_bounded(cmd, Duration::from_millis(500));
    let elapsed = start.elapsed();
    let e = got.unwrap_err();
    assert!(e.contains("timed out"), "{e}");
    assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");

    // The timeout killed the grandchild too, not just the shell. Allow its
    // new parent a moment to reap it.
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let pid = pid.trim();
    assert!(!pid.is_empty());
    let by = Instant::now() + Duration::from_secs(2);
    while !dead(pid) && Instant::now() < by {
        std::thread::sleep(Duration::from_millis(20));
    }
    let gone = dead(pid);
    if !gone {
        let _ = Command::new("kill").args(["-KILL", pid]).status();
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(gone, "grandchild {pid} still running after the timeout");
}

#[test]
fn a_command_that_finishes_in_time_returns_its_output() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "echo out; echo err >&2; exit 3"]);
    let done = run_bounded(cmd, Duration::from_secs(10)).unwrap();
    assert_eq!(done.status.code(), Some(3));
    assert_eq!(done.stdout, "out\n");
    assert_eq!(done.stderr, "err\n");
}
