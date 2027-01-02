//! Runs agents: collect tool data → build the hardened prompt → ask the model → check its
//! answer → queue proposed actions for approval → save the run. Also the in-app scheduler
//! thread, the optional Windows scheduled task for "run when the app is closed", the headless
//! entry point and notifications.

// Unsafe is needed here: Win32 calls for the tray-style notification window. Every block has a SAFETY comment.
#![allow(unsafe_code)]
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::agent_tools::{self, Cache};
use crate::agents::{
    build_prompt, is_due, random_u64, Agent, Approval, ApprovalState, Prompt, Redactor, RunRecord, RunStatus, Severity, Store, Tool,
    ToolOutput,
};
use crate::llm::{self, Settings};

/// What a run would send, before anything is sent (the editor's "Preview data").
pub struct Preview {
    pub outputs: Vec<ToolOutput>,
    pub prompt: Prompt,
    pub provider: String,
    pub cloud: bool,
    pub redacted: bool,
}

pub fn gather(tools: &[Tool]) -> (Vec<ToolOutput>, Cache) {
    let mut cache = Cache::default();
    let outputs = tools.iter().map(|t| agent_tools::collect(*t, &mut cache)).collect();
    (outputs, cache)
}

/// Collects the data and builds the prompt without contacting a model. The health-report
/// tool is skipped here (it writes files).
pub fn preview(agent: &Agent, settings: &Settings) -> Preview {
    let steps: Vec<Tool> = agent.steps.iter().copied().filter(|t| *t != Tool::HealthReport).collect();
    let (outputs, _) = gather(&steps);
    let kind = settings.resolve(agent.provider);
    let redacted = settings.redact_for(kind, agent.redact);
    let r = Redactor::for_this_pc();
    let prompt = build_prompt(&agent.prompt, &outputs, &agent.allowed_actions, redacted.then_some(&r));
    Preview { outputs, prompt, provider: kind.label().to_owned(), cloud: settings.is_cloud(kind), redacted }
}

fn new_run_id(started: i64) -> String {
    format!("{:x}{:08x}", started.max(0), random_u64() as u32)
}

/// Runs one agent end to end and saves the record. Blocking: worker threads and the headless
/// mode only.
pub fn run_agent(agent: &Agent, settings: &Settings, store: &Store, trigger: &str) -> Result<RunRecord, String> {
    let _lock = store.try_lock(&agent.id).ok_or_else(|| format!("{} is already running", agent.name))?;
    let t0 = Instant::now();
    let started = crate::cmd::now_unix();
    let kind = settings.resolve(agent.provider);
    let redacted = settings.redact_for(kind, agent.redact);
    let (outputs, mut cache) = gather(&agent.steps);
    let failed_tools = outputs.iter().filter(|o| !o.ok).count();
    let r = Redactor::for_this_pc();
    let prompt = build_prompt(&agent.prompt, &outputs, &agent.allowed_actions, redacted.then_some(&r));
    let mut rec = RunRecord {
        id: new_run_id(started),
        agent_id: agent.id.clone(),
        agent_name: agent.name.clone(),
        started,
        duration_ms: 0,
        status: RunStatus::Failed,
        trigger: trigger.to_owned(),
        provider: kind.label().to_owned(),
        model: settings.model_for(kind).to_owned(),
        redacted,
        tool_outputs: outputs,
        sent: prompt.as_text(),
        response: String::new(),
        result: None,
        error: None,
        demo: false,
    };
    let mut approvals = Vec::new();
    match llm::complete(settings, kind, &prompt, true) {
        Ok(reply) => {
            rec.demo = reply.demo;
            rec.model = reply.model;
            rec.response = crate::agents::clip_text_keep_lines(&reply.text, crate::agents::MAX_RESPONSE_BYTES);
            let mut result = crate::agents::parse_result(&reply.text, &agent.allowed_actions);
            let props = std::mem::take(&mut result.proposed_actions);
            result.proposed_actions = agent_tools::ground_proposals(props, &mut cache, &mut result.rejected);
            for a in &result.proposed_actions {
                approvals.push(Approval {
                    id: random_u64() >> 11,
                    agent_id: agent.id.clone(),
                    agent_name: agent.name.clone(),
                    run_id: rec.id.clone(),
                    created: started,
                    action: a.clone(),
                    state: ApprovalState::Pending,
                });
            }
            rec.result = Some(result);
            rec.status = if failed_tools == 0 { RunStatus::Ok } else { RunStatus::Partial };
        }
        Err(e) => rec.error = Some(e),
    }
    rec.duration_ms = t0.elapsed().as_millis() as u64;
    let keep = |id: &str| -> u32 {
        if id == agent.id {
            agent.output.keep_runs
        } else {
            crate::agents::DEFAULT_RUNS_KEPT
        }
    };
    let keep_all = keep_for(store, keep);
    store.save_run(&rec, &keep_all)?;
    store.queue_approvals(approvals)?;
    notify_if_needed(agent, &rec);
    Ok(rec)
}

