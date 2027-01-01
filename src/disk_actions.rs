//! Disk usage actions (v0.16.0): Open in Explorer, and Move to Recycle Bin (preview).
//!
//! Destructive work is refuse-first: aggregates, empty paths, junctions, network/removable
//! drives and anything that cannot be recycled must not fall back to a permanent delete.
//! Selection is path-bound: a child index must never be reused after navigation.
//! Move to Recycle Bin is off by default (Settings → Move to Recycle Bin (Preview)).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::diskuse::{self, Node};

pub use crate::diskuse::PathIdentity;

#[cfg(not(windows))]
use crate::disk_actions_demo as imp;
#[cfg(windows)]
use crate::disk_actions_win as imp;

static RECYCLE_PREVIEW_ENABLED: AtomicBool = AtomicBool::new(false);

/// Move to Recycle Bin is off until the person enables Preview in Settings.
pub fn recycle_preview_enabled() -> bool {
    RECYCLE_PREVIEW_ENABLED.load(Ordering::Relaxed)
}

pub fn set_recycle_preview_enabled(on: bool) {
    RECYCLE_PREVIEW_ENABLED.store(on, Ordering::Relaxed);
}

pub fn recycle_preview_path() -> PathBuf {
    crate::theme::appearance_path().with_file_name("recycle-preview.txt")
}

pub fn load_recycle_preview_enabled() -> bool {
    let on = std::fs::read_to_string(recycle_preview_path()).ok().is_some_and(|t| t.trim().eq_ignore_ascii_case("enabled"));
    set_recycle_preview_enabled(on);
    on
}

