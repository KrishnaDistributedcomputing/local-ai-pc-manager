//! Model Context Protocol server (`--mcp`): lets an AI tool such as VS Code Copilot, Claude Desktop or
//! Cursor ask Procwell about this PC over standard input and output.
//!
//! * Read tools are always on. The two action tools (end a program, open a Settings page) exist
//!   only when the server was started with `--allow-actions`, take no input the app's own allow-list
//!   does not accept, ask the person to confirm every time and are written to `mcp-actions.log`.
//! * No shell, no network, no elevation. Everything sent back passes through the app's Redactor
//!   (user and PC names, profile folders, e-mail, IP and MAC addresses).
//! * Hand-written JSON-RPC 2.0 over stdio: no new dependencies (serde_json only).

#![forbid(unsafe_code)]
mod actions;
mod content;
pub mod host;
mod inspect_tools;
mod io;
mod sysx_tools;
mod tools;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;

use serde_json::{json, Value};

use crate::agents::Redactor;
use host::{Host, RealHost};
use io::{Incoming, Io, StdIo};

/// The newest protocol revision this server speaks; older ones it also accepts are listed below.
pub const LATEST: &str = "2025-06-18";
const SUPPORTED: [&str; 3] = [LATEST, "2025-03-26", "2024-11-05"];

pub const SERVER_NAME: &str = "procwell";
pub const SERVER_TITLE: &str = "Procwell";

const INSTRUCTIONS: &str = "Procwell reads this Windows PC: processes (CPU, memory, disk), system, GPU and battery status, \
usage trends, startup apps, services, installed apps, security checks and the app's self-healing findings. \
Everything is redacted (user name, PC name, profile paths, e-mail, IP and MAC addresses). \
Start with system_summary, then dig in; snapshot_processes captures every process (JSON or Markdown) for analysis. Read tools never change anything. \
If end_process or open_settings_page are listed, they change the PC and need the person's confirmation: \
never confirm on their behalf, and show them exactly what will happen first.";

pub struct RpcError {
    pub code: i64,
    pub message: String,
}

pub fn rpc_err(code: i64, message: impl Into<String>) -> RpcError {
    RpcError { code, message: message.into() }
}

pub fn invalid_params(message: impl Into<String>) -> RpcError {
    rpc_err(-32602, message)
}

pub struct Server {
    pub host: Box<dyn Host>,
    pub red: Redactor,
    pub allow_actions: bool,
    /// The client said it can answer `elicitation/create`.
    pub elicit: bool,
    pub tokens: Vec<actions::Token>,
    pending: VecDeque<Value>,
    seq: u64,
    initialized: bool,
}

/// Entry point for `procwell.exe --mcp [--allow-actions]`. Returns the exit code.
pub fn run(args: &[String]) -> i32 {
    crate::cmd::harden_process();
    let allow = crate::startup::has_flag(args, "--allow-actions");
    let mut server = Server::new(Box::new(RealHost), Redactor::for_this_pc(), allow);
    let mut io = StdIo::new();
    eprintln!("Procwell {} MCP server (stdio){}", env!("CARGO_PKG_VERSION"), if allow { ", actions enabled" } else { ", read-only" });
    server.serve(&mut io);
    0
}

impl Server {
    pub fn new(host: Box<dyn Host>, red: Redactor, allow_actions: bool) -> Self {
        Self { host, red, allow_actions, elicit: false, tokens: Vec::new(), pending: VecDeque::new(), seq: 0, initialized: false }
    }

    pub fn serve(&mut self, io: &mut dyn Io) {
        loop {
            let msg = match self.pending.pop_front() {
                Some(m) => m,
                None => match io.recv() {
                    Incoming::Eof => return,
                    Incoming::Bad(why) => {
                        if !io.send(&error_response(&Value::Null, -32700, &why)) {
                            return;
                        }
                        continue;
                    }
                    Incoming::Msg(m) => m,
                },
            };
            if let Some(reply) = self.handle(io, msg) {
                if !io.send(&reply) {
                    return;
                }
            }
        }
    }

    /// The next id for a request this server sends to the client.
    pub fn next_request_id(&mut self) -> String {
        self.seq += 1;
        format!("pm-{}", self.seq)
    }

