//! Local-only process command lines (v0.16.0).
//!
//! Command lines often hold passwords and tokens. They are fetched only for the Processes
//! details panel and must never be stored in [`crate::inspect::Detail`], snapshots, MCP
//! payloads, agent/cloud prompts, reports or logs. The type system keeps that boundary: this
//! module's types are not referenced by those export paths.

#![forbid(unsafe_code)]

#[cfg(not(windows))]
use crate::cmdline_demo as imp;
#[cfg(windows)]
use crate::cmdline_win as imp;

/// Soft display limit. Longer values are truncated with an ellipsis for the UI.
pub const MAX_DISPLAY_CHARS: usize = 4_096;
/// Hard read limit from Windows (bytes of UTF-16 payload before conversion).
#[cfg_attr(not(windows), allow(dead_code))]
pub const MAX_READ_BYTES: usize = 32_768;

/// A command line that exists only in local UI state. Do not add this field to Detail, Snapshot
/// process rows, MCP JSON, or agent tool text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalCommandLine {
    /// Readable command line (may already be truncated for display).
    Available { text: String, truncated: bool },
    /// Windows refused access (protected, elevated, other session).
    AccessDenied,
    /// The process ended before it could be read.
    Gone,
    /// Empty after stripping, or the OS returned nothing useful.
    Empty,
    /// Fetch failed for another reason shown to the user.
    #[allow(dead_code)] // constructed on Windows and in demos of failure modes
    Unavailable(String),
}

impl LocalCommandLine {
    pub fn label(&self) -> &str {
        match self {
            Self::Available { text, .. } => text,
            Self::AccessDenied => "access denied (needs admin)",
            Self::Gone => "the process has ended",
            Self::Empty => "(no arguments)",
            Self::Unavailable(s) => s,
        }
    }
}

/// Bound and sanitise a raw command line for local display only.
pub fn prepare_display(raw: &str) -> LocalCommandLine {
    let cleaned: String = raw.chars().filter(|c| *c == '\t' || !c.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return LocalCommandLine::Empty;
    }
    if trimmed.chars().count() > MAX_DISPLAY_CHARS {
        let mut out = trimmed.chars().take(MAX_DISPLAY_CHARS).collect::<String>();
        out.push('…');
        return LocalCommandLine::Available { text: out, truncated: true };
    }
    LocalCommandLine::Available { text: trimmed.to_owned(), truncated: false }
}

/// Map an `NtQueryInformationProcess` NTSTATUS into a local UI outcome when the call failed.
/// Success (`status >= 0`) returns `None` so the caller can parse the buffer.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn classify_ntstatus(status: i32) -> Option<LocalCommandLine> {
    if status >= 0 {
        return None;
    }
    let code = status as u32;
    // STATUS_ACCESS_DENIED (0xC0000022) and a related generic denial seen in the field.
    if code == 0xC000_0022 || status == -1_073_741_823 {
        return Some(LocalCommandLine::AccessDenied);
    }
    // STATUS_INVALID_INFO_CLASS (0xC0000003)
    if code == 0xC000_0003 {
        return Some(LocalCommandLine::Unavailable("this Windows version does not expose process command lines this way".into()));
    }
    // STATUS_PROCESS_IS_TERMINATING (0xC000010A) — the process ended during the read.
    if code == 0xC000_010A {
        return Some(LocalCommandLine::Gone);
    }
    Some(LocalCommandLine::Unavailable(format!("could not read the command line (status {status:#x})")))
}

/// Read the command line of a live process for the local UI only.
/// `expected_created` is the FILETIME from selection; Windows verifies it on the same open handle.
pub fn read(pid: u32, name: &str, expected_created: Option<u64>) -> LocalCommandLine {
    imp::read(pid, name, expected_created)
}

/// Selection key for a Reveal fetch: process id and the creation FILETIME taken at selection.
pub type CmdlineKey = (u32, Option<u64>);

/// True when a finished Reveal result still belongs to the process the user has selected.
/// Missing creation times never match (fail closed on PID reuse).
pub fn cmdline_result_matches(selected: CmdlineKey, result: CmdlineKey) -> bool {
    selected.0 == result.0 && creation_matches_expected(selected.1, result.1)
}

