//! Running the nullclaw agent, and deciding when to try again.
//!
//! `claw_core::agent::call_agent` is not enough here: it returns sanitised
//! stdout and swallows the exit code, and this skill's retry rule turns
//! entirely on distinguishing "the provider stalled" from "the model answered
//! something unusable".

use crate::config::llm_retry_timeout_secs;
use crate::select::NumberedMap;
use crate::trace::{clip_subprocess_text, log_trace};
use claw_core::budget::monotonic_secs;
use serde_json::json;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A synthetic code, not one the agent can return: the process was killed for
/// running past its budget.
pub const TIMEOUT_RC: i32 = 124;

#[derive(Debug, Clone)]
pub struct AgentResult {
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

impl AgentResult {
    pub fn timed_out(&self) -> bool {
        self.returncode == TIMEOUT_RC
    }
    pub fn usable(&self) -> bool {
        self.returncode == 0 && !self.stdout.trim().is_empty()
    }
}

fn agent_binary() -> std::path::PathBuf {
    crate::config::home().join("nullclaw/zig-out/bin/nullclaw")
}

fn source_item_counts(all_items: &[(String, usize)]) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (label, n) in all_items {
        m.insert(label.clone(), json!(n));
    }
    serde_json::Value::Object(m)
}

/// Remaining wall clock for a retry, from the scheduler's env.
///
/// `None` means no budget is configured — a manual run — and the caller then
/// treats a retry as always permitted. Two seconds of headroom are reserved so
/// the retry cannot itself overrun the skill's hard kill.
///
/// `NULLCLAW_SKILL_STARTED` is CLOCK_MONOTONIC seconds, the same domain as
/// `monotonic_secs`. A wall-clock value would make the subtraction hugely
/// negative, the clamp would turn that into zero elapsed, and the budget would
/// silently do nothing while looking healthy.
pub fn llm_retry_budget_secs() -> Option<f64> {
    let timeout: f64 = std::env::var("NULLCLAW_SKILL_TIMEOUT")
        .ok()
        .filter(|s| !s.is_empty())?
        .parse()
        .ok()?;
    if timeout <= 0.0 {
        return None;
    }
    match std::env::var("NULLCLAW_SKILL_STARTED")
        .ok()
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<f64>().ok())
    {
        Some(started) => {
            let elapsed = (monotonic_secs() - started).max(0.0);
            Some((timeout - elapsed - 2.0).max(0.0))
        }
        None => Some((timeout - 2.0).max(0.0)),
    }
}

/// `(elapsed since skill start, remaining before kill)` — for timing traces
/// only.
///
/// Deliberately separate from [`llm_retry_budget_secs`] so that function's
/// two-second reserve stays intact. Both are `None` when the scheduler cannot
/// supply them: elapsed needs the start time, and remaining needs a valid
/// timeout *and* a known elapsed, because a timeout alone says nothing about
/// how close the kill is.
pub fn skill_wallclock() -> (Option<f64>, Option<f64>) {
    let elapsed = std::env::var("NULLCLAW_SKILL_STARTED")
        .ok()
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<f64>().ok())
        .map(|started| (monotonic_secs() - started).max(0.0));

    let remaining = match (
        std::env::var("NULLCLAW_SKILL_TIMEOUT")
            .ok()
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<f64>().ok()),
        elapsed,
    ) {
        (Some(t), Some(e)) if t > 0.0 => Some((t - e).max(0.0)),
        _ => None,
    };
    (elapsed, remaining)
}

