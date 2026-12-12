#!/bin/bash
# Compiles the C# GUIs with the Windows Roslyn compiler through WSL interop (sources read over \\wsl.localhost, output in a
# Windows temp folder), the same flags as tools/remote/build_gui.ps1. A compile check only: the exes are not deployed.
R=$(cd "$(dirname "$0")/../.." && pwd)
CSC=$(ls "/mnt/c/Program Files (x86)/Microsoft Visual Studio/"*/BuildTools/MSBuild/Current/Bin/Roslyn/csc.exe 2>/dev/null | head -1)
# no Visual Studio Build Tools: the Roslyn compiler of a .NET SDK (C:\Program Files\dotnet), run by dotnet.exe, against the same Framework assemblies
STD=()
if [ -z "$CSC" ]; then
  DN="/mnt/c/Program Files/dotnet/dotnet.exe"; CSCDLL=$(ls "/mnt/c/Program Files/dotnet/sdk/"*/Roslyn/bincore/csc.dll 2>/dev/null | sort -V | tail -1)
  [ -x "$DN" ] && [ -n "$CSCDLL" ] || { echo "csc.exe not found under /mnt/c (no Build Tools, no .NET SDK)"; exit 1; }
  CSC=csc_sdk; csc_sdk() { "$DN" exec "$(wslpath -w "$CSCDLL")" "$@"; }
  STD=(/nostdlib "/r:C:\Windows\Microsoft.NET\Framework64\v4.0.30319\mscorlib.dll")
fi
WUSER=$(ls /mnt/c/Users | grep -vi 'public\|default\|all users' | grep -i "${WINUSER:-.}" | head -1)
T="/mnt/c/Users/$WUSER/AppData/Local/Temp/${AIRFRAMEXR_GUI_OUT:-airframexr_gui}"; mkdir -p "$T" || exit 1   # AIRFRAMEXR_GUI_OUT: another folder (a before/after comparison)
FW='C:\Windows\Microsoft.NET\Framework64\v4.0.30319'; SRC=$(wslpath -w "$R/tools/gui"); OUT=$(wslpath -w "$T")
REFS=(); for r in System.dll System.Core.dll System.Drawing.dll System.Windows.Forms.dll System.Web.Extensions.dll System.IO.Compression.dll System.IO.Compression.FileSystem.dll; do REFS+=("/r:$FW\\$r"); done
rc=0
# the window's texts (tools/gui/i18n): .resources through Windows PowerShell (tools/remote/i18n_resources.ps1), the English embedded in each exe, a satellite
# assembly per translation in <culture>\<exe name>.resources.dll (so the exes here run in every language: uitest --lang)
I18N=$(cd "$T" && powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(wslpath -w "$R/tools/remote/i18n_resources.ps1")" -Src "$SRC\i18n" -Out "$OUT\i18n" 2>&1 | tr -d '\r'); echo "$I18N"
[ -f "$T/i18n/Strings.resources" ] || { echo "error: the window texts (i18n/Strings.resx) did not compile"; rc=1; }
satellites() {   # $1 = the exe's assembly name
  for res in "$T"/i18n/Strings.*.resources; do
    [ -f "$res" ] || continue
    cul=$(basename "$res" .resources); cul=${cul#Strings.}; mkdir -p "$T/$cul"
    printf '[assembly: System.Reflection.AssemblyCulture("%s")]\r\n[assembly: System.Reflection.AssemblyVersion("1.0.0.0")]\r\n' "$cul" > "$T/i18n/satellite_$cul.cs"
    out=$(cd "$T" && "$CSC" /nologo /noconfig "${STD[@]}" /target:library "/out:$OUT\\$cul\\$1.resources.dll" "/resource:$OUT\i18n\Strings.$cul.resources,AirFrameXR.i18n.Strings.$cul.resources" "$OUT\i18n\satellite_$cul.cs" 2>&1 | tr -d '\r')
    echo "$out" | grep -q 'error CS' && { echo "$out"; rc=1; }
  done
}
# exe:sources, the lists of tools/remote/build_gui.ps1 (uitest.exe: the list of harness/uibuild.py)
TARGETS=(
  "AirFrameXR.exe:Common.cs Ui.cs Settings.cs Host.cs OpenXr.cs Firewall.cs GameRecords.cs PipelineModel.cs SessionCompiler.cs FovFit.cs UserFovProfiles.cs FovCard.cs FovPanel.cs AirFrameXR.cs FindHeadset.cs AudioRoute.cs VrGuard.cs Thresholds.cs Advanced.cs Configure.cs SettingsPanel.cs SettingsValues.cs WizardModel.cs TestRunner.cs Wizard.cs Profiles.cs Verdict.cs Advice.cs StatsCharts.cs GameStats.cs Calibrate.cs OpenComposite.cs MainForm.cs Lang.cs L.cs"
  "uitest.exe:Common.cs Ui.cs Settings.cs Host.cs OpenXr.cs Firewall.cs GameRecords.cs PipelineModel.cs SessionCompiler.cs FovFit.cs UserFovProfiles.cs FovCard.cs FovPanel.cs AirFrameXR.cs FindHeadset.cs AudioRoute.cs VrGuard.cs Thresholds.cs Advanced.cs Configure.cs SettingsPanel.cs SettingsValues.cs WizardModel.cs TestRunner.cs Wizard.cs Profiles.cs Verdict.cs Advice.cs StatsCharts.cs GameStats.cs Calibrate.cs OpenComposite.cs MainForm.cs Lang.cs L.cs UiTest.cs"
)
for t in "${TARGETS[@]}"; do
  exe=${t%%:*}; src=${t##*:}; echo "== $exe"
  FILES=(); for f in $src; do FILES+=("$SRC\\$f"); done
  EXTRA=("/win32manifest:$SRC\\app.manifest" "/resource:$SRC\\res\\logo_640.png,logo_640.png")
  EXTRA+=("/resource:$OUT\\i18n\\Strings.resources,AirFrameXR.i18n.Strings.resources")
  [ "$exe" = uitest.exe ] && EXTRA+=(/main:AirFrameXR.UiTest)
  out=$(cd "$T" && "$CSC" /nologo /noconfig "${STD[@]}" /target:winexe /platform:x64 /langversion:latest /nowarn:1701,1702 "${REFS[@]}" "${EXTRA[@]}" "/out:$OUT\\$exe" "${FILES[@]}" 2>&1 | tr -d '\r'); echo "$out"; echo "$out" | grep -q 'error CS' && rc=1
  satellites "${exe%.exe}"
done
echo "== fov_profile.exe"; out=$(cd "$T" && "$CSC" /nologo /noconfig "${STD[@]}" /target:exe /platform:x64 /langversion:latest "/r:$FW\\System.dll" "/r:$FW\\System.Core.dll" "/r:$FW\\System.Web.Extensions.dll" "/out:$OUT\\fov_profile.exe" "$SRC\\FovFit.cs" "$SRC\\FovProfileTool.cs" 2>&1 | tr -d '\r'); echo "$out"; echo "$out" | grep -q 'error CS' && rc=1
echo "check_gui: $([ $rc = 0 ] && echo OK || echo FAILED)"; exit $rc
