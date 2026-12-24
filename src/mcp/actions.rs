//! The two things the MCP server can change, both off unless started with `--allow-actions`:
//! end a program, and open a Windows Settings page. Both go through the app's own allow-list
//! (`procs::protection` and the creation-time identity check; `safety::check_open_uri`), both need
//! the person's confirmation every time, and both are logged.
//!
//! Confirmation: if the client supports MCP elicitation the person is asked through it. Otherwise
//! the first call returns a preview and a one-time token (valid 2 minutes, for exactly that
//! action); the action runs only when the same call is repeated with the token.

#![forbid(unsafe_code)]
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::io::{Incoming, Io};
use super::Server;
use crate::procs::{self, Protection};

const TOKEN_TTL: Duration = Duration::from_secs(120);
const MAX_TOKENS: usize = 8;

/// Programs that belong to Windows or its security software. Ending them breaks the session or
/// switches protection off, so the MCP server refuses them even though the person could confirm.
const NEVER: &[&str] = &[
    "svchost.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "securityhealthservice.exe",
    "securityhealthsystray.exe",
    "sgrmbroker.exe",
    "audiodg.exe",
    "spoolsv.exe",
    "ctfmon.exe",
    "sihost.exe",
    "taskhostw.exe",
    "runtimebroker.exe",
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "textinputhost.exe",
    "lockapp.exe",
    "logonui.exe",
    "wudfhost.exe",
    "dllhost.exe",
    "conhost.exe",
    "msedgewebview2.exe",
];

pub struct Token {
    code: String,
    key: String,
    expires: Instant,
    /// Process start time captured when the preview was made.
    created: Option<u64>,
}

/// The Settings pages that can be opened: (name, address, what it is).
pub const PAGES: &[(&str, &str, &str)] = &[
    ("windows_update", "ms-settings:windowsupdate", "Windows Update"),
    ("apps", "ms-settings:appsfeatures", "Installed apps"),
    ("startup_apps", "ms-settings:startupapps", "Apps that start with Windows"),
    ("battery", "ms-settings:batterysaver", "Battery and battery saver"),
    ("power", "ms-settings:powersleep", "Power and sleep"),
    ("storage", "ms-settings:storagesense", "Storage"),
    ("display", "ms-settings:display", "Display"),
    ("network", "ms-settings:network", "Network and internet"),
    ("bluetooth", "ms-settings:bluetooth", "Bluetooth and devices"),
    ("privacy", "ms-settings:privacy", "Privacy"),
    ("windows_security", "ms-settings:windowsdefender", "Windows Security (Defender)"),
    ("about", "ms-settings:about", "About this PC"),
];

pub fn page_names() -> Vec<&'static str> {
    PAGES.iter().map(|p| p.0).collect()
}

enum Gate {
    Go(Option<u64>),
    Reply(Value),
}

fn random_code() -> String {
    let s = RandomState::new();
    let mut h = s.build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    h.write_u32(std::process::id());
    format!("{:016x}", h.finish())
}

/// Asks through elicitation. `None`: the client cannot answer (so fall back to a token).
fn elicit(srv: &mut Server, io: &mut dyn Io, message: &str) -> Option<bool> {
    let id = srv.next_request_id();
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "elicitation/create",
        "params": {
            "message": message,
            "requestedSchema": {
                "type": "object",
                "properties": { "confirm": { "type": "boolean", "title": "Yes, do it", "description": "Tick to allow this one action." } },
                "required": ["confirm"]
            }
        }
    });
    if !io.send(&req) {
        return Some(false);
    }
    loop {
        let m = match io.recv() {
            Incoming::Msg(m) => m,
            Incoming::Bad(_) => continue,
            Incoming::Eof => return Some(false),
        };
        if m.get("id") == Some(&Value::String(id.clone())) && m.get("method").is_none() {
            if m.get("error").is_some() {
                return None;
            }
            let r = m.get("result");
            let accepted = r.and_then(|r| r.get("action")).and_then(Value::as_str) == Some("accept");
            let ticked = r.and_then(|r| r.pointer("/content/confirm")).and_then(Value::as_bool) == Some(true);
            return Some(accepted && ticked);
        }
        // Another message came first: answer a ping now, keep the rest for later.
        if m.get("method").and_then(Value::as_str) == Some("ping") {
            if let Some(pid) = m.get("id") {
                if !io.send(&json!({ "jsonrpc": "2.0", "id": pid, "result": {} })) {
                    return Some(false);
                }
            }
        } else {
            srv.defer(m);
        }
    }
}

