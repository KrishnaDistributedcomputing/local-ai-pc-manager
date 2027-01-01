//! Protocol, tools and actions, against a fake PC (no real system data is read).

use std::cell::RefCell;
use std::collections::VecDeque;

use serde_json::{json, Value};

use super::host::{Host, ProcMeta};
use super::io::{Incoming, Io};
use super::{actions, tools, Server};
use crate::agents::Redactor;
use crate::battery::Reading;
use crate::gpu::GpuSample;
use crate::heal::{self, Check as HealCheck, EventKind};
use crate::manage::{Program, Service};
use crate::procs::{DiskRow, ProcRow, Stats};
use crate::security::{Check, StartupItem};
use crate::usage::History;

const GB: u64 = 1 << 30;

#[derive(Default)]
struct Calls {
    terminated: Vec<(u32, String, Option<u64>)>,
    opened: Vec<String>,
    logged: Vec<String>,
    suspended: Vec<(u32, String, Option<u64>)>,
}

struct Fake {
    rows: Vec<ProcRow>,
    meta: Vec<ProcMeta>,
    events: Vec<heal::Event>,
    battery: Option<Reading>,
    calls: RefCell<Calls>,
    windows_dir: Option<String>,
}

fn row(pid: u32, name: &str, cpu: f32, mem_mb: u64) -> ProcRow {
    ProcRow { pid, name: name.to_owned(), cpu, mem_bytes: mem_mb << 20, disk_bps: 1024.0 * f64::from(pid % 7) }
}

fn meta(pid: u32, parent: Option<u32>, exe: &str) -> ProcMeta {
    ProcMeta {
        pid,
        parent,
        exe: (!exe.is_empty()).then(|| exe.to_owned()),
        start_unix: 1_800_000_000,
        run_secs: 3600,
        status: "Run".to_owned(),
    }
}

