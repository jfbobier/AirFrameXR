@echo off
setlocal
rem Scenario 2, the reference: every path that has a way back is put back (the camera turn from the optical flow, no prep reuse,
rem the generated output in two passes, the video queue at 1024 frames). What has no switch stays new (the send path, the statistics, the exit).
rem Alternate with scenario 1 on the same game and spot. If 1 shows a fault and 2 does not, scenarios 3 and 4 say which path it is.
set AIRFRAMEXR_FG_TURN_SOURCE=
set AIRFRAMEXR_FG_NEURAL_PREP_CACHE=
set AIRFRAMEXR_FG_DIRECT=
set AIRFRAMEXR_VIDEO_QUEUE_FRAMES=
set AIRFRAMEXR_PACKET_PACE_MS=
set AIRFRAMEXR_INTRA_REFRESH=
set AIRFRAMEXR_FG_TURN_SOURCE=flow
set AIRFRAMEXR_FG_NEURAL_PREP_CACHE=0
set AIRFRAMEXR_FG_DIRECT=0
set AIRFRAMEXR_VIDEO_QUEUE_FRAMES=1024
call "%~dp0_start.bat" "2_old_paths" keep
