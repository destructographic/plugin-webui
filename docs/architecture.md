# plugin-webui: architecture

*Phase 0 proposal (2026-12-08), approved with changes. Updated in Phase 1 to describe what is
built. Phase 3 (2026-12-08): accepted in REAPER 7.86 (`reaper-acceptance.md`), with a final review
of the HTTP server. Upstream references are to chimera-vocal-synth `30f0e93` (see `reconnaissance.md`).*

## Scope

A small Rust library that shows a plugin's editor as a page in the user's browser. It is CHIMERA's
Linux browser editor with CHIMERA's DSP, state and frontend removed. Proof of concept: a stereo CLAP
gain plugin in REAPER on Arch x86-64.

Out of scope:
- other operating systems and other plugin formats;
- webviews, GUI toolkits, WebSockets and WASM;
- remote access and audio-to-page data;
- automatic UI generation.

## Shape

```
crates/plugin-webui/       core: HTTP server, guard, parameter bridge, assets, client.js
                           deps: serde, serde_json. No nih-plug, X11, DSP or plugin format.
crates/plugin-webui-nih/   nih-plug Editor + ParamHost over GuiContext + X11 child window
                           deps: plugin-webui, nih_plug (git de42101, no default features), x11rb
examples/gain/             the PoC CLAP plugin (Phase 2)
```

## Decisions

| # | Decision | Resolution |
|---|---|---|
| D1 | Crates | Two crates, `plugin-webui` and `plugin-webui-nih`. `cargo tree -p plugin-webui` shows only serde/serde_json. |
| D2 | Values on the wire | Normalized 0–1, plus `display` text from the host's formatter. |
| D3 | Loading the client | An explicit `<script src="/__webui/client.js">`. No HTML rewriting. |
| D4 | Asset access | Public, as upstream: any loopback client that knows the port can read the page's files. Plugin access needs the token. |
| D5 | Stale commands | A single revision counter, bumped by the adapter in `Editor::param_values_changed`, which nih-plug calls only after a state restore. See "Restores". |
| D6 | Assets | The `plugin_webui::assets!` macro (`include_bytes!`). No `build.rs`. |
| D7 | Audio → page | None. |
| D8 | Reopening | Through the host's lifecycle. Closing and reopening the plugin window opens a fresh page on a new port with a new token. There is no daemon and no tab monitoring. |
| D9 | Connections | `Connection: close`. One request per connection. |
| D10 | Polling | Every 50 ms (`setTimeout`), and once a second while lost. |
| D11 | No `xdg-open` | The URL is logged, as upstream. `$BROWSER` is not consulted (xdg-open does that itself). |
| D12 | HTTP server | **Changed from the proposal.** A ~250-line `std::net` server replaces `tiny_http`. tiny_http's accept and connection threads are detached and cannot be joined, so F2/F3 cannot be fixed on top of it (F2 reproduced: see devlog). |
| D13 | Launching the browser | `/bin/sh -c 'xdg-open "$1" … &'`. The shell exits at once, so there is no reaper thread or child process to keep, unlike upstream's thread per open. |
| D14 | X11 | Only in the adapter, as the approved decisions require. The core never sees a window. |
| D15 | Command order | **New finding (F10).** One connection per request means two in-flight POSTs can arrive reversed, for example a value after its gesture's end. The client sends commands one at a time, in order, and coalesces a value that hasn't been sent yet with a newer one for the same parameter. |

## Protocol

Every path the library owns sits under `/__webui/`. A page's own files there are never served.

| Request | Needs | Reply |
|---|---|---|
| `GET /`, `GET /<file>` | `Host: 127.0.0.1:<port>` | the file (`/` → `/index.html`), 404, 405 for other methods |
| `GET /__webui/client.js` | Host | the client |
| `GET /__webui/params` | Host + token | `{"rev":n,"params":[{id,name,value,default,steps,display}]}`. 503 once closed. |
| `POST /__webui/ipc` | Host + token + `Origin` absent or this origin | 204. 400 for anything that isn't a command (unknown fields included). |

Commands are `{"type":"param","id":"gain","value":0.73,"rev":n}` and `{"type":"paramEnd","id":"gain"}`.
The token travels in the `X-Plugin-WebUI-Token` header. The page takes it from `?k=`.