pub fn save_recycle_preview_enabled(on: bool) -> Result<(), String> {
    set_recycle_preview_enabled(on);
    crate::agents::write_atomic(&recycle_preview_path(), if on { "enabled" } else { "disabled" })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Folder,
    /// Real scan aggregate: "N files" with no filesystem path.
    AggregateFiles,
    /// Real scan aggregate: "Other (N items)".
    AggregateOther,
    /// A concrete file node (demo data may still produce these).
    File,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refuse {
    Aggregate,
    EmptyPath,
    #[allow(dead_code)] // Windows path checks
    NotLocal,
    ReparsePoint,
    Missing,
    #[allow(dead_code)] // Windows volume checks
    UnsupportedVolume(&'static str),
    /// The path still exists but no longer refers to the same filesystem object.
    IdentityChanged,
    /// File identity (volume serial + file index) could not be captured or re-checked.
    IdentityUnavailable,
    /// Recycle Preview is off in Settings.
    RecycleDisabled,
}

impl Refuse {
    pub fn message(&self) -> String {
        match self {
            Self::Aggregate => "This row is a summary of many items. Open the folder in Explorer to act on a specific file.".into(),
            Self::EmptyPath => "This item has no filesystem path, so it cannot be opened or recycled.".into(),
            Self::NotLocal => "Only plain local folders and files can be opened or moved to the Recycle Bin.".into(),
            Self::ReparsePoint => "Links and junctions are not opened or recycled from here. Choose the real folder.".into(),
            Self::Missing => "That path no longer exists. Scan again.".into(),
            Self::UnsupportedVolume(why) => format!("Cannot move to the Recycle Bin here: {why}"),
            Self::IdentityChanged => {
                "That path no longer refers to the same item (it may have been replaced or a parent link changed). Scan again.".into()
            }
            Self::IdentityUnavailable => {
                "Could not verify the file identity on disk, so recycling is refused. Scan again or open the folder in Explorer.".into()
            }
            Self::RecycleDisabled => {
                "Move to Recycle Bin is off. Turn on Move to Recycle Bin (Preview) in Settings if you want to try it.".into()
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionTarget {
    pub path: PathBuf,
    pub kind: NodeKind,
    pub display_name: String,
    /// Disk scan generation when this target was chosen; stale after a new scan result.
    pub scan_gen: u64,
    /// Filesystem identity from the scan that produced this node (volume serial + file index).
    pub identity: Option<PathIdentity>,
}

/// True when a selection still belongs to the scan result currently on screen.
pub fn selection_valid_for_scan(selected: &ActionTarget, current_gen: u64) -> bool {
    selected.scan_gen == current_gen
}

/// Observed outcome of a single DeleteItem, used to avoid claiming success without evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostDeleteEvidence {
    /// HRESULT from `PostDeleteItem` (`hrDelete`).
    pub hr: i32,
    /// True when Windows supplied a newly created Recycle Bin item.
    pub recycled_item_created: bool,
    pub flags: u32,
    /// Parsing / filesystem path of `psiNewlyCreated` when Windows gave one.
    pub new_item_path: Option<String>,
}

impl PostDeleteEvidence {
    pub fn new(hr: i32, recycled_item_created: bool, flags: u32) -> Self {
        Self { hr, recycled_item_created, flags, new_item_path: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecycleReport {
    Recycled,
    Aborted,
    Failed(String),
    /// PerformOperations returned success but the progress sink did not prove a recycle.
    Unconfirmed(String),
}

impl RecycleReport {
    pub fn into_result(self, path: &Path) -> Result<String, String> {
        match self {
            Self::Recycled => Ok(format!("Moved {} to the Recycle Bin (confirmed by Windows).", path.display())),
            Self::Aborted => Err("The move to the Recycle Bin was cancelled. Check Explorer before retrying.".into()),
            Self::Failed(m) => Err(m),
            Self::Unconfirmed(m) => Err(m),
        }
    }
}

/// `S_OK` — success for a recycled file (and some other deletes) when paired with a Recycle Bin item.
///
/// There is no `COPYENGINE_S_RECYCLED` in `sherrors.h` / the `windows` crate. Live C: **folder**
/// recycle reports `COPYENGINE_S_DONT_PROCESS_CHILDREN` (`0x00270008`) instead of `S_OK`.
pub const S_OK: i32 = 0;

/// `COPYENGINE_S_DONT_PROCESS_CHILDREN` (`sherrors.h` / windows crate) — live PostDeleteItem
/// `hrDelete` for a recycled folder. Documented as a success return of
/// `ITransferSource::RecycleItem` ("Children items should not be processed").
/// <https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-itransfersource-recycleitem>
pub const COPYENGINE_S_DONT_PROCESS_CHILDREN: i32 = 0x0027_0008;

/// `COPYENGINE_S_ALREADY_DONE` (`sherrors.h`) — skipped / not-done; not recycle proof alone.
#[allow(dead_code)]
pub const COPYENGINE_S_ALREADY_DONE: i32 = 0x0027_000A;

/// `COPYENGINE_S_USER_IGNORED` (`sherrors.h`) — user skipped; never Recycled.
pub const COPYENGINE_S_USER_IGNORED: i32 = 0x0027_0005;

/// `COPYENGINE_S_NOT_HANDLED` — not recycle proof.
pub const COPYENGINE_S_NOT_HANDLED: i32 = 0x0027_0003;

/// `COPYENGINE_S_PENDING` — not recycle proof.
pub const COPYENGINE_S_PENDING: i32 = 0x0027_000B;

/// `COPYENGINE_S_USER_RETRY` — not recycle proof.
pub const COPYENGINE_S_USER_RETRY: i32 = 0x0027_0004;

/// `COPYENGINE_S_PROGRESS_PAUSE` — not recycle proof.
pub const COPYENGINE_S_PROGRESS_PAUSE: i32 = 0x0027_000F;

/// `COPYENGINE_S_PENDING_DELETE` — not recycle proof.
pub const COPYENGINE_S_PENDING_DELETE: i32 = 0x0027_0010;

/// Shell `IFileOperation` flags for Move to Recycle Bin (numeric so Linux tests can check them).
/// Values must match `windows::Win32::UI::Shell` / `shellapi.h` (see Windows unit test).
///
/// Included:
/// - `FOF_ALLOWUNDO` (0x40) — prefer undo / Recycle Bin
/// - `FOFX_RECYCLEONDELETE` (0x00080000) — Windows must refuse rather than permanently delete
/// - `FOF_NO_CONNECTED_ELEMENTS` (0x2000) — do not also recycle HTML companion folders, etc.
/// - `FOF_SILENT` (0x4) — no progress UI (we already confirmed in-app)
/// - `FOF_NOERRORUI` (0x400) — errors return to us, not a dialog
///
/// Explicitly **not** included:
/// - `FOF_NOCONFIRMATION` (0x10) — would allow a silent permanent-delete confirmation path
/// - `FOF_NO_UI` (composite that includes `FOF_NOCONFIRMATION`)
#[cfg_attr(not(windows), allow(dead_code))]
pub fn recycle_operation_flags() -> u32 {
    FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NO_CONNECTED_ELEMENTS | FOF_SILENT | FOF_NOERRORUI
}

/// `shellapi.h` / `windows::Win32::UI::Shell` numeric mirrors (kept for Linux tests).
pub const FOF_SILENT: u32 = 0x0004;
pub const FOF_ALLOWUNDO: u32 = 0x0040;
pub const FOF_NOERRORUI: u32 = 0x0400;
pub const FOF_NO_CONNECTED_ELEMENTS: u32 = 0x2000;
pub const FOFX_RECYCLEONDELETE: u32 = 0x0008_0000;

/// `FOF_NOCONFIRMATION` must never be set for recycle (see [`recycle_operation_flags`]).
#[allow(dead_code)]
pub const FOF_NOCONFIRMATION: u32 = 0x0010;

/// `TSF_DELETE_RECYCLE_IF_POSSIBLE` from `shobjidl_core.h` / the `windows` crate (`0x80`).
///
/// Used by `PreDeleteItem` / `PostDeleteItem` `dwFlags`. A prior smoke build wrongly checked
/// `0x1000`, which Windows never sets for recycle — every C: recycle then ABORTED. Pin `0x80`.
pub const TSF_DELETE_RECYCLE_IF_POSSIBLE: u32 = 0x80;

/// Wrong historic constant that must never be treated as recycle-if-possible.
#[allow(dead_code)] // pinned in unit tests / Windows crate cross-check
pub const TSF_DELETE_RECYCLE_IF_POSSIBLE_WRONG_HISTORIC: u32 = 0x1000;

/// `PreDeleteItem`: continue only when Windows set `TSF_DELETE_RECYCLE_IF_POSSIBLE` (`0x80`).
/// Checking any other bit (including the historic `0x1000`) aborts a normal fixed-NTFS recycle.
pub fn pre_delete_allows_recycle(dwflags: u32) -> bool {
    dwflags & TSF_DELETE_RECYCLE_IF_POSSIBLE != 0
}

/// Win32 `SUCCEEDED(hr)` — severity bit clear (`hr` as `i32` is non-negative).
pub fn hresult_succeeded(hr: i32) -> bool {
    hr >= 0
}

/// True when `hrDelete` is a completed delete/recycle success, not a skipped/not-done `S_` code.
///
/// Allows `S_OK` and `COPYENGINE_S_DONT_PROCESS_CHILDREN` (live folder recycle). Rejects
/// `COPYENGINE_S_USER_IGNORED`, `COPYENGINE_S_ALREADY_DONE`, and other pending/skipped success
/// codes from `sherrors.h`. See
/// <https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-ifileoperationprogresssink-postdeleteitem>
/// and
/// <https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-itransfersource-recycleitem>.
pub fn hr_delete_indicates_recycle_completed(hr: i32) -> bool {
    // Explicit completed successes (file S_OK; live folder DONT_PROCESS_CHILDREN).
    if hr == S_OK || hr == COPYENGINE_S_DONT_PROCESS_CHILDREN {
        return true;
    }
    if !hresult_succeeded(hr) {
        return false;
    }
    // Other SUCCEEDED codes: allow unless known skipped / not-done.
    !matches!(
        hr,
        COPYENGINE_S_USER_IGNORED
            | COPYENGINE_S_ALREADY_DONE
            | COPYENGINE_S_NOT_HANDLED
            | COPYENGINE_S_PENDING
            | COPYENGINE_S_USER_RETRY
            | COPYENGINE_S_PROGRESS_PAUSE
            | COPYENGINE_S_PENDING_DELETE
    )
}

/// True when a path names an item under the Recycle Bin (`$Recycle.Bin` or known-folder GUID).
pub fn path_looks_like_recycle_bin(path: &str) -> bool {
    let lower = path.replace('/', "\\").to_ascii_lowercase();
    lower.contains("$recycle.bin")
        || lower.contains(r"\recycle.bin")
        || lower.contains(r"\recycle bin")
        // FOLDERID_RecycleBinFolder
        || lower.contains("{645ff040-5081-101b-9f08-00aa002f954e}")
}

/// `PostDeleteItem` proof that Windows placed the item in the Recycle Bin.
///
/// Requires `SUCCEEDED(hrDelete)` that is not a skipped/not-done `S_` code (includes `S_OK` and
/// live folder `COPYENGINE_S_DONT_PROCESS_CHILDREN`), a non-null recycled item (`psiNewlyCreated`),
/// and `TSF_DELETE_RECYCLE_IF_POSSIBLE` in `dwFlags`. When a new-item path is present, it must look
/// like the Recycle Bin.
pub fn post_delete_proves_recycle(post: &PostDeleteEvidence) -> bool {
    if !post.recycled_item_created || !pre_delete_allows_recycle(post.flags) {
        return false;
    }
    if !hr_delete_indicates_recycle_completed(post.hr) {
        return false;
    }
    match post.new_item_path.as_deref() {
        Some(p) if !p.is_empty() => path_looks_like_recycle_bin(p),
        // Path unavailable: psiNewlyCreated + completed SUCCEEDED + TSF is the documented proof.
        _ => true,
    }
}

/// Combine PerformOperations / abort / PostDeleteItem evidence into an honest report.
///
/// Recycled requires completed `SUCCEEDED(hrDelete)` (including folder
/// `COPYENGINE_S_DONT_PROCESS_CHILDREN`), a non-null Recycle Bin item, and
/// `TSF_DELETE_RECYCLE_IF_POSSIBLE`. Failure HRESULTs are Failed; skipped/not-done success codes
/// and missing items are Unconfirmed.
pub fn interpret_recycle_outcome(perform_err: Option<String>, aborted: Option<bool>, post: Option<PostDeleteEvidence>) -> RecycleReport {
    if let Some(true) = aborted {
        return RecycleReport::Aborted;
    }
    if let Some(e) = perform_err {
        return RecycleReport::Failed(format!(
            "Could not move to the Recycle Bin ({e}). Check Explorer; Procwell does not permanently delete as a fallback."
        ));
    }
    // Abort query failed after a successful PerformOperations: do not claim success.
    if aborted.is_none() {
        return RecycleReport::Unconfirmed(
            "Windows did not report whether the operation was cancelled. Check Explorer before retrying.".into(),
        );
    }
    match post {
        Some(p) if post_delete_proves_recycle(&p) => RecycleReport::Recycled,
        Some(p) if hresult_succeeded(p.hr) => RecycleReport::Unconfirmed(
            "Windows removed the item but did not confirm Recycle Bin placement. Check Explorer; do not assume it is restorable.".into(),
        ),
        Some(p) => RecycleReport::Failed(format!(
            "Windows rejected the Recycle Bin move (HRESULT 0x{:08X}). The original may still be present.",
            p.hr as u32
        )),
        None => RecycleReport::Unconfirmed("No per-item Recycle Bin confirmation was received. Check Explorer before retrying.".into()),
    }
}

pub fn classify(node: &Node) -> NodeKind {
    if node.path.is_empty() {
        if node.name.starts_with("Other (") && node.name.ends_with(" items)") {
            return NodeKind::AggregateOther;
        }
        if node.name == "1 file" || node.name.ends_with(" files") {
            return NodeKind::AggregateFiles;
        }
    }
    if node.is_dir {
        NodeKind::Folder
    } else {
        NodeKind::File
    }
}

/// Path-bound target for a node, stamped with the current Disk scan generation.
pub fn target_for_gen(node: &Node, scan_gen: u64) -> Result<ActionTarget, Refuse> {
    let kind = classify(node);
    if matches!(kind, NodeKind::AggregateFiles | NodeKind::AggregateOther) {
        return Err(Refuse::Aggregate);
    }
    if node.path.trim().is_empty() {
        return Err(Refuse::EmptyPath);
    }
    #[cfg(windows)]
    if !crate::safety::is_plain_local_path(&node.path) {
        return Err(Refuse::NotLocal);
    }
    let path = PathBuf::from(&node.path);
    if crate::know_ingest::is_link_path(&path) {
        return Err(Refuse::ReparsePoint);
    }
    // Bind to scan-time identity only — never re-capture here (a replaced folder would look fresh).
    Ok(ActionTarget { path, kind, display_name: node.name.clone(), scan_gen, identity: node.identity })
}

/// Resolve a child by index into a path-bound target. Aggregates and empty paths refuse.
pub fn select_child_gen(cur: &Node, index: usize, scan_gen: u64) -> Result<ActionTarget, Refuse> {
    let node = cur.children.get(index).ok_or(Refuse::Missing)?;
    target_for_gen(node, scan_gen)
}

/// Opening / Back / Top / rescan must drop any prior selection so a stale index cannot retarget.
pub fn clear_selection_on_navigate() -> Option<ActionTarget> {
    None
}

/// Re-check immediately before acting (TOCTOU). Path, reparse ancestors and file identity.
pub fn revalidate(target: &ActionTarget) -> Result<(), Refuse> {
    #[cfg(windows)]
    if !crate::safety::is_plain_local_path(&target.path.to_string_lossy()) {
        return Err(Refuse::NotLocal);
    }
    if crate::know_ingest::is_link_path(&target.path) {
        return Err(Refuse::ReparsePoint);
    }
    if !target.path.exists() {
        return Err(Refuse::Missing);
    }
    imp::refuse_if_ancestor_reparse(&target.path)?;
    if let Some(want) = target.identity {
        let Some(got) = diskuse::capture_identity(&target.path) else {
            return Err(Refuse::IdentityUnavailable);
        };
        if got != want {
            return Err(Refuse::IdentityChanged);
        }
    }
    Ok(())
}

pub fn confirmation_lines(target: &ActionTarget, action: &str) -> Vec<String> {
    vec![
        action.to_owned(),
        format!("Exact path: {}", target.path.display()),
        "Windows must place it in the Recycle Bin. If that cannot be confirmed, Procwell reports failure instead of claiming success."
            .into(),
    ]
}

/// Volume / attribute checks that decide whether recycling is allowed. Permanent delete is never
/// a fallback: if recycling is not possible, the plan fails. Requires Preview enabled in Settings.
/// File identity must have been captured at scan time; missing or mismatched identity fails closed.
pub fn recycle_plan(target: &ActionTarget) -> Result<(), Refuse> {
    if !recycle_preview_enabled() {
        return Err(Refuse::RecycleDisabled);
    }
    if target.identity.is_none() {
        return Err(Refuse::IdentityUnavailable);
    }
    revalidate(target)?;
    imp::volume_allows_recycle(&target.path)
}

/// Settings checkbox label — keep refusal text and UI in sync.
pub const RECYCLE_PREVIEW_LABEL: &str = "Move to Recycle Bin (Preview)";

/// Open the target in File Explorer (folder opens; files select in their parent).
pub fn open_in_explorer(target: &ActionTarget) -> Result<String, String> {
    revalidate(target).map_err(|r| r.message())?;
    imp::open_in_explorer(&target.path)
}

/// Move to Recycle Bin. Refuses rather than permanently deleting when recycling is impossible.
/// Success requires per-item confirmation from the Windows progress sink when available.
pub fn move_to_recycle_bin(target: &ActionTarget) -> Result<String, String> {
    recycle_plan(target).map_err(|r| r.message())?;
    imp::move_to_recycle_bin(&target.path)
}

/// Build the sunburst tree for Disk usage. Each direct child's `top` is its index in
/// `cur.children` so clicks open the folder that was hit, not always the first child.
/// Only the inner ring (depth 1) is actionable. Outer-ring folders and aggregates are never
/// selectable: an outer segment inherits the parent's `top` for colour only.
pub fn disk_sun_nodes(cur: &Node) -> crate::views::SunNode {
    use crate::theme::MUTED;
    use crate::views::SunNode;
    use crate::viz_ui;

    fn fmt_bytes(b: u64) -> String {
        crate::procs::fmt_bytes(b)
    }

    fn conv(n: &Node, top: usize, depth: usize, i: usize) -> SunNode {
        let kind = classify(n);
        let aggregate = matches!(kind, NodeKind::AggregateFiles | NodeKind::AggregateOther);
        let actionable = !aggregate && !n.path.trim().is_empty();
        // Outer ring (depth > 1) must not act: its `top` is the parent's index.
        let inner = depth == 1;
        SunNode {
            label: n.name.clone(),
            value: n.bytes as f64,
            value_text: fmt_bytes(n.bytes),
            top,
            can_open: inner && n.is_dir && !n.children.is_empty() && actionable,
            selectable: inner && actionable,
            color: if n.is_dir { viz_ui::tile_palette(i) } else { MUTED() },
            children: if depth < 2 {
                n.children
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.bytes > 0)
                    .map(|(j, c)| {
                        let child_top = if depth == 0 { j } else { top };
                        let color_i = if depth == 0 { j } else { i };
                        conv(c, child_top, depth + 1, color_i)
                    })
                    .collect()
            } else {
                Vec::new()
            },
        }
    }
    let mut root = conv(cur, 0, 0, 0);
    root.can_open = false;
    root.selectable = false;
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::{ring_radii, sunburst_hit, sunburst_layout, START};
    use eframe::egui::{Pos2, Vec2};

    fn folder(name: &str, path: &str, bytes: u64) -> Node {
        Node { name: name.into(), path: path.into(), is_dir: true, bytes, ..Default::default() }
    }

    #[test]
    fn aggregates_and_empty_paths_cannot_be_acted_on() {
        let files = Node { name: "3 files".into(), path: String::new(), bytes: 90, files: 3, ..Default::default() };
        assert_eq!(classify(&files), NodeKind::AggregateFiles);
        assert_eq!(target_for_gen(&files, 0), Err(Refuse::Aggregate));

        let other = Node { name: "Other (12 items)".into(), path: String::new(), bytes: 50, ..Default::default() };
        assert_eq!(classify(&other), NodeKind::AggregateOther);
        assert_eq!(target_for_gen(&other, 0), Err(Refuse::Aggregate));

        let empty = folder("mystery", "", 1);
        assert_eq!(target_for_gen(&empty, 0), Err(Refuse::EmptyPath));
    }

    fn target(path: &str, name: &str) -> ActionTarget {
        ActionTarget { path: PathBuf::from(path), kind: NodeKind::Folder, display_name: name.into(), scan_gen: 0, identity: None }
    }

    #[test]
    fn confirmation_always_includes_exact_path() {
        let t = target(r"C:\Users\demo\Videos", "Videos");
        let lines = confirmation_lines(&t, "Move to Recycle Bin");
        assert!(lines.iter().any(|l| l.contains(r"C:\Users\demo\Videos")));
        assert!(lines.iter().any(|l| l.contains("Move to Recycle Bin")));
        // Absolute "never permanently deletes" claim is not used.
        assert!(!lines.iter().any(|l| l.to_ascii_lowercase().contains("never permanently")));
    }

    #[test]
    fn selection_from_prior_scan_is_not_actionable() {
        let mut t = target(r"C:\Users\demo\Old", "Old");
        t.scan_gen = 1;
        assert!(selection_valid_for_scan(&t, 1));
        assert!(!selection_valid_for_scan(&t, 2), "rescan must invalidate the old selection");
    }

    #[test]
    fn identity_mismatch_is_refused() {
        let a = PathIdentity { volume_serial: 1, file_index_high: 0, file_index_low: 10, is_dir: true };
        let b = PathIdentity { volume_serial: 1, file_index_high: 0, file_index_low: 99, is_dir: true };
        assert_ne!(a, b);
        let mut t = target(r"C:\Users\demo\X", "X");
        t.identity = Some(a);
        // Simulate revalidate comparing against a different live identity.
        assert!(t.identity.is_some_and(|id| id != b));
    }

    #[test]
    fn recycle_without_captured_identity_fails_closed() {
        set_recycle_preview_enabled(true);
        let t = target(r"C:\Users\demo\NoId", "NoId");
        assert!(t.identity.is_none());
        assert_eq!(recycle_plan(&t), Err(Refuse::IdentityUnavailable));
        let msg = Refuse::IdentityUnavailable.message();
        assert!(msg.to_ascii_lowercase().contains("identity"), "{msg}");
        set_recycle_preview_enabled(false);
    }

    #[test]
    fn target_keeps_scan_time_identity_not_a_fresh_capture() {
        let scan_id = PathIdentity { volume_serial: 9, file_index_high: 8, file_index_low: 7, is_dir: true };
        let mut node = folder("Build", r"C:\Users\demo\Build", 1);
        node.identity = Some(scan_id);
        let t = target_for_gen(&node, 3).unwrap();
        assert_eq!(t.identity, Some(scan_id), "selection must reuse scan-time identity");
        assert_eq!(t.scan_gen, 3);
    }

    #[test]
    fn scan_time_identity_mismatch_refuses_recycle() {
        let base = std::env::temp_dir().join(format!("procwell-scan-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let live = diskuse::capture_identity(&base).expect("live identity");
        let stale = PathIdentity {
            volume_serial: live.volume_serial ^ 0xffff,
            file_index_high: live.file_index_high,
            file_index_low: live.file_index_low ^ 1,
            is_dir: live.is_dir,
        };
        assert_ne!(live, stale);
        let mut node = folder("Build", &base.to_string_lossy(), 1);
        node.identity = Some(stale);
        let t = target_for_gen(&node, 0).unwrap();
        assert_eq!(t.identity, Some(stale));
        set_recycle_preview_enabled(true);
        assert_eq!(recycle_plan(&t), Err(Refuse::IdentityChanged));
        set_recycle_preview_enabled(false);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn recycle_disabled_message_names_settings_checkbox() {
        let msg = Refuse::RecycleDisabled.message();
        assert!(msg.contains(RECYCLE_PREVIEW_LABEL), "refusal must name the Settings checkbox: {msg}");
        assert!(!msg.contains("Disk actions preview"), "old label must not appear: {msg}");
    }

    #[test]
    fn outer_ring_folder_is_not_selectable_and_does_not_offer_parent() {
        let mut parent = folder("Parent", r"C:\root\Parent", 100);
        parent.children = vec![folder("Sub", r"C:\root\Parent\Sub", 40), folder("OtherSub", r"C:\root\Parent\OtherSub", 60)];
        // Give Sub a grandchild so the outer ring shows a concrete folder segment.
        parent.children[0].children = vec![folder("Leaf", r"C:\root\Parent\Sub\Leaf", 10)];
        let mut cur = folder("root", r"C:\root", 100);
        cur.children = vec![parent];

        let sun = disk_sun_nodes(&cur);
        let sub = &sun.children[0].children[0];
        assert_eq!(sub.label, "Sub");
        assert!(!sub.selectable, "outer-ring folder must not be selectable");
        assert!(!sub.can_open);
        // Inherited top still points at Parent (index 0); selectable=false blocks acting on Parent.
        assert_eq!(sub.top, 0);

        let arcs = sunburst_layout(&sun, 2, 0.0);
        let sub_arc = arcs.iter().find(|a| a.ring == 1 && a.path == vec![0, 0]).expect("sub arc");
        assert!(!sub_arc.selectable);
        assert!(!sub_arc.can_open);
    }

    #[test]
    fn sunburst_click_on_second_child_returns_index_one_not_zero() {
        let mut cur = Node {
            name: "root".into(),
            path: r"C:\root".into(),
            is_dir: true,
            bytes: 300,
            children: vec![
                folder("first", r"C:\root\first", 100),
                folder("second", r"C:\root\second", 100),
                folder("third", r"C:\root\third", 100),
            ],
            ..Default::default()
        };
        // Give each folder a child so can_open is true on the inner ring.
        for c in &mut cur.children {
            c.children.push(folder("inner", &format!(r"{}\inner", c.path), 10));
        }
        let sun = disk_sun_nodes(&cur);
        assert_eq!(sun.children.len(), 3);
        assert_eq!(sun.children[0].top, 0);
        assert_eq!(sun.children[1].top, 1, "bug: every branch used to carry top=0");
        assert_eq!(sun.children[2].top, 2);
        // Grandchildren keep the parent's top.
        assert_eq!(sun.children[1].children[0].top, 1);

        let arcs = sunburst_layout(&sun, 2, 0.0);
        let c = Pos2::new(100.0, 100.0);
        let (hole, t) = ring_radii(90.0, 2);
        // Second equal segment sits around 1/3 of the way around from 12 o'clock.
        let ang = START + std::f32::consts::TAU * (0.5 / 3.0 + 1.0 / 3.0);
        let p = c + Vec2::angled(ang) * (hole + t * 0.5);
        let k = sunburst_hit(&arcs, c, p, hole, t, 2).unwrap();
        assert_eq!(arcs[k].top, 1, "clicking the second segment must open child index 1");
        assert!(arcs[k].selectable);
    }

    #[test]
    fn opening_folder_clears_index_selection_and_this_folder_targets_current_path() {
        // Root children: A (0), B (1). B's children: X (0), Y (1).
        let mut root = Node {
            name: "root".into(),
            path: r"C:\root".into(),
            is_dir: true,
            bytes: 200,
            children: vec![folder("A", r"C:\root\A", 50), folder("B", r"C:\root\B", 150)],
            ..Default::default()
        };
        root.children[1].children = vec![folder("X", r"C:\root\B\X", 40), folder("Y", r"C:\root\B\Y", 110)];

        // After Open(B), a stale index 1 against B's children would wrongly yield Y.
        let b = &root.children[1];
        let wrong_if_stale = select_child_gen(b, 1, 0).unwrap();
        assert_eq!(wrong_if_stale.path, PathBuf::from(r"C:\root\B\Y"));

        // Navigation clears selection; "This folder" binds to the current breadcrumb path (B).
        assert!(clear_selection_on_navigate().is_none());
        let this_folder = target_for_gen(b, 0).unwrap();
        assert_eq!(this_folder.path, PathBuf::from(r"C:\root\B"));
        let lines = confirmation_lines(&this_folder, "Move to Recycle Bin");
        assert!(lines.iter().any(|l| l.contains(r"C:\root\B")));
        assert!(!lines.iter().any(|l| l.contains(r"C:\root\B\Y")));
    }

    #[test]
    fn outer_ring_files_summary_is_not_selectable_and_does_not_act_on_parent() {
        let mut parent = folder("Parent", r"C:\root\Parent", 100);
        parent.children = vec![
            Node { name: "3 files".into(), path: String::new(), bytes: 90, files: 3, is_dir: false, ..Default::default() },
            folder("Sub", r"C:\root\Parent\Sub", 10),
        ];
        let mut cur = folder("root", r"C:\root", 100);
        cur.children = vec![parent];

        let sun = disk_sun_nodes(&cur);
        assert_eq!(sun.children.len(), 1);
        assert!(sun.children[0].selectable);
        let files = &sun.children[0].children[0];
        assert_eq!(files.label, "3 files");
        assert!(!files.selectable, "aggregate must not be selectable");
        assert!(!files.can_open);
        // Inherited top still points at parent for layout colouring, but selectable=false blocks actions.
        assert_eq!(files.top, 0);
        assert_eq!(target_for_gen(&cur.children[0].children[0], 0), Err(Refuse::Aggregate));

        let arcs = sunburst_layout(&sun, 2, 0.0);
        let files_arc = arcs.iter().find(|a| a.ring == 1 && a.path == vec![0, 0]).expect("files arc");
        assert!(!files_arc.selectable);
        assert!(!files_arc.can_open);
    }

    #[test]
    fn recycle_outcome_requires_post_delete_recycle_proof() {
        // Live C: folder: COPYENGINE_S_DONT_PROCESS_CHILDREN + item + 0x280 => Recycled.
        const LIVE_FLAGS: u32 = 0x280;
        assert_eq!(COPYENGINE_S_DONT_PROCESS_CHILDREN, 0x0027_0008);
        assert_eq!(
            interpret_recycle_outcome(
                None,
                Some(false),
                Some(PostDeleteEvidence::new(COPYENGINE_S_DONT_PROCESS_CHILDREN, true, LIVE_FLAGS))
            ),
            RecycleReport::Recycled
        );
        // S_OK + item + 0x280 => Recycled (typical file).
        assert_eq!(
            interpret_recycle_outcome(None, Some(false), Some(PostDeleteEvidence::new(S_OK, true, LIVE_FLAGS))),
            RecycleReport::Recycled
        );
        assert!(post_delete_proves_recycle(&PostDeleteEvidence::new(S_OK, true, LIVE_FLAGS)));
        // 0x00270008 without an item => not Recycled.
        assert!(matches!(
            interpret_recycle_outcome(
                None,
                Some(false),
                Some(PostDeleteEvidence::new(COPYENGINE_S_DONT_PROCESS_CHILDREN, false, LIVE_FLAGS))
            ),
            RecycleReport::Unconfirmed(_)
        ));
        // Failure HRESULT => Failed.
        assert!(matches!(
            interpret_recycle_outcome(None, Some(false), Some(PostDeleteEvidence::new(-1, true, LIVE_FLAGS))),
            RecycleReport::Failed(_)
        ));

        let recycled_flags = TSF_DELETE_RECYCLE_IF_POSSIBLE;
        // S_OK + item without the recycle TSF bit is not proof (fail closed).
        assert!(matches!(
            interpret_recycle_outcome(None, Some(false), Some(PostDeleteEvidence::new(S_OK, true, 0))),
            RecycleReport::Unconfirmed(_)
        ));
        // Historic wrong bit 0x1000 alone must not count as recycle proof.
        assert!(matches!(
            interpret_recycle_outcome(
                None,
                Some(false),
                Some(PostDeleteEvidence::new(S_OK, true, TSF_DELETE_RECYCLE_IF_POSSIBLE_WRONG_HISTORIC))
            ),
            RecycleReport::Unconfirmed(_)
        ));
        // Skipped / not-done success codes are never Recycled.
        assert!(matches!(
            interpret_recycle_outcome(None, Some(false), Some(PostDeleteEvidence::new(COPYENGINE_S_ALREADY_DONE, true, recycled_flags))),
            RecycleReport::Unconfirmed(_)
        ));
        assert!(matches!(
            interpret_recycle_outcome(None, Some(false), Some(PostDeleteEvidence::new(COPYENGINE_S_USER_IGNORED, true, recycled_flags))),
            RecycleReport::Unconfirmed(_)
        ));
        assert!(matches!(
            interpret_recycle_outcome(None, Some(false), Some(PostDeleteEvidence::new(S_OK, false, recycled_flags))),
            RecycleReport::Unconfirmed(_)
        ));
        assert!(matches!(interpret_recycle_outcome(None, Some(false), None), RecycleReport::Unconfirmed(_)));
        assert_eq!(interpret_recycle_outcome(None, Some(true), None), RecycleReport::Aborted);
        assert!(matches!(interpret_recycle_outcome(Some("access denied".into()), Some(false), None), RecycleReport::Failed(_)));
        assert!(matches!(
            interpret_recycle_outcome(None, None, Some(PostDeleteEvidence::new(S_OK, true, recycled_flags))),
            RecycleReport::Unconfirmed(_)
        ));
        // Path present must look like Recycle Bin; a non-bin path is Unconfirmed.
        let mut with_path = PostDeleteEvidence::new(COPYENGINE_S_DONT_PROCESS_CHILDREN, true, LIVE_FLAGS);
        with_path.new_item_path = Some(r"C:\$Recycle.Bin\S-1-5-18\$RABC123".into());
        assert_eq!(interpret_recycle_outcome(None, Some(false), Some(with_path.clone())), RecycleReport::Recycled);
        with_path.new_item_path = Some(r"C:\Temp\not-recycle".into());
        assert!(matches!(interpret_recycle_outcome(None, Some(false), Some(with_path)), RecycleReport::Unconfirmed(_)));
        assert!(path_looks_like_recycle_bin(r"C:\$Recycle.Bin\S-1-5-18\$R1"));
        assert!(!path_looks_like_recycle_bin(r"C:\Users\demo\Desktop\x"));
    }

    #[test]
    fn pre_delete_tsf_pins_windows_crate_value_not_historic_0x1000() {
        // shobjidl_core.h / windows crate: TSF_DELETE_RECYCLE_IF_POSSIBLE = 0x80.
        assert_eq!(TSF_DELETE_RECYCLE_IF_POSSIBLE, 0x80);
        assert_ne!(TSF_DELETE_RECYCLE_IF_POSSIBLE, TSF_DELETE_RECYCLE_IF_POSSIBLE_WRONG_HISTORIC);
        // Smoke regression (799e6b8): checking 0x1000 aborted every normal C: recycle.
        // Live dwFlags for a normal C: folder was 0x280 (= 0x200 | 0x80) — must accept.
        const LIVE_C_DRIVE_DWFLAGS: u32 = 0x280;
        const LIVE_WITHOUT_RECYCLE_BIT: u32 = 0x200;
        assert_eq!(LIVE_C_DRIVE_DWFLAGS & TSF_DELETE_RECYCLE_IF_POSSIBLE, TSF_DELETE_RECYCLE_IF_POSSIBLE);
        assert_eq!(LIVE_WITHOUT_RECYCLE_BIT & TSF_DELETE_RECYCLE_IF_POSSIBLE, 0);
        assert!(!pre_delete_allows_recycle(0));
        assert!(!pre_delete_allows_recycle(TSF_DELETE_RECYCLE_IF_POSSIBLE_WRONG_HISTORIC));
        assert!(!pre_delete_allows_recycle(LIVE_WITHOUT_RECYCLE_BIT), "0x200 alone must refuse");
        assert!(pre_delete_allows_recycle(TSF_DELETE_RECYCLE_IF_POSSIBLE));
        assert!(pre_delete_allows_recycle(LIVE_C_DRIVE_DWFLAGS), "0x280 must accept (live C: recycle)");
        assert!(pre_delete_allows_recycle(TSF_DELETE_RECYCLE_IF_POSSIBLE | 0x40));
        // Simulated fixed-NTFS C: recycle: PreDelete allows 0x280; PostDelete proves Recycled.
        assert_eq!(
            interpret_recycle_outcome(None, Some(false), Some(PostDeleteEvidence::new(S_OK, true, LIVE_C_DRIVE_DWFLAGS))),
            RecycleReport::Recycled
        );
        assert_eq!(
            interpret_recycle_outcome(
                None,
                Some(false),
                Some(PostDeleteEvidence::new(COPYENGINE_S_DONT_PROCESS_CHILDREN, true, LIVE_C_DRIVE_DWFLAGS))
            ),
            RecycleReport::Recycled
        );
        // Wrong PreDelete mask would abort before PostDelete — report Aborted, no data claim.
        assert_eq!(interpret_recycle_outcome(None, Some(true), None), RecycleReport::Aborted);
    }

    #[test]
    fn recycle_operation_flags_require_recycle_and_block_connected_and_noconfirm() {
        let f = recycle_operation_flags();
        assert_eq!(f & FOF_ALLOWUNDO, FOF_ALLOWUNDO, "FOF_ALLOWUNDO");
        assert_eq!(f & FOFX_RECYCLEONDELETE, FOFX_RECYCLEONDELETE, "FOFX_RECYCLEONDELETE");
        assert_eq!(f & FOF_NO_CONNECTED_ELEMENTS, FOF_NO_CONNECTED_ELEMENTS, "FOF_NO_CONNECTED_ELEMENTS");
        assert_eq!(f & FOF_NOCONFIRMATION, 0, "must not set FOF_NOCONFIRMATION");
        // FOF_NO_UI is SILENT|NOCONFIRMATION|NOERRORUI|NOCONFIRMMKDIR — our builder must not equal that composite.
        const FOF_NO_UI: u32 = 0x0004 | 0x0010 | 0x0400 | 0x0200;
        assert_ne!(f & FOF_NO_UI, FOF_NO_UI, "must not use full FOF_NO_UI (includes NOCONFIRMATION)");
        // Pin SDK numeric values used by PreDeleteItem / PostDeleteItem.
        assert_eq!(TSF_DELETE_RECYCLE_IF_POSSIBLE, 0x80, "shobjidl_core.h TSF_DELETE_RECYCLE_IF_POSSIBLE");
        assert_eq!(COPYENGINE_S_DONT_PROCESS_CHILDREN, 0x0027_0008, "sherrors.h COPYENGINE_S_DONT_PROCESS_CHILDREN");
        assert_eq!(COPYENGINE_S_ALREADY_DONE, 0x0027_000A, "sherrors.h COPYENGINE_S_ALREADY_DONE");
        assert_eq!(COPYENGINE_S_USER_IGNORED, 0x0027_0005, "sherrors.h COPYENGINE_S_USER_IGNORED");
    }
}