/// One call, retried once if — and only if — the provider stalled.
///
/// Validation failures, empty stdout, and other non-zero exits are
/// deterministic: the same prompt will produce the same non-answer, so a retry
/// spends the budget for nothing. The retry is also skipped when what remains
/// of the cron budget cannot fit it, so a wedged provider cannot push a
/// multi-topic run past its kill window.
pub fn run_agent(
    prompt: &str,
    timeout_secs: u64,
    variant: &str,
    counts: &[(String, usize)],
    numbered: &NumberedMap,
) -> AgentResult {
    let result = run_agent_once(prompt, timeout_secs, variant, counts, numbered);
    if !result.timed_out() {
        return result;
    }

    let retry_timeout = llm_retry_timeout_secs().min(timeout_secs);
    if let Some(budget) = llm_retry_budget_secs() {
        if budget < retry_timeout as f64 {
            log_trace(
                "llm_agent_retry_skipped_budget",
                json!({"variant": variant,
                       "budget_secs": (budget * 10.0).round() / 10.0,
                       "retry_timeout": retry_timeout}),
            );
            return result;
        }
    }

    log_trace(
        "llm_agent_retry",
        json!({"variant": variant, "attempt": 2, "first_timeout": timeout_secs,
               "retry_timeout": retry_timeout}),
    );
    run_agent_once(prompt, retry_timeout, variant, counts, numbered)
}

/// A budget-guarded second call with a *rewritten* prompt, for the one case
/// a same-prompt retry cannot fix. `shape_validation` means the model answered
/// with reasoning whose bullets each carry a legal `#N` — the marker gate
/// passes and only the shape gate catches it, and re-asking the same question
/// returns the same essay. A rewritten prompt is a different question, so the
/// timeout-only contract of `run_agent` stays intact and this sits beside it.
///
/// The budget guard is identical to `run_agent`'s: a manual run (no
/// `NULLCLAW_SKILL_*` env) may always retry; a cron run skips when what
/// remains of the kill window cannot fit the call. `None` is returned only on
/// the skip, so a re-arm stays visible in the trace.
pub fn try_reformat_retry(
    prompt2: &str,
    timeout_secs: u64,
    variant: &str,
    counts: &[(String, usize)],
    numbered: &NumberedMap,
) -> Option<AgentResult> {
    if let Some(budget) = llm_retry_budget_secs() {
        if budget < timeout_secs as f64 {
            log_trace(
                "llm_agent_reformat_skipped_budget",
                json!({"variant": variant,
                       "budget_secs": (budget * 10.0).round() / 10.0,
                       "retry_timeout": timeout_secs}),
            );
            return None;
        }
    }
    log_trace(
        "llm_agent_reformat_retry",
        json!({"variant": variant, "attempt": 2, "retry_timeout": timeout_secs}),
    );
    Some(run_agent_once(prompt2, timeout_secs, variant, counts, numbered))
}

/// The single-shot call, for the one caller that must not retry.
pub fn run_agent_once_public(
    prompt: &str,
    timeout_secs: u64,
    variant: &str,
    counts: &[(String, usize)],
    numbered: &NumberedMap,
) -> AgentResult {
    run_agent_once(prompt, timeout_secs, variant, counts, numbered)
}

fn run_agent_once(
    prompt: &str,
    timeout_secs: u64,
    variant: &str,
    counts: &[(String, usize)],
    numbered: &NumberedMap,
) -> AgentResult {
    log_trace(
        "llm_agent_start",
        json!({"variant": variant, "timeout_secs": timeout_secs,
               "source_item_counts": source_item_counts(counts),
               "items_numbered": numbered.len(),
               "prompt_chars": prompt.chars().count()}),
    );

    let mut command = Command::new(agent_binary());
    command
        .args(["agent", "--isolated", "-m", prompt])
        .env("NULLCLAW_AGENT_TIMING_TRACE", "1");
    run_child(command, None, prompt, timeout_secs, variant, counts, numbered)
}

/// One Claude Code call on the operator's own login: no tools, no settings, no
/// project files, so the pages in the prompt have nothing to act on. The
/// prompt goes through stdin, because one argument is capped at 128 KiB.
pub fn run_claude_once(command: &str, model: &str, prompt: &str, timeout_secs: u64, variant: &str) -> AgentResult {
    log_trace("llm_agent_start", json!({"variant": variant, "timeout_secs": timeout_secs,
        "model": model, "prompt_chars": prompt.chars().count()}));
    let mut child = Command::new(command);
    child
        .args(["-p", "--safe-mode", "--tools", "", "--no-session-persistence"])
        .args(["--output-format", "json", "--model", model])
        // A key in the environment would be billed instead of the login.
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN");
    run_child(child, Some(prompt.to_string()), prompt, timeout_secs, variant, &[], &NumberedMap::default())
}

