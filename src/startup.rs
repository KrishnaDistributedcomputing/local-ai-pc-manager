//! Start-up path: process hardening, `--diag` logging, a panic hook, and the window.
//!
//! v0.8.0 exited with no window and no message when Control Flow Guard refused an
//! indirect call during renderer start-up. This module makes the same path visible
//! (`%AppData%\Windows Toolbox\startup.log` and `crash.log`, plus a message box)
//! and prefers the wgpu renderer (Direct3D 12 / Vulkan) so the OpenGL ICD is not
//! used unless the user asks, or wgpu itself fails.

// Unsafe is needed here: A Win32 MessageBoxW call for fatal start-up errors. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use eframe::egui::{IconData, ViewportBuilder};

use crate::cmd;
use crate::{agent_runner, App, ICON_RGBA};

static DIAG: Mutex<Option<File>> = Mutex::new(None);
static DIAG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static SAFE_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PREV_CRASH: Mutex<Option<crate::heal::CrashObs>> = Mutex::new(None);

/// True when the watchdog started this copy in safe mode (`--safe-mode`): basic renderer, and the
/// Know my PC re-scans, scheduled agents and automatic fixes are off.
pub fn safe_mode() -> bool {
    SAFE_MODE.load(std::sync::atomic::Ordering::Relaxed)
}

/// What the previous run of this app left behind, if it crashed.
pub fn previous_crash() -> Option<crate::heal::CrashObs> {
    PREV_CRASH.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// True when `flag` appears as a whole argument.
pub fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

/// `--smoke-cmdline <pid>` for local Windows smoke only. Not an MCP tool.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SmokeCmdline {
    Pid(u32),
    /// Flag present but PID missing or not a number.
    BadUsage,
}

fn smoke_cmdline_request(args: &[String]) -> Option<SmokeCmdline> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--smoke-cmdline" {
            return match it.next() {
                Some(p) => match p.parse::<u32>() {
                    Ok(pid) => Some(SmokeCmdline::Pid(pid)),
                    Err(_) => Some(SmokeCmdline::BadUsage),
                },
                None => Some(SmokeCmdline::BadUsage),
            };
        }
        if let Some(rest) = a.strip_prefix("--smoke-cmdline=") {
            return if rest.is_empty() {
                Some(SmokeCmdline::BadUsage)
            } else {
                match rest.parse::<u32>() {
                    Ok(pid) => Some(SmokeCmdline::Pid(pid)),
                    Err(_) => Some(SmokeCmdline::BadUsage),
                }
            };
        }
    }
    None
}

fn lock_file(m: &Mutex<Option<File>>) -> std::sync::MutexGuard<'_, Option<File>> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// True when `--diag` opened the startup.log file.
pub fn diag_enabled() -> bool {
    lock_file(&DIAG).is_some()
}

/// Starts appending to `%AppData%\Windows Toolbox\startup.log` (created if needed).
pub fn start_diag() {
    let dir = cmd::app_config_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("startup.log");
    match OpenOptions::new().create(true).append(true).open(&path) {
        Ok(f) => {
            *lock_file(&DIAG) = Some(f);
            *DIAG_PATH.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.clone());
            diag(&format!("Procwell {} — diagnostic log {}", env!("CARGO_PKG_VERSION"), path.display()));
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "could not open {}: {e}", path.display());
        }
    }
}

/// One start-up / performance step: timestamped line in the log (when `--diag`) and on stderr
/// (when `--diag` or `TOOLBOX_PERF=1`). No-op otherwise, so idle runs stay quiet.
pub fn diag(step: &str) {
    if !crate::perf::logging() {
        return;
    }
    let line = format!("{}  {step}", cmd::local_stamp(cmd::now_unix()));
    if let Some(f) = lock_file(&DIAG).as_mut() {
        let _ = writeln!(f, "{line}");
        let _ = f.flush();
    }
    let _ = writeln!(std::io::stderr(), "{line}");
}

fn crash_log_path() -> PathBuf {
    cmd::app_config_dir().join("crash.log")
}

/// Writes `crash.log` and (unless this is a headless agent run) shows a message box.
pub fn install_panic_hook(headless: bool) {
    std::panic::set_hook(Box::new(move |info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic".to_owned()
        };
        let loc =
            info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_else(|| "unknown location".to_owned());
        // Know my PC workers read the owner's files, and a panic message can quote the text it was
        // working on (for example a slice out of range prints the string). Only the place is kept,
        // and no message box is shown: these panics are caught and the run carries on.
        if std::thread::current().name().is_some_and(is_know_thread) {
            let _ = write_crash_log(&format!("A Know my PC worker hit an error at {loc}. The message is not kept because it can contain text from a file. The app carried on."));
            return;
        }
        let text = format!(
            "Procwell {} crashed.\n\n{payload}\n\nat {loc}\n\nA copy of this message was written to:\n{}",
            env!("CARGO_PKG_VERSION"),
            crash_log_path().display()
        );
        let _ = write_crash_log(&text);
        if !headless {
            show_error("Procwell has stopped", &text);
        }
    }));
}

