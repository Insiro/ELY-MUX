use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use super::{
    deepest,
    diff::{Diffs, answer, tell},
    lock, mcp, server, tools,
};
use crate::projects::Home;

mod net;

pub(super) fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("elymux-ide-{name}-{}", std::process::id()));
    if folder.exists() {
        fs::remove_dir_all(&folder).expect("a stale test folder goes");
    }
    fs::create_dir_all(&folder).expect("test folder");
    folder
}

fn rpc(message: Value) -> Value {
    match mcp::handle(&message, || vec!["/work/app".into()]) {
        mcp::Reply::Now(response) => response,
        _ => panic!("an answer now for {message}"),
    }
}

#[test]
fn json_rpc_answers_initialize_tools_and_unknowns() {
    let init = rpc(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], mcp::VERSION);
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert_eq!(init["result"]["serverInfo"]["name"], "ely-mux");
    let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    assert!(matches!(mcp::handle(&note, Vec::new), mcp::Reply::None));
    let list = rpc(json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list"}));
    let names: Vec<&str> = (list["result"]["tools"].as_array().expect("tools").iter())
        .map(|tool| tool["name"].as_str().expect("a name"))
        .collect();
    for name in [
        "openFile",
        "openDiff",
        "getWorkspaceFolders",
        "getDiagnostics",
        "closeAllDiffTabs",
    ] {
        assert!(names.contains(&name), "{name} is listed");
    }
    let open_diff = &list["result"]["tools"].as_array().expect("tools")[1];
    assert_eq!(
        open_diff["inputSchema"]["required"]
            .as_array()
            .map(Vec::len),
        Some(4)
    );
    let call = |name: &str, arguments: Value| {
        rpc(
            json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": arguments}}),
        )
    };
    let folders = call("getWorkspaceFolders", json!({}));
    let text = folders["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    let folders: Value = serde_json::from_str(text).expect("JSON text");
    assert_eq!(folders["success"], true);
    assert_eq!(folders["rootPath"], "/work/app");
    assert_eq!(
        folders["folders"][0],
        json!({"name": "app", "uri": "file:///work/app", "path": "/work/app"})
    );
    let diagnostics = call("getDiagnostics", json!({}));
    assert_eq!(diagnostics["result"]["content"][0]["text"], "[]");
    let dirty = call("checkDocumentDirty", json!({"filePath": "/a"}));
    let dirty: Value = serde_json::from_str(
        dirty["result"]["content"][0]["text"]
            .as_str()
            .expect("text"),
    )
    .expect("JSON");
    assert_eq!(dirty["isDirty"], false);
    let selection = call("getCurrentSelection", json!({}));
    assert!(
        selection["result"]["content"][0]["text"]
            .as_str()
            .expect("text")
            .contains("\"success\":false")
    );
    assert_eq!(call("nope", json!({}))["error"]["code"], mcp::NO_METHOD);
    assert_eq!(
        call("openFile", json!({}))["error"]["code"],
        mcp::BAD_PARAMS
    );
    assert_eq!(
        call("openFile", json!({"filePath": "rel.txt"}))["error"]["code"],
        mcp::BAD_PARAMS
    );
    let unknown = rpc(json!({"jsonrpc": "2.0", "id": 9, "method": "frobnicate"}));
    assert_eq!(unknown["error"]["code"], mcp::NO_METHOD);
    let batch = rpc(json!([{"jsonrpc": "2.0", "id": 11, "method": "ping"}]));
    assert_eq!(batch["error"]["code"], mcp::INVALID);
    let ping = rpc(json!({"jsonrpc": "2.0", "id": 10, "method": "ping"}));
    assert_eq!(ping["result"], json!({}));
}

#[test]
fn open_file_and_open_diff_go_to_the_main_thread() {
    let home = folder("calls");
    let old = home.join("a.txt");
    fs::write(&old, "one\ntwo\n").expect("old file");
    let message = |name: &str, arguments: Value| json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let path = old.to_str().expect("UTF-8").to_owned();
    let opened = mcp::handle(
        &message(
            "openFile",
            json!({"filePath": path, "makeFrontmost": false}),
        ),
        Vec::new,
    );
    let mcp::Reply::Later(id, mcp::Work::OpenFile { front, lines, .. }) = opened else {
        panic!("openFile waits on the main thread");
    };
    assert_eq!((id, front, lines), (json!(3), false, Some(2)));
    let new = home.join("new.txt");
    let arguments = json!({
        "old_file_path": new.to_str().expect("UTF-8"),
        "new_file_path": new.to_str().expect("UTF-8"),
        "new_file_contents": "fresh\n",
        "tab_name": "t",
    });
    let mcp::Reply::Later(_, mcp::Work::OpenDiff(proposal)) =
        mcp::handle(&message("openDiff", arguments), Vec::new)
    else {
        panic!("openDiff waits on the main thread");
    };
    assert_eq!(
        (proposal.contents.as_str(), proposal.tab.as_str()),
        ("fresh\n", "t")
    );
    assert!(
        !proposal.stretches.is_empty(),
        "a new file diffs against nothing"
    );
    let missing = json!({"old_file_path": path, "new_file_path": path, "tab_name": "t"});
    assert!(matches!(
        mcp::handle(&message("openDiff", missing), Vec::new),
        mcp::Reply::Now(_)
    ));
}

#[test]
fn the_deepest_folder_takes_the_file() {
    let tree = |project: &str, path: &str| {
        (
            PathBuf::from(path),
            Home::Tree {
                project: project.into(),
                path: path.into(),
            },
        )
    };
    let held = vec![
        ("front", vec![tree("/w/app", "/w/app")]),
        (
            "back",
            vec![
                tree("/w/app", "/w/app-feature"),
                tree("/w/app", "/w/app/sub"),
            ],
        ),
    ];
    let found = |path: &str| deepest(&held, Path::new(path));
    assert_eq!(found("/w/app/src/main.rs").map(|f| f.0), Some("front"));
    assert_eq!(
        found("/w/app/sub/x.rs"),
        Some((
            "back",
            Home::Tree {
                project: "/w/app".into(),
                path: "/w/app/sub".into()
            }
        ))
    );
    assert_eq!(found("/w/app-feature/x.rs").map(|f| f.0), Some("back"));
    assert_eq!(
        found("/w/apple/x.rs"),
        None,
        "a folder holds by whole names"
    );
    assert_eq!(found("/elsewhere"), None);
}

#[test]
fn stale_locks_of_ours_go() {
    let claude = folder("stale");
    let ide = lock::folder(&claude);
    fs::create_dir_all(&ide).expect("ide folder");
    let write =
        |name: &str, body: Value| fs::write(ide.join(name), body.to_string()).expect("a lock");
    write(
        "1.lock",
        json!({"pid": 11, "ideName": crate::identity::NAME, "authToken": "x"}),
    );
    write(
        "2.lock",
        json!({"pid": 12, "ideName": crate::identity::NAME}),
    );
    write("3.lock", json!({"pid": 11, "ideName": "WebStorm"}));
    write(
        "5.lock",
        json!({"pid": 11, "ideName": crate::identity::DEV}),
    );
    write(
        "4.txt",
        json!({"pid": 11, "ideName": crate::identity::NAME}),
    );
    let removed = lock::sweep(
        &claude,
        &[crate::identity::NAME, crate::identity::DEV],
        |pid| pid == 12,
    );
    assert_eq!(removed.len(), 2);
    assert!(removed.contains(&ide.join("1.lock")) && removed.contains(&ide.join("5.lock")));
    for kept in ["2.lock", "3.lock", "4.txt"] {
        assert!(ide.join(kept).exists(), "{kept} stays");
    }
}

fn proposal(tab: &str) -> mcp::Proposal {
    mcp::Proposal {
        path: "/w/a.rs".into(),
        contents: "new text\n".into(),
        tab: tab.into(),
        stretches: ely_gpui_component::git::diff("old\n", "new text\n", 3),
    }
}

#[test]
fn diffs_answer_accept_reject_close_and_a_client_gone() {
    let (near, mut far) = net::pair();
    let near = std::sync::Arc::new(near);
    let wait = std::time::Duration::from_secs(5);
    let peer = server::Peer::new(1, near.clone(), wait).expect("a writer");
    let other = server::Peer::new(2, near, wait).expect("a writer");
    let mut diffs = Diffs::default();
    let (first, none) = diffs.add(peer.clone(), json!(1), &proposal("a"));
    assert!(none.is_empty());
    assert!(
        diffs
            .add(other.clone(), json!(2), &proposal("a"))
            .1
            .is_empty()
    );
    let (third, replaced) = diffs.add(peer.clone(), json!(3), &proposal("a"));
    assert_eq!(
        replaced.len(),
        1,
        "the same client's tab name replaces its diff"
    );
    assert_eq!(
        (replaced[0].serial, replaced[0].rpc.clone()),
        (first, json!(1))
    );
    let rejected = answer(&replaced[0], false);
    assert_eq!(
        rejected["result"]["content"],
        json!([{"type": "text", "text": "DIFF_REJECTED"}, {"type": "text", "text": "a"}])
    );
    let accepted = answer(&diffs.list[1], true);
    assert_eq!(accepted["id"], 3);
    assert_eq!(
        accepted["result"]["content"],
        json!([{"type": "text", "text": "FILE_SAVED"}, {"type": "text", "text": "new text\n"}])
    );
    // A client gone takes only its own diffs; a tab closed takes its serial alone.
    let gone = diffs.take(|pending| pending.peer.id == 2);
    assert_eq!((gone.len(), diffs.list.len()), (1, 1));
    let closed = diffs.take(|pending| pending.serial == third);
    assert!(diffs.list.is_empty());
    assert!(
        diffs.take(|pending| pending.serial == third).is_empty(),
        "a second close answers nothing"
    );
    tell(&closed, false);
    let (opcode, payload) = net::server_frame(&mut far);
    let heard: Value = serde_json::from_slice(&payload).expect("JSON");
    assert_eq!(opcode, 1);
    assert_eq!(
        (
            heard["id"].clone(),
            heard["result"]["content"][0]["text"].clone()
        ),
        (json!(3), json!("DIFF_REJECTED"))
    );
}

#[test]
fn uris_and_languages_read_as_vs_code_reads_them() {
    assert_eq!(tools::uri_of("/a b/ü", false), "file:///a%20b/%C3%BC");
    assert_eq!(tools::uri_of("C:\\x\\y z", true), "file:///C:/x/y%20z");
    assert_eq!(tools::uri_of("/a:b", false), "file:///a%3Ab");
    assert_eq!(
        tools::uri_of("\\\\srv\\share\\x", true),
        "file://srv/share/x"
    );
    for (path, id) in [
        ("a.rs", "rust"),
        ("a.TS", "typescript"),
        ("a.py", "python"),
        ("a.yml", "yaml"),
        ("a.sh", "shellscript"),
        ("README", "plaintext"),
    ] {
        assert_eq!(tools::language(Path::new(path)), id);
    }
}

#[cfg(unix)]
#[test]
fn a_fifo_is_never_opened() {
    let home = folder("fifo");
    let fifo = home.join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo");
    assert!(made.success());
    let path = fifo.to_str().expect("UTF-8");
    let message = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "openDiff", "arguments": {
        "old_file_path": path, "new_file_path": path, "new_file_contents": "x", "tab_name": "t"}}});
    let mcp::Reply::Now(failed) = mcp::handle(&message, Vec::new) else {
        panic!("a FIFO fails at once");
    };
    assert_eq!(failed["error"]["code"], mcp::FAILED);
}

#[test]
fn a_lock_rewrites_when_it_goes_and_never_after_removal() {
    let claude = folder("keeper");
    let keeper = lock::Keeper::new(claude.clone(), 4242, "t".repeat(64));
    assert!(keeper.keep(&["/a".into()], true).expect("written"));
    assert!(
        !keeper.keep(&["/a".into()], false).expect("kept"),
        "the same folders write nothing"
    );
    fs::remove_file(keeper.path()).expect("removed by hand");
    assert!(
        keeper.keep(&["/a".into()], false).expect("written again"),
        "a lock gone is written again"
    );
    keeper.remove().expect("removed");
    assert!(!keeper.keep(&["/b".into()], true).expect("nothing"));
    assert!(!keeper.path().exists());
    let leftovers: Vec<_> = fs::read_dir(lock::folder(&claude))
        .expect("the folder")
        .collect();
    assert!(leftovers.is_empty(), "no temp file stays");
}
