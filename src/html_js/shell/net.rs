//! The network of a live document: an HTTP/1.1 client over `std::net` (TLS by rustls, with the roots webpki-roots
//! bundles, no system library), and WebSockets by tungstenite over the same connection.
//!
//! It reaches only the hosts the document was granted (`Sandbox::check_url`: the scene's `permissions { hosts: … }`,
//! `*` for any, with a warning where the permissions are shown). Every redirect is checked again against the grant, so a
//! granted host cannot send the document anywhere else. Nothing here runs on the view's thread: each request has one
//! of its own, and its answer comes back as a message (`Post`).

use crate::html_js::sandbox::Hosts;
use super::sys::Post;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// The most a body may weigh, going or coming.
pub const MOST_BODY: usize = 32 << 20;
/// What a header block may weigh.
const MOST_HEAD: usize = 128 << 10;
/// Redirects followed.
const MOST_REDIRECTS: usize = 8;
const CONNECT: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(60);

pub struct Req {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Head {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub url: String,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Conn {
    fn tcp(&self) -> &TcpStream {
        match self {
            Conn::Plain(s) => s,
            Conn::Tls(s) => &s.sock,
        }
    }
    fn set_read_timeout(&self, d: Option<Duration>) {
        let _ = self.tcp().set_read_timeout(d);
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

fn tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("the protocol versions ring supports")
                .with_root_certificates(roots)
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

fn connect(url: &blitz_traits::net::Url) -> Result<Conn, String> {
    let host = url.host_str().ok_or("the address has no host")?.trim_matches(['[', ']']).to_owned();
    let tls = matches!(url.scheme(), "https" | "wss");
    let port = url.port().unwrap_or(if tls { 443 } else { 80 });
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    let mut last = format!("{host}: no address");
    let mut stream = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, CONNECT) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = format!("{host}:{port}: {e}"),
        }
    }
    let stream = stream.ok_or(last)?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(IDLE));
    let _ = stream.set_write_timeout(Some(IDLE));
    if !tls {
        return Ok(Conn::Plain(stream));
    }
    let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|e| format!("{host}: {e}"))?;
    let conn = rustls::ClientConnection::new(tls_config(), name).map_err(|e| format!("{host}: {e}"))?;
    Ok(Conn::Tls(Box::new(rustls::StreamOwned::new(conn, stream))))
}

fn read_head(r: &mut BufReader<Conn>) -> Result<(u16, String, Vec<(String, String)>), String> {
    let mut block = Vec::new();
    loop {
        let before = block.len();
        let n = r.read_until(b'\n', &mut block).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("the server closed the connection before it answered".into());
        }
        if block.len() > MOST_HEAD {
            return Err("the answer's headers are over 128 KB".into());
        }
        // The empty line that ends them.
        if block.len() - before <= 2 && block.ends_with(b"\r\n\r\n") || block.ends_with(b"\n\n") {
            break;
        }
    }
    let mut storage = [httparse::EMPTY_HEADER; 96];
    let mut resp = httparse::Response::new(&mut storage);
    match resp.parse(&block) {
        Ok(httparse::Status::Complete(_)) => {}
        Ok(httparse::Status::Partial) => return Err("the answer's headers are cut short".into()),
        Err(e) => return Err(format!("the answer is not HTTP: {e}")),
    }
    let headers = resp.headers.iter().map(|h| (h.name.to_owned(), String::from_utf8_lossy(h.value).into_owned())).collect();
    Ok((resp.code.unwrap_or(0), resp.reason.unwrap_or("").to_owned(), headers))
}