fn fake() -> Fake {
    Fake {
        rows: vec![
            row(4, "System", 0.3, 14),
            row(100, "dana-tool.exe", 40.0, 500),
            row(200, "chrome.exe", 20.0, 1500),
            row(201, "chrome.exe", 5.0, 700),
            row(300, "explorer.exe", 1.0, 200),
            row(400, "svchost.exe", 1.0, 100),
            row(500, "notepad.exe", 0.1, 20),
            row(600, "winword.exe", 2.0, 300),
        ],
        meta: vec![
            meta(100, Some(300), r"C:\Users\Dana\AppData\Local\Tools\dana-tool.exe"),
            meta(200, Some(300), r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            meta(201, Some(200), r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            meta(300, None, r"C:\Windows\explorer.exe"),
            meta(400, None, r"C:\Windows\System32\svchost.exe"),
            meta(500, Some(300), r"C:\Tools\notepad.exe"),
            meta(600, Some(300), r"C:\Windows\Temp\winword.exe"),
        ],
        events: Vec::new(),
        battery: None,
        calls: RefCell::new(Calls::default()),
        windows_dir: Some(r"C:\Windows".to_owned()),
    }
}

impl Host for Fake {
    fn stats(&self) -> Stats {
        Stats {
            rows: self.rows.clone(),
            total_cpu: 33.0,
            per_core: vec![30.0; 8],
            cpu_brand: "Test CPU".to_owned(),
            mem_used: 8 * GB,
            mem_total: 16 * GB,
            disk_rows: vec![DiskRow { mount: r"C:\".to_owned(), used: 100 * GB, free: 150 * GB, total: 250 * GB }],
            uptime_secs: 90_000,
            ..Stats::default()
        }
    }
    fn proc_meta(&self) -> Vec<ProcMeta> {
        self.meta.clone()
    }
    fn gpus(&self) -> Result<Vec<GpuSample>, String> {
        Err("nvidia-smi was not found".to_owned())
    }
    fn battery(&self) -> (Option<Reading>, Option<String>) {
        (self.battery.clone(), None)
    }
    fn history(&self, _now: i64) -> History {
        History::default()
    }
    fn heal_events(&self, _max: usize) -> Vec<heal::Event> {
        self.events.clone()
    }
    fn services(&self) -> Result<Vec<Service>, String> {
        let svc = |name: &str, state: &str, start: &str| Service {
            name: name.to_owned(),
            display: format!("{name} service"),
            state: state.to_owned(),
            start: start.to_owned(),
            ..Service::default()
        };
        Ok(vec![svc("Spooler", "Running", "Auto"), svc("MyUpdater", "Stopped", "Auto"), svc("Manual1", "Stopped", "Manual")])
    }
    fn software(&self) -> Result<Vec<Program>, String> {
        Ok(vec![
            Program {
                name: "Zed".into(),
                publisher: "Zed Inc".into(),
                size_kb: Some(2048),
                installed: "2026-01-01".into(),
                ..Program::default()
            },
            Program {
                name: "Alpha".into(),
                publisher: "Dana's Software".into(),
                size_kb: Some(10_240),
                uninstall: Some("C:\\secret\\uninstall.exe /token=abc".into()),
                ..Program::default()
            },
        ])
    }
    fn security(&self) -> (Vec<Check>, bool, Option<u32>) {
        (
            vec![Check::new(crate::security::Status::Warn, "Defender signatures are old").detail(crate::security::Sev::Warn, "age 9 days")],
            false,
            Some(80),
        )
    }
    fn startup_items(&self) -> Vec<StartupItem> {
        vec![StartupItem {
            source: "HKCU Run".into(),
            name: "Tool".into(),
            program: crate::autoruns::SanitizedProgram::from_existing_file(r"C:\Users\Dana\tool.exe"),
        }]
    }
    fn creation_time(&self, pid: u32) -> Option<u64> {
        Some(u64::from(pid) * 10)
    }
    fn process_tree_entries(&self) -> Vec<crate::procs::TreeSnapEntry> {
        // Coherent fake enumeration: image from the process list, parent from meta.
        self.rows
            .iter()
            .map(|r| {
                let ppid = self.meta.iter().find(|m| m.pid == r.pid).and_then(|m| m.parent).unwrap_or(0);
                crate::procs::TreeSnapEntry { pid: r.pid, ppid, image: r.name.clone() }
            })
            .collect()
    }
    fn terminate(&self, pid: u32, name: &str, created: Option<u64>) -> Result<(), String> {
        self.calls.borrow_mut().terminated.push((pid, name.to_owned(), created));
        Ok(())
    }
    fn open_uri(&self, uri: &str) -> Result<(), String> {
        self.calls.borrow_mut().opened.push(uri.to_owned());
        Ok(())
    }
    fn log_action(&self, line: &str) {
        self.calls.borrow_mut().logged.push(line.to_owned());
    }
    // Made-up inspection data on every platform, so these tests do not depend on the CI runner's own processes.
    fn proc_detail(&self, pid: u32, name: &str) -> crate::inspect::Detail {
        crate::inspect_demo::detail(pid, name)
    }
    fn signatures(&self, paths: &[String]) -> std::collections::HashMap<String, crate::inspect::SigInfo> {
        crate::inspect_demo::signatures(paths)
    }
    fn find_module(&self, query: &str, pids: &[u32]) -> (Vec<(u32, Vec<String>)>, usize) {
        crate::inspect_demo::find_module(query, pids)
    }
    fn endpoints(&self) -> Result<Vec<crate::netconn::Endpoint>, String> {
        crate::netconn_demo::endpoints()
    }
    fn autoruns(&self) -> Vec<crate::autoruns::Entry> {
        crate::autoruns_demo::collect()
    }
    fn now(&self) -> i64 {
        1_800_000_000
    }
    fn windows_dir(&self) -> Option<String> {
        self.windows_dir.clone()
    }
    fn os_name(&self) -> String {
        "Windows 11 Test (build 26100)".to_owned()
    }
}

/// Messages in, messages out.
#[derive(Default)]
struct Script {
    inbox: VecDeque<Incoming>,
    out: Vec<Value>,
}

impl Io for Script {
    fn recv(&mut self) -> Incoming {
        self.inbox.pop_front().unwrap_or(Incoming::Eof)
    }
    fn send(&mut self, v: &Value) -> bool {
        self.out.push(v.clone());
        true
    }
}

fn server(allow: bool) -> Server {
    Server::new(Box::new(fake()), Redactor::new("dana", "DANA-PC"), allow)
}

fn rpc(s: &mut Server, io: &mut Script, method: &str, params: Value) -> Value {
    s.handle(io, json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })).expect("a reply")
}

fn call(s: &mut Server, io: &mut Script, name: &str, args: Value) -> Value {
    rpc(s, io, "tools/call", json!({ "name": name, "arguments": args }))
}

fn payload(reply: &Value) -> (bool, Value) {
    let r = &reply["result"];
    let text = r["content"][0]["text"].as_str().expect("text content");
    (r["isError"].as_bool().unwrap(), serde_json::from_str(text).expect("JSON text"))
}

#[test]
fn initialize_negotiates_version_and_elicitation() {
    let mut io = Script::default();
    let mut s = server(false);
    let r = rpc(&mut s, &mut io, "initialize", json!({ "protocolVersion": "2025-03-26", "capabilities": { "elicitation": {} } }));
    assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
    assert!(!s.elicit, "elicitation only exists from 2025-06-18");
    let r = rpc(&mut s, &mut io, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": { "elicitation": {} } }));
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert!(s.elicit);
    let r = rpc(&mut s, &mut io, "initialize", json!({ "protocolVersion": "1999-01-01" }));
    assert_eq!(r["result"]["protocolVersion"], super::LATEST);
    assert!(!s.elicit);
    assert_eq!(r["result"]["serverInfo"]["name"], "procwell");
    assert!(r["result"]["capabilities"]["tools"].is_object() && r["result"]["capabilities"]["resources"].is_object());
}

#[test]
fn protocol_edge_cases() {
    let mut io = Script::default();
    let mut s = server(false);
    // A notification gets no answer; a stray response is ignored; a batch is refused.
    assert!(s.handle(&mut io, json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
    assert!(s.handle(&mut io, json!({ "jsonrpc": "2.0", "id": "x", "result": {} })).is_none());
    let b = s.handle(&mut io, json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }])).unwrap();
    assert_eq!(b["error"]["code"], -32600);
    let r = rpc(&mut s, &mut io, "does/not/exist", json!({}));
    assert_eq!(r["error"]["code"], -32601);
    assert_eq!(rpc(&mut s, &mut io, "ping", json!({}))["result"], json!({}));
    let bad_id = s.handle(&mut io, json!({ "jsonrpc": "2.0", "id": [1], "method": "ping" })).unwrap();
    assert_eq!(bad_id["error"]["code"], -32600);
    // The serve loop answers bad lines and stops at end of input.
    io.inbox.push_back(Incoming::Bad("parse error: x".into()));
    io.inbox.push_back(Incoming::Msg(json!({ "jsonrpc": "2.0", "id": 7, "method": "ping" })));
    s.serve(&mut io);
    assert_eq!(io.out[0]["error"]["code"], -32700);
    assert_eq!(io.out[1]["id"], 7);
}

#[test]
fn tool_list_is_read_only_unless_actions_are_on() {
    let ro = tools::list(false);
    assert_eq!(ro.len(), 24);
    assert!(ro.iter().all(|t| t["annotations"]["readOnlyHint"] == true));
    assert!(!tools::exists("end_process", false) && tools::exists("end_process", true));
    let all = tools::list(true);
    assert_eq!(all.len(), 29);
    let end = all.iter().find(|t| t["name"] == "end_process").unwrap();
    assert_eq!(end["annotations"]["destructiveHint"], true);
    assert_eq!(end["annotations"]["readOnlyHint"], false);
    for t in &all {
        assert!(t["description"].as_str().unwrap().len() > 20 && t["inputSchema"]["type"] == "object", "{t}");
    }
    let mut io = Script::default();
    let mut s = server(false);
    let r = call(&mut s, &mut io, "end_process", json!({ "pid": 200, "name": "chrome.exe" }));
    assert_eq!(r["error"]["code"], -32602, "an action tool does not exist when actions are off");
}

#[test]
fn everything_returned_is_redacted() {
    let mut io = Script::default();
    let mut s = server(false);
    for (name, args) in [
        ("list_top_processes", json!({ "group_by_name": false, "limit": 20 })),
        ("get_process", json!({ "pid": 100 })),
        ("process_tree", json!({})),
        ("startup_apps", json!({})),
        ("installed_apps", json!({})),
        ("system_summary", json!({})),
    ] {
        let text = call(&mut s, &mut io, name, args)["result"]["content"][0]["text"].as_str().unwrap().to_ascii_lowercase();
        assert!(!text.contains("dana"), "{name} leaked the user name: {text}");
        assert!(!text.contains("dana-pc"));
    }
    let text = call(&mut s, &mut io, "get_process", json!({ "pid": 100 }))["result"]["content"][0]["text"].as_str().unwrap().to_owned();
    assert!(text.contains(r"C:\\Users\\<user>\\AppData"), "{text}");
    // Errors are redacted too.
    let e = call(&mut s, &mut io, "get_process", json!({ "pid": 1 }));
    assert_eq!(e["result"]["isError"], true);
}

#[test]
fn uninstall_commands_are_never_returned() {
    let mut io = Script::default();
    let mut s = server(false);
    let text = call(&mut s, &mut io, "installed_apps", json!({}))["result"]["content"][0]["text"].as_str().unwrap().to_owned();
    assert!(!text.contains("secret") && !text.contains("token"), "{text}");
}

#[test]
fn top_processes_sort_group_and_clamp() {
    let mut io = Script::default();
    let mut s = server(false);
    let (err, v) = payload(&call(&mut s, &mut io, "list_top_processes", json!({ "sort_by": "memory", "limit": 2 })));
    assert!(!err);
    let l = v["processes"].as_array().unwrap();
    assert_eq!(l.len(), 2);
    assert_eq!(l[0]["name"], "chrome.exe");
    assert_eq!(l[0]["instances"], 2);
    assert_eq!(l[0]["memory_mb"], 2200);
    assert_eq!(l[0]["largest_instance_pid"], 200);
    let (_, v) = payload(&call(&mut s, &mut io, "list_top_processes", json!({ "limit": 9999, "group_by_name": false })));
    assert_eq!(v["processes"].as_array().unwrap().len(), 8, "clamped to 50, only 8 exist");
    assert_eq!(v["processes"][0]["name"], "<user>-tool.exe");
    let (err, v) = payload(&call(&mut s, &mut io, "list_top_processes", json!({ "sort_by": "gpu" })));
    assert!(err && v["error"].as_str().unwrap().contains("one of"));
    let (err, _) = payload(&call(&mut s, &mut io, "list_top_processes", json!({ "limit": "ten" })));
    assert!(err);
}

#[test]
fn get_process_details_and_protection() {
    let mut io = Script::default();
    let mut s = server(true);
    let (_, v) = payload(&call(&mut s, &mut io, "get_process", json!({ "pid": 201 })));
    assert_eq!(v["parent"]["pid"], 200);
    assert_eq!(v["instances_with_same_name"], 2);
    assert_eq!(v["can_be_ended_via_mcp"], true);
    let (_, v) = payload(&call(&mut s, &mut io, "get_process", json!({ "pid": 400 })));
    assert_eq!(v["can_be_ended_via_mcp"], false);
    assert!(v["why_not_endable"].as_str().unwrap().contains("svchost"));
    let (_, v) = payload(&call(&mut s, &mut io, "get_process", json!({ "pid": 300 })));
    assert!(v["protection"].as_str().unwrap().starts_with("warn"));
    assert_eq!(v["children_total"], 4);
    let (err, _) = payload(&call(&mut s, &mut io, "get_process", json!({})));
    assert!(err, "pid is required");
}

#[test]
fn tree_totals_cycles_and_budget() {
    let f = fake();
    let s = f.stats();
    let v = tools::build_tree(&s, &f.meta, None, 3, 50).unwrap();
    let roots = v["roots"].as_array().unwrap();
    let explorer = roots.iter().find(|r| r["pid"] == 300).unwrap();
    assert_eq!(explorer["branch"]["processes"], 6, "explorer + dana-tool + chrome + its child + notepad + winword");
    assert_eq!(explorer["branch"]["memory_mb"], 200 + 500 + 1500 + 700 + 20 + 300);
    // Depth 1 shows no children, and says how many were left out.
    let v = tools::build_tree(&s, &f.meta, Some(300), 1, 50).unwrap();
    assert_eq!(v["roots"][0]["children"].as_array().unwrap().len(), 0);
    assert_eq!(v["roots"][0]["children_not_shown"], 4);
    // A budget of 2 stops early.
    let v = tools::build_tree(&s, &f.meta, Some(300), 3, 2).unwrap();
    assert_eq!(v["roots"][0]["children"].as_array().unwrap().len(), 1);
    // A parent cycle (PID reuse) cannot loop forever.
    let cyc = vec![meta(200, Some(201), ""), meta(201, Some(200), "")];
    let v = tools::build_tree(&s, &cyc, None, 6, 50).unwrap();
    assert!(v["roots"].as_array().unwrap().iter().any(|r| r["pid"] == 200 || r["pid"] == 201));
    assert!(tools::build_tree(&s, &f.meta, Some(9999), 3, 10).is_err());
}

#[test]
fn battery_none_and_gpu_missing_are_plain_answers() {
    let mut io = Script::default();
    let mut s = server(false);
    let (err, v) = payload(&call(&mut s, &mut io, "battery_status", json!({})));
    assert!(!err && v["present"] == false);
    let (err, v) = payload(&call(&mut s, &mut io, "gpu_status", json!({})));
    assert!(!err && v["available"] == false && v["reason"].as_str().unwrap().contains("nvidia-smi"));
    let (_, v) = payload(&call(&mut s, &mut io, "battery_history", json!({ "range": "today" })));
    assert_eq!(v["covered_minutes"], 0);
    let (_, v) = payload(&call(&mut s, &mut io, "usage_trends", json!({})));
    assert_eq!(v["enough_data"], false);
    let (err, _) = payload(&call(&mut s, &mut io, "usage_trends", json!({ "range": "year" })));
    assert!(err);
}

#[test]
fn battery_reading_is_described() {
    let raw = crate::battery::demo_raw("");
    let r = crate::battery::reading(&raw).unwrap();
    let v = tools::reading_json(&r);
    assert_eq!(v["present"], true);
    assert_eq!(v["cycles"], 663);
    assert!(v["assessment"].as_str().unwrap().contains("71%"));
}

#[test]
fn services_security_and_apps() {
    let mut io = Script::default();
    let mut s = server(false);
    let (_, v) = payload(&call(&mut s, &mut io, "quick_status", json!({})));
    assert_eq!(v["cpu_percent"], 33.0);
    assert_eq!(v["memory_percent"], 50.0);
    assert_eq!(v["battery"]["present"], false);
    let (_, v) = payload(&call(&mut s, &mut io, "services_summary", json!({})));
    assert_eq!(v["matching"], 1);
    assert_eq!(v["services"][0]["name"], "MyUpdater");
    assert_eq!(v["automatic_but_stopped_should_be_running"], 1);
    let (_, v) = payload(&call(&mut s, &mut io, "services_summary", json!({ "filter": "all", "query": "spool" })));
    assert_eq!(v["matching"], 1);
    let (_, v) = payload(&call(&mut s, &mut io, "security_status", json!({ "include_details": true })));
    assert_eq!(v["score"], 80);
    assert_eq!(v["warnings"], 1);
    assert_eq!(v["checks"][0]["details"][0]["severity"], "warning");
    let (_, v) = payload(&call(&mut s, &mut io, "installed_apps", json!({ "sort_by": "size", "limit": 1 })));
    assert_eq!(v["apps"][0]["name"], "Alpha");
    assert_eq!(v["total_installed"], 2);
}

fn event(at: i64, kind: EventKind, check: HealCheck, text: &str) -> heal::Event {
    heal::Event { at, kind, check, text: text.to_owned() }
}

#[test]
fn findings_open_problems_and_explanations() {
    let mut f = fake();
    f.events = vec![
        event(1, EventKind::Check, HealCheck::Disk, "ok"),
        event(2, EventKind::Problem, HealCheck::Disk, "C: has 4 GB free"),
        event(3, EventKind::Problem, HealCheck::Services, "Spooler stopped"),
        event(4, EventKind::Resolved, HealCheck::Services, "Spooler is running again"),
        event(5, EventKind::Check, HealCheck::Hog, "ok"),
    ];
    let v = tools::findings_json(&f, 10);
    let open = v["open_problems"].as_array().unwrap();
    assert_eq!(open.len(), 1, "the service problem was resolved: {v}");
    assert_eq!(open[0]["check"], "Free space on the system drive");
    assert!(open[0]["what_it_means"].as_str().unwrap().len() > 20 && open[0]["what_to_do"].as_str().unwrap().len() > 20);
    let recent = v["recent"].as_array().unwrap();
    assert_eq!(recent.len(), 3, "routine checks are left out");
    assert_eq!(recent[0]["kind"], "resolved", "newest first");
    for c in HealCheck::ALL {
        let (a, b) = tools::explain(c);
        assert!(a.len() > 20 && b.len() > 20);
    }
    let empty = tools::findings_json(&fake(), 5);
    assert!(empty["note"].as_str().unwrap().contains("empty"));
}

/// A server whose fake host's call log the test can read afterwards.
fn watched(allow: bool) -> (Server, std::rc::Rc<RefCell<Calls>>) {
    struct Shared(Fake, std::rc::Rc<RefCell<Calls>>);
    macro_rules! fwd {
        ($($n:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => { $(fn $n(&self, $($a: $t),*) -> $r { self.0.$n($($a),*) })* };
    }
    impl Host for Shared {
        fwd! {
            stats() -> Stats; proc_meta() -> Vec<ProcMeta>; gpus() -> Result<Vec<GpuSample>, String>;
            battery() -> (Option<Reading>, Option<String>); history(n: i64) -> History; heal_events(m: usize) -> Vec<heal::Event>;
            services() -> Result<Vec<Service>, String>; software() -> Result<Vec<Program>, String>;
            security() -> (Vec<Check>, bool, Option<u32>); startup_items() -> Vec<StartupItem>; creation_time(p: u32) -> Option<u64>;
            process_tree_entries() -> Vec<crate::procs::TreeSnapEntry>;
            now() -> i64; windows_dir() -> Option<String>; os_name() -> String;
        }
        fn terminate(&self, pid: u32, name: &str, created: Option<u64>) -> Result<(), String> {
            self.1.borrow_mut().terminated.push((pid, name.to_owned(), created));
            Ok(())
        }
        fn open_uri(&self, uri: &str) -> Result<(), String> {
            self.1.borrow_mut().opened.push(uri.to_owned());
            Ok(())
        }
        fn log_action(&self, line: &str) {
            self.1.borrow_mut().logged.push(line.to_owned());
        }
        fn suspend(&self, pid: u32, name: &str, created: Option<u64>) -> Result<(), String> {
            self.1.borrow_mut().suspended.push((pid, name.to_owned(), created));
            Ok(())
        }
        fn resume(&self, pid: u32, name: &str, _created: Option<u64>) -> Result<(), String> {
            // Pretend Windows refused: a protected process.
            Err(format!("access denied (needs admin): Windows protects this process ({pid} {name})"))
        }
    }
    let log = std::rc::Rc::new(RefCell::new(Calls::default()));
    let s = Server::new(Box::new(Shared(fake(), log.clone())), Redactor::new("dana", "DANA-PC"), allow);
    (s, log)
}

#[test]
fn end_process_refuses_protected_and_mismatched() {
    let (mut s, log) = watched(true);
    let mut io = Script::default();
    for (pid, name) in [(4, "System"), (300, "explorer.exe"), (400, "svchost.exe")] {
        let (err, v) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": pid, "name": name })));
        assert!(err, "{name}: {v}");
    }
    // Wrong name for the PID, unknown PID, missing arguments.
    assert!(payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 200, "name": "firefox.exe" }))).0);
    assert!(payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 12345, "name": "x.exe" }))).0);
    assert!(payload(&call(&mut s, &mut io, "end_process", json!({ "name": "x.exe" }))).0);
    assert!(payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 200 }))).0);
    assert!(log.borrow().terminated.is_empty(), "nothing was ended");
    assert!(log.borrow().logged.iter().any(|l| l.contains("refused")), "refusals are logged");
    // A program in the Windows folder is refused by path even if its name looks harmless.
    assert!(actions::refusal(7, "helper.exe", Some(r"C:\WINDOWS\system32\helper.exe"), Some(r"C:\Windows")).is_some());
    assert!(actions::refusal(7, "helper.exe", Some(r"C:\Windowsish\helper.exe"), Some(r"C:\Windows")).is_none());
    assert!(actions::refusal(7, "helper.exe", None, None).is_none());
    // The app itself is protected.
    assert!(actions::refusal(std::process::id(), "procwell.exe", None, None).is_some());
}

