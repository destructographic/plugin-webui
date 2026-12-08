# Devlog

## 2026-12-08: Phase 0 reconnaissance

- Cloned `jamesondh/chimera-vocal-synth` at `30f0e9377bfe58ef5c90a3efe5e08bbfd3eb04ef` to
  `~/projects/chimera-vocal-synth`. The clone is read-only reference and unmodified.
- Read in full:
  - `crates/chimera-plugin/src/{browser,http,bridge,lib}.rs`, `Cargo.toml`, `build.rs`
  - `examples/ui_harness.rs`, `linux/{build,ci,host-ui}.sh`
  - `src/ui/pluginState.ts`, `src/audio/pluginBridge.ts`
  - `docs/plugin.md` (Linux, Threads, Bridge, Testing, Licences)
  - `Shared`'s editor hooks in `core.rs`
- Git history: four commits shaped the Linux editor:
  - `1da222c`: first version.
  - `af6a322`: the token moved from a cookie to a header; the gate replaced joining the server
    thread.
  - `14d21c9`: an X11 child window for Bitwig.
  - `a220fea`: x11rb instead of Xlib, because Xlib's error handler exits the DAW.
- Followed references into dependencies, downloaded to the session scratchpad:
  - nih-plug at the pinned `de42101`. `GuiContext` parameter calls are a lock-free queue push plus
    `request_flush`, and the editor lifecycle is spawn and drop.
  - tiny_http 0.12.0: `unblock`, `Drop`, connection threads. This led to finding F2 (keep-alive
    requests hang after the server drops).
  - x11rb 0.13.2 and the CLAP `params.h` thread spec.
- Checked licences via crate manifests and the crates.io API. All are permissive. gethostname is
  Apache-2.0 only.
- Found flaws F1–F9 (`reconnaissance.md`). F1, the close-vs-param gesture race, and F2, hanging
  keep-alive connections, are the ones worth fixing during extraction.
- Wrote `reconnaissance.md` and `architecture.md`.
- Not done, by instruction: no builds, no tests run, no REAPER, no implementation.
- Next: review of `architecture.md`'s decisions D1–D11, then Phase 1.

## 2026-12-08: Phase 1, extraction

- Committed Phase 0 (`035cb03`) on `main`. Work continues on `claude/extraction`, in the worktree
  `~/projects/_worktrees/plugin-webui/claude-extraction`. The upstream clone is checked out
  detached at `30f0e93`, unmodified.
- **`plugin-webui` (core):**
  - guard (upstream `allowed`/`new_token`, plus Origin, constant-time compare, duplicate Host);
  - bridge (upstream `ParamHost`, gesture bookkeeping and gate, merged into one lock);
  - assets (`assets!` macro, upstream MIME table);
  - `client.js` (ports of `pluginBridge.ts` and `pluginState.ts`);
  - a std-only HTTP server.
- **`plugin-webui-nih`:** upstream `GuiHost` (normalized), `BrowserEditor` → `WebUiEditor`,
  `ChildWindow` and its X11 test.
- **Replaced tiny_http.** Its threads are detached, so shutdown can't be deterministic on top of
  it. Before replacing it I reproduced F2 against it.
- **Fixes verified by mutation.**
  - Reverting the bridge to upstream's two-step close (with a 2 ms widening) makes the F1 stress
    test fail 3/3.
  - Not shutting live sockets on stop makes the shutdown test fail (drop took 1.94 s, against a
    500 ms bound).
- **Restores.** nih-plug calls `Editor::param_values_changed` only after `set_state_inner`, so it
  bumps the revision. Residual window: a value nih-plug has already queued is applied at its next
  drain, after the restore (see architecture.md).
- **F10:** commands on separate connections can be reordered. The client now serializes them.
- **Tests:**
  - core: 4 unit + 15 integration, including the real `client.js` driven by Node against a live
    session (skips without Node);
  - adapter: 2, plus 1 X11 test, which passes under `xvfb-run`;
  - suite stable over 5 runs;
  - clippy clean.

## 2026-12-08: Phase 2, gain demonstration

- **`examples/gain`:** a stereo CLAP gain, −60 to +12 dB, default 0, 20 ms linear smoothing in dB.
  The page is vanilla HTML/CSS/JS and CSP-clean.
- **Tests:** range and text; unity at 0 dB and the same gain on both channels; a full-range jump
  ramps monotonically over 20 ms with no step above 0.01; the page is embedded, needs nothing from
  outside, and has no inline code.
- **Build:** `cargo build --profile plugin -p plugin-webui-gain`. It exports `clap_entry` and needs
  only libc, libm and libgcc_s (no libX11).
- **clap-validator 0.4.1-127 (release binary, in the session scratchpad):** 4 failures,
  state-reproducibility ×3 and `state-invalid-random`. nih-plug's own `gain` example at `de42101`
  fails the same ones the same way. The validator's source shows the restored value is correct:
  nih-plug just doesn't request a values rescan after a load. With upstream CHIMERA's exclusions:
  29 passed, 0 failed, 1 warning (denormals, also in nih-plug's gain).
- **Not done:** REAPER. See `reaper-acceptance.md`.

## 2026-12-08: Phase 3, acceptance and closure

- **Manual REAPER acceptance passed.** The setup was a ThinkCentre running Arch Linux, REAPER 7.86
  and Brave. Verified:
  - loading and browser launch;
  - audible gain;
  - two-way sync;
  - automation record and playback;
  - project persistence;
  - independent instances;
  - closing and reopening;
  - removal and shutdown;
  - loopback-only binding;
  - closing the tab leaves the server, and closing the plugin window stops it;
  - offline use.

  Results and screenshot are in `reaper-acceptance.md`, and the README shows the screenshot.
- **HTTP server review:** framing, bounds, malformed input and shutdown.
  - Two tightenings, each with tests:
    - header names must be RFC 9110 tokens, so `Name : value` and control characters get a 400;
    - Content-Length must be digits only, because `usize::parse` also took a leading `+`.
  - Confirmed with no change:
    - every read is bounded by size (8 KiB head, 4 KiB body) and by one 2 s deadline;
    - writes have a deadline;
    - at most 16 workers run, and the excess get a 503 with a bounded drain;
    - a duplicate Content-Length or Host, or any Transfer-Encoding, is refused;
    - a socket registered after `stop` is impossible, because it is checked under the same lock;
    - a handler panic becomes a 500.
  - One residual, documented in architecture.md, Security: a failed self-connect, which happens
    only when the process is out of file descriptors, delays `stop` until the next connection.
- **Rewrote the README** for the repository landing page.
- **Licensing:**
  - `LICENSES/CHIMERA-MIT.txt` is byte-identical to upstream's `LICENSE`;
  - every derived file names its source;
  - `cargo tree` shows only permissive licences in the plugin build (MIT, Apache-2.0, ISC, Zlib,
    BSD-style, Unicode-3.0) and no GPL.
- **Upstream clone:** still unmodified at `30f0e93`.
- **Final tests:**
  - core: 4 unit + 15 integration (the malformed-request test now covers the new cases);
  - adapter: 2, plus the X11 test under `xvfb-run`;
  - gain: 4.
  - That is 25 tests, plus the X11 test, all passing over three runs. clippy `-D warnings` is
    clean.
- **The accepted binary:** REAPER acceptance used the Phase 2 build. The only code change since is
  the two framing checks, which the integration tests cover.
