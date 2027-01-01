//! Linux preview stand-ins for Disk usage actions.

use std::path::Path;

use crate::disk_actions::Refuse;

pub fn volume_allows_recycle(_path: &Path) -> Result<(), Refuse> {
    Ok(())
}

pub fn open_in_explorer(path: &Path) -> Result<String, String> {
    Ok(format!("Preview build: would open {}", path.display()))
}

pub fn move_to_recycle_bin(path: &Path) -> Result<String, String> {
    Ok(format!("Preview build: would move {} to the Recycle Bin", path.display()))
}
