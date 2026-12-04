//! The agent timeout kills everything the agent started, not only the agent.
//!
//! A real `sh` stands in for `nullclaw agent`, because the case that matters is
//! a process the agent forked: `Child::kill` reaches only the direct child, and
//! a grandchild left behind is reparented to init and runs on, holding the
//! output pipes. Only a real process tree can show that it is gone.
//!
//! Its own test binary: `$HOME` is process-wide, and it is the seam the agent
//! binary is resolved through (see `tests/pipeline.rs`). The tests in here
//! share it too, so they take [`HOME_LOCK`] for their whole run.

use news::agent::{run_agent_once_public, TIMEOUT_RC};
use news::select::NumberedMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static HOME_LOCK: Mutex<()> = Mutex::new(());

/// A fresh 0700 directory for one test, so the pid file cannot be planted.
fn private_dir(name: &str) -> PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("news-{name}-{}-{nanos}", std::process::id()));
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    dir
}

/// A process as it was when first seen: its pid and its start time (field 22
/// of `/proc/<pid>/stat`). A pid is reused once its process is reaped; the
/// pair is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ident {
    pid: libc::pid_t,
    start: u64,
}

/// Fields of `/proc/<pid>/stat` after `comm`, which may itself hold spaces or
/// parentheses — so they start after the *last* `)`. Index 0 is field 3.
fn stat_fields(pid: libc::pid_t) -> std::io::Result<Vec<String>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    match stat.rsplit_once(')') {
        Some((_, rest)) => Ok(rest.split_whitespace().map(str::to_owned).collect()),
        None => Err(std::io::Error::other(format!("unparsable stat: {stat}"))),
    }
}

/// The start time of whatever process holds `pid` now.
fn start_time(pid: libc::pid_t) -> std::io::Result<u64> {
    let fields = stat_fields(pid)?;
    fields
        .get(22 - 3)
        .and_then(|f| f.parse().ok())
        .ok_or_else(|| std::io::Error::other(format!("no start time in {fields:?}")))
}

