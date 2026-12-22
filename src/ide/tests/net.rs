use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

use futures::channel::mpsc;
use serde_json::{Value, json};

use super::folder;
use crate::ide::{
    lock, open,
    server::{Limits, Peer},
    ws::{self, Fault, Frame, Gather, HEADER, answer as handshake, frame, read_frame},
};

fn upgrade(extra: &str) -> String {
    format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{extra}\r\n"
    )
}

pub(super) fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let near =
        TcpStream::connect(listener.local_addr().expect("an address")).expect("a connection");
    let (far, _) = listener.accept().expect("the other end");
    (near, far)
}

#[test]
fn the_handshake_takes_the_exact_token_and_a_real_key_alone() {
    let good = handshake(&upgrade(&format!("{HEADER}: secret\r\n")), "secret").expect("accepted");
    assert!(good.starts_with("HTTP/1.1 101"));
    // RFC 6455's own example.
    assert!(good.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
    assert!(
        handshake(
            &upgrade("X-Claude-Code-IDE-Authorization: secret\r\n"),
            "secret"
        )
        .is_ok()
    );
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
    let short =
        upgrade(&format!("{HEADER}: secret\r\n")).replace("dGhlIHNhbXBsZSBub25jZQ==", "c2hvcnQ=");
    assert_eq!(
        handshake(&short, "secret"),
        Err((400, "Bad Request")),
        "a key of 5 bytes"
    );
}

/// A masked client frame with its first byte's bits as given.
#[test]
fn the_handshake_echoes_the_mcp_subprotocol_when_asked_and_never_otherwise() {
    let with = |extra: &str| {
        handshake(&upgrade(&format!("{HEADER}: secret\r\n{extra}")), "secret").expect("accepted")
    };
    let echo = "Sec-WebSocket-Protocol: mcp\r\n";
    assert!(with("Sec-WebSocket-Protocol: mcp\r\n").contains(echo));
    assert!(with("Sec-WebSocket-Protocol: other, mcp\r\n").contains(echo));
    assert!(
        with("Sec-WebSocket-Protocol: other\r\nSec-WebSocket-Protocol: mcp\r\n").contains(echo)
    );
    assert!(!with("").contains("Sec-WebSocket-Protocol"));
    assert!(!with("Sec-WebSocket-Protocol: other\r\n").contains("Sec-WebSocket-Protocol"));
    assert!(!with("Sec-WebSocket-Protocol: MCP\r\n").contains("Sec-WebSocket-Protocol"));
}

fn raw(first: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = frame(first & 0x0f, payload);
    out[0] = first;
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

fn masked(opcode: u8, payload: &[u8]) -> Vec<u8> {
    raw(0x80 | opcode, payload)
}

/// One unmasked server frame.
pub(super) fn server_frame(stream: &mut impl Read) -> (u8, Vec<u8>) {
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

fn rule(result: Result<Frame, Fault>) -> u16 {
    match result {
        Err(Fault::Rule(code, _)) => code,
        other => panic!("a broken rule, not {other:?}"),
    }
}

#[test]
fn frames_keep_the_rules() {
    for length in [0, 5, 125, 126, 70_000] {
        let payload: Vec<u8> = (0..length).map(|at| (at % 251) as u8).collect();
        let read = read_frame(&mut masked(1, &payload).as_slice(), usize::MAX).expect("a frame");
        assert_eq!(
            read,
            Frame {
                fin: true,
                opcode: 1,
                payload: payload.clone()
            }
        );
        assert_eq!(
            server_frame(&mut frame(1, &payload).as_slice()),
            (1, payload)
        );
    }
    let read = |bytes: Vec<u8>| read_frame(&mut bytes.as_slice(), 100);
    assert_eq!(rule(read(frame(1, b"x"))), ws::PROTOCOL, "unmasked");
    assert_eq!(rule(read(raw(0xC1, b"x"))), ws::PROTOCOL, "a reserved bit");
    assert_eq!(
        rule(read(masked(3, b"x"))),
        ws::PROTOCOL,
        "an unknown opcode"
    );
    assert_eq!(rule(read(raw(0x09, b"x"))), ws::PROTOCOL, "a split ping");
    assert_eq!(
        rule(read_frame(&mut masked(9, &[0; 126]).as_slice(), 1000)),
        ws::PROTOCOL,
        "a long ping"
    );
    assert_eq!(
        rule(read(masked(1, &[0; 101]))),
        ws::TOO_BIG,
        "past the room left"
    );
    // A length past the room fails before its payload is read or held.
    let mut huge = vec![0x81, 0xFF];
    huge.extend_from_slice(&u64::MAX.to_be_bytes());
    assert_eq!(rule(read(huge)), ws::TOO_BIG);
}

#[test]
fn fragments_gather_by_the_rules() {
    let data = |fin: bool, opcode: u8, payload: &[u8]| Frame {
        fin,
        opcode,
        payload: payload.to_vec(),
    };
    let mut gather = Gather::default();
    assert!(
        matches!(
            gather.take(data(true, 0, b"x")),
            Err(Fault::Rule(ws::PROTOCOL, _))
        ),
        "a continuation without a start"
    );
    assert_eq!(gather.take(data(false, 1, b"ab")).expect("held"), None);
    assert_eq!(gather.room(10), 8);
    assert!(
        matches!(
            gather.take(data(true, 1, b"x")),
            Err(Fault::Rule(ws::PROTOCOL, _))
        ),
        "a new message mid-message"
    );
    let mut gather = Gather::default();
    assert_eq!(gather.take(data(false, 1, b"ab")).expect("held"), None);
    assert_eq!(gather.take(data(false, 0, b"cd")).expect("held"), None);
    assert_eq!(
        gather.take(data(true, 0, b"e")).expect("whole"),
        Some(b"abcde".to_vec())
    );
    assert_eq!(gather.room(10), 10);
}

#[test]
fn a_send_never_waits_on_a_client_that_reads_nothing() {
    let (near, _far) = pair();
    let peer = Peer::new(1, near.into(), Duration::from_secs(10)).expect("a writer");
    let big = json!({"text": "x".repeat(1 << 20)});
    let started = Instant::now();
    // Far past what the socket's buffers hold, which a write in place would wait 10 s on.
    for _ in 0..16 {
        peer.send(&big).expect("queued");
    }
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "sends only queue"
    );
}

/// Opens a WebSocket to `port` with `token`; the response head, empty when the server ended it.
fn connect(port: u16, token: &str) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a timeout");
    let _ = stream.write_all(upgrade(&format!("{HEADER}: {token}\r\n")).as_bytes());
    (stream.try_clone().expect("a clone"), head(&mut stream))
}

fn head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => break,
        }
    }
    String::from_utf8(head).expect("UTF-8")
}

