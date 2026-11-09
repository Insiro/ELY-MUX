//! The WebSocket server on 127.0.0.1: the handshake Claude Code's token opens, frames, and a thread per connection.

use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use base64::Engine as _;
use futures::channel::mpsc::UnboundedSender;
use serde_json::Value;

use super::mcp::{self, Reply};

/// RFC 6455's key suffix.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
pub const HEADER: &str = "x-claude-code-ide-authorization";
/// The most one message may hold: a diff carries a whole file.
const MOST: usize = 64 << 20;
const PING: Duration = Duration::from_secs(30);

/// A connected client, and the half of its stream the server writes.
#[derive(Clone)]
pub struct Peer {
    pub id: u64,
    out: Arc<Mutex<TcpStream>>,
}

impl Peer {
    pub fn new(id: u64, out: TcpStream) -> Self {
        Self {
            id,
            out: Arc::new(Mutex::new(out)),
        }
    }

    pub fn send(&self, message: &Value) -> io::Result<()> {
        let text = message.to_string();
        self.write(1, text.as_bytes())
    }

    fn write(&self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mut out = self.out.lock().unwrap_or_else(|poison| poison.into_inner());
        out.write_all(&frame(opcode, payload))
    }
}

/// What a connection hands the main thread.
pub enum Heard {
    Call(Peer, Value, mcp::Work),
    Gone(u64),
}

/// The listening thread; dropping it stops the server and every connection.
pub struct Server {
    pub port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        log::info!("ide: the server on port {} stops", self.port);
    }
}

type Peers = Arc<Mutex<Vec<Peer>>>;

/// Listens on a free port of 127.0.0.1; `folders` answers getWorkspaceFolders.
pub fn start(
    token: String,
    folders: Arc<Mutex<Vec<String>>>,
    heard: UnboundedSender<Heard>,
) -> anyhow::Result<Server> {
    let listener =
        TcpListener::bind(("127.0.0.1", 0)).context("ide: cannot listen on 127.0.0.1")?;
    let port = listener
        .local_addr()
        .context("ide: the listener has no address")?
        .port();
    listener
        .set_nonblocking(true)
        .context("ide: the listener cannot poll")?;
    let stop = Arc::new(AtomicBool::new(false));
    let token = Arc::new(token);
    let thread = std::thread::Builder::new()
        .name("ide-server".into())
        .spawn({
            let stop = stop.clone();
            move || listen(listener, &stop, &token, &folders, &heard)
        })
        .context("ide: the server thread did not start")?;
    log::info!("ide: the server listens on 127.0.0.1:{port}");
    Ok(Server {
        port,
        stop,
        thread: Some(thread),
    })
}

fn listen(
    listener: TcpListener,
    stop: &AtomicBool,
    token: &Arc<String>,
    folders: &Arc<Mutex<Vec<String>>>,
    heard: &UnboundedSender<Heard>,
) {
    let peers: Peers = Arc::default();
    let next = AtomicU64::new(1);
    let mut pinged = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let id = next.fetch_add(1, Ordering::Relaxed);
                let (token, folders, heard, peers) =
                    (token.clone(), folders.clone(), heard.clone(), peers.clone());
                let spawned = std::thread::Builder::new()
                    .name(format!("ide-peer-{id}"))
                    .spawn(move || serve(id, stream, &token, &folders, &heard, &peers));
                if let Err(error) = spawned {
                    log::error!("ide: connection {id}'s thread did not start: {error}");
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => {
                log::warn!("ide: accept failed: {error}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if pinged.elapsed() >= PING {
            pinged = Instant::now();
            for peer in peers.lock().unwrap_or_else(|p| p.into_inner()).iter() {
                let _ = peer.write(9, b"");
            }
        }
    }
    for peer in peers.lock().unwrap_or_else(|p| p.into_inner()).drain(..) {
        let out = peer.out.lock().unwrap_or_else(|p| p.into_inner());
        let _ = out.shutdown(Shutdown::Both);
    }
}

fn serve(
    id: u64,
    mut stream: TcpStream,
    token: &str,
    folders: &Mutex<Vec<String>>,
    heard: &UnboundedSender<Heard>,
    peers: &Peers,
) {
    let opened = (|| {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let request = read_request(&mut stream)?;
        match answer(&request, token) {
            Ok(response) => stream.write_all(response.as_bytes())?,
            Err((status, why)) => {
                log::warn!("ide: connection {id} refused: {why}");
                let reply = format!(
                    "HTTP/1.1 {status} {why}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(reply.as_bytes());
                return Ok(None);
            }
        }
        stream.set_read_timeout(None)?;
        Ok::<_, io::Error>(Some(stream.try_clone()?))
    })();
    let out = match opened {
        Ok(Some(out)) => out,
        Ok(None) => return,
        Err(error) => {
            log::warn!("ide: connection {id}'s handshake failed: {error}");
            return;
        }
    };
    let peer = Peer::new(id, out);
    peers
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(peer.clone());
    log::info!("ide: client {id} connected");
    let mut message = Vec::new();
    let ended = loop {
        let (fin, opcode, payload) = match read_frame(&mut stream) {
            Ok(frame) => frame,
            Err(error) => break error.to_string(),
        };
        match opcode {
            0..=2 => {
                message.extend_from_slice(&payload);
                if message.len() > MOST {
                    break "a message past 64 MiB".into();
                }
                if !fin {
                    continue;
                }
                let text = std::mem::take(&mut message);
                if let Err(error) = take(&peer, &text, folders, heard) {
                    break error.to_string();
                }
            }
            8 => {
                let _ = peer.write(8, &payload);
                break "it closed".into();
            }
            9 => {
                if let Err(error) = peer.write(10, &payload) {
                    break error.to_string();
                }
            }
            _ => {}
        }
    };
    log::info!("ide: client {id} disconnected: {ended}");
    peers
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .retain(|kept| kept.id != id);
    let _ = stream.shutdown(Shutdown::Both);
    let _ = heard.unbounded_send(Heard::Gone(id));
}

/// Answers a message at once, or hands it to the main thread.
fn take(
    peer: &Peer,
    text: &[u8],
    folders: &Mutex<Vec<String>>,
    heard: &UnboundedSender<Heard>,
) -> io::Result<()> {
    let message = match serde_json::from_slice::<Value>(text) {
        Ok(message) => message,
        Err(error) => {
            log::warn!("ide: client {} sent no JSON: {error}", peer.id);
            return peer.send(&mcp::failure(Value::Null, mcp::PARSE, "Parse error"));
        }
    };
    let folders = || folders.lock().unwrap_or_else(|p| p.into_inner()).clone();
    match mcp::handle(&message, folders) {
        Reply::None => Ok(()),
        Reply::Now(response) => peer.send(&response),
        Reply::Later(id, work) => {
            if heard
                .unbounded_send(Heard::Call(peer.clone(), id.clone(), work))
                .is_err()
            {
                return peer.send(&mcp::failure(id, mcp::FAILED, "The IDE is closing"));
            }
            Ok(())
        }
    }
}

/// The upgrade request's head, up to its blank line, 16 KiB at most.
fn read_request(stream: &mut impl Read) -> io::Result<String> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 << 10 {
            return Err(io::Error::other("the request head is past 16 KiB"));
        }
        if stream.read(&mut byte)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).map_err(|_| io::Error::other("the request head is not UTF-8"))
}

