# Plan: controller d-pad, View and bumpers (Steam Frame first)

Owner decision, 2026-12-13: d-pads on VR controllers are the future (the Steam Frame has one, more controllers are expected), so
the chain carries them. The **client side is built** in the Steam Frame client (`jfbobier/airframexr-steamframe`, commit
`a948e0a2`, compile checked, never run). The **streamer side is this plan**, for the owner's next engine update: nothing below is
built. It touches the engine (`alvr/`, `tools/host/`, the IPC, `ovrshim/`), so it waits for that update.

## 1. Today

Read from the code on 2026-12-13 (`main` 7a04f1a, VDXR fork `da4a414`). A d-pad press is lost at every hop:

| Hop | What it does with buttons | D-pad today |
| --- | --- | --- |
| Client (headset) | binds the Touch profile, sends Touch-shaped buttons under Touch path IDs, reports the Touch profile (`ActiveInteractionProfile`) | Steam Frame client since `a948e0a2`: sent (section 2); other clients: none |
| ALVR server core (`alvr/server_core/src/input_mapping.rs`) | maps the client's buttons onto the emulated Quest controller (`automatic_bindings`, :235); an ID without a mapping is logged `Received button not mapped` and dropped (`map_button`, :579) | dropped |
| Host (`tools/host/src/tracking.rs`) | keeps the mapped buttons that are in `BUTTON_INFO` (:312) and turns them into bits (`HandState::apply`, :42) | no path, no bit |
| IPC (`ovrshim/ipc.h`, v41) | per hand: 5 click bits (A/X, B/Y, stick click, menu, system), 5 touch bits, trigger, squeeze, stick | no bit |
| Shim (`ovrshim/driver.cpp`, `GetControllerButtons`, :3031) | bits to LibOVR `ovrButton_*`; reports Touch controllers; `ovr_GetInt("HmdModel")` is VDXR's `OVRNull` stub, which returns the caller's default 0 | no bit |
| VDXR (fork) | has the Steam Frame controller profile for games since the 2026-12-10 merge (`docs/UPSTREAM.md`), switched on when `HmdModel` is 12 | dormant |

What VDXR already does when `HmdModel` is 12 (`HmdModel_SteamFrame`, `pch.h:87`): the controller type becomes `frame_controller`,
re-evaluated with every input state, not once per game (`action.cpp:1172`), and games are offered
`/interaction_profiles/valve/frame_controller_valve` (`mappings.cpp:675`). In that profile (`mappings.cpp:804`): d-pad = `ovrButton_Up`
/ `Down` / `Left` / `Right`, View = `ovrButton_Back`, Menu = `ovrButton_Enter`, bumpers = `ovrButton_LShoulder` / `RShoulder`, A/B/X/Y
= `ovrButton_A` / `B` / `X` / `Y` (all on the right controller). A game that suggested only Touch bindings keeps Touch
(`action.cpp:1731`).

## 2. The wire contract (built in the Steam Frame client)

The client keeps the stream Touch-shaped, so every streamer works unchanged, and adds the new inputs beside it:

- **Touch inputs**: the Touch-keyed actions are also bound to the Frame's own inputs. X, Y and Menu sit on the Frame's right
  controller; they keep their Touch meaning (left X/Y, left Menu). The thumbrest and the system button have no binding. The client
  still reports the Touch profile.
- **Seven extra inputs**, binary, sent on change in `ClientControlPacket::Buttons`, each under the ID of its own path
  (`alvr_common::hash_string(path)`, the scheme of every ALVR button ID):

  | Path | Frame control | LibOVR bit in VDXR's Frame profile |
  | --- | --- | --- |
  | `/user/hand/left/input/dpad_up/click` | d-pad up | `ovrButton_Up` |
  | `/user/hand/left/input/dpad_down/click` | d-pad down | `ovrButton_Down` |
  | `/user/hand/left/input/dpad_left/click` | d-pad left | `ovrButton_Left` |
  | `/user/hand/left/input/dpad_right/click` | d-pad right | `ovrButton_Right` |
  | `/user/hand/left/input/view/click` | View | `ovrButton_Back` |
  | `/user/hand/left/input/bumper/click` | left bumper | `ovrButton_LShoulder` |
  | `/user/hand/right/input/bumper/click` | right bumper | `ovrButton_RShoulder` |

- The paths are generic on purpose: any client whose controller has these controls sends the same IDs.
- Today's streamer drops them with one `Received button not mapped` info line per press and per release: harmless, and the
  first sign in a tester's streamer log that the client side works.

## 3. Streamer changes

1. **ALVR paths** (`alvr/common/src/inputs.rs`): add the seven paths to `BUTTON_INFO` (:88) as binary inputs of the left/right
   hand, so `BUTTON_INFO.get` finds them in the server core and in the host.
2. **Pass them through** (`alvr/server_core/src/input_mapping.rs`): in `ButtonMappingManager::new_automatic`, a `Passthrough`
   mapping from each of the seven IDs to itself, whatever the source profile (the emulated Quest controller has none of them, so
   `automatic_bindings` would never produce one). Manual mappings from the settings are left alone.
3. **Host** (`tools/host/src/tracking.rs`, `HandState::apply`): `dpad_up/click`, `dpad_down/click`, `dpad_left/click`,
   `dpad_right/click`, `view/click`, `bumper/click` set the new click bits below. Published through `nvh_ipc_publish_input` as
   today (the `clicks` word already carries them).