/// Whether the server ends `stream` within `within`.
fn ended(stream: &mut TcpStream, within: Duration) -> bool {
    stream.set_read_timeout(Some(within)).expect("a timeout");
    let waited = |kind| {
        matches!(
            kind,
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        )
    };
    match stream.read(&mut [0]) {
        Ok(read) => read == 0,
        Err(error) => !waited(error.kind()),
    }
}

fn limits() -> Limits {
    Limits {
        handshake: Duration::from_millis(400),
        shaking: 2,
        peers: 1,
        ..Limits::default()
    }
}

fn token_of(claude: &Path) -> String {
    let path = fs::read_dir(lock::folder(claude))
        .expect("the folder")
        .flatten()
        .next()
        .expect("a lock")
        .path();
    let written: Value = serde_json::from_slice(&fs::read(path).expect("the lock")).expect("JSON");
    written["authToken"].as_str().expect("a token").to_owned()
}

#[test]
fn handshakes_and_clients_are_capped_and_timed() {
    let claude = folder("caps");
    let (sender, _heard) = mpsc::unbounded();
    let opened = open(&claude, Vec::new(), sender, limits()).expect("a server");
    let port = opened.port();
    let token = token_of(&claude);
    let mut idle: Vec<TcpStream> = (0..2)
        .map(|_| TcpStream::connect(("127.0.0.1", port)).expect("a connection"))
        .collect();
    std::thread::sleep(Duration::from_millis(150));
    let mut third = TcpStream::connect(("127.0.0.1", port)).expect("a connection");
    assert!(
        ended(&mut third, Duration::from_millis(300)),
        "a third handshake is refused"
    );
    for stream in &mut idle {
        assert!(
            ended(stream, Duration::from_secs(2)),
            "a silent handshake ends at its deadline"
        );
    }
    let (_first, head) = connect(port, &token);
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    let (_, second) = connect(port, &token);
    assert!(
        second.starts_with("HTTP/1.1 503"),
        "a second client past the cap: {second}"
    );
}

