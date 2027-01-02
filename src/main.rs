#![windows_subsystem = "windows"]
// Unsafe code is denied everywhere except the few modules that call Win32 directly; each of those
// says why at its top (`#![allow(unsafe_code)]`), and the others use `#![forbid(unsafe_code)]`.
#![deny(unsafe_code)]
#![deny(clippy::undocumented_unsafe_blocks)]

mod agent_demo;
mod agent_runner;
mod agent_tools;
mod agents;
mod agents_page;
mod ai_learn;
mod ai_setup;
mod ai_visuals;
mod battery;
mod battery_page;
mod battery_sys;
#[cfg(test)]
mod bench_tests;
mod browsers;
mod chat_page;
mod cmd;
mod dupes;
#[cfg(not(windows))]
mod dupes_demo;
mod dupes_page;
#[cfg(windows)]
mod dupes_win;
mod explain;
mod feedback;
mod feedback_page;
#[cfg(test)]
mod fuzz_tests;
mod gpu;
mod graphics;
mod graphics_assets;
mod heal;
mod heal_ops;
mod heal_page;

mod autoruns;
// The demo data is also used by the MCP tests, so they see the same made-up PC on Windows.
#[cfg(any(not(windows), test))]
mod autoruns_demo;
#[cfg(windows)]
mod autoruns_win;
mod guide;
mod icons;
mod idle;
mod insight;
mod inspect;
// The demo data is also used by the MCP tests, so they see the same made-up PC on Windows.
#[cfg(any(not(windows), test))]
mod inspect_demo;
mod inspect_page;
#[cfg(windows)]
mod inspect_win;
mod know_ingest;
mod know_page;
mod knowledge;
#[cfg(windows)]
mod launch_win;
mod layout;
mod llm;
mod manage;
#[cfg(not(windows))]
mod manage_demo;
mod manage_pages;
#[cfg(windows)]
mod manage_win;
mod mcp;
mod netconn;
// The demo data is also used by the MCP tests, so they see the same made-up PC on Windows.
mod diskuse;
mod filelock;
#[cfg(windows)]
mod filelock_win;
mod meminfo;
#[cfg(windows)]
mod meminfo_win;
#[cfg(any(not(windows), test))]
mod netconn_demo;
#[cfg(windows)]
mod netconn_win;
mod office;
mod office_page;
mod pace;
mod package_identity;
#[cfg(windows)]
mod package_identity_win;
mod pages;
mod perf;
mod pick;
mod procs;
mod profiles;
#[cfg(windows)]
mod profiles_win;
mod providers_page;
mod report;
mod safety;
#[cfg(not(windows))]
mod sec_demo;
#[cfg(windows)]
mod sec_win;
mod secrets;
mod security;
mod security_page;
mod settings_page;
// Screenshot review mode (TOOLBOX_SHOT_DIR). Also built on Windows so PC review shots work.
mod cmdline;
#[cfg(not(windows))]
mod cmdline_demo;
#[cfg(windows)]
mod cmdline_win;
mod disk_actions;
#[cfg(not(windows))]
mod disk_actions_demo;
#[cfg(windows)]
mod disk_actions_win;
mod shot;
mod snapshot;
mod snapshot_cli;
mod startup;
mod sysx_page;
mod theme;
mod trust;
mod usage;
mod usage_ui;
mod views;
mod viz;
mod viz_ui;
mod vt;
mod watchdog;
mod winfind;
#[cfg(windows)]
mod winfind_win;
mod winplace;
mod winsize;

mod winget;
#[cfg(windows)]
mod winreg;

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

/// Pre-formatted Signature column cells (label, colour, warn, tip), shared across frames.
type SigLabelMap = std::rc::Rc<HashMap<u32, (String, egui::Color32, bool, String)>>;

use crate::icons as icon;
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Frame, Margin, Pos2, Role, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
    WidgetInfo,
};
use manage::{Ops, Reload};
use procs::{Alerts, Protection, Sampler, Stats};
use security::Scan;
use theme::{ACCENT, AMBER, BORDER, CARD_HOVER, FAINT, GREEN, MUTED, RED, SIDEBAR, TEXT};

const DEFAULT_CPU_PCT: f32 = 50.0;
const DEFAULT_MEM_GB: f32 = 2.0;
const DEFAULT_HOLD_SECS: f32 = 10.0;
/// Re-run the security scan when the tab is opened and the last scan is older than this.
const RESCAN_AFTER: Duration = Duration::from_secs(120);
pub(crate) const ICON_RGBA: &[u8] = include_bytes!("../assets/icon128.rgba");
/// Short sidebar tagline under the Preview pill (wraps; keep short for Large text).
pub(crate) const SIDEBAR_TAGLINE: &str = "Know what's running";
/// Full wording shown as a hover tip for the sidebar tagline.
pub(crate) const SIDEBAR_TAGLINE_FULL: &str = "Know what's running on your PC";

