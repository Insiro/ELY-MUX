use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    time::Duration,
};

use futures::channel::mpsc;
use gpui::WeakEntity;
use serde_json::{Value, json};

use super::{
    deepest,
    diff::{Diffs, answer},
    lock, mcp, open,
    server::{HEADER, Peer, answer as handshake, frame, read_frame},
    tools,
};
use crate::projects::Home;

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("elymux-ide-{name}-{}", std::process::id()));
    if folder.exists() {
        fs::remove_dir_all(&folder).expect("a stale test folder goes");
    }
    fs::create_dir_all(&folder).expect("test folder");
    folder
}

fn upgrade(extra: &str) -> String {
    format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{extra}\r\n"
    )
}

#[test]
fn the_handshake_takes_the_exact_token_alone() {
    let good = handshake(&upgrade(&format!("{HEADER}: secret\r\n")), "secret").expect("accepted");
    assert!(good.starts_with("HTTP/1.1 101"));
    // RFC 6455's own example.
    assert!(
        good.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
        "{good}"
    );
    let upper = upgrade("X-Claude-Code-IDE-Authorization: secret\r\n");
    assert!(handshake(&upper, "secret").is_ok());
    for bad in [
        "",
        "x-claude-code-ide-authorization: secreT\r\n",
        "x-claude-code-ide-authorization: secret2\r\n",
    ] {
        assert_eq!(
            handshake(&upgrade(bad), "secret"),
            Err((401, "Unauthorized"))
        );
    }
    let origin = upgrade(&format!(
        "{HEADER}: secret\r\nOrigin: https://evil.example\r\n"
    ));
    assert_eq!(handshake(&origin, "secret"), Err((403, "Forbidden")));
    let plain = format!("GET / HTTP/1.1\r\n{HEADER}: secret\r\n\r\n");
    assert_eq!(handshake(&plain, "secret"), Err((400, "Bad Request")));
}

/// A masked client frame.
fn masked(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = frame(opcode, payload);
    let at = match payload.len() {
        0..=125 => 2,
        126..=0xffff => 4,
        _ => 10,
    };
    out[1] |= 0x80;
    let mask = [0x12, 0x34, 0x56, 0x78];
    let mut body: Vec<u8> = out.split_off(at);
    for (index, byte) in body.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    out.extend_from_slice(&mask);
    out.extend(body);
    out
}

/// One unmasked server frame.
fn server_frame(stream: &mut impl Read) -> (u8, Vec<u8>) {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).expect("a frame head");
    let length = match head[1] {
        126 => {
            let mut bytes = [0u8; 2];
            stream.read_exact(&mut bytes).expect("a length");
            usize::from(u16::from_be_bytes(bytes))
        }
        127 => {
            let mut bytes = [0u8; 8];
            stream.read_exact(&mut bytes).expect("a length");
            u64::from_be_bytes(bytes) as usize
        }
        short => usize::from(short),
    };
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload).expect("a payload");
    (head[0] & 0x0f, payload)
}

