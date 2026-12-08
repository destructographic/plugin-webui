# plugin-webui

A small Rust library that shows an audio plugin's editor as an HTML/CSS/JS page in the user's
default web browser. It handles the transport, authentication, parameter synchronization and
automation gestures, and knows nothing about the plugin's DSP. Linux, with a
[nih-plug](https://github.com/robbert-vdh/nih-plug) adapter for CLAP plugins.

![The plugin-webui gain demonstration in REAPER 7.86: the browser editor in Brave beside the native FX window and the track's gain envelope](docs/screenshots/reaper-test-success.png)

*The gain demonstration in REAPER 7.86 on Arch Linux. The page in Brave controls the plugin. The
track is in Write automation mode, with its gain envelope shown.*

## How it works

When the host opens the plugin's editor window, the plugin:
1. serves its embedded page from `127.0.0.1` on a port the system chooses;
2. opens the page with `xdg-open`, passing a one-time 128-bit token in the URL.

The page polls parameter values and posts changes over plain HTTP. The parameters are normalized
to 0–1 and carry the host's own display text. The first change begins an automation gesture, and
300 ms without a change ends it.

When the host closes the window, every open gesture ends, the server stops, and all of its
threads are joined before control returns to the host. The audio thread never touches the library.

Every request must carry the exact loopback `Host` header. Requests that act on the plugin also
need the token. Every response carries a strict content-security policy.

## Crates

| Path | Contents |
|---|---|
| [`crates/plugin-webui`](crates/plugin-webui) | **Core:**<br>• a bounded loopback HTTP server<br>• the token, `Host` and `Origin` guard<br>• the parameter bridge (`ParamHost` trait, gestures, restore revision)<br>• embedded assets<br>• the browser client, `client.js`<br>It depends only on serde and serde_json: no plugin format, no DSP, no X11. |
| [`crates/plugin-webui-nih`](crates/plugin-webui-nih) | `WebUiEditor`, a nih-plug `Editor` built on the core. It also provides the blank X11 child window that some hosts require. |
| [`examples/gain`](examples/gain) | A stereo CLAP gain plugin, −60 to +12 dB with smoothing, edited from a browser page. |

## Building the gain demonstration

You need stable Rust that supports edition 2024 (1.85 or later). It was built and tested with
1.100.

```sh
cargo build --profile plugin -p plugin-webui-gain
mkdir -p ~/.clap
cp target/plugin/libplugin_webui_gain.so ~/.clap/plugin-webui-gain.clap
```

In REAPER:
1. Under Options → Preferences → Plug-ins → CLAP, check that `~/.clap` is among the paths, then
   re-scan.
2. Add **plugin-webui Gain** to a track. Opening its FX window opens the editor in the default
   browser.

Closing the browser tab leaves the plugin serving. To get the page back, close and reopen the FX
window.

To run the tests:

```sh
cargo test                                               # Node.js, if present, drives client.js
xvfb-run -a cargo test -p plugin-webui-nih -- --ignored  # the X11 child window
```

## Using it in a plugin

```rust
use plugin_webui_nih::{WebUiEditor, plugin_webui::{Asset, assets}};

static UI: &[Asset] = assets![                 // embedded; paths relative to this file
    "/index.html" => "../ui/index.html",
    "/style.css" => "../ui/style.css",
    "/app.js" => "../ui/app.js",
];

impl Plugin for MyPlugin {
    fn editor(&mut self, _: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        Some(Box::new(WebUiEditor::new(self.params.clone(), UI)))
    }
    // ...
}
```

```html
<input id="gain" type="range" min="0" max="1" step="any">
<output id="readout"></output>
<script src="/__webui/client.js"></script>
<script src="/app.js"></script>
```

```js
const ui = PluginWebUI.connect();
ui.on("params", (ps) => {
  const p = ps.find((x) => x.id === "gain");
  if (!p.editing) slider.value = p.value;      // values are normalized 0..1
  readout.textContent = p.display;             // the host's own text
});
slider.oninput = () => ui.set("gain", +slider.value);
```

The content-security policy allows only the page's own files: no inline scripts or styles, and
no external resources.

Hosts other than nih-plug can use the core directly. Implement `plugin_webui::ParamHost` and call
`WebUi::open` when the editor opens. Keep the returned `Session` while the editor is open, and bump
the `Revision` after a state restore.

## Requirements and limitations

**Platform:** Linux x86-64, a CLAP host, and `xdg-open` with a default browser. The editor was
accepted manually in REAPER 7.86 with Brave on Arch Linux. No other hosts or operating systems
have been tried.

**Limitations:**
- **Restore race.** A browser value that nih-plug has already queued is applied at the next
  audio block. It can override a state restore that lands within that block. Values that are
  still in flight when a restore lands are dropped. This window is inside nih-plug and can't be
  closed from outside it.
- **clap-validator.** The `state-reproducibility-*` and `state-invalid-random` tests fail, as they
  do for nih-plug's own examples at the same revision. nih-plug doesn't request a parameter
  rescan after loading state, and it crashes when loading random bytes. The restored values
  themselves are correct. With the exclusions CHIMERA also uses, 29 tests pass and none fail.
- **Token visibility.** The token appears on `xdg-open`'s and the browser's command lines, so
  other local users can read it through `/proc` while the editor is open.
- **Reopening.** A closed tab reopens only by reopening the host's window. There is no background
  process and nothing watches the browser.

Details are in [`docs/architecture.md`](docs/architecture.md).

## Documentation

- [`docs/architecture.md`](docs/architecture.md): design decisions, protocol, lifecycle, threads,
  restores and security.
- [`docs/reconnaissance.md`](docs/reconnaissance.md): the study of CHIMERA's implementation, and
  the flaws found in it.
- [`docs/reaper-acceptance.md`](docs/reaper-acceptance.md): the manual acceptance checklist and its
  results.
- [`docs/devlog.md`](docs/devlog.md): development log.

## Attribution and licence

This library is extracted from the Linux browser editor of
[CHIMERA](https://github.com/jamesondh/chimera-vocal-synth) by Jameson Hodge, at commit
`30f0e93`. CHIMERA is MIT-licensed, and its licence is kept in
[`LICENSES/CHIMERA-MIT.txt`](LICENSES/CHIMERA-MIT.txt). Each derived file names its upstream
source.

plugin-webui is MIT-licensed ([`LICENSE`](LICENSE)).

A built plugin also contains permissively licensed dependencies:
- nih-plug and nih_log: ISC. The VST3 export is not used, so a built plugin contains no GPL code.
- serde, serde_json and x11rb: MIT or Apache-2.0.
- gethostname: Apache-2.0.
- others listed by `cargo tree -e normal --format '{p} {l}'`.

Include their notices when distributing binaries.
