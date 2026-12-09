# Calibration UI: evolution plan (2.0.1)

Status (2026-12-09): step 1 and step 2 (the mouse) are **built** on branch `2.0.1`. Tested here (the laptop, no headset, no streamer):
the interaction model's unit tests (`tools/probe/fit_model_test.cpp`, g++ on Linux: all pass), the scene's real drawing code rendered with
D3D11 WARP for a scripted session (a mingw-w64 build of `xr_tool.h`, not MSVC; the pictures were looked at: ring, lit, held, second eye,
"Saved"), the GUIs compiled (`tools/wsl/check_gui.sh`, the .NET SDK's Roslyn) and the four calibration pages rendered by `uitest` at
100-200 % with no layout failure, the harness's new tool checks fed with the model's event lines (pass, and fail on a wrong expectation),
`xr_probe.exe` compiled by MSVC 14.52 at `/W4` (only the C4996 "unsafe sscanf/getenv" notes the rest of the file also gets) and linked
against the OpenXR loader's exports (`tools/wsl/check_cpp.sh` passes too). **Not run:** `xr_probe.exe` itself (no OpenXR runtime on the
laptop), the lab scenarios on the builder (offline), the window's capture screen with a real mouse, anything on a headset. Legend for what was tested: `docs/progress.md`.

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
| Headset must be connected first | `Calibrate.cs` `HeadsetConnected`, `ViewsDeclaredSince` | When the streamer is already up, the scene waits for the headset's connection; after a restart, for its views on the new connection. Inside `AirFrameXR.exe` (the usual case since 2.0) from the streamer page's own host events (`client_connected`, `client_disconnected`, `views_config`; `IStreamerControl.HeadsetConnected` / `ViewsDeclaredAt`, revised 2026-12-09); when the calibration runs alone (`--calibrate`) from the last of `headset connected:` / `headset disconnected` / `host start` / `host stop` in the last 1 MB of `logs\AirFrameXR.log` and the date of `config\airframexr_views.json`. Nothing new in the engine. |
| The headset drops out during the test | `Calibrate.cs` `WatchHeadset` (2026-12-09) | Every second (every 3 s from the log): "The headset is not connected. Waiting for it: your lines are kept", and back to the eye's instructions when it returns. The scene keeps its state. |
| Intro page | `Calibrate.cs` | Button `Start` (was `Retry`); text without "press SPACE to start". |
| Lab | `harness/scenarios/e2e_fov_tool_mask|pad|pad_drift.json` | The first start key (`120:space`, `120:a`) removed. (Step 2 replaced the scene's input, removed the box style, the restrict tool, the controller and the pad scenarios, and rewrote `e2e_fov_tool_mask` / `_fit`: section 4.5.) |

Acceptance for step 1 (with step 2's build; the compile and `uitest` parts are done, see the status at the top; the rest **owed**):
- Compile of `xr_probe.exe` (MSVC, builder) and `AirFrameXR.exe`; `uitest` cases `calibrate-intro`, `calibrate-result`.
- Lab: `e2e_fov_tool_mask`, `e2e_fov_tool_fit` (as rewritten in step 2).
- Headset (Vision Pro): start with the streamer closed, with it running and the headset off, with it running and the headset on; a mask is visible at start; Space and Enter both advance; a stray Enter while the headset goes on does nothing; the window's steps match what happens; result saved and applied (`kept and applied`).
- Not covered by the log: a tester without a prior profile, without a keyboard in reach.

## 4. Step 2: the mouse (built 2026-12-09; see the status at the top)

Goal: the mouse replaces the numpad, the controller and Tab. It goes from 0 to 100 % in one move, it is precise, everybody owns one, and a touchpad
works too. Nothing is read in the headset: what the hand does shows in the picture.

### 4.1 The corner lines stay (checked 2026-12-09, code and docs read, nothing run)

Question: are the mask's four diagonals still used, especially with `qp-map`? **Yes, in both encodings**, whenever a profile with a mask is in force
(picked, its numbers not changed since; `MaskEncoding.ProfileInForce`):
- The compile (`MaskEncoding.Apply`, `tools/gui/PipelineModel.cs`) turns the profile's corner fractions into a convex octagon per eye in the stream
  eye's uv (`video.encode_mask`). `MaskEncoding.Active` does not look at the encode profile, and the host keeps the mask with `qp-map` (unit test
  `what_the_encode_profile_implies_ranks_below_every_explicit_source`, `tools/host/src/args.rs`).
- The encoder's QP map (`nvh_build_qp_map`, `nvenc/hostlib/nvh.cpp`): a 32 x 32 block wholly outside the octagon climbs to QP +51 across the band
  (`MASK_QP_BAND`, 10 % of the eye width), +51 beyond. With `qp-map` it is applied to the unwarped frame.
- Frame generation's output pass (`FrameGen::SetMask`, `nvenc/hostlib/framegen.cpp`) draws only the octagon and the band, for both syntheses.
  Measured with the edge synthesis only: 0.74 -> 0.54 ms per output, 77.2 -> 80.4 fps (3080 Ti lab, 2026-11-20, `docs/PERFORMANCE_FINDINGS.md`).
  With neural (the default since 1.4.2) the masked pass is the compose, 0.14 ms of about 1.9 ms per run at the owner's size: RIFE itself (1.77 ms)
  and the edge path's motion search run on the whole rectangle. A crop would save nothing (the octagon touches all four edges of the box);
  skipping the corners inside the network would need tile skipping in our CUDA kernels, not built, not measured. So the corners pay mostly
  through the encoder.
- Seen on a headset with `qp-map`: Vision Pro, 3840 x 2368, 275 Mbps, 2026-12-04/05 (`docs/progress.md`, 2.0.0).

With `qp-map` the corners matter more than with the warp: unwarped, they are full-resolution blocks. The fits hide about 35-42 % of each eye's
picture, against 22-30 % of the encoded blocks under the warp. Not used: the games (no visibility mask, `docs/PLAN_1_4_FOUNDATION.md`), the centre
of the QP ramp (it follows the session's foveation numbers, not the outline), the fill (`mask_fill`, off). **Not measured:** what the freed bits
give the visible picture (only the estimate of 1.35 x the bits per visible pixel, `docs/PLAN_1_4_FOUNDATION.md` F).

Two faults of the current tool found on the way, both fixed by step 2:
- **A corner line moves when an edge moves.** It is drawn and saved as a fraction of the box's corner (`xr_tool.h` `Draw`, `corner[][]`). Set a
  corner just visible, then push the outer edge out 10 %: the corner line moves out with it, likely behind the lens, and the saved mask hides pixels
  the wearer sees (QP up to +51 there). Nothing in the instructions says "edges first".
- **The result page says the mask is "for games that use the runtime's mask"** (`Calibrate.cs` `Finish`). It is the encoder's and frame generation's.

### 4.2 Interaction

Per eye eight lines: four edges (yellow) and four corner lines (blue, dotted). One eye at a time, the other black, as now.
- **Pointer.** A ring with a contrasting outline and a crosshair, larger than the mirror's, drawn in the eye being fitted (visible on black with
  yellow and blue lines). It never goes past the panel `P` (100 %). The mirror draws the Windows cursor inside its desktop picture, not a glyph of
  its own: its handling of a physical mouse (`tools/mirrordesktop/mirrordesktop.cpp`) is reused only where it fits.
- **One scale: percentages of `P`.** The start (75 %), the window's display ("outer 72 %") and the reset; the profile still stores tangents
  (`tan = pct * P`). The floors stay: 5 % of the panel for an edge, 0.4 of the corner for a corner line.
- **The lit line.** The pointer's direction from the view axis picks one line: eight sectors, each boundary halfway between two neighbouring lines'
  directions (a corner line's direction is its box corner's, not 45 degrees). That line is drawn brighter and thicker. The wearer sees which line
  will move before pressing, and never has to aim at a thin line at the edge of the view.
- **Move.** A left press grabs the lit line and puts the pointer on it (the pointer is the scene's own, so it can be moved: the line does not jump to
  the pointer). From then on the line passes through the pointer: its position is the pointer's distance along the line's direction, as a share of
  `P`, live. The release drops it. A short click (released within 0.3 s, no motion) keeps the line held until the next click, so a touchpad works
  without holding a button. One rule for both.
- **Reset (owner, 2026-12-09): right click.** The lit line (held or not) goes back to a position the wearer surely sees, and the pointer onto it.
  It is the way back when a line and the pointer were pushed behind the lens and are both gone. The position is the start of section 3, in
  tangents, whichever eye: Vision Pro, 75 % of the "AVP optimized trade-off" box; other headsets, 85 % of the declared view. A corner line goes to
  the trade-off's fraction of that 75 % box's corner, at most the current box's corner.
- **A corner line keeps its place when an edge moves.** During the test it is held as its distance from the view axis along its corner's direction
  (tangents); when an edge moves, the distance stays and the angle follows the new corner. At the save it becomes the fraction of the final box's
  corner, clamped to `FovMask.Min` (0.4) .. 1, as the profile stores it.
- **End an eye: Space or Enter** (section 3, decided), with the same guards (1.5 s after the scene opens, 0.6 s after an eye ended). Esc leaves.
- **The second eye starts at the first eye's result, mirrored, pulled in to 85 %.** Every line is visible and close to its end, so the second eye
  is mostly a check. 85 %, not 90: the author's two eyes (trade-off revision 1) differ by 12 % on the inner edge (0.5775 / 0.5097); at 90 % the right
  eye's inner line would start behind the lens (0.52). Reset still goes to the safe start above.

What the wearer does: Start, headset on; per eye, point at a line, drag it out until it vanishes and back until it shows (right click if one is
lost), the next line; Space. About sixteen drags, nothing to read.

### 4.3 Capture (the main risk)

The wearer cannot see the PC screen: a click or a move must never reach another window (the Stop button, a browser). While the scene runs, the tool
window covers the screen it is on (topmost, borderless, the status in large type for whoever looks), hides the Windows cursor and clips it to
itself (`ClipCursor`). Each mouse move is read as the cursor's displacement from the window's centre, the cursor is put back there
(`SetCursorPos`), and the displacement and the buttons go to the scene over the child's stdin (free today: the window reads only its stdout). The
scene owns the pointer, the lit line, the grab and the reset. Cursor displacements rather than raw input: the user's pointer speed applies and a
touchpad works like a mouse. Scale: the screen's height is the panel's height. Esc and Stop leave. This also removes "keep this window in front".

Raw input in the scene (`RIDEV_INPUTSINK`) is not used: the Windows cursor would still move and click elsewhere. Risk: a window that takes the
focus during the test (the streamer restarting, a notification). The guard timer takes it back as now (`Calibrate.cs` `GuardTick`), and the clip
is set again at every activation.

### 4.4 The window

- **Intro:** the three gestures and Space, the light seal as a list remembered from the last fit, Start. The light seal was a dialog after the
  test: it opened on the PC screen while the wearer was still in the headset, and the headset said "Saved" before the profile was saved.
- **Running:** the steps of section 3, then "LEFT EYE" / "RIGHT EYE" and the lit line's percentage ("outer 72 %"), for a helper.
- **Result:** the map (`FovMap`, with the octagon) and the edges in percent of the headset's view; the tangents in a dim line; the mask sentence
  says what it does ("the streamer spends almost no bits there").

### 4.5 Removed

Removed (done): numpad, Shift, Tab, the Xbox controller (XInput, `StickCal`, drift handling) and their texts, the restrict tool and the
box-style fit (`XR_PROBE_TOOL=restrict`, `XR_PROBE_FIT_STYLE=box`: nothing in the product started them since 2.0), the dialog asking for the light
seal after the test, and the scenarios `e2e_fov_tool_restrict`, `e2e_fov_tool_pad_restrict`, `e2e_fov_tool_pad`, `e2e_fov_tool_pad_drift`.
`xr_tool.h` went from 490 to 234 lines; the interaction is `tools/probe/fit_model.h` (no Windows, no D3D) so it can be tested on Linux.

Lab input: `XR_PROBE_KEYS` takes mouse events (`move <dx> <dy>` in tangents, y down like a mouse, `ldown`, `lup`, `click`, `rclick`, `space`,
`esc`); the scene reads the window's mouse from stdin (`XR_PROBE_STDIN_MOUSE=1`: `m <dx> <dy>` in screen heights, `l 1` / `l 0`, `r`).
`e2e_fov_tool_mask` and `e2e_fov_tool_fit` were rewritten for it; their expected boxes and corners are `fit_model_test --script`'s for the same
keys, so the lab checks that the real probe, through the streamer, does what the tested model does.

What the build added to the design, for an obvious first try: the ring is about 5 degrees across with a crosshair and a black outline (the first
render at 3 degrees was small, and a held ring vanished into its green line); "Saved" is the only text, larger and centred; the window's
running page and the capture screen say which line the ring is on ("Holding the outer edge: 72 % of what the headset can show", green while
held, as in the headset); the light seal proposed is the one of the last fit of that headset.

### 4.6 Acceptance for step 2

- Done (see the status at the top): the model's unit tests (drag, click-click, the reset of an edge and of a corner, an edge moved after a corner,
  the second eye at 85 %, the Enter guards, a panel change); the scene's pictures rendered from the real drawing code; `uitest` cases
  `calibrate-intro`, `calibrate-running`, `calibrate-saved`, `calibrate-capture` (and `calibrate-result`, the 1.3 page) at 100-200 %.
