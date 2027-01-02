//! Feedback and issue capture (v0.9.6): the logic behind the *Feedback & issues* page.
//!
//! The app never talks to GitHub. It builds the text of an issue here, lets the owner read and edit
//! it, and then either opens the browser at GitHub's "new issue" page (the owner presses Submit
//! there), copies the text, or saves it to a file. No account, no token, no network call from this
//! program. Everything that could identify the owner (Windows user name, PC name, profile paths,
//! e-mail, IPv4 and MAC addresses) goes through the same [`Redactor`] that is used before a prompt
//! leaves the PC.
//!
//! This file holds the parts that are plain data and can be tested on any OS: the form (`Draft`),
//! the report text, the URL, the system-details block, the draft file and the saved reports.

#![forbid(unsafe_code)]
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agents::Redactor;

/// The repository's "new issue" page. A constant: the link cannot be pointed anywhere else.
pub const ISSUES_URL: &str = "https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/issues/new";

/// A link longer than this is not used. `safety::MAX_URL` (2048) is the hard stop; staying below it
/// also keeps well under what old browsers and `ShellExecute` accept.
pub const URL_BUDGET: usize = 1900;

pub const TITLE_MAX: usize = 120;
pub const TEXT_MAX: usize = 8000;
pub const STEPS_MAX: usize = 4000;
pub const CONTEXT_MAX: usize = 1500;
pub const DETAILS_MAX: usize = 6000;
/// How many self-healing log lines go into the system details.
pub const HEAL_LINES: usize = 10;
/// Largest draft file that is read back (a damaged or foreign file is ignored).
const DRAFT_FILE_MAX: u64 = 96 * 1024;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Bug,
    Idea,
    Question,
    Feedback,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Bug, Kind::Idea, Kind::Question, Kind::Feedback];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Bug => "Bug",
            Kind::Idea => "Idea",
            Kind::Question => "Question",
            Kind::Feedback => "Feedback",
        }
    }

    /// The GitHub label. The issue templates in `.github/ISSUE_TEMPLATE` use the same ones.
    pub fn github_label(self) -> &'static str {
        match self {
            Kind::Bug => "bug",
            Kind::Idea => "enhancement",
            Kind::Question => "question",
            Kind::Feedback => "feedback",
        }
    }

    /// Prefix of the issue title; the templates use the same text.
    pub fn title_prefix(self) -> &'static str {
        match self {
            Kind::Bug => "[Bug]: ",
            Kind::Idea => "[Idea]: ",
            Kind::Question => "[Question]: ",
            Kind::Feedback => "[Feedback]: ",
        }
    }

    /// Heading of the main text box, as in the issue templates.
    pub fn text_heading(self) -> &'static str {
        match self {
            Kind::Bug => "What happened",
            Kind::Idea => "What would you like to see",
            Kind::Question => "Your question",
            Kind::Feedback => "Your feedback",
        }
    }

    pub fn file_tag(self) -> &'static str {
        self.github_label()
    }
}

/// Everything typed into the form. Saved as JSON on this PC while the owner types.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Draft {
    pub kind: Kind,
    pub title: String,
    pub description: String,
    pub steps: String,
    /// 0 = no rating, otherwise 1 to 5 (Feedback only).
    pub rating: u8,
    pub include_details: bool,
    /// The system-details text. Built from this PC, then free for the owner to edit.
    pub details: String,
    /// True once the owner has changed `details` by hand (it is then no longer rebuilt automatically).
    pub details_edited: bool,
    /// What the app knew when the form was opened from an error box (a message, a page).
    pub context: String,
}

impl Default for Draft {
    fn default() -> Self {
        // System details are opt-in: nothing about the PC is added until the owner ticks the box.
        Self {
            kind: Kind::Bug,
            title: String::new(),
            description: String::new(),
            steps: String::new(),
            rating: 0,
            include_details: false,
            details: String::new(),
            details_edited: false,
            context: String::new(),
        }
    }
}

fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

