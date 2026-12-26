# AirFrameXR UI specification (0.5)

**2.0 (2026-12-05, owner): one window.** `AirFrameXR.exe` (`tools/gui/MainForm.cs`) is the whole GUI: a header with four pages (**Streamer**, **Statistics**,
**Settings**, **Advanced**), a notice bar under it for a saved change that takes effect at the next streamer start (with the restart button, greyed while a game
runs), and a footer (the GPU and the OpenXR runtime; debug logging, Export logs, Open logs folder). The setup wizard, the field-of-view profiles, the calibration,
Find headset and the VR guard report are dialogs of the window. The launcher, the tray and the separate programs (streamer.exe, configure.exe, performance.exe,
calibrate.exe) are gone; the launcher's switches (the OpenXR runtime, OpenComposite) and its OpenXR layers review are on the Advanced page. The sections below
describe the pages under their 1.x names (Streamer = the Streamer page, Game history = Statistics, Settings = the Settings page); the Launcher section is
history.

What each window is for, what it shows, where the numbers come from, and the rules every window follows. Written 2026-10-20 from what was built in
0.5 (its plan is archived) and the directions of the 2026-10-20 review (the "UI round 2" section of the plan). Marked **[target]** where the window is not
yet like that. The harnesses that hold each rule are named at the end of each section.

## Principles

1. **One window, one objective.** Launcher = choose; Streamer = stream and tune live; Game history = what happened; Diagnose = what is wrong; Setup = pair
   and configure; Advanced = everything ALVR has. A control lives in the window that is about it, once.
2. **Quiet by default.** Healthy state shows numbers and a green word; problems show one sentence and the one action that fixes them, in the component
   they belong to (no modal pop-ups for things the user did not ask for; a modal dialog only follows a click).
3. **No jargon without a reason next to it.** Names the user can act on; numbers get a unit; a measured value says where it came from.
4. **Reversible.** A switch the UI turns on (OpenXR runtime, firewall rule, OpenXR layer, DLL copy, mirror, debug) can be turned off in the same place.
5. **Lean.** Manual switches over automatic modes; a setting only exists if a person would change it. Nothing is added to the engine for the UI.
6. **Size from content, never from pixels.** Windows are as big as their content up to the work area (the body scrolls beyond it); every pixel constant is a
   96-dpi design value (`Ui.Px`, `AutoScaleDimensions 96`); widths come from content (`Ui.FitColumns`); controls built after load are scaled by hand
   (`Ui.LateScale`). Native per-monitor DPI (`bin\<exe>.config` + `TargetFramework` attribute + manifest without DPI entries + `DpiForm`).
7. **The logo greets on the launcher, the streamer and the first wizard page only.** The streamer is the window people are supposed to use.
8. **Accessible names** on every control that has no visible text; the tab order follows the reading order.

Harness: `harness/ui_matrix.py` (every window and wizard page at 1080p / 1440p / 4K x 100-200 % scale: fit, clipping, overlap, cut-off text, one
screenshot each; 0 FAIL required).

## Windows