Every response carries:
- `Cache-Control: no-store`
- `Referrer-Policy: no-referrer`
- `X-Content-Type-Options: nosniff`
- `Cross-Origin-Resource-Policy: same-origin`
- `Connection: close`
- `Content-Security-Policy: default-src 'self'; img-src 'self' data:; object-src 'none';
  base-uri 'none'; form-action 'none'; frame-ancestors 'none'`. Pages therefore use script and
  style files, not inline code.

Request limits:

| Limit | Value | Response |
|---|---|---|
| Line and headers | 8 KiB | 431 |
| Body | 4 KiB | 413 |
| `Transfer-Encoding` | not accepted | 501 |
| Duplicate `Host` or `Content-Length` | refused | 403 / 400 |
| Time for a whole request | 2 s | 408 |
| Connections at once | 16 | 503 |

## Client

`/__webui/client.js` (about 150 lines, no dependencies) ports upstream's `pluginBridge.ts` and
`pluginState.ts`:

- `PluginWebUI.connect({pollMs})` returns an object with `on("params" | "connection", f)`,
  `set(id, value)` and `editing(id)`.
- A gesture begins with its first value (server side) and ends 300 ms after the last `set` (client
  side).
- A host value never overwrites a parameter being moved here: each param in the list carries
  `editing`.
- Requests time out after 2 s. After 3 s without an answer the page is told it's disconnected, and
  polling continues once a second.
- `pagehide` ends open gestures.

## Lifecycle

1. The host opens the editor window, and nih-plug calls `WebUiEditor::spawn` on the main thread.
2. `WebUi::open` creates the token, binds `127.0.0.1:0` and starts the accept thread
   (`webui-<port>-a`). It then runs `xdg-open` in the background and returns a `Session`.
3. The adapter maps the blank X11 child if the parent is X11. A failure is logged and the editor
   continues without it.
4. Each connection gets a worker (`webui-<port>-r`) that reads one request within the limits,
   answers it, and closes. The accept thread joins finished workers.
5. The host closes the window, and nih-plug drops the handle. Fields drop in order:
   1. `Session::drop`, step one, `Bridge::close`: under the bridge lock, end every open gesture and
      drop the host. A host call already under way finishes first; none starts afterwards (F1).
   2. `Session::drop`, step two, `Server::stop`: mark stopping and shut every live socket, under the
      same lock the accept thread registers sockets with. Then wake `accept` with a self-connect,
      and join the accept thread, which joins every worker. When drop returns, no thread of the
      session is running, the port refuses connections, and a client mid-request sees its
      connection closed rather than hanging (F2, F3).
   3. The child window: its X connection closes and the X server destroys the window.
6. Reopening repeats step 1 with a new port and a new token. The old tab's requests are refused,
   and it shows "disconnected".

## Threads and real-time safety

- **Host main thread:** `spawn` and drop. Drop waits only for a host call already under way and for
  workers whose sockets it has just shut. Nothing waits on the browser.
- **Accept thread and workers:** every `ParamHost` call, one at a time under the bridge mutex. The
  adapter's calls end in nih-plug's lock-free output queue plus `request_flush`, which CLAP allows
  from any non-audio thread.
- **Audio thread:** never touches the library. It does no network I/O, no HTTP waits, and takes no
  transport or bridge locks. The gain plugin's `process` reads only its parameter's smoother.

## Restores (stale-command protection)

nih-plug restores state in `Wrapper::set_state_inner` and then schedules
`Editor::param_values_changed` on the main thread (nih-plug `wrapper.rs:1782-1826`). Nothing else
calls it. The adapter bumps the revision there.
- `/params` reports the revision.
- The client stamps each value with the revision it last read.
- The bridge drops a value with an older revision.
- A `paramEnd` is never dropped, so a gesture begun before a restore still closes.

This is tested in the core (`a_value_chosen_before_a_restore_is_dropped_but_its_gesture_still_ends`)
and through the adapter (`the_editor_serves_while_open_ends_gestures_on_close_and_marks_restores`).

