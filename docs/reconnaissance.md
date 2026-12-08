# Phase 0: CHIMERA browser-editor reconnaissance

*2026-12-08. Static source review only. Nothing was built or run; see "Verification status".*

## Upstream pinned

| Item | Value |
|---|---|
| Repository | https://github.com/jamesondh/chimera-vocal-synth |
| Commit | `30f0e9377bfe58ef5c90a3efe5e08bbfd3eb04ef` (2026-12-06, merge of PR #194) |
| Local clone | `~/projects/chimera-vocal-synth` (unmodified) |
| Licence | MIT, "Copyright (c) 2026 Jameson Hodge" (`LICENSE`) |
| nih-plug (as pinned upstream) | `de421011f41a6d10fc8c7a6084e4f4dee0143683` (2026-09-03) |

All `file:line` references below are at that commit. Paths without a prefix are in
`crates/chimera-plugin/`. Permalink form:
`https://github.com/jamesondh/chimera-vocal-synth/blob/30f0e9377bfe58ef5c90a3efe5e08bbfd3eb04ef/<path>#L<n>`.

History of the Linux editor (`git log -- src/browser.rs src/http.rs`):

| Commit | Date | Change |
|---|---|---|
| `1da222c` | 2026-11-12 | First browser editor: tiny_http on 127.0.0.1, `xdg-open`, token, Host check |
| `af6a322` | 2026-11-12 | Review fixes: token moved from a cookie to a header, close stops waiting on the server thread (the `Gate`), first request has no timeout |
| `14d21c9` | 2026-11-23 | Bitwig #158: blank X11 child window (via Xlib/x11-dl) |
| `a220fea` | 2026-11-23 | Child window through x11rb instead of Xlib: an asynchronous X error at `XCloseDisplay` exited the DAW |

No later commit touches these files.

## 1. Architecture and lifecycle

The Linux editor uses no webview. The page runs in the user's default browser. The plugin runs a
small HTTP server for as long as the host's editor window is open
(`src/browser.rs:1-4`, `docs/plugin.md:59-99`).

Components:

| Piece | File | Role |
|---|---|---|
| `BrowserEditor` | `src/browser.rs:27-36,123-179` | nih-plug `Editor` impl. Its `spawn` starts everything. |
| `Open` | `src/browser.rs:106-121` | The editor handle that nih-plug holds. Dropping it closes the session. |
| `Gate` / `Gated` | `src/browser.rs:53-83` | `Mutex<Option<GuiHost>>`. The server thread reaches the host only through it. |
| `ChildWindow` | `src/browser.rs:85-104` | Blank X11 child in the host's parent window, on its own x11rb connection |
| `allowed()` / `new_token()` | `src/browser.rs:38-51` | Request authorisation, 128-bit token from `/dev/urandom` |
| `answer()` / `IPC_SHIM` | `src/http.rs:1-38` | Dispatches requests: `/ipc` goes to `Bridge::command`, everything else to `Bridge::request`, and a shim is injected into `/` |
| `Bridge` | `src/bridge.rs:181-517` | Transport-agnostic request and command handling. Shared with the macOS and Windows webviews. |
| `ParamHost` / `GuiHost` | `src/bridge.rs:74-127` | Trait for "talk to the host" and its nih-plug `GuiContext` implementation |
| Asset table | `build.rs`, `src/bridge.rs:25,224-236` | `dist/` embedded via a generated `include_bytes!` table |
| Page side | `src/ui/pluginState.ts`, `src/audio/pluginBridge.ts` | Polling, timeouts, token header, gesture timer |

Lifecycle, from opening the host window to closing it:

1. Host calls CLAP `gui.create` / `gui.set_parent`. nih-plug calls `Editor::spawn(parent, context)` on
   the main thread (nih-plug `src/wrapper/clap/wrapper.rs:2768-2783`).
2. `spawn` wraps `GuiHost::new(params, context)` in a `Gate` and builds a `Bridge` whose
   `ParamHost` is `Gated(gate)` (`src/browser.rs:125-126`).
3. It binds `tiny_http::Server::http("127.0.0.1:0")`, so the kernel picks the port. On failure it logs
   and returns `Box::new(())`, which leaves an editor with nothing behind it (`:127-133`).
4. It reads the port, generates the token, and builds `http://127.0.0.1:{port}/?k={token}` (`:134-135`).
5. It spawns one detached server thread that loops over `incoming_requests()`. For each request it
   checks `allowed()` (403 otherwise), then calls `answer()` with the extra header
   `Referrer-Policy: no-referrer` (`:138-153`).
6. It runs `xdg-open <url>`, and a detached thread `wait()`s on the child so it doesn't become a
   zombie. If that fails, it logs the URL so the user can open it by hand (`:155-159`).
7. If the parent is `ParentWindowHandle::X11Window`, it maps a blank 360×60 child window in it.
   Failure is logged, not fatal (`:160-163`).
8. It returns `Open { bridge, gate, server, _child }`. `size()` is a fixed `(360, 60)`, and
   `set_scale_factor` returns false (`:167-173`).
9. Page boot (`src/ui/pluginState.ts:196-205`): `GET /state` with no timeout, then a
   `requestAnimationFrame` poll loop. `/poll` runs every frame and `/params` every 3rd frame
   (`:16,171`).
10. Host calls `gui.destroy` and nih-plug drops `Open` (`wrapper.rs:2659-2661`). `Drop` ends open
    gestures through the still-open gate, sets the gate to `None`, and calls `server.unblock()`
    (`src/browser.rs:114-121`). The server thread is **not** joined. Dropping `_child` closes its
    X connection, and the X server then destroys the window.
11. Page side: requests time out after 2 s. After 3 s without an answer the page shows "No answer
    from the plugin. Open its window again." and retries once a second (`pluginState.ts:19-25,
    176-193`).

## 2. Minimum extraction set

The browser editor itself is small: browser.rs and http.rs together are 287 lines, about 150 without
tests and comments. Most of bridge.rs is CHIMERA-specific.

| Upstream | Reuse | What to take |
|---|---|---|
| `src/browser.rs` | **Most of it** | `allowed`, `new_token`, `Gate`/`Gated`, `ChildWindow`, `Open` + `Drop`, the `spawn` body, `xdg-open` launch, tests (`:181-249`) |
| `src/http.rs` | **All of it, adapted** | `header`, the `answer` dispatch, the shim idea (see §8) |
| `src/bridge.rs` | **Small part** | `ParamHost` trait (`:75-87`, minus `grip`/`edit`/`tick`), `GuiHost` (`:90-127`), `Reply` (`:169-179`), the gesture bookkeeping in `command` (`:321-339`) and `close` (`:511-514`), `is_asset`/`asset` (`:224-236`) |
| `build.rs` | **Optional** | `mime()` table (`:19-33`). The `dist/` walker is not needed for hand-written assets. |
| `src/audio/pluginBridge.ts` | **Port to plain JS** | `setParam` gesture timer (`:27-59`) |
| `src/ui/pluginState.ts` | **Port to plain JS** | `request` with timeout (`:46-59`), loop + LOST handling (`:174-193`) |
| `examples/ui_harness.rs` | **Pattern only** | A fake `ParamHost` that logs gestures (`:18-41`) is a good test double |

Functions needed, with external dependencies:

- `tiny_http` 0.12: `Server::http`, `server_addr`, `incoming_requests`, `unblock`, `Request::{url,
  headers, as_reader, respond}`, `Response::{from_data, empty, with_header, with_status_code}`.
- `x11rb` 0.13: `RustConnection::connect`, `generate_id`, `create_window`, `map_window`, `.check()`.
- `serde` + `serde_json`: command parsing and JSON replies.
- `std::process::Command` (`xdg-open`), `/dev/urandom`.
- nih-plug (adapter only): `Editor`, `ParentWindowHandle`, `GuiContext::raw_{begin_set,
  set_parameter_normalized, end_set}_parameter`, `Params::param_map`, `ParamPtr`.

## 3. Reusable infrastructure vs CHIMERA-specific code

**Reusable (DSP-agnostic):** server lifecycle, token and Host guard, asset serving,
`Referrer-Policy`/`no-store` headers, gesture open/close bookkeeping, `Gate`, X11 child window,
`xdg-open`, the page's timeout and "lost" logic, and the gesture idle timer.

**CHIMERA-specific, to leave behind:**

- `Bridge`'s `Arc<ChimeraParams>` and `Arc<Shared>` fields, and all of `/poll` (binary telemetry,
  25-scalar header, scope samples: `bridge.rs:29-36,261-313`), `/state`, `/syllables`, `/speech*`.
- The `Command` variants other than `Param`/`ParamEnd` (`bridge.rs:140-166`) and `apply()`
  (`:354-508`).
- The restore boundary: `Envelope.rev` and `Shared::revision`/`transaction()` (`bridge.rs:129-136,
  316-351`; `core.rs:354,398-400,521-536`). This guards CHIMERA's non-parameter `#[persist]`
  `Settings`. A parameters-only library doesn't need it. See open decision D5.
- `close()`'s `shared.clear_ui_keys()` (`bridge.rs:515`). On-screen MIDI keys are a CHIMERA feature.
- `GripAction`/`EditAction`, window sizing and zoom (`bridge.rs:38-72`, `editor/*`). These are webview-only.
- `IN_BROWSER` class (`browser.rs:24-25`), `NOT_BUILT` page (`bridge.rs:27`), and `build.rs`'s
  exclusions for CHIMERA's `dist/`.
- `clap-wrapper` (VST3/AUv2), `wry`, `flate2`, `raw-window-handle`, and the macOS/Windows deps
  (`Cargo.toml:15-16,22-32`).

The seam already exists upstream. `Bridge` takes a `Box<dyn ParamHost>`, and
`examples/ui_harness.rs` runs the same HTTP path with a fake host and no nih-plug editor. That is
strong evidence that the core can run without nih-plug (§9).

## 4. Protocol, parameter sync, automation and gestures

**Transport.** Plain HTTP/1.1 on `127.0.0.1:<ephemeral>`. Pull only. There are no WebSockets and no SSE.

| Request | Auth | Handler | Reply |
|---|---|---|---|
| `GET /`, `GET /<asset>` | Host header only | `Bridge::asset` | Embedded file. `/` → `/index.html`, with the shim injected after the first literal `<head>` (`http.rs:30-32`). 404 for unknown paths. |
| `POST /ipc` | Host + token | `Bridge::command` | `204` always. Bad JSON is silently ignored (`bridge.rs:315-317`). |
| `GET /params` | Host + token | `host.values()` | JSON `{id: plain}` |
| `GET /poll`, `/state`, … | Host + token | CHIMERA-specific | — |

All replies carry `Content-Type`, `Cache-Control: no-store` (`http.rs:33`), and on Linux also
`Referrer-Policy: no-referrer` (`browser.rs:150`). The HTTP method is not checked: a `GET /ipc` is
handled like a POST with an empty body.

**Commands** (JSON, `bridge.rs:131-166`): `{"rev":N,"type":"param","id":"gain","value":<plain>}`
and `{"rev":N,"type":"paramEnd","id":"gain"}`. Values are *plain* units, and `GuiHost::set`
converts them with `ParamPtr::preview_normalized` (`bridge.rs:111-116`). The page hard-codes the
ranges it needs (`pluginBridge.ts:22-25`, gain −30…+12 dB).

**Gestures.**
- Page: `setParam` starts or extends a 300 ms idle timer per id, and sends `paramEnd` when it fires
  (`pluginBridge.ts:27-54`). Controls stay unaware of gestures.
- Rust: the first `param` for an id that has no open gesture calls `host.begin(id)` and records it.
  Every `param` calls `host.set`. `paramEnd` calls `host.end` only if one is open (`bridge.rs:321-339`).
- Close: `Bridge::close` ends every open gesture (`bridge.rs:511-514`), because the page's timer dies
  with the window and "clap-wrapper's VST3 layer ignores automation on a parameter whose gesture is
  open" (`bridge.rs:185-187`, `docs/plugin.md:250-253`).
- A stale `param` from before a state restore is dropped, but a stale `paramEnd` still closes
  (`bridge.rs:320-339`).

**Host → page.** `Editor::param_value_changed` etc. are no-ops (`browser.rs:175-178`). The page
polls `/params` about 20 times a second and skips ids with a gesture open locally (`pluginState.ts:
90-108`, `gestureOpen`). Values are *unmodulated* plain values (`bridge.rs:123-126`), so host
automation shows up and CLAP modulation does not.

**What nih-plug does with them (verified in nih-plug source).** `raw_begin_set_parameter`,
`raw_set_parameter_normalized` and `raw_end_set_parameter` push an `OutputParamEvent` onto a
lock-free `ArrayQueue` of capacity 2048 and call `clap_host_params.request_flush()`
(`nih-plug src/wrapper/clap/context.rs:141-230`, `wrapper.rs:101,775-787`). The CLAP spec marks
`request_flush` `[thread-safe,!audio-thread]` (clap `include/clap/ext/params.h:380-381`, `main` branch as fetched 2026-12-08). The parameter's own value
changes only when the host flushes or processes, so a `/params` read right after a `set` can return
the old value. The local gesture guard hides that.

## 5. Threading, real-time safety, shutdown, isolation, errors

**Threads** (`docs/plugin.md:84-86`):
- Host main thread: `spawn`, `Drop for Open`.
- One server thread per open editor: every `Bridge` call, and so every `GuiContext` call. Upstream
  argues this matches nih-plug's own Linux editors, which call `GuiContext` from baseview's window
  thread.
- Inside tiny_http (verified in the 0.12.0 source, `lib.rs:286-350`): one accept thread plus a
  `TaskPool` thread per open connection. Each connection thread reads requests and pushes them to a
  queue that the server thread pops.
- One short-lived thread per `xdg-open` to reap it.

**Real-time safety.** The browser path never runs on the audio thread. The only audio-thread
contact is through nih-plug's lock-free output-event queue and parameter atomics. CHIMERA's own
`Shared` audio-thread design (`try_lock`, no frees on the audio thread: `docs/plugin.md:114-131`)
belongs to the telemetry and commands that this library drops. For a gain plugin, real-time safety
reduces to "the editor never touches `process`".

**Shutdown.**
- `Drop for Open` doesn't join the server thread, by design: a half-sent request could block it, and
  the host's GUI thread with it (`browser.rs:53-54`, commit `af6a322`). The gate guarantees that no
  host call happens after drop returns.
- `unblock()` pushes an `Unblock` control message, so `incoming_requests()` returns `None` and the
  loop ends (tiny_http `util/messages_queue.rs:37-57`, `lib.rs:414-419`). The last `Arc<Server>`
  then drops. `Server::drop` sets `close` and connects to itself to wake the accept thread
  (`lib.rs:421-436`).

**Multi-instance isolation.**
- Each instance and each open gets its own port, token, server, thread and gate. Different ports are
  different browser origins, so `localStorage` etc. are separate too.
- The token is sent as a header, not a cookie, because cookies ignore ports (`browser.rs:38-41`,
  commit `af6a322`).
- After a reopen the old tab's port is dead, and it shows "No answer".
- nih-plug allows one editor per instance (`editor_handle` mutex, `wrapper.rs:2646-2664`).

**Error handling.**
- A bind failure or token failure (`/dev/urandom` unreadable) gives an empty editor and a log line.
  The token failure is *silent* (`browser.rs:134`, `else { return Box::new(()) }` without logging).
- A failed `xdg-open` logs the URL.
- An X11 failure is logged, and the editor continues without a child.
- Poisoned mutexes are recovered with `into_inner` throughout.
- JSON errors are ignored.
- Workspace `[profile.plugin] panic = "unwind"` (root `Cargo.toml:18-21`): a panic in the server
  thread kills that thread only.

## 6. Security mechanisms (all must be preserved)

1. **Loopback bind only:** `127.0.0.1:0` (`browser.rs:127`). No IPv6, no `0.0.0.0`.
2. **Per-open 128-bit random token** from `/dev/urandom` (`browser.rs:46-51`), passed in the URL query
   `?k=`.
3. **Token as a custom header** `X-Chimera-Token`, not a cookie (`browser.rs:38-43`,
   `http.rs:11`, `pluginState.ts:46-48`). A custom header also forces a CORS preflight on
   cross-origin requests, and the server never answers that preflight. So another origin cannot
   send authenticated requests, and cannot read replies.
4. **Host header must equal `127.0.0.1:<port>` exactly** (`browser.rs:43`). This defeats DNS
   rebinding. It applies to *all* requests, assets included (tests `browser.rs:239-248`).
5. **Assets public, everything else token-gated** (`Bridge::is_asset`, `bridge.rs:224-227`). The
   page's files are public open-source code. That rule needs re-thinking for closed-source UIs
   (open decision D4).
6. **`Referrer-Policy: no-referrer`**, so the token-bearing URL never leaks as a referrer
   (`browser.rs:149-150`).
7. **`Cache-Control: no-store`** on everything (`http.rs:33`).
8. **Token never logged**, except in the "could not open a browser" message, where printing it is
   the point (commit `af6a322`).

Gaps and flaws (inferred from the code, not exploited):

- **S1:** The token travels on `xdg-open`'s and the browser's command line. `/proc/<pid>/cmdline` is
  world-readable unless `hidepid` is set, so another local user could read it and connect to
  loopback. That matters only on multi-user hosts. It also lands in browser history, but it dies with
  the session.
- **S2:** There is no CSP, `X-Content-Type-Options` or `frame-ancestors`. Clickjacking needs the token,
  so the risk is low. The inline shim stops a strict `script-src 'self'`.
- **S3:** There is no request body limit on `/ipc` (`http.rs:22-23`). That is authenticated only, but
  unbounded.
- **S4:** The token comparison is not constant-time (`sent == Some(token)`). This is negligible over
  loopback HTTP.
- **S5:** No method or `Origin` checks. The header token already blocks CSRF. An `Origin` check
  would be cheap defence in depth.

## 7. Host window requirements and the X11 child

- **Why there is no webview in the host window** (`docs/plugin.md:66-71`, commit `1da222c`):
  WebKitGTK needs a GTK main loop on its thread. REAPER runs GTK and Bitwig doesn't, and nih-plug
  gives an editor no timer. A plugin-owned GTK thread would share a process with REAPER's GTK. A
  helper process would mean another binary, WebKitGTK as a user dependency, and X11 only. A browser
  needs none of that and works under Wayland.
- **Why there is a child window at all** (`browser.rs:85-88`, `docs/plugin.md:73-78`, commit
  `14d21c9`): Bitwig 6.1.7 calls `gui.destroy` about 1.0 s after `set_parent` when the parent window
  has no child, which stops the server. REAPER keeps a childless editor, so REAPER alone does not need
  it. Upstream verified this in both hosts.
- **Why x11rb, not Xlib** (commit `a220fea`): Xlib queues requests and reports a `BadWindow`
  asynchronously, at `XCloseDisplay`. Its default error handler calls `exit()`, which kills the DAW.
  x11rb is pure Rust (no libX11 or libxcb link), and `.check()` turns each error into a `Result`.
- **Why a separate connection:** dropping it makes the X server destroy the window. That avoids an
  explicit `DestroyWindow` on a window the host may already have destroyed with its parent. The
  connection uses `$DISPLAY`/`$XAUTHORITY`, as nih-plug's own editors do.
- **Wayland:** nih-plug only offers X11 parents on Linux, so the host window is XWayland. With no
  X display there is no child, and in Bitwig the editor closes.
- **Fixed 360×60**, black background, nothing drawn, no input handling, no HiDPI scaling.

## 8. Frontend assets without WASM, React, Vite or Node

- The embedding mechanism is plain Rust: `build.rs` walks `../../dist` and writes
  `pub static ASSETS: &[(&str, &str, &[u8])]` of `include_bytes!` entries plus a MIME table
  (`build.rs:19-54`). `bridge.rs:25` `include!`s it. Nothing in that mechanism needs Node. Only
  CHIMERA's `dist/` comes from Vite.
- For hand-written HTML/CSS/JS a `build.rs` is optional: a static table of
  `include_bytes!("../ui/index.html")` entries does the same job without one.
- The coupling between the page and the plugin is only:
  1. the token from `location.search`;
  2. the custom header on every fetch;
  3. `window.ipc.postMessage(json)`, which the inline shim (`http.rs:11`) turns into
     `fetch('/ipc', {method:'POST', keepalive:true, ...})`.

  `window.ipc` exists only to imitate wry's webview API, so that the same React bundle runs in
  WKWebView, WebView2 and a browser. A Linux-only browser library doesn't need that compatibility.
- Shim injection relies on a literal lowercase `<head>` in `index.html` (`http.rs:31`), and
  `String::from_utf8_lossy` rewrites the page bytes. Both are fragile.

## 9. Independence from nih-plug

Yes, the core can drop nih-plug. Every nih-plug touchpoint is in two places:

- **`GuiHost`** (`bridge.rs:89-127`): `Arc<dyn GuiContext>` + `param_map()` →
  `HashMap<String, ParamPtr>`. It needs `unsafe` because `ParamPtr` is raw, and the `Arc<Params>`
  keeps it valid.
- **`BrowserEditor`** (`browser.rs:27-36,123-179`): `impl Editor`, `ParentWindowHandle::X11Window`,
  `nih_error!`.

Everything else needs only `&str` ids, `f32` values and a `u32` X window id. `examples/ui_harness.rs`
already shows the core running against a non-nih host. A gain-plugin adapter is roughly
`impl ParamHost for NihHost` (about 40 lines) plus `impl Editor` (about 30 lines).

## 10. Licensing and attribution

| Component | Licence | Obligation |
|---|---|---|
| CHIMERA code (browser.rs, http.rs, parts of bridge.rs, TS logic) | MIT © 2026 Jameson Hodge | Keep the copyright and permission notice in copies or substantial portions: a `LICENSE-CHIMERA` / NOTICE file plus per-file attribution headers |
| nih-plug core (`nih_export_clap!`, `Editor`, `GuiContext`) | ISC | Notice in binary distributions. **Do not use `nih_export_vst3!`**: it pulls in GPLv3 `vst3-sys` (nih-plug README "Licensing"). CHIMERA uses `default-features = false` (`Cargo.toml:14`). |
| tiny_http 0.12.0 | MIT OR Apache-2.0 | Notice |
| ↳ ascii 1.1.0, chunked_transfer 1.5.0, httpdate 1.0.3, log 0.4 | MIT OR Apache-2.0 | Notice |
| x11rb 0.13.2, x11rb-protocol | MIT OR Apache-2.0 | Notice |
| ↳ gethostname 1.1.0 | **Apache-2.0 only** (crates.io, latest) | Apache NOTICE handling, which is compatible |
| ↳ rustix 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | Notice |
| serde, serde_json | MIT OR Apache-2.0 | Notice |

The licences were checked from the crate manifests (tiny_http, x11rb) and the crates.io API (the
others) on 2026-12-08. Transitive licences should be re-checked with `cargo deny`/`cargo about` once
a lockfile exists. None of them is copyleft.

## Flaws found in upstream

| # | Flaw | Evidence | Severity for extraction |
|---|---|---|---|
| F1 | **Close race:** `Bridge::close()` takes the open-gesture list, and only *afterwards* is the gate set to `None`. A `param` handled on the server thread in between can `begin` a gesture that nothing ever ends. | `browser.rs:114-119` vs `bridge.rs:321-330` | Medium. Fix: end gestures and close the gate under one lock. |
| F2 | **Keep-alive connections outlive the server.** tiny_http's connection threads keep reading keep-alive sockets after `Server` drops and push requests into a queue nobody pops, so the browser's fetch hangs. That is the "server that's gone can leave a request hanging" upstream works around with client timeouts (`docs/plugin.md:88-91`). Inferred from tiny_http source; not reproduced. | tiny_http `lib.rs:320-336` | Medium. Fix: `Connection: close` on every response, plus client timeouts. |
| F3 | **Detached threads run plugin code after `gui.destroy`.** These are the server thread, tiny_http's accept and connection threads, and the `xdg-open` reaper. If a host `dlclose`s the `.so` while one is blocked on a socket, that would crash. glibc typically defers unloading a library that registered thread-local destructors, which Rust std does, so this may never happen in practice. **Unverified.** | `browser.rs:140,157` | Low to medium. F2's fix also shortens their lifetime. |
| F4 | A token failure returns an empty editor without logging. | `browser.rs:134` | Low |
| F5 | API and asset paths share one namespace, and the HTTP method is ignored. | `bridge.rs:196-206`, `http.rs:21` | Low. Use a reserved prefix. |
| F6 | No body limit, CSP or nosniff (S2, S3). | `http.rs` | Low |
| F7 | Shim injection depends on a literal `<head>` and goes through a lossy UTF-8 conversion. | `http.rs:31` | Low |
| F8 | **No way to reopen the page** if the user closes the browser tab. The host window is a blank box with no input, so the only way back is to close and reopen the plugin window. | `browser.rs:85-104` | UX only |
| F9 | Each open launches a new tab. Old tabs linger with "No answer". | design | UX only |

## Unnecessary dependencies for our scope

`clap-wrapper` (VST3/AU), `wry`, `raw-window-handle`, `windows-sys`, `objc2*`, `flate2` (CHIMERA's
dictionary), and the `chimera` crate. `serde` derive is convenient but optional for two command shapes.
It is already in the tree through nih-plug, so it costs nothing in the adapter build.

## Verification status

**Verified by reading source at the pinned commits:**
- Everything cited `file:line` in CHIMERA, nih-plug `de42101`, tiny_http 0.12.0 and x11rb 0.13.2.
- The CLAP `request_flush` thread rule.
- Crate licences.

**Taken from upstream's own claims** (commit messages and `docs/plugin.md`, not reproduced here):
- Bitwig's 1 s destroy without a child.
- That REAPER tolerates a childless editor.
- The Xlib exit at `XCloseDisplay`.
- That hand tests passed in REAPER and Bitwig.
- The behaviour of the 3 s "No answer" path.

**Assumptions or inferences, not yet tested:**
- F2's hanging keep-alive explanation.
- F3's `dlclose` risk.
- That REAPER's CLAP host on Arch accepts `request_flush` from a non-main thread (the spec allows
  it).
