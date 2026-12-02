@echo off
setlocal
rem Scenario 4, a diagnostic and a picture comparison: only the generated output goes back to two passes; everything else as scenario 1.
rem Run it if generated frames look bent, shifted or shimmer at the edges in scenario 1, and to compare the edges side by side with scenario 1.
set AIRFRAMEXR_FG_TURN_SOURCE=
set AIRFRAMEXR_FG_NEURAL_PREP_CACHE=
set AIRFRAMEXR_FG_DIRECT=
set AIRFRAMEXR_VIDEO_QUEUE_FRAMES=
set AIRFRAMEXR_PACKET_PACE_MS=
set AIRFRAMEXR_INTRA_REFRESH=
set AIRFRAMEXR_FG_DIRECT=0
call "%~dp0_start.bat" "4_old_output_pass" keep
