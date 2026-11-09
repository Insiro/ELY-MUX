//! The WebSocket server on 127.0.0.1: capped handshakes and clients, a reader and a writer thread each.

use std::{
    io::{self, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures::channel::mpsc::UnboundedSender;
use serde_json::Value;

use super::{
    mcp::{self, Reply},
    ws::{self, Fault, Gather},
};

/// The most one message may hold: a diff carries a whole file.
pub const MOST: usize = 64 << 20;

/// How long a client gets, and how many may wait or connect.
#[derive(Clone, Copy)]
pub struct Limits {
    pub handshake: Duration,
    pub shaking: usize,
    pub peers: usize,
    pub ping: Duration,
    pub write: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(5),
            shaking: 8,
            peers: 16,
            ping: Duration::from_secs(30),
            write: Duration::from_secs(10),
        }
    }
}

enum Out {
    Frame(Vec<u8>),
    Shut,
}

/// A connected client; a send only queues for its writer thread.
#[derive(Clone)]
pub struct Peer {
    pub id: u64,
    out: mpsc::Sender<Out>,
}

impl Peer {
    /// A writer thread on `stream`, which shuts the stream once a write fails or outlasts `wait`.
    pub fn new(id: u64, stream: TcpStream, wait: Duration) -> io::Result<Self> {
        stream.set_write_timeout(Some(wait))?;
        let (out, queue) = mpsc::channel();
        std::thread::Builder::new()
            .name(format!("ide-write-{id}"))
            .spawn(move || write(id, stream, &queue))?;
        Ok(Self { id, out })
    }

    pub fn send(&self, message: &Value) -> io::Result<()> {
        self.frame(1, message.to_string().as_bytes())
    }

    fn frame(&self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let frame = Out::Frame(ws::frame(opcode, payload));
        (self.out.send(frame)).map_err(|_| io::Error::other("the client's writer stopped"))
    }

    /// Sends a close with `code`, then ends the stream.
    fn close(&self, code: u16) {
        let _ = self.frame(8, &code.to_be_bytes());
        let _ = self.out.send(Out::Shut);
    }
}

