@echo off
setlocal
rem Scenario 3, a diagnostic: only the camera turn goes back to the optical flow; everything else as scenario 1.
rem Run it if turning with the stick looks wrong in scenario 1 (the picture trails, jumps or doubles while turning) and right in scenario 2.
set AIRFRAMEXR_FG_TURN_SOURCE=
set AIRFRAMEXR_FG_NEURAL_PREP_CACHE=
set AIRFRAMEXR_FG_DIRECT=
set AIRFRAMEXR_VIDEO_QUEUE_FRAMES=
set AIRFRAMEXR_PACKET_PACE_MS=
set AIRFRAMEXR_INTRA_REFRESH=
set AIRFRAMEXR_FG_TURN_SOURCE=flow
call "%~dp0_start.bat" "3_old_camera_turn" keep
