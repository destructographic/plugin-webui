"use strict";
// The gain's page: one slider, its value as the host shows it.
const slider = document.getElementById("gain");
const readout = document.getElementById("readout");
const status = document.getElementById("status");
const ui = PluginWebUI.connect();
let defaultValue = null;

ui.on("params", (params) => {
  const p = params.find((x) => x.id === "gain");
  if (!p) return;
  defaultValue = p.default;
  // a value the host has, unless it's being moved here
  if (!p.editing) slider.value = p.value;
  readout.textContent = p.display;
});

ui.on("connection", (ok) => {
  status.hidden = ok;
  slider.disabled = !ok;
  document.body.classList.toggle("lost", !ok);
});

slider.addEventListener("input", () => ui.set("gain", Number(slider.value)));
slider.addEventListener("dblclick", () => {
  if (defaultValue === null) return;
  slider.value = defaultValue;
  ui.set("gain", defaultValue);
});