impl Draft {
    /// Limits every field, so a damaged or hand-edited draft file cannot grow the form.
    pub fn clamp(&mut self) {
        self.title = clip(&self.title.replace(['\r', '\n'], " "), TITLE_MAX);
        self.description = clip(&self.description, TEXT_MAX);
        self.steps = clip(&self.steps, STEPS_MAX);
        self.details = clip(&self.details, DETAILS_MAX);
        self.context = clip(&self.context, CONTEXT_MAX);
        self.rating = if self.kind == Kind::Feedback { self.rating.min(5) } else { 0 };
    }

    /// Nothing typed yet (only the kind and the automatic parts).
    pub fn is_blank(&self) -> bool {
        self.title.trim().is_empty() && self.description.trim().is_empty() && self.steps.trim().is_empty()
    }

    /// What is still missing before the report can be sent, in plain words.
    pub fn missing(&self) -> Option<&'static str> {
        if self.title.trim().is_empty() {
            return Some("Add a short title.");
        }
        if self.description.trim().is_empty() {
            return Some(match self.kind {
                Kind::Bug => "Say what happened.",
                Kind::Idea => "Say what you would like to see.",
                Kind::Question => "Write your question.",
                Kind::Feedback => "Write your feedback.",
            });
        }
        None
    }
}

/// Reads `s` as the title with the `[Bug]: ` style prefix applied once.
pub fn full_title(kind: Kind, title: &str, red: &Redactor) -> String {
    let t = red.apply(title.trim());
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let already = Kind::ALL.iter().any(|k| t.to_ascii_lowercase().starts_with(&k.title_prefix().trim_end().to_ascii_lowercase()));
    if already || t.is_empty() {
        clip(&t, TITLE_MAX)
    } else {
        clip(&format!("{}{t}", kind.title_prefix()), TITLE_MAX)
    }
}

/// The issue body, with every personal detail replaced. The same text is shown in the preview,
/// copied, saved and (when it fits) put in the link.
pub fn build_body(d: &Draft, version: &str, red: &Redactor) -> String {
    let mut out = String::new();
    let section = |out: &mut String, heading: &str, text: &str| {
        out.push_str("### ");
        out.push_str(heading);
        out.push_str("\n\n");
        out.push_str(text.trim());
        out.push_str("\n\n");
    };
    section(&mut out, "Type", d.kind.label());
    section(&mut out, d.kind.text_heading(), &red.apply(&d.description));
    if d.kind == Kind::Bug && !d.steps.trim().is_empty() {
        section(&mut out, "Steps to reproduce", &red.apply(&d.steps));
    }
    if d.kind == Kind::Feedback && (1..=5).contains(&d.rating) {
        section(&mut out, "Rating", &format!("{} / 5", d.rating));
    }
    if !d.context.trim().is_empty() {
        section(&mut out, "Context", &red.apply(&d.context));
    }
    if d.include_details && !d.details.trim().is_empty() {
        // The block cannot be closed from inside: the fence characters are swapped for quotes.
        let safe = red.apply(&d.details).replace("```", "'''");
        section(&mut out, "System details", &format!("```text\n{}\n```", safe.trim()));
    }
    out.push_str(&format!(
        "---\n_Written in Procwell {version} (beta). Names, paths, e-mail, IP and MAC addresses were replaced by the app._\n"
    ));
    out
}

// ---------------------------------------------------------------------------------------------
// System details
// ---------------------------------------------------------------------------------------------

/// What the system-details block is made of (gathered by the page from data the app already has).
#[derive(Clone, Default, Debug)]
pub struct DetailsInput {
    pub app_version: String,
    /// "Microsoft Windows 11 Pro 24H2 (build 26100.2314)", when the inventory has been read.
    pub windows: Option<String>,
    pub cpu: Option<String>,
    pub ram_bytes: u64,
    /// (name, VRAM bytes, driver)
    pub gpus: Vec<(String, Option<u64>, String)>,
    pub page: String,
    pub provider: String,
    pub model: String,
    pub cloud: bool,
    /// Newest last, already one line each.
    pub heal_lines: Vec<String>,
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
}

