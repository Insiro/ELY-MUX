//! The tools Claude Code calls, their schemas, and the answers that need no window.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::mcp::{BAD_PARAMS, FAILED, NO_METHOD, Proposal, Work, text};

/// The largest file a diff or a line count reads.
const MOST: u64 = 16 << 20;

/// A tool's answer now, or the main thread's work.
pub enum Done {
    Now(Value),
    Later(Work),
}

type Failed = (i64, String);

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
        "$schema": "http://json-schema.org/draft-07/schema#",
    })
}

fn tool(name: &str, description: &str, input: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": input})
}

/// What tools/list names; close_tab, which only Claude Code calls, stays out, as in claudecode.nvim.
pub fn list() -> Vec<Value> {
    let path = || json!({"filePath": {"type": "string", "description": "Path to the file"}});
    vec![
        tool(
            "openFile",
            "Open a file in the editor",
            schema(
                json!({
                    "filePath": {"type": "string", "description": "Path to the file to open"},
                    "preview": {"type": "boolean", "default": false},
                    "startText": {"type": "string"},
                    "endText": {"type": "string"},
                    "selectToEndOfLine": {"type": "boolean", "default": false},
                    "makeFrontmost": {"type": "boolean", "default": true},
                }),
                &["filePath"],
            ),
        ),
        tool(
            "openDiff",
            "Open a diff view comparing old file content with new file content",
            schema(
                json!({
                    "old_file_path": {"type": "string"},
                    "new_file_path": {"type": "string"},
                    "new_file_contents": {"type": "string"},
                    "tab_name": {"type": "string"},
                }),
                &[
                    "old_file_path",
                    "new_file_path",
                    "new_file_contents",
                    "tab_name",
                ],
            ),
        ),
        tool(
            "getCurrentSelection",
            "Get the current text selection in the editor",
            schema(json!({}), &[]),
        ),
        tool(
            "getLatestSelection",
            "Get the most recent text selection",
            schema(json!({}), &[]),
        ),
        tool(
            "getOpenEditors",
            "Get the documents open as tabs",
            schema(json!({}), &[]),
        ),
        tool(
            "getWorkspaceFolders",
            "Get the workspace folders the IDE holds",
            schema(json!({}), &[]),
        ),
        tool(
            "getDiagnostics",
            "Get language diagnostics",
            schema(json!({"uri": {"type": "string"}}), &[]),
        ),
        tool(
            "checkDocumentDirty",
            "Check whether a document has unsaved changes",
            schema(path(), &["filePath"]),
        ),
        tool(
            "saveDocument",
            "Save a document with unsaved changes",
            schema(path(), &["filePath"]),
        ),
        tool(
            "closeAllDiffTabs",
            "Close every diff this client opened",
            schema(json!({}), &[]),
        ),
    ]
}

fn string<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, Failed> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| (BAD_PARAMS, format!("Missing required parameter: {key}")))
}

fn absolute(arguments: &Value, key: &str) -> Result<PathBuf, Failed> {
    let path = PathBuf::from(string(arguments, key)?);
    if !path.is_absolute() {
        return Err((BAD_PARAMS, format!("{key} is not an absolute path")));
    }
    Ok(path)
}

fn json_text(value: Value) -> Value {
    text(value.to_string())
}

/// Runs `name` on the connection's thread, or prepares the main thread's part of it.
pub fn call(
    name: &str,
    arguments: &Value,
    folders: impl FnOnce() -> Vec<String>,
) -> Result<Done, Failed> {
    Ok(match name {
        "openFile" => {
            let path = absolute(arguments, "filePath")?;
            for ignored in ["startText", "endText", "selectToEndOfLine", "preview"] {
                if arguments.get(ignored).is_some() {
                    log::info!("ide: openFile's {ignored} passes by; documents have no selection");
                }
            }
            let front = arguments
                .get("makeFrontmost")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let lines = (!front)
                .then(|| read(&path).map(|text| text.lines().count()).ok())
                .flatten();
            Done::Later(Work::OpenFile { path, front, lines })
        }
        "openDiff" => {
            let old = absolute(arguments, "old_file_path")?;
            let path = absolute(arguments, "new_file_path")?;
            let contents = string(arguments, "new_file_contents")?.to_owned();
            let tab = string(arguments, "tab_name")?.to_owned();
            let before = match read(&old) {
                Ok(before) => before,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => {
                    return Err((FAILED, format!("Cannot read {}: {error}", old.display())));
                }
            };
            let stretches = ely_gpui_component::git::diff(&before, &contents, 3);
            Done::Later(Work::OpenDiff(Proposal {
                path,
                contents,
                tab,
                stretches,
            }))
        }
        "close_tab" => Done::Later(Work::CloseTab(string(arguments, "tab_name")?.to_owned())),
        "closeAllDiffTabs" => Done::Later(Work::CloseAllDiffs),
        "getOpenEditors" => Done::Later(Work::OpenEditors),
        "getWorkspaceFolders" => Done::Now(json_text(workspace(&folders()))),
        // A terminal's or a document's selection is no editor's.
        "getCurrentSelection" => Done::Now(json_text(
            json!({"success": false, "message": "No active editor found"}),
        )),
        "getLatestSelection" => Done::Now(json_text(
            json!({"success": false, "message": "No selection available"}),
        )),
        "getDiagnostics" => Done::Now(json_text(json!([]))),
        // Documents are read-only, so never dirty, and a save has nothing to write.
        "checkDocumentDirty" => {
            let path = string(arguments, "filePath")?;
            Done::Now(json_text(
                json!({"success": true, "filePath": path, "isDirty": false, "isUntitled": false}),
            ))
        }
        "saveDocument" => {
            let path = string(arguments, "filePath")?;
            Done::Now(json_text(json!({
                "success": true,
                "filePath": path,
                "saved": true,
                "message": "Document saved successfully",
            })))
        }
        other => return Err((NO_METHOD, format!("Tool not found: {other}"))),
    })
}

/// getWorkspaceFolders' answer.
pub fn workspace(folders: &[String]) -> Value {
    let folders: Vec<Value> = folders
        .iter()
        .map(|path| {
            let name = Path::new(path)
                .file_name()
                .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
            json!({"name": name, "uri": uri(Path::new(path)), "path": path})
        })
        .collect();
    let root = folders
        .first()
        .map_or(Value::Null, |first| first["path"].clone());
    json!({"success": true, "folders": folders, "rootPath": root})
}

/// A `file://` URI, each byte outside the unreserved set and `/` escaped.
pub fn uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// A text file, 16 MiB at most, lossy past UTF-8.
fn read(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MOST + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOST {
        return Err(std::io::Error::other("the file is past 16 MiB"));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
