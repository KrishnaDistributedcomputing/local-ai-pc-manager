//! Linux preview stand-ins for Disk usage actions.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use crate::disk_actions::{interpret_recycle_outcome, PathIdentity, PostDeleteEvidence, Refuse};

pub fn volume_allows_recycle(_path: &Path) -> Result<(), Refuse> {
    Ok(())
}

pub fn refuse_if_ancestor_reparse(_path: &Path) -> Result<(), Refuse> {
    Ok(())
}

pub fn capture_identity(path: &Path) -> Result<PathIdentity, Refuse> {
    let mut h = DefaultHasher::new();
    path.to_string_lossy().hash(&mut h);
    let v = h.finish();
    Ok(PathIdentity {
        volume_serial: (v >> 32) as u32,
        file_index_high: (v >> 16) as u32,
        file_index_low: v as u32,
        is_dir: path.is_dir() || path.to_string_lossy().ends_with('\\') || !path.extension().is_some(),
    })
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