/// The text of the system-details block. Redacted again when the report is built.
pub fn build_details(i: &DetailsInput) -> String {
    let mut l = Vec::new();
    l.push(format!("App: Procwell {} (beta)", i.app_version));
    l.push(format!("Windows: {}", i.windows.as_deref().unwrap_or("not read yet")));
    l.push(format!("CPU: {}", i.cpu.as_deref().unwrap_or("not read yet")));
    if i.ram_bytes > 0 {
        l.push(format!("RAM: {}", gib(i.ram_bytes)));
    }
    if i.gpus.is_empty() {
        l.push("GPU: none found".to_owned());
    }
    for (name, vram, driver) in &i.gpus {
        let mut s = format!("GPU: {name}");
        if let Some(v) = vram.filter(|v| *v > 0) {
            s.push_str(&format!(", {} VRAM", gib(v)));
        }
        if !driver.trim().is_empty() {
            s.push_str(&format!(", driver {}", driver.trim()));
        }
        l.push(s);
    }
    l.push(format!("Page: {}", i.page));
    let place = if i.cloud { "cloud" } else { "on this PC" };
    let model = if i.model.trim().is_empty() { "no model chosen" } else { i.model.trim() };
    l.push(format!("Model provider: {}, {place}, model: {model}", i.provider));
    if i.heal_lines.is_empty() {
        l.push("Self-healing log: nothing recorded".to_owned());
    } else {
        l.push(format!("Self-healing log (newest {}):", i.heal_lines.len()));
        for h in &i.heal_lines {
            l.push(format!("  {h}"));
        }
    }
    clip(&l.join("\n"), DETAILS_MAX)
}

/// One self-healing event as a short line, e.g. `2026-12-02 14:20 fixed ollama: started Ollama`.
pub fn heal_line(stamp: &str, kind: &str, check: &str, text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{stamp} {kind} {check}: {}", clip(&one, 160))
}

// ---------------------------------------------------------------------------------------------
// The link
// ---------------------------------------------------------------------------------------------

/// Percent-encodes everything except unreserved characters, one character at a time (so a
/// multi-byte character is never cut and a `%XX` is never split).
pub fn pct(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for c in s.chars() {
        push_pct(&mut out, c);
    }
    out
}

fn push_pct(out: &mut String, c: char) {
    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
        out.push(c);
    } else {
        let mut b = [0u8; 4];
        for byte in c.encode_utf8(&mut b).bytes() {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
}

fn pct_len(c: char) -> usize {
    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
        1
    } else {
        c.len_utf8() * 3
    }
}

pub const CUT_NOTE: &str = "\n\n(The report was too long for a link. The app copied the full text to your clipboard: select all here and paste it to replace this text.)";

#[derive(Clone, PartialEq, Debug)]
pub struct Link {
    pub url: String,
    /// True when the body in the link is cut off, so the full text must be pasted.
    pub truncated: bool,
}

/// The `issues/new` link with title, labels and body. If the body does not fit in `URL_BUDGET`,
/// the link carries the start of it plus a note, and `truncated` is set.
pub fn issue_link(kind: Kind, title: &str, body: &str) -> Link {
    let mut title = clip(title, TITLE_MAX);
    let head = |t: &str| format!("{ISSUES_URL}?title={}&labels={}&body=", pct(t), pct(kind.github_label()));
    let mut prefix = head(&title);
    // A very long title in an unusual script must not eat the whole budget.
    while prefix.len() + 400 > URL_BUDGET && title.chars().count() > 30 {
        title = clip(&title, title.chars().count() / 2);
        prefix = head(&title);
    }
    let room = URL_BUDGET.saturating_sub(prefix.len());
    let full = pct(body);
    if full.len() <= room {
        return Link { url: format!("{prefix}{full}"), truncated: false };
    }
    let note = pct(CUT_NOTE);
    let room = room.saturating_sub(note.len());
    let mut kept = String::new();
    let mut used = 0;
    for c in body.chars() {
        let n = pct_len(c);
        if used + n > room {
            break;
        }
        push_pct(&mut kept, c);
        used += n;
    }
    Link { url: format!("{prefix}{kept}{note}"), truncated: true }
}

// ---------------------------------------------------------------------------------------------
// Files on this PC
// ---------------------------------------------------------------------------------------------