// ---------------------------------------------------------------------------------------------
// Fix-it suggestions from the Chat page
// ---------------------------------------------------------------------------------------------

/// Approvals proposed from the Chat page carry this agent id. It can never be a real agent id
/// (those are lower-case letters, digits and `-`), so no saved agent can share it.
pub const CHAT_AGENT_ID: &str = "@chat";

/// The model's proposal, after the app checked it against the allow-list and the live system.
#[derive(Clone, Debug)]
pub struct FixPlan {
    pub summary: String,
    pub severity: crate::agents::Severity,
    /// The model's reasoning and manual steps, shown to the owner.
    pub reasoning: Vec<String>,
    pub proposals: Vec<crate::agents::ProposedAction>,
    /// Proposals the app refused, and why.
    pub rejected: Vec<String>,
    /// How many were newly added to the approval queue.
    pub queued: usize,
    pub queue_error: Option<String>,
    pub unstructured: bool,
    pub tools: Vec<ToolOutput>,
    pub prompt_text: String,
    pub cloud: bool,
    pub redacted: bool,
    pub provider: String,
    pub model: String,
    pub demo: bool,
}

/// The task text sent with the data. It carries only the owner's own question, never text a
/// model wrote earlier (that came from untrusted data and must not move into the trusted slot).
pub fn fix_task(question: &str) -> String {
    format!(
        "The PC owner asked: \"{}\"\nUsing only the data below, explain in 'summary' what is wrong, give the reasoning and any \
manual steps in 'recommendations', and propose fixes ONLY as ALLOWED ACTIONS for processes or services that appear in the data. \
Every proposal needs a one-sentence reason. If no allowed action would help, leave proposed_actions empty and say so.",
        crate::safety::clip_text(question, 300)
    )
}

/// Turns the model's text into a checked plan. Pure apart from looking at the live system.
pub fn plan_from_reply(text: &str, cache: &mut Cache) -> FixPlan {
    let mut result = crate::agents::parse_result(text, &crate::agents::ActionKind::ALL);
    let props = std::mem::take(&mut result.proposed_actions);
    let proposals = agent_tools::ground_proposals(props, cache, &mut result.rejected);
    FixPlan {
        summary: result.summary,
        severity: result.severity,
        reasoning: result.recommendations,
        proposals,
        rejected: result.rejected,
        queued: 0,
        queue_error: None,
        unstructured: result.unstructured,
        tools: Vec::new(),
        prompt_text: String::new(),
        cloud: false,
        redacted: false,
        provider: String::new(),
        model: String::new(),
        demo: false,
    }
}

/// Asks the model for fixes and queues the checked ones for approval. Blocking: worker thread.
/// Fresh process and service data is collected so PIDs and names are current.
pub fn suggest_fixes(
    settings: &Settings,
    kind: llm::ProviderKind,
    question: &str,
    prior: &[ToolOutput],
    store: &Store,
) -> Result<FixPlan, String> {
    let (fresh, mut cache) = gather(&[Tool::TopProcesses, Tool::Services]);
    let mut outputs: Vec<ToolOutput> = prior.iter().filter(|o| o.ok && !fresh.iter().any(|f| f.tool == o.tool)).cloned().collect();
    outputs.extend(fresh);
    let redacted = settings.redact_for(kind, None);
    let r = Redactor::for_this_pc();
    let prompt = build_prompt(&fix_task(question), &outputs, &crate::agents::ActionKind::ALL, redacted.then_some(&r));
    let reply = llm::complete(settings, kind, &prompt, true)?;
    let mut plan = plan_from_reply(&reply.text, &mut cache);
    let now = crate::cmd::now_unix();
    let approvals: Vec<Approval> = plan
        .proposals
        .iter()
        .map(|a| Approval {
            id: random_u64() >> 11,
            agent_id: CHAT_AGENT_ID.to_owned(),
            agent_name: "Chat".to_owned(),
            run_id: format!("chat-{now}"),
            created: now,
            action: a.clone(),
            state: crate::agents::ApprovalState::Pending,
        })
        .collect();
    match store.update_approvals(|all| {
        let mut added = 0;
        for a in approvals {
            let dup = all.iter().any(|x| {
                x.state == crate::agents::ApprovalState::Pending
                    && x.action.kind == a.action.kind
                    && x.action.target.eq_ignore_ascii_case(&a.action.target)
                    && x.action.pid == a.action.pid
            });
            if !dup {
                all.push(a);
                added += 1;
            }
        }
        added
    }) {
        Ok(n) => plan.queued = n,
        Err(e) => plan.queue_error = Some(e),
    }
    plan.cloud = settings.is_cloud(kind);
    plan.redacted = redacted;
    plan.provider = kind.label().to_owned();
    plan.model = reply.model;
    plan.demo = reply.demo;
    plan.prompt_text = prompt.as_text();
    plan.tools = outputs;
    Ok(plan)
}