/// Threads of the Know my PC indexer (`know-indexer`, `know-read-N`).
pub fn is_know_thread(name: &str) -> bool {
    name.starts_with("know-")
}

fn write_crash_log(text: &str) -> std::io::Result<()> {
    let dir = cmd::app_config_dir();
    fs::create_dir_all(&dir)?;
    let mut f = OpenOptions::new().create(true).append(true).open(crash_log_path())?;
    writeln!(f, "----- {} -----", cmd::local_stamp(cmd::now_unix()))?;
    writeln!(f, "{text}")?;
    f.flush()
}

/// A blocking OK / error message box on Windows; stderr on other platforms.
pub fn show_error(title: &str, message: &str) {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TASKMODAL};
        let t = cmd::wide(title);
        let m = cmd::wide(message);
        // SAFETY: pointers come from NUL-terminated wide buffers that live for the call.
        unsafe {
            let _ = MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TASKMODAL);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = writeln!(std::io::stderr(), "{title}: {message}");
    }
}

/// Which renderer the command line asked for, if any.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RendererChoice {
    Wgpu,
    Glow,
}

pub fn renderer_from_args(args: &[String]) -> Option<RendererChoice> {
    // `--renderer=wgpu` / `--renderer glow`
    for (i, a) in args.iter().enumerate() {
        let v = if let Some(rest) = a.strip_prefix("--renderer=") {
            rest
        } else if a == "--renderer" {
            args.get(i + 1).map(String::as_str).unwrap_or("")
        } else {
            continue;
        };
        return match v.to_ascii_lowercase().as_str() {
            "wgpu" | "dx12" | "vulkan" => Some(RendererChoice::Wgpu),
            "glow" | "opengl" | "gl" => Some(RendererChoice::Glow),
            _ => None,
        };
    }
    None
}

fn viewport() -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title("Procwell — Know what's running on your PC")
        .with_icon(std::sync::Arc::new(IconData { rgba: ICON_RGBA.to_vec(), width: 128, height: 128 }))
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([crate::layout::MIN_WINDOW_WIDTH, crate::layout::MIN_WINDOW_HEIGHT])
}

fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    let mut opts = eframe::egui_wgpu::WgpuConfiguration::default();
    // Prefer Direct3D 12 and Vulkan. The default also includes OpenGL, which is the
    // path that tripped Control Flow Guard in v0.8.0 (GPU vendor ICD + GetProcAddress).
    // OpenGL remains available as a separate glow fallback (possibly in a new process).
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut opts.wgpu_setup {
        // Windows: Direct3D 12 only. Also loading the Vulkan loader and probing Vulkan drivers
        // slowed start-up; if Direct3D 12 fails, the glow (OpenGL) fallback still runs in a new process.
        setup.instance_descriptor.backends =
            if cfg!(windows) { eframe::wgpu::Backends::DX12 } else { eframe::wgpu::Backends::DX12 | eframe::wgpu::Backends::VULKAN };
    }
    opts
}

fn options_for(choice: RendererChoice) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: viewport(),
        renderer: match choice {
            RendererChoice::Wgpu => eframe::Renderer::Wgpu,
            RendererChoice::Glow => eframe::Renderer::Glow,
        },
        wgpu_options: wgpu_options(),
        ..Default::default()
    }
}

fn describe(choice: RendererChoice) -> &'static str {
    match choice {
        RendererChoice::Wgpu => "wgpu (Direct3D 12 or Vulkan)",
        RendererChoice::Glow => "glow (OpenGL)",
    }
}

fn launch(choice: RendererChoice) -> Result<(), eframe::Error> {
    diag(&format!("creating the window with {}", describe(choice)));
    eframe::run_native(
        "Procwell",
        options_for(choice),
        Box::new(|cc| {
            diag("renderer ready, constructing the app");
            crate::perf::mark("renderer ready");
            // A window can be forced past the GPU's maximum texture size (for example by another
            // program calling SetWindowPos with a huge size). wgpu treats that validation error as
            // fatal by default; log it instead so the app stays alive and can shrink itself.
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                rs.device.on_uncaptured_error(std::sync::Arc::new(|e| {
                    eprintln!("wgpu error (ignored): {e}");
                }));
            }
            crate::winsize::install();
            let app = App::new(&cc.egui_ctx);
            crate::perf::mark("app constructed");
            Ok(Box::new(app))
        }),
    )
}

