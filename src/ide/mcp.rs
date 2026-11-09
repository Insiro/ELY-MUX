//! JSON-RPC 2.0 over the socket, MCP's methods: what a connection answers itself and what goes to the main thread.

use std::path::PathBuf;

use ely_gpui_component::git::Stretch;
use serde_json::{Value, json};

use super::tools;

pub const VERSION: &str = "2024-11-05";
pub const PARSE: i64 = -32700;
pub const INVALID: i64 = -32600;
pub const NO_METHOD: i64 = -32601;
pub const BAD_PARAMS: i64 = -32602;
/// A tool's own failure, as claudecode.nvim answers it.
pub const FAILED: i64 = -32000;

/// What the main thread does for a call.
#[derive(Debug)]
pub enum Work {
    OpenFile {
        path: PathBuf,
        front: bool,
        /// Its lines, for the answer when it does not come to the front.
        lines: Option<usize>,
    },
    OpenDiff(Proposal),
    CloseTab(String),
    CloseAllDiffs,
    OpenEditors,
}

/// A change Claude proposes, its diff made off the main thread.
#[derive(Debug)]
pub struct Proposal {
    pub path: PathBuf,
    pub contents: String,
    pub tab: String,
    pub stretches: Vec<Stretch>,
}

/// How a connection answers a message.
pub enum Reply {
    /// A notification, or a response from the client.
    None,
    Now(Value),
    Later(Value, Work),
}

pub fn success(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

pub fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// A tool's text result.
pub fn text(text: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": text.into()}]})
}

/// One message; `folders` gives the workspace folders as the main thread last saw them.
pub fn handle(message: &Value, folders: impl FnOnce() -> Vec<String>) -> Reply {
    if message.is_array() {
        return Reply::Now(failure(Value::Null, INVALID, "Batches are not supported"));
    }
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        if message.get("id").is_some()
            && message.get("error").is_none()
            && message.get("result").is_none()
        {
            return Reply::Now(failure(Value::Null, INVALID, "Invalid Request"));
        }
        return Reply::None;
    };
    let Some(id) = message.get("id").cloned() else {
        match method {
            "ide_connected" => {
                let pid = message.pointer("/params/pid").and_then(Value::as_u64);
                log::info!("ide: Claude Code connected, pid {pid:?}");
            }
            _ => log::debug!("ide: notification {method} passes by"),
        }
        return Reply::None;
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": VERSION,
            "capabilities": {
                "logging": {},
                "prompts": {"listChanged": true},
                "tools": {"listChanged": true},
            },
            "serverInfo": {"name": "ely-mux", "version": env!("CARGO_PKG_VERSION")},
        })),
        "ping" => Ok(json!({})),
        "prompts/list" => Ok(json!({"prompts": []})),
        "resources/list" => Ok(json!({"resources": []})),
        "tools/list" => Ok(json!({"tools": tools::list()})),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            log::info!("ide: tool {name} called");
            match tools::call(name, &arguments, folders) {
                Ok(tools::Done::Now(result)) => Ok(result),
                Ok(tools::Done::Later(work)) => return Reply::Later(id, work),
                Err((code, message)) => {
                    log::warn!("ide: tool {name} failed: {message}");
                    return Reply::Now(failure(id, code, &message));
                }
            }
        }
        other => {
            log::debug!("ide: method {other} is not known");
            Err(())
        }
    };
    Reply::Now(match result {
        Ok(result) => success(id, result),
        Err(()) => failure(id, NO_METHOD, &format!("Method not found: {method}")),
    })
}