fn run_child(
    mut command: Command,
    stdin: Option<String>,
    prompt: &str,
    timeout_secs: u64,
    variant: &str,
    counts: &[(String, usize)],
    numbered: &NumberedMap,
) -> AgentResult {
    let started = Instant::now();
    if stdin.is_some() {
        command.stdin(Stdio::piped());
    }
    // Its own process group, so a timeout can kill everything the agent
    // started, not just the agent: see `kill_group`.
    let spawned = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn();

    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            // A missing binary is not a timeout and must not be retried as one.
            log_trace(
                "llm_agent_spawn_error",
                json!({"variant": variant, "error": e.to_string()}),
            );
            return AgentResult {
                returncode: 127,
                stdout: String::new(),
                stderr: e.to_string(),
            };
        }
    };

    // Not joined: a child that never reads ends this with a broken pipe when
    // the deadline kills it.
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }

    // stdout and stderr are drained on their own threads. A pipe left unread
    // fills, the child blocks writing to it, and the wait below would time out
    // a model that was answering perfectly well.
    //
    // They append into shared buffers rather than returning a value, so a
    // timeout can take what arrived without joining. Joining would give the
    // timeout no force at all whenever the pipe outlives the process we
    // killed — a child that spawned its own child leaves the write end open,
    // and the read blocks until *that* exits, which is exactly the stalled
    // case the timeout exists for.
    let out_buf = Arc::new(Mutex::new(String::new()));
    let err_buf = Arc::new(Mutex::new(String::new()));
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_handle = {
        let buf = Arc::clone(&out_buf);
        std::thread::spawn(move || read_into(&mut out_pipe, &buf))
    };
    let err_handle = {
        let buf = Arc::clone(&err_buf);
        std::thread::spawn(move || read_into(&mut err_pipe, &buf))
    };

    // One deadline covers the exit *and* the drain. A child that exits after
    // backgrounding a process hands it stdout/stderr, the pipes stay open, and
    // an unbounded join would wait as long as that descendant lives.
    //
    // The exit is observed with `WNOWAIT`, so the child stays an unreaped
    // zombie until the drain is over. A zombie keeps its pid allocated, and
    // with it the group id (`process_group(0)` made them equal), so
    // `kill_group` at the deadline cannot reach a reused id — the reason it is
    // safe to call after the child has exited. Only once the wait is over is
    // the child reaped. A failed probe never skips that: see
    // `after_probe_error` and `teardown`.
    let deadline = started + Duration::from_secs(timeout_secs);
    let mut timed_out = false;
    let mut state = ChildState::Running(Probe::NoWait);
    let drained = || out_handle.is_finished() && err_handle.is_finished();
    loop {
        if let ChildState::Running(probe) = state {
            let probed = match probe {
                Probe::NoWait => exited_unreaped(&child).map(|e| e.then_some(ChildState::Exited)),
                Probe::Std => child
                    .try_wait()
                    .map(|s| s.map(|s| ChildState::Reaped(s.code().unwrap_or(1)))),
            };
            state = match probed {
                Ok(Some(next)) => next,
                Ok(None) => state,
                Err(e) => {
                    let next = after_probe_error(&e);
                    log_trace(
                        "llm_agent_wait_error",
                        json!({"variant": variant, "error": e.to_string(),
                               "next": format!("{next:?}")}),
                    );
                    next
                }
            };
        }
        if state.settled() && drained() {
            break;
        }
        if Instant::now() >= deadline {
            let plan = teardown(state);
            if state.settled() {
                // Exited, but a descendant still holds its output pipes.
                log_trace(
                    "llm_agent_drain_timeout",
                    json!({"variant": variant, "timeout_secs": timeout_secs,
                           "group_killed": plan.kill_group}),
                );
            }
            if plan.kill_group {
                kill_group(&child);
            }
            if plan.kill_child {
                let _ = child.kill();
            }
            if plan.wait {
                let _ = child.wait();
            }
            timed_out = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let code = match state {
        // Reap now that the drain is over; this is the real exit status.
        ChildState::Exited if !timed_out => match child.wait() {
            Ok(status) => status.code().unwrap_or(1),
            Err(e) => {
                log_trace(
                    "llm_agent_wait_error",
                    json!({"variant": variant, "error": e.to_string()}),
                );
                1
            }
        },
        ChildState::Reaped(c) => c,
        _ => 1,
    };

    let snapshot = |b: &Arc<Mutex<String>>| b.lock().map(|g| g.clone()).unwrap_or_default();
    if timed_out {
        // Deliberately not joined: see the note above the readers.
        let (stdout, stderr) = (snapshot(&out_buf), snapshot(&err_buf));
        let elapsed_ms = started.elapsed().as_millis() as u64;

        log_trace(
            "llm_agent_timeout",
            json!({"variant": variant, "timeout_secs": timeout_secs,
                   "elapsed_ms": elapsed_ms,
                   "source_item_counts": source_item_counts(counts),
                   "items_numbered": numbered.len(),
                   "prompt_chars": prompt.chars().count(),
                   "stdout_len": stdout.chars().count(),
                   "stderr_len": stderr.chars().count(),
                   "stdout_tail": clip_subprocess_text(&stdout, 4000),
                   "stderr_tail": clip_subprocess_text(&stderr, 4000)}),
        );
        return AgentResult {
            returncode: TIMEOUT_RC,
            stdout: clip_subprocess_text(&stdout, 10000),
            stderr: clip_subprocess_text(&stderr, 10000),
        };
    }

    // Both readers reached EOF inside the deadline, so joining cannot block —
    // take the complete output rather than a snapshot.
    let _ = out_handle.join();
    let _ = err_handle.join();
    let (stdout, stderr) = (snapshot(&out_buf), snapshot(&err_buf));
    let elapsed_ms = started.elapsed().as_millis() as u64;

    log_trace(
        "llm_agent_exit",
        json!({"variant": variant, "elapsed_ms": elapsed_ms, "returncode": code,
               "stdout_len": stdout.chars().count(),
               "stderr_len": stderr.chars().count(),
               "stderr_tail": clip_subprocess_text(&stderr, 4000)}),
    );
    let (kept, stripped) = strip_leading_tool_call_close(&stdout);
    let stdout = kept.to_string();
    if stripped > 0 {
        log_trace(
            "llm_agent_artifact_stripped",
            json!({"variant": variant, "artifact": TOOL_CALL_CLOSE, "count": stripped}),
        );
    }
    AgentResult {
        returncode: code,
        stdout,
        stderr,
    }
}

const TOOL_CALL_CLOSE: &str = "</tool_call>";

/// The reply past any orphan `</tool_call>` at its very start, and how many
/// there were.
///
/// 2026-11-24 the model opened a correct reply with one, which hid its first
/// bullet from every gate. A leading tag is the only form the trace history
/// holds, so nothing else is touched: with no leading tag the reply comes back
/// byte-identical, whitespace included.
fn strip_leading_tool_call_close(stdout: &str) -> (&str, usize) {
    let mut rest = stdout;
    let mut count = 0;
    while let Some(after) = rest.trim_start().strip_prefix(TOOL_CALL_CLOSE) {
        rest = after;
        count += 1;
    }
    (rest, count)
}

/// How the child's exit is being observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    /// `waitid(WNOWAIT)`: sees the exit and leaves the zombie, so the pid —
    /// and the group id with it — stays pinned.
    NoWait,
    /// `Child::try_wait`, after the `WNOWAIT` probe failed for a reason other
    /// than `ECHILD`. It reaps, but std records that, and its own `kill`
    /// refuses to signal a pid it has reaped — so the fallback can never lose
    /// the child, only the group kill.
    Std,
}

