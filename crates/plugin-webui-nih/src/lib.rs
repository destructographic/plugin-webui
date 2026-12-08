// Derived from chimera-vocal-synth (MIT, (c) 2026 Jameson Hodge), crates/chimera-plugin/src/browser.rs
// (`BrowserEditor`, `ChildWindow` and its test) and crates/chimera-plugin/src/bridge.rs (`GuiHost`)
// @ 30f0e93.

//! [`plugin_webui`] as a nih-plug [`Editor`] on Linux. Opening the host's editor window serves the
//! page and opens it in the browser; closing it ends the session. Opening the window again opens
//! the page again, on a new port with a new token.
//!
//! The host's own window stays small, with a blank X11 child in it: Bitwig (6.1.7, at least)
//! destroys an editor after a second if its parent gets no child window (upstream #158). REAPER
//! doesn't need it.

use std::any::Any;
use std::sync::Arc;

use nih_plug::prelude::*;
use plugin_webui::{ParamHost, ParamInfo, Revision, WebUi};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, Window, WindowClass};
use x11rb::rust_connection::RustConnection;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT};

pub use plugin_webui;

/// The host's window, which only has to be there to be closed (logical pixels).
pub const WINDOW: (u32, u32) = (360, 60);

/// Messages to nih-plug's log.
pub fn log(message: &str) {
    nih_log!("plugin-webui: {message}");
}

/// [`ParamHost`] through nih-plug's connection to the host. nih-plug queues each change on a
/// lock-free queue and asks the host to flush it, which CLAP allows from any thread but the audio
/// thread (`clap_host_params.request_flush`, `[thread-safe,!audio-thread]`).
pub struct NihHost {
    context: Arc<dyn GuiContext>,
    params: Vec<(String, ParamPtr)>,
    /// `params`' pointers point into this
    _owner: Arc<dyn Params>,
}

impl NihHost {
    pub fn new(params: Arc<dyn Params>, context: Arc<dyn GuiContext>) -> Self {
        let list = params.param_map().into_iter().map(|(id, ptr, _group)| (id, ptr)).collect();
        Self { context, params: list, _owner: params }
    }

    fn find(&self, id: &str) -> Option<ParamPtr> {
        self.params.iter().find(|(i, _)| i == id).map(|(_, p)| *p)
    }
}

impl ParamHost for NihHost {
    fn begin(&self, id: &str) {
        if let Some(p) = self.find(id) {
            // SAFETY: `_owner` keeps the parameter alive
            unsafe { self.context.raw_begin_set_parameter(p) };
        }
    }
    fn set(&self, id: &str, value: f32) {
        if let Some(p) = self.find(id) {
            // SAFETY: `_owner` keeps the parameter alive
            unsafe { self.context.raw_set_parameter_normalized(p, value) };
        }
    }
    fn end(&self, id: &str) {
        if let Some(p) = self.find(id) {
            // SAFETY: `_owner` keeps the parameter alive
            unsafe { self.context.raw_end_set_parameter(p) };
        }
    }
    fn params(&self) -> Vec<ParamInfo> {
        self.params
            .iter()
            .map(|(id, p)| {
                // SAFETY: `_owner` keeps the parameters alive
                unsafe {
                    let value = p.unmodulated_normalized_value();
                    ParamInfo {
                        id: id.clone(),
                        name: p.name().to_owned(),
                        value,
                        default: p.default_normalized_value(),
                        steps: p.step_count().map(|s| s as u32),
                        display: p.normalized_value_to_string(value, true),
                    }
                }
            })
            .collect()
    }
}

/// A nih-plug editor that is a page in the browser.
pub struct WebUiEditor {
    ui: WebUi,
    params: Arc<dyn Params>,
    revision: Arc<Revision>,
}

impl WebUiEditor {
    /// The page from these files, opened in the browser, with messages in nih-plug's log.
    pub fn new(params: Arc<dyn Params>, assets: &'static [plugin_webui::Asset]) -> Self {
        Self::with_ui(params, WebUi { log, ..WebUi::new(assets) })
    }

    pub fn with_ui(params: Arc<dyn Params>, ui: WebUi) -> Self {
        Self { ui, params, revision: Arc::default() }
    }
}

/// The open editor. Fields drop in order: the session first (gestures end, the server stops and its
/// threads are joined), then the child window.
struct Open {
    _session: plugin_webui::Session,
    _child: Option<ChildWindow>,
}

impl Editor for WebUiEditor {
    fn spawn(&self, parent: ParentWindowHandle, context: Arc<dyn GuiContext>) -> Box<dyn Any + Send> {
        let host = Box::new(NihHost::new(self.params.clone(), context));
        let session = match self.ui.open(host, self.revision.clone()) {
            Ok(s) => s,
            Err(err) => {
                nih_error!("plugin-webui: could not serve the editor: {err}");
                return Box::new(());
            }
        };
        let child = match parent {
            ParentWindowHandle::X11Window(window) => ChildWindow::new(window).map_err(|err| nih_error!("plugin-webui: no window in the host's ({err}): it may close the editor")).ok(),
            _ => None,
        };
        Box::new(Open { _session: session, _child: child })
    }

    fn size(&self) -> (u32, u32) {
        WINDOW
    }

    fn set_scale_factor(&self, _factor: f32) -> bool {
        false
    }

    // The page polls the parameters, so a host-side change needs no push.
    fn param_value_changed(&self, _id: &str, _normalized_value: f32) {}
    fn param_modulation_changed(&self, _id: &str, _modulation_offset: f32) {}

    /// nih-plug calls this only after restoring a state (`Wrapper::set_state_inner`): values the
    /// page chose before it has read the restored ones are dropped from now on.
    fn param_values_changed(&self) {
        self.revision.bump();
    }
}

/// A blank window in the host's. Its own connection, so dropping it (closing that) makes the X
/// server destroy the window, and each request is checked: an error is ours to log, where Xlib's
/// default handler would exit the process, the DAW.
pub struct ChildWindow {
    _conn: RustConnection,
    pub window: Window,
}

impl ChildWindow {
    pub fn new(parent: Window) -> Result<Self, Box<dyn std::error::Error>> {
        let (conn, _) = RustConnection::connect(None)?;
        let window = conn.generate_id()?;
        let aux = CreateWindowAux::new().background_pixel(0x0012_1417);
        conn.create_window(COPY_DEPTH_FROM_PARENT, window, parent, 0, 0, WINDOW.0 as u16, WINDOW.1 as u16, 0, WindowClass::INPUT_OUTPUT, COPY_FROM_PARENT, &aux)?.check()?;
        conn.map_window(window)?.check()?;
        Ok(Self { _conn: conn, window })
    }
}
