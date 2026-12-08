// Runs the real client.js against a live session: node drive_client.mjs <url>
import { readFileSync } from "node:fs";
const url = new URL(process.argv[2]);
const origin = url.origin;
globalThis.location = url;
globalThis.window = globalThis;
globalThis.addEventListener = () => {};
const realFetch = fetch;
globalThis.fetch = (path, init) => realFetch(origin + path, init);
new Function(readFileSync(new URL("../../src/client.js", import.meta.url), "utf8"))();

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ui = window.PluginWebUI.connect({ pollMs: 20 });
let last = null, connected = null;
ui.on("params", (p) => (last = p)).on("connection", (ok) => (connected = ok));
while (!last) await sleep(10);
const out = { connected, first: last[0] };
// a drag: values faster than they can be sent, one gesture
for (let i = 1; i <= 50; i++) ui.set("gain", i / 100);
out.editingDuring = ui.editing("gain");
await sleep(150);
out.flagDuring = last[0].editing;
await sleep(500);
out.editingAfter = ui.editing("gain");
out.after = last[0];
console.log(JSON.stringify(out));
process.exit(0);