/// What is known about the child between probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChildState {
    /// Not seen to exit.
    Running(Probe),
    /// Exited, unreaped: a zombie pinning its pid and group id.
    Exited,
    /// Reaped by std's `try_wait`, with this exit code.
    Reaped(i32),
    /// `ECHILD`: something else reaped it. The pid may already belong to
    /// another process, so nothing may be sent to it, nor waited on.
    Gone,
}

impl ChildState {
    /// The child has stopped running; only the drain is left.
    fn settled(self) -> bool {
        !matches!(self, ChildState::Running(_))
    }
}

/// Where a failed probe leaves the child. `ECHILD` is proof it was reaped
/// elsewhere; any other error says nothing about it, so std takes over
/// probing and the child is still reaped — by `try_wait`, or at the deadline.
fn after_probe_error(e: &std::io::Error) -> ChildState {
    if e.raw_os_error() == Some(libc::ECHILD) {
        ChildState::Gone
    } else {
        ChildState::Running(Probe::Std)
    }
}

/// What the deadline may do to the child in `state`.
#[derive(Debug, PartialEq, Eq)]
struct Teardown {
    kill_group: bool,
    kill_child: bool,
    wait: bool,
}

/// Every state but [`ChildState::Gone`] ends reaped: an unreaped child is
/// waited on here, a reaped one already was. Signals go only where the pid is
/// known to be ours: the group only while `WNOWAIT` pins it, the child through
/// std, which will not signal a pid it has reaped.
fn teardown(state: ChildState) -> Teardown {
    match state {
        ChildState::Running(Probe::NoWait) | ChildState::Exited => Teardown {
            kill_group: true,
            kill_child: true,
            wait: true,
        },
        ChildState::Running(Probe::Std) => Teardown {
            kill_group: false,
            kill_child: true,
            wait: true,
        },
        ChildState::Reaped(_) | ChildState::Gone => Teardown {
            kill_group: false,
            kill_child: false,
            wait: false,
        },
    }
}