    /// Keeps a message that arrived while a tool was waiting for the client's answer.
    pub fn defer(&mut self, m: Value) {
        self.pending.push_back(m);
    }

    pub fn handle(&mut self, io: &mut dyn Io, msg: Value) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            return Some(error_response(&Value::Null, -32600, "Invalid Request (batches are not supported)"));
        };
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            // A response to a request this server sent that nobody is waiting for any more.
            return None;
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        let Some(id) = obj.get("id").cloned() else {
            self.notification(method);
            return None;
        };
        if !(id.is_string() || id.is_number()) {
            return Some(error_response(&Value::Null, -32600, "Invalid Request: id must be a string or a number"));
        }
        Some(match self.dispatch(io, method, &params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(e) => error_response(&id, e.code, &e.message),
        })
    }

    fn notification(&mut self, method: &str) {
        if method == "notifications/initialized" {
            self.initialized = true;
        }
    }

    fn dispatch(&mut self, io: &mut dyn Io, method: &str, params: &Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => Ok(self.initialize(params)),
            "ping" => Ok(json!({})),
            "logging/setLevel" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools::list(self.allow_actions) })),
            "tools/call" => self.tools_call(io, params),
            "resources/list" => Ok(json!({ "resources": content::resources() })),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).ok_or_else(|| invalid_params("missing uri"))?;
                let text = content::read_resource(self, uri).map_err(|e| rpc_err(-32002, e))?;
                Ok(json!({ "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }] }))
            }
            "prompts/list" => Ok(json!({ "prompts": content::prompts() })),
            "prompts/get" => {
                let name = params.get("name").and_then(Value::as_str).ok_or_else(|| invalid_params("missing prompt name"))?;
                content::get_prompt(name, params.get("arguments").unwrap_or(&Value::Null)).map_err(invalid_params)
            }
            _ => Err(rpc_err(-32601, format!("Method not found: {method}"))),
        }
    }

    fn initialize(&mut self, params: &Value) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(LATEST);
        let version = SUPPORTED.iter().find(|v| **v == asked).copied().unwrap_or(LATEST);
        self.elicit = version == LATEST && params.pointer("/capabilities/elicitation").is_some_and(Value::is_object);
        json!({
            "protocolVersion": version,
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "subscribe": false, "listChanged": false },
                "prompts": { "listChanged": false },
                "logging": {}
            },
            "serverInfo": { "name": SERVER_NAME, "title": SERVER_TITLE, "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS
        })
    }

    fn tools_call(&mut self, io: &mut dyn Io, params: &Value) -> Result<Value, RpcError> {
        let name = params.get("name").and_then(Value::as_str).ok_or_else(|| invalid_params("missing tool name"))?;
        let args = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(v) if v.is_object() => v.clone(),
            Some(_) => return Err(invalid_params("arguments must be an object")),
        };
        if !tools::exists(name, self.allow_actions) {
            return Err(invalid_params(format!("Unknown tool: {name}")));
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tools::call(self, io, name, &args)))
            .unwrap_or_else(|_| Err("the tool failed unexpectedly; nothing was changed".to_owned()));
        Ok(match outcome {
            Ok(v) => self.tool_result(&v, false),
            Err(e) => self.tool_result(&json!({ "error": e }), true),
        })
    }

    /// A tool result: the data as compact JSON text, with every string redacted first.
    pub fn tool_result(&self, v: &Value, is_error: bool) -> Value {
        let mut v = v.clone();
        redact_value(&self.red, &mut v);
        // A tool that returns plain text (the Markdown report) is sent as it is, not as a JSON string.
        let mut text = if let Value::String(s) = &v { s.clone() } else { v.to_string() };
        if text.chars().count() > tools::MAX_TEXT {
            text = text.chars().take(tools::MAX_TEXT).collect::<String>() + "…(output cut)";
        }
        json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
    }
}

pub fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Runs every string in the value (not the keys) through the Redactor.
pub fn redact_value(red: &Redactor, v: &mut Value) {
    match v {
        Value::String(s) => *s = red.apply(s),
        Value::Array(a) => a.iter_mut().for_each(|x| redact_value(red, x)),
        Value::Object(o) => o.values_mut().for_each(|x| redact_value(red, x)),
        _ => {}
    }
}
