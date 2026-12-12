#!/bin/bash
# 2.0.2 translations on this PC's Windows side (WSL; no builder needed, nothing streams): builds AirFrameXR.exe + uitest.exe with every language
# (tools/wsl/check_gui.sh), renders every window and page in English and in each language (uitest --dump, 1920x1080 at 100 %), measures every text
# (uitest --measure), checks that each satellite loads (uitest --lang-selftest), copies it all to harness/results/i18n/<time>/ and runs
# harness/i18n_audit.py on it.
#   tools/wsl/i18n_lab.sh [culture ...]     (default: zh-Hans fr es it ru pt)
set -u
R=$(cd "$(dirname "$0")/../.." && pwd)
CULS=("$@"); [ ${#CULS[@]} -eq 0 ] && CULS=(zh-Hans fr es it ru pt)
export AIRFRAMEXR_GUI_OUT=${AIRFRAMEXR_GUI_OUT:-airframexr_i18n_lab}
LOG=$(mktemp); bash "$R/tools/wsl/check_gui.sh" > "$LOG" 2>&1 || { grep -v 'warning CS' "$LOG" | tail -30; echo "i18n_lab: build FAILED"; exit 1; }
WUSER=$(ls /mnt/c/Users | grep -vi 'public\|default\|all users' | grep -i "${WINUSER:-.}" | head -1)
T="/mnt/c/Users/$WUSER/AppData/Local/Temp/$AIRFRAMEXR_GUI_OUT"
cp -r "$R/harness/fixtures/ui_matrix/config" "$R/harness/fixtures/ui_matrix/logs" "$T/"
cp "$R/tools/gui/app.exe.config" "$T/uitest.exe.config"
STAMP=$(date +%Y%m%d_%H%M%S); RUN="i18n_$STAMP"
cd "$T" || exit 1
./uitest.exe --out "$RUN\\renders_en" --matrix 1920x1080@100 --dump > /dev/null
for c in "${CULS[@]}"; do
  ./uitest.exe --lang "$c" --out "$RUN\\renders_$c" --matrix 1920x1080@100 --dump > /dev/null
  ./uitest.exe --measure "$c" --out "$RUN" > /dev/null
done
./uitest.exe --lang-selftest --out "$RUN" > /dev/null; echo "lang selftest: $(grep -c 'CHECK PASS' "$RUN/lang_selftest.txt") pass, $(grep -c 'CHECK FAIL' "$RUN/lang_selftest.txt") fail"
DEST="$R/harness/results/i18n/$STAMP"; mkdir -p "$DEST"; cp -r "$T/$RUN/." "$DEST/"
echo "i18n_lab: results in ${DEST#$R/}"
python3 "$R/harness/i18n_audit.py" "$DEST" "${CULS[@]}"