/// Re-launch this exe with `--renderer=glow` so the fallback does not have to create a
/// second winit event loop in the same process (winit allows only one).
#[cfg_attr(not(windows), allow(dead_code))]
fn glow_relaunch_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for a in args.iter().skip(1) {
        if skip_next {
            skip_next = false;
            continue;
        }
        if a == "--renderer" {
            skip_next = true;
            continue;
        }
        if a.starts_with("--renderer=") {
            continue;
        }
        out.push(a.clone());
    }
    out.push("--renderer=glow".to_owned());
    out
}

#[cfg(windows)]
fn relaunch_with_glow(args: &[String]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("could not find this program: {e}"))?;
    let forwarded = glow_relaunch_args(args);
    diag(&format!("re-launching {} {}", exe.display(), forwarded.join(" ")));
    let mut cmd = std::process::Command::new(&exe);
    cmd.args(&forwarded);
    // So the child knows it is the fallback (avoids a relaunch loop if someone strips the flag).
    cmd.env("WINDOWS_TOOLBOX_RENDERER_FALLBACK", "1");
    cmd.spawn().map(|_| ()).map_err(|e| format!("could not start the OpenGL fallback: {e}"))
}

/// Entry point used by `main`.
pub fn run() -> Result<(), eframe::Error> {
    let args: Vec<String> = std::env::args().collect();
    let headless = has_flag(&args, "--headless") && has_flag(&args, "--run-agent");
    cmd::harden_process();
    // MCP server mode (v0.10.0): protocol on stdin/stdout, no window.
    if has_flag(&args, "--mcp") {
        std::process::exit(crate::mcp::run(&args));
    }
    // Process snapshot (v0.11.0): JSON and Markdown files, no window.
    if has_flag(&args, "--snapshot") {
        std::process::exit(crate::snapshot_cli::run(&args));
    }
    // Local-only smoke helper: print one process command line to stdout and exit.
    // Never registered as an MCP tool; for owner Windows smoke only.
    match smoke_cmdline_request(&args) {
        Some(SmokeCmdline::Pid(pid)) => {
            // Same identity rule as Reveal: creation time must match on the opened handle.
            let created = crate::procs::creation_time(pid);
            let line = crate::cmdline::read(pid, "smoke", created);
            println!("{}", line.label());
            std::process::exit(0);
        }
        Some(SmokeCmdline::BadUsage) => {
            eprintln!("usage: procwell --smoke-cmdline <pid>");
            std::process::exit(2);
        }
        None => {}
    }
    if has_flag(&args, "--diag") {
        start_diag();
    }
    crate::perf::enable_from_env();
    install_panic_hook(headless);
    crate::perf::mark_start();
    diag("process hardening done");
    crate::perf::mark("hardening done");

    // The crash watchdog (v0.9.4): a windowless copy that only waits for the app to end.
    if let Some(pid) = crate::watchdog::parse_arg(&args) {
        install_panic_hook(true);
        std::process::exit(crate::watchdog::run(pid));
    }
    SAFE_MODE.store(has_flag(&args, "--safe-mode"), std::sync::atomic::Ordering::Relaxed);

    if let Some(code) = agent_runner::headless(&args) {
        diag(&format!("headless agent finished with exit code {code}"));
        std::process::exit(code);
    }

    // Start the process sampler before session bookkeeping and window creation so the first
    // snapshot races the renderer. Disks/networks stay deferred inside the sampler (see procs).
    if !headless {
        crate::procs::Sampler::spawn_early();
        crate::perf::mark("sampler spawn_early returned");
    }

    // Remember how this run starts so the next run can tell whether it ended cleanly, and start the
    // crash watchdog (Windows only; never in the preview build).
    let tracked = !crate::llm::demo_mode() && std::env::var_os("TOOLBOX_SHOT_DIR").is_none();
    if tracked {
        crate::perf::mark("before session/watchdog");
        let crash = crate::heal_ops::session_begin(cmd::now_unix(), safe_mode(), has_flag(&args, "--recovered"));
        *PREV_CRASH.lock().unwrap_or_else(|e| e.into_inner()) = crash;
        // Starting the watchdog launches a second copy of this exe, which took up to ~0.7 s on a
        // cold start. Do it on a thread once the first frame is on screen.
        std::thread::spawn(|| {
            while !crate::perf::first_frame_done() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let settings = crate::heal::HealSettings::load();
            if crate::package_identity::watchdog_spawn_allowed(settings.watchdog, crate::package_identity::store_restrictions_active()) {
                if let Err(e) = crate::watchdog::spawn_helper() {
                    diag(&e);
                }
            } else if settings.watchdog && crate::package_identity::store_restrictions_active() {
                diag("crash watchdog left off in the Microsoft Store / packaged build");
            }
            crate::perf::mark("watchdog started (after first frame)");
        });
    }
    crate::perf::mark("session done");
    let r = run_window(&args);
    if tracked {
        crate::heal_ops::session_end();
    }
    r
}