#[test]
fn end_process_token_flow() {
    let (mut s, log) = watched(true);
    let mut io = Script::default();
    let (err, v) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "Notepad.exe" })));
    assert!(!err);
    assert_eq!(v["status"], "confirmation_required");
    let token = v["confirm_token"].as_str().unwrap().to_owned();
    assert_eq!(token.len(), 16);
    assert!(log.borrow().terminated.is_empty(), "the preview ends nothing");
    // A token for a different process does not work.
    let (err, _) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 600, "name": "winword.exe", "confirm_token": token })));
    assert!(err);
    assert!(log.borrow().terminated.is_empty());
    // The right token works once, with the start time captured at preview time.
    let (err, v) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "notepad.exe", "confirm_token": token })));
    assert!(!err, "{v}");
    assert_eq!(v["status"], "ended");
    assert_eq!(log.borrow().terminated, vec![(500, "notepad.exe".to_owned(), Some(5000))]);
    let (err, _) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "notepad.exe", "confirm_token": token })));
    assert!(err, "a token works once");
    assert_eq!(log.borrow().terminated.len(), 1);
    assert!(log.borrow().logged.iter().any(|l| l.contains("ended")));
}

#[test]
fn expired_token_is_refused() {
    let (mut s, log) = watched(true);
    let mut io = Script::default();
    let (_, v) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "notepad.exe" })));
    let token = v["confirm_token"].as_str().unwrap().to_owned();
    s.tokens.iter_mut().for_each(actions::Token::expire_now);
    let (err, _) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "notepad.exe", "confirm_token": token })));
    assert!(err);
    assert!(log.borrow().terminated.is_empty());
}

