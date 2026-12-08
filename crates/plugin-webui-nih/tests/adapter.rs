//! The adapter against nih-plug's own parameter types and a stand-in for its host connection.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use nih_plug::prelude::*;
use plugin_webui::{Launch, ParamHost, WebUi};
use plugin_webui_nih::{ChildWindow, NihHost, WebUiEditor};

#[derive(Params)]
struct TestParams {
    #[id = "gain"]
    gain: FloatParam,
}

fn params() -> Arc<TestParams> {
    Arc::new(TestParams { gain: FloatParam::new("Gain", 0.0, FloatRange::Linear { min: -60.0, max: 12.0 }).with_unit(" dB").with_value_to_string(formatters::v2s_f32_rounded(1)) })
}

/// Logs what the plugin asks of the host, by parameter name.
#[derive(Default)]
struct FakeContext(Mutex<Vec<String>>);

impl GuiContext for FakeContext {
    fn plugin_api(&self) -> PluginApi {
        PluginApi::Clap
    }
    fn request_resize(&self) -> bool {
        false
    }
    unsafe fn raw_begin_set_parameter(&self, param: ParamPtr) {
        self.0.lock().unwrap().push(format!("begin {}", unsafe { param.name() }));
    }
    unsafe fn raw_set_parameter_normalized(&self, param: ParamPtr, normalized: f32) {
        self.0.lock().unwrap().push(format!("set {} {normalized}", unsafe { param.name() }));
    }
    unsafe fn raw_end_set_parameter(&self, param: ParamPtr) {
        self.0.lock().unwrap().push(format!("end {}", unsafe { param.name() }));
    }
    fn get_state(&self) -> PluginState {
        unimplemented!()
    }
    fn set_state(&self, _state: PluginState) {
        unimplemented!()
    }
}

#[test]
fn the_host_sees_normalized_values_and_gives_its_own_text() {
    let ctx = Arc::new(FakeContext::default());
    let host = NihHost::new(params(), ctx.clone());
    let p = host.params();
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].id.as_str(), p[0].name.as_str(), p[0].steps), ("gain", "Gain", None));
    assert!((p[0].value - 60.0 / 72.0).abs() < 1e-6 && (p[0].default - p[0].value).abs() < 1e-6);
    assert_eq!(p[0].display, "0.0 dB");

    host.begin("gain");
    host.set("gain", 0.25);
    host.end("gain");
    // a parameter the plugin doesn't have reaches nothing
    host.begin("nope");
    host.set("nope", 0.5);
    host.end("nope");
    assert_eq!(*ctx.0.lock().unwrap(), ["begin Gain", "set Gain 0.25", "end Gain"]);
}

static URL: Mutex<String> = Mutex::new(String::new());

fn request(port: u16, req: String) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn the_editor_serves_while_open_ends_gestures_on_close_and_marks_restores() {
    let ui = WebUi { launch: Launch::LogOnly, log: |m| *URL.lock().unwrap() = m.to_owned(), ..WebUi::new(&[]) };
    let editor = WebUiEditor::with_ui(params(), ui);
    let ctx = Arc::new(FakeContext::default());
    // no X11 parent here: no child window
    let handle = editor.spawn(ParentWindowHandle::Win32Hwnd(std::ptr::null_mut()), ctx.clone());
    let url = URL.lock().unwrap().trim_start_matches("editor at ").to_owned();
    let (addr, token) = url.trim_start_matches("http://").split_once("/?k=").unwrap();
    let port: u16 = addr.split(':').nth(1).unwrap().parse().unwrap();
    let get = || request(port, format!("GET /__webui/params HTTP/1.1\r\nHost: {addr}\r\nX-Plugin-WebUI-Token: {token}\r\n\r\n"));
    let post = |body: &str| request(port, format!("POST /__webui/ipc HTTP/1.1\r\nHost: {addr}\r\nX-Plugin-WebUI-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}", body.len()));

    assert!(get().contains(r#""rev":0"#));
    assert!(get().contains(r#""display":"0.0 dB""#));
    post(r#"{"type":"param","id":"gain","value":0.5,"rev":0}"#);
    // the host restores a state: the page's next value from before it is dropped
    editor.param_values_changed();
    post(r#"{"type":"param","id":"gain","value":0.9,"rev":0}"#);
    assert!(get().contains(r#""rev":1"#));
    // the window closes with the gesture open
    drop(handle);
    assert_eq!(*ctx.0.lock().unwrap(), ["begin Gain", "set Gain 0.5", "end Gain"]);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

    // and opens again, on another session
    let again = editor.spawn(ParentWindowHandle::Win32Hwnd(std::ptr::null_mut()), ctx);
    assert_ne!(*URL.lock().unwrap(), format!("editor at {url}"));
    drop(again);
}

/// Upstream's `the_x11_editor_maps_and_removes_its_child`, as is.
#[test]
#[ignore = "needs an X display: run under xvfb-run"]
fn the_x11_child_is_mapped_and_removed() {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, MapState, WindowClass};
    use x11rb::rust_connection::RustConnection;
    use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT};

    let (conn, screen) = RustConnection::connect(None).expect("an X display");
    let root = conn.setup().roots[screen].root;
    let window = || {
        let w = conn.generate_id().unwrap();
        conn.create_window(COPY_DEPTH_FROM_PARENT, w, root, 0, 0, 400, 100, 0, WindowClass::INPUT_OUTPUT, COPY_FROM_PARENT, &CreateWindowAux::new()).unwrap().check().unwrap();
        w
    };
    let children = |w| conn.query_tree(w).unwrap().reply().unwrap().children;

    let parent = window();
    let child = ChildWindow::new(parent).expect("a child window");
    assert_eq!(children(parent), [child.window]);
    let map = conn.get_window_attributes(child.window).unwrap().reply().unwrap().map_state;
    assert_ne!(map, MapState::UNMAPPED);
    drop(child);
    let mut left = children(parent);
    for _ in 0..100 {
        if left.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        left = children(parent);
    }
    assert!(left.is_empty(), "{left:?}");

    // a parent already gone is an error to log, not the end of the process (Xlib's would be)
    let gone = window();
    conn.destroy_window(gone).unwrap().check().unwrap();
    assert!(ChildWindow::new(gone).is_err());
}
