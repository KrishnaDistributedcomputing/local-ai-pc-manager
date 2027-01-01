//! Profile-folder names for redacted disk-usage exports.
//!
//! The in-app Disk usage page keeps real folder names. MCP and any other disk-usage export
//! replace personal profile folders under `C:\Users` and under every ProfileList parent with
//! stable placeholders (`<current profile>`, `<profile-1>`, …). Public, Default, All Users
//! and Default User stay as they are.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use crate::diskuse::Node;

/// Well-known folders under a profile root that are not a person's profile.
pub fn well_known_profile_folder(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "public" | "default" | "all users" | "default user")
}

/// ProfileImagePath values from the environment and, on Windows, the ProfileList registry.
pub fn profile_image_paths() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("USERPROFILE") {
        let p = normalize_path(&p);
        if p.len() >= 3 {
            out.push(p);
        }
    }
    #[cfg(windows)]
    {
        out.extend(crate::profiles_win::profile_list_paths());
    }
    out.sort_by_key(|p| p.to_ascii_lowercase());
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

/// Current account profile folder, when USERPROFILE is set.
pub fn current_profile_path() -> Option<String> {
    std::env::var("USERPROFILE").ok().map(|p| normalize_path(&p)).filter(|p| p.len() >= 3)
}

/// Maps personal profile folders to stable export placeholders.
#[derive(Clone, Debug, Default)]
pub struct ExportMap {
    /// Lower-cased full profile path → placeholder.
    by_path: Vec<(String, String)>,
    /// Lower-cased folder name → placeholder (personal names only).
    by_name: BTreeMap<String, String>,
    /// Lower-cased profile-root folders (`C:\Users` and ProfileList parents).
    roots: BTreeSet<String>,
}

impl ExportMap {
    /// Catalog for this PC: environment, ProfileList, and names found in `tree`.
    pub fn for_export(tree: &Node) -> Self {
        Self::build(&profile_image_paths(), current_profile_path().as_deref(), tree)
    }

    /// Test helper: build a map from explicit profile paths and an optional current profile.
    pub fn build(paths: &[String], current: Option<&str>, tree: &Node) -> Self {
        let current = current.map(normalize_path).filter(|p| p.len() >= 3);
        let mut roots = BTreeSet::new();
        roots.insert(normalize_path(r"C:\Users").to_ascii_lowercase());
        let mut names = BTreeSet::new();
        let mut catalog_paths: Vec<String> = paths.iter().map(|p| normalize_path(p)).filter(|p| p.len() >= 3).collect();
        if let Some(c) = &current {
            catalog_paths.push(c.clone());
        }
        for path in &catalog_paths {
            if let Some(parent) = parent_path(path) {
                roots.insert(parent.to_ascii_lowercase());
            }
            if let Some(name) = file_name(path) {
                if !well_known_profile_folder(name) {
                    names.insert(name.to_owned());
                }
            }
        }
        collect_profile_names(tree, &roots, &mut names);

        let current_name = current.as_deref().and_then(file_name).map(str::to_owned);
        let mut personal: Vec<String> = names.into_iter().collect();
        personal.sort_by_key(|n| n.to_ascii_lowercase());
        personal.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

        let mut by_name = BTreeMap::new();
        let mut n = 1u32;
        for name in &personal {
            let placeholder = if current_name.as_ref().is_some_and(|c| c.eq_ignore_ascii_case(name)) {
                "<current profile>".to_owned()
            } else {
                let p = format!("<profile-{n}>");
                n += 1;
                p
            };
            by_name.insert(name.to_ascii_lowercase(), placeholder);
        }

        let mut by_path = Vec::new();
        for path in catalog_paths {
            if let Some(name) = file_name(&path) {
                if let Some(ph) = by_name.get(&name.to_ascii_lowercase()) {
                    by_path.push((path.to_ascii_lowercase(), ph.clone()));
                }
            }
        }
        by_path.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        by_path.dedup_by(|a, b| a.0 == b.0);

        Self { by_path, by_name, roots }
    }

    fn placeholder_for_name(&self, name: &str) -> Option<&str> {
        self.by_name.get(&name.to_ascii_lowercase()).map(String::as_str)
    }

    fn is_profile_root(&self, path: &str) -> bool {
        let n = normalize_path(path).to_ascii_lowercase();
        if self.roots.contains(&n) {
            return true;
        }
        is_users_root(&n)
    }

