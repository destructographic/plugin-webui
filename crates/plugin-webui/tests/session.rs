//! The library over real loopback sockets, against a host that logs what it's asked.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plugin_webui::{Launch, ParamHost, ParamInfo, Revision, Session, WebUi};

static ASSETS: &[plugin_webui::Asset] = plugin_webui::assets![
    "/index.html" => "fixtures/index.html",
    "/__webui/params" => "fixtures/index.html",
];

type Log = Arc<Mutex<Vec<String>>>;

/// Stands in for a host: "begin id", "set id value", "end id".
struct FakeHost {
    log: Log,
    value: Arc<Mutex<f32>>,
}

impl ParamHost for FakeHost {
    fn begin(&self, id: &str) {
        self.log.lock().unwrap().push(format!("begin {id}"));
    }
    fn set(&self, id: &str, value: f32) {
        *self.value.lock().unwrap() = value;
        self.log.lock().unwrap().push(format!("set {id} {value}"));
    }
    fn end(&self, id: &str) {
        self.log.lock().unwrap().push(format!("end {id}"));
    }
    fn params(&self) -> Vec<ParamInfo> {
        let value = *self.value.lock().unwrap();
        vec![ParamInfo { id: "gain".into(), name: "Gain".into(), value, default: 0.5, steps: None, display: format!("{value:.2}") }]
    }
}

struct Open {
    session: Session,
    log: Log,
    revision: Arc<Revision>,
    port: u16,
    token: String,
}

fn open() -> Open {
    let log = Log::default();
    let revision = Arc::new(Revision::default());
    let host = FakeHost { log: log.clone(), value: Arc::new(Mutex::new(0.5)) };
    let ui = WebUi { launch: Launch::LogOnly, log: |_| {}, ..WebUi::new(ASSETS) };
    let session = ui.open(Box::new(host), revision.clone()).expect("a session");
    let port = session.port();
    let token = session.url().split("?k=").nth(1).unwrap().to_owned();
    assert_eq!(session.url(), format!("http://127.0.0.1:{port}/?k={token}"));
    Open { session, log, revision, port, token }
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|l| l.split_once(": ").filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v))
    }
    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("JSON")
    }
}

/// Sends bytes as they are and reads until the server closes the connection.
fn raw(port: u16, request: &[u8]) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(request).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).expect("the server closes the connection");
    let split = out.windows(4).position(|w| w == b"\r\n\r\n").expect("a response");
    let head = String::from_utf8(out[..split].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Reply { status, head, body: out[split + 4..].to_vec() }
}

