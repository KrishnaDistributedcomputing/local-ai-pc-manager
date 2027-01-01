//! Read-only MCP tools added in v0.14.0: memory breakdown, disk usage of a folder, which
//! programs have a file open, and the trust check (unsigned or invalid signatures). Nothing
//! here changes the PC, scans the disk for longer than needed, or contacts VirusTotal.

#![forbid(unsafe_code)]

use serde_json::{json, Value};

use super::host::Host;
use super::tools::{int_arg, path_arg};
use crate::diskuse::{self, Node, Progress};

fn mb(b: u64) -> f64 {
    (b as f64 / 1_048_576.0 * 10.0).round() / 10.0
}

pub fn memory_breakdown(_h: &dyn Host, a: &Value) -> Result<Value, String> {
    let limit = int_arg(a, "limit", 20, 1, 200)? as usize;
    let b = crate::meminfo::breakdown()?;
    let s = &b.system;
    let procs: Vec<Value> = b
        .procs
        .iter()
        .take(limit)
        .map(|p| {
            json!({
                "pid": p.pid,
                "name": p.name,
                "working_set_mb": mb(p.working_set),
                "private_bytes_mb": mb(p.private_bytes),
                "peak_working_set_mb": mb(p.peak_working_set),
            })
        })
        .collect();
    Ok(json!({
        "physical_total_mb": mb(s.physical_total),
        "physical_in_use_mb": mb(s.in_use()),
        "physical_available_mb": mb(s.physical_available),
        "cached_mb": mb(s.cached),
        "free_mb": mb(s.physical_available.saturating_sub(s.cached)),
        "commit_total_mb": mb(s.commit_total),
        "commit_limit_mb": mb(s.commit_limit),
        "commit_peak_mb": mb(s.commit_peak),
        "kernel_paged_mb": mb(s.kernel_paged),
        "kernel_nonpaged_mb": mb(s.kernel_nonpaged),
        "handles": s.handles,
        "processes": s.processes,
        "threads": s.threads,
        "top_processes_by_private_bytes": procs,
        "processes_not_readable": b.not_readable,
        "note": "Working sets include memory shared between processes. Sizes are MB (1 MB = 1048576 bytes).",
    }))
}

/// Disk-usage JSON for MCP: profile-folder names become stable placeholders.
fn exported_disk_tree(root: &Node) -> Node {
    let mut tree = root.clone();
    let map = crate::profiles::ExportMap::for_export(&tree);
    crate::profiles::redact_disk_tree(&mut tree, &map);
    tree
}

fn node_json(n: &Node, depth: usize, limit: usize) -> Value {
    let mut v = json!({
        "name": n.name,
        "path": n.path,
        "kind": if n.is_dir { "folder" } else { "file" },
        "size_mb": mb(n.bytes),
        "files": n.files,
    });
    if depth > 0 && !n.children.is_empty() {
        let kids: Vec<Value> = n.children.iter().take(limit).map(|c| node_json(c, depth - 1, limit)).collect();
        v["children"] = Value::Array(kids);
    }
    v
}

pub fn disk_usage(_h: &dyn Host, a: &Value) -> Result<Value, String> {
    let path = path_arg(a, "path")?.filter(|p| !p.trim().is_empty()).ok_or("path is required: a local folder such as C:\\Users")?;
    let depth = int_arg(a, "depth", 1, 0, 3)? as usize;
    let limit = int_arg(a, "limit", 20, 1, 60)? as usize;
    let folder = diskuse::check_folder(&path)?;
    // Always scan the validated folder. Demo sample trees are for the in-app Disk usage page
    // (`sysx_page`); substituting them here hid real profile names and broke redaction tests under
    // TOOLBOX_DEMO=1 on Linux.
    let r = diskuse::scan(&folder, &Progress::default())?;
    let space = diskuse::drive_space(&folder);
    Ok(json!({
        "folder": node_json(&exported_disk_tree(&r.root), depth + 1, limit),
        "drive_total_mb": space.map(|s| mb(s.0)),
        "drive_free_mb": space.map(|s| mb(s.1)),
        "folders_not_readable": r.not_readable,
        "links_skipped": r.skipped,
        "stopped_at_item_limit": r.truncated,
        "seconds": (r.seconds * 10.0).round() / 10.0,
        "note": "Read-only. Links and junctions are not followed.",
    }))
}

pub fn who_uses_file(_h: &dyn Host, a: &Value) -> Result<Value, String> {
    let path = path_arg(a, "path")?.filter(|p| !p.trim().is_empty()).ok_or("path is required: the full path of a file")?;
    let p = if cfg!(not(windows)) && std::env::var_os("TOOLBOX_DEMO").is_some() {
        path.trim().to_owned()
    } else {
        crate::filelock::check_file(&path)?
    };
    let users = crate::filelock::who_uses(&p)?;
    let list: Vec<Value> = users.iter().map(|u| json!({ "pid": u.pid, "name": u.name, "type": u.kind })).collect();
    Ok(json!({
        "path": p,
        "users": list,
        "count": users.len(),
        "note": "From the Windows Restart Manager. Programs of other users or some services may not be listed without administrator rights.",
    }))
}

pub fn trust_check(_h: &dyn Host, a: &Value) -> Result<Value, String> {
    let limit = int_arg(a, "limit", 50, 1, 500)? as usize;
    let r = crate::trust::scan();
    let items: Vec<Value> = r
        .items
        .iter()
        .take(limit)
        .map(|i| {
            json!({
                "where": i.source.label(),
                "name": i.name,
                "pid": i.pid,
                "path": i.path,
                "signature": i.signature.status.label(),
                "signer": i.signature.signer,
                "location_hint": i.location_hint,
            })
        })
        .collect();
    Ok(json!({
        "items": items,
        "items_total": r.items.len(),
        "running_programs_checked": r.running_checked,
        "startup_entries_checked": r.startup_checked,
        "running_programs_not_readable": r.unreadable,
        "note": "Unsigned does not mean harmful. Nothing is sent online.",
    }))
}

#[cfg(test)]
pub(crate) fn export_disk_usage_for_test(root: &Node, depth: usize, limit: usize, paths: &[&str], current: Option<&str>) -> Value {
    let mut tree = root.clone();
    let owned: Vec<String> = paths.iter().map(|s| (*s).to_owned()).collect();
    let map = crate::profiles::ExportMap::build(&owned, current, &tree);
    crate::profiles::redact_disk_tree(&mut tree, &map);
    node_json(&tree, depth, limit)
}
