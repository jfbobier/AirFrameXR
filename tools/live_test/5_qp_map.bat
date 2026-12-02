@echo off
setlocal
rem Scenario 5, foveation by the QP map only: the whole frame is sent (no warp), the encoder gives the edges fewer bits; every new path on.
rem It changes video.encode_profile in config\airframexr.json to qp-map; scenarios 1 to 4 put the previous profile back.
rem Watch the decode time first (the headset decodes about three times the pixels): the VR guard says so in the streamer window.
set AIRFRAMEXR_FG_TURN_SOURCE=
set AIRFRAMEXR_FG_NEURAL_PREP_CACHE=
set AIRFRAMEXR_FG_DIRECT=
set AIRFRAMEXR_VIDEO_QUEUE_FRAMES=
set AIRFRAMEXR_PACKET_PACE_MS=
set AIRFRAMEXR_INTRA_REFRESH=
call "%~dp0_start.bat" "5_qp_map" qp-map
