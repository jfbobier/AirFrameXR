# Calibration UI: evolution plan (2.0.1)

Status: step 1 written and compile-checked (commit 64c6463 on branch `2.0.1`), **not run**: no lab scenario, no real scene on Windows, no headset.
Step 2 (the mouse) is a design, nothing is built. Legend for what was tested: `docs/progress.md`.

The calibration is the line test of `docs/FOV_CALIBRATION.md` / `docs/FOV_CONTRACT_PLAN.md`: an OpenXR "game" (`tools/probe/xr_tool.h`, scene `fit`, started as `bench\xr_probe.exe`) streamed like any game, driven by the tool window (`tools/gui/Calibrate.cs`, inside `AirFrameXR.exe` since 2.0). It touches **no engine code**: the scene is a client of the engine like the desktop mirror, the window changes only through existing parameters. Keep it that way.

## 1. Why

A tester wrote: "When I hit Enter it just sits there in full passthrough and nothing." The log he sent (`AirFrameXR (4).log`, 2026-12-08) and the code explain several independent traps, each of which makes the tool look dead:

1. **The lines can be invisible at the start.** The scene started on the profile in use. After a good fit, that profile's edges are the lens edges, so every line starts where the lens cuts it: the wearer sees an empty picture. The tool needs a start that shows a visible mask.
2. **Nothing says what the tool is waiting for.** The window said "Starting the OpenXR scene..." and nothing else. With the streamer already running, the scene was launched after 1 s whether or not the headset was connected; in the 19:18-19:24 session of the log the headset only connected at 19:24:06, no scene ever started, and the wearer saw the idle picture (chroma-key passthrough on, idle colour green = full passthrough). The three waits (streamer, headset connection, scene) must be visible, with a timeout and a plain failure message each.
3. **Text in the headset is not read.** The scene showed instructions in the headset and waited for Space on an intro screen; Enter was ignored until Space. The first instruction people follow is the one in the window they were looking at (Enter), and the window said "press Enter" without the Space. The owner tripped on it too. One place for the instructions: the window.
4. **Four input paths, none comfortable.** Numpad (8 2 4 6 7 9 1 3, Shift for back), Xbox controller, Space, Enter, Tab. People have issues with each (no numpad on laptops, controller drift and mapping, focus). The numpad and the controller are also slow: stepping 0.5 degree at a time from one end to the other.

Evidence that the tool itself works when it starts: the log has four complete runs (10:59-11:07), each `calibrate: started the fit scene` -> `xr_probe.exe game start` -> `kept and applied`. So the fixes are about guiding the user, not about the scene's rendering.

## 2. Principles