**Residual window (verified in nih-plug source; not observed in REAPER acceptance).** A value accepted
*before* the restore is already in nih-plug's output queue. nih-plug applies it to the parameter
when it next drains that queue, at the next `process` or `flush` (`wrapper.rs:994-1022`). If the
restore lands between the accept and the drain, the older value wins. That window is at most one
host block or flush, the same for every nih-plug editor, and can't be closed from outside nih-plug.
The REAPER checklist exercises a restore during a drag.

## Security

**Preserved from upstream:**
- loopback-only bind;
- a per-open 128-bit token from `/dev/urandom`, in the URL and then in a header, never a cookie;
- an exact `Host` match on every request;
- `no-referrer` and `no-store`;
- the token logged only when no browser could be opened.

**Added:**
- an `Origin` check on commands;
- method checks;
- bounded requests and concurrency;
- CSP, `nosniff` and `Cross-Origin-Resource-Policy`;
- constant-time token comparison;
- the reserved `/__webui/` prefix;
- duplicate `Host` headers refused;
- strict framing: a header name must be an RFC 9110 token, so it can't carry whitespace before the
  colon. Content-Length must be digits only and appear once. Transfer-Encoding is refused.

**Residual:** the token appears in `xdg-open`'s and the browser's command line, so other local
users can read it through `/proc` (S1). The page's files are public on loopback (D4).

**Shutdown residual:** `Server::stop` wakes the blocked `accept` with a loopback self-connect. If
that connect fails, `stop` waits for the next incoming connection. A connect fails only when the
host process has run out of file descriptors, and nothing would work in that state anyway. Closing
this would need a non-blocking accept with polling, or a raw `shutdown(2)` on the listener through
a new dependency. Neither is worth it here.

## Integration

```rust
use plugin_webui_nih::{WebUiEditor, plugin_webui::{assets, Asset}};

static UI: &[Asset] = assets![
    "/index.html" => "../ui/index.html",
    "/app.js" => "../ui/app.js",
    "/style.css" => "../ui/style.css",
];

impl Plugin for MyPlugin {
    fn editor(&mut self, _: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        Some(Box::new(WebUiEditor::new(self.params.clone(), UI)))
    }
    // ...
}
```

```html
<script src="/__webui/client.js"></script>
<script src="/app.js"></script>
```

```js
const ui = PluginWebUI.connect();
ui.on("params", (ps) => { /* show values whose p.editing is false */ });
slider.oninput = () => ui.set("gain", +slider.value);
```

A host other than nih-plug implements `plugin_webui::ParamHost` (four methods), calls
`WebUi::open(host, revision)`, keeps the `Session` while its editor is open, and bumps the
`Revision` on a state restore.

## The gain demonstration (`examples/gain`)

- **Plugin:**
  - nih-plug `ClapPlugin`, stereo in and out, `nih_export_clap!` only;
  - one parameter, `gain`: −60 to +12 dB, default 0, step 0.1 dB, text such as `-12.0 dB`;
  - smoothed linearly in dB over 20 ms, then converted per sample frame (`apply`, no allocation
    or locks).
- **Page:** `ui/index.html`, `style.css` and `app.js`, embedded with `assets!`. A slider, the host's
  readout, double-click for the default, and a "no answer" notice. Nothing is loaded from outside.
- **Persistence:** nih-plug's own, by parameter ID.
- **clap-validator 0.4.1-127:** 29 passed, 0 failed, with the exclusions upstream CHIMERA uses
  (`state-reproducibility-*`, `state-invalid-random`). Those fail identically for nih-plug's own
  `gain` example at the same revision:
  - The reproducibility tests do see the saved value restored. They fail because nih-plug doesn't
    send `params.rescan(VALUES)` after a load (validator `src/tests/plugin_instance/state.rs`).
  - `state-invalid-random` aborts inside nih-plug's `state.load` on a random length prefix.

  Both are nih-plug issues, not this library's.

## Attribution

- `LICENSE` is MIT for this project.
- `LICENSES/CHIMERA-MIT.txt` is CHIMERA's licence, kept unmodified.
- Every file derived from upstream starts with a comment naming its upstream file and commit.
- Dependencies: nih-plug ISC (no VST3 export, so no GPLv3 `vst3-sys`); serde, serde_json, x11rb
  and x11rb-protocol MIT/Apache-2.0; rustix Apache-2.0 WITH LLVM-exception/Apache-2.0/MIT;
  gethostname Apache-2.0. A binary distribution must carry their notices.