#[derive(PartialEq, Clone, Copy, Hash, Eq, Debug)]
pub enum Tab {
    Dashboard,
    Browsers,
    Processes,
    System,
    Battery,
    Security,
    Inventory,
    Software,
    Duplicates,
    Patches,
    Services,
    Events,
    Tasks,
    Reports,
    Agents,
    AgentChat,
    AgentSettings,
    Knowledge,
    Heal,
    Network,
    Autoruns,
    LocalAi,
    Guide,
    Feedback,
    Settings,
    Visualize,
    Memory,
    DiskUsage,
    Find,
    Trust,
}

#[derive(PartialEq, Clone, Copy)]
pub enum SortBy {
    Cpu,
    Memory,
    Disk,
}

/// A process the user clicked, with the identity captured at that moment.
#[derive(Clone)]
struct SelectedProc {
    pid: u32,
    name: String,
    /// `GetProcessTimes` creation FILETIME, taken when the row was selected.
    created: Option<u64>,
}

pub struct App {
    tab: Tab,
    prev_tab: Tab,
    browsers: Vec<browsers::Browser>,
    browser_icons: HashMap<&'static str, Option<TextureHandle>>,
    /// Background icon extraction; textures are created on the UI thread when this arrives.
    ai_learn: ai_learn::AiLearn,
    office: office::Suite,
    office_status: String,
    icon_rx: Option<Receiver<LaunchScan>>,
    url: String,
    /// Latest snapshot from the sampler thread (pages read this).
    sampler: Arc<Stats>,
    sampler_thread: Sampler,
    sort: SortBy,
    /// Counts process snapshots, so cached sorted rows can be reused between samples.
    sample_seq: u64,
    sorted_cache: Option<(u64, SortBy, std::rc::Rc<Vec<procs::ProcRow>>)>,
    /// Cached signature column labels, rebuilt when the signature job generation changes.
    sig_label_cache: Option<(u64, SigLabelMap)>,
    selected: Option<SelectedProc>,
    confirm_kill: Option<(u32, String, Protection, Option<u64>)>,
    proc_ops: Ops,
    /// A snapshot was exported from the Processes page this session (shows the Open folder button).
    snapshot_exported: bool,
    insp: inspect_page::InspectUi,
    status: String,
    /// Right-hand "How it works" panel for the current page.
    explain_open: bool,
    /// First-launch tip, until the user dismisses it (persisted on disk).
    show_tip: bool,
    alerts: Alerts,
    cpu_threshold: f32,
    mem_threshold_gb: f32,
    hold_secs: f32,
    scan: Scan,
    /// Security scan is started after the first frame so it does not contend with first paint.
    scan_started: bool,
    /// Cached `%SystemDrive%` (Dashboard disk gauge); env is not read every frame.
    system_drive: String,
    logo: TextureHandle,
    mgmt: manage_pages::Mgmt,
    agents: agents_page::AgentsState,
    gpu: std::sync::Arc<gpu::Gpu>,
    know: know_page::KnowUi,
    dupes: dupes_page::DupesUi,
    heal: heal_page::HealUi,
    feedback: feedback_page::FeedbackUi,
    usage: usage::Store,
    usage_range: usage::Range,
    battery: std::sync::Arc<battery_sys::Battery>,
    battery_ui: battery_page::BatteryUi,
    sysx: sysx_page::SysxUi,
    shot: Option<shot::State>,
    winplace: winplace::Tracker,
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        // `--diag` writes how long each part of start-up took to startup.log (a step that is slow
        // on one PC shows up there; guesses about start-up time are not worth much).
        let t_all = std::time::Instant::now();
        macro_rules! timed {
            ($name:expr, $e:expr) => {{
                let t = std::time::Instant::now();
                let v = $e;
                startup::diag(&format!("App::new: {} {} ms", $name, t.elapsed().as_millis()));
                v
            }};
        }
        // Light unless the user saved Dark or System (v0.12.0).
        timed!("theme", {
            theme::set_preference(ctx, theme::load_preference());
            theme::apply_theme(ctx);
        });
        // Text size: Default unless the user saved Small or Large.
        theme::set_text_size(ctx, theme::load_text_size());
        // Recycle Bin preview: off unless the user enabled it in Settings.
        let _ = disk_actions::load_recycle_preview_enabled();
        #[cfg(not(windows))]
        if let Some(ppp) = std::env::var("TOOLBOX_PPP").ok().and_then(|v| v.parse::<f32>().ok()) {
            ctx.set_pixels_per_point(ppp);
        }
        let logo = timed!(
            "logo texture",
            ctx.load_texture("logo", ColorImage::from_rgba_unmultiplied([128, 128], ICON_RGBA), TextureOptions::LINEAR)
        );
        let mut app = Self {
            tab: Tab::Dashboard,
            prev_tab: Tab::Dashboard,
            browsers: Vec::new(),
            browser_icons: HashMap::new(),
            ai_learn: ai_learn::AiLearn::default(),
            office: office::Suite::default(),
            office_status: String::new(),
            icon_rx: None,
            url: String::new(),
            sampler: Arc::new(Stats::default()),
            sampler_thread: timed!("sampler", Sampler::spawn(ctx.clone())),
            sort: SortBy::Cpu,
            sample_seq: 0,
            sorted_cache: None,
            sig_label_cache: None,
            selected: None,
            confirm_kill: None,
            proc_ops: Ops::new(),
            snapshot_exported: false,
            insp: inspect_page::InspectUi::default(),
            status: String::new(),
            explain_open: false,
            show_tip: timed!("first-launch tip", crate::guide::should_show_tip()),
            alerts: Alerts::new(),
            cpu_threshold: DEFAULT_CPU_PCT,
            mem_threshold_gb: DEFAULT_MEM_GB,
            hold_secs: DEFAULT_HOLD_SECS,
            // Started on the first frame (see ui): keeps PowerShell/WMI workers off the critical path.
            scan: Scan::placeholder(),
            scan_started: false,
            system_drive: std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned()),
            logo,
            mgmt: timed!("management pages", manage_pages::Mgmt::new()),
            agents: timed!("agents", agents_page::AgentsState::new(ctx)),
            gpu: timed!("gpu", gpu::Gpu::spawn(ctx.clone())),
            know: timed!("know my pc", know_page::KnowUi::new(ctx)),
            dupes: dupes_page::DupesUi::new(),
            heal: timed!("self-healing", heal_page::HealUi::new()),
            feedback: timed!("feedback draft", feedback_page::FeedbackUi::new()),
            usage: timed!("usage history", usage::Store::open(cmd::now_unix())),
            usage_range: usage::Range::LastHour,
            battery: battery_sys::Battery::spawn(ctx.clone()),
            battery_ui: battery_page::BatteryUi::default(),
            sysx: sysx_page::SysxUi::default(),
            shot: shot::State::from_env(),
            winplace: winplace::Tracker::default(),
        };
        timed!("know auto-rescan", app.know.start_auto(&app.agents.settings.ollama));
        timed!("browser detection (starts a thread)", app.start_icon_load(ctx));
        startup::diag(&format!("App::new: total {} ms", t_all.elapsed().as_millis()));
        app
    }

    /// Called when a new snapshot arrives from the sampler thread.
    fn on_sample(&mut self, s: Arc<Stats>) {
        self.sampler = s;
        self.sample_seq += 1;
        self.sysx_sample();
        if let Some(p) = self.selected.as_ref().map(|s| s.pid) {
            if !self.sampler.exists(p) {
                self.selected = None;
            }
        }
        let mem_bytes = (f64::from(self.mem_threshold_gb.max(0.1)) * 1_073_741_824.0) as u64;
        self.alerts.update(
            &self.sampler.rows,
            self.cpu_threshold.clamp(1.0, 100.0),
            mem_bytes,
            Duration::from_secs_f32(self.hold_secs.clamp(2.0, 120.0)),
        );
    }

    /// Every 10 seconds: one reading of CPU, memory, GPU load and video memory into the usage history.
    fn usage_tick(&mut self, ctx: &egui::Context) {
        if llm::demo_mode() {
            return;
        }
        self.gpu.want_slow(Duration::from_secs(30));
        // Schedule the next wake only when a sample is due, so continuous frames (spinners) do not
        // keep resetting a 10 s timer that already keeps the app alive.
        if self.usage.due() {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else {
            ctx.request_repaint_after(usage::SAMPLE_EVERY);
        }
        if !self.usage.due() || self.sampler.rows.is_empty() || self.sampler.mem_total == 0 {
            return;
        }
        let gpu = self.gpu.snapshot();
        let battery = self.battery.snapshot();
        let fresh = gpu.status == gpu::GpuStatus::Ok && gpu.updated.is_some_and(|t| t.elapsed() < Duration::from_secs(25));
        let g = gpu.samples.first().filter(|_| fresh);
        let sample = usage::Sample {
            cpu: self.sampler.total_cpu,
            ram: (self.sampler.mem_used as f64 * 100.0 / self.sampler.mem_total as f64) as f32,
            gpu: g.and_then(|s| s.util),
            vram_mb: g.and_then(|s| s.mem_used_mb),
            vram_total_mb: g.and_then(|s| s.mem_total_mb),
            batt: battery.fresh().map(battery::Sample::of),
        };
        self.usage.record(cmd::now_unix(), sample);
    }

    fn rescan(&mut self, ctx: &egui::Context) {
        self.scan = Scan::start(ctx.clone());
    }

    fn jump_to_process(&mut self, pid: u32) {
        self.select_process(pid);
        self.tab = Tab::Processes;
        if let Some(s) = &self.selected {
            self.status = format!("Selected {} (PID {pid})", s.name);
        } else {
            self.status = format!("Selected process (PID {pid})");
        }
    }

    /// Records the PID, name and `GetProcessTimes` creation time at the moment of selection.
    pub(crate) fn select_process(&mut self, pid: u32) {
        let name = self.sampler.rows.iter().find(|r| r.pid == pid).map_or_else(|| "process".to_owned(), |r| r.name.clone());
        self.selected = Some(SelectedProc { pid, name, created: procs::creation_time(pid) });
    }

    fn poll_proc_ops(&mut self) {
        for done in self.proc_ops.poll() {
            self.status = done.message;
            if matches!(done.reload, Reload::Processes | Reload::EndedProcess) {
                self.sampler_thread.wake();
            }
            if done.reload == Reload::EndedProcess && done.ok {
                self.selected = None;
            }
        }
    }

    fn poll_icons(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.icon_rx else { return };
        let Ok(scan) = rx.try_recv() else { return };
        self.browsers = scan.browsers;
        self.office = scan.office;
        for (name, rgba) in scan.icons {
            let tex =
                rgba.map(|(w, h, px)| ctx.load_texture(name, ColorImage::from_rgba_unmultiplied([w, h], &px), TextureOptions::LINEAR));
            self.browser_icons.insert(name, tex);
        }
        self.icon_rx = None;
    }

    /// Finds the installed browsers and extracts their icons, on a worker thread (the registry and
    /// file checks and the icon extraction are not needed for the first frame).
    pub(crate) fn start_icon_load(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let browsers = browsers::detect();
            let office = office::detect();
            let mut icons = browsers::load_icons(&browsers);
            icons.extend(browsers::load_icons(&office::icon_targets(&office)));
            let _ = tx.send(LaunchScan { browsers, office, icons });
            ctx.request_repaint();
        });
        self.icon_rx = Some(rx);
    }

    fn sidebar(&mut self, root: &mut egui::Ui) {
        let window_w = root.ctx().content_rect().width();
        let rail = layout::sidebar_use_rail(window_w);
        let alerts = self.alerts.active.len();
        let sec_badge = self.scan.score().map(|s| {
            let c = if s >= 85 {
                GREEN()
            } else if s >= 65 {
                AMBER()
            } else {
                RED()
            };
            (s.to_string(), c)
        });
        let flagged_tasks = self.mgmt.tasks.ok().map_or(0, |t| t.iter().filter(|t| t.flag.is_some()).count());
        let agents_badge = self.agents_badge();
        let heal_badge = self.heal.badge();
        let (battery_pct, battery_charging, battery_badge) = self.battery_nav();
        let groups: [(&str, Vec<NavEntry>); 6] = [
            (
                "Monitor",
                vec![
                    (Tab::Dashboard, icon::SQUARES_FOUR, "Dashboard", None),
                    (Tab::Processes, icon::LIST_BULLETS, "Processes", None),
                    (Tab::System, icon::CHART_LINE_UP, "System Monitor", (alerts > 0).then(|| (alerts.to_string(), AMBER()))),
                    (Tab::Battery, battery_page::icon_for(battery_pct, battery_charging), "Battery", battery_badge),
                    (Tab::Network, icon::NETWORK, "Network", None),
                    (Tab::Visualize, icon::CHART_BAR, "Visualize", None),
                    (Tab::Memory, icon::MEMORY, "Memory", None),
                ],
            ),
            (
                "Manage",
                vec![
                    (Tab::Inventory, icon::DESKTOP_TOWER, "Inventory", None),
                    (Tab::Software, icon::PACKAGE, "Software", None),
                    (Tab::Duplicates, icon::STACK, "Duplicate apps", None),
                    (Tab::Patches, icon::BANDAIDS, "Patches", None),
                    (Tab::Services, icon::GEAR_SIX, "Services", None),
                    (Tab::Events, icon::LIST_MAGNIFYING_GLASS, "Event Logs", None),
                    (Tab::Tasks, icon::CALENDAR_DOTS, "Scheduled Tasks", (flagged_tasks > 0).then(|| (flagged_tasks.to_string(), AMBER()))),
                    (Tab::Autoruns, icon::PLAY_CIRCLE, "Startup entries", None),
                    (Tab::DiskUsage, icon::HARD_DRIVES, "Disk usage", None),
                    (Tab::Find, icon::MAGNIFYING_GLASS, "Find file or window", None),
                ],
            ),
            (
                "Security",
                vec![
                    (Tab::Security, icon::SHIELD_CHECK, "Security", sec_badge),
                    (Tab::Trust, icon::SEAL_CHECK, "Trust check", None),
                    (Tab::Reports, icon::FILE_TEXT, "Reports", None),
                ],
            ),
            (
                "Automate",
                vec![
                    (Tab::AgentChat, icon::CHAT_CIRCLE_DOTS, "Chat with your PC", None),
                    (Tab::Knowledge, icon::LAPTOP, "Know my PC", None),
                    (Tab::Agents, icon::ROBOT, "Agents", agents_badge),
                    (Tab::Heal, icon::HEARTBEAT, "Self-healing", heal_badge),
                    (Tab::AgentSettings, icon::PLUGS_CONNECTED, "Models", None),
                    (Tab::LocalAi, icon::GRADUATION_CAP, "How models work", None),
                ],
            ),
            ("Tools", vec![(Tab::Browsers, icon::GLOBE_SIMPLE, "Launch", None)]),
            ("Help", vec![(Tab::Guide, icon::BOOK_OPEN_TEXT, "Guide", None), (Tab::Feedback, icon::LIGHTBULB, "Feedback & issues", None)]),
        ];
        let nav_w = layout::sidebar_width(window_w);
        let margin = if rail { Margin::symmetric(6, 12) } else { Margin::symmetric(16, 20) };
        egui::Panel::left("nav")
            .exact_size(nav_w) // egui 0.38 counts the frame stroke in the outer size
            .resizable(false)
            .frame(Frame::new().fill(SIDEBAR()).inner_margin(margin).stroke(Stroke::new(1.0_f32, BORDER())))
            .show(root, |ui| {
                ui.spacing_mut().item_spacing.y = if rail { 2.0 } else { 4.0 };
                if rail {
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Image::new(&self.logo).fit_to_exact_size(Vec2::splat(32.0)))
                            .on_hover_text(crate::SIDEBAR_TAGLINE_FULL);
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.add(egui::Image::new(&self.logo).fit_to_exact_size(Vec2::splat(40.0)));
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.add(egui::Label::new(theme::semi("Procwell").size(13.5)).extend());
                            theme::pill(ui, None, "Preview", AMBER());
                            // Own row under the pill so Large text can wrap; never .extend() here
                            // (that clipped to "Know what's runnin" at the sidebar edge).
                            ui.add(egui::Label::new(theme::caption(crate::SIDEBAR_TAGLINE)).wrap())
                                .on_hover_text(crate::SIDEBAR_TAGLINE_FULL);
                        });
                    });
                }
                ui.add_space(if rail { 10.0 } else { 16.0 });
                // Leave room for the bottom block: Settings, Report a problem, user pill, version.
                let footer_h = if rail { 120.0 } else { 172.0 };
                let list_h = (ui.available_height() - footer_h).max(120.0);
                egui::ScrollArea::vertical().id_salt("nav_scroll").max_height(list_h).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if rail {
                        for (title, items) in &groups {
                            for (tab, ic, label, badge) in items {
                                // Group name is part of the accessible / hover label in rail mode.
                                let tip = format!("{title}: {label}");
                                if nav_item_rail(ui, ic, &tip, label, self.tab == *tab, badge.as_ref()) {
                                    self.tab = *tab;
                                }
                            }
                            ui.add_space(6.0);
                        }
                    } else {
                        for (g, (title, items)) in groups.into_iter().enumerate() {
                            if g > 0 {
                                ui.add_space(10.0);
                            }
                            // Secondary groups (Automate, Tools, Help) fold away so the sidebar stays short.
                            // A group always opens when one of its pages is showing.
                            let foldable = matches!(title, "Automate" | "Tools" | "Help");
                            let holds_current = items.iter().any(|(tab, ..)| *tab == self.tab);
                            let key = egui::Id::unique(("nav_group_open", title));
                            let mut open = !foldable || holds_current || ui.data_mut(|d| d.get_persisted::<bool>(key).unwrap_or(false));
                            if foldable {
                                let label =
                                    if open { format!("{}  {title}", icon::CARET_DOWN) } else { format!("{}  {title}", icon::CARET_RIGHT) };
                                let r = ui
                                    .add(
                                        egui::Label::new(
                                            egui::RichText::new(label).size(11.0).color(FAINT()).family(theme::semibold_family()),
                                        )
                                        .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(if open { "Hide these pages" } else { "Show these pages" });
                                if r.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if r.clicked() && !holds_current {
                                    open = !open;
                                    ui.data_mut(|d| d.insert_persisted(key, open));
                                }
                            } else {
                                ui.label(egui::RichText::new(title).size(11.0).color(FAINT()).family(theme::semibold_family()));
                            }
                            ui.add_space(2.0);
                            if !open {
                                continue;
                            }
                            for (tab, ic, label, badge) in items {
                                if nav_item(ui, ic, label, self.tab == tab, badge) {
                                    self.tab = tab;
                                }
                            }
                        }
                    }
                });
                let mut report = false;
                // bottom_up: first widgets sit at the bottom of the panel.
                ui.with_layout(egui::Layout::bottom_up(if rail { egui::Align::Center } else { egui::Align::LEFT }), |ui| {
                    if rail {
                        let tip = if self.scan.admin { "Administrator" } else { "Standard user" };
                        let ic = if self.scan.admin { icon::SEAL_CHECK } else { icon::USER };
                        let _ = nav_item_rail(ui, ic, tip, tip, false, None);
                        ui.add_space(4.0);
                        report =
                            nav_item_rail(ui, icon::LIGHTBULB, "Report a problem", "Report a problem", self.tab == Tab::Feedback, None);
                        ui.add_space(2.0);
                        if nav_item_rail(ui, icon::GEAR_SIX, "Settings", "Settings", self.tab == Tab::Settings, None) {
                            self.tab = Tab::Settings;
                        }
                    } else {
                        ui.label(theme::caption(format!("Version {}", env!("CARGO_PKG_VERSION"))));
                        ui.add_space(6.0);
                        let (text, color, ic) = if self.scan.admin {
                            ("Administrator", GREEN(), icon::SEAL_CHECK)
                        } else {
                            ("Standard user", MUTED(), icon::USER)
                        };
                        theme::pill(ui, Some(ic), text, color);
                        ui.add_space(4.0);
                        let r = ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(format!("{}  Report a problem", icon::LIGHTBULB)).size(12.5).color(MUTED()),
                                )
                                .frame(false),
                            )
                            .on_hover_text("Open Feedback & issues with the page you are on. Nothing is sent until you choose.");
                        if r.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        report = r.clicked();
                        ui.add_space(4.0);
                        if nav_item(ui, icon::GEAR_SIX, "Settings", self.tab == Tab::Settings, None) {
                            self.tab = Tab::Settings;
                        }
                    }
                });
                if report {
                    let ctx = ui.ctx().clone();
                    self.open_feedback(&ctx, None);
                }
            });
    }
}

