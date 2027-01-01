//! Linux preview stand-ins for Disk usage actions.

use std::path::Path;

use crate::disk_actions::{interpret_recycle_outcome, PostDeleteEvidence, Refuse};

pub fn volume_allows_recycle(_path: &Path) -> Result<(), Refuse> {
    Ok(())
}

pub fn refuse_if_ancestor_reparse(_path: &Path) -> Result<(), Refuse> {
    Ok(())
}

pub fn open_in_explorer(path: &Path) -> Result<String, String> {
    Ok(format!("Preview build: would open {}", path.display()))
}

pub fn move_to_recycle_bin(path: &Path) -> Result<String, String> {
    // Same outcome interpreter as Windows, with simulated successful Recycle Bin proof.
    interpret_recycle_outcome(None, Some(false), Some(PostDeleteEvidence { hr: 0, recycled_item_created: true, flags: 0 }))
        .into_result(path)
        .map(|msg| format!("Preview build: {msg}"))
}