#[test]
fn frames_read_masked_at_every_length() {
    for length in [0, 5, 125, 126, 70_000] {
        let payload: Vec<u8> = (0..length).map(|at| (at % 251) as u8).collect();
        let bytes = masked(1, &payload);
        let (fin, opcode, read) = read_frame(&mut bytes.as_slice()).expect("a frame");
        assert!(fin);
        assert_eq!((opcode, read), (1, payload.clone()));
        let (opcode, back) = server_frame(&mut frame(1, &payload).as_slice());
        assert_eq!((opcode, back), (1, payload));
    }
    assert!(
        read_frame(&mut frame(1, b"x").as_slice()).is_err(),
        "an unmasked client frame is refused"
    );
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

fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let near =
        TcpStream::connect(listener.local_addr().expect("an address")).expect("a connection");
    let (far, _) = listener.accept().expect("the other end");
    (near, far)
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
fn diffs_answer_accept_reject_and_close() {
    let (near, mut far) = pair();
    let peer = Peer::new(1, near.try_clone().expect("a clone"));
    let other = Peer::new(2, near);
    let mut diffs = Diffs::default();
    assert!(
        diffs
            .add(
                peer.clone(),
                json!(1),
                proposal("a"),
                WeakEntity::new_invalid()
            )
            .is_empty()
    );
    assert!(
        diffs
            .add(
                other.clone(),
                json!(2),
                proposal("a"),
                WeakEntity::new_invalid()
            )
            .is_empty()
    );
    let replaced = diffs.add(
        peer.clone(),
        json!(3),
        proposal("a"),
        WeakEntity::new_invalid(),
    );
    assert_eq!(
        replaced.len(),
        1,
        "the same client's tab name replaces its diff"
    );
    assert_eq!(replaced[0].rpc, json!(1));
    let rejected = answer(&replaced[0], false);
    assert_eq!(rejected["id"], 1);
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
    // A client gone, or its close, takes only its own diffs.
    let gone = diffs.take(|pending| pending.peer.id == 2);
    assert_eq!((gone.len(), diffs.list.len()), (1, 1));
    peer.send(&answer(&diffs.list[0], true)).expect("sent");
    let (opcode, payload) = server_frame(&mut far);
    let heard: Value = serde_json::from_slice(&payload).expect("JSON");
    assert_eq!(
        (opcode, heard["result"]["content"][0]["text"].clone()),
        (1, json!("FILE_SAVED"))
    );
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
        "4.txt",
        json!({"pid": 11, "ideName": crate::identity::NAME}),
    );
    let removed = lock::sweep(&claude, crate::identity::NAME, |pid| pid == 12);
    assert_eq!(removed, vec![ide.join("1.lock")]);
    for kept in ["2.lock", "3.lock", "4.txt"] {
        assert!(ide.join(kept).exists(), "{kept} stays");
    }
}

/// Opens a WebSocket to `port` with `token`; the response head.
fn connect(port: u16, token: &str) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a timeout");
    stream
        .write_all(upgrade(&format!("{HEADER}: {token}\r\n")).as_bytes())
        .expect("the request");
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).expect("the response") == 0 {
            break;
        }
        head.push(byte[0]);
    }
    (stream, String::from_utf8(head).expect("UTF-8"))
}

#[test]
fn a_server_writes_its_lock_answers_its_token_and_removes_the_lock() {
    crate::testlog::init();
    let claude = folder("server").join("claude config");
    let (sender, _heard) = mpsc::unbounded();
    let opened = open(&claude, vec!["/w/app".into()], sender).expect("a server");
    let path = lock::path(&claude, opened.port());
    assert_eq!(opened.lock, path);
    let written: Value = serde_json::from_slice(&fs::read(&path).expect("the lock")).expect("JSON");
    assert_eq!(written["pid"], std::process::id());
    assert_eq!(written["ideName"], crate::identity::NAME);
    assert_eq!(written["transport"], "ws");
    assert_eq!(written["workspaceFolders"], json!(["/w/app"]));
    let token = written["authToken"].as_str().expect("a token").to_owned();
    assert_eq!(token.len(), 64);
    assert!(
        token
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&lock::folder(&claude)), 0o700);
    }
    let (_, refused) = connect(opened.port(), "wrong");
    assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");
    let (mut stream, head) = connect(opened.port(), &token);
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "getWorkspaceFolders"}});
    stream
        .write_all(&masked(1, request.to_string().as_bytes()))
        .expect("a call");
    let (opcode, payload) = server_frame(&mut stream);
    let heard: Value = serde_json::from_slice(&payload).expect("JSON");
    assert_eq!(opcode, 1);
    assert_eq!(heard["id"], 1);
    assert!(
        heard["result"]["content"][0]["text"]
            .as_str()
            .expect("text")
            .contains("/w/app")
    );
    stream.write_all(&masked(9, b"hi")).expect("a ping");
    assert_eq!(server_frame(&mut stream), (10, b"hi".to_vec()));
    drop(opened);
    assert!(!path.exists(), "the lock goes with the server");
    assert!(
        !crate::testlog::any(|line| line.contains(&token)),
        "no log line holds the token"
    );
    assert_eq!(tools::uri(Path::new("/a b/ü")), "file:///a%20b/%C3%BC");
}