/// (tab, icon, label, optional badge text and colour)
type NavEntry = (Tab, &'static str, &'static str, Option<(String, Color32)>);

fn nav_item(ui: &mut egui::Ui, ic: &str, label: &str, selected: bool, badge: Option<(String, Color32)>) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
    let p = ui.painter();
    // Selected: pick-coloured pill plus a small accent bar on the left (Fluent sidebar).
    if selected {
        p.rect_filled(rect, CornerRadius::same(8), theme::PICK());
        let bar = egui::Rect::from_center_size(rect.left_center() + Vec2::new(4.0, 0.0), Vec2::new(3.0, 18.0));
        p.rect_filled(bar, CornerRadius::same(2), ACCENT());
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), CARD_HOVER());
    }
    let text_color = if selected {
        theme::strong_text()
    } else if resp.hovered() {
        TEXT()
    } else {
        MUTED()
    };
    let icon_color = if selected { ACCENT() } else { text_color };
    p.text(rect.left_center() + Vec2::new(14.0, 0.0), Align2::LEFT_CENTER, ic, FontId::proportional(20.0), icon_color);
    let font = if selected { FontId::new(theme::BODY, theme::semibold_family()) } else { FontId::proportional(theme::BODY) };
    p.text(rect.left_center() + Vec2::new(46.0, 0.0), Align2::LEFT_CENTER, label, font, text_color);
    if let Some((text, c)) = badge {
        let galley = p.layout_no_wrap(text, FontId::new(theme::CAPTION, theme::semibold_family()), c);
        let pill =
            egui::Rect::from_center_size(rect.right_center() - Vec2::new(24.0, 0.0), Vec2::new((galley.size().x + 14.0).max(26.0), 20.0));
        p.rect_filled(pill, CornerRadius::same(8), theme::status_chip_bg(c));
        p.galley(Pos2::new(pill.center().x - galley.size().x / 2.0, pill.center().y - galley.size().y / 2.0), galley, c);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    resp.clicked()
}

