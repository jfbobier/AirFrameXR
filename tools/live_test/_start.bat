@echo off
rem Shared part of the live-test scenarios (docs\PLAN_REFACTOR_LIVE_TESTS.md, section 0). Called by the numbered files:
rem   _start.bat <scenario name> <encode profile: keep | qp-map>
rem The numbered file has set the scenario's environment variables: the streamer started here, and the host it starts, inherit them.
rem The host writes them into its log (the "effective configuration" line), with AIRFRAMEXR_LIVE_TEST = the scenario's name.
set "LT_ROOT=%~dp0.."
if not exist "%LT_ROOT%\AirFrameXR.exe" set "LT_ROOT=%~dp0."
if not exist "%LT_ROOT%\AirFrameXR.exe" (
  echo AirFrameXR.exe was not found next to this folder: keep these files in AirFrameXR\extras.
  pause
  exit /b 1
)
rem a streamer that is already running keeps the switches it was started with
for %%P in (AirFrameXR.exe launcher.exe streamer.exe alvr_host.exe) do (
  tasklist /fi "imagename eq %%P" 2>nul | find /i "%%P" >nul && (
    echo.
    echo %%P is running. Close AirFrameXR completely ^(the launcher, the streamer, the tray icon^), then start this scenario again.
    pause
    exit /b 1
  )
)
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0_encode_profile.ps1" "%LT_ROOT%\config" %2
if errorlevel 1 (
  pause
  exit /b 1
)
set "AIRFRAMEXR_LIVE_TEST=%~1"
if not exist "%LT_ROOT%\logs" mkdir "%LT_ROOT%\logs"
>>"%LT_ROOT%\logs\live_test_scenarios.txt" echo %DATE% %TIME%  %~1
echo.
echo Scenario %~1: starting AirFrameXR. Start the game after the headset is connected.
echo To change scenario: close AirFrameXR completely, then start another numbered file.
start "" /d "%LT_ROOT%" "%LT_ROOT%\AirFrameXR.exe"
exit /b 0
