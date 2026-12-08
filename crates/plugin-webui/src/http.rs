//! A small HTTP/1.1 server on 127.0.0.1 whose threads are all joined when it stops.
//!
//! Upstream (chimera-vocal-synth `crates/chimera-plugin/src/browser.rs`) used `tiny_http`, whose
//! accept and connection threads are detached and outlive the server: keep-alive connections kept
//! reading requests that nobody answered (finding F2), and plugin code kept running after the
//! editor closed (F3). This server answers one request per connection (`Connection: close`),
//! bounds every read by size and time, and on [`Server::stop`] shuts every open socket and joins
//! every thread, so nothing of it is left once the editor's handle is dropped.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The most a request's line and headers may take.
pub const MAX_HEAD: usize = 8 * 1024;
/// The most a request's body may take. Commands are a few dozen bytes.
pub const MAX_BODY: usize = 4 * 1024;
/// Connections handled at once; more are refused with 503.
pub const MAX_CONNECTIONS: usize = 16;
/// A request must arrive whole within this long.
pub const REQUEST_DEADLINE: Duration = Duration::from_secs(2);

/// Headers on every response.
/// - `no-store`, `no-referrer` (the page's address holds the token): upstream `http.rs:33`, `browser.rs:150`.
/// - CSP: the page may load only its own files and talk only to its own origin, and no other page
///   may frame it. Inline scripts and styles are refused, so pages use files.
const SECURITY_HEADERS: &[(&str, &str)] = &[
    ("Cache-Control", "no-store"),
    ("Referrer-Policy", "no-referrer"),
    ("X-Content-Type-Options", "nosniff"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
    (
        "Content-Security-Policy",
        "default-src 'self'; img-src 'self' data:; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    ),
    ("Connection", "close"),
];

#[derive(Debug)]
pub struct Request {
    pub method: String,
    /// The path without its query.
    pub path: String,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// A header's value, by case-insensitive name. A header sent twice counts as absent, so a
    /// second `Host` can't smuggle a name past the check.
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
        let first = found.next()?;
        if found.next().is_some() { None } else { Some(first.1.as_str()) }
    }
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self { status, content_type, body: body.into() }
    }
    pub fn empty(status: u16) -> Self {
        Self::new(status, "text/plain; charset=utf-8", Vec::new())
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "",
    }
}

pub fn write_response(stream: &mut impl Write, r: &Response) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n", r.status, reason(r.status), r.content_type, r.body.len());
    for (name, value) in SECURITY_HEADERS {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&r.body)?;
    stream.flush()
}

/// Reads one request, or the status to refuse it with.
pub fn read_request(stream: &mut TcpStream) -> Result<Request, u16> {
    let started = Instant::now();
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err(431);
        }
        read_some(stream, &mut chunk, &mut buf, started)?;
    };
    if head_end > MAX_HEAD {
        return Err(431);
    }
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| 400u16)?;
    let mut lines = head.split("\r\n");
    let mut parts = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return Err(400) };
    if !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return Err(400);
    }
    let mut headers = Vec::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        // a token (RFC 9110 5.1): no whitespace before the colon, no control characters
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && !b"\"(),/:;<=>?@[\\]{}".contains(&b)) {
            return Err(400);
        }
        headers.push((name.to_owned(), value.trim().to_owned()));
    }
    let mut req = Request { method: method.to_owned(), path: target.split(['?', '#']).next().unwrap_or("/").to_owned(), headers, body: Vec::new() };
    if req.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("Transfer-Encoding")) {
        return Err(501);
    }
    let length = match req.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("Content-Length")).count() {
        0 => 0,
        // digits only: `parse` would also take a leading `+`
        1 => req.header("Content-Length").filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())).and_then(|v| v.parse::<usize>().ok()).ok_or(400u16)?,
        _ => return Err(400),
    };
    if length > MAX_BODY {
        return Err(413);
    }
    let mut body = buf.split_off(head_end + 4);
    while body.len() < length {
        read_some(stream, &mut chunk, &mut body, started)?;
    }
    body.truncate(length);
    req.body = body;
    Ok(req)
}