/// Icon-only nav control for the narrow sidebar rail. Hover tip and WidgetInfo carry the page name.
fn nav_item_rail(ui: &mut egui::Ui, ic: &str, tip: &str, accessible: &str, selected: bool, badge: Option<&(String, Color32)>) -> bool {
    ui.vertical_centered(|ui| {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
        let p = ui.painter();
        if selected {
            p.rect_filled(rect, CornerRadius::same(8), theme::PICK());
        } else if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(8), CARD_HOVER());
        }
        let icon_color = if selected {
            ACCENT()
        } else if resp.hovered() {
            TEXT()
        } else {
            MUTED()
        };
        p.text(rect.center(), Align2::CENTER_CENTER, ic, FontId::proportional(20.0), icon_color);
        if let Some((_, c)) = badge {
            p.circle_filled(rect.right_top() + Vec2::new(-6.0, 6.0), 4.0, *c);
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp.clone().on_hover_text(tip);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, accessible));
        resp.clicked()
    })
    .inner
}

impl App {
    /// Sampler, usage history and heal while the window may be hidden or minimised — no painting.
    fn background_tick(&mut self, ctx: &egui::Context, minimized: bool) {
        if !self.scan_started {
            self.scan = Scan::start(ctx.clone());
            self.scan_started = true;
            perf::mark("security scan started (after first frame)");
        }
        let view = pace::View {
            live_page: matches!(self.tab, Tab::Dashboard | Tab::Processes | Tab::System | Tab::Battery),
            minimized,
            focused: ctx.input(|i| i.viewport().focused.unwrap_or(true)),
            processes_page: self.tab == Tab::Processes,
        };
        if pace::publish(view) {
            self.sampler_thread.wake();
        }
        if let Some(s) = self.sampler_thread.latest() {
            self.on_sample(s);
        }
        self.scan.poll();
        self.poll_proc_ops();
        if minimized {
            // Usage history only: no heal/UI timers that keep waking a hidden window.
            if !llm::demo_mode() && self.usage.due() && !self.sampler.rows.is_empty() && self.sampler.mem_total != 0 {
                let gpu = self.gpu.snapshot();
                let battery = self.battery.snapshot();
                let fresh = gpu.status == gpu::GpuStatus::Ok && gpu.updated.is_some_and(|t| t.elapsed() < Duration::from_secs(25));
                let g = gpu.samples.first().filter(|_| fresh);
                let sample = usage::Sample {
                    cpu: self.sampler.total_cpu,
                    ram: (self.sampler.mem_used as f64 * 100.0 / self.sampler.mem_total as f64) as f32,
                    gpu: g.and_then(|s| s.util),
                    vram_mb: g.and_then(|s| s.mem_used_mb),
                    vram_total_mb: g.and_then(|s| s.mem_total_mb),
                    batt: battery.fresh().map(battery::Sample::of),
                };
                self.usage.record(cmd::now_unix(), sample);
            }
            ctx.request_repaint_after(pace::IDLE_EVERY);
            return;
        }
        self.poll_mgmt(ctx);
        self.poll_icons(ctx);
        self.poll_agents();
        self.heal_tick(ctx);
        self.usage_tick(ctx);
        self.feedback_tick(ctx);
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.winplace.flush();
    }