/// Each agent's own "keep N runs", read from the saved config.
fn keep_for<'a>(store: &Store, current: impl Fn(&str) -> u32 + 'a) -> impl Fn(&str) -> u32 + 'a {
    let map: HashMap<String, u32> =
        store.load_agents().map(|(a, _)| a.into_iter().map(|a| (a.id, a.output.keep_runs)).collect()).unwrap_or_default();
    move |id: &str| map.get(id).copied().unwrap_or_else(|| current(id))
}

fn notify_if_needed(agent: &Agent, rec: &RunRecord) {
    if !agent.output.toast {
        return;
    }
    let (sev, text) = match (&rec.result, &rec.error) {
        (Some(r), _) => (r.severity, r.summary.clone()),
        (None, Some(e)) => (Severity::High, format!("The run failed: {e}")),
        _ => return,
    };
    if sev < agent.output.notify_at && rec.error.is_none() && rec.result.as_ref().is_none_or(|r| r.proposed_actions.is_empty()) {
        return;
    }
    let pending = rec.result.as_ref().map_or(0, |r| r.proposed_actions.len());
    let mut body = crate::safety::clip_text(&text, 180);
    if pending > 0 {
        body.push_str(&format!(" — {pending} action(s) waiting for your approval"));
    }
    toast(&format!("{}: {}", crate::safety::clip_text(&agent.name, 40), sev.label()), &body, sev >= Severity::High);
}

// ---------------------------------------------------------------------------------------------
// In-app scheduler
// ---------------------------------------------------------------------------------------------

pub enum Cmd {
    RunNow(String),
    Wake,
}

pub enum Done {
    Started(String),
    Finished(Box<RunRecord>),
    Failed(String, String),
}

/// The scheduler thread: checks every 20 seconds which agents are due and runs them one at a
/// time, plus anything the owner started with Run now. Agents that have a Windows scheduled
/// task ("run when the app is closed") are left to that task.
pub struct Scheduler {
    tx: Sender<Cmd>,
    rx: Receiver<Done>,
}

impl Scheduler {
    pub fn spawn(ctx: eframe::egui::Context, store: Store) -> Self {
        let (tx, cmd_rx) = channel::<Cmd>();
        let (done_tx, rx) = channel::<Done>();
        std::thread::Builder::new()
            .name("agents".to_owned())
            .spawn(move || scheduler_loop(ctx, store, cmd_rx, done_tx))
            .expect("failed to start the agents thread");
        Self { tx, rx }
    }

    pub fn run_now(&self, id: &str) {
        let _ = self.tx.send(Cmd::RunNow(id.to_owned()));
    }

    pub fn wake(&self) {
        let _ = self.tx.send(Cmd::Wake);
    }

    pub fn poll(&self) -> Vec<Done> {
        self.rx.try_iter().collect()
    }
}