- That `xdg-open` launched from inside REAPER finds the user's browser. It inherits REAPER's
  environment, and Flatpak or Snap browsers must share the host network namespace to reach
  127.0.0.1. They do by default.

**Not done in Phase 0, as instructed:**
- No upstream build.
- No `cargo test`.
- No REAPER run.

## Addendum (Phase 1, 2026-12-08)

- **F2 reproduced** with tiny_http 0.12.0 used as upstream uses it (scratch program, not kept).
  After `unblock()` and the server's drop, a new connection is refused, but a second request on an
  existing keep-alive connection got no answer until the client's 3 s timeout. That also shows a
  tiny_http connection thread still alive after the server dropped (F3).
- **F10 (new):** with one request per connection, two POSTs in flight can arrive reversed: a value
  after its gesture's end, which would leave a gesture open. Fixed in the client (ordered queue).
- F1–F3 and F10 are fixed in `plugin-webui`. See `architecture.md` (D12–D15) and the tests named
  there.

## Addendum (Phase 3, 2026-12-08)

The manual REAPER acceptance passed (`reaper-acceptance.md`). It settles two of the untested
assumptions above:
- REAPER 7.86 on Arch accepts parameter changes and flush requests from the editor's worker
  threads: host sync and automation recording both work.
- `xdg-open`, launched from inside REAPER, opened the page in the user's browser (Brave).

F3's `dlclose` risk no longer applies, because no thread of the library outlives the editor.
Removing the plugin and shutting REAPER down both completed cleanly.