fn read_some(stream: &mut TcpStream, chunk: &mut [u8], into: &mut Vec<u8>, started: Instant) -> Result<(), u16> {
    let left = REQUEST_DEADLINE.checked_sub(started.elapsed()).filter(|d| !d.is_zero()).ok_or(408u16)?;
    stream.set_read_timeout(Some(left)).map_err(|_| 400u16)?;
    match stream.read(chunk) {
        // closed before the request was whole: nobody to answer
        Ok(0) => Err(0),
        Ok(n) => {
            into.extend_from_slice(&chunk[..n]);
            Ok(())
        }
        Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => Err(408),
        Err(_) => Err(0),
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Answers 503 without reading the request, then drains what the client sent for a moment, so it
/// reads the answer rather than a reset. Bounded: this runs on the accept thread.
fn refuse(mut stream: TcpStream) {
    let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
    let _ = write_response(&mut stream, &Response::empty(503));
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    let mut sink = [0u8; 1024];
    let until = Instant::now() + Duration::from_millis(100);
    while Instant::now() < until && matches!(stream.read(&mut sink), Ok(n) if n > 0) {}
}

type Handler = Arc<dyn Fn(Request) -> Response + Send + Sync>;

/// Connections being handled, by id: [`Server::stop`] shuts them, so no worker waits out its deadline.
struct Live {
    stopping: bool,
    streams: HashMap<u64, TcpStream>,
}

pub struct Server {
    addr: SocketAddr,
    live: Arc<Mutex<Live>>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    /// Binds 127.0.0.1 on a port the system picks, and serves `handler` on a thread of its own.
    pub fn start(handler: Handler) -> io::Result<Server> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let live = Arc::new(Mutex::new(Live { stopping: false, streams: HashMap::new() }));
        let accept = {
            let live = live.clone();
            std::thread::Builder::new().name(format!("webui-{}-a", addr.port())).spawn(move || accept_loop(listener, live, handler))?
        };
        Ok(Server { addr, live, accept: Some(accept) })
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Stops accepting, shuts every open connection, and joins every thread. Returns once nothing
    /// of the server is running; a request mid-way gets its connection closed, not left waiting.
    /// Safe to call twice.
    pub fn stop(&mut self) {
        let Some(accept) = self.accept.take() else { return };
        {
            let mut live = lock(&self.live);
            live.stopping = true;
            for s in live.streams.values() {
                let _ = s.shutdown(Shutdown::Both);
            }
        }
        // wake the accept thread, which then sees `stopping` (tiny_http's `Server::drop` does the same)
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        let _ = accept.join();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn accept_loop(listener: TcpListener, live: Arc<Mutex<Live>>, handler: Handler) {
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let next_id = AtomicU64::new(0);
    let mut workers: Vec<JoinHandle<()>> = Vec::new();
    for conn in listener.incoming() {
        if lock(&live).stopping {
            break;
        }
        let mut stream = match conn {
            Ok(s) => s,
            Err(_) => {
                // e.g. out of file descriptors: don't spin
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        // join the workers that are done, so none is ever left detached
        let mut i = 0;
        while i < workers.len() {
            if workers[i].is_finished() {
                let _ = workers.swap_remove(i).join();
            } else {
                i += 1;
            }
        }
        if workers.len() >= MAX_CONNECTIONS {
            refuse(stream);
            continue;
        }
        let id = next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut l = lock(&live);
            if l.stopping {
                break;
            }
            match stream.try_clone() {
                Ok(clone) => {
                    l.streams.insert(id, clone);
                }
                Err(_) => continue,
            }
        }
        let (worker_live, handler) = (live.clone(), handler.clone());
        let spawned = std::thread::Builder::new().name(format!("webui-{port}-r")).spawn(move || {
            let _ = stream.set_write_timeout(Some(REQUEST_DEADLINE));
            let response = match read_request(&mut stream) {
                // a panicking handler costs its request, not the worker's cleanup
                Ok(req) => Some(catch_unwind(AssertUnwindSafe(|| handler(req))).unwrap_or_else(|_| Response::empty(500))),
                Err(0) => None,
                Err(status) => Some(Response::empty(status)),
            };
            if let Some(r) = response {
                let _ = write_response(&mut stream, &r);
            }
            let _ = stream.shutdown(Shutdown::Both);
            lock(&worker_live).streams.remove(&id);
        });
        match spawned {
            Ok(w) => workers.push(w),
            Err(_) => {
                lock(&live).streams.remove(&id);
            }
        }
    }
    for w in workers {
        let _ = w.join();
    }
    // the listener drops here: from now on a connection is refused
}