fn gate(
    srv: &mut Server,
    io: &mut dyn Io,
    key: &str,
    message: &str,
    preview: Value,
    token: Option<&str>,
    created_now: Option<u64>,
) -> Result<Gate, String> {
    srv.tokens.retain(|t| t.expires > Instant::now());
    if let Some(code) = token {
        let Some(i) = srv.tokens.iter().position(|t| t.code == code && t.key == key) else {
            return Err("the confirmation token is not valid for this action, or it expired; call again without a token".to_owned());
        };
        let t = srv.tokens.remove(i);
        return Ok(Gate::Go(t.created));
    }
    if srv.elicit {
        match elicit(srv, io, message) {
            Some(true) => return Ok(Gate::Go(created_now)),
            Some(false) => {
                return Ok(Gate::Reply(json!({ "status": "declined", "message": "The person did not confirm. Nothing was changed." })));
            }
            None => srv.elicit = false,
        }
    }
    if srv.tokens.len() >= MAX_TOKENS {
        srv.tokens.remove(0);
    }
    let code = random_code();
    srv.tokens.push(Token { code: code.clone(), key: key.to_owned(), expires: Instant::now() + TOKEN_TTL, created: created_now });
    let mut v = preview;
    v["status"] = json!("confirmation_required");
    v["confirm_token"] = json!(code);
    v["expires_in_seconds"] = json!(TOKEN_TTL.as_secs());
    v["how_to_confirm"] = json!(
        "Nothing has happened yet. Show the person exactly what will happen. Only if they say yes, call this tool again with the same arguments plus confirm_token."
    );
    Ok(Gate::Reply(v))
}

fn log(srv: &Server, action: &str, target: &str, outcome: &str) {
    let clean = |s: &str| s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    srv.host.log_action(&format!("{}\t{}\t{}", clean(action), clean(target), clean(outcome)));
}

/// Why a program must not be ended through MCP, or §None§ when it may be (with confirmation).
pub fn refusal(pid: u32, name: &str, exe: Option<&str>, windows_dir: Option<&str>) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if procs::protection(pid, name) != Protection::None {
        return Some(format!("{name} is a protected system program (or this app)"));
    }
    if NEVER.contains(&lower.as_str()) {
        return Some(format!("{name} is a Windows or security program that Procwell never ends through MCP"));
    }
    if let (Some(win), Some(exe)) = (windows_dir, exe) {
        let norm = |s: &str| s.to_ascii_lowercase().replace('/', "\\");
        let (w, e) = (norm(win), norm(exe));
        if e.starts_with(&format!("{}\\", w.trim_end_matches('\\'))) {
            return Some(format!("{name} runs from the Windows folder"));
        }
    }
    None
}

