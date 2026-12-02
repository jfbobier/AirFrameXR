@echo off
setlocal
rem Scenario 1, the build as it is meant to ship: every new path on (no switch set).
rem The main run. Play as usual: frame generation x2 neural, turn with the stick, open a menu, close the streamer from the launcher at the end.
set AIRFRAMEXR_FG_TURN_SOURCE=
set AIRFRAMEXR_FG_NEURAL_PREP_CACHE=
set AIRFRAMEXR_FG_DIRECT=
set AIRFRAMEXR_VIDEO_QUEUE_FRAMES=
set AIRFRAMEXR_PACKET_PACE_MS=
set AIRFRAMEXR_INTRA_REFRESH=
call "%~dp0_start.bat" "1_new_paths" keep