/// SIGKILL the child's whole process group (`process_group(0)` made the
/// child its leader, so the group id is its pid).
///
/// `Child::kill` alone reaches only the direct child. Anything it spawned —
/// the stub's `sleep` in the tests, whatever `nullclaw agent` forks in
/// production — was reparented to init and ran on, holding the stdout and
/// stderr pipes open, until it finished by itself. Called only while the child
/// is still unreaped — running, or a zombie held by [`exited_unreaped`] — so
/// its pid, and with it the group id, cannot have been reused yet.
fn kill_group(child: &std::process::Child) {
    if let Ok(pgid) = libc::pid_t::try_from(child.id()) {
        // SAFETY: kill(2) takes no pointers; a negative pid names a group.
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

/// Whether the child has exited, **without reaping it** (`WNOWAIT`).
///
/// `Child::try_wait` reaps, which frees the pid — and the group id with it —
/// for reuse while a descendant may still hold the pipes. Left a zombie, the
/// child pins both until [`std::process::Child::wait`] reaps it.
fn exited_unreaped(child: &std::process::Child) -> std::io::Result<bool> {
    let pid = libc::id_t::from(child.id());
    // SAFETY: an all-zero siginfo_t is a valid value, and waitid(2) writes
    // only into the struct it is given.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::waitid(
            libc::P_PID,
            pid,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // With WNOHANG and no state change, waitid leaves si_pid zero.
    // SAFETY: reading a field waitid has filled in (or left zeroed).
    Ok(unsafe { info.si_pid() } != 0)
}

/// Read to EOF, appending as it goes so a caller that gives up still sees
/// whatever the child managed to say.
fn read_into(pipe: &mut Option<impl Read>, out: &Arc<Mutex<String>>) {
    let Some(p) = pipe.as_mut() else {
        return;
    };
    let mut chunk = [0u8; 8192];
    loop {
        match p.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                let text = String::from_utf8_lossy(&chunk[..n]).into_owned();
                if let Ok(mut g) = out.lock() {
                    g.push_str(&text);
                }
            }
        }
    }
}

