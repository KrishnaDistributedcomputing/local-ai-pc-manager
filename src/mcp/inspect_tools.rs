//! Read-only MCP tools added in v0.12.0: process details with modules and signature, "which
//! process has this DLL or file loaded", process signatures, network endpoints and startup
//! entries. Every string is redacted by the server before it leaves. Command lines are never
//! included. Fields Windows would not give without administrator rights say
//! "access denied (needs admin)".

#![forbid(unsafe_code)]

use std::collections::HashMap;

use serde_json::{json, Value};

use super::host::Host;
use super::tools::{bool_arg, enum_arg, int_arg, opt_pid, text_arg};
use crate::inspect::{Detail, Sig, SigInfo};
use crate::netconn::{self, ProtoFilter};

pub fn sig_json(s: &SigInfo) -> Value {
    let status = match s.status {
        Sig::NotChecked => "not_checked",
        Sig::Signed => "signed",
        Sig::SignedCatalog => "signed_catalog",
        Sig::Unsigned => "unsigned",
        Sig::Invalid => "invalid",
        Sig::Unavailable => "unavailable",
    };
    json!({ "status": status, "label": s.status.label(), "signer": s.signer })
}

fn detail_json(d: &Detail, max_modules: usize) -> Value {
    let mods: Vec<Value> = d.modules.iter().take(max_modules).map(|m| json!({ "name": m.name, "path": m.path })).collect();
    json!({
        "pid": d.pid,
        "name": d.name,
        "image_path": d.path,
        "image_path_note": d.path_note,
        "started_local_time": d.started,
        "threads": d.threads,
        "handles": d.handles,
        "handles_note": if d.handles.is_none() && !d.gone { json!(crate::inspect::ACCESS_DENIED) } else { Value::Null },
        "integrity_level": d.integrity,
        "integrity_note": d.integrity_note,
        "signature": sig_json(&d.signature),
        "modules_total": d.modules.len(),
        "modules": mods,
        "modules_note": d.modules_note,
        "ended": d.gone,
    })
}

pub fn process_modules(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let pid = opt_pid(a, "pid")?.ok_or("pid is required")?;
    let max_modules = int_arg(a, "limit", 200, 1, 1000)? as usize;
    let s = h.stats();
    let Some(row) = s.rows.iter().find(|r| r.pid == pid) else {
        return Err(format!("no program with PID {pid} is running"));
    };
    Ok(detail_json(&h.proc_detail(pid, &row.name), max_modules))
}

pub fn find_dll(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let q = text_arg(a, "query")?
        .filter(|q| !q.trim().is_empty())
        .ok_or("query is required: part of a DLL or file name, for example version.dll")?;
    if q.trim().chars().count() < 2 {
        return Err("query must be at least 2 characters".to_owned());
    }
    let limit = int_arg(a, "limit", 50, 1, 200)? as usize;
    let s = h.stats();
    let pids: Vec<u32> = s.rows.iter().map(|r| r.pid).collect();
    let names: HashMap<u32, &str> = s.rows.iter().map(|r| (r.pid, r.name.as_str())).collect();
    let (hits, unreadable) = h.find_module(q.trim(), &pids);
    let list: Vec<Value> =
        hits.iter().take(limit).map(|(pid, paths)| json!({ "pid": pid, "name": names.get(pid), "modules": paths })).collect();
    Ok(json!({
        "query": q.trim(),
        "matches": list,
        "matches_total": hits.len(),
        "processes_not_readable": unreadable,
        "note": "Some protected or elevated processes can only be read with administrator rights; they are counted in processes_not_readable."
    }))
}

pub fn process_signatures(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let only_unsigned = bool_arg(a, "only_unsigned", false)?;
    let query = text_arg(a, "query")?.unwrap_or_default().to_ascii_lowercase();
    let limit = int_arg(a, "limit", 100, 1, 500)? as usize;
    let s = h.stats();
    let meta = h.proc_meta();
    let paths: HashMap<u32, String> = meta.iter().filter_map(|m| m.exe.clone().map(|e| (m.pid, e))).collect();
    let list: Vec<String> = paths.values().cloned().collect();
    let sigs = h.signatures(&list);
    let mut rows = Vec::new();
    let mut unsigned = 0;
    for r in &s.rows {
        let info = paths.get(&r.pid).and_then(|p| sigs.get(p)).cloned().unwrap_or(SigInfo { status: Sig::Unavailable, signer: None });
        if info.status.is_warning() {
            unsigned += 1;
        }
        if only_unsigned && !info.status.is_warning() {
            continue;
        }
        if !query.is_empty() && !r.name.to_ascii_lowercase().contains(&query) {
            continue;
        }
        rows.push(json!({ "pid": r.pid, "name": r.name, "program_path": paths.get(&r.pid), "signature": sig_json(&info) }));
    }
    let total = rows.len();
    rows.truncate(limit);
    Ok(json!({ "processes": rows, "returned": rows.len(), "matching": total, "unsigned_or_invalid_total": unsigned }))
}

pub fn network_endpoints(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let proto = enum_arg(a, "protocol", &["all", "tcp", "udp", "listening"], "all")?;
    let pf = match proto {
        "tcp" => ProtoFilter::Tcp,
        "udp" => ProtoFilter::Udp,
        "listening" => ProtoFilter::Listening,
        _ => ProtoFilter::All,
    };
    let query = text_arg(a, "query")?.unwrap_or_default();
    let pid = opt_pid(a, "pid")?;
    let limit = int_arg(a, "limit", 100, 1, 500)? as usize;
    let all = h.endpoints()?;
    let rows: Vec<Value> = netconn::filter(&all, pf, &query)
        .into_iter()
        .filter(|e| pid.is_none_or(|p| e.pid == p))
        .map(|e| {
            json!({
                "protocol": e.proto.label(),
                "local_address": e.local_addr,
                "local_port": e.local_port,
                "remote_address": if e.remote().is_empty() { Value::Null } else { json!(e.remote_addr) },
                "remote_port": if e.remote().is_empty() { None } else { e.remote_port },
                "state": e.state,
                "pid": e.pid,
                "process": e.process,
            })
        })
        .collect();
    let total = rows.len();
    let rows: Vec<Value> = rows.into_iter().take(limit).collect();
    Ok(json!({ "endpoints": rows, "returned": rows.len(), "matching": total, "total": all.len() }))
}

pub fn autoruns(h: &dyn Host, a: &Value) -> Result<Value, String> {
    let query = text_arg(a, "query")?.unwrap_or_default();
    let only_unsigned = bool_arg(a, "only_unsigned", false)?;
    let limit = int_arg(a, "limit", 100, 1, 500)? as usize;
    let all = h.autoruns();
    let rows: Vec<Value> = all
        .iter()
        .filter(|e| crate::autoruns::matches(e, &query))
        .filter(|e| !only_unsigned || e.signature.status.is_warning())
        .map(|e| {
            json!({
                "kind": e.kind.label(),
                "location": e.location,
                "name": e.name,
                "program": e.program.as_str(),
                "enabled": e.enabled,
                "signature": sig_json(&e.signature),
            })
        })
        .collect();
    let total = rows.len();
    let rows: Vec<Value> = rows.into_iter().take(limit).collect();
    Ok(json!({
        "entries": rows,
        "returned": rows.len(),
        "matching": total,
        "total": all.len(),
        "unsigned_or_invalid_total": crate::autoruns::unsigned_count(&all),
        "note": "Read-only. Program paths are listed without their arguments."
    }))
}
