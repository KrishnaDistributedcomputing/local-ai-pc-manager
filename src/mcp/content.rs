//! MCP resources (read-only documents a client can attach) and prompts (ready-made questions).

#![forbid(unsafe_code)]
use serde_json::{json, Value};

use super::{tools, Server};

pub const URI_SNAPSHOT: &str = "procwell://system/snapshot";
pub const URI_PROCESSES: &str = "procwell://snapshot/latest";
pub const URI_BATTERY: &str = "procwell://battery/status";
pub const URI_FINDINGS: &str = "procwell://health/findings";

pub fn resources() -> Vec<Value> {
    vec![
        json!({
            "uri": URI_SNAPSHOT, "name": "system-snapshot", "title": "System snapshot",
            "description": "CPU, memory, disks, network, uptime, GPU, battery and the top programs, right now.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": URI_PROCESSES, "name": "process-snapshot", "title": "Process snapshot (latest)",
            "description": "A fresh snapshot of every running process taken when read: host summary, top CPU and memory, flagged processes and the full list. Same JSON as the snapshot_processes tool; no command lines.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": URI_BATTERY, "name": "battery-status", "title": "Battery status",
            "description": "Charge, state, power draw, health and cycles.", "mimeType": "application/json"
        }),
        json!({
            "uri": URI_FINDINGS, "name": "health-findings", "title": "Health findings",
            "description": "Recent self-healing findings with explanations; open problems first.", "mimeType": "application/json"
        }),
    ]
}

/// The JSON text of a resource, redacted like every tool result.
pub fn read_resource(srv: &Server, uri: &str) -> Result<String, String> {
    let h = srv.host.as_ref();
    // Before v0.11.0 the server was called process-manager (and clients may type processmanager://).
    let renamed = uri.replacen("process-manager://", "procwell://", 1).replacen("processmanager://", "procwell://", 1);
    let uri = renamed.as_str();
    let mut v = match uri {
        URI_SNAPSHOT => tools::system_summary(h),
        URI_PROCESSES => tools::snapshot_processes(h, &srv.red, &json!({}))?,
        URI_BATTERY => tools::battery_status(h),
        URI_FINDINGS => tools::findings_json(h, 15),
        _ => return Err(format!("Unknown resource: {uri}")),
    };
    super::redact_value(&srv.red, &mut v);
    Ok(v.to_string())
}

pub fn prompts() -> Vec<Value> {
    vec![
        json!({
            "name": "why_is_my_pc_slow", "title": "Why is my PC slow?",
            "description": "Look at CPU, memory, disk, startup apps, trends and findings, then explain the likely cause and what to do.",
            "arguments": [{ "name": "symptom", "description": "What you notice, for example 'fans loud' or 'laptop freezes at 4 PM'.", "required": false }]
        }),
        json!({
            "name": "battery_check", "title": "Battery check",
            "description": "Check battery health, drain and what is using power, and give advice.",
            "arguments": []
        }),
        json!({
            "name": "security_review", "title": "Security review",
            "description": "Run the security checks and explain each warning in plain words.",
            "arguments": []
        }),
    ]
}

fn user(text: String) -> Value {
    json!({ "description": "", "messages": [{ "role": "user", "content": { "type": "text", "text": text } }] })
}

pub fn get_prompt(name: &str, args: &Value) -> Result<Value, String> {
    Ok(match name {
        "why_is_my_pc_slow" => {
            let symptom = args.get("symptom").and_then(Value::as_str).map(|s| crate::safety::clip_text(s, 200)).filter(|s| !s.trim().is_empty());
            let extra = symptom.map_or(String::new(), |s| format!("\nWhat I notice: {s}\n"));
            user(format!(
                "Work out why my Windows PC feels slow, using the Procwell tools. Read-only: do not end any program.{extra}\n\
1. system_summary for the overall picture.\n\
2. list_top_processes sorted by cpu, then by memory (group_by_name true), and by disk if the drive looks busy.\n\
3. usage_trends (week) to see whether this is new or a pattern, and the busiest hour.\n\
4. startup_apps and services_summary for things that start with Windows or are stopped.\n\
5. recent_health_findings for problems the app already noticed.\n\
Then answer in plain words: the most likely cause first, the evidence (numbers), and 2 to 4 concrete steps, easiest first. \
Say what you could not check. Offer, but do not do, anything that changes the PC."
            ))
        }
        "battery_check" => user(
            "Check my laptop battery with the Procwell tools: battery_status, battery_history (week) and list_top_processes sorted by cpu. \
Tell me the health (and what the cycle count means), how long a charge really lasts versus what is claimed, what is draining it, and what I should change. \
Keep it short and plain. If there is no battery, say so."
                .to_owned(),
        ),
        "security_review" => user(
            "Run security_status with include_details true and startup_apps. Explain every warning or failure in plain words: what it means, how risky it is for me, and the exact Windows setting to fix it. \
Put the most important first. Do not change anything."
                .to_owned(),
        ),
        _ => return Err(format!("Unknown prompt: {name}")),
    })
}