/// The 101 response to an upgrade with the exact token and no `Origin`, else the status and why.
pub fn answer(request: &str, token: &str) -> Result<String, (u16, &'static str)> {
    let mut lines = request.split("\r\n");
    let first = lines.next().unwrap_or_default();
    if !first.starts_with("GET ") {
        return Err((400, "Bad Request"));
    }
    let headers: Vec<(String, &str)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim()))
        .collect();
    let header = |name: &str| {
        headers
            .iter()
            .find(|(named, _)| named == name)
            .map(|(_, value)| *value)
    };
    // A browser sends Origin; Claude Code does not.
    if header("origin").is_some() {
        return Err((403, "Forbidden"));
    }
    if !header(HEADER).is_some_and(|given| same(given.as_bytes(), token.as_bytes())) {
        return Err((401, "Unauthorized"));
    }
    let upgrade = header("upgrade").is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
    let connection = header("connection").is_some_and(|value| {
        value
            .to_ascii_lowercase()
            .split(',')
            .any(|part| part.trim() == "upgrade")
    });
    let version = header("sec-websocket-version") == Some("13");
    let Some(key) = header("sec-websocket-key").filter(|_| upgrade && connection && version) else {
        return Err((400, "Bad Request"));
    };
    let mut sha = sha1_smol::Sha1::new();
    sha.update(key.as_bytes());
    sha.update(GUID.as_bytes());
    let accept = base64::engine::general_purpose::STANDARD.encode(sha.digest().bytes());
    Ok(format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    ))
}

/// Compares in time that hangs on the length alone.
fn same(given: &[u8], token: &[u8]) -> bool {
    given.len() == token.len()
        && given
            .iter()
            .zip(token)
            .fold(0u8, |differ, (a, b)| differ | (a ^ b))
            == 0
}

/// One client frame, unmasked: its fin bit, opcode and payload. A client must mask.
pub fn read_frame(stream: &mut impl Read) -> io::Result<(bool, u8, Vec<u8>)> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head)?;
    let (fin, opcode) = (head[0] & 0x80 != 0, head[0] & 0x0f);
    if head[1] & 0x80 == 0 {
        return Err(io::Error::other("a client frame is not masked"));
    }
    let length = match head[1] & 0x7f {
        126 => {
            let mut bytes = [0u8; 2];
            stream.read_exact(&mut bytes)?;
            u64::from(u16::from_be_bytes(bytes))
        }
        127 => {
            let mut bytes = [0u8; 8];
            stream.read_exact(&mut bytes)?;
            u64::from_be_bytes(bytes)
        }
        short => u64::from(short),
    };
    let length = usize::try_from(length)
        .ok()
        .filter(|length| *length <= MOST)
        .ok_or_else(|| io::Error::other("a frame past 64 MiB"))?;
    let mut mask = [0u8; 4];
    stream.read_exact(&mut mask)?;
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    for (at, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[at % 4];
    }
    Ok((fin, opcode, payload))
}

/// A whole, unmasked server frame.
pub fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x80 | opcode];
    match payload.len() {
        short @ 0..=125 => out.push(short as u8),
        mid @ 126..=0xffff => {
            out.push(126);
            out.extend_from_slice(&(mid as u16).to_be_bytes());
        }
        long => {
            out.push(127);
            out.extend_from_slice(&(long as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(payload);
    out
}
