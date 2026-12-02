AirFrameXR, refactor build: the live test in five scenarios
===========================================================

Each numbered file starts AirFrameXR with one set of switches. The switches are environment variables of the streamer:
they hold for that start only, nothing is stored (scenario 5 alone changes one setting, and 1 to 4 put it back).

How
  1. Close AirFrameXR completely (launcher, streamer, tray icon). A scenario refuses to start while it runs.
  2. Double-click a numbered file. AirFrameXR starts; connect the headset, start the game.
  3. Play the same game at the same spot for 5 to 10 minutes: frame generation x2, neural, your usual settings.
  4. Close AirFrameXR from the launcher, then start the next file.

Order: 1, 2, 1, 2 (same spot), then 5. Run 3 and 4 only if 1 shows a fault that 2 does not.

  1_new_paths.bat         every new path on. This is the build as it is meant to ship.
  2_old_paths.bat         the reference: every path that has a way back is put back.
  3_old_camera_turn.bat   only the camera turn goes back (measured from the optical flow again).
  4_old_output_pass.bat   only the generated output goes back to two passes.
  5_qp_map.bat            foveation by the encoder's QP map only: the whole frame is sent, no warp.

What to look at
  1 against 2   A picture at all, no ERROR in the streamer window. Generated frames: straight, not shifted, the mask's
                corners black, the edges not shimmering. Turning with the stick: no trail, no jump, no doubled turn.
                Closing the streamer: no hang (it takes 1 to 2 s longer than 1.5.4, at most 4 s). A reconnect after the
                headset slept. Numbers: displayed fps, repeated display periods, the latency's parts (the run record).
  3             if turning with the stick was wrong in 1 and right in 2: is it right here? Then it is the new measurement.
  4             if generated frames were wrong in 1 and right in 2: are they right here? Then it is the direct output.
                Also the place to compare the edges of generated frames with 1.
  5             the decode time first (the VR guard warns above 10 ms on the Vision Pro), displayed fps, then the picture:
                the centre's sharpness, the edges (softer is expected, blocky is not), the mask's corners.

Not in these files, and why
  Layer rectangle (shim)   off in this build. In the logs of 7 games the menus and screens cover 41 to 100 % of an eye:
                           nothing to gain there.
  Precise release (shim)   on. It changes the age of the game's pose by 1 to 2 ms, which a headset session cannot show:
                           the lab measures it. Way back: setx OVRSHIM_PRECISE_RELEASE 0, then restart Steam and the game.
  Packet pacing            off. One open defect in the loopback test; the lab first.
  Intra refresh            off. Each headset's decoder must be shown to recover without a key frame; the lab first.

Every start writes its scenario to logs\live_test_scenarios.txt, and the host writes the switches in force into its log
("effective configuration", with AIRFRAMEXR_LIVE_TEST=<scenario>). After the session, keep the logs folder and
config\games.json: they are what the lab A/B starts from.
