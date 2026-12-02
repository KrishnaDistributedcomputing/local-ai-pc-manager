//! The crash watchdog (v0.9.4): a second, tiny copy of this program (`--watchdog=<pid>`) that does
//! nothing but wait for the main window's process to end. If it ended in a crash, it starts the
//! app again once; if the app crashed twice within 5 minutes it starts it in safe mode (basic
//! renderer, GPU Trainer / Know my PC re-scans / scheduled agents / automatic fixes off); if even
//! safe mode crashes, or it keeps crashing, it gives up and says so in the self-healing log.
//!
//! A process that crashed cannot start itself again, which is why this is a separate process.
//! It runs as the same user with no extra rights, shows no window, opens no network connection,
//! reads no files except its own small state files, and starts nothing but this same executable
//! with fixed arguments. The decision is plain logic (`decide`), covered by tests.

// Unsafe is needed here: waiting on a process handle and reading its exit code. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use crate::heal::{Check, Event, EventKind};

/// A second crash within this many seconds starts safe mode.
pub const SAFE_WINDOW_SECS: i64 = 300;
/// Never relaunch more than this many times in 30 minutes.
pub const MAX_IN_30_MIN: usize = 3;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Decision {
    /// Not a crash (a normal exit, a Task Manager "End task", an error the app reported itself).
    Nothing(&'static str),
    Relaunch {
        safe_mode: bool,
    },
    GiveUp(String),
}

/// Windows exit codes that mean the process crashed: an unhandled exception (0xC0000005 access
/// violation, 0xC00000FD stack overflow, 0xC0000409 fast-fail / abort, 0xC0000374 heap corruption)
/// or a Rust panic that unwound out of `main` (101). Exit code 0 is a normal exit and 1 is what
/// Task Manager's "End task" and the app's own error exits use, so neither is a crash.
pub fn is_crash_code(code: u32) -> bool {
    code == 101 || (code & 0xC000_0000) == 0xC000_0000
}

/// `history`: unix seconds of earlier crashes the watchdog handled (not including this one).
pub fn decide(code: u32, was_safe_mode: bool, clean_marker: bool, history: &[i64], now: i64) -> Decision {
    if clean_marker {
        return Decision::Nothing("the app closed normally");
    }
    if !is_crash_code(code) {
        return Decision::Nothing("the app was closed or exited by itself, not crashed");
    }
    if was_safe_mode {
        return Decision::GiveUp("it crashed even in safe mode".to_owned());
    }
    let in_30 = history.iter().filter(|t| now - **t < 1800).count();
    if in_30 >= MAX_IN_30_MIN {
        return Decision::GiveUp(format!("it has crashed {} times in 30 minutes", in_30 + 1));
    }
    let recent = history.iter().filter(|t| now - **t < SAFE_WINDOW_SECS).count();
    Decision::Relaunch { safe_mode: recent >= 1 }
}

/// The arguments the new copy is started with. Fixed text only.
pub fn relaunch_args(safe_mode: bool) -> Vec<&'static str> {
    if safe_mode {
        vec!["--recovered", "--safe-mode", "--renderer=glow"]
    } else {
        vec!["--recovered"]
    }
}

/// `--watchdog=<pid>` -> the pid.
pub fn parse_arg(args: &[String]) -> Option<u32> {
    args.iter().find_map(|a| a.strip_prefix("--watchdog=")).and_then(|v| v.parse::<u32>().ok()).filter(|p| *p > 4)
}

fn crashes_path() -> std::path::PathBuf {
    crate::cmd::app_config_dir().join("crashes.json")
}

pub fn read_history() -> Vec<i64> {
    std::fs::read_to_string(crashes_path()).ok().and_then(|t| serde_json::from_str::<Vec<i64>>(&t).ok()).unwrap_or_default()
}

fn write_history(h: &[i64], now: i64) {
    let keep: Vec<i64> = h.iter().copied().filter(|t| now - *t < 24 * 3600).rev().take(20).collect::<Vec<_>>().into_iter().rev().collect();
    if let Ok(t) = serde_json::to_string(&keep) {
        let _ = crate::agents::write_atomic(&crashes_path(), &t);
    }
}

fn say(kind: EventKind, text: String) {
    let at = crate::cmd::now_unix();
    crate::heal::append_log(&crate::heal::log_path(), &[Event { at, kind, check: Check::Crash, text }]);
}

/// Starts the watchdog for this process. Windows only; does nothing elsewhere.
pub fn spawn_helper() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        std::process::Command::new(exe)
            .arg(format!("--watchdog={}", std::process::id()))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(crate::cmd::CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not start the crash watchdog: {e}"))
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

#[cfg(windows)]
fn wait_for_exit(pid: u32) -> Option<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, WaitForSingleObject, INFINITE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    // SAFETY: plain Win32 calls; the handle is closed before returning and `code` is writable.
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        WaitForSingleObject(h, INFINITE);
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code).is_ok();
        let _ = CloseHandle(h);
        ok.then_some(code)
    }
}