fn scheduler_loop(ctx: eframe::egui::Context, store: Store, cmd_rx: Receiver<Cmd>, done: Sender<Done>) {
    let mut queue: VecDeque<(String, &'static str)> = VecDeque::new();
    let mut attempted: HashMap<String, i64> = HashMap::new();
    let mut wait = Duration::from_secs(3);
    loop {
        match cmd_rx.recv_timeout(wait) {
            Ok(c) => handle(c, &mut queue),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while let Ok(c) = cmd_rx.try_recv() {
            handle(c, &mut queue);
        }
        wait = Duration::from_secs(20);
        let agents = store.load_agents().map(|(a, _)| a).unwrap_or_default();
        if !llm::demo_mode() && !crate::startup::safe_mode() {
            let now = crate::cmd::now_unix();
            let offset = crate::cmd::local_offset_secs();
            let mut last = store.last_runs();
            for (k, v) in &attempted {
                let e = last.entry(k.clone()).or_insert(*v);
                *e = (*e).max(*v);
            }
            for a in agents.iter().filter(|a| a.enabled && !a.run_when_closed) {
                if is_due(a, last.get(&a.id).copied(), now, offset) && !queue.iter().any(|(id, _)| id == &a.id) {
                    queue.push_back((a.id.clone(), "schedule"));
                }
            }
        }
        while let Some((id, trigger)) = queue.pop_front() {
            let Some(agent) = agents.iter().find(|a| a.id == id).cloned() else { continue };
            attempted.insert(id.clone(), crate::cmd::now_unix());
            let _ = done.send(Done::Started(id.clone()));
            ctx.request_repaint();
            let settings = llm::load_settings();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_agent(&agent, &settings, &store, trigger)))
                .unwrap_or_else(|_| Err("the run failed unexpectedly".to_owned()));
            let _ = done.send(match r {
                Ok(rec) => Done::Finished(Box::new(rec)),
                Err(e) => Done::Failed(id, e),
            });
            ctx.request_repaint();
            while let Ok(c) = cmd_rx.try_recv() {
                handle(c, &mut queue);
            }
        }
    }
}