/// Sends the request and gives the body to `on_chunk` as it comes (it says `false` to stop). Redirects are followed,
/// each checked against the grant. Returns the head of the final answer.
pub fn fetch(hosts: &Hosts, req: &Req, mut on_head: impl FnMut(&Head), mut on_chunk: impl FnMut(&[u8]) -> bool) -> Result<Head, String> {
    let mut url = req.url.clone();
    let (mut method, mut body) = (req.method.to_ascii_uppercase(), req.body.clone());
    for hop in 0..=MOST_REDIRECTS {
        let parsed = blitz_traits::net::Url::parse(&url).map_err(|e| format!("{url}: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(format!("{url}: only http and https addresses are reached from a document"));
        }
        hosts.check(&parsed)?;
        let mut conn = connect(&parsed)?;
        let host = parsed.host_str().unwrap_or("");
        let mut path = parsed.path().to_owned();
        if let Some(q) = parsed.query() {
            path.push('?');
            path.push_str(q);
        }
        let host_header = match parsed.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.to_owned(),
        };
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: pleamar\r\nAccept-Encoding: identity\r\nConnection: close\r\n");
        let has = |n: &str| req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(n));
        if !has("accept") {
            head.push_str("Accept: */*\r\n");
        }
        for (k, v) in &req.headers {
            // The ones the client decides itself.
            if ["host", "connection", "content-length", "accept-encoding", "transfer-encoding"].iter().any(|n| k.eq_ignore_ascii_case(n)) || k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']) {
                continue;
            }
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        if !body.is_empty() || matches!(method.as_str(), "POST" | "PUT" | "PATCH") {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("\r\n");
        conn.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
        conn.write_all(&body).map_err(|e| e.to_string())?;
        conn.flush().map_err(|e| e.to_string())?;
        let mut r = BufReader::new(conn);
        let (status, reason, headers) = read_head(&mut r)?;
        let answer = Head { status, reason, headers, url: url.clone() };
        let redirect = matches!(status, 301 | 302 | 303 | 307 | 308).then(|| answer.header("location").map(str::to_owned)).flatten();
        if let Some(to) = redirect {
            if hop == MOST_REDIRECTS {
                return Err("too many redirects".into());
            }
            url = parsed.join(&to).map_err(|e| format!("{to}: {e}"))?.to_string();
            // As browsers do: a 303 (and a 301 or 302 after a POST) is asked again with GET and no body.
            if status == 303 || (matches!(status, 301 | 302) && method == "POST") {
                method = "GET".into();
                body.clear();
            }
            continue;
        }
        on_head(&answer);
        if method == "HEAD" || matches!(status, 204 | 304) || (100..200).contains(&status) {
            return Ok(answer);
        }
        read_body(&mut r, &answer, &mut on_chunk)?;
        return Ok(answer);
    }
    Err("too many redirects".into())
}

fn read_body(r: &mut BufReader<Conn>, head: &Head, on_chunk: &mut impl FnMut(&[u8]) -> bool) -> Result<(), String> {
    let chunked = head.header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let mut total = 0usize;
    let mut give = |bytes: &[u8], total: &mut usize| -> Result<bool, String> {
        *total += bytes.len();
        if *total > MOST_BODY {
            return Err("the answer is over 32 MB".into());
        }
        Ok(on_chunk(bytes))
    };
    if chunked {
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return Ok(());
            }
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or("0").trim(), 16).map_err(|_| "a chunk of the answer has no size".to_owned())?;
            if size == 0 {
                return Ok(());
            }
            let mut left = size;
            let mut buf = [0u8; 16 << 10];
            while left > 0 {
                let n = r.read(&mut buf[..left.min(16 << 10)]).map_err(|e| e.to_string())?;
                if n == 0 {
                    return Err("the answer ended in the middle of a chunk".into());
                }
                left -= n;
                if !give(&buf[..n], &mut total)? {
                    return Ok(());
                }
            }
            let mut crlf = String::new();
            let _ = r.read_line(&mut crlf);
        }
    }
    let length = head.header("content-length").and_then(|v| v.trim().parse::<usize>().ok());
    let mut left = length;
    let mut buf = [0u8; 16 << 10];
    loop {
        let want = left.map_or(buf.len(), |l| l.min(buf.len()));
        if want == 0 {
            return Ok(());
        }
        let n = match r.read(&mut buf[..want]) {
            Ok(n) => n,
            // A server that closes without a TLS close_notify, at the end: what came is what there is.
            Err(e) if left.is_none() && e.kind() == std::io::ErrorKind::UnexpectedEof => 0,
            Err(e) => return Err(e.to_string()),
        };
        if n == 0 {
            return if left.is_some_and(|l| l > 0) { Err("the answer ended before its length".into()) } else { Ok(()) };
        }
        if let Some(l) = left.as_mut() {
            *l -= n;
        }
        if !give(&buf[..n], &mut total)? {
            return Ok(());
        }
    }
}

/// The whole answer, for a request that is not read as it comes.
pub fn fetch_all(hosts: &Hosts, req: &Req) -> Result<(Head, Vec<u8>), String> {
    let mut body = Vec::new();
    let head = fetch(hosts, req, |_| {}, |c| {
        body.extend_from_slice(c);
        true
    })?;
    Ok((head, body))
}

// ----- base64, for bytes that go through a message of JSON -----

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn b64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

// ----- WebSocket -----

pub enum WsOut {
    Text(String),
    Binary(Vec<u8>),
    Close(u16, String),
}