#[test]
fn a_stop_ends_handshakes_and_clients() {
    let claude = folder("stop");
    let ide = lock::folder(&claude);
    fs::create_dir_all(&ide).expect("ide folder");
    let ours = json!({"pid": std::process::id(), "ideName": crate::identity::NAME});
    fs::write(ide.join("1.lock"), ours.to_string()).expect("a lock");
    let (sender, _heard) = mpsc::unbounded();
    let long = Limits {
        handshake: Duration::from_secs(30),
        ..Limits::default()
    };
    let opened = open(&claude, Vec::new(), sender, long).expect("a server");
    assert!(
        ide.join("1.lock").exists(),
        "a lock of this process is never swept"
    );
    fs::remove_file(ide.join("1.lock")).expect("removed");
    let token = token_of(&claude);
    let mut shaking = TcpStream::connect(("127.0.0.1", opened.port())).expect("a connection");
    let (mut client, head) = connect(opened.port(), &token);
    assert!(head.starts_with("HTTP/1.1 101"));
    std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    drop(opened);
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "a stop waits on no thread"
    );
    assert!(
        ended(&mut shaking, Duration::from_secs(2)),
        "a handshake under way ends"
    );
    let (opcode, _) = server_frame(&mut client);
    assert_eq!(opcode, 8, "a client hears a close");
}

#[test]
fn a_server_writes_its_lock_answers_its_token_and_removes_the_lock() {
    crate::testlog::init();
    let claude = folder("server").join("claude config");
    let (sender, _heard) = mpsc::unbounded();
    let opened = open(&claude, vec!["/w/app".into()], sender, Limits::default()).expect("a server");
    let path = lock::path(&claude, opened.port());
    assert_eq!(opened.keeper.path(), path);
    let written: Value = serde_json::from_slice(&fs::read(&path).expect("the lock")).expect("JSON");
    assert_eq!(written["pid"], std::process::id());
    assert_eq!(written["ideName"], crate::identity::name());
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
    let text = request.to_string();
    let (start, rest) = text.as_bytes().split_at(10);
    stream
        .write_all(&raw(0x01, start))
        .expect("a first fragment");
    stream
        .write_all(&masked(9, b"hi"))
        .expect("a ping between fragments");
    stream
        .write_all(&masked(0, rest))
        .expect("the last fragment");
    assert_eq!(server_frame(&mut stream), (10, b"hi".to_vec()));
    let (opcode, payload) = server_frame(&mut stream);
    let heard: Value = serde_json::from_slice(&payload).expect("JSON");
    assert_eq!((opcode, heard["id"].clone()), (1, json!(1)));
    assert!(
        heard["result"]["content"][0]["text"]
            .as_str()
            .expect("text")
            .contains("/w/app")
    );
    stream
        .write_all(&masked(3, b"x"))
        .expect("an unknown opcode");
    let (opcode, payload) = server_frame(&mut stream);
    assert_eq!((opcode, payload), (8, ws::PROTOCOL.to_be_bytes().to_vec()));
    drop(opened);
    assert!(!path.exists(), "the lock goes with the server");
    assert!(
        !crate::testlog::any(|line| line.contains(&token)),
        "no log line holds the token"
    );
}
