//! `procwell.exe --snapshot`: writes a process snapshot (JSON and/or Markdown) and exits.
//! No window, no sampler thread, nothing else started. Exit code 0 on success, 1 when the files
//! could not be written, 2 for a bad option.
//!
//! The exe is a Windows GUI program, so it has no console of its own. When started from a
//! terminal it attaches to the parent's console to print; when started by Task Scheduler (no
//! console) the files are still written and the printing goes nowhere.

#![allow(unsafe_code)] // only `attach_parent_console` (Win32 console calls), each block has a SAFETY comment
use std::path::PathBuf;

use crate::agents::Redactor;
use crate::mcp::host::RealHost;
use crate::snapshot::{self, Format};

const USAGE: &str = "Usage: procwell.exe --snapshot [--format json|md|both] [--out <folder>] [--stdout]\n\
  --format  json, md or both (default both)\n\
  --out     folder for the files (default %LocalAppData%\\Windows Toolbox\\snapshots)\n\
  --stdout  print to stdout instead of writing files (JSON, or Markdown with --format md); with --out the files are written too";

#[derive(Debug, PartialEq)]
pub struct Options {
    pub format: Format,
    pub out: Option<PathBuf>,
    pub stdout: bool,
}

/// Reads the arguments after the program name. Unknown options are an error, so a typo in a
/// scheduled task is noticed instead of silently ignored.
pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options { format: Format::Both, out: None, stdout: false };
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k, Some(v.to_owned())),
            _ => (a.as_str(), None),
        };
        let mut value = |what: &str| inline.clone().or_else(|| it.next().cloned()).ok_or_else(|| format!("{key} needs {what}"));
        match key {
            "--snapshot" => {}
            "--stdout" => o.stdout = true,
            "--format" => {
                let v = value("json, md or both")?;
                o.format = Format::parse(&v).ok_or_else(|| format!("--format must be json, md or both, not {v:?}"))?;
            }
            "--out" => {
                let v = value("a folder")?;
                if v.trim().is_empty() {
                    return Err("--out needs a folder".to_owned());
                }
                o.out = Some(PathBuf::from(v));
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(o)
}

/// Runs the command; the return value is the process exit code.
pub fn run(args: &[String]) -> i32 {
    attach_parent_console();
    let opts = match parse(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("procwell --snapshot: {e}\n{USAGE}");
            return 2;
        }
    };
    let snap = snapshot::build(&RealHost, &Redactor::for_this_pc(), snapshot::DEFAULT_TOP_N);
    if opts.stdout {
        let text = if opts.format == Format::Md { snap.to_markdown() } else { snap.to_json_pretty() };
        println!("{text}");
        if opts.out.is_none() {
            return 0;
        }
    }
    let dir = opts.out.clone().unwrap_or_else(snapshot::default_dir);
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    // With --stdout the file paths go to stderr so stdout stays a clean document.
    let say = |line: String| {
        if opts.stdout {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    };
    match snapshot::write_files(&snap, &dir, opts.format) {
        Ok(w) => {
            if let Some(p) = w.json {
                say(format!("Wrote JSON: {}", p.display()));
            }
            if let Some(p) = w.md {
                say(format!("Wrote Markdown: {}", p.display()));
            }
            0
        }
        Err(e) => {
            eprintln!("procwell --snapshot: {e}");
            1
        }
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

/// A GUI-subsystem exe starts with no usable standard handles when launched from a terminal
/// without redirection. Attach to the parent's console and point the missing handles at it.
/// Redirected or piped handles (scripts, agents) are left alone.
#[cfg(windows)]
fn attach_parent_console() {
    use std::os::windows::io::IntoRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE,
    };
    let missing = |which: STD_HANDLE| {
        // SAFETY: GetStdHandle only reads the process's standard handle table.
        match unsafe { GetStdHandle(which) } {
            Ok(h) => h.is_invalid() || h.0.is_null(),
            Err(_) => true,
        }
    };
    let (no_out, no_err) = (missing(STD_OUTPUT_HANDLE), missing(STD_ERROR_HANDLE));
    if !no_out && !no_err {
        return;
    }
    // SAFETY: no pointers; fails harmlessly when the parent has no console (Task Scheduler).
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        return;
    }
    for (which, needed) in [(STD_OUTPUT_HANDLE, no_out), (STD_ERROR_HANDLE, no_err)] {
        if !needed {
            continue;
        }
        if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open("CONOUT$") {
            // The handle is kept open for the life of this short-lived process.
            let h = HANDLE(f.into_raw_handle());
            // SAFETY: `h` is a valid, open console output handle that nothing else owns.
            let _ = unsafe { SetStdHandle(which, h) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn defaults_are_both_files_in_the_default_folder() {
        let o = parse(&a("app --snapshot")).unwrap();
        assert_eq!(o, Options { format: Format::Both, out: None, stdout: false });
    }

    #[test]
    fn reads_every_option_in_both_spellings() {
        let o = parse(&a("app --snapshot --format md --out D:\\snaps --stdout")).unwrap();
        assert_eq!(o, Options { format: Format::Md, out: Some(PathBuf::from("D:\\snaps")), stdout: true });
        let o = parse(&a("app --snapshot --format=json --out=D:\\x")).unwrap();
        assert_eq!(o.format, Format::Json);
        assert_eq!(o.out, Some(PathBuf::from("D:\\x")));
    }

    #[test]
    fn bad_options_are_errors() {
        for bad in [
            "app --snapshot --format xml",
            "app --snapshot --format",
            "app --snapshot --out",
            "app --snapshot --bogus",
            "app --snapshot --out=",
        ] {
            assert!(parse(&a(bad)).is_err(), "{bad}");
        }
    }
}
