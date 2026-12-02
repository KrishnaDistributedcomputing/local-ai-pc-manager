//! Operating-system side of the GPU trainer: idle time, power source, elevation, and starting,
//! pausing and killing the training process tree. On Windows this uses `GetLastInputInfo`,
//! `GetSystemPowerStatus`, a Job object (kill-on-close, so the whole tree dies with the app) and
//! `NtSuspendProcess`. The Linux preview build has a fake process so the page can be shown.

// Unsafe is needed here: Win32 idle time, power status, Job objects and NtSuspendProcess calls have no safe wrappers. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::sync::Arc;

/// Receives output lines: (text, replaces the previous progress line).
pub type Sink = Arc<dyn Fn(String, bool) + Send + Sync>;

#[cfg(windows)]
/// Reads a pipe until it closes, turning bytes into lines.
fn pump(mut r: impl std::io::Read, sink: &Sink) {
    let mut asm = crate::trainer::LineAsm::default();
    let mut buf = [0u8; 8192];
    loop {
        match r.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => asm.feed(&buf[..n], &mut |s, rep| sink(s, rep)),
        }
    }
    asm.finish(&mut |s, rep| sink(s, rep));
}

pub fn program_exists(path: &str) -> bool {
    std::fs::metadata(path).map(|m| m.is_file()).unwrap_or(false) || (cfg!(not(windows)) && crate::llm::demo_mode())
}