pub fn end_process(srv: &mut Server, io: &mut dyn Io, args: &Value) -> Result<Value, String> {
    let pid = args.get("pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).ok_or("pid is required (a whole number)")?;
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("name is required: the program name exactly as list_top_processes shows it")?;
    let token = args.get("confirm_token").and_then(Value::as_str);

    let stats = srv.host.stats();
    let Some(row) = stats.rows.iter().find(|r| r.pid == pid) else {
        return Err(format!("no program with PID {pid} is running (it may have ended, or the PID was reused)"));
    };
    if !row.name.eq_ignore_ascii_case(name) {
        return Err(format!("PID {pid} is {}, not {name}; nothing was changed", row.name));
    }
    let lower = row.name.to_ascii_lowercase();
    let meta = srv.host.proc_meta();
    let exe = meta.iter().find(|m| m.pid == pid).and_then(|m| m.exe.clone());
    if let Some(why) = refusal(pid, &row.name, exe.as_deref(), srv.host.windows_dir().as_deref()) {
        log(srv, "end_process", &format!("{} ({pid})", row.name), &format!("refused: {why}"));
        return Err(format!("{why}; nothing was changed"));
    }
    let key = format!("end_process:{pid}:{lower}");
    let created = srv.host.creation_time(pid);
    let summary = format!(
        "End {} (PID {pid}): {:.1}% CPU, {} memory. Anything unsaved in it is lost.",
        row.name,
        row.cpu,
        procs::fmt_bytes(row.mem_bytes)
    );
    let preview = json!({
        "action": "end_process",
        "will_do": summary,
        "program": { "pid": pid, "name": row.name, "cpu_percent": round1(row.cpu), "memory_mb": row.mem_bytes / 1_048_576 },
    });
    let started = match gate(srv, io, &key, &format!("Procwell: {summary}"), preview, token, created)? {
        Gate::Reply(v) => {
            let outcome = v["status"].as_str().unwrap_or("?").to_owned();
            log(srv, "end_process", &format!("{} ({pid})", row.name), &outcome);
            return Ok(v);
        }
        Gate::Go(c) => c,
    };
    // The identity check inside terminate() re-reads the name and start time at this moment.
    match srv.host.terminate(pid, &row.name, started) {
        Ok(()) => {
            log(srv, "end_process", &format!("{} ({pid})", row.name), "ended");
            Ok(json!({ "status": "ended", "message": format!("Ended {} (PID {pid}).", row.name) }))
        }
        Err(e) => {
            log(srv, "end_process", &format!("{} ({pid})", row.name), &format!("failed: {e}"));
            Err(format!("could not end {} (PID {pid}): {e}", row.name))
        }
    }
}

pub fn open_settings_page(srv: &mut Server, io: &mut dyn Io, args: &Value) -> Result<Value, String> {
    let page = args.get("page").and_then(Value::as_str).ok_or("page is required")?;
    let token = args.get("confirm_token").and_then(Value::as_str);
    let Some(&(_, uri, what)) = PAGES.iter().find(|p| p.0 == page) else {
        return Err(format!("unknown page {page:?}; use one of: {}", page_names().join(", ")));
    };
    // The same check the app applies before it opens anything.
    crate::safety::check_open_uri(uri).map_err(|e| format!("refused: {e}"))?;
    let summary = format!("Open the Windows Settings page: {what}.");
    let preview = json!({ "action": "open_settings_page", "will_do": summary, "page": page });
    match gate(srv, io, &format!("open_settings_page:{page}"), &format!("Procwell: {summary}"), preview, token, None)? {
        Gate::Reply(v) => {
            let outcome = v["status"].as_str().unwrap_or("?").to_owned();
            log(srv, "open_settings_page", page, &outcome);
            Ok(v)
        }
        Gate::Go(_) => match srv.host.open_uri(uri) {
            Ok(()) => {
                log(srv, "open_settings_page", page, "opened");
                Ok(json!({ "status": "opened", "message": format!("Opened {what}.") }))
            }
            Err(e) => {
                log(srv, "open_settings_page", page, &format!("failed: {e}"));
                Err(format!("could not open the page: {e}"))
            }
        },
    }
}

fn round1(x: f32) -> f64 {
    (f64::from(x) * 10.0).round() / 10.0
}

#[cfg(test)]
impl Token {
    pub fn expire_now(&mut self) {
        self.expires = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    }
}

// ---------------------------------------------------------------------------------------------
// v0.12.0: suspend, resume, end a process tree
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcAction {
    Suspend,
    Resume,
    EndTree,
}

impl ProcAction {
    fn id(self) -> &'static str {
        match self {
            ProcAction::Suspend => "suspend_process",
            ProcAction::Resume => "resume_process",
            ProcAction::EndTree => "end_process_tree",
        }
    }
}

/// Shared target check: the PID is running, the name matches, and the program is not one MCP
/// never touches. Returns (row name, child processes as (pid, name, created) for a tree).
/// (pid, program name, lower-case name, child processes as (pid, name)).
type Target = (u32, String, String, Vec<(u32, String)>);