    /// Rewrites a disk-usage path so personal profile folders become placeholders.
    pub fn redact_path(&self, path: &str) -> String {
        let original = path;
        for (full, placeholder) in &self.by_path {
            let rewritten = replace_known_prefix(original, full, placeholder);
            if rewritten != original {
                return self.redact_users_segments(&rewritten);
            }
        }
        self.redact_users_segments(original)
    }

    fn redact_users_segments(&self, path: &str) -> String {
        let mut out = String::with_capacity(path.len());
        let mut rest = path;
        loop {
            let lower = rest.to_ascii_lowercase();
            let hit = ["\\users\\", "/users/"].iter().filter_map(|p| lower.find(p).map(|i| (i, p.len()))).min();
            let Some((i, plen)) = hit else {
                out.push_str(rest);
                return out;
            };
            let after = i + plen;
            out.push_str(&rest[..after]);
            let tail = &rest[after..];
            let end = tail.char_indices().find(|(_, c)| matches!(c, '\\' | '/')).map(|(i, _)| i).unwrap_or(tail.len());
            let name = &tail[..end];
            if name.is_empty() || well_known_profile_folder(name) || keep_export_placeholder(name) {
                out.push_str(name);
            } else if let Some(ph) = self.placeholder_for_name(name) {
                out.push_str(ph);
            } else {
                out.push_str("<profile>");
            }
            rest = &tail[end..];
        }
    }

    fn redact_node_name(&self, node: &Node) -> String {
        if keep_export_placeholder(&node.name) || well_known_profile_folder(&node.name) {
            return node.name.clone();
        }
        if let Some(parent) = parent_path(&node.path) {
            if self.is_profile_root(&parent) {
                if let Some(ph) = self.placeholder_for_name(&node.name) {
                    return ph.to_owned();
                }
                return "<profile>".to_owned();
            }
        }
        if self.by_path.iter().any(|(p, _)| normalize_path(&node.path).eq_ignore_ascii_case(p)) {
            if let Some(ph) = self.placeholder_for_name(&node.name) {
                return ph.to_owned();
            }
        }
        node.name.clone()
    }
}

fn keep_export_placeholder(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "<user>"
        || lower == "<current profile>"
        || (lower.starts_with("<profile-") && lower.ends_with('>') && lower[9..lower.len() - 1].bytes().all(|b| b.is_ascii_digit()))
        || lower == "<profile>"
}

/// Replaces personal profile-folder names and paths in a disk-usage tree for export.
pub fn redact_disk_tree(node: &mut Node, map: &ExportMap) {
    node.name = map.redact_node_name(node);
    node.path = map.redact_path(&node.path);
    for child in &mut node.children {
        redact_disk_tree(child, map);
    }
}

fn collect_profile_names(node: &Node, roots: &BTreeSet<String>, names: &mut BTreeSet<String>) {
    if let Some(parent) = parent_path(&node.path) {
        let parent_l = parent.to_ascii_lowercase();
        if (roots.contains(&parent_l) || is_users_root(&parent_l)) && !well_known_profile_folder(&node.name) && !node.name.is_empty() {
            names.insert(node.name.clone());
        }
    }
    for child in &node.children {
        collect_profile_names(child, roots, names);
    }
}

fn is_users_root(path_lower: &str) -> bool {
    let p = path_lower.trim_end_matches('\\');
    p == "users" || p.ends_with(r"\users") || p.ends_with("/users")
}

pub fn normalize_path(p: &str) -> String {
    p.trim().trim_end_matches(['\\', '/']).replace('/', "\\")
}

fn parent_path(p: &str) -> Option<String> {
    let n = normalize_path(p);
    n.rfind('\\').map(|i| n[..i].to_owned()).filter(|s| !s.is_empty())
}

fn file_name(p: &str) -> Option<&str> {
    let n = p.trim_end_matches(['\\', '/']);
    n.rsplit(['\\', '/']).next().filter(|s| !s.is_empty())
}

fn replace_last_segment(path: &str, placeholder: &str) -> String {
    let trimmed_end = path.trim_end_matches(['\\', '/']);
    match trimmed_end.rfind(['\\', '/']) {
        Some(i) => format!("{}{}", &path[..=i], placeholder),
        None => placeholder.to_owned(),
    }
}