- Targeted changes; reuse proven code (the mirror's pointer handling); no new settings. A manual tool, no auto mode.
- Nothing in the engine (`ovrshim/`, `nvenc/`, `tools/host/`, IPC). `tools/probe/xr_tool.h` is treated like the GUIs and the mirror: a client scene.
- Instructions in the window only, never in the headset (except "Saved").
- Every wait the user can be stuck in has a visible state, a timeout and a way out.

## 3. Step 1 (written, compile-checked only)

| What | Where | Detail |
|---|---|---|
| Visible start | `Calibrate.cs` `LaunchProbe` | A Vision Pro starts at **75 %** of the shipped "AVP optimized trade-off" window (`std-apple-vision-pro-tradeoff`: box and per-eye mask), whatever profile is in use. The mask's corner lines are fractions of the box's corners, so they shrink with the box. Other headsets keep 85 % of what they declare. |
| No intro, no text in the headset | `xr_tool.h` (line-style fit) | The scene opens on the left eye (`phase = Working` at the first frame, event `start` right after `box`). `BaseText` returns nothing except "Saved. You can take the headset off." The box-style fit and the restrict tool are unchanged (lab scenarios use them). |
| Space or Enter | `xr_tool.h` | Both end an eye (left, then right which saves). Ignored for 1.5 s after the scene opens (a key pressed while the headset goes on) and 0.6 s after an eye ended (double tap). Hold-Space compare is off in this mode. Xbox A = Enter as before. |
| Steps and waits | `Calibrate.cs` | "Step 1 of 3" streamer, "Step 2 of 3" waiting for the headset to connect (seconds counter, 120 s timeout, "open the AirFrameXR app on the headset"), "Step 3 of 3" scene; then, from the scene's `box`/`start` events, which eye to close and "press SPACE or ENTER". |
| Headset must be connected first | `Calibrate.cs` `HeadsetConnectedInLog` | When the streamer is already up, the scene waits for the last of `headset connected:` / `headset disconnected` / `host start` / `host stop` in `logs\AirFrameXR.log`. (A log read, not an IPC: nothing new in the engine.) |
| Intro page | `Calibrate.cs` | Button `Start` (was `Retry`); text without "press SPACE to start". |
| Lab | `harness/scenarios/e2e_fov_tool_mask|pad|pad_drift.json` | The first start key (`120:space`, `120:a`) removed. `e2e_fov_tool_fit` uses the box style: unchanged. |

Acceptance for step 1 (all **owed**):
- Compile of `xr_probe.exe` (MSVC, builder) and `AirFrameXR.exe`; `uitest` cases `calibrate-intro`, `calibrate-result`.
- Lab: `e2e_fov_tool_mask`, `e2e_fov_tool_pad`, `e2e_fov_tool_pad_drift` (the pad scenarios depend on the stick-drift calibration that used to run during the intro screen: check it still runs), `e2e_fov_tool_fit`.
- Headset (Vision Pro): start with the streamer closed, with it running and the headset off, with it running and the headset on; a mask is visible at start; Space and Enter both advance; a stray Enter while the headset goes on does nothing; the window's steps match what happens; result saved and applied (`kept and applied`).
- Not covered by the log: a tester without a prior profile, without a keyboard in reach.

## 4. Step 2: the mouse (design, not built)

Goal: the mouse replaces the numpad, the controller and Tab. It goes from 0 to 100 % in one move, it is precise, it is what everybody already owns.

**Model.** Eight handles per eye: four edges (outer, inner, upper, lower) and four corner lines (the 1.4 mask). The wearer sees one eye at a time (the other is black, as now).
- A **click** near a handle grabs it: the handle is chosen by the pointer's direction from the view axis (8 sectors). A second click releases it. (Click-to-grab, click-to-release: nobody holds a button with a headset on.)
- While grabbed, the line's position follows the pointer's **distance from the centre along that handle's direction** as a percentage, 0 to 100 %, and the line moves live. **100 % = the headset's declared view** (the panel `P` the scene already knows): a line cannot go past it. A floor (the current code uses 5 % of the panel for edges, 0.4 of the corner for the mask) stays.
- Percentages are the one scale of the tool: the start (75 %), the display in the window ("outer 72 %") and the mask. The profile still stores tangents; the conversion is `tan = pct * P`.
- **Space or Enter** ends the eye (as in step 1): two presses in all.

**Pointer.** A virtual cursor drawn in the eye being fitted: a large ring with a contrasting outline and a crosshair, bigger than the mirror's, visible on any background (the scene is black with yellow and cyan lines). Reuse the mirror's handling of a physical mouse (`tools/mirrordesktop/mirrordesktop.cpp`: it takes the cursor when the mouse moves) where it fits; to be checked, the mirror draws the Windows cursor inside the desktop picture, not a separate glyph.

**Capture (the main risk).** The wearer cannot see the PC screen. A click or a move must never reach another window (the Stop button, the browser). Proposal: while the scene runs, the tool window covers the screen it is on (topmost, borderless), swallows the mouse, and reads relative movement; the scene gets the movement and the buttons from the window (stdin of the child is free; the window already reads the scene's stdout) or from raw input. It also shows the same status text. Esc leaves. This also removes "keep this window in front", the sentence the numpad design needed. To decide at the build: raw input in the scene (`RIDEV_INPUTSINK`, works without focus, but the Windows cursor still moves and clicks elsewhere) versus the window as the capture surface (clicks cannot leak). The window is the safer choice.

**Removed.** Numpad, Shift, Tab, the Xbox controller (XInput code, `StickCal`, drift handling) and their texts: keeping both defeats the simplification (the owner's lean rule). The restrict tool no longer exists in 2.0, so nothing else uses them. Scripted lab input (`XR_PROBE_KEYS`) gains mouse events (`move <dx> <dy>`, `click`) and the pad scenarios are retired with the controller.

Acceptance for step 2 (all **owed**): lab scenarios with scripted mouse events reach given percentages and produce the expected box in the saved profile; a headset pass checks that pointer visibility, grab and release are obvious on the first try (a person who has not seen the tool), that no click leaks to the PC, and the time to finish both eyes compared with the numpad.

## 5. Decisions and open points

- Decided (owner, 2026-12-09): no instructions in the headset; 75 % of the trade-off profile as the start; Space and Enter both advance, once per eye; the mouse as the input; 100 % maximum; pointer more visible than the mirror's.
- Open: window as capture surface or raw input in the scene (see section 4); whether Tab (both eyes at once) is dropped with the numpad (proposal: yes, one eye at a time as now, nothing else); the start percentage for non-Vision-Pro headsets (85 % today, 75 % would be consistent); a second line in the window for the mouse's current percentage.
- Out of scope: the profile format, the engine, auto-calibration (the previous note "next: auto FOV calibration" is a separate decision).

## 6. Delivery

Branch `2.0.1` (from `origin/main` = 2.0, which stays untouched; `2.0.1` becomes `main` when the owner says so, pushing is his call). Changed binaries for step 1: `AirFrameXR.exe` and `bench\xr_probe.exe` only. The builder was offline when this was written and the laptop has no C++ toolchain, so `xr_probe.exe` cannot be built there; a build with the builder is the next step before a tester receives anything.