4. **IPC v42** (`ovrshim/ipc.h`):
   - click bits `kClickDpadUp = 32`, `kClickDpadDown = 64`, `kClickDpadLeft = 128`, `kClickDpadRight = 256`, `kClickView = 512`,
     `kClickBumper = 1024`;
   - a `HostToShim` field `uint32_t controllerModel`: 0 = Touch (today), 12 = Steam Frame (VDXR's value);
   - `kVersion` 41 → 42. Host and shim of different versions refuse each other, so they ship together.
   - The host sets `controllerModel` when a client connects, from the connected client's display name (`Steam Frame`, read
     from `client_connections` as `tools/host/src/session.rs:105` does), and back to 0 when it disconnects.
5. **Shim** (`ovrshim/driver.cpp`):
   - `GetControllerButtons` (:3031): the new bits to `ovrButton_Up` / `Down` / `Left` / `Right` (from either hand: LibOVR has
     one d-pad), `ovrButton_Back`, `ovrButton_LShoulder` / `RShoulder`.
   - `ovr_GetInt`: answer `"HmdModel"` with `controllerModel` when it is not 0, the caller's default otherwise and for every other
     name. The session handle is the driver (`OVRNull/api.cpp:78`, `DECLARE_INTEROP`), which reaches the IPC. Log the first query.
   - `tools/remote/build_shim.ps1` (:14-21): strip `OVRNull`'s `ovr_GetInt` stub (`stubs.cpp:213`) like the two audio stubs. Its
     pattern only matches `OVR_PUBLIC_FUNCTION(ovrResult)`; `ovr_GetInt` returns `int`, so widen it to `OVR_PUBLIC_FUNCTION\([^)]*\)`.
6. **VDXR**: no change (section 1).

Size: about 150 lines, mostly the shim and the host.

## 4. The standard Xbox d-pad

Owner, 2026-12-13: games get the d-pad as the standard Xbox d-pad. That means something different at each of three levels:

| Level | Who reads it | State |
| --- | --- | --- |
| LibOVR | VDXR | Done by this plan: `ovrButton_Up` / `Down` / `Left` / `Right` are LibOVR's Xbox d-pad bits (`OVR_CAPI.h`: they "map to both XBox D-Pad and directional buttons"). |
| OpenXR | VR games | VDXR passes the bits on through the Steam Frame profile only. It accepts bindings to `/interaction_profiles/microsoft/xbox_controller` but does not feed `/user/gamepad` (`action.cpp:628`: "We only support hands paths, not gamepad"): an Xbox-gamepad d-pad for VR games needs a VDXR change. |
| Windows XInput | flat games, UEVR-modded games | Needs a virtual Xbox controller driver, or an XInput hook in the game process (where the shim runs). UEVR hooks XInput itself, so ours could collide with it. First check whether UEVR binds the Steam Frame profile: if it does, its own XInput emulation gives these games the d-pad at no cost. |

First version: the LibOVR level (section 3). The XInput route is decided once a Frame tester shows what UEVR does with the Frame
profile.

## 5. To check before shipping

- **Finger sensing.** `HmdModel` 12 also sets `useControllerFingerSensing` for hand trackers (`hand_tracking.cpp:194`). The shim
  gives no finger data: check that a game asking for hand tracking gets no hands or neutral ones, not garbage.
- **Other readers of `HmdModel`.** In the VDXR fork only `action.cpp` and `hand_tracking.cpp` read it (`da4a414`); grep again
  after each upstream merge.
- **SteamVR's profile on the Frame.** The tester log of the client says whether SteamVR took the Frame bindings
  (`Steam Frame controller bindings suggested` / `refused`, `Interaction profile /user/hand/left: ...`). If it refused them, fix
  the client before the streamer side is worth building.
- **X/Y/Menu for Frame-profile games.** The client sends Frame X/Y as Touch left X/Y; the shim sets `ovrButton_X` / `Y`, which
  VDXR's Frame profile reads as the right controller's X/Y (one bit, both meanings). Menu: Touch left menu = `ovrButton_Enter` =
  Frame Menu. Expected right in both profiles; check in the lab.

## 6. Tests

- **Unit**: `HandState::apply` maps the seven inputs to their bits; the existing Touch inputs keep theirs.
- **Lab, no headset**: the mock client sends the seven IDs; the host log shows no `Received button not mapped` and the IPC
  carries the bits; an OpenXR probe that binds `frame_controller_valve` and Touch reads the d-pad actions with `controllerModel`
  12, and nothing changes with 0 (`e2e_baseline` as the regression).
- **Headset**: a Frame tester with a game that binds the Frame profile, and a Touch-only game (regression). The Vision Pro and
  the Quest send none of the seven inputs: nothing may change for them.

## 7. Later

- The Frame's d-pad, View and bumper **touch** inputs (VDXR keeps d-pad touch off "until Virtual Desktop 1.35"); a right-hand
  d-pad if a controller has one (`/user/hand/right/input/dpad_*`).
- Other controllers with a d-pad: the same paths; `controllerModel` from what the client reports instead of the display name.
- A Steam Frame headset profile in the GUI (panel size, field of view) once a tester's log gives them.