fn elicit_reply(id: &str, action: &str, confirm: bool) -> Incoming {
    Incoming::Msg(json!({ "jsonrpc": "2.0", "id": id, "result": { "action": action, "content": { "confirm": confirm } } }))
}

#[test]
fn elicitation_accept_decline_and_fallback() {
    // Accept
    let (mut s, log) = watched(true);
    s.elicit = true;
    let mut io = Script::default();
    // A ping arrives while the tool waits: it is answered at once, the elicitation answer follows.
    io.inbox.push_back(Incoming::Msg(json!({ "jsonrpc": "2.0", "id": 99, "method": "ping" })));
    io.inbox.push_back(elicit_reply("pm-1", "accept", true));
    let (err, v) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "notepad.exe" })));
    assert!(!err && v["status"] == "ended", "{v}");
    assert_eq!(io.out[0]["method"], "elicitation/create");
    assert!(io.out[0]["params"]["message"].as_str().unwrap().contains("notepad.exe"));
    assert_eq!(io.out[1]["id"], 99, "ping answered while waiting");
    assert_eq!(log.borrow().terminated.len(), 1);

    // Decline, and accept without ticking the box, both change nothing.
    for reply in [elicit_reply("pm-1", "decline", false), elicit_reply("pm-1", "accept", false), elicit_reply("pm-1", "cancel", true)] {
        let (mut s, log) = watched(true);
        s.elicit = true;
        let mut io = Script::default();
        io.inbox.push_back(reply);
        let (err, v) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "notepad.exe" })));
        assert!(!err && v["status"] == "declined", "{v}");
        assert!(log.borrow().terminated.is_empty());
    }

    // The client says it can elicit but errors: fall back to the token.
    let (mut s, log) = watched(true);
    s.elicit = true;
    let mut io = Script::default();
    io.inbox.push_back(Incoming::Msg(json!({ "jsonrpc": "2.0", "id": "pm-1", "error": { "code": -32601, "message": "no" } })));
    let (_, v) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "notepad.exe" })));
    assert_eq!(v["status"], "confirmation_required");
    assert!(!s.elicit);
    assert!(log.borrow().terminated.is_empty());

    // The client disconnects while asked: nothing happens.
    let (mut s, log) = watched(true);
    s.elicit = true;
    let mut io = Script::default();
    let (_, v) = payload(&call(&mut s, &mut io, "end_process", json!({ "pid": 500, "name": "notepad.exe" })));
    assert_eq!(v["status"], "declined");
    assert!(log.borrow().terminated.is_empty());
}

