//! RFC 6455 for the server's side: the upgrade a token opens, and frames read and written.

use std::{
    io::{self, Read},
    time::Instant,
};

use base64::Engine as _;

/// RFC 6455's key suffix.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
pub const HEADER: &str = "x-claude-code-ide-authorization";
/// Close codes: a broken rule, a message too large.
pub const PROTOCOL: u16 = 1002;
pub const TOO_BIG: u16 = 1009;

/// What a read of a frame met besides a frame.
#[derive(Debug)]
pub enum Fault {
    Io(io::Error),
    /// The client broke a rule; the close code and why.
    Rule(u16, &'static str),
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// One client frame, unmasked.
#[derive(Debug, PartialEq)]
pub struct Frame {
    pub fin: bool,
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// The upgrade request's head, up to its blank line: 16 KiB at most, whole before `deadline`.
pub fn read_request(mut stream: &std::net::TcpStream, deadline: Instant) -> io::Result<String> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 << 10 {
            return Err(io::Error::other("the request head is past 16 KiB"));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(left))?;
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
        (value.to_ascii_lowercase().split(',')).any(|part| part.trim() == "upgrade")
    });
    let version = header("sec-websocket-version") == Some("13");
    let base64 = base64::engine::general_purpose::STANDARD;
    let key = header("sec-websocket-key")
        .filter(|key| base64.decode(key).is_ok_and(|bytes| bytes.len() == 16));
    let Some(key) = key.filter(|_| upgrade && connection && version) else {
        return Err((400, "Bad Request"));
    };
    let mut sha = sha1_smol::Sha1::new();
    sha.update(key.as_bytes());
    sha.update(GUID.as_bytes());
    let accept = base64.encode(sha.digest().bytes());
    // Claude Code's `ws` client asks for `mcp` and fails the connection unless it is echoed.
    let asked: Vec<&str> = (headers.iter())
        .filter(|(name, _)| name == "sec-websocket-protocol")
        .flat_map(|(_, value)| value.split(','))
        .map(str::trim)
        .collect();
    let protocol = if asked.contains(&"mcp") {
        "Sec-WebSocket-Protocol: mcp\r\n"
    } else {
        if !asked.is_empty() {
            log::warn!("ide: a client asked for subprotocols {asked:?} but not mcp");
        }
        ""
    };
    Ok(format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{protocol}\r\n"
    ))
}

/// Compares in time that hangs on the length alone.
fn same(given: &[u8], token: &[u8]) -> bool {
    given.len() == token.len()
        && (given.iter().zip(token)).fold(0u8, |differ, (a, b)| differ | (a ^ b)) == 0
}

/// One client frame of `room` bytes at most, checked against the rules a frame alone shows.
pub fn read_frame(stream: &mut impl Read, room: usize) -> Result<Frame, Fault> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head)?;
    let (fin, opcode) = (head[0] & 0x80 != 0, head[0] & 0x0f);
    if head[0] & 0x70 != 0 {
        return Err(Fault::Rule(PROTOCOL, "a reserved bit is set"));
    }
    if !matches!(opcode, 0..=2 | 8..=10) {
        return Err(Fault::Rule(PROTOCOL, "an unknown opcode"));
    }
    if head[1] & 0x80 == 0 {
        return Err(Fault::Rule(PROTOCOL, "a client frame is not masked"));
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
    if opcode >= 8 && (!fin || length > 125) {
        return Err(Fault::Rule(
            PROTOCOL,
            "a control frame is split or past 125 bytes",
        ));
    }
    let length = (usize::try_from(length).ok())
        .filter(|length| *length <= room)
        .ok_or(Fault::Rule(TOO_BIG, "a message past 64 MiB"))?;
    let mut mask = [0u8; 4];
    stream.read_exact(&mut mask)?;
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    for (at, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[at % 4];
    }
    Ok(Frame {
        fin,
        opcode,
        payload,
    })
}

/// Gathers data frames into messages: a continuation needs a start, a start may not come mid-message.
#[derive(Default)]
pub struct Gather {
    message: Option<Vec<u8>>,
}

impl Gather {
    /// Bytes a frame may still bring under `most`.
    pub fn room(&self, most: usize) -> usize {
        most - self.message.as_ref().map_or(0, Vec::len)
    }

    /// A whole message once `frame`, a data frame, ends one.
    pub fn take(&mut self, frame: Frame) -> Result<Option<Vec<u8>>, Fault> {
        let mut message = match (frame.opcode, self.message.take()) {
            (0, None) => return Err(Fault::Rule(PROTOCOL, "a continuation without a start")),
            (0, Some(mut message)) => {
                message.extend_from_slice(&frame.payload);
                message
            }
            (_, Some(_)) => return Err(Fault::Rule(PROTOCOL, "a new message mid-message")),
            (_, None) => frame.payload,
        };
        if frame.fin {
            return Ok(Some(message));
        }
        self.message = Some(std::mem::take(&mut message));
        Ok(None)
    }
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