/// Opens a WebSocket on a thread of its own: `{k:"ws", id, ev:"open" | "message" | "close" | "error"}` come back through
/// `post`, and what the page sends goes through the returned channel.
pub fn websocket(hosts: Hosts, url: &str, protocols: Vec<String>, id: u32, post: Post) -> Result<Sender<WsOut>, String> {
    let parsed = blitz_traits::net::Url::parse(url).map_err(|e| format!("{url}: {e}"))?;
    if !matches!(parsed.scheme(), "ws" | "wss") {
        return Err(format!("{url}: a WebSocket address begins with ws:// or wss://"));
    }
    // The grant is by host: the same names that grant http grant ws.
    hosts.check(&parsed)?;
    let (tx, rx): (Sender<WsOut>, Receiver<WsOut>) = channel();
    let url = url.to_owned();
    std::thread::Builder::new().name("pleamar-ws".into()).spawn(move || ws_main(parsed, url, protocols, id, post, rx)).map_err(|e| e.to_string())?;
    Ok(tx)
}

fn ws_main(parsed: blitz_traits::net::Url, url: String, protocols: Vec<String>, id: u32, post: Post, rx: Receiver<WsOut>) {
    use tungstenite::client::IntoClientRequest;
    use tungstenite::Message;
    let fail = |msg: String| post(serde_json::json!({ "k": "ws", "id": id, "ev": "error", "msg": msg }));
    let conn = match connect(&parsed) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let mut request = match url.as_str().into_client_request() {
        Ok(r) => r,
        Err(e) => return fail(e.to_string()),
    };
    if !protocols.is_empty() {
        if let Ok(v) = protocols.join(", ").parse() {
            request.headers_mut().insert("Sec-WebSocket-Protocol", v);
        }
    }
    let (mut socket, response) = match tungstenite::client::client(request, conn) {
        Ok(x) => x,
        Err(e) => return fail(format!("the WebSocket handshake failed: {e}")),
    };
    let chosen = response.headers().get("Sec-WebSocket-Protocol").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    post(serde_json::json!({ "k": "ws", "id": id, "ev": "open", "protocol": chosen }));
    // From now on a read waits only a moment, so what the page sends is not left waiting behind it.
    socket.get_ref().set_read_timeout(Some(Duration::from_millis(40)));
    let mut closing = false;
    loop {
        loop {
            let out = match rx.try_recv() {
                Ok(out) => out,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                // Nobody holds the socket any more: after a close it is only waited for; otherwise the page is gone,
                // and the socket is closed and ends with it.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if !closing {
                        let _ = socket.close(None);
                        let _ = socket.flush();
                        return;
                    }
                    break;
                }
            };
            let sent = match out {
                WsOut::Text(t) => socket.send(Message::Text(t)),
                WsOut::Binary(b) => socket.send(Message::Binary(b)),
                WsOut::Close(code, reason) => {
                    closing = true;
                    socket.close(Some(tungstenite::protocol::CloseFrame { code: code.into(), reason: reason.into() }))
                }
            };
            if let Err(e) = sent {
                if !is_wait(&e) {
                    return post(serde_json::json!({ "k": "ws", "id": id, "ev": "close", "code": 1006, "reason": e.to_string(), "clean": false }));
                }
            }
        }
        match socket.read() {
            Ok(Message::Text(t)) => {
                if t.len() > super::sys::MOST_OUT {
                    return fail("a WebSocket message over 700 KB is too big for a document".into());
                }
                post(serde_json::json!({ "k": "ws", "id": id, "ev": "message", "text": t }));
            }
            Ok(Message::Binary(b)) => {
                if b.len() > super::sys::MOST_OUT {
                    return fail("a WebSocket message over 700 KB is too big for a document".into());
                }
                post(serde_json::json!({ "k": "ws", "id": id, "ev": "message", "b64": b64_encode(&b) }));
            }
            Ok(Message::Close(frame)) => {
                let (code, reason) = frame.map_or((1005u16, String::new()), |f| (u16::from(f.code), f.reason.to_string()));
                return post(serde_json::json!({ "k": "ws", "id": id, "ev": "close", "code": code, "reason": reason, "clean": true }));
            }
            Ok(_) => {}
            Err(tungstenite::Error::ConnectionClosed) | Err(tungstenite::Error::AlreadyClosed) => {
                return post(serde_json::json!({ "k": "ws", "id": id, "ev": "close", "code": if closing { 1000 } else { 1006 }, "reason": "", "clean": closing }));
            }
            Err(e) if is_wait(&e) => {}
            Err(e) => return post(serde_json::json!({ "k": "ws", "id": id, "ev": "close", "code": 1006, "reason": e.to_string(), "clean": false })),
        }
    }
}

fn is_wait(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}