#[test]
fn settings_pages_use_the_allow_list() {
    for (name, uri, _) in actions::PAGES {
        assert!(crate::safety::check_open_uri(uri).is_ok(), "{name}: {uri}");
    }
    let (mut s, log) = watched(true);
    let mut io = Script::default();
    assert!(payload(&call(&mut s, &mut io, "open_settings_page", json!({ "page": "cmd" }))).0);
    assert!(payload(&call(&mut s, &mut io, "open_settings_page", json!({ "page": "file:///c:/windows/system32/calc.exe" }))).0);
    assert!(payload(&call(&mut s, &mut io, "open_settings_page", json!({}))).0);
    let (_, v) = payload(&call(&mut s, &mut io, "open_settings_page", json!({ "page": "windows_update" })));
    assert_eq!(v["status"], "confirmation_required");
    assert!(log.borrow().opened.is_empty());
    let token = v["confirm_token"].as_str().unwrap();
    let (err, v) = payload(&call(&mut s, &mut io, "open_settings_page", json!({ "page": "windows_update", "confirm_token": token })));
    assert!(!err && v["status"] == "opened");
    assert_eq!(log.borrow().opened, vec!["ms-settings:windowsupdate".to_owned()]);
}

#[test]
fn resources_and_prompts() {
    let mut io = Script::default();
    let mut s = server(false);
    let list = rpc(&mut s, &mut io, "resources/list", json!({}));
    assert_eq!(list["result"]["resources"].as_array().unwrap().len(), 4);
    for u in ["procwell://system/snapshot", "procwell://battery/status", "procwell://health/findings"] {
        let r = rpc(&mut s, &mut io, "resources/read", json!({ "uri": u }));
        let text = r["result"]["contents"][0]["text"].as_str().unwrap();
        serde_json::from_str::<Value>(text).unwrap();
        assert!(!text.to_ascii_lowercase().contains("dana"));
    }
    assert!(rpc(&mut s, &mut io, "resources/read", json!({ "uri": "file:///etc/passwd" }))["error"].is_object());
    let p = rpc(&mut s, &mut io, "prompts/get", json!({ "name": "why_is_my_pc_slow", "arguments": { "symptom": "fans loud" } }));
    let text = p["result"]["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("fans loud") && text.contains("system_summary") && text.contains("do not end any program"));
    for n in ["battery_check", "security_review"] {
        assert!(rpc(&mut s, &mut io, "prompts/get", json!({ "name": n }))["result"]["messages"].is_array());
    }
    assert!(rpc(&mut s, &mut io, "prompts/get", json!({ "name": "nope" }))["error"].is_object());
    // Every tool a prompt names exists.
    for t in ["system_summary", "list_top_processes", "usage_trends", "startup_apps", "services_summary", "recent_health_findings"] {
        assert!(tools::exists(t, false), "{t}");
    }
}

#[test]
fn bad_arguments_are_errors_not_panics() {
    let mut io = Script::default();
    let mut s = server(false);
    let r = rpc(&mut s, &mut io, "tools/call", json!({ "arguments": {} }));
    assert_eq!(r["error"]["code"], -32602);
    let r = rpc(&mut s, &mut io, "tools/call", json!({ "name": "system_summary", "arguments": [1] }));
    assert_eq!(r["error"]["code"], -32602);
    for args in [json!({ "pid": -1 }), json!({ "pid": 1.5 }), json!({ "pid": "x" }), json!({ "pid": 99999999999u64 })] {
        assert!(payload(&call(&mut s, &mut io, "get_process", args)).0);
    }
    assert!(payload(&call(&mut s, &mut io, "process_tree", json!({ "root_pid": "x" }))).0);
    assert!(payload(&call(&mut s, &mut io, "services_summary", json!({ "query": 5 }))).0);
}

#[test]
fn output_is_capped() {
    let s = server(false);
    let big = json!({ "x": "a".repeat(tools::MAX_TEXT * 2) });
    let r = s.tool_result(&big, false);
    assert!(r["content"][0]["text"].as_str().unwrap().chars().count() < tools::MAX_TEXT + 50);
}

// ---------------------------------------------------------------------------------------------
// Process snapshot (v0.11.0)
// ---------------------------------------------------------------------------------------------

fn snap() -> crate::snapshot::Snapshot {
    crate::snapshot::build(&fake(), &Redactor::new("dana", "DANA-PC"), 3)
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

fn schema_keys(schema: &Value) -> Vec<String> {
    let mut k: Vec<String> = schema["properties"].as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

#[test]
fn snapshot_matches_the_published_schema_shape() {
    let schema: Value = serde_json::from_str(include_str!("../../docs/snapshot.schema.json")).unwrap();
    let v = serde_json::to_value(snap()).unwrap();
    assert_eq!(schema["properties"]["schema_version"]["const"], crate::snapshot::SCHEMA_VERSION);
    assert_eq!(v["schema_version"], 2);
    // Every object has exactly the documented fields (the schema says additionalProperties: false).
    assert_eq!(keys(&v), schema_keys(&schema));
    assert_eq!(schema["required"].as_array().unwrap().len(), schema_keys(&schema).len());
    assert_eq!(keys(&v["host"]), schema_keys(&schema["properties"]["host"]));
    assert_eq!(keys(&v["flag_rules"]), schema_keys(&schema["properties"]["flag_rules"]));
    assert_eq!(keys(&v["summary"]), schema_keys(&schema["properties"]["summary"]));
    let item = &schema["properties"]["summary"]["properties"];
    assert_eq!(keys(&v["summary"]["top_cpu"][0]), schema_keys(&item["top_cpu"]["items"]));
    assert_eq!(keys(&v["summary"]["top_memory"][0]), schema_keys(&item["top_memory"]["items"]));
    assert_eq!(keys(&v["processes"][0]), schema_keys(&schema["properties"]["processes"]["items"]));
    // Schema version 2 additions.
    let sig_keys = schema_keys(&schema["$defs"]["signature"]);
    assert_eq!(keys(&v["processes"][0]["signature"]), sig_keys);
    assert_eq!(keys(&v["network_endpoints"][0]), schema_keys(&schema["properties"]["network_endpoints"]["items"]));
    assert_eq!(keys(&v["startup_entries"][0]), schema_keys(&schema["properties"]["startup_entries"]["items"]));
    assert_eq!(keys(&v["startup_entries"][0]["signature"]), sig_keys);
    assert!(v["network_note"].is_null());
    // Values: the fake PC has 8 processes, parents and paths come from the meta list.
    assert_eq!(v["summary"]["process_count"], 8);
    assert_eq!(v["summary"]["top_cpu"].as_array().unwrap().len(), 3);
    assert_eq!(v["host"]["cpu_logical_cores"], 8);
    assert_eq!(v["host"]["memory_total_mb"], 16384.0);
    assert!(v["timestamp"].as_str().unwrap().ends_with('Z') && v["timestamp"].as_str().unwrap().contains('T'));
    let procs = v["processes"].as_array().unwrap();
    assert!(procs.windows(2).all(|w| w[0]["pid"].as_u64() < w[1]["pid"].as_u64()), "sorted by pid");
    let chrome = procs.iter().find(|p| p["pid"] == 201).unwrap();
    assert_eq!(chrome["parent_pid"], 200);
    assert_eq!(chrome["memory_mb"], 700.0);
    assert!(chrome["start_time"].as_str().unwrap().starts_with("2027-") || chrome["start_time"].as_str().unwrap().starts_with("2026-"));
    let sys = procs.iter().find(|p| p["pid"] == 4).unwrap();
    assert!(sys["exe_path"].is_null() && sys["parent_pid"].is_null() && sys["status"] == "unknown");
}

#[test]
fn snapshot_is_redacted_everywhere() {
    let s = snap();
    let json = s.to_json_pretty().to_ascii_lowercase();
    let md = s.to_markdown().to_ascii_lowercase();
    for (what, text) in [("json", &json), ("markdown", &md)] {
        assert!(!text.contains("dana"), "{what} leaked the user or PC name");
    }
    assert!(s.to_json_compact().contains(r"C:\\Users\\<user>\\AppData\\Local\\Tools\\<user>-tool.exe"));
    assert!(s.to_markdown().contains("<user>-tool.exe"));
    // Nothing that looks like a command line is ever collected.
    assert!(!json.contains("\"command_line\"") && !json.contains("\"cmdline\"") && !json.contains("\"environment\""));
}

#[test]
fn snapshot_flags_follow_the_simple_rules() {
    let s = snap();
    let flags = |pid: u32| s.processes.iter().find(|p| p.pid == pid).unwrap().flags.clone();
    assert_eq!(flags(100), ["high_cpu"]); // 40% of the CPU
    assert_eq!(flags(600), ["running_from_temp"]); // C:\Windows\Temp
    assert!(flags(200).is_empty(), "1.5 GB of 16 GB is neither 2 GB nor 10%");
    assert!(flags(300).is_empty());
    assert_eq!(s.summary.flagged_count, 2);
    use crate::snapshot::flags_for;
    assert_eq!(flags_for(9, 0.0, 3 << 30, 64 << 30, None), ["high_memory"]);
    assert_eq!(flags_for(9, 0.0, 2 << 30, 8 << 30, Some(r"C:\Users\a\AppData\Local\Temp\x.exe")), ["high_memory", "running_from_temp"]);
    assert_eq!(flags_for(9, 0.0, 100 << 20, 8 << 30, Some(r"C:\Tools\temperature.exe")), Vec::<String>::new());
    assert!(flags_for(0, 99.0, 0, 0, None).is_empty(), "the idle process is not flagged");
}

#[test]
fn markdown_report_has_the_five_parts() {
    let md = snap().to_markdown();
    for h in ["## Summary", "## Top 3 by CPU", "## Top 3 by memory", "## Flagged processes", "## All processes (8)", "## Notes"] {
        assert!(md.contains(h), "{h}\n{md}");
    }
    assert!(md.contains("| 100 | 300 |") && md.contains("high_cpu"));
    assert!(!md.contains("\n\n\n\n"));
}

#[test]
fn snapshot_fit_keeps_flagged_and_top_processes() {
    let mut s = snap();
    let first = s.processes[0].clone();
    for i in 0..400 {
        let mut p = first.clone();
        p.pid = 1000 + i;
        p.name = format!("filler{i}.exe");
        p.cpu_percent = 0.0;
        p.memory_mb = 1.0;
        s.processes.push(p);
    }
    s.summary.process_count = s.processes.len();
    let before = s.processes.len();
    let fitted = s.fit(8_000, |x| x.to_json_compact().chars().count());
    assert!(fitted.to_json_compact().chars().count() <= 8_000 + 200);
    assert_eq!(fitted.summary.process_count, before, "the real total is kept");
    assert_eq!(fitted.summary.processes_omitted, before - fitted.processes.len());
    assert!(fitted.processes.iter().any(|p| p.pid == 100) && fitted.processes.iter().any(|p| p.pid == 600), "flagged processes stay");
    assert!(fitted.notes.last().unwrap().contains("left out"));
}

#[test]
fn snapshot_files_are_named_by_time_and_never_overwritten() {
    use crate::snapshot::{write_files, Format};
    let dir = std::env::temp_dir().join(format!("pm-snap-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = snap();
    let a = write_files(&s, &dir, Format::Both).unwrap();
    let b = write_files(&s, &dir, Format::Both).unwrap();
    let (aj, bj) = (a.json.unwrap(), b.json.unwrap());
    assert_ne!(aj, bj, "the second file in the same second gets a suffix");
    assert!(
        aj.file_name().unwrap().to_string_lossy().starts_with("snapshot-2027")
            || aj.file_name().unwrap().to_string_lossy().starts_with("snapshot-2026")
    );
    assert!(aj.extension().unwrap() == "json" && a.md.as_ref().unwrap().extension().unwrap() == "md");
    let only = write_files(&s, &dir, Format::Md).unwrap();
    assert!(only.json.is_none() && only.md.is_some());
    serde_json::from_str::<Value>(&std::fs::read_to_string(aj).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snapshot_tool_and_resource_are_read_only_and_redacted() {
    let mut io = Script::default();
    let mut s = server(false); // no --allow-actions
    assert!(tools::exists("snapshot_processes", false));
    let (err, v) = payload(&call(&mut s, &mut io, "snapshot_processes", json!({ "top_n": 2 })));
    assert!(!err);
    assert_eq!(v["summary"]["top_n"], 2);
    assert_eq!(v["processes"].as_array().unwrap().len(), 8);
    // Markdown comes back as plain text, not as a JSON string.
    let r = call(&mut s, &mut io, "snapshot_processes", json!({ "format": "md" }));
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("# Process snapshot") && !text.to_ascii_lowercase().contains("dana"), "{text}");
    let bad = call(&mut s, &mut io, "snapshot_processes", json!({ "format": "xml" }));
    assert_eq!(bad["result"]["isError"], true);
    // The resource, under its name and the older spellings.
    for u in ["procwell://snapshot/latest", "process-manager://snapshot/latest", "processmanager://snapshot/latest"] {
        let r = rpc(&mut s, &mut io, "resources/read", json!({ "uri": u }));
        let text = r["result"]["contents"][0]["text"].as_str().unwrap_or_else(|| panic!("{u}: {r}"));
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["schema_version"], 2);
        assert!(!text.to_ascii_lowercase().contains("dana"));
    }
}
#[test]
fn v012_read_tools_work_and_are_redacted() {
    let mut s = server(false);
    let mut io = Script::default();
    for (name, args) in [
        ("process_modules", json!({ "pid": 200 })),
        ("find_dll", json!({ "query": "ntdll.dll" })),
        ("process_signatures", json!({})),
        ("network_endpoints", json!({})),
        ("startup_entries", json!({})),
    ] {
        let (err, v) = payload(&call(&mut s, &mut io, name, args));
        assert!(!err, "{name}: {v}");
        let text = v.to_string().to_ascii_lowercase();
        assert!(!text.contains("dana"), "{name} leaked the user name: {text}");
        assert!(!text.contains("command_line") && !text.contains("cmdline"), "{name} returned a command line");
    }
    let (_, v) = payload(&call(&mut s, &mut io, "process_modules", json!({ "pid": 200 })));
    assert_eq!(v["pid"], 200);
    assert!(!v["modules"].as_array().unwrap().is_empty());
    assert!(v["signature"]["status"].is_string());
    let (err, _) = payload(&call(&mut s, &mut io, "process_modules", json!({ "pid": 99999 })));
    assert!(err);
    let (err, _) = payload(&call(&mut s, &mut io, "find_dll", json!({ "query": "x" })));
    assert!(err, "too short a query is refused");
    let (_, v) = payload(&call(&mut s, &mut io, "network_endpoints", json!({})));
    let text = v.to_string();
    assert!(!text.contains("192.168.1.24") && !text.contains("142.250"), "network addresses must be redacted: {text}");
    let (_, v) = payload(&call(&mut s, &mut io, "network_endpoints", json!({ "protocol": "udp" })));
    assert!(v["endpoints"].as_array().unwrap().iter().all(|e| e["protocol"].as_str().unwrap().starts_with("UDP")));
    let (_, v) = payload(&call(&mut s, &mut io, "network_endpoints", json!({ "pid": 14212 })));
    assert!(v["endpoints"].as_array().unwrap().iter().all(|e| e["pid"] == 14212));
    let (_, v) = payload(&call(&mut s, &mut io, "startup_entries", json!({ "only_unsigned": true })));
    assert!(v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["signature"]["status"] == "unsigned" || e["signature"]["status"] == "invalid"));
    for t in ["suspend_process", "resume_process", "end_process_tree"] {
        assert!(!tools::exists(t, false) && tools::exists(t, true), "{t}");
    }
}

#[test]
fn v012_process_actions_need_confirmation_and_report_denials() {
    let (mut s, log) = watched(true);
    let mut io = Script::default();
    let (err, v) = payload(&call(&mut s, &mut io, "suspend_process", json!({ "pid": 500, "name": "notepad.exe" })));
    assert!(!err, "{v}");
    assert_eq!(v["status"], "confirmation_required");
    assert!(log.borrow().suspended.is_empty());
    let token = v["confirm_token"].as_str().unwrap().to_owned();
    // A suspend token cannot confirm a resume or an end.
    let (err, _) = payload(&call(&mut s, &mut io, "resume_process", json!({ "pid": 500, "name": "notepad.exe", "confirm_token": token })));
    assert!(err);
    let (err, v) = payload(&call(&mut s, &mut io, "suspend_process", json!({ "pid": 500, "name": "notepad.exe", "confirm_token": token })));
    assert!(!err, "{v}");
    assert_eq!(log.borrow().suspended, vec![(500, "notepad.exe".to_owned(), Some(5000))]);
    // Access denied is reported plainly.
    let (_, v) = payload(&call(&mut s, &mut io, "resume_process", json!({ "pid": 500, "name": "notepad.exe" })));
    let token = v["confirm_token"].as_str().unwrap().to_owned();
    let (err, v) = payload(&call(&mut s, &mut io, "resume_process", json!({ "pid": 500, "name": "notepad.exe", "confirm_token": token })));
    assert!(err);
    assert!(v.to_string().contains("access denied (needs admin)"), "{v}");
    // Protected programs are refused before any confirmation.
    let (err, _) = payload(&call(&mut s, &mut io, "suspend_process", json!({ "pid": 400, "name": "svchost.exe" })));
    assert!(err);
    // The tree preview lists the children.
    let (err, v) = payload(&call(&mut s, &mut io, "end_process_tree", json!({ "pid": 200, "name": "chrome.exe" })));
    assert!(!err, "{v}");
    assert_eq!(v["children"][0]["pid"], 201);
    let token = v["confirm_token"].as_str().unwrap().to_owned();
    let (err, v) = payload(&call(&mut s, &mut io, "end_process_tree", json!({ "pid": 200, "name": "chrome.exe", "confirm_token": token })));
    assert!(!err, "{v}");
    assert_eq!(log.borrow().terminated, vec![(201, "chrome.exe".to_owned(), Some(2010)), (200, "chrome.exe".to_owned(), Some(2000))]);
}

#[test]
fn snapshot_v2_has_signatures_endpoints_and_startup_entries_redacted() {
    let snap = snap();
    let md = snap.to_markdown();
    let js = snap.to_json_pretty();
    for t in [&md, &js] {
        let low = t.to_ascii_lowercase();
        assert!(!low.contains("dana"), "{t}");
        assert!(!t.contains("192.168.1.24") && !t.contains("142.250.72.14"), "addresses must be redacted: {t}");
        assert!(!low.contains("command line:"));
    }
    assert!(md.contains("## Network endpoints") && md.contains("## Startup entries") && md.contains("## Unsigned or invalid signatures"));
    assert!(!snap.network_endpoints.is_empty() && !snap.startup_entries.is_empty());
    assert!(snap.processes.iter().all(|p| !p.signature.status.is_empty()));
}

fn disk_dir(name: &str, path: &str, kids: Vec<crate::diskuse::Node>) -> crate::diskuse::Node {
    crate::diskuse::Node { name: name.into(), path: path.into(), is_dir: true, children: kids, ..Default::default() }
}

fn exported_text(v: &Value) -> String {
    let mut v = v.clone();
    crate::mcp::redact_value(&Redactor::new("dana", "DANA-PC"), &mut v);
    v.to_string()
}

#[test]
fn mcp_disk_usage_redacts_profile_names_at_drive_root() {
    let tree = disk_dir(
        "C:\\",
        r"C:\",
        vec![disk_dir(
            "Users",
            r"C:\Users",
            vec![
                disk_dir("Alex O'Connor", r"C:\Users\Alex O'Connor", vec![]),
                disk_dir("dana", r"C:\Users\dana", vec![]),
                disk_dir("Public", r"C:\Users\Public", vec![]),
                disk_dir("Default User", r"C:\Users\Default User", vec![]),
            ],
        )],
    );
    let v =
        super::sysx_tools::export_disk_usage_for_test(&tree, 3, 20, &[r"C:\Users\dana", r"C:\Users\Alex O'Connor"], Some(r"C:\Users\dana"));
    let text = exported_text(&v);
    assert!(!text.contains("Alex") && !text.contains("Connor") && !text.to_ascii_lowercase().contains("dana"), "{text}");
    assert!(text.contains("<profile-1>") && text.contains("<current profile>"), "{text}");
    assert!(text.contains("Public") && text.contains("Default User"), "{text}");
}

#[test]
fn mcp_disk_usage_redacts_profile_names_under_users() {
    let tree = disk_dir(
        "Users",
        r"C:\Users",
        vec![
            disk_dir("Alex O'Connor", r"C:\Users\Alex O'Connor", vec![]),
            disk_dir("Pat `Admin`", r"C:\Users\Pat `Admin`", vec![]),
            disk_dir("Public", r"C:\Users\Public", vec![]),
            disk_dir("All Users", r"C:\Users\All Users", vec![]),
        ],
    );
    let v = super::sysx_tools::export_disk_usage_for_test(
        &tree,
        2,
        20,
        &[r"C:\Users\Alex O'Connor", r"C:\Users\Pat `Admin`"],
        Some(r"C:\Users\dana"),
    );
    let text = exported_text(&v);
    assert!(!text.contains("Alex") && !text.contains("Connor") && !text.contains("Pat"), "{text}");
    assert!(text.contains("<profile-1>") && text.contains("<profile-2>"), "{text}");
    assert!(text.contains("Public") && text.contains("All Users"), "{text}");
}

#[test]
fn mcp_disk_usage_redacts_nested_profile_paths() {
    let tree = disk_dir(
        "Documents",
        r"C:\Users\Alex O'Connor\Documents",
        vec![disk_dir("Projects", r"C:\Users\Alex O'Connor\Documents\Projects", vec![])],
    );
    let v = super::sysx_tools::export_disk_usage_for_test(&tree, 2, 20, &[r"C:\Users\Alex O'Connor"], Some(r"C:\Users\Alex O'Connor"));
    let text = exported_text(&v);
    assert!(!text.contains("Alex") && !text.contains("Connor"), "{text}");
    assert!(text.contains(r"C:\\Users\\<current profile>\\Documents"), "{text}");
    assert!(text.contains("Projects"), "{text}");
}

#[test]
fn mcp_disk_usage_nested_markers_survive_catalog_named_documents_and_settings() {
    // Real export path: catalog includes "Documents and Settings" as a profile name (as when a
    // tree under Users lists that folder). Markers stay; Alex Morgan is redacted.
    let tree = disk_dir(
        "Backup",
        r"D:\Backup",
        vec![disk_dir(
            "Users",
            r"D:\Backup\Users",
            vec![disk_dir(
                "Documents and Settings",
                r"D:\Backup\Users\Documents and Settings",
                vec![disk_dir("Alex Morgan", r"D:\Backup\Users\Documents and Settings\Alex Morgan", vec![])],
            )],
        )],
    );
    let v = super::sysx_tools::export_disk_usage_for_test(&tree, 4, 20, &[r"D:\Backup\Users\Documents and Settings"], None);
    let text = exported_text(&v);
    assert!(text.contains("Documents and Settings"), "marker must stay: {text}");
    assert!(!text.contains("Alex") && !text.contains("Morgan"), "name must redact: {text}");
    assert!(
        text.contains(r"D:\\Backup\\Users\\Documents and Settings\\<profile") || text.contains(r"Documents and Settings\\<profile"),
        "{text}"
    );
}

#[test]
fn mcp_disk_usage_tool_redacts_a_users_folder_scan() {
    // Under TOOLBOX_DEMO the live tool returns the sample tree only; redaction of real Users
    // trees is covered by export_disk_usage_for_test cases above. Skip the FS scan here in demo.
    if std::env::var_os("TOOLBOX_DEMO").is_some() {
        return;
    }
    let base = std::env::temp_dir().join(format!("procwell-mcp-disk-{}", std::process::id()));
    let users = base.join("Users");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(users.join("Alex O'Connor")).unwrap();
    std::fs::create_dir_all(users.join("Public")).unwrap();
    std::fs::write(users.join("Alex O'Connor").join("note.txt"), b"x").unwrap();
    let mut s = server(false);
    let mut io = Script::default();
    let (err, v) = payload(&call(&mut s, &mut io, "disk_usage", json!({ "path": users.to_string_lossy(), "depth": 1 })));
    let _ = std::fs::remove_dir_all(&base);
    assert!(!err, "{v}");
    let text = v.to_string();
    assert!(!text.contains("Alex") && !text.contains("Connor"), "{text}");
    assert!(text.contains("Public"), "{text}");
    assert!(text.contains("<profile-") || text.contains("<current profile>"), "{text}");
}

#[test]
fn mcp_disk_usage_demo_mode_never_scans_real_filesystem() {
    if std::env::var_os("TOOLBOX_DEMO").is_none() {
        return;
    }
    let marker = format!("SecretRealUser{}", std::process::id());
    let base = std::env::temp_dir().join(format!("procwell-mcp-demo-{}", std::process::id()));
    let users = base.join("Users");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(users.join(&marker)).unwrap();
    std::fs::write(users.join(&marker).join("note.txt"), b"secret").unwrap();
    let mut s = server(false);
    let mut io = Script::default();
    let (err, v) = payload(&call(&mut s, &mut io, "disk_usage", json!({ "path": users.to_string_lossy(), "depth": 2 })));
    let _ = std::fs::remove_dir_all(&base);
    assert!(!err, "{v}");
    let text = v.to_string();
    assert!(!text.contains(&marker), "demo mode must not scan the real tree: {text}");
    assert!(text.contains("Videos") || text.contains("demo") || text.contains("<user>") || text.contains("C:\\\\Users"), "{text}");
}

#[test]
fn snapshot_fit_also_shortens_endpoints_and_stays_valid_json() {
    let mut s = snap();
    let one = s.network_endpoints[0].clone();
    for i in 0..3000 {
        let mut e = one.clone();
        e.local_port = (i % 60000) as u16;
        s.network_endpoints.push(e);
    }
    let fitted = s.fit(60_000, |x| x.to_json_compact().chars().count());
    let text = fitted.to_json_compact();
    assert!(text.chars().count() <= 60_000, "{}", text.chars().count());
    let v: Value = serde_json::from_str(&text).expect("valid JSON");
    assert_eq!(v["schema_version"], 2);
    assert!(fitted.network_endpoints.len() < 3000);
    assert!(fitted.notes.iter().any(|n| n.contains("network endpoints were left out")));
}