fn replace_known_prefix(path: &str, profile: &str, placeholder: &str) -> String {
    let pn = normalize_path(path);
    let pr = normalize_path(profile);
    if pn.eq_ignore_ascii_case(&pr) {
        return replace_last_segment(path, placeholder);
    }
    let prefix = format!("{}\\", pr.to_ascii_lowercase());
    if !pn.to_ascii_lowercase().starts_with(&prefix) {
        return path.to_owned();
    }
    // Find the original slice that corresponds to the profile prefix length.
    let mut norm_i = 0usize;
    let mut orig_i = 0usize;
    for (i, c) in path.char_indices() {
        orig_i = i + c.len_utf8();
        norm_i += if c == '/' { 1 } else { c.len_utf8() };
        if norm_i >= pr.len() {
            break;
        }
    }
    let rest = &path[orig_i..];
    let head = replace_last_segment(&path[..orig_i], placeholder);
    format!("{head}{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str, path: &str, kids: Vec<Node>) -> Node {
        Node { name: name.into(), path: path.into(), is_dir: true, children: kids, ..Default::default() }
    }

    #[test]
    fn users_children_become_stable_placeholders() {
        let tree = dir(
            "Users",
            r"C:\Users",
            vec![
                dir("Alex O'Connor", r"C:\Users\Alex O'Connor", vec![dir("Documents", r"C:\Users\Alex O'Connor\Documents", vec![])]),
                dir("dana", r"C:\Users\dana", vec![]),
                dir("Public", r"C:\Users\Public", vec![]),
                dir("Default", r"C:\Users\Default", vec![]),
            ],
        );
        let map = ExportMap::build(&[r"C:\Users\dana".into(), r"C:\Users\Alex O'Connor".into()], Some(r"C:\Users\dana"), &tree);
        let mut exported = tree.clone();
        redact_disk_tree(&mut exported, &map);
        let names: Vec<_> = exported.children.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"<current profile>"), "{names:?}");
        assert!(names.contains(&"<profile-1>"), "{names:?}");
        assert!(names.contains(&"Public") && names.contains(&"Default"), "{names:?}");
        assert!(!exported.children.iter().any(|c| c.name.contains("Alex") || c.name.contains("Connor") || c.name == "dana"));
        let alex = exported.children.iter().find(|c| c.path.contains("<profile-1>")).expect("alex placeholder");
        assert_eq!(alex.children[0].path, r"C:\Users\<profile-1>\Documents");
        assert_eq!(alex.children[0].name, "Documents");
    }

    #[test]
    fn drive_root_export_redacts_users_grandchildren() {
        let tree = dir(
            "C:\\",
            r"C:\",
            vec![dir(
                "Users",
                r"C:\Users",
                vec![dir("Alex O'Connor", r"C:\Users\Alex O'Connor", vec![]), dir("All Users", r"C:\Users\All Users", vec![])],
            )],
        );
        let map = ExportMap::build(&[r"C:\Users\Alex O'Connor".into()], None, &tree);
        let mut exported = tree;
        redact_disk_tree(&mut exported, &map);
        let users = &exported.children[0];
        assert_eq!(users.name, "Users");
        assert_eq!(users.children[0].name, "<profile-1>");
        assert_eq!(users.children[0].path, r"C:\Users\<profile-1>");
        assert_eq!(users.children[1].name, "All Users");
    }

    #[test]
    fn profile_list_root_outside_users_is_redacted() {
        let tree = dir(
            "Profiles",
            r"D:\Profiles",
            vec![dir("Jordan", r"D:\Profiles\Jordan", vec![dir("Desktop", r"D:\Profiles\Jordan\Desktop", vec![])])],
        );
        let map = ExportMap::build(&[r"D:\Profiles\Jordan".into()], Some(r"C:\Users\dana"), &tree);
        let mut exported = tree;
        redact_disk_tree(&mut exported, &map);
        assert_eq!(exported.children[0].name, "<profile-1>");
        assert_eq!(exported.children[0].path, r"D:\Profiles\<profile-1>");
        assert_eq!(exported.children[0].children[0].path, r"D:\Profiles\<profile-1>\Desktop");
    }

    #[test]
    fn nested_profile_path_is_rewritten() {
        let tree = dir(
            "Documents",
            r"C:\Users\Alex O'Connor\Documents",
            vec![dir("Projects", r"C:\Users\Alex O'Connor\Documents\Projects", vec![])],
        );
        let map = ExportMap::build(&[r"C:\Users\Alex O'Connor".into()], Some(r"C:\Users\Alex O'Connor"), &tree);
        let mut exported = tree;
        redact_disk_tree(&mut exported, &map);
        assert_eq!(exported.name, "Documents");
        assert_eq!(exported.path, r"C:\Users\<current profile>\Documents");
        assert_eq!(exported.children[0].path, r"C:\Users\<current profile>\Documents\Projects");
    }
}
