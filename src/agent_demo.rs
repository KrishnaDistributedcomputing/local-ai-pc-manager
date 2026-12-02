//! Linux preview only (`TOOLBOX_DEMO=1`): a mock model, so the Agents pages can be shown and
//! tested without any provider. Every answer is labelled as a mock.

#![forbid(unsafe_code)]
use crate::agents::Prompt;

pub const LABEL: &str = "DEMO — mock LLM response; no model was contacted";

pub fn mock_reply(prompt: &Prompt, want_json: bool) -> String {
    let u = &prompt.user;
    let has = |tool: &str| u.contains(&format!("tool={tool}>>>"));
    if !want_json {
        let mut s = format!("[{LABEL}]\n\n");
        if has("my_files") {
            s.push_str(&files_reply(u));
            return s;
        }
        if has("selected_item") {
            s.push_str(&explain_reply(u));
            return s;
        }
        if has("crash_analysis") {
            s.push_str(CRASH_REPLY);
            return s;
        }
        if has("top_processes") {
            s.push_str(
                "chrome.exe is the reason: it uses about 55% of the CPU and 2.9 GB of memory. \
Everything else is light (Code.exe is next at about 10%).\n\n\
- If it feels slow, open Chrome's own Task Manager (Shift+Esc) to find the busy tab.\n\
",
            );
        }
        if has("security_scan") {
            s.push_str("\nSecurity: Defender and the firewall are on. Two items need a look: Secure Boot is off, and one scheduled task runs from AppData.\n");
        }
        if has("patches") {
            s.push_str("\nUpdates: a restart is pending to finish installing updates.\n");
        }
        if !(has("top_processes") || has("security_scan") || has("patches")) {
            s.push_str("The collected data shows nothing unusual for this question.\n");
        }
        return s;
    }
    let allowed_lower = prompt.system.contains("- lower_priority");
    let summary = if has("security_scan") {
        "Defender, the firewall and UAC are on. Secure Boot is off and one scheduled task launches a program from AppData, which deserves a look."
    } else if has("top_processes") && allowed_lower {
        "chrome.exe is using about 55% of the CPU and 2.9 GB of memory, far more than anything else. Memory is under moderate pressure; drives have enough free space."
    } else if has("top_processes") && has("services") {
        "The PC is in good shape overall. chrome.exe is the heaviest process, memory is under moderate pressure, and the System log shows repeated disk warnings (ID 153) worth watching."
    } else if has("event_errors") {
        "The System log has repeated disk warnings (ID 153) and one unexpected shutdown in the last 24 hours; the Application log only shows a recurring .NET runtime error from one app."
    } else if has("patches") {
        "Updates were installed 6 days ago and a restart is pending to finish them."
    } else {
        "Nothing in the collected data needs attention."
    };
    let severity = if has("security_scan") || has("event_errors") || allowed_lower { "medium" } else { "low" };
    let actions = if allowed_lower {
        r#"[{"action":"lower_priority","target":"chrome.exe","pid":14212,"reason":"It used over half of the CPU for the whole snapshot; a lower priority keeps the PC responsive without closing it."}]"#
    } else {
        "[]"
    };
    let recs = if has("security_scan") {
        r#"["Turn on Secure Boot in the UEFI firmware settings (see learn.microsoft.com, Secure Boot).","Open Scheduled Tasks and check the task that runs from AppData; disable it if you do not recognise it.","Restart when convenient to finish pending updates."]"#
    } else if has("top_processes") && allowed_lower {
        r#"["Open Chrome's Task Manager (Shift+Esc) and close the tab or extension using the CPU.","If Chrome stays busy, restart it; approve the proposed priority change only if you want it slowed down now."]"#
    } else {
        r#"["Watch the disk warnings (ID 153); back up and check the drive's health on the Inventory page if they continue.","Close Chrome tabs you do not need to free memory.","Restart when convenient to finish pending updates."]"#
    };
    format!(r#"{{"summary":"[{LABEL}] {summary}","severity":"{severity}","recommendations":{recs},"proposed_actions":{actions}}}"#)
}

const CRASH_REPLY: &str = "\
**Most likely root cause: the graphics driver.**\n\n\
- Two days ago the PC blue-screened with bug check 0x116 (VIDEO_TDR_FAILURE: the graphics driver stopped responding) after an unexpected shutdown (Kernel-Power 41). The reliability history shows an NVIDIA driver install the same day.\n\
- chrome.exe crashed inside nvwgf2umx.dll, which is the NVIDIA user-mode driver, and a Windows Error Reporting record shows a LiveKernelEvent 141 (a GPU hang).\n\
- Teams.exe also crashed several times in ntdll.dll with an access violation. That points at the app itself, not the driver, and is a separate problem.\n\n\
**Next steps**\n\
1. Reinstall the previous stable NVIDIA driver (or the latest Studio driver) with a clean install.\n\
2. If it still happens, check GPU temperature and power on the Inventory page, and try without overclocking.\n\
3. Update or reinstall Teams.\n\
4. Nothing was changed on this PC; this was read-only.\n";

fn explain_reply(u: &str) -> String {
    let field = |key: &str| -> String { u.lines().find_map(|l| l.strip_prefix(key)).unwrap_or("").trim().to_owned() };
    let kind = field("Item type:");
    if kind.starts_with("process") {
        let name = field("Image name:");
        let (what, safe) = match name.to_ascii_lowercase().as_str() {
            "chrome.exe" => ("Google Chrome, the web browser. Each tab, extension and helper runs as its own chrome.exe, so several copies are normal.", "Yes. It is a normal program; the app cannot see its file path here, so check Task Manager > Details > Open file location if you want to be sure it is in Program Files."),
            "svchost.exe" => ("a Windows host process that runs built-in services. There are many of them.", "Normally yes. Malware sometimes uses this name, so a copy that is not in C:\\Windows\\System32 would be suspicious."),
            _ => ("a program running on your PC. I can only see its name and resource use, not its publisher or file path.", "I can't tell from this data alone. Search the name on microsoft.com or check its file location in Task Manager."),
        };
        return format!("**{name}** is {what}\n\n**Is it safe?** {safe}\n\n**Should I worry?** Only if it keeps using a lot of CPU or memory for no reason. If it does, press **Suggest fixes** below.\n");
    }
    if kind.starts_with("Windows event") {
        return format!("This is a record Windows wrote about **{}** (event {}). Events like this are mostly informational: Windows logs a lot, and one entry rarely means something is broken.\n\n**Should I worry?** Only if the same message repeats many times a day or you notice a matching problem (freezes, a failing drive). Use **Analyze crashes** on the Event Logs page for the bigger picture.\n", field("Source:"), field("Event ID:"));
    }
    if kind.starts_with("startup item") {
        return "This program is set to start every time you sign in, so it adds a little to your sign-in time.\n\n**Is it safe?** Items from well-known companies in Program Files usually are. One that starts from Temp, AppData or an unknown path deserves a closer look.\n\n**Should I worry?** Not if you recognise it. You can turn it off in Settings > Apps > Startup.\n".to_owned();
    }
    if kind.starts_with("Windows service") {
        return format!("**{}** is a background Windows service. Services run without a window and many are part of Windows itself.\n\n**Is it safe?** If it is from Microsoft or a vendor you use, yes.\n\n**Should I worry?** Not unless it is stopped when something depends on it.\n", field("Display name:"));
    }
    "This is one result from a security check. It tells you what Windows Toolbox found and how risky it looks.\n\n**Should I worry?** Follow the check's own advice; items marked *needs a look* are worth opening, items marked normal are not.\n".to_owned()
}

/// Fills an empty agents folder with the templates and a few labelled mock runs (Linux preview).
#[cfg(not(windows))]
pub fn seed(store: &crate::agents::Store) {
    use crate::agents::{templates, ActionKind};
    if store.exists() {
        return;
    }
    let now = crate::cmd::now_unix();
    let mut agents = templates();
    for (i, a) in agents.iter_mut().enumerate() {
        a.created = now - 86_400 * (7 - i as i64);
        if a.id == "high-cpu-investigator" {
            a.allowed_actions = vec![ActionKind::LowerPriority];
        }
        if a.id == "patch-status-reminder" {
            a.enabled = false;
        }
    }
    if store.save_agents(&agents).is_err() {
        return;
    }
    let settings = crate::llm::Settings::default();
    for id in ["weekly-security-review", "daily-health-check", "high-cpu-investigator"] {
        if let Some(a) = agents.iter().find(|a| a.id == id) {
            let _ = crate::agent_runner::run_agent(a, &settings, store, "manual");
        }
    }
}

/// A demo answer built from the numbered passages in the prompt: quotes the best one and cites it.
fn files_reply(u: &str) -> String {
    let Some(start) = u.find("tool=my_files>>>") else { return "No passages were found.\n".to_owned() };
    let body = &u[start..];
    let mut first: Option<(String, String)> = None;
    let mut lines = body.lines().skip(1);
    while let Some(l) = lines.next() {
        if let Some(rest) = l.strip_prefix("[1] ") {
            let title = rest.split(" | ").next().unwrap_or("the file").to_owned();
            let text: Vec<&str> = lines
                .by_ref()
                .take_while(|l| !l.starts_with("[2] ") && !l.starts_with("<<<"))
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .collect();
            first = Some((title, text.join(" ")));
            break;
        }
    }
    match first {
        Some((title, text)) => {
            let snippet: String = text.chars().take(260).collect();
            format!("Your notes say this in **{title}** [1]:\n\n> {snippet}\n\nThat is the closest match in the files you indexed.\n")
        }
        None => "I could not find anything in your indexed files that answers this.\n".to_owned(),
    }
}