### Launcher (`bin\launcher.exe`, started by the root stub `AirFrameXR.exe`)
Cards, in this order (1.3.5): **Streamer** (primary); **Field of view** (a mini app, not a launch button: `FovRestrictionPanel`, see below); **Game statistics**; **Settings** (`configure.exe --settings`, 1.5.3; one card for what used to be Settings plus "Diagnostics and headset setup"): with no paired headset (a first start) it opens the setup wizard; with one it shows two tabs, **Manual settings** (the headset's IP address, typed by hand when it is not found, then video, audio, network, chroma key) and **Settings assistance** (**Check my setup** = the wizard's diagnose mode, **Run the setup wizard again**, and the single tests: encoder, quality benchmark, network). Both wizard buttons close the streamer. Pairing happens in the wizard only. **Advanced settings** (`configure.exe --switches`: docs/EXPERIMENTAL_SWITCHES.md), grouped by intent: Field of view, Stream size, Frame rate and frame generation, Game compatibility, Encoder, and a folded Latency and pacing. A status card says
"Ready" (green) or "Needs attention" (red) with one row per problem and its button: the OpenXR runtime (shows the active one, the same button goes back), OpenXR
layers that may take the controllers, the Windows Firewall (read in the background). Under the OpenXR row, one switch, **OpenComposite (OpenVR) translation** (2026-11-10): on, OpenVR games load OpenComposite (AirFrameXR's fork since 1.5.3, github.com/jfbobier/airframexr-opencomposite, in `opencomposite\`, GPL-3.0, with its source and licences; THIRD_PARTY_NOTICES.md); it reads on only while our folder is the first OpenVR runtime entry (SteamVR puts itself back in front when it starts), which translates them to OpenXR, so they run on AirFrameXR without SteamVR; off, the system-wide OpenVR runtime goes back to what it was (SteamVR). Not shown in a folder without `opencomposite\bin\`. Quiet links: *Advanced (full ALVR settings)...*, *Help*. The launcher
steps aside while a tool is open and returns when all are closed; starting the streamer from it first offers to close a running one. Single instance.

#### Field of view (the launcher's second card, 1.3.5)
`( ) Stock vendor view (Apple, Meta)` (the default) and `( ) FOV restriction: [profile list v]  (red) streamer will be closed`; the two radio buttons are one group (`Ui.Exclusive`: the second sits in a row panel). Under them what the game is told (degrees, share of the pixels), what it saves against the declared resolution and *Spend the savings on quality* (a tick and a percentage box, committed once; "allow above 100 %" for supersampling), a fold with the stream fit and the pipeline preview, and **Manage profiles and calibrate...**. The profile *AVP optimized* is always in the list (a headset need not have been seen: the cap at the headset's box is applied once it is known). A change needs a streamer restart: the card says so in red and closes the streamer (never starts it again), and the foveation is computed again from the choice (`PictureEdgesFoveation`). Calibration is only in the manager: it is set once and forgotten.

#### Profile manager (`configure.exe --fov`) and the wizard's Field of view step
The same card (`FovCard`): the list with a map of the selected profile (the headset's box dashed, the measured window with its rays), Delete, Rename, **Enter values by hand** (tangents or degrees; red = cannot be a field of view, yellow = valid but strange, the Add button waits for four usable values), **Calibrate (1 min, headset on)** (the line test, `calibrate.exe`), **Check with fovgrid**, **Import a file...**. The wizard shows it as its last step after the configuration with the same two choices, *Stock vendor view* (the default) and *FOV restriction* with a profile; what is picked there is what is saved (`ApplyFovChoice`), and a restriction already in use is kept when the wizard is run again. Next is greyed until a valid choice exists (the stock view always is).

### Streamer (`bin\streamer.exe`) **[target layout]**
Top to bottom. Controls are grouped where they balance the window (Picture and Position side by side), not one box per feature.

```
[logo header: the version number only, 1.3.8]                                         [☰]   <- menu: Main menu, Game statistics, Advanced settings
Headset: connected - Apple Vision Pro (192.168.1.50)                  [Find headset...]   <- the button only while not connected
Game: Lies of P   (none while the mirror runs)    GPU ... · OpenXR runtime ...
+- Streaming ---------------------------------------------------------------------+
|  tiles: Game fps | Headset shows | Latency (enc + net + dec + game and queues)    |   live during a game, the LAST SESSION's after it
|  one line: repeat / skip shares (and the next rate proposed after a session)      |
|  one line: Streamed fps · bitrate · packets lost (red when any)                    |
+- Features ----------------------------------------------------------------------+
|  (switch) Frame generation   [x2][x3]  [Auto]                                      |   one column of switches: they line up
|  (switch) Desktop mirror                                                           |
+- Picture ----------------------+- Position ------------------------------------+
|  Gamma      [----o---]  1.20   |  Eye height (o) Auto ( ) Manual [1.30] m        |   Auto only on the Vision Pro; "headset reports 1.62 m" under it
|  Sharpening [o-------]  0.00   |  [Recenter]                                     |
|  [Defaults]                    |                                                 |
+--------------------------------+-------------------------------------------------+
> Advanced   (opens full width: Brightness, Contrast, Saturation, Resolution scale + "Apply (restarts the streamer)")
Debug logging:  [ ] PC  [ ] HMD  [Export logs…]  [Open logs folder]       <- always visible
footer: ONE reserved line; one notice at a time (status, setup error, encode error, or the export result), a problem hides the export result
```

Rules:
- **Fixed window**: the streamer is sized once, at load, for its fullest ordinary content (long numbers, the sub-line, the height report); notices that come and go
  (the footer and the export result, which take turns; the audio notes are in the log only) have one reserved line, so nothing resizes or moves the window while you use it. Only *Advanced* changes its size (and back), and a
  blocking message (the firewall warning at the top, a long error in the footer) makes it grow once to show it. `harness/streamer_events.py` window_size holds this.
- **Features** (2026-11-10): the two switches, Frame generation and Desktop mirror, share one column (a `TableLayoutPanel`), so they line up. Frame generation: the multiplier
  as two segments **x2 / x3** (the game renders 1 of 2, 1 of 3 frames; the settings keep `half | third`, the tooltips give the share; since 1.5.0 fixed regimes only,
  docs/FRAME_GENERATION.md "Rates": the x1.5 segment and the *Uncapped* experiment are gone, an older setting shows and runs as x2) and **Auto** (the rate
  proposed from the game's recorded runs; **off by default** since 2026-11-10). The same names (x3, x2) are used in Game history and Diagnose (a record made
  before 1.5.0 at `two_thirds` still reads x1.5). Frame generation is forced off while `mirrordesktop.exe` runs (command `frame_gen off` to the engine; the saved choice returns when it ends). The DLSS motion
  vectors were removed in 0.6.1: no tick, no line, no DLL offer.
- **Position**: *Auto* sends height 0 (the engine uses the headset's own floor estimate: correct when the Vision Pro saw enough of the room, i.e. standing at the
  start of the session); *Manual* sends the number (default 1.30 m, recommended seated). A Quest or other headset reports its floor correctly: the choice is
  shown as Auto and disabled. The number replaces the slider (saves space; typed or stepped with the arrows, 0.5-2.2 m).
- **Picture**: the two settings people touch; the rest behind *Advanced*. Everything applies live except the **resolution scale** (0.50-2.00, default 1.00 = nothing; above 1 is
  supersampling): it multiplies the per-eye resolution and reaches the engine through `session.json` (`EyeScale`; the unscaled size is kept in `airframexr.json`), which is negotiated at
  connection, so it is applied by a streamer restart (button) and the game restarted. The setup panel shows and saves the unscaled size.
- **Desktop mirror**: a switch under Frame generation (Features). The streamer starts `bin\mirrordesktop.exe` while a headset is connected and no game runs (docs/DESKTOP_MIRROR.md). The mirror is
  an app like a game to the engine but is **hidden from every game list and label** (Game line, Game history, Diagnose facts).
- **Debug and feedback** stay visible in the footer on every page. Keep the labels **PC** and **HMD** in every language.
  Each checkbox is independent and defaults to off. **PC** switches local debug logging immediately. **HMD** requests extra
  timing details in the game log on the next compatible headset connection. Changing it leaves the current session running.
  *Export logs…* packages the general log, newest debug run and game records. *Open logs folder* opens the log directory.
  Exporting never leaves a dialog open and ends with an inline "Saved to ..." line with a link.
- **Streaming tiles after a session**: the numbers of the last real game stay until the next game starts, whatever else happens (the mirror starting does not
  replace them); a run shorter than 20 s still updates the tiles (it is just not saved to the game's record). A latency tile shows "n/a" instead of an absurd
  value (see the plan: outliers are dropped and counted by the engine's aggregator).
- Inline notices (firewall, setup problem, DLL offer, encode error) are one component with a message, an optional action button and a dismiss; never a modal.

Data: host events `client_connected/disconnected`, `status` (every 10 s), `game_started`, `game_ended`, `game_run` (the finished run: numbers, `net`, `mv`),
`height_calibrated`, `views_config`; commands to the host: `gamma`, `height`, `color`, `frame_gen on|off`, `frame_gen_rate`, `recenter`, `debug`.

Harness: `ui_matrix` cases `streamer`, `streamer-clean`, `streamer-empty` (+ the new states below), the streamer event-replay (plan: `harness/streamer_events.py`), the
mirror scenarios (`e2e_mirror`, `e2e_mirror_desktop`).

### Game history (`bin\performance.exe`)
Left: the games with a record (newest first; **the desktop mirror is not listed**). Right, for the selected game: name and path; the last session in one line
(date, minutes, headset, generation level); three tiles (Game fps, Headset shows, Latency) and *More numbers*; under them ALVR's own breakdown on one line, `Streamer latency N ms = encoder + transport + decoder` (n/a when not believable); the sessions table (the last ones, newest
first: date, headset, generation, minutes, game fps, shown fps, repeated %, latency); the DLL line (one status and one action: Install / Update / Remove /
Restore); *Export log...*, *Forget this game*; a post-run line under the tiles (orange: vectors did not reach the streamer; the wording is the one of the
streamer's Frame generation component). *Troubleshooting and settings* (collapsed): debug logging, auto-delete of uninstalled games' logs, *Open logs folder*.
Export: a Save dialog, then an inline "Saved to ... [Open folder]" line; no dialog stays open. Numbers outside any plausible range are shown as "n/a".
Harness: `ui_matrix` case `performance` (fixtures `harness/fixtures/ui_matrix`, including a record with an absurd latency and a mirror record), `harness/advice_check.py`.

### Diagnose (`configure.exe --diagnose`) and Setup (`configure.exe`)
Four visible steps numbered from 1: **Headset, Setup, Test, Result** (Diagnose hides *Setup*). *Setup* shows one **Recommended** choice (the matching community profile,
else the manual configuration pre-filled from the headset) and *Other ways to set up* (the option not recommended, or an imported profile; the existing-configuration choice and the ALVR import were removed in 2.0.6). *Result* leads with the verdict (colour + one sentence) and the
top three suggestions with their measured reason and an **Apply** button where the engine has a setting for it (arrival margin, GPU keepalive, frame generation
Auto / lower rate, debug off); the rest under *More suggestions*; every measurement under *Details*. Settings page: the values with the reason next to each,
*Experimental* badges instead of suffixes.
Harness: `ui_matrix` wizard pages 0-7, `harness/advice_check.py`, `harness/wizard_e2e.py`.

### Settings (`configure.exe --settings`, launcher card "Settings"; 0.5: Advanced)
Tabs: headset (pair), benchmark (network sweep, recommended bitrate), settings (all of ALVR's we expose). (*Import ALVR settings...* was removed in 2.0.6: an ALVR session.json no longer maps onto AirFrameXR's settings.)

### Dialogs
Firewall review (one **Clean up** button: adds the missing rule and removes the ticked leftovers; the rules under *Details*); OpenXR layers review (list with reversible
switches); DLL offer **[target: removed as a pop-up, becomes the inline offer in Frame generation]**; chroma-passthrough step (Vision Pro: the reference picture). A dialog
exists only after a click.

## Cross-window facts
- Colours: accent blue for the primary action and the active step; green = works, orange = works with a limitation, red = does not work; dim grey for provenance.
- Fonts: the system message-box family; body 9.5 pt, big 11 pt.
- Every number has a unit and, where it is measured, a window ("typical 10 s window", "slowest tenth").
- Logs: `logs\AirFrameXR.log` (one general log for the streamer and the tools), `logs\debug\<time>\` per debug run, `logs\mirrordesktop.log`, `config\games\<exe>.json`.

## Test matrix the UI must keep passing
`ui_matrix` (0 FAIL), `advice_check`, `firewall_check`, `mirror_check`, `e2e_mirror`, and (planned) `streamer_events` (event replay with text assertions),
`export_logs` (the export without a dialog left open), `dll_install_selftest` (install / update / remove in a temporary game folder, including the elevated copy).
