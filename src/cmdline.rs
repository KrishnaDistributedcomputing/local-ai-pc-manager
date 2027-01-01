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

/// Read the command line of a live process for the local UI only.
pub fn read(pid: u32, name: &str) -> LocalCommandLine {
    imp::read(pid, name)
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