fn target(srv: &Server, args: &Value, act: ProcAction) -> Result<Target, String> {
    let pid = args.get("pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).ok_or("pid is required (a whole number)")?;
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("name is required: the program name exactly as list_top_processes shows it")?;
    let stats = srv.host.stats();
    let Some(row) = stats.rows.iter().find(|r| r.pid == pid) else {
        return Err(format!("no program with PID {pid} is running (it may have ended, or the PID was reused)"));
    };
    if !row.name.eq_ignore_ascii_case(name) {
        return Err(format!("PID {pid} is {}, not {name}; nothing was changed", row.name));
    }
    let meta = srv.host.proc_meta();
    let exe = meta.iter().find(|m| m.pid == pid).and_then(|m| m.exe.clone());
    if let Some(why) = refusal(pid, &row.name, exe.as_deref(), srv.host.windows_dir().as_deref()) {
        log(srv, act.id(), &format!("{} ({pid})", row.name), &format!("refused: {why}"));
        return Err(format!("{why}; nothing was changed"));
    }
    let mut members = Vec::new();
    if act == ProcAction::EndTree {
        let parents: std::collections::HashMap<u32, u32> = meta.iter().filter_map(|m| m.parent.map(|p| (m.pid, p))).collect();
        let started: std::collections::HashMap<u32, u64> = meta.iter().map(|m| (m.pid, m.start_unix)).collect();
        let pids: Vec<u32> = stats.rows.iter().map(|r| r.pid).collect();
        for d in crate::inspect::descendants(pid, &pids, &parents, &started) {
            if let Some(r) = stats.rows.iter().find(|r| r.pid == d) {
                members.push((d, r.name.clone()));
            }
        }
    }
    Ok((pid, row.name.clone(), name.to_ascii_lowercase(), members))
}

pub fn process_action(srv: &mut Server, io: &mut dyn Io, args: &Value, act: ProcAction) -> Result<Value, String> {
    let (pid, pname, lower, members) = target(srv, args, act)?;
    let token = args.get("confirm_token").and_then(Value::as_str);
    let created = srv.host.creation_time(pid);
    let summary = match act {
        ProcAction::Suspend => format!("Suspend {pname} (PID {pid}): it stops running until it is resumed."),
        ProcAction::Resume => format!("Resume {pname} (PID {pid})."),
        ProcAction::EndTree => format!(
            "End {pname} (PID {pid}) and its {} child process(es): {}. Anything unsaved in them is lost.",
            members.len(),
            members.iter().map(|(p, n)| format!("{n} ({p})")).collect::<Vec<_>>().join(", ")
        ),
    };
    let key = format!("{}:{pid}:{lower}", act.id());
    let preview = json!({
        "action": act.id(),
        "will_do": summary,
        "program": { "pid": pid, "name": pname },
        "children": members.iter().map(|(p, n)| json!({ "pid": p, "name": n })).collect::<Vec<_>>(),
    });
    let started = match gate(srv, io, &key, &format!("Procwell: {summary}"), preview, token, created)? {
        Gate::Reply(v) => {
            let outcome = v["status"].as_str().unwrap_or("?").to_owned();
            log(srv, act.id(), &format!("{pname} ({pid})"), &outcome);
            return Ok(v);
        }
        Gate::Go(c) => c,
    };
    let result = match act {
        ProcAction::Suspend => srv.host.suspend(pid, &pname, started).map(|()| format!("Suspended {pname} (PID {pid}).")),
        ProcAction::Resume => srv.host.resume(pid, &pname, started).map(|()| format!("Resumed {pname} (PID {pid}).")),
        ProcAction::EndTree => {
            // Children first (deepest last in the list, so reversed), then the root.
            let mut ended = 0;
            let mut failed = Vec::new();
            let mut skipped = Vec::new();
            for (cp, cn) in members.iter().rev() {
                if procs::protection(*cp, cn) == Protection::Critical {
                    skipped.push(format!("{cn} ({cp})"));
                    continue;
                }
                let c = srv.host.creation_time(*cp);
                match srv.host.terminate(*cp, cn, c) {
                    Ok(()) => ended += 1,
                    Err(e) => failed.push(format!("{cn} ({cp}): {e}")),
                }
            }
            srv.host.terminate(pid, &pname, started).map(|()| {
                let mut m = format!("Ended {pname} (PID {pid}) and {ended} child process(es).");
                if !skipped.is_empty() {
                    m.push_str(&format!(" Protected processes were skipped: {}.", skipped.join(", ")));
                }
                if !failed.is_empty() {
                    m.push_str(&format!(" {} could not be ended: {}", failed.len(), failed.join("; ")));
                }
                m
            })
        }
    };
    match result {
        Ok(message) => {
            log(srv, act.id(), &format!("{pname} ({pid})"), "done");
            Ok(json!({ "status": "done", "message": message }))
        }
        Err(e) => {
            log(srv, act.id(), &format!("{pname} ({pid})"), &format!("failed: {e}"));
            Err(format!(
                "could not {} {pname} (PID {pid}): {e}",
                match act {
                    ProcAction::Suspend => "suspend",
                    ProcAction::Resume => "resume",
                    ProcAction::EndTree => "end",
                }
            ))
        }
    }
}
