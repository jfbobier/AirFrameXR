# How FOV restriction works

What a field of view is, how games use it, and how AirFrameXR tells a game a smaller one so that it renders only what the lens shows. This
page was the README's section of the same name until the README was trimmed (2026-12-02); it describes the mechanism as of 1.3.5. What 1.4
added (the Vision Pro app declaring the box it is sent, the picture presets, the mask): [ARCHITECTURE.md](ARCHITECTURE.md#field-of-view-in-14)
and [FOV_CONTRACT_PLAN.md](FOV_CONTRACT_PLAN.md).

**What a field of view is.** A headset image is a window onto the world, and OpenXR describes the window by four angles from the eye's view axis to its edges: left, right, up and
down (`XrFovf`). Renderers use their tangents, because a flat projection is linear in the tangent: the picture is a rectangle spanning `tan(left) + tan(right)` across and
`tan(up) + tan(down)` down, and a pixel density is "pixels per unit of tangent". The four angles are rarely equal: the nose side is smaller than the outer side. The Vision Pro's app
declares (left eye, the right is its mirror, outer = away from the nose):

| Edge | Outer | Inner | Up | Down |
|---|---|---|---|---|
| declared angle | 60.8 deg | 45.6 deg | 50.6 deg | 45.6 deg |
| declared tangent | 1.79 | 1.02 | 1.22 | 1.02 |

That is 106 x 96 degrees, with a recommended image of 3552 x 3200 per eye. The Quest 3 declares 94 x 99 degrees and shows all of it. The Vision Pro does not: measured with a grid
([docs/AVP_FOV.md](AVP_FOV.md), one person, left eye, a first estimate) it shows about 80 x 74 degrees of the 106 x 96 it declares (tangents 1.69 x 1.49 instead of
2.81 x 2.24), so about half the pixels of the frame land outside what you can see.

**How games use it** (we read UEVR's OpenXR path to see). An OpenXR game asks the runtime two things when it starts. `xrEnumerateViewConfigurationViews` returns the recommended image
size per eye; `xrLocateViews` returns, with each eye's pose, the four angles. UEVR builds its projection from those angles, creates the swapchain at the recommended size (times its own
resolution slider), renders, and submits a projection layer carrying the same angles and size. It does not use a visibility mask, and nothing in the handshake announces a change
later, so a game takes these values once, when it starts. The runtime reads them once too (VDXR latches them at system creation). The consequence is the lever: **the game renders
what it is told it has**. Tell it a smaller field of view and a proportionally smaller image, and a GPU-bound game does less work.

**How AirFrameXR uses it.** The headset's real window is the contract with the client: the Vision Pro app maps the stream frame over the field of view it declared, so the frame
must keep covering all of it. Only the game is told something else. With the Vision Pro, the frame flow is:

![Frame size at each step on the Vision Pro with the measured visible field of view and foveation](images/fov-pipeline-frame-sizes.svg)

1. **The headset declares its views** when it connects (the app sends the render frustum, `views_config`). The host saves them in `config\airframexr_views.json`; the FOV card in the launcher
   uses them to offer only the profiles that fit.
2. **You choose what the game is told**: in the launcher's field of view card, pick *FOV restriction* and a profile (four tangents: outer, inner, upper, lower). A copy of
   the profile goes into `airframexr.json`; the values are never more than the headset's. For the Vision Pro, [docs/AVP_FOV.md](AVP_FOV.md) gives the visible window and the calibrated values that fit it (0.97 / 0.71 / 0.69 /
   0.63, the standard calibration copied into your profiles). The host turns them into per-edge fractions of the headset's tangents and publishes them to the shim.
3. **The shim answers the game** at its next start: `GetEyeFov` returns the restricted angles, and the recommended size is the stream's eye size scaled by the restricted span on
   each axis (about 2800 x 2500 for the row above with the AirFrameXR client's own visible limit declared, about 68 % of the pixels: computed, not measured). The game renders that, with the restricted projection.
4. **Composition puts it back where it belongs.** The shim maps the game's layer into a frame that covers the headset's whole field of view (3552 x 3200 per eye), the margin the game
   did not render stays black, and the picture sits where those angles fall in the frame.
5. **The foveation warp, encode, network and decode do not know.** Both eyes go through ALVR's foveation warp into one 4224 x 1664 frame and through NVENC as before. The black
   margin lies in the periphery, which the warp shrinks the most, so it is 51 % of the composed frame but 34 % of the stream frame, and black blocks cost almost no bits.
6. **The client unwarps** and maps the frame over the declared field of view, as always. The margin shows as black at the edges, outside what the lens shows anyway (for the values
   above).

So the saving is the game's GPU work only; encode time, bitrate, decode time, frame generation and the headset app are unchanged. A game that is not GPU-bound gains nothing. The values
**need a streamer restart** (the FOV card in the launcher closes the streamer for you when you change one, and you start it again when you are done; a running game keeps the picture it started with, so unticking the restriction shows nothing new until then), and the override remembers the headset's field of view it was made for: connected to a headset whose field of view differs (a Quest after a Vision Pro), it is not applied and the window says so (on a Quest, a lower of 1.00 would cut its 55-degree
down edge); ticking again starts from the new headset's own values.