    /// When the OS hides the window, eframe skips `ui` and calls this instead — keep history alive.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(true));
        self.background_tick(ctx, minimized);
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        {
            use std::sync::atomic::{AtomicBool, Ordering};
            static FIRST: AtomicBool = AtomicBool::new(false);
            if !FIRST.swap(true, Ordering::Relaxed) {
                perf::mark("first frame");
                perf::set_first_frame_done();
            }
            static DATA: AtomicBool = AtomicBool::new(false);
            if !self.sampler.rows.is_empty() && !DATA.swap(true, Ordering::Relaxed) {
                perf::mark("dashboard has process data");
            }
            // Frames per 5 s, only when timing is on — otherwise this Mutex ran on every frame.
            if perf::logging() {
                use std::sync::atomic::AtomicU64;
                static FRAMES: AtomicU64 = AtomicU64::new(0);
                static WINDOW: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
                let n = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
                let mut w = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
                match *w {
                    None => *w = Some(std::time::Instant::now()),
                    Some(t) if t.elapsed() >= std::time::Duration::from_secs(5) => {
                        perf::mark(&format!(
                            "{n} frames in {:.1} s on {:?} (minimised {}, focused {})",
                            t.elapsed().as_secs_f32(),
                            self.tab,
                            ctx.input(|i| i.viewport().minimized.unwrap_or(false)),
                            ctx.input(|i| i.viewport().focused.unwrap_or(true))
                        ));
                        FRAMES.store(0, Ordering::Relaxed);
                        *w = Some(std::time::Instant::now());
                    }
                    Some(_) => {}
                }
            }
        }
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.background_tick(ctx, minimized);
        if minimized {
            // No sidebar, pages, gauges or dialogs while minimised — measured idle was ~same as
            // focused; painting was free CPU.
            return;
        }
        theme::follow_system(ctx);
        crate::know_ingest::KNOW_PAGE_VISIBLE.store(self.tab == Tab::Knowledge, std::sync::atomic::Ordering::Relaxed);
        self.winplace.tick(ctx);
        // Keep the window within the GPU's maximum texture size (8192 px), so the surface stays valid.
        let ppp = ctx.pixels_per_point();
        let screen = ctx.content_rect().size();
        let limit = 8000.0 / ppp.max(0.5);
        if screen.x.is_finite() && screen.y.is_finite() && (screen.x > limit || screen.y > limit) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            let (w, h) = layout::clamp_inner_size(screen.x.min(limit), screen.y.min(limit));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
        }
        if theme::take_explain_request(ctx) {
            self.explain_open = true;
        }
        if self.tab != self.prev_tab {
            if self.tab == Tab::Processes {
                // Creation stamps and per-process disk IO start here; ask for a fresh sample now.
                self.sampler_thread.wake();
            }
            if self.tab == Tab::Security && !self.scan.running() && self.scan.started.elapsed() > RESCAN_AFTER {
                self.rescan(ctx);
            }
            if self.prev_tab == Tab::DiskUsage {
                self.cancel_disk_scan();
                // Free the scan tree when the page closes; the last result is not kept.
                self.sysx.disk.data = None;
                let _ = self.sysx.disk.ok_rc(); // drops the shared copy too
                self.sysx.disk_nav.clear();
            }
            if self.tab == Tab::Feedback && self.prev_tab != Tab::Feedback {
                self.feedback.from_page = guide::for_tab(self.prev_tab).title.to_owned();
                self.feedback_entered(ctx);
            }
            self.prev_tab = self.tab;
        }

        self.sidebar(root);
        let window_w = ctx.content_rect().width();
        let (mx, my) = layout::content_margin(window_w);
        egui::Panel::bottom("status")
            .frame(Frame::new().fill(SIDEBAR()).inner_margin(Margin::symmetric(mx as i8, 8)).stroke(Stroke::new(1.0_f32, BORDER())))
            .show(root, |ui| {
                ui.label(theme::caption(if self.status.is_empty() { "Ready" } else { &self.status }));
            });
        if self.explain_open {
            self.explain_panel(root);
        }
        egui::CentralPanel::default().frame(Frame::new().fill(theme::BG()).inner_margin(Margin::symmetric(mx as i8, my as i8))).show(
            root,
            |ui| {
                // Pages built around a big table may scroll horizontally inside the table.
                // Prose pages (including How models work) scroll vertically only so text wraps
                // instead of growing a horizontal scrollbar.
                match self.tab {
                    Tab::Processes => {
                        egui::ScrollArea::both().auto_shrink([false, false]).id_salt("processes_page").show(ui, |ui| self.processes_ui(ui));
                        return;
                    }
                    Tab::Software => return self.software_ui(ui, ctx),
                    Tab::Patches => return self.patches_ui(ui, ctx),
                    Tab::Services => return self.services_ui(ui, ctx),
                    Tab::Events => return self.events_ui(ui, ctx),
                    Tab::Tasks => return self.tasks_ui(ui, ctx),
                    _ => {}
                }
                {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(("page", self.tab)).show(ui, |ui| {
                        ui.set_max_width(ui.available_width());
                        match self.tab {
                            Tab::Dashboard => self.dashboard_ui(ui),
                            Tab::Browsers => self.browsers_ui(ui),
                            Tab::System => self.system_ui(ui),
                            Tab::Battery => self.battery_ui(ui),
                            Tab::Network => self.network_ui(ui),
                            Tab::Visualize => self.visualize_ui(ui),
                            Tab::Memory => self.memory_ui(ui),
                            Tab::DiskUsage => self.disk_ui(ui),
                            Tab::Find => self.find_ui(ui),
                            Tab::Trust => self.trust_ui(ui),
                            Tab::Autoruns => self.autoruns_ui(ui),
                            Tab::Security => self.security_ui(ui, ctx),
                            Tab::Inventory => self.inventory_ui(ui, ctx),
                            Tab::Reports => self.reports_ui(ui, ctx),
                            Tab::Agents => self.agents_ui(ui, ctx),
                            Tab::AgentChat => self.agent_chat_ui(ui, ctx),
                            Tab::AgentSettings => self.agent_settings_ui(ui, ctx),
                            Tab::Knowledge => self.know_ui(ui, ctx),
                            Tab::Duplicates => self.dupes_ui(ui, ctx),
                            Tab::Heal => self.heal_ui(ui, ctx),
                            Tab::LocalAi => self.local_ai_ui(ui),
                            Tab::Guide => self.guide_ui(ui),
                            Tab::Feedback => self.feedback_ui(ui, ctx),
                            Tab::Settings => self.settings_ui(ui),
                            _ => {}
                        }
                    });
                }
            },
        );
        self.confirm_dialog(ctx);
        self.pending_dialog(ctx);
        self.vt_delete_dialog(ctx);
        self.mgmt_confirm_dialog(ctx);
        self.agents_confirm_dialog(ctx);
        self.first_launch_tip(ctx);
        crate::graphics::welcome_window(ctx);
        crate::graphics::about_window(ctx);
        self.drive_shots(ctx);
    }
}

/// What the Launch page's background scan found: browsers, Office, and their icons.
struct LaunchScan {
    browsers: Vec<browsers::Browser>,
    office: office::Suite,
    icons: browsers::IconJob,
}

fn main() -> eframe::Result {
    startup::run()
}

#[cfg(test)]
mod sidebar_tagline_tests {
    #[test]
    fn sidebar_tagline_stays_short_enough_to_wrap_beside_the_logo() {
        // Sidebar content width is ~200 px after margins; Large text size multiplies widths.
        // Keep the visible tagline short so wrapping (not .extend() clipping) stays readable.
        assert!(super::SIDEBAR_TAGLINE.chars().count() <= 20, "tagline too long for the sidebar: {:?}", super::SIDEBAR_TAGLINE);
        assert!(super::SIDEBAR_TAGLINE_FULL.contains(super::SIDEBAR_TAGLINE), "hover tip should expand the visible tagline");
        assert!(!super::SIDEBAR_TAGLINE.contains('\n'));
    }
}