/// `%LocalAppData%\Windows Toolbox` (the preview uses the config folder), like the self-healing log.
fn local_dir() -> PathBuf {
    crate::knowledge::index_dir().parent().map_or_else(crate::cmd::app_config_dir, Path::to_path_buf)
}

/// `%LocalAppData%\Windows Toolbox\feedback\`: reports saved with *Save to file*.
pub fn feedback_dir() -> PathBuf {
    local_dir().join("feedback")
}

/// The autosaved form, in the settings folder.
pub fn draft_path() -> PathBuf {
    crate::cmd::app_config_dir().join("feedback-draft.json")
}

pub fn load_draft_from(path: &Path) -> Draft {
    let ok = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= DRAFT_FILE_MAX);
    let mut d: Draft = if ok {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    } else {
        Draft::default()
    };
    d.clamp();
    d
}

pub fn load_draft() -> Draft {
    load_draft_from(&draft_path())
}

pub fn save_draft_to(path: &Path, d: &Draft) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(d).map_err(|e| e.to_string())?;
    // Write beside the file and rename, so a crash in the middle never leaves half a draft.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn save_draft(d: &Draft) -> Result<(), String> {
    save_draft_to(&draft_path(), d)
}

pub fn clear_draft() {
    let _ = std::fs::remove_file(draft_path());
}

/// A file name that is safe on Windows: letters, digits and dashes only.
pub fn report_file_name(kind: Kind, stamp: &str, n: u32) -> String {
    let digits: String = stamp.chars().filter(char::is_ascii_digit).collect();
    let when = if digits.len() >= 12 { format!("{}-{}", &digits[..8], &digits[8..12]) } else { "unknown-time".to_owned() };
    if n == 0 {
        format!("feedback-{when}-{}.md", kind.file_tag())
    } else {
        format!("feedback-{when}-{}-{n}.md", kind.file_tag())
    }
}

/// Writes the report to `dir` as a new file (an existing report is never overwritten).
pub fn save_report_in(dir: &Path, kind: Kind, stamp: &str, title: &str, body: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create the folder: {e}"))?;
    let text = format!("Title: {title}\nLabels: {}\n\n{body}", kind.github_label());
    for n in 0..100 {
        let path = dir.join(report_file_name(kind, stamp, n));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(text.as_bytes()).map_err(|e| format!("could not write the file: {e}"))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("could not create the file: {e}")),
        }
    }
    Err("too many reports with the same time stamp".to_owned())
}

// ---------------------------------------------------------------------------------------------
// "Report a problem" from elsewhere in the app
// ---------------------------------------------------------------------------------------------

/// Asked for by a "Report a problem" button on an error box. `App` opens the page and fills the form.
#[derive(Clone, Debug, Default)]
pub struct Prefill {
    pub title: String,
    /// What went wrong, as the box said it. Goes into the report's Context section.
    pub context: String,
}

fn request_id() -> eframe::egui::Id {
    eframe::egui::Id::unique("wt_feedback_request")
}

pub fn request(ctx: &eframe::egui::Context, p: Prefill) {
    ctx.data_mut(|d| d.insert_temp(request_id(), p));
    ctx.request_repaint();
}

pub fn take_request(ctx: &eframe::egui::Context) -> Option<Prefill> {
    ctx.data_mut(|d| d.remove_temp::<Prefill>(request_id()))
}

/// A small link-style button for an error box.
pub fn report_button(ui: &mut eframe::egui::Ui, title: &str, context: &str) {
    use eframe::egui::{Button, CursorIcon, RichText};
    let label =
        RichText::new(format!("{}  Report this problem", crate::icons::LIGHTBULB)).size(crate::theme::CAPTION).color(crate::theme::MUTED());
    let r = ui
        .add(Button::new(label).frame(false))
        .on_hover_text("Open Feedback & issues with this message filled in. Nothing is sent until you choose.");
    if r.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if r.clicked() {
        request(ui.ctx(), Prefill { title: title.to_owned(), context: context.to_owned() });
    }
}

#[cfg(test)]
mod tests;
