//! Linux / preview stand-in for process command lines.

use crate::cmdline::{creation_matches_expected, prepare_display, LocalCommandLine};

/// Demo identity: `pid * 1000`, so tests can pass a mismatched expected creation time.
pub fn demo_created(pid: u32) -> u64 {
    u64::from(pid).saturating_mul(1000)
}

pub fn read(pid: u32, name: &str, expected_created: Option<u64>) -> LocalCommandLine {
    let n = name.to_ascii_lowercase();
    if n == "csrss.exe" || n == "lsass.exe" || pid <= 4 {
        return LocalCommandLine::AccessDenied;
    }
    if n == "gone.exe" {
        return LocalCommandLine::Gone;
    }
    // Same rule as Windows: creation time from the "open" must match selection.
    if !creation_matches_expected(expected_created, Some(demo_created(pid))) {
        return LocalCommandLine::Gone;
    }
    prepare_display(&format!(r#"C:\Tools\{name}" --pid={pid} --marker=local-only-cmdline-{pid}"#))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_read_returns_gone_when_creation_mismatches() {
        assert_eq!(read(42, "app.exe", Some(1)), LocalCommandLine::Gone);
        assert!(matches!(read(42, "app.exe", Some(demo_created(42))), LocalCommandLine::Available { .. }));
    }
}
