// Derived in part from chimera-vocal-synth (MIT, (c) 2026 Jameson Hodge),
// crates/chimera-plugin/src/browser.rs and http.rs @ 30f0e93.

//! A plugin's editor as a page in the user's web browser, served from 127.0.0.1 while the host's
//! editor window is open. The page reads and moves the host's parameters through a small client
//! (`/__webui/client.js`). The library knows nothing of DSP, plugin formats or windows: a plugin
//! gives it the page's files and a [`ParamHost`], and keeps the [`Session`] for as long as its
//! editor is open. See `plugin-webui-nih` for nih-plug.
//!
//! Protocol (all under `/__webui/`, all answered with `Connection: close`):
//! - `GET /`, `GET /<file>`: the page's files (public; the right `Host` only).
//! - `GET /__webui/client.js`: the client.
//! - `GET /__webui/params` (token): `{"rev": n, "params": [ParamInfo, …]}`.
//! - `POST /__webui/ipc` (token, own origin): a [`Command`] as JSON; 204.

mod assets;
mod bridge;
mod guard;
mod http;

use std::io;
use std::process::{Command as Process, Stdio};
use std::sync::Arc;

pub use assets::{Asset, mime};
pub use bridge::{Command, ParamHost, ParamInfo, Revision};
pub use guard::TOKEN_HEADER;
pub use http::{MAX_BODY, MAX_CONNECTIONS, MAX_HEAD, REQUEST_DEADLINE};

use bridge::Bridge;
use guard::Need;
use http::{Request, Response, Server};

/// What to do with the page's address once it's served.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// `xdg-open` it, in the background (nothing waits for the browser).
    Browser,
    /// Only log it (tests, or a machine without a browser).
    LogOnly,
}

/// An editor's page: its files and how to open it.
#[derive(Clone, Copy)]
pub struct WebUi {
    pub assets: &'static [Asset],
    pub launch: Launch,
    /// Where messages go (the plugin's log). Never given the token, except when no browser could
    /// be opened: then the address is the message.
    pub log: fn(&str),
}

impl WebUi {
    pub fn new(assets: &'static [Asset]) -> Self {
        Self { assets, launch: Launch::Browser, log: |m| eprintln!("plugin-webui: {m}") }
    }

    /// Serves the page and opens it. The page reaches `host` until the [`Session`] drops.
    /// `revision` is bumped by the plugin when the host restores a state.
    pub fn open(&self, host: Box<dyn ParamHost>, revision: Arc<Revision>) -> io::Result<Session> {
        let token = guard::new_token()?;
        let bridge = Arc::new(Bridge::new(host));
        let assets = self.assets;
        // the port is the server's, known only once it's bound: the handler reads it from here
        let port = Arc::new(std::sync::OnceLock::<u16>::new());
        let handler = {
            let (bridge, token, port) = (bridge.clone(), token.clone(), port.clone());
            Arc::new(move |req: Request| match port.get() {
                Some(&p) => answer(&req, assets, &bridge, &revision, &token, p),
                None => Response::empty(503),
            })
        };
        let server = Server::start(handler)?;
        let _ = port.set(server.port());
        let url = format!("http://127.0.0.1:{}/?k={token}", server.port());
        let session = Session { bridge, server, url };
        match self.launch {
            Launch::Browser => {
                if let Err(err) = open_in_browser(&session.url) {
                    (self.log)(&format!("could not open a browser ({err}): open {}", session.url));
                }
            }
            Launch::LogOnly => (self.log)(&format!("editor at {}", session.url)),
        }
        Ok(session)
    }
}

/// `xdg-open` through a shell that backgrounds it and exits at once, so the plugin waits for
/// nothing and leaves no thread or child of its own behind (upstream kept a thread per open to reap
/// `xdg-open`). The address is an argument, never part of the script.
fn open_in_browser(url: &str) -> io::Result<()> {
    let status = Process::new("/bin/sh")
        .args(["-c", "xdg-open \"$1\" >/dev/null 2>&1 </dev/null &", "plugin-webui", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other(format!("sh exited with {status}"))) }
}

/// An open editor. Dropping it ends the gestures the page left open, cuts the page off from the
/// host, closes every connection and joins every thread of the server, in that order. It never
/// waits on the browser: a connection mid-request is closed, not waited for.
pub struct Session {
    bridge: Arc<Bridge>,
    server: Server,
    url: String,
}

impl Session {
    /// The page's address, token included.
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn port(&self) -> u16 {
        self.server.port()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.bridge.close();
        self.server.stop();
    }
}

fn json(status: u16, value: &serde_json::Value) -> Response {
    Response::new(status, "application/json", serde_json::to_vec(value).unwrap_or_default())
}

/// Answers one request.
fn answer(req: &Request, assets: &[Asset], bridge: &Bridge, revision: &Revision, token: &str, port: u16) -> Response {
    let let_in = |need| guard::allowed(need, req.header("Host"), req.header("Origin"), req.header(TOKEN_HEADER), token, port);
    match req.path.as_str() {
        "/__webui/params" => {
            if !let_in(Need::Token) {
                return Response::empty(403);
            }
            if req.method != "GET" {
                return Response::empty(405);
            }
            // the revision first: a restore while reading then shows as a change to read again
            let rev = revision.get();
            match bridge.params() {
                Some(params) => json(200, &serde_json::json!({ "rev": rev, "params": params })),
                None => Response::empty(503),
            }
        }
        "/__webui/ipc" => {
            if !let_in(Need::Command) {
                return Response::empty(403);
            }
            if req.method != "POST" {
                return Response::empty(405);
            }
            match serde_json::from_slice::<Command>(&req.body) {
                Ok(cmd) => {
                    bridge.command(cmd, revision.get());
                    Response::empty(204)
                }
                Err(_) => Response::empty(400),
            }
        }
        path => {
            if !let_in(Need::Host) {
                return Response::empty(403);
            }
            if req.method != "GET" {
                return Response::empty(405);
            }
            match assets::find(assets, path) {
                Some((mime, bytes)) => Response::new(200, mime, bytes),
                None => Response::empty(404),
            }
        }
    }
}
