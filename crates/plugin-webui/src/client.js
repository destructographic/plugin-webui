// plugin-webui browser client. Derived from chimera-vocal-synth (MIT, (c) 2026 Jameson Hodge),
// src/audio/pluginBridge.ts (gestures) and src/ui/pluginState.ts (polling, timeouts) @ 30f0e93.
//
//   const ui = PluginWebUI.connect();
//   ui.on("params", (list) => …);       // [{id, name, value, default, steps, display, editing}]
//   ui.on("connection", (ok) => …);     // false after 3 s without an answer
//   ui.set("gain", 0.5);                // normalized; one gesture until the moves stop
"use strict";
(() => {
  const TOKEN_HEADER = "X-Plugin-WebUI-Token";
  /** A request gives up after this long (ms). */
  const REQUEST_TIMEOUT = 2000;
  /** With no answer for this long (ms) the page is told, and polls once a second until there is one. */
  const LOST_AFTER = 3000;
  /** A gesture ends this long after its last value, so controls needn't know about hosts (ms). */
  const GESTURE_IDLE = 300;

  // The page was opened with a token, which the plugin wants with each request.
  const token = new URLSearchParams(location.search).get("k") || "";
  const headers = { [TOKEN_HEADER]: token };

  async function request(path, init = {}) {
    const abort = new AbortController();
    const timer = setTimeout(() => abort.abort(), REQUEST_TIMEOUT);
    try {
      return await fetch(path, { cache: "no-store", ...init, headers: { ...headers, ...init.headers }, signal: abort.signal });
    } finally {
      clearTimeout(timer);
    }
  }

  function connect({ pollMs = 50 } = {}) {
    const listeners = { params: [], connection: [] };
    const emit = (name, value) => listeners[name].forEach((f) => f(value));
    /** id -> idle timer, for each gesture open here */
    const gestures = new Map();
    /** the revision last read: a value sent before a restore is dropped by the plugin */
    let rev = 0;
    let connected = null;
    let answered = performance.now();

    // Commands go one at a time, in order: each request has its own connection, so two in flight
    // could arrive the wrong way round (a value after its gesture's end). A value waiting to go is
    // replaced by a newer one for the same parameter.
    const queue = [];
    let sending = false;
    function send(message) {
      if (message.type === "param") {
        const waiting = queue.find((m) => m.type === "param" && m.id === message.id);
        if (waiting) {
          waiting.value = message.value;
          waiting.rev = message.rev;
          return;
        }
      }
      queue.push(message);
      pump();
    }
    function pump() {
      if (sending || !queue.length) return;
      sending = true;
      const body = JSON.stringify(queue.shift());
      request("/__webui/ipc", { method: "POST", body, keepalive: true, headers: { "Content-Type": "application/json" } })
        .catch(() => {})
        .finally(() => {
          sending = false;
          pump();
        });
    }

    function end(id) {
      clearTimeout(gestures.get(id));
      gestures.delete(id);
      send({ type: "paramEnd", id });
    }

    /** Move a parameter (normalized), as one gesture until the moves stop. */
    function set(id, value) {
      clearTimeout(gestures.get(id));
      gestures.set(id, setTimeout(() => end(id), GESTURE_IDLE));
      send({ type: "param", id, value, rev });
    }

    // A tab closing mid-gesture ends it (the plugin also ends it when its editor closes).
    addEventListener("pagehide", () => {
      for (const id of [...gestures.keys()]) {
        clearTimeout(gestures.get(id));
        gestures.delete(id);
        fetch("/__webui/ipc", { method: "POST", keepalive: true, headers: { ...headers, "Content-Type": "application/json" }, body: JSON.stringify({ type: "paramEnd", id }) }).catch(() => {});
      }
    });

    function setConnected(ok) {
      if (ok !== connected) {
        connected = ok;
        emit("connection", ok);
      }
    }

    async function poll() {
      const r = await request("/__webui/params");
      if (!r.ok) throw new Error(`params: HTTP ${r.status}`);
      const j = await r.json();
      rev = j.rev;
      // host values for parameters not being moved here
      emit("params", j.params.map((p) => ({ ...p, editing: gestures.has(p.id) })));
    }

    function loop() {
      poll()
        .then(() => {
          answered = performance.now();
          setConnected(true);
        }, () => {})
        .finally(() => {
          if (performance.now() - answered < LOST_AFTER) {
            setTimeout(loop, pollMs);
          } else {
            setConnected(false);
            setTimeout(loop, 1000);
          }
        });
    }
    loop();

    return {
      on(name, f) {
        listeners[name].push(f);
        return this;
      },
      set,
      /** Whether this parameter is being moved here: a host value mustn't overwrite it. */
      editing: (id) => gestures.has(id),
    };
  }

  window.PluginWebUI = { connect };
})();
