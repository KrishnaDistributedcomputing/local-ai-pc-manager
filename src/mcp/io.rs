//! Newline-delimited JSON on stdin and stdout (the MCP "stdio" transport). Nothing but protocol
//! messages is ever written to stdout; diagnostics go to stderr.

#![forbid(unsafe_code)]
use std::io::{BufRead, BufReader, Read as _, Write as _};

use serde_json::Value;

/// A message longer than this is refused (it is skipped to the next line, not buffered).
pub const MAX_LINE: usize = 4 * 1024 * 1024;

pub enum Incoming {
    Msg(Value),
    /// A line that is not valid JSON or is too long: the text says why.
    Bad(String),
    Eof,
}

pub trait Io {
    fn recv(&mut self) -> Incoming;
    /// False when the other side is gone.
    fn send(&mut self, v: &Value) -> bool;
}

pub struct StdIo {
    input: BufReader<std::io::Stdin>,
}

impl StdIo {
    pub fn new() -> Self {
        Self { input: BufReader::new(std::io::stdin()) }
    }
}

impl Io for StdIo {
    fn recv(&mut self) -> Incoming {
        loop {
            let mut buf = Vec::new();
            let n = match (&mut self.input).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buf) {
                Ok(n) => n,
                Err(_) => return Incoming::Eof,
            };
            if n == 0 {
                return Incoming::Eof;
            }
            if buf.len() > MAX_LINE && !buf.ends_with(b"\n") {
                // Skip the rest of the line without keeping it.
                loop {
                    let mut skip = Vec::new();
                    match (&mut self.input).take(65_536).read_until(b'\n', &mut skip) {
                        Ok(0) | Err(_) => break,
                        Ok(_) if skip.ends_with(b"\n") => break,
                        Ok(_) => {}
                    }
                }
                return Incoming::Bad("message too long".to_owned());
            }
            let text = String::from_utf8_lossy(&buf);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            return match serde_json::from_str::<Value>(text) {
                Ok(v) => Incoming::Msg(v),
                Err(e) => Incoming::Bad(format!("parse error: {e}")),
            };
        }
    }

    fn send(&mut self, v: &Value) -> bool {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{v}").and_then(|()| out.flush()).is_ok()
    }
}
