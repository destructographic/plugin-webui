// Derived from chimera-vocal-synth (MIT, (c) 2026 Jameson Hodge), crates/chimera-plugin/src/bridge.rs
// (`ParamHost`, the gesture bookkeeping in `Bridge::command` and `Bridge::close`) and
// crates/chimera-plugin/src/browser.rs (`Gate`) @ 30f0e93.

//! What the page can ask of the host: parameters and their gestures, nothing else.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

/// A parameter as the page sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ParamInfo {
    pub id: String,
    pub name: String,
    /// 0 to 1
    pub value: f32,
    /// 0 to 1
    pub default: f32,
    /// number of steps for a discrete parameter
    pub steps: Option<u32>,
    /// the host's text for the value, unit included
    pub display: String,
}

/// The host, as the page reaches it. Called from the library's own threads, one call at a time,
/// never from the audio thread, and never once the editor's [`crate::Session`] has been dropped.
pub trait ParamHost: Send {
    fn begin(&self, id: &str);
    /// `value` is normalized, 0 to 1.
    fn set(&self, id: &str, value: f32);
    fn end(&self, id: &str);
    fn params(&self) -> Vec<ParamInfo>;
}

/// Bumped when the host restores a state. A value the page chose before it saw the restore is for a
/// project that's gone, so it's dropped (upstream `bridge.rs:129-136,316-351`, for parameters only).
#[derive(Debug, Default)]
pub struct Revision(AtomicU32);

impl Revision {
    pub fn bump(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
    pub fn get(&self) -> u32 {
        self.0.load(Ordering::Acquire)
    }
}

/// A command from the page.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Command {
    /// A parameter moved: the gesture begins with its first value. `rev` is the [`Revision`] the
    /// page last read.
    Param { id: String, value: f32, rev: u32 },
    ParamEnd { id: String },
}

/// Gestures open at once, at most: a page can't grow the list without bound.
const MAX_OPEN: usize = 64;

struct Inner {
    /// `None` once closed: nothing more reaches the host
    host: Option<Box<dyn ParamHost>>,
    /// parameters with a gesture open, to end if the page can't
    open: Vec<String>,
}

/// The host behind one lock with the gestures it has open, so closing ends them and cuts the host
/// off in one step. Upstream ended the gestures, then closed its gate: a value handled in between
/// opened a gesture nothing ever ended (finding F1).
pub struct Bridge {
    inner: Mutex<Inner>,
}

impl Bridge {
    pub fn new(host: Box<dyn ParamHost>) -> Self {
        Self { inner: Mutex::new(Inner { host: Some(host), open: Vec::new() }) }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every parameter, or `None` once closed.
    pub fn params(&self) -> Option<Vec<ParamInfo>> {
        self.lock().host.as_ref().map(|h| h.params())
    }

    /// Carries out a command. `current` is the revision now.
    pub fn command(&self, cmd: Command, current: u32) {
        let mut inner = self.lock();
        let Inner { host, open } = &mut *inner;
        let Some(host) = host.as_ref() else { return };
        match cmd {
            Command::Param { id, value, rev } => {
                if rev != current || !value.is_finite() {
                    return;
                }
                if !open.contains(&id) {
                    if open.len() >= MAX_OPEN {
                        return;
                    }
                    host.begin(&id);
                    open.push(id.clone());
                }
                host.set(&id, value.clamp(0.0, 1.0));
            }
            // a gesture opened before a restore still has to close
            Command::ParamEnd { id } => {
                if let Some(i) = open.iter().position(|x| *x == id) {
                    open.remove(i);
                    host.end(&id);
                }
            }
        }
    }

    /// The editor closed: end what the page no longer can (its timers die with it, and clap-wrapper's
    /// VST3 layer ignores automation on a parameter whose gesture never ended), then let go of the
    /// host. Waits for a call already under way; none starts afterwards.
    pub fn close(&self) {
        let mut inner = self.lock();
        if let Some(host) = inner.host.take() {
            for id in std::mem::take(&mut inner.open) {
                host.end(&id);
            }
        }
    }
}
