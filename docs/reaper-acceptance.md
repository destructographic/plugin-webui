# Manual REAPER acceptance checklist

## Result: passed (2026-12-08)

**Setup:** the Phase 2 build of the gain plugin, on a ThinkCentre running Arch Linux x86-64, with
REAPER 7.86 and Brave as the default browser. The tests were run by hand.

Verified:
- **Opening:** the plugin loads, and opening its window opens the page in the browser.
- **Gain:** moving the slider changes the level audibly.
- **Sync:** parameters stay in step in both directions, page to host and host to page.
- **Automation:** recording from the page, and playback moving the page.
- **State:** the value persists in the saved project.
- **Instances:** several instances run independently.
- **Window:** closing and reopening the editor works.
- **Shutdown:** removing the plugin, and shutting REAPER down, work cleanly.
- **Binding:** the server listens on loopback only (`ss -ltnp`).
- **Browser tab:** closing the tab leaves the server running, so the plugin window can still bring
  the page back.
- **Plugin window:** closing REAPER's plugin window stops the server.
- **Offline:** everything works with no network connection.

![REAPER 7.86 with plugin-webui Gain and its page in Brave](screenshots/reaper-test-success.png)

Not among the reported results:
- the *known window* below, a restore within one audio block of a browser change. It is still a
  documented nih-plug limitation, and it was not observed.
- other hosts.

This sign-off covers the whole list. The checklist below is kept as the procedure for future
runs.

## Checklist

**Setup:**
1. Build and install the plugin (README, "Build, test, install").
2. In REAPER, re-scan CLAP plugins.
3. Put **plugin-webui Gain** on a track playing audio.

Tick each item and note anything odd.

**Opening and reopening**
- [ ] Opening the FX window shows a small dark box in REAPER, and a browser tab opens with the
      slider and **0.0 dB**.
- [ ] Closing the FX window: the tab says "No answer from the plugin…" within about 3 s, and the
      slider greys out.
- [ ] Reopening the FX window opens a new tab that works. The old tab stays disconnected.
- [ ] Closing the browser tab, then closing and reopening the FX window, brings the page back.

**Parameter sync**
- [ ] Dragging the browser slider changes the level smoothly, without zipper noise or clicks. The
      readout follows.
- [ ] REAPER's own control for the parameter (FX window → Param, or the track's envelope or TCP
      control) follows the drag.
- [ ] Moving REAPER's control moves the browser slider within about 0.1 s.
- [ ] Double-clicking the slider returns to 0.0 dB. The ends are −60.0 dB and +12.0 dB.

**Automation**
- [ ] With the track in Latch or Touch mode during playback, a drag writes envelope points. One
      drag is one touch: in Touch mode the envelope is released about 0.3 s after the drag stops.
- [ ] In Read mode, playback moves the browser slider.
- [ ] Closing the FX window in the middle of a drag (Touch mode) leaves no stuck touch: the envelope
      is released.

**State**
- [ ] Set −12.0 dB, save the project, quit REAPER, reopen the project: the gain is −12.0 dB, and the
      page shows it when opened.
- [ ] Load a different value from REAPER (undo, or an FX preset) while the page is open: the page
      follows it.
- [ ] *Known window:* a restore within one audio block of a browser change may keep the browser's
      value (architecture.md, "Restores"). Note it only if it happens without a drag in progress.

**Multiple instances**
- [ ] Two instances on two tracks, both windows open: two tabs on different ports. Each slider
      moves only its own instance.
- [ ] Closing one instance's window leaves the other's tab working.

**Shutdown**
- [ ] Removing the FX, or closing the project, with the editor open: no hang or crash, and the tab
      reports no answer.
- [ ] Afterwards, `ss -ltnp | grep -i reaper` shows no listener left by the plugin, and
      `ps -L -o comm= -p "$(pidof reaper)" | grep webui` shows no `webui-*` threads.
