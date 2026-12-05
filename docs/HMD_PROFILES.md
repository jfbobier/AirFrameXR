# Headset profiles

AirFrameXR cannot test every headset, and it does not try to know them all. A **profile** is one small JSON file that says how a given headset
(and its client app) should be configured. Profiles are **shared among users, peer to peer** (the AirFrameXR Discord, like UEVR profiles): the
program never downloads anything, there is no central database. The repository only holds a **template** and the **Apple Vision Pro** profile (the
project's first target), which ships in the package as an example.

## Using a profile

**Import profile...** on the wizard's headset page opens a file picker. It reads the profile, shows what ALVR reports about *your* headset next to what
the profile expects, and warns about every mismatch (name, panel resolution, refresh rates, 10-bit, foveation, a stream larger than the panel) without
ever refusing: a profile written on a Quest 2 usually suits a Quest 3, so you decide. On a yes it copies the file into `config\profiles\` (you can
also drop the file there yourself) and uses it for this run.

At the handshake the setup wizard (`configure.exe`) matches the headset's handshake
against every profile it finds (`profiles\` shipped with the package, then `config\profiles\`; your file replaces a shipped one with the same `id`):

1. **Identify.** The handshake gives the headset name, the default view resolution and the supported refresh rates. A profile matches when its
   `match` fields hold: `name_contains` (any), `default_view_resolution` (equal to one of the pairs), `supported_refresh_rates_include` (all present). No match: a generic
   proposal built from what the headset advertised, marked as such.
2. **Propose.** The profile's `stream` values and one **network variant** (the bitrate depends on your Wi-Fi: you pick the line that describes yours,
   for instance after a bad earlier run). The wizard shows everything and lets you change it before anything runs.
3. **Verify.** The wizard does not search for a configuration or measure your bandwidth: it checks *this* configuration on *this* PC and gives a
   verdict with what it saw: encode time against the frame period, a network check at the configured bitrate (packet loss, frame rate held, network latency not rising), a
   **scene test** (Littlest Tokyo streamed through the real pipeline with your head pose: tracking arrives, frames, latency, decode and headset queues),
   audio, and **whether split encoding really engaged** (its own row: engines and strips per frame from the encoder test and the live stream; a GPU that
   cannot split is flagged).
4. **Save.** The values go into `config\session.json` and `config\airframexr.json`, then the profile's `session_overrides` are written into
   `session.json`. A profile with a measured field of view (key `fov`, docs/AVP_FOV.md) does **not** apply it by itself any more (1.3.4): it is copied into the user's own profiles
   (`config\user_fov_profiles.json`, see below) and the wizard's last page, **Field of view**, proposes it (no restriction is always a valid choice); the launcher's FOV card changes it later.

## Exporting yours

At the end of the wizard (the configuration page) **Export profile...** saves the configuration you ended up with as a profile file, ready to share:
the headset's identity exactly as ALVR declared it at the handshake (`exported_by.alvr_declared`: name, hostname, panel, refresh rates, codec
capabilities, gamma), the stream settings, the ALVR settings you changed from the shipped defaults (`session_overrides`; machine-specific ones such as
audio device names are left out), your bitrate with a one-line description of your network, and the numbers of the verdict (`verified`: GPU, frames
shown, latency, packet loss, encode time, whether split encoding engaged). You can type your name and the network description first; edit the
file by hand (notes, more network variants) before sharing if you like.

## Making or editing a profile

Copy `profiles\template.profile.json`, rename it `<headset>.profile.json`, fill in values **you have run**, and share it. Keys (all optional except
`id`, `stream`, `network`):

| key | meaning |
|---|---|
| `id`, `display_name`, `author` | identity; the same `id` replaces another file's profile |
| `match` | `name_contains` [strings], `default_view_resolution` [w, h] or a list of them (the Vision Pro profile lists 3660x3200 and the 3776x3648 older clients declare), `supported_refresh_rates_include` [Hz] |
| `stream` | `eye_resolution` [w, h], `fps`, `codec` (hevc), `bit_depth`, `full_range`, `encoding_gamma`, `foveated`, `split_encode` (0-3), `protocol` (udp/tcp) |
| `network` | `default` (variant id) and `variants[]`: `id`, `label`, `bitrate_mbps` |
| `fov` | optional, a measured visible window (see below): `visible_deg` {outer, inner, upper, lower} (degrees from the view axis to the edge of what the headset shows), `margin_deg` (default 3), `render_quality` (0 to 1), `source` (`standard`, `starting-point`, or `author` = one wearer's fit, listed, never proposed), `note`; `client_fov_scale` was removed in 1.4 (dead advice on our client). Optional since 1.4 (older readers ignore them): `tan` (the exact tangents, used instead of `visible_deg` when present), `tan_left` / `tan_right` (each eye's own), `mask` {`kind`: `corner_fraction_v1`, `left`, `right`: four corner fractions each, upper-outer, upper-inner, lower-inner, lower-outer; see `docs/ARCHITECTURE.md`, "Field of view in 1.4"}. `revision` (1.5.2: a shipped profile of a higher revision replaces its copy in the user's store once; a deleted copy stays deleted). Shipped Vision Pro windows: AVP optimized performance, AVP optimized trade-off (with a mask; since 1.5.2 the same window and mask for both eyes, revision 2), AVP optimized quality. Since 1.5.2 the field of view windows are the Vision Pro's only: a Quest or another headset runs on its own view |
| `display` | optional (2.0): `ppd`, the headset's own sharpness in pixels per degree across on average (the panel's width per eye over its horizontal field of view in degrees: Quest 3 21.5, Quest 3S and Quest 2 20.6, Quest Pro 18.8), `panel` [w, h], the panel per eye it is quoted for (Quest 3 2064 x 2208, Quest 3S and Quest 2 1832 x 1920, Quest Pro 1800 x 1920), `source`, `note`. The Statistics page puts the game and the stream on that scale: width / panel width x `ppd` (a stream of the panel's width is the panel's sharpness); without `panel` it divides by the declared field of view in degrees, without `ppd` the headset's figure is left out. A profile with a `ratemap` (the Vision Pro) is measured at the centre of the view instead, against the map's full-rate density (2292 px per tangent unit, 40 px/deg): its compositor samples the stream through that map |
| `session_overrides` | ALVR session settings as dotted paths into `config\session.json`, for example `session_settings.video.encoder_config.nvenc.quality_preset.variant`: `"P3"` |
| `notes`, `verified` | what another user should know; GPU, client, date and result of the runs that back the values |

A profile only changes this PC's configuration files, and only when you run the wizard and save.

### A measured field of view (`fov`)

A headset does not always show the whole field of view it declares (the Vision Pro declares 106 x 96 degrees and shows about 80 x 74: [AVP_FOV.md](AVP_FOV.md)). A profile can carry the
measured window: the angle from the view axis to each visible edge, a margin to add, and a render quality to suggest. Nothing applies it by itself. The launcher and the wizard look up the shipped profile whose `match.name_contains` fits the saved headset's name and, if it has `fov`, copy
`tan(visible + margin)` (rounded to two decimals) into the user's profiles **once** (a profile the user deleted is not copied again): the Vision Pro's standard calibration, and for the Quest 3 a **starting point**
(`"source": "starting-point"`: 51 / 40 / 43 / 54 degrees, the declared 54 / 40 / 44 / 55 trimmed by what Road to VR measured as never visible, about 10 % fewer game pixels, from one published measurement, not tested here).
The user picks it in **Advanced settings** > **Field of view (what the game renders)** or at the wizard's Field of view step. Values from another person's fit may not fit
yours: check the corners for black with `fovgrid.exe` ([FOV_GRID.md](FOV_GRID.md)), or calibrate.

### A calibration-only profile

**Advanced settings** > **Field of view (what the game renders)** > **Manage profiles and calibrate...** > **Calibrate now** (the eye calibration wizard, `bin\calibrate.exe`, [FOV_CALIBRATION.md](FOV_CALIBRATION.md)) and the bundle's `fov_profile.exe` write a profile that has `match` and `fov`
and **no `stream` and no `network`**. It is never offered as a stream profile (the wizard's matching skips it, so it cannot replace the stream settings of the headset's own profile); only its field
of view is used. Three ways in: the calibration tool keeps it in the user's profiles and applies it; the profile manager's **Import a file...** adds it to the user's profiles; the wizard's **Import profile...** accepts it and adds its field of view to them (it is chosen at the Field of view step).

## Starting-point profiles for other headsets

`profiles\` also holds small starting points for the Meta Quest 2, 3, 3S and Pro and the Pico 4 / 4 Ultra. They are **compiled from public guidance, not tested by
this project** (they have no `verified` entry, and say so): HEVC at 100-150 Mbps (two network variants), foveated encoding on, 90 Hz (72 Hz for the Pico 4), and everything else
left to ALVR's and the headset's own defaults (resolution, gamma, encoder details). The sources are listed in each file (mainly ALVR's wiki, Settings tutorial). If you
have run one of them, improve it and share it: that is what the `verified` section is for.

## The Apple Vision Pro profile

`profiles\apple-vision-pro.profile.json`: 3648x3200 per eye (Apple's panel, 3660x3200 floored to ALVR's 32-pixel alignment; it was 3552x3200 until 2026-11-08, within 3 % of the panel) at 90 fps, HEVC 10-bit, ALVR foveated encoding (centre 0.45 x 0.4, shift 0.4 / 0.1, edge
ratio 4 x 5: a 4224x1664 encoded frame at the former 3552 wide, about 3 % more now), split encoding 3, 300 Mbps on a good Wi-Fi 6/6E link, plus the 22 ALVR settings the author tuned by A/B testing on stock ALVR + SteamVR (QuestPro emulation, NVENC P3 without multi-pass,
CABAC, 1.5 buffered frames, no microphone, the VideoToolbox low-latency option, chroma-key passthrough, ...). They are also the defaults of
`config\session.default.json` in the package (the author's session, foveated, 300 Mbps). Foveated is the measured choice on the RTX 5090: encode 3.1 ms against
7.7 ms for the full 7104x3200 frame, a lighter headset decode, and three times the bits per pixel at the same bitrate; the full frame looked no better. The
full frame (encode profile `full-split`) remains selectable in the Settings window.

It also carries the Vision Pro's measured visible window (`fov`: 43.8 / 35.4 / 34.6 / 31.4 degrees outer / inner / upper / lower, margin 0, render quality 0 = no oversampling, all the savings go to performance; calibrated, see [FOV_CALIBRATION.md](FOV_CALIBRATION.md)), which is copied into the user's profiles as "Apple Vision Pro (standard calibration)" (tangents 0.97 / 0.71 / 0.69 / 0.63), and recommends 0.8 for the visionOS app's own FoV Scale (a line under the profile list and in the wizard's proposal). One person, one fit, not yet tried in a game; the note in the profile says so.

## Your own field-of-view profiles (`config\user_fov_profiles.json`)

Every calibration you keep (the calibration wizard's "Use this field of view" and "Save a copy...") and every valid set of numbers you enter by hand is stored in `config\user_fov_profiles.json`,
apart from the settings, so an upgrade that replaces the shipped files does not lose them. `bin\configure.exe --fov` opens the manager: the list with a map of the selected profile (the
headset's own box dashed, the measured window with its rays for a calibration), **Delete** and **Rename**, **Enter values by hand** (tangents or degrees; **red** when the numbers cannot
be a field of view: not a number, 0 or below, 90 degrees or more, above what the headset shows; **yellow** when they can but look strange: degrees typed as tangents, very different sides,
a very small or very wide window, under half the headset's area; the Add button stays grey until the four values are usable), **Calibrate now** and **Check with fovgrid** (starts the streamer if needed and draws the chosen rectangle on the degree grid).
Deleting the profile that is in use switches the restriction off. Changing the restriction needs a streamer restart.
