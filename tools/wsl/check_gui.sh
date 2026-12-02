#!/bin/bash
# Compiles the C# GUIs with the Windows Roslyn compiler through WSL interop (sources read over \\wsl.localhost, output in a
# Windows temp folder), the same flags as tools/remote/stage16_gui.ps1. A compile check only: the exes are not deployed.
R=$(cd "$(dirname "$0")/../.." && pwd)
CSC=$(ls "/mnt/c/Program Files (x86)/Microsoft Visual Studio/"*/BuildTools/MSBuild/Current/Bin/Roslyn/csc.exe 2>/dev/null | head -1)
[ -n "$CSC" ] || { echo "csc.exe not found under /mnt/c"; exit 1; }
WUSER=$(ls /mnt/c/Users | grep -vi 'public\|default\|all users' | grep -i "${WINUSER:-.}" | head -1)
T="/mnt/c/Users/$WUSER/AppData/Local/Temp/airframexr_gui"; mkdir -p "$T" || exit 1
FW='C:\Windows\Microsoft.NET\Framework64\v4.0.30319'; SRC=$(wslpath -w "$R/tools/gui"); OUT=$(wslpath -w "$T")
REFS=(); for r in System.dll System.Core.dll System.Drawing.dll System.Windows.Forms.dll System.Web.Extensions.dll System.IO.Compression.dll System.IO.Compression.FileSystem.dll; do REFS+=("/r:$FW\\$r"); done
rc=0
# exe:sources, the lists of tools/remote/stage16_gui.ps1 (uitest.exe: the list of harness/uibuild.py)
TARGETS=(
  "streamer.exe:Common.cs Ui.cs Settings.cs Host.cs OpenXr.cs Firewall.cs GameRecords.cs PipelineModel.cs SessionCompiler.cs FovFit.cs UserFovProfiles.cs AirFrameXR.cs FindHeadset.cs AudioRoute.cs VrGuard.cs Thresholds.cs"
  "configure.exe:Common.cs Ui.cs Settings.cs Host.cs OpenXr.cs Firewall.cs GameRecords.cs PipelineModel.cs SessionCompiler.cs AudioRoute.cs FovFit.cs UserFovProfiles.cs FovCard.cs FovPanel.cs Advanced.cs Configure.cs SettingsPanel.cs SettingsValues.cs WizardModel.cs TestRunner.cs Wizard.cs Profiles.cs Verdict.cs Advice.cs Thresholds.cs"
  "launcher.exe:Common.cs Ui.cs OpenXr.cs Firewall.cs OpenComposite.cs Launcher.cs"
  "AirFrameXR.exe:Stub.cs"
  "calibrate.exe:Common.cs Ui.cs Settings.cs WizardModel.cs Thresholds.cs FovFit.cs UserFovProfiles.cs FovCard.cs Calibrate.cs Profiles.cs"
  "performance.exe:Common.cs Ui.cs Settings.cs GameRecords.cs StatsCharts.cs GameStats.cs"
  "tray.exe:Common.cs Ui.cs Settings.cs Host.cs Tray.cs"
  "uitest.exe:Common.cs Ui.cs Settings.cs Host.cs OpenXr.cs Firewall.cs GameRecords.cs PipelineModel.cs SessionCompiler.cs Advanced.cs Configure.cs SettingsPanel.cs SettingsValues.cs WizardModel.cs TestRunner.cs Wizard.cs Profiles.cs Verdict.cs Advice.cs OpenComposite.cs StatsCharts.cs FindHeadset.cs AudioRoute.cs AirFrameXR.cs Launcher.cs GameStats.cs FovFit.cs Calibrate.cs UserFovProfiles.cs FovCard.cs FovPanel.cs VrGuard.cs Thresholds.cs UiTest.cs"
)
for t in "${TARGETS[@]}"; do
  exe=${t%%:*}; src=${t##*:}; echo "== $exe"
  FILES=(); for f in $src; do FILES+=("$SRC\\$f"); done
  if [ "$exe" = AirFrameXR.exe ]; then EXTRA=("/win32manifest:$SRC\\app.stub.manifest"); else EXTRA=("/win32manifest:$SRC\\app.manifest" "/resource:$SRC\\res\\logo_640.png,logo_640.png"); fi   # the stub: its own manifest, no picture
  [ "$exe" = uitest.exe ] && EXTRA+=(/main:AirFrameXR.UiTest)
  out=$(cd "$T" && "$CSC" /nologo /noconfig /target:winexe /platform:x64 /langversion:latest /nowarn:1701,1702 "${REFS[@]}" "${EXTRA[@]}" "/out:$OUT\\$exe" "${FILES[@]}" 2>&1 | tr -d '\r'); echo "$out"; echo "$out" | grep -q 'error CS' && rc=1
done
echo "== fov_profile.exe"; out=$(cd "$T" && "$CSC" /nologo /noconfig /target:exe /platform:x64 /langversion:latest "/r:$FW\\System.dll" "/r:$FW\\System.Core.dll" "/r:$FW\\System.Web.Extensions.dll" "/out:$OUT\\fov_profile.exe" "$SRC\\FovFit.cs" "$SRC\\FovProfileTool.cs" 2>&1 | tr -d '\r'); echo "$out"; echo "$out" | grep -q 'error CS' && rc=1
echo "check_gui: $([ $rc = 0 ] && echo OK || echo FAILED)"; exit $rc