/// Compare selection-time creation FILETIME with the time read from the open process handle.
/// Either side missing → not a match (Gone / refuse).
pub fn creation_matches_expected(expected: Option<u64>, actual_from_handle: Option<u64>) -> bool {
    match (expected, actual_from_handle) {
        (Some(want), Some(got)) => want == got,
        _ => false,
    }
}

/// True when a blob of text looks like it contains a raw command-line field we must never export.
/// Used by regression tests that scan MCP/snapshot/agent output.
#[cfg(test)]
pub fn looks_like_exported_cmdline_field(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    low.contains("\"command_line\"") || low.contains("\"cmdline\"") || low.contains("\"commandline\"") || low.contains("command line:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_reveal_for_other_process_is_rejected() {
        let selected_b = (200u32, Some(99u64));
        let result_a = (100u32, Some(11u64));
        assert!(!cmdline_result_matches(selected_b, result_a));
        // Same PID reused by a later process (different creation time).
        assert!(!cmdline_result_matches((100, Some(22)), (100, Some(11))));
        assert!(cmdline_result_matches((100, Some(11)), (100, Some(11))));
        // Missing creation times never match (PID reuse with unknown start time).
        assert!(!cmdline_result_matches((100, None), (100, None)));
        assert!(!cmdline_result_matches((100, None), (100, Some(1))));
    }

    #[test]
    fn handle_creation_time_mismatch_is_gone() {
        assert!(!creation_matches_expected(Some(1), Some(2)), "PID reuse on same handle path");
        assert!(!creation_matches_expected(Some(1), None), "GetProcessTimes failed");
        assert!(!creation_matches_expected(None, Some(1)), "selection had no creation time");
        assert!(!creation_matches_expected(None, None));
        assert!(creation_matches_expected(Some(42), Some(42)));
    }

    #[test]
    fn terminating_process_status_maps_to_gone() {
        assert_eq!(classify_ntstatus(0xC000_010Au32 as i32), Some(LocalCommandLine::Gone));
        assert_eq!(classify_ntstatus(0xC000_010A_u32 as i32).unwrap().label(), "the process has ended");
        assert_eq!(classify_ntstatus(0xC000_0022u32 as i32), Some(LocalCommandLine::AccessDenied));
        assert!(matches!(classify_ntstatus(0xC000_0003u32 as i32), Some(LocalCommandLine::Unavailable(_))));
        assert_eq!(classify_ntstatus(0), None);
    }

    #[test]
    fn prepare_display_strips_controls_and_bounds_length() {
        assert_eq!(prepare_display("  \0\n  "), LocalCommandLine::Empty);
        let long = "a".repeat(MAX_DISPLAY_CHARS + 50);
        match prepare_display(&long) {
            LocalCommandLine::Available { text, truncated } => {
                assert!(truncated);
                assert!(text.ends_with('…'));
                assert_eq!(text.chars().count(), MAX_DISPLAY_CHARS + 1);
            }
            other => panic!("{other:?}"),
        }
        match prepare_display("node.exe --secret=tok\u{0}en") {
            LocalCommandLine::Available { text, truncated } => {
                assert!(!truncated);
                assert_eq!(text, "node.exe --secret=token");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn export_scanner_catches_field_names_not_benign_words() {
        assert!(looks_like_exported_cmdline_field(r#"{"command_line":"x"}"#));
        assert!(looks_like_exported_cmdline_field("Command line: foo"));
        assert!(!looks_like_exported_cmdline_field("command lines are never collected"));
        assert!(!looks_like_exported_cmdline_field(r#"{"name":"cmdline_helper.exe"}"#));
    }

    #[test]
    fn detail_type_has_no_cmdline_field() {
        // Compile-time documentation: Detail must stay free of LocalCommandLine.
        let d = crate::inspect::Detail::default();
        let _ = format!("{d:?}");
        assert!(!format!("{d:?}").to_ascii_lowercase().contains("command"));
    }
}