fn run_window(args: &[String]) -> Result<(), eframe::Error> {
    // Linux preview and screenshots default to OpenGL so the existing harness is unchanged.
    #[cfg(not(windows))]
    {
        let choice = renderer_from_args(args).unwrap_or(RendererChoice::Glow);
        diag(&format!("Linux preview: {}", describe(choice)));
        launch(choice)
    }

    #[cfg(windows)]
    {
        let forced = renderer_from_args(args);
        let already_fallback = std::env::var_os("WINDOWS_TOOLBOX_RENDERER_FALLBACK").is_some();
        // OpenGL (glow) by default since v0.14.0: measured on the PC, the first frame came after
        // ~0.3-0.4 s with glow versus ~1.3-2 s with wgpu (Direct3D 12). wgpu stays available with
        // --renderer=wgpu. Control Flow Guard, the reason wgpu became the default in v0.8.0, has
        // been off since v0.8.1.
        let _ = already_fallback;
        let choice = forced.unwrap_or(RendererChoice::Glow);

        match launch(choice) {
            Ok(()) => {
                diag("window closed normally");
                Ok(())
            }
            Err(err) => {
                let err_text = err.to_string();
                diag(&format!("{} failed: {err_text}", describe(choice)));
                let _ = write_crash_log(&format!(
                    "Procwell {} could not open its window ({})\n{err_text}",
                    env!("CARGO_PKG_VERSION"),
                    describe(choice)
                ));
                if choice == RendererChoice::Wgpu && forced.is_none() && !already_fallback {
                    match relaunch_with_glow(args) {
                        Ok(()) => {
                            diag("OpenGL fallback process started");
                            return Ok(());
                        }
                        Err(e) => diag(&e),
                    }
                }
                let extra = if choice == RendererChoice::Wgpu {
                    "\n\nYou can also start the program with --renderer=glow to try OpenGL."
                } else {
                    ""
                };
                let log_hint = DIAG_PATH
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
                    .map(|p| format!("\n\nDiagnostic log:\n{}", p.display()))
                    .unwrap_or_default();
                show_error(
                    "Procwell could not start",
                    &format!(
                        "The window could not be created ({renderer}).\n\n{err_text}{extra}\n\nDetails were written to:\n{crash}{log_hint}",
                        renderer = describe(choice),
                        crash = crash_log_path().display(),
                    ),
                );
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn flags_and_renderer_choice() {
        assert!(has_flag(&args("app --diag"), "--diag"));
        assert!(!has_flag(&args("app --run-agent x --headless"), "--diag"));
        assert_eq!(renderer_from_args(&args("app --renderer=glow")), Some(RendererChoice::Glow));
        assert_eq!(renderer_from_args(&args("app --renderer opengl")), Some(RendererChoice::Glow));
        assert_eq!(renderer_from_args(&args("app --renderer=dx12")), Some(RendererChoice::Wgpu));
        assert_eq!(renderer_from_args(&args("app")), None);
        assert_eq!(glow_relaunch_args(&args("app --diag --renderer=wgpu")), vec!["--diag".to_owned(), "--renderer=glow".to_owned()]);
        assert_eq!(glow_relaunch_args(&args("app --renderer glow --diag")), vec!["--diag".to_owned(), "--renderer=glow".to_owned()]);
        assert_eq!(smoke_cmdline_request(&args("app --smoke-cmdline 4242")), Some(SmokeCmdline::Pid(4242)));
        assert_eq!(smoke_cmdline_request(&args("app --smoke-cmdline=99")), Some(SmokeCmdline::Pid(99)));
        assert_eq!(smoke_cmdline_request(&args("app --diag")), None);
        assert_eq!(smoke_cmdline_request(&args("app --smoke-cmdline")), Some(SmokeCmdline::BadUsage));
        assert_eq!(smoke_cmdline_request(&args("app --smoke-cmdline=")), Some(SmokeCmdline::BadUsage));
        assert_eq!(smoke_cmdline_request(&args("app --smoke-cmdline nope")), Some(SmokeCmdline::BadUsage));
    }

    #[test]
    fn know_my_pc_threads_are_recognised_by_name() {
        assert!(is_know_thread("know-indexer") && is_know_thread("know-read-2"));
        assert!(!is_know_thread("main") && !is_know_thread("sampler"));
    }
}
