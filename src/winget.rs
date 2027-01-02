//! Installs the GitHub Copilot CLI with winget, as the current user (never elevated), when the
//! user presses the button. Only one fixed package id is ever installed; the window is hidden and
//! the last line winget printed is shown as progress.

#![forbid(unsafe_code)]
use std::sync::{Arc, Mutex};

/// The only package this app installs.
pub const COPILOT_ID: &str = "GitHub.Copilot";

/// The text to show next to the spinner: winget's latest line, cleaned of control characters,
/// progress-bar glyphs and escape sequences.
pub fn clean_progress(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // ESC [ ... letter
            if chars.peek() == Some(&'[') {
                chars.next();
                for n in chars.by_ref() {
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c.is_control() || matches!(c, '█' | '▒' | '░' | '▓' | '\u{2588}'..='\u{2593}') {
            continue;
        }
        out.push(c);
    }
    let t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::safety::clip_text(&t, 100)
}

/// Splits streamed output on `\r` and `\n` and keeps the last non-empty cleaned line.
pub fn last_line(chunk: &str) -> Option<String> {
    chunk.split(['\r', '\n']).map(clean_progress).rfind(|l| l.chars().any(char::is_alphanumeric))
}

/// `winget.exe` from the user's app-execution-alias folder, if it exists.
pub fn winget_path() -> Option<String> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
        let local = crate::cmd::known_folder(&FOLDERID_LocalAppData)?;
        let p = format!(r"{local}\Microsoft\WindowsApps\winget.exe");
        std::path::Path::new(&p).is_file().then_some(p)
    }
    #[cfg(not(windows))]
    None
}

/// The arguments for installing one of the allowed packages (non-interactive, user scope).
pub fn install_args(id: &str) -> Option<Vec<String>> {
    (id == COPILOT_ID).then(|| {
        ["install", "-e", "--id", id, "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    })
}

/// Runs the install and waits (up to 20 minutes). Blocking: worker thread only.
pub fn install(id: &str, progress: &Arc<Mutex<String>>) -> Result<String, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    if let Some(why) = crate::package_identity::refuse_exe_install_reason(crate::package_identity::store_restrictions_active()) {
        return Err(why.to_owned());
    }
    let set = |t: &str| {
        if let Ok(mut g) = progress.lock() {
            *g = t.to_owned();
        }
    };
    let args = install_args(id).ok_or("this package is not on the list of things the app installs")?;
    if crate::llm::demo_mode() {
        for t in ["Found GitHub Copilot CLI", "Downloading…", "Installing…", "Successfully installed"] {
            set(t);
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        return Ok("GitHub Copilot CLI installed".to_owned());
    }
    let exe = winget_path()
        .ok_or("winget was not found. Install “App Installer” from the Microsoft Store, or run: npm install -g @github/copilot")?;
    set("starting winget…");
    let mut cmd = Command::new(&exe);
    cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::cmd::CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not start winget: {e}"))?;
    let mut readers = Vec::new();
    for pipe in
        [child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>), child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>)]
            .into_iter()
            .flatten()
    {
        let progress = Arc::clone(progress);
        readers.push(std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut buf = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Some(l) = last_line(&String::from_utf8_lossy(&buf[..n])) {
                    if let Ok(mut g) = progress.lock() {
                        *g = l;
                    }
                }
            }
        }));
    }
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > Duration::from_secs(1200) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the install took more than 20 minutes and was stopped".to_owned());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(e.to_string()),
        }
    };
    for r in readers {
        let _ = r.join();
    }
    if status.success() {
        Ok("GitHub Copilot CLI installed".to_owned())
    } else {
        let last = progress.lock().map(|g| g.clone()).unwrap_or_default();
        Err(format!("winget stopped with code {}. {last}", status.code().unwrap_or(-1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_copilot_package_can_be_installed() {
        assert!(install_args(COPILOT_ID).unwrap().contains(&"--id".to_owned()));
        assert!(install_args("Evil.Package").is_none());
        assert!(install_args("GitHub.Copilot --source evil").is_none());
        let a = install_args(COPILOT_ID).unwrap();
        assert!(a.iter().any(|x| x == "--disable-interactivity"));
        assert!(!a.iter().any(|x| x.contains("scope=machine") || x.contains("--override")));
    }

    #[test]
    fn progress_text_is_clean() {
        assert_eq!(clean_progress("\u{1b}[2K  ██████▒▒▒▒  35%"), "35%");
        assert_eq!(clean_progress("  Found GitHub Copilot CLI [GitHub.Copilot]\r"), "Found GitHub Copilot CLI [GitHub.Copilot]");
        assert_eq!(last_line("Downloading\rInstalling 10%\r\n   \r\n"), Some("Installing 10%".to_owned()));
        assert_eq!(last_line("\r\n\r\n"), None);
        assert!(clean_progress(&"x".repeat(500)).chars().count() <= 102);
    }

    #[test]
    fn store_build_refuses_install() {
        let prev = std::env::var_os("TOOLBOX_FORCE_PACKAGED");
        std::env::set_var("TOOLBOX_FORCE_PACKAGED", "1");
        let err = install(COPILOT_ID, &Arc::new(Mutex::new(String::new()))).unwrap_err();
        assert!(err.contains("Microsoft Store"), "{err}");
        match prev {
            Some(v) => std::env::set_var("TOOLBOX_FORCE_PACKAGED", v),
            None => std::env::remove_var("TOOLBOX_FORCE_PACKAGED"),
        }
    }
}