fn handle(c: Cmd, queue: &mut VecDeque<(String, &'static str)>) {
    if let Cmd::RunNow(id) = c {
        if !queue.iter().any(|(q, _)| q == &id) {
            queue.push_back((id, "manual"));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Headless runs (Windows scheduled task)
// ---------------------------------------------------------------------------------------------

/// `procwell.exe --run-agent <id> --headless`. Returns the process exit code. Only
/// agents that have "Run when the app is closed" switched on can be run this way.
pub fn headless(args: &[String]) -> Option<i32> {
    let i = args.iter().position(|a| a == "--run-agent")?;
    let id = args.get(i + 1)?.clone();
    if !args.iter().any(|a| a == "--headless") {
        return None;
    }
    if !crate::agents::valid_agent_id(&id) {
        return Some(2);
    }
    let store = Store::open();
    let Ok((agents, _)) = store.load_agents() else { return Some(3) };
    let Some(agent) = agents.into_iter().find(|a| a.id == id && a.enabled && a.run_when_closed) else { return Some(4) };
    let settings = llm::load_settings();
    match run_agent(&agent, &settings, &store, "scheduled task") {
        Ok(r) if r.error.is_none() => Some(0),
        Ok(_) => Some(1),
        Err(_) => Some(5),
    }
}

/// The Task Scheduler name for an agent's task (under a "Windows Toolbox" folder, the original name, kept so existing tasks keep working).
pub fn task_name(id: &str) -> String {
    format!(r"\Windows Toolbox\Agent {id}")
}

/// `schtasks /Create` arguments for an agent's schedule. `None` for Manual (nothing to run).
pub fn schtasks_args(agent: &Agent, exe: &str) -> Result<Vec<String>, String> {
    use crate::agents::Schedule;
    if !crate::agents::valid_agent_id(&agent.id) {
        return Err("invalid agent id".to_owned());
    }
    if exe.contains('"') || !exe.to_ascii_lowercase().ends_with(".exe") {
        return Err("the app's own path cannot be used in a scheduled task".to_owned());
    }
    let tr = format!("\"{exe}\" --run-agent {} --headless", agent.id);
    if tr.len() > 261 {
        return Err("the app is in a folder with a path too long for Task Scheduler; move it to a shorter path".to_owned());
    }
    let mut a: Vec<String> = vec!["/Create".into(), "/TN".into(), task_name(&agent.id), "/TR".into(), tr, "/F".into()];
    let hm = |h: u8, m: u8| format!("{h:02}:{m:02}");
    match &agent.schedule {
        Schedule::Manual => return Err("a manual agent has no schedule to register".to_owned()),
        Schedule::EveryMinutes { minutes } => a.extend(["/SC".into(), "MINUTE".into(), "/MO".into(), minutes.to_string()]),
        Schedule::Hourly { minute } => a.extend(["/SC".into(), "HOURLY".into(), "/ST".into(), hm(0, *minute)]),
        Schedule::Daily { hour, minute } => a.extend(["/SC".into(), "DAILY".into(), "/ST".into(), hm(*hour, *minute)]),
        Schedule::Weekly { weekday, hour, minute } => {
            const D: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
            let d = D.get(usize::from(*weekday)).ok_or("bad weekday")?;
            a.extend(["/SC".into(), "WEEKLY".into(), "/D".into(), (*d).into(), "/ST".into(), hm(*hour, *minute)]);
        }
    }
    Ok(a)
}

#[cfg(windows)]
fn schtasks(args: &[String]) -> Result<String, String> {
    let exe = crate::cmd::system_exe("schtasks.exe");
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (out, code) = crate::cmd::run_hidden(&exe, &refs, Duration::from_secs(30))?;
    if code == 0 {
        Ok(out)
    } else {
        Err(crate::safety::clip_text(out.trim(), 300))
    }
}

/// Registers (or updates) the agent's user-level scheduled task. Not elevated (no /RL HIGHEST).
pub fn register_task(agent: &Agent) -> Result<String, String> {
    if let Some(why) = crate::package_identity::refuse_scheduled_agent_reason(crate::package_identity::store_restrictions_active()) {
        return Err(why.to_owned());
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
        if !crate::safety::is_plain_local_path(&exe) {
            return Err("the app is not on a local drive; copy it to a local folder first".to_owned());
        }
        schtasks(&schtasks_args(agent, &exe)?)?;
        Ok(format!("Scheduled task {} created", task_name(&agent.id)))
    }
    #[cfg(not(windows))]
    {
        schtasks_args(agent, "/opt/procwell.exe")?;
        Ok(format!("Demo: would create the scheduled task {}", task_name(&agent.id)))
    }
}

pub fn remove_task(id: &str) -> Result<String, String> {
    if !crate::agents::valid_agent_id(id) {
        return Err("invalid agent id".to_owned());
    }
    #[cfg(windows)]
    {
        match schtasks(&["/Delete".into(), "/TN".into(), task_name(id), "/F".into()]) {
            Ok(_) => Ok(format!("Scheduled task {} removed", task_name(id))),
            Err(e) if e.to_ascii_lowercase().contains("cannot find") || e.contains("does not exist") => {
                Ok("No scheduled task to remove".to_owned())
            }
            Err(e) => Err(e),
        }
    }
    #[cfg(not(windows))]
    Ok(format!("Demo: would remove the scheduled task {}", task_name(id)))
}

// ---------------------------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------------------------

/// A Windows notification (a tray balloon, which Windows 10 and 11 show as a toast). Runs on its
/// own thread for a few seconds. Does nothing in the Linux preview.
pub fn toast(title: &str, body: &str, warning: bool) {
    #[cfg(windows)]
    {
        let (title, body) = (title.to_owned(), body.to_owned());
        let h = std::thread::spawn(move || toast_win(&title, &body, warning));
        // The headless process would exit before Windows shows it; wait there.
        if std::env::args().any(|a| a == "--headless") {
            let _ = h.join();
        }
    }
    #[cfg(not(windows))]
    let _ = (title, body, warning);
}

#[cfg(windows)]
fn toast_win(title: &str, body: &str, warning: bool) {
    use windows::core::w;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, LoadIconW, HWND_MESSAGE, IDI_INFORMATION, WINDOW_EX_STYLE, WINDOW_STYLE,
    };
    fn copy(dst: &mut [u16], s: &str) {
        let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
        dst[..w.len()].copy_from_slice(&w);
        dst[w.len()] = 0;
    }
    // SAFETY: plain Win32 calls; the window and icon are removed before returning.
    unsafe {
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Procwell notification"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        ) else {
            return;
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_INFO | NIF_ICON | NIF_TIP,
            hIcon: LoadIconW(None, IDI_INFORMATION).unwrap_or_default(),
            dwInfoFlags: if warning { NIIF_WARNING } else { NIIF_INFO },
            ..Default::default()
        };
        copy(&mut nid.szTip, "Procwell");
        copy(&mut nid.szInfoTitle, title);
        copy(&mut nid.szInfo, body);
        if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            std::thread::sleep(Duration::from_secs(8));
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        let _ = DestroyWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Schedule;

    #[test]
    fn fix_plans_only_ever_contain_allow_listed_actions_for_real_targets() {
        let reply = r#"{"summary":"Chrome is busy","severity":"medium","recommendations":["Close tabs","Because it uses most of the CPU"],
          "proposed_actions":[
            {"action":"end_process","target":"chrome.exe","pid":14212,"reason":"kill it"},
            {"action":"disable_startup_item","target":"OneDrive","reason":"slow sign-in"},
            {"action":"run_command","target":"cmd.exe /c del C:\\*","reason":"free space"},
            {"action":"lower_priority","target":"ghost.exe","pid":999999,"reason":"not running"},
            {"action":"restart_service","target":"NoSuchService","reason":"missing"},
            {"action":"restart_service","target":"Spooler","reason":"print queue is stuck"}
          ],"command":"del /s /q C:\\"}"#;
        let plan = plan_from_reply(reply, &mut Cache::default());
        assert!(plan
            .proposals
            .iter()
            .all(|p| matches!(p.kind, crate::agents::ActionKind::LowerPriority | crate::agents::ActionKind::RestartService)));
        assert!(plan.proposals.iter().all(|p| p.target != "chrome.exe" && p.target != "OneDrive"), "{:?}", plan.proposals);
        assert!(plan.proposals.iter().any(|p| p.target.eq_ignore_ascii_case("Spooler")), "{:?} / {:?}", plan.proposals, plan.rejected);
        assert!(plan.proposals.len() == 1, "{:?}", plan.proposals);
        assert!(plan.rejected.len() >= 4, "{:?}", plan.rejected);
        assert_eq!(plan.reasoning.len(), 2, "the reasoning is kept for display");
        // A reply that is not JSON proposes nothing.
        let plain = plan_from_reply("Just run `format c:` please", &mut Cache::default());
        assert!(plain.proposals.is_empty() && plain.unstructured);
    }

    #[test]
    fn fix_task_carries_only_the_owners_question() {
        let t = fix_task("Why is it slow?\u{202E}");
        assert!(t.contains("Why is it slow?") && !t.contains('\u{202E}'));
        assert!(t.contains("ONLY as ALLOWED ACTIONS"));
        assert!(!CHAT_AGENT_ID.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
        assert!(!crate::agents::valid_agent_id(CHAT_AGENT_ID), "no saved agent can use the chat id");
    }

    #[test]
    fn task_arguments() {
        let mut a =
            Agent { id: "daily-health".into(), name: "x".into(), schedule: Schedule::Daily { hour: 8, minute: 5 }, ..Agent::default() };
        let args = schtasks_args(&a, r"C:\Tools\procwell.exe").unwrap();
        assert_eq!(
            args,
            [
                "/Create",
                "/TN",
                r"\Windows Toolbox\Agent daily-health",
                "/TR",
                r#""C:\Tools\procwell.exe" --run-agent daily-health --headless"#,
                "/F",
                "/SC",
                "DAILY",
                "/ST",
                "08:05"
            ]
        );
        assert!(!args.iter().any(|x| x.contains("HIGHEST")));
        a.schedule = Schedule::Weekly { weekday: 6, hour: 21, minute: 0 };
        assert!(schtasks_args(&a, r"C:\t.exe").unwrap().ends_with(&["/D".into(), "SUN".into(), "/ST".into(), "21:00".into()]));
        a.schedule = Schedule::EveryMinutes { minutes: 30 };
        assert!(schtasks_args(&a, r"C:\t.exe").unwrap().ends_with(&["MINUTE".into(), "/MO".into(), "30".into()]));
        a.schedule = Schedule::Manual;
        assert!(schtasks_args(&a, r"C:\t.exe").is_err());
        a.schedule = Schedule::Hourly { minute: 0 };
        assert!(schtasks_args(&a, "C:\\a\" & calc.exe").is_err());
        a.id = "Bad Id".into();
        assert!(schtasks_args(&a, r"C:\t.exe").is_err());
    }

    #[test]
    fn headless_needs_opt_in() {
        assert_eq!(headless(&["x".into()]), None);
        assert_eq!(headless(&["x".into(), "--run-agent".into(), "a".into()]), None);
        assert_eq!(headless(&["x".into(), "--run-agent".into(), "../evil".into(), "--headless".into()]), Some(2));
    }

    #[test]
    fn store_build_refuses_scheduled_agent_registration() {
        let prev = std::env::var_os("TOOLBOX_FORCE_PACKAGED");
        std::env::set_var("TOOLBOX_FORCE_PACKAGED", "1");
        let a = Agent { id: "daily-health".into(), schedule: Schedule::Daily { hour: 8, minute: 0 }, ..Agent::default() };
        let err = register_task(&a).unwrap_err();
        assert!(err.contains("Microsoft Store"), "{err}");
        match prev {
            Some(v) => std::env::set_var("TOOLBOX_FORCE_PACKAGED", v),
            None => std::env::remove_var("TOOLBOX_FORCE_PACKAGED"),
        }
    }
}