#[cfg(test)]
mod tool_call_tests {
    use super::strip_leading_tool_call_close as strip;

    #[test]
    fn a_leading_tag_is_removed_and_counted() {
        assert_eq!(strip("</tool_call>- #6 甲\n- #1 乙"), ("- #6 甲\n- #1 乙", 1));
        assert_eq!(strip(" \n</tool_call>- #6 甲"), ("- #6 甲", 1));
    }

    #[test]
    fn repeated_leading_tags_are_all_removed() {
        assert_eq!(strip("</tool_call></tool_call>- #6 甲"), ("- #6 甲", 2));
        assert_eq!(strip("</tool_call>\n </tool_call>\n</tool_call>- #6 甲"), ("- #6 甲", 3));
    }

    #[test]
    fn what_follows_the_last_tag_is_left_alone() {
        assert_eq!(strip("</tool_call>\n\n - #6 甲 \n"), ("\n\n - #6 甲 \n", 1));
        assert_eq!(strip("</tool_call>"), ("", 1));
    }

    #[test]
    fn a_tag_that_is_not_leading_is_untouched() {
        for s in ["- #6 甲 </tool_call>", "- #6 甲\n</tool_call>\n- #1 乙", "甲</tool_call>"] {
            assert_eq!(strip(s), (s, 0));
        }
        assert_eq!(
            strip("</tool_call>- #6 甲</tool_call>\n"),
            ("- #6 甲</tool_call>\n", 1)
        );
    }

    #[test]
    fn only_the_exact_closing_tag_is_an_artifact() {
        for s in [
            "<tool_call>- #6 甲",
            "<tool_call></tool_call>- #6 甲",
            "</tool_call >- #6 甲",
            "</TOOL_CALL>- #6 甲",
            "</tool_calls>- #6 甲",
            "</think>- #6 甲",
        ] {
            assert_eq!(strip(s), (s, 0));
        }
    }

    #[test]
    fn without_the_tag_the_reply_is_byte_identical() {
        for s in ["", " \n", "\n  - #6 甲\n\n", "- #6 甲"] {
            assert_eq!(strip(s), (s, 0));
        }
    }
}

#[cfg(test)]
mod reap_tests {
    use super::{after_probe_error, teardown, ChildState, Probe, Teardown};
    use std::io::Error;

    const NOTHING: Teardown = Teardown {
        kill_group: false,
        kill_child: false,
        wait: false,
    };

    #[test]
    fn echild_means_reaped_elsewhere_and_nothing_is_sent_to_the_pid() {
        let state = after_probe_error(&Error::from_raw_os_error(libc::ECHILD));
        assert_eq!(state, ChildState::Gone);
        assert!(state.settled());
        assert_eq!(teardown(state), NOTHING);
    }

    #[test]
    fn any_other_probe_error_falls_back_to_std_and_still_reaps() {
        for errno in [libc::EINVAL, libc::EPERM, libc::ENOSYS] {
            let state = after_probe_error(&Error::from_raw_os_error(errno));
            assert_eq!(state, ChildState::Running(Probe::Std), "errno {errno}");
            assert!(
                !state.settled(),
                "errno {errno}: the wait loop would stop probing"
            );
            let plan = teardown(state);
            assert!(plan.wait && plan.kill_child, "errno {errno}: {plan:?}");
            assert!(
                !plan.kill_group,
                "errno {errno}: the group is no longer pinned"
            );
        }
    }

    #[test]
    fn an_unreaped_child_is_killed_with_its_group_and_reaped() {
        for state in [ChildState::Running(Probe::NoWait), ChildState::Exited] {
            assert_eq!(
                teardown(state),
                Teardown {
                    kill_group: true,
                    kill_child: true,
                    wait: true
                },
                "{state:?}"
            );
        }
    }

    #[test]
    fn a_child_std_already_reaped_is_neither_signalled_nor_waited() {
        assert_eq!(teardown(ChildState::Reaped(0)), NOTHING);
    }
}