#[cfg(not(windows))]
fn wait_for_exit(_pid: u32) -> Option<u32> {
    None
}

/// The watchdog process: returns its exit code.
pub fn run(pid: u32) -> i32 {
    let Some(code) = wait_for_exit(pid) else { return 0 };
    let now = crate::cmd::now_unix();
    crate::heal_ops::write_last_exit(&crate::heal_ops::LastExit { pid, code, at: now });
    let session = crate::heal_ops::read_session();
    // Only trust the marker if it is the session of the process we waited for.
    let mine = session.as_ref().filter(|s| s.pid == pid);
    let clean = mine.is_some_and(|s| s.clean);
    let was_safe = mine.is_some_and(|s| s.safe_mode);
    let mut history = read_history();
    match decide(code, was_safe, clean, &history, now) {
        Decision::Nothing(_) => 0,
        Decision::GiveUp(why) => {
            history.push(now);
            write_history(&history, now);
            say(
                EventKind::FixFailed,
                format!("Windows Toolbox crashed (exit code {code:#X}); it was not restarted: {why}. Open it yourself when you are ready."),
            );
            0
        }
        Decision::Relaunch { safe_mode } => {
            if !crate::heal::HealSettings::load().watchdog {
                say(
                    EventKind::Note,
                    format!("Windows Toolbox crashed (exit code {code:#X}); the crash watchdog is switched off, so it was not restarted."),
                );
                return 0;
            }
            history.push(now);
            write_history(&history, now);
            std::thread::sleep(std::time::Duration::from_secs(2));
            let Ok(exe) = std::env::current_exe() else { return 1 };
            match std::process::Command::new(exe).args(relaunch_args(safe_mode)).spawn() {
                Ok(_) => say(
                    EventKind::Fixed,
                    format!(
                        "Windows Toolbox crashed (exit code {code:#X}) → started again{}, OK",
                        if safe_mode { " in safe mode (it crashed twice within 5 minutes)" } else { "" }
                    ),
                ),
                Err(e) => {
                    say(EventKind::FixFailed, format!("Windows Toolbox crashed (exit code {code:#X}) → could not start it again: {e}"))
                }
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const AV: u32 = 0xC000_0005;

    #[test]
    fn normal_exits_and_end_task_are_not_crashes() {
        assert!(matches!(decide(0, false, false, &[], NOW), Decision::Nothing(_)));
        assert!(matches!(decide(1, false, false, &[], NOW), Decision::Nothing(_)), "Task Manager End task");
        assert!(matches!(decide(AV, false, true, &[], NOW), Decision::Nothing(_)), "a clean marker wins");
    }

    #[test]
    fn crash_codes() {
        for c in [0xC000_0005, 0xC000_00FD, 0xC000_0409, 0xC000_0374, 101] {
            assert!(is_crash_code(c), "{c:#X}");
        }
        for c in [0, 1, 2, 3, 0x40010004, 0xFFFF] {
            assert!(!is_crash_code(c), "{c:#X}");
        }
    }

    #[test]
    fn first_crash_relaunches_normally_second_within_five_minutes_is_safe_mode() {
        assert_eq!(decide(AV, false, false, &[], NOW), Decision::Relaunch { safe_mode: false });
        assert_eq!(decide(AV, false, false, &[NOW - 120], NOW), Decision::Relaunch { safe_mode: true });
        assert_eq!(decide(AV, false, false, &[NOW - 301], NOW), Decision::Relaunch { safe_mode: false }, "5 minutes have passed");
    }

    #[test]
    fn it_never_loops() {
        // crashed in safe mode: stop
        assert!(matches!(decide(AV, true, false, &[NOW - 60], NOW), Decision::GiveUp(_)));
        // three relaunches in 30 minutes already: stop
        assert!(matches!(decide(AV, false, false, &[NOW - 1500, NOW - 900, NOW - 400], NOW), Decision::GiveUp(_)));
        // old history does not count
        assert_eq!(decide(AV, false, false, &[NOW - 7200, NOW - 7000, NOW - 6900], NOW), Decision::Relaunch { safe_mode: false });
    }

    #[test]
    fn relaunch_arguments_are_fixed() {
        assert_eq!(relaunch_args(false), ["--recovered"]);
        assert_eq!(relaunch_args(true), ["--recovered", "--safe-mode", "--renderer=glow"]);
    }

    #[test]
    fn watchdog_argument_parsing() {
        let a = |s: &[&str]| s.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(parse_arg(&a(&["x.exe", "--watchdog=1234"])), Some(1234));
        assert_eq!(parse_arg(&a(&["x.exe", "--watchdog=abc"])), None);
        assert_eq!(parse_arg(&a(&["x.exe", "--watchdog=0"])), None);
        assert_eq!(parse_arg(&a(&["x.exe"])), None);
    }
}