/// The process has gone away: `/proc/<pid>` is missing, or was reaped while
/// being read (`ESRCH`).
fn is_gone(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

/// Cleans up on every exit path, a failed assertion included: kills the
/// grandchild the stub recorded and removes the test's directory.
///
/// The grandchild is identified by [`Ident`], taken by a watcher thread as soon
/// as the stub writes the pid — while the grandchild is still alive and ours.
/// The kill goes through a pidfd, and only after the start time read *after*
/// opening it still matches: a recorded process alive at that read held the pid
/// throughout, so the pidfd is that process and the signal cannot reach a pid
/// since handed to someone else. A grandchild the watcher never identified is
/// not signalled at all.
struct Cleanup {
    dir: PathBuf,
    grandchild: Arc<Mutex<Option<Ident>>>,
    stop: Arc<AtomicBool>,
    watcher: Option<std::thread::JoinHandle<()>>,
}

impl Cleanup {
    fn new(dir: PathBuf) -> Self {
        let grandchild = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let watcher = {
            let (dir, grandchild, stop) = (dir.clone(), Arc::clone(&grandchild), Arc::clone(&stop));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Some(pid) = recorded_pid(&dir) {
                        if let Ok(start) = start_time(pid) {
                            *grandchild.lock().unwrap() = Some(Ident { pid, start });
                        }
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
        };
        Cleanup {
            dir,
            grandchild,
            stop,
            watcher: Some(watcher),
        }
    }

    /// The grandchild as the watcher identified it, waiting briefly for it.
    fn grandchild(&self) -> Option<Ident> {
        let by = Instant::now() + Duration::from_secs(1);
        loop {
            if let Some(id) = *self.grandchild.lock().unwrap() {
                return Some(id);
            }
            if self.watcher.as_ref().is_none_or(|w| w.is_finished()) || Instant::now() >= by {
                return *self.grandchild.lock().unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.watcher.take() {
            let _ = w.join();
        }
        let recorded = *self.grandchild.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(id) = recorded {
            kill_if_same(id);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// SIGKILL `id`, but only if the process holding its pid is still it.
fn kill_if_same(id: Ident) {
    // SAFETY: pidfd_open(2) takes a pid and flags, no pointers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, id.pid, 0) };
    if fd < 0 {
        return; // gone (ESRCH), or no pidfd: nothing is signalled
    }
    let fd = fd as libc::c_int;
    if start_time(id.pid).is_ok_and(|s| s == id.start) {
        // SAFETY: pidfd_send_signal(2) with a null siginfo is defined.
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                fd,
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
        }
    }
    // SAFETY: fd came from pidfd_open above and is closed once.
    unsafe {
        libc::close(fd);
    }
}

fn recorded_pid(dir: &Path) -> Option<libc::pid_t> {
    std::fs::read_to_string(dir.join("pid"))
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|p| *p > 0)
}

/// Gone, replaced, or a zombie nobody has reaped yet: either way it runs no
/// more.
///
/// A missing `/proc/<pid>`, `ESRCH`, or another process now holding the pid
/// counts as gone. Any other read error is not evidence about the process and
/// is returned, so the caller fails on it instead of passing.
fn dead(id: Ident) -> std::io::Result<bool> {
    match stat_fields(id.pid) {
        Err(e) if is_gone(&e) => Ok(true),
        Err(e) => Err(e),
        Ok(fields) => {
            let start = fields.get(22 - 3).and_then(|f| f.parse::<u64>().ok());
            match (fields.first(), start) {
                (_, Some(s)) if s != id.start => Ok(true),
                (Some(state), Some(_)) => Ok(state.starts_with(['Z', 'X'])),
                _ => Err(std::io::Error::other(format!("short stat: {fields:?}"))),
            }
        }
    }
}

/// Install `script` as the agent binary under a fresh `$HOME`.
fn stub_agent(name: &str, script: &str) -> Cleanup {
    use std::os::unix::fs::PermissionsExt;

    let home = private_dir(name);
    let guard = Cleanup::new(home.clone());
    std::fs::create_dir_all(home.join(".nullclaw")).unwrap();
    let bin = home.join("nullclaw/zig-out/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("nullclaw"), script).unwrap();
    std::fs::set_permissions(bin.join("nullclaw"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("HOME", &home);
    for k in [
        "NULLCLAW_JOB_ID",
        "NULLCLAW_SKILL_TIMEOUT",
        "NULLCLAW_SKILL_STARTED",
    ] {
        std::env::remove_var(k);
    }
    guard
}

/// The recorded grandchild runs no more, allowing its new parent a moment to
/// reap it.
fn assert_grandchild_gone(guard: &Cleanup) {
    let id = guard
        .grandchild()
        .expect("the stub's grandchild was never identified");
    let by = Instant::now() + Duration::from_secs(2);
    while !dead(id).expect("reading the grandchild's state") && Instant::now() < by {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        dead(id).expect("reading the grandchild's state"),
        "grandchild {id:?} still running after the agent timeout"
    );
}

// Linux only: "gone" is read from /proc. Elsewhere every read fails, so the
// test would pass with the group kill removed and prove nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_grandchild_of_a_timed_out_agent_does_not_outlive_the_timeout() {
    let _home = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // The stub starts a grandchild, records its pid, and waits on it — so the
    // agent itself is still running when the deadline hits, which is the
    // stalled-provider case the timeout exists for.
    let guard = stub_agent(
        "agent-timeout",
        "#!/bin/sh\nsleep 30 &\necho $! > \"$HOME/pid.tmp\" && mv \"$HOME/pid.tmp\" \"$HOME/pid\"\nwait\n",
    );

    let start = Instant::now();
    let r = run_agent_once_public("p", 1, "v", &[], &NumberedMap::new());
    let elapsed = start.elapsed();
    assert_eq!(r.returncode, TIMEOUT_RC, "the stall was not timed out");
    assert!(elapsed < Duration::from_secs(4), "{elapsed:?}");
    assert_grandchild_gone(&guard);
}

/// The agent exits at once, but a backgrounded descendant inherits its stdout
/// and keeps the pipe open. Draining that pipe is inside the same deadline: the
/// call returns as a timeout with what was read, and the descendant dies with
/// the group.
#[cfg(target_os = "linux")]
#[test]
fn a_descendant_holding_stdout_after_the_agent_exits_does_not_outlast_the_deadline() {
    let _home = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let guard = stub_agent(
        "agent-drain",
        "#!/bin/sh\necho partial\nsleep 30 &\necho $! > \"$HOME/pid.tmp\" && mv \"$HOME/pid.tmp\" \"$HOME/pid\"\nexit 0\n",
    );

    let start = Instant::now();
    let r = run_agent_once_public("p", 1, "v", &[], &NumberedMap::new());
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(4), "{elapsed:?}");
    assert_eq!(
        r.returncode, TIMEOUT_RC,
        "an undrained pipe was not timed out"
    );
    assert!(r.stdout.contains("partial"), "lost what was read: {r:?}");
    assert_grandchild_gone(&guard);
}

/// A read that races the reaper fails with `ESRCH`; that is the process going
/// away, not an error about it. Anything else still is.
#[test]
fn esrch_and_a_missing_proc_entry_both_mean_gone() {
    use std::io::Error;
    assert!(is_gone(&Error::from_raw_os_error(libc::ESRCH)));
    assert!(is_gone(&Error::from_raw_os_error(libc::ENOENT)));
    assert!(!is_gone(&Error::from_raw_os_error(libc::EACCES)));
    assert!(!is_gone(&Error::other("unparsable stat")));
}

/// The guard signals a pid only while the process holding it has the recorded
/// start time: a stale identity is left alone, the right one is killed.
#[cfg(target_os = "linux")]
#[test]
fn the_cleanup_kill_is_keyed_on_start_time_not_pid() {
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let start = start_time(pid).unwrap();

    kill_if_same(Ident {
        pid,
        start: start + 1,
    });
    std::thread::sleep(Duration::from_millis(100));
    let survived = child.try_wait().unwrap().is_none();
    if !survived {
        panic!("a process with another start time was killed");
    }

    kill_if_same(Ident { pid, start });
    let by = Instant::now() + Duration::from_secs(2);
    let mut status = child.try_wait().unwrap();
    while status.is_none() && Instant::now() < by {
        std::thread::sleep(Duration::from_millis(20));
        status = child.try_wait().unwrap();
    }
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the recorded process was not killed");
    }
}