- Owed: an MSVC build of `xr_probe.exe` and `AirFrameXR.exe` on the builder; `e2e_fov_tool_mask`, `e2e_fov_tool_fit` (the scripted mouse through
  the real chain, the stream's pictures); the capture screen with a real mouse and a touchpad (the cursor held, a click never reaching the
  window behind, Esc, a focus stolen by the streamer's restart).
- Headset (Vision Pro), with a person who has not seen the tool: the lit line and the pointer are obvious on the first try; a lost line comes back
  with a right click; no click reaches the PC (a browser window behind the tool); the time for both eyes against the numpad.

## 5. Decisions and open points

- Decided (owner, 2026-12-09): no instructions in the headset; 75 % of the trade-off profile as the start; Space and Enter both advance, once per
  eye; the mouse as the input; 100 % maximum; pointer more visible than the mirror's; right click resets the lit line to a visible position;
  then "implement the plan", which took the rest of section 4 as it stood: the corner lines stay (4.1); the lit line, drag or click-click; corner
  lines that keep their place; the second eye from the mirrored first at 85 %; the window as the capture surface with cursor displacements; the
  light seal on the intro page; Tab dropped; the restrict tool, the box style and their scenarios removed. The UI should leave nothing to guess
  (the ring visible, a held line changing colour).
- Open: the start for headsets other than the Vision Pro (85 % today, 75 % would be consistent; the reset uses the same value), and their corner
  lines, which start at 1 (the box's corner, which a round lens may hide: the corner version of trap 1); whether the window also draws the live
  octagon for a helper.
- Out of scope: the profile format, the engine, auto-calibration (the previous note "next: auto FOV calibration" is a separate decision).

## 6. Delivery

Branch `2.0.1` (from `origin/main` = 2.0, which stays untouched; `2.0.1` becomes `main` when the owner says so, pushing is his call). Changed binaries: `AirFrameXR.exe` and `bench\xr_probe.exe` only (nothing in the engine). `xr_probe.exe` compiles and links with MSVC 14.52 on the laptop (2026-12-09, the C++ workload added to the Build Tools); it has not run. The builder was offline: a build there, then the two lab scenarios, are the next steps before a tester receives anything.
