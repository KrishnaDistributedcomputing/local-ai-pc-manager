//! Linux / preview stand-in for process command lines.

use crate::cmdline::{prepare_display, LocalCommandLine};

pub fn read(pid: u32, name: &str) -> LocalCommandLine {
    let n = name.to_ascii_lowercase();
    if n == "csrss.exe" || n == "lsass.exe" || pid <= 4 {
        return LocalCommandLine::AccessDenied;
    }
    if n == "gone.exe" {
        return LocalCommandLine::Gone;
    }
    prepare_display(&format!(r#"C:\Tools\{name}" --pid={pid} --marker=local-only-cmdline-{pid}"#))
}