fn get(o: &Open, path: &str, token: Option<&str>) -> Reply {
    let t = token.map(|t| format!("X-Plugin-WebUI-Token: {t}\r\n")).unwrap_or_default();
    raw(o.port, format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{t}\r\n", o.port).as_bytes())
}

fn post(o: &Open, body: &str) -> Reply {
    raw(o.port, format!("POST /__webui/ipc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://127.0.0.1:{}\r\nX-Plugin-WebUI-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", o.port, o.port, o.token, body.len()).as_bytes())
}

fn param(o: &Open, value: f32) -> u16 {
    post(o, &format!(r#"{{"type":"param","id":"gain","value":{value},"rev":{}}}"#, o.revision.get())).status
}

fn log(o: &Open) -> Vec<String> {
    o.log.lock().unwrap().clone()
}

/// This process's threads whose name starts with `prefix`.
fn threads(prefix: &str) -> usize {
    std::fs::read_dir("/proc/self/task").unwrap().filter(|t| std::fs::read_to_string(t.as_ref().unwrap().path().join("comm")).is_ok_and(|c| c.starts_with(prefix))).count()
}

// --- transport ---

#[test]
fn the_page_and_the_client_are_served_with_their_headers() {
    let o = open();
    let page = get(&o, "/", None);
    assert_eq!(page.status, 200);
    assert_eq!(page.header("Content-Type"), Some("text/html; charset=utf-8"));
    assert_eq!(page.body, std::fs::read("tests/fixtures/index.html").unwrap());
    for (name, value) in [("Cache-Control", "no-store"), ("Referrer-Policy", "no-referrer"), ("X-Content-Type-Options", "nosniff"), ("Connection", "close"), ("Cross-Origin-Resource-Policy", "same-origin")] {
        assert_eq!(page.header(name), Some(value), "{name}");
    }
    let csp = page.header("Content-Security-Policy").unwrap();
    assert!(csp.contains("default-src 'self'") && csp.contains("frame-ancestors 'none'"), "{csp}");

    let client = get(&o, "/__webui/client.js", None);
    assert_eq!(client.status, 200);
    assert_eq!(client.header("Content-Type"), Some("text/javascript; charset=utf-8"));
    assert!(String::from_utf8_lossy(&client.body).contains("window.PluginWebUI"));
    assert_eq!(get(&o, "/index.html?x=1", None).status, 200);
    assert_eq!(get(&o, "/missing.js", None).status, 404);
}

#[test]
fn reserved_paths_are_the_librarys_not_the_pages() {
    let o = open();
    // the page's own file at /__webui/params is never served in place of the API
    let r = get(&o, "/__webui/params", Some(&o.token));
    assert_eq!(r.json()["params"][0]["id"], "gain");
    assert_eq!(get(&o, "/__webui/other", None).status, 404);
}

#[test]
fn bad_requests_are_refused_by_size_shape_and_method() {
    let o = open();
    let host = format!("Host: 127.0.0.1:{}\r\n", o.port);
    assert_eq!(raw(o.port, b"nonsense\r\n\r\n").status, 400);
    assert_eq!(raw(o.port, format!("GET / HTTP/1.1\r\n{host}X-Spaced : 1\r\n\r\n").as_bytes()).status, 400);
    assert_eq!(raw(o.port, format!("GET / HTTP/1.1\r\n{host}X-Tab\t: 1\r\n\r\n").as_bytes()).status, 400);
    assert_eq!(raw(o.port, format!("POST /__webui/ipc HTTP/1.1\r\n{host}Content-Length: +2\r\n\r\n{{}}").as_bytes()).status, 400);
    assert_eq!(raw(o.port, format!("POST /__webui/ipc HTTP/1.1\r\n{host}Content-Length: 2\r\nContent-Length: 2\r\n\r\n{{}}").as_bytes()).status, 400);
    assert_eq!(raw(o.port, format!("GET / HTTP/1.1\r\n{host}X-Big: {}\r\n\r\n", "a".repeat(9000)).as_bytes()).status, 431);
    assert_eq!(raw(o.port, format!("POST /__webui/ipc HTTP/1.1\r\n{host}Content-Length: 5000\r\n\r\n").as_bytes()).status, 413);
    assert_eq!(raw(o.port, format!("POST /__webui/ipc HTTP/1.1\r\n{host}Transfer-Encoding: chunked\r\n\r\n").as_bytes()).status, 501);
    assert_eq!(raw(o.port, format!("POST / HTTP/1.1\r\n{host}Content-Length: 0\r\n\r\n").as_bytes()).status, 405);
    assert_eq!(get(&o, "/__webui/ipc", Some(&o.token)).status, 405);
    // a request that never finishes is answered when its time is up
    let started = Instant::now();
    assert_eq!(raw(o.port, format!("GET / HTTP/1.1\r\n{host}").as_bytes()).status, 408);
    assert!(started.elapsed() < plugin_webui::REQUEST_DEADLINE + Duration::from_millis(500));
}

#[test]
fn connections_beyond_the_limit_are_turned_away() {
    let o = open();
    // connections that say nothing hold their workers until their deadline
    let idle: Vec<_> = (0..plugin_webui::MAX_CONNECTIONS).map(|_| TcpStream::connect(("127.0.0.1", o.port)).unwrap()).collect();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(get(&o, "/", None).status, 503);
    drop(idle);
}

// --- authentication ---

#[test]
fn the_plugin_needs_the_token_and_this_address() {
    let o = open();
    assert_eq!(get(&o, "/__webui/params", None).status, 403);
    assert_eq!(get(&o, "/__webui/params", Some("0123456789abcdef0123456789abcdef")).status, 403);
    assert_eq!(get(&o, "/__webui/params", Some(&o.token)).status, 200);
    // DNS rebinding: a name of another site pointed at 127.0.0.1, with or without the token
    let p = o.port;
    assert_eq!(raw(p, format!("GET / HTTP/1.1\r\nHost: evil.example:{p}\r\n\r\n").as_bytes()).status, 403);
    assert_eq!(raw(p, format!("GET /__webui/params HTTP/1.1\r\nHost: evil.example:{p}\r\nX-Plugin-WebUI-Token: {}\r\n\r\n", o.token).as_bytes()).status, 403);
    assert_eq!(raw(p, b"GET / HTTP/1.1\r\n\r\n").status, 403);
    // a second Host header doesn't get a name past the check
    assert_eq!(raw(p, format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nHost: evil.example\r\n\r\n").as_bytes()).status, 403);
    // a command from another origin
    let body = r#"{"type":"param","id":"gain","value":0.1,"rev":0}"#;
    let r = raw(p, format!("POST /__webui/ipc HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nOrigin: http://evil.example\r\nX-Plugin-WebUI-Token: {}\r\nContent-Length: {}\r\n\r\n{body}", o.token, body.len()).as_bytes());
    assert_eq!(r.status, 403);
    // or without the token
    let r = raw(p, format!("POST /__webui/ipc HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
    assert_eq!(r.status, 403);
    assert!(log(&o).is_empty());
}

// --- the parameter bridge ---

#[test]
fn parameters_go_both_ways_normalized_with_the_hosts_text() {
    let o = open();
    let r = get(&o, "/__webui/params", Some(&o.token)).json();
    assert_eq!(r["rev"], 0);
    assert_eq!(r["params"][0], serde_json::json!({ "id": "gain", "name": "Gain", "value": 0.5, "default": 0.5, "steps": null, "display": "0.50" }));
    assert_eq!(param(&o, 0.25), 204);
    assert_eq!(get(&o, "/__webui/params", Some(&o.token)).json()["params"][0]["display"], "0.25");
    // out of range is clamped
    assert_eq!(param(&o, 3.0), 204);
    assert_eq!(log(&o).last().unwrap(), "set gain 1");
    // anything that isn't a command is refused and does nothing
    let before = log(&o).len();
    for bad in ["", "{", r#"{"type":"param","id":"gain","value":"x","rev":0}"#, r#"{"type":"param","id":"gain","value":0.1}"#, r#"{"type":"grip","action":"move"}"#, r#"{"type":"paramEnd","id":"gain","extra":1}"#] {
        assert_eq!(post(&o, bad).status, 400, "{bad}");
    }
    assert_eq!(log(&o).len(), before);
}

// --- gestures ---

#[test]
fn a_gesture_begins_with_its_first_value_and_ends_once() {
    let o = open();
    param(&o, 0.1);
    param(&o, 0.2);
    post(&o, r#"{"type":"paramEnd","id":"gain"}"#);
    post(&o, r#"{"type":"paramEnd","id":"gain"}"#);
    param(&o, 0.3);
    assert_eq!(log(&o), ["begin gain", "set gain 0.1", "set gain 0.2", "end gain", "begin gain", "set gain 0.3"]);
}

#[test]
fn closing_ends_open_gestures_and_then_nothing_reaches_the_host() {
    let o = open();
    param(&o, 0.1);
    let (port, token, log_after) = (o.port, o.token.clone(), o.log.clone());
    drop(o.session);
    assert_eq!(*log_after.lock().unwrap(), ["begin gain", "set gain 0.1", "end gain"]);
    // the server is gone: refused, not left waiting
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    let _ = token;
}

#[test]
fn a_value_chosen_before_a_restore_is_dropped_but_its_gesture_still_ends() {
    let o = open();
    param(&o, 0.1);
    o.revision.bump();
    // the page hasn't read the new revision yet
    assert_eq!(post(&o, r#"{"type":"param","id":"gain","value":0.9,"rev":0}"#).status, 204);
    post(&o, r#"{"type":"paramEnd","id":"gain"}"#);
    assert_eq!(log(&o), ["begin gain", "set gain 0.1", "end gain"]);
    // once it has, its values count again
    assert_eq!(get(&o, "/__webui/params", Some(&o.token)).json()["rev"], 1);
    param(&o, 0.7);
    assert_eq!(log(&o)[3..], ["begin gain", "set gain 0.7"]);
}

/// F1: values arriving while the session closes never leave a gesture open, and no call reaches the
/// host after the drop returns.
#[test]
fn closing_during_a_stream_of_values_leaves_no_gesture_open() {
    for round in 0..20 {
        let o = open();
        let (port, token) = (o.port, o.token.clone());
        let senders: Vec<_> = (0..4)
            .map(|t| {
                let token = token.clone();
                std::thread::spawn(move || {
                    for i in 0..200 {
                        let body = format!(r#"{{"type":"param","id":"p{t}","value":0.{i},"rev":0}}"#);
                        let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else { return };
                        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                        let req = format!("POST /__webui/ipc HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Plugin-WebUI-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                        let _ = s.write_all(req.as_bytes());
                        let _ = s.read_to_end(&mut Vec::new());
                    }
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(5 + round));
        let shared = o.log.clone();
        drop(o.session);
        let at_close = shared.lock().unwrap().len();
        for s in senders {
            s.join().unwrap();
        }
        let entries = shared.lock().unwrap().clone();
        assert_eq!(entries.len(), at_close, "a call reached the host after the session dropped");
        for t in 0..4 {
            let count = |what: &str| entries.iter().filter(|e| *e == &format!("{what} p{t}")).count();
            assert_eq!(count("begin"), count("end"), "round {round}, p{t}: {entries:?}");
        }
    }
}

// --- instances ---

#[test]
fn instances_are_isolated() {
    let (a, b) = (open(), open());
    assert_ne!(a.port, b.port);
    assert_ne!(a.token, b.token);
    // A's token at B's address, and B's own page asking with A's name
    assert_eq!(get(&b, "/__webui/params", Some(&a.token)).status, 403);
    assert_eq!(raw(b.port, format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", a.port).as_bytes()).status, 403);
    param(&a, 0.3);
    assert_eq!(log(&a), ["begin gain", "set gain 0.3"]);
    assert!(log(&b).is_empty());
    // closing one leaves the other serving
    drop(a.session);
    assert_eq!(get(&b, "/__webui/params", Some(&b.token)).status, 200);
}

#[test]
fn an_editor_opened_again_serves_again_and_the_old_page_is_refused() {
    let first = open();
    let old = first.port;
    drop(first.session);
    let second = open();
    assert_eq!(get(&second, "/__webui/params", Some(&second.token)).status, 200);
    if second.port != old {
        assert!(TcpStream::connect(("127.0.0.1", old)).is_err());
    }
}

// --- shutdown ---

/// F2 and F3: dropping the session doesn't wait out clients that sent nothing or half a request,
/// closes their connections, joins every thread, and leaves nothing listening.
#[test]
fn dropping_the_session_is_prompt_and_leaves_nothing_running() {
    let o = open();
    let port = o.port;
    let prefix = format!("webui-{port}-");
    let mut idle = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut half = TcpStream::connect(("127.0.0.1", port)).unwrap();
    half.write_all(format!("POST /__webui/ipc HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 100\r\n\r\n{{\"ty").as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(threads(&prefix) >= 3, "the accept thread and a worker for each connection");

    let started = Instant::now();
    drop(o.session);
    let took = started.elapsed();
    assert!(took < Duration::from_millis(500), "drop took {took:?}");
    assert_eq!(threads(&prefix), 0, "every thread is joined when drop returns");

    // the clients see their connections end at once, rather than hang
    for s in [&mut idle, &mut half] {
        s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let started = Instant::now();
        let r = s.read(&mut [0u8; 64]);
        assert!(matches!(r, Ok(0)) || r.as_ref().is_err_and(|e| e.kind() != std::io::ErrorKind::WouldBlock), "{r:?}");
        assert!(started.elapsed() < Duration::from_millis(500));
    }
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "nothing listens on the old port");
    assert!(o.log.lock().unwrap().is_empty(), "the half request never reached the host");
}

#[test]
fn a_session_left_idle_holds_only_its_accept_thread() {
    let o = open();
    let prefix = format!("webui-{}-", o.port);
    for _ in 0..5 {
        get(&o, "/", None);
    }
    // finished workers are joined when the next connection arrives
    get(&o, "/", None);
    std::thread::sleep(Duration::from_millis(50));
    assert!(threads(&prefix) <= 2, "{}", threads(&prefix));
}

// --- the browser client ---

/// The real `client.js` in Node against a live session: a fast drag arrives in order as one
/// gesture whose last value is the last one set, and the gesture ends 300 ms after it. Skipped
/// without Node, which nothing else needs.
#[test]
fn the_client_drags_as_one_ordered_gesture() {
    if std::process::Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: no node");
        return;
    }
    let o = open();
    let out = std::process::Command::new("node").arg("tests/fixtures/drive_client.mjs").arg(o.session.url()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["connected"], true);
    assert_eq!(r["first"]["display"], "0.50");
    assert_eq!((r["editingDuring"].as_bool(), r["flagDuring"].as_bool(), r["editingAfter"].as_bool()), (Some(true), Some(true), Some(false)));
    assert_eq!(r["after"]["display"], "0.50", "after the drag the poll shows the host's value");
    let entries = log(&o);
    assert_eq!(entries.first().unwrap(), "begin gain");
    assert_eq!(entries.last().unwrap(), "end gain");
    assert_eq!(entries.iter().filter(|e| e.starts_with("begin")).count(), 1, "{entries:?}");
    let sets: Vec<f32> = entries.iter().filter_map(|e| e.strip_prefix("set gain ")).map(|v| v.parse().unwrap()).collect();
    assert!(sets.windows(2).all(|w| w[0] < w[1]), "values arrive in order: {sets:?}");
    assert_eq!(*sets.last().unwrap(), 0.5);
    assert!(sets.len() < 50, "values waiting to go are coalesced: {}", sets.len());
}