#[cfg(not(windows))]
pub use demo::*;
#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::{pump, Sink};
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SUSPEND_RESUME};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

    #[link(name = "ntdll")]
    extern "system" {
        fn NtSuspendProcess(process: HANDLE) -> i32;
        fn NtResumeProcess(process: HANDLE) -> i32;
    }

    /// Seconds since the last keyboard or mouse input in this session.
    pub fn idle_secs() -> Option<u64> {
        let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: `info` is a valid LASTINPUTINFO with cbSize set; GetTickCount takes no arguments.
        unsafe {
            if !GetLastInputInfo(&mut info).as_bool() {
                return None;
            }
            // Both are 32-bit millisecond counters that wrap together; the subtraction handles it.
            Some(u64::from(GetTickCount().wrapping_sub(info.dwTime)) / 1000)
        }
    }

    /// Some(true) on AC power, Some(false) on battery, None when Windows does not know.
    pub fn on_ac() -> Option<bool> {
        let mut st = SYSTEM_POWER_STATUS::default();
        // SAFETY: `st` is a valid, writable SYSTEM_POWER_STATUS.
        unsafe { GetSystemPowerStatus(&mut st).ok()? };
        match st.ACLineStatus {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }

    pub fn elevated() -> bool {
        crate::sec_win::is_admin()
    }

    /// Owns the Job object; closing it kills everything still inside.
    struct Job(HANDLE);

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle was created by CreateJobObjectW and is closed exactly once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    // SAFETY: a Job handle can be used and closed from any thread.
    unsafe impl Send for Job {}

    pub struct Proc {
        child: Child,
        job: Job,
        pid: u32,
    }

    impl Proc {
        pub fn spawn(program: &str, args: &[String], work_dir: Option<&str>, sink: Sink) -> Result<Proc, String> {
            if !crate::safety::is_plain_local_path(program) {
                return Err("the program path is not an absolute local path".to_owned());
            }
            let mut cmd = Command::new(program);
            cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            // Never inherit anything that could carry a secret from this app's own environment.
            for k in ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"] {
                cmd.env_remove(k);
            }
            if let Some(d) = work_dir {
                cmd.current_dir(d);
            } else {
                let d = crate::trainer::trainer_dir();
                let _ = std::fs::create_dir_all(&d);
                cmd.current_dir(d);
            }
            cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
            let mut child = cmd.spawn().map_err(|e| format!("{e}"))?;
            let pid = child.id();
            // SAFETY: plain Job object calls on handles we own; the struct is fully initialised.
            let job = unsafe {
                let h = CreateJobObjectW(None, windows::core::PCWSTR::null()).map_err(|e| format!("could not create a Job object: {e}"));
                let h = match h {
                    Ok(h) => Job(h),
                    Err(e) => {
                        let _ = child.kill();
                        return Err(e);
                    }
                };
                let mut lim = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                lim.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    h.0,
                    JobObjectExtendedLimitInformation,
                    (&lim as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
                .is_ok()
                    && AssignProcessToJobObject(h.0, HANDLE(child.as_raw_handle())).is_ok();
                if !ok {
                    let _ = child.kill();
                    return Err("could not put the program in a Job object, so it was not left running".to_owned());
                }
                h
            };
            if let Some(o) = child.stdout.take() {
                let s = Arc::clone(&sink);
                std::thread::spawn(move || pump(o, &s));
            }
            if let Some(e) = child.stderr.take() {
                let s = Arc::clone(&sink);
                std::thread::spawn(move || pump(e, &s));
            }
            Ok(Proc { child, job, pid })
        }

        pub fn pid(&self) -> u32 {
            self.pid
        }

        /// Exit code once the main process has ended.
        pub fn try_wait(&mut self) -> Option<i32> {
            match self.child.try_wait() {
                Ok(Some(st)) => {
                    // The main process is gone; take down anything it left behind.
                    // SAFETY: the job handle is valid while `self` lives.
                    unsafe {
                        let _ = TerminateJobObject(self.job.0, 1);
                    }
                    Some(st.code().unwrap_or(-1))
                }
                Ok(None) => None,
                Err(_) => Some(-1),
            }
        }

        fn pids(&self) -> Vec<u32> {
            // JOBOBJECT_BASIC_PROCESS_ID_LIST: two u32 counts, then the ids (pointer-sized).
            let mut buf = vec![0usize; 1 + 256];
            let mut ret = 0u32;
            // SAFETY: `buf` is writable for the length passed; the job handle is valid.
            let ok = unsafe {
                QueryInformationJobObject(
                    Some(self.job.0),
                    JobObjectBasicProcessIdList,
                    buf.as_mut_ptr().cast::<c_void>(),
                    (buf.len() * std::mem::size_of::<usize>()) as u32,
                    Some(&mut ret),
                )
                .is_ok()
            };
            if !ok {
                return vec![self.pid];
            }
            let n = ((buf[0] >> 32) as usize).min(256);
            buf[1..=n].iter().map(|v| *v as u32).collect()
        }

        fn for_each_process(&self, f: unsafe extern "system" fn(HANDLE) -> i32) -> Result<(), String> {
            let mut failed = 0;
            for pid in self.pids() {
                // SAFETY: the handle is opened with suspend/resume rights only and closed again.
                unsafe {
                    match OpenProcess(PROCESS_SUSPEND_RESUME, false, pid) {
                        Ok(h) => {
                            if f(h) < 0 {
                                failed += 1;
                            }
                            let _ = CloseHandle(h);
                        }
                        Err(_) => failed += 1,
                    }
                }
            }
            if failed > 0 {
                Err(format!("{failed} process(es) could not be paused"))
            } else {
                Ok(())
            }
        }

        pub fn pause(&mut self) -> Result<(), String> {
            self.for_each_process(NtSuspendProcess)
        }

        pub fn resume(&mut self) {
            let _ = self.for_each_process(NtResumeProcess);
        }

        /// Kills the whole tree: resume first (a suspended process cannot finish exiting cleanly),
        /// terminate the Job, then wait briefly for the main process.
        pub fn kill(&mut self) {
            let _ = self.for_each_process(NtResumeProcess);
            // SAFETY: the job handle is valid while `self` lives.
            unsafe {
                let _ = TerminateJobObject(self.job.0, 1);
            }
            let _ = self.child.kill();
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(3) {
                if matches!(self.child.try_wait(), Ok(Some(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

#[cfg(not(windows))]
mod demo {
    use super::Sink;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    pub fn idle_secs() -> Option<u64> {
        Some(if crate::llm::demo_mode() { 1260 } else { 0 })
    }

    pub fn on_ac() -> Option<bool> {
        Some(true)
    }

    pub fn elevated() -> bool {
        false
    }

    /// A stand-in for the training program: prints a training log once a second.
    pub struct Proc {
        stop: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
    }

    impl Proc {
        pub fn spawn(_program: &str, _args: &[String], _work_dir: Option<&str>, sink: Sink) -> Result<Proc, String> {
            if !crate::llm::demo_mode() {
                return Err("the trainer only runs programs on Windows".to_owned());
            }
            let stop = Arc::new(AtomicBool::new(false));
            let paused = Arc::new(AtomicBool::new(false));
            let (s2, p2) = (Arc::clone(&stop), Arc::clone(&paused));
            std::thread::spawn(move || {
                sink("[wt-setup] starting training".to_owned(), false);
                sink("[wt-train] gpu: NVIDIA RTX A2000 Laptop GPU, 4.0 GB".to_owned(), false);
                sink("[wt-train] data: 16 examples from sample-data.jsonl (built-in example)".to_owned(), false);
                sink("[wt-train] base model loaded in 4-bit (QLoRA)".to_owned(), false);
                let mut step = 0u32;
                while !s2.load(Ordering::Relaxed) && step < 200 {
                    std::thread::sleep(Duration::from_millis(900));
                    if p2.load(Ordering::Relaxed) {
                        continue;
                    }
                    step += 1;
                    let loss = 1.2 + 1.3 * (-f64::from(step) / 45.0).exp() + f64::from(step % 5) * 0.01;
                    sink(
                        format!(
                            "[wt-train] step={step} total=200 loss={loss:.4} sec_per_step={:.2} vram_gb=2.31",
                            3.3 + f64::from(step % 4) * 0.1
                        ),
                        false,
                    );
                }
            });
            Ok(Proc { stop, paused })
        }

        pub fn pid(&self) -> u32 {
            4242
        }

        pub fn try_wait(&mut self) -> Option<i32> {
            None
        }

        pub fn pause(&mut self) -> Result<(), String> {
            self.paused.store(true, Ordering::Relaxed);
            Ok(())
        }

        pub fn resume(&mut self) {
            self.paused.store(false, Ordering::Relaxed);
        }

        pub fn kill(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}