**Spending the saving: "Spend the savings on quality" (1.3.5).** The panel shows what the restriction saves: *without the restriction the game would render 3552 x 3200 per eye (11.4 Mpx); with it, 1628 x 1264 (2.1 Mpx), a saving of 82 %* (the numbers are yours: the resolution you declared in Settings, or the headset profile's own, 3552 x 3200 for a Vision Pro, over the box the game is told). Unticked, the game renders the least that matches the stream's own pixel density. Ticked, you choose a percentage of the pixels the same box would have at your declared resolution: **100 % is pixel for pixel with it** (about 2126 x 1886, 4.0 Mpx, still a saving of 65 %), the lowest value is the stream's density, and above 100 % (a second tick, "allow above 100 %") is supersampling up to the stream's own size (2720 x 2144 at 275 Mbps, 146 %): cleaner edges, more GPU time, no detail the stream cannot carry (about a thousand pixels per tangent at 275 Mbps). It is one number committed once (Enter, leaving the box, or a moment after you stop typing), not a slider that wrote the settings on every move. The percentage is turned into the engine's quality (a blend of the floor and the ceiling size) each time the stream size or the box changes; the engine blends the two sizes linearly, so the shape of the size differs a little from pixel for pixel at the same pixel count. A size you type in Settings is kept (the stream no longer follows the bitrate, the foveation is still computed for it; the *Automatic* button gives the bitrate's size back) and is also your declared resolution. A number box or a slider no longer changes by a scroll of the mouse wheel unless you have clicked into it: the wheel scrolls the page.

**The foveation follows your choice (Vision Pro, 1.3.5).** ALVR's foveation keeps a band of the frame at full density and compresses the rest. Apple's compositor already discards detail at the edges of the display (a rasterization map, static and identical on the two headsets measured). The launcher computes the band and the compression from that map and from your choice, and writes them into `session.json`: at each streamer start, when you save Settings and every time you choose a restriction. With no restriction the band follows Apple's map; with one, it is centred on your window (plus two degrees), since the game draws nothing outside it. **It is always milder than ALVR's own defaults** (a centre at least 10 % larger than 0.45 x 0.40, an edge ratio at least 20 % below 4 / 5), and it adds only about 60 % of what Apple's map already loses, so the edges stay clean (a first version compressed exactly as much as Apple does and looked over-compressed on a headset). The stream size follows your constant bitrate (the profile's 0.474 bits per pixel), never above Apple's own density or NVENC's width; a size or foveation numbers you type in Settings are left alone until the next choice. A Quest keeps the profile's numbers: there is no Meta map.

**Calibrate it yourself.** Launcher > field of view card > *Manage profiles and calibrate...* > *Calibrate (1 min, headset on)*: see *Calibrate your own field of view* in the [README](../README.md#what-it-looks-like) and [FOV_CALIBRATION.md](FOV_CALIBRATION.md). The profile file format is in [docs/HMD_PROFILES.md](HMD_PROFILES.md). New in 1.3.5; checked on the PC and in the lab, not yet on a headset.

**What is not known yet.** The visible window is one person's left eye at one fit of the headset; it moves with the seal, glasses inserts and IPD, so start from the recommended row
(visible + 3 degrees) and check the corners for black with `fovgrid.exe` ([docs/FOV_GRID.md](FOV_GRID.md)). The Vision Pro profile carries the measured window and the suggested render quality (25 %), and they are copied into your profiles once for the matching headset, never applied by themselves ([docs/HMD_PROFILES.md](HMD_PROFILES.md)). The feature is covered by lab scenarios (the app gets exactly the tangents
and recommended size, the margin is black, the picture sits inside it) and has not been tried in a real game. The bigger lever, spending the stream's own pixels on the visible window
only, needs the client to declare that window; the host alone cannot do it. Details and keys: [docs/EXPERIMENTAL_SWITCHES.md](EXPERIMENTAL_SWITCHES.md).
