//! Disk usage actions (v0.16.0): Open in Explorer, and Move to Recycle Bin (preview).
//!
//! Destructive work is refuse-first: aggregates, empty paths, junctions, network/removable
//! drives and anything that cannot be recycled must not fall back to a permanent delete.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use crate::diskuse::Node;

#[cfg(not(windows))]
use crate::disk_actions_demo as imp;
#[cfg(windows)]
use crate::disk_actions_win as imp;

/// Preview gate: Move to Recycle Bin is labelled Preview until the owner completes the Windows
/// smoke checklist. Open in Explorer is not gated.
pub const RECYCLE_PREVIEW: bool = true;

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
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionTarget {
    pub path: PathBuf,
    pub kind: NodeKind,
    pub display_name: String,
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

pub fn target_for(node: &Node) -> Result<ActionTarget, Refuse> {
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
    Ok(ActionTarget { path, kind, display_name: node.name.clone() })
}

/// Re-check immediately before acting (TOCTOU).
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
    Ok(())
}

pub fn confirmation_lines(target: &ActionTarget, action: &str) -> Vec<String> {
    vec![
        action.to_owned(),
        format!("Exact path: {}", target.path.display()),
        "Use the Recycle Bin in Explorer if you need to restore it. Procwell never permanently deletes.".into(),
    ]
}

/// Volume / attribute checks that decide whether recycling is allowed. Permanent delete is never
/// a fallback: if recycling is not possible, the plan fails.
pub fn recycle_plan(target: &ActionTarget) -> Result<(), Refuse> {
    revalidate(target)?;
    imp::volume_allows_recycle(&target.path)
}

/// Open the target in File Explorer (folder opens; files select in their parent).
pub fn open_in_explorer(target: &ActionTarget) -> Result<String, String> {
    revalidate(target).map_err(|r| r.message())?;
    imp::open_in_explorer(&target.path)
}

/// Move to Recycle Bin. Refuses rather than permanently deleting when recycling is impossible.
pub fn move_to_recycle_bin(target: &ActionTarget) -> Result<String, String> {
    recycle_plan(target).map_err(|r| r.message())?;
    imp::move_to_recycle_bin(&target.path)
}

/// Build the sunburst tree for Disk usage. Each direct child's `top` is its index in
/// `cur.children` so clicks open the folder that was hit, not always the first child.
pub fn disk_sun_nodes(cur: &Node) -> crate::views::SunNode {
    use crate::theme::MUTED;
    use crate::views::SunNode;
    use crate::viz_ui;

    fn fmt_bytes(b: u64) -> String {
        crate::procs::fmt_bytes(b)
    }

    fn conv(n: &Node, top: usize, depth: usize, i: usize) -> SunNode {
        SunNode {
            label: n.name.clone(),
            value: n.bytes as f64,
            value_text: fmt_bytes(n.bytes),
            top,
            can_open: depth == 1 && n.is_dir && !n.children.is_empty(),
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
        assert_eq!(target_for(&files), Err(Refuse::Aggregate));

        let other = Node { name: "Other (12 items)".into(), path: String::new(), bytes: 50, ..Default::default() };
        assert_eq!(classify(&other), NodeKind::AggregateOther);
        assert_eq!(target_for(&other), Err(Refuse::Aggregate));

        let empty = folder("mystery", "", 1);
        assert_eq!(target_for(&empty), Err(Refuse::EmptyPath));
    }

    #[test]
    fn confirmation_always_includes_exact_path() {
        let t = ActionTarget { path: PathBuf::from(r"C:\Users\demo\Videos"), kind: NodeKind::Folder, display_name: "Videos".into() };
        let lines = confirmation_lines(&t, "Move to Recycle Bin");
        assert!(lines.iter().any(|l| l.contains(r"C:\Users\demo\Videos")));
        assert!(lines.iter().any(|l| l.contains("Move to Recycle Bin")));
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
            c.children.push(folder("inner", "", 10));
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
    }
}