fn write(id: u64, mut stream: TcpStream, queue: &mpsc::Receiver<Out>) {
    while let Ok(Out::Frame(frame)) = queue.recv() {
        if let Err(error) = stream.write_all(&frame) {
            log::warn!("ide: client {id}'s write failed: {error}");
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// What a connection hands the main thread.
pub enum Heard {
    Call(Peer, Value, mcp::Work),
    Gone(u64),
}

/// The listening thread; dropping it stops the server and every connection, never waiting for them.
pub struct Server {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        log::info!("ide: the server on port {} stops", self.port);
    }
}

/// A client's stream, kept so a stop can end it, and when it was last heard.
struct Held {
    id: u64,
    stream: TcpStream,
    peer: Option<Peer>,
    heard: Arc<AtomicU64>,
}

/// What every connection shares.
struct Shared {
    token: String,
    folders: Arc<Mutex<Vec<String>>>,
    heard: UnboundedSender<Heard>,
    stop: Arc<AtomicBool>,
    limits: Limits,
    shaking: Mutex<Vec<Held>>,
    peers: Mutex<Vec<Held>>,
    born: Instant,
}

impl Shared {
    fn now(&self) -> u64 {
        self.born.elapsed().as_millis() as u64
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Listens on a free port of 127.0.0.1; `folders` answers getWorkspaceFolders.
pub fn start(
    token: String,
    folders: Arc<Mutex<Vec<String>>>,
    heard: UnboundedSender<Heard>,
    limits: Limits,
) -> anyhow::Result<Server> {
    let listener =
        TcpListener::bind(("127.0.0.1", 0)).context("ide: cannot listen on 127.0.0.1")?;
    let port = (listener.local_addr())
        .context("ide: the listener has no address")?
        .port();
    listener
        .set_nonblocking(true)
        .context("ide: the listener cannot poll")?;
    let stop = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Shared {
        token,
        folders,
        heard,
        stop: stop.clone(),
        limits,
        shaking: Mutex::default(),
        peers: Mutex::default(),
        born: Instant::now(),
    });
    std::thread::Builder::new()
        .name("ide-server".into())
        .spawn(move || listen(&listener, &shared))
        .context("ide: the server thread did not start")?;
    log::info!("ide: the server listens on 127.0.0.1:{port}");
    Ok(Server { port, stop })
}

fn listen(listener: &TcpListener, shared: &Arc<Shared>) {
    let next = AtomicU64::new(1);
    let mut pinged = Instant::now();
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => admit(next.fetch_add(1, Ordering::Relaxed), stream, shared),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => {
                log::warn!("ide: accept failed: {error}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if pinged.elapsed() >= shared.limits.ping {
            pinged = Instant::now();
            ping(shared);
        }
    }
    let shaking: Vec<Held> = locked(&shared.shaking).drain(..).collect();
    let peers: Vec<Held> = locked(&shared.peers).drain(..).collect();
    for held in shaking.into_iter().chain(peers) {
        match held.peer {
            // Its writer sends the close, then ends the stream.
            Some(peer) => peer.close(1001),
            None => {
                let _ = held.stream.shutdown(Shutdown::Both);
            }
        }
    }
}

/// Pings each client, and ends one not heard for two rounds.
fn ping(shared: &Shared) {
    let silent = 2 * shared.limits.ping.as_millis() as u64;
    let now = shared.now();
    for held in locked(&shared.peers).iter() {
        if now.saturating_sub(held.heard.load(Ordering::Relaxed)) > silent {
            log::info!("ide: client {} went silent", held.id);
            let _ = held.stream.shutdown(Shutdown::Both);
        } else if let Some(peer) = &held.peer {
            let _ = peer.frame(9, b"");
        }
    }
}

/// Takes `stream` into the handshake, unless as many wait already.
fn admit(id: u64, stream: TcpStream, shared: &Arc<Shared>) {
    let kept = (|| {
        stream.set_nonblocking(false)?;
        stream.try_clone()
    })();
    let kept = match kept {
        Ok(kept) => kept,
        Err(error) => return log::warn!("ide: connection {id} failed: {error}"),
    };
    {
        let mut shaking = locked(&shared.shaking);
        if shaking.len() >= shared.limits.shaking {
            log::warn!(
                "ide: connection {id} refused: {} wait already",
                shaking.len()
            );
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
        shaking.push(Held {
            id,
            stream: kept,
            peer: None,
            heard: Arc::default(),
        });
    }
    let serving = shared.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("ide-peer-{id}"))
        .spawn(move || serve(id, stream, &serving));
    if let Err(error) = spawned {
        log::error!("ide: connection {id}'s thread did not start: {error}");
        let mut shaking = locked(&shared.shaking);
        if let Some(at) = shaking.iter().position(|held| held.id == id) {
            let _ = shaking.remove(at).stream.shutdown(Shutdown::Both);
        }
    }
}

/// The handshake; whether it opened the connection.
fn shake(id: u64, stream: &mut TcpStream, shared: &Shared) -> io::Result<bool> {
    let deadline = Instant::now() + shared.limits.handshake;
    let request = ws::read_request(stream, deadline)?;
    let refused = match ws::answer(&request, &shared.token) {
        Ok(response) => {
            if locked(&shared.peers).len() >= shared.limits.peers {
                Some((503, "Service Unavailable"))
            } else {
                stream.write_all(response.as_bytes())?;
                None
            }
        }
        Err(refused) => Some(refused),
    };
    if let Some((status, why)) = refused {
        log::warn!("ide: connection {id} refused: {why}");
        let reply =
            format!("HTTP/1.1 {status} {why}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let _ = stream.write_all(reply.as_bytes());
        return Ok(false);
    }
    stream.set_read_timeout(None)?;
    Ok(true)
}

fn serve(id: u64, mut stream: TcpStream, shared: &Shared) {
    stream.set_write_timeout(Some(shared.limits.write)).ok();
    let shook = shake(id, &mut stream, shared);
    // A stop that drained the handshakes leaves none to take.
    let held = {
        let mut shaking = locked(&shared.shaking);
        let at = shaking.iter().position(|held| held.id == id);
        at.map(|at| shaking.remove(at))
    };
    let (Some(held), Ok(true)) = (held, &shook) else {
        if let Err(error) = shook {
            log::warn!("ide: connection {id}'s handshake failed: {error}");
        }
        let _ = stream.shutdown(Shutdown::Both);
        return;
    };
    let peer =
        match (held.stream.try_clone()).and_then(|out| Peer::new(id, out, shared.limits.write)) {
            Ok(peer) => peer,
            Err(error) => return log::warn!("ide: client {id}'s writer did not start: {error}"),
        };
    let heard = Arc::new(AtomicU64::new(shared.now()));
    {
        // Under the lock the stop drains, so a client is ended by it or never kept.
        let mut peers = locked(&shared.peers);
        if shared.stop.load(Ordering::SeqCst) {
            peer.close(1001);
            return;
        }
        // Two handshakes may pass the cap's first check together.
        if peers.len() >= shared.limits.peers {
            log::warn!("ide: client {id} refused: {} connect already", peers.len());
            peer.close(1013);
            return;
        }
        peers.push(Held {
            peer: Some(peer.clone()),
            heard: heard.clone(),
            ..held
        });
    }
    log::info!("ide: client {id} connected");
    let ended = read(&peer, &mut stream, &heard, shared);
    log::info!("ide: client {id} disconnected: {ended}");
    let _ = peer.out.send(Out::Shut);
    locked(&shared.peers).retain(|kept| kept.id != id);
    let _ = shared.heard.unbounded_send(Heard::Gone(id));
}

/// Reads frames until the client ends; why it ended.
fn read(peer: &Peer, stream: &mut TcpStream, heard: &AtomicU64, shared: &Shared) -> String {
    let mut gather = Gather::default();
    loop {
        let frame = match ws::read_frame(stream, gather.room(MOST)) {
            Ok(frame) => frame,
            Err(Fault::Io(error)) => break error.to_string(),
            Err(Fault::Rule(code, why)) => {
                peer.close(code);
                break why.into();
            }
        };
        heard.store(shared.now(), Ordering::Relaxed);
        match frame.opcode {
            8 => {
                peer.close(1000);
                break "it closed".into();
            }
            9 => {
                let _ = peer.frame(10, &frame.payload);
            }
            10 => {}
            _ => match gather.take(frame) {
                Ok(Some(message)) => take(peer, &message, shared),
                Ok(None) => {}
                Err(Fault::Rule(code, why)) => {
                    peer.close(code);
                    break why.into();
                }
                Err(Fault::Io(error)) => break error.to_string(),
            },
        }
    }
}

/// Answers a message at once, or hands it to the main thread.
fn take(peer: &Peer, text: &[u8], shared: &Shared) {
    let message = match serde_json::from_slice::<Value>(text) {
        Ok(message) => message,
        Err(error) => {
            log::warn!("ide: client {} sent no JSON: {error}", peer.id);
            let _ = peer.send(&mcp::failure(Value::Null, mcp::PARSE, "Parse error"));
            return;
        }
    };
    let folders = || locked(&shared.folders).clone();
    match mcp::handle(&message, folders) {
        Reply::None => {}
        Reply::Now(response) => {
            let _ = peer.send(&response);
        }
        Reply::Later(id, work) => {
            let call = Heard::Call(peer.clone(), id.clone(), work);
            if shared.heard.unbounded_send(call).is_err() {
                let _ = peer.send(&mcp::failure(id, mcp::FAILED, "The IDE is closing"));
            }
        }
    }
}
