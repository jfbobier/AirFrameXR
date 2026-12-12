#!/usr/bin/env python3
"""The GUI at 1080p, 1440p and 4K, at the Windows scales people use (docs/permanent_record/PLAN_0.5.md). Builds tools/gui/UiTest.cs (uitest.exe) on the builder, runs it
in the interactive session and audits every window, dialog and wizard page at each resolution x scale:
  - the window fits the work area (screen minus the taskbar); a resizable window must at least have a minimum size that fits
  - no control is clipped by its parent, no siblings overlap, no button / label / list header is cut off, lists do not need sideways scrolling
Each case is saved as a PNG next to the results (harness/results/ui_matrix/<time>/).
Languages (2.0.2, docs/TRANSLATING.md): the full matrix runs in English; each translation then runs once, at 1920x1080 100 %. A translated text
is no wider than its English, or only where its control has room (the length rule, tools/gui/i18n/i18n.py widths), so the English matrix
covers every scale and one case per language is enough: a layout finding that the same page in English does not have, or controls that overlap there and not in
English (harness/i18n_audit.py's overlap check on the --dump of both), fails that language.

    python3 harness/ui_matrix.py                        # the full matrix (9 screen/scale cases x ~19 windows and pages)
    python3 harness/ui_matrix.py --matrix 1920x1080@150 # one case
    python3 harness/ui_matrix.py --only streamer        # one window
    python3 harness/ui_matrix.py --langs fr,ru          # the translations to check after English (default: all six; none = English only)

The scale is emulated (see the header of tools/gui/UiTest.cs): the real laptop's own scale is not changed. Exit 0 = no FAIL (warnings are listed).
"""
import json, re, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib, uicheck, i18n_audit
sys.path.insert(0, str(Path(__file__).parent.parent / "tools/gui/i18n"))
import i18n

ROOT = lib.ROOT
args = sys.argv[1:]
def opt(k):
    return args[args.index(k) + 1] if k in args else None

rid = uicheck.build("uimatrix_" + time.strftime("%Y%m%d_%H%M%S"))   # a folder per run: the builder wrapper refuses delete commands

extra = (f" --matrix {opt('--matrix')}" if opt("--matrix") else "") + (f" --only {opt('--only')}" if opt("--only") else "") \
    + (" --profiles _tmp\\uitest\\profiles" if "--profiles" in args else "")   # the windows with the shipped profiles, as installed (harness/readme_screens.py)
body = f"_tmp\\uitest\\run\\uitest.exe --out runs\\{rid}\\out{extra} --dump > runs\\{rid}\\uitest.txt 2>&1\r\n"   # --dump: each render's controls (the languages' overlap check)
langs = [] if opt("--langs") == "none" else (opt("--langs").split(",") if opt("--langs") else i18n.CULTURES)
ONE = "1920x1080@100"   # the one case a translation runs at (the length rule: no text wider than its English)
only_arg = f" --only {opt('--only')}" if opt("--only") else ""
for c in langs:
    body += f"_tmp\\uitest\\run\\uitest.exe --lang {c} --matrix {ONE} --out runs\\{rid}\\out_{c}{only_arg} --dump > runs\\{rid}\\uitest_{c}.txt 2>&1\r\n"
proc = lib.start_limited(rid, "va_uimatrix", "uimatrix.bat", body, "rc.txt")
try:
    proc.wait(900 + 120 * len(langs))
except subprocess.TimeoutExpired:
    print("BLOCKED: uitest.exe did not finish in 15 minutes"); sys.exit(2)

dest = ROOT / "harness/results/ui_matrix" / time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
dest.mkdir(parents=True, exist_ok=True)
lib.b_get(f"runs/{rid}/out", dest)
dest = dest / "out"   # scp -r puts the folder inside
try:   # the UI log of the run (logs\\ui\\<time>-uitest.log of uitest's folder): one line per case and per finding, the same lines as the table below, kept with the PNGs
    lib.b_get("_tmp/uitest/run/logs/ui", dest / "ui_log")
except Exception as e:
    print("note: no UI log fetched:", e)
for c in langs:
    try:
        lib.b_get(f"runs/{rid}/out_{c}", dest.parent)
    except Exception as e:
        print(f"note: no renders fetched for {c}:", e)
res_file = dest / "results.json"
if not res_file.exists():
    print("BLOCKED: no results.json (see harness/results/ui_matrix)"); sys.exit(2)
res = json.loads(res_file.read_text())
fails = [(r, i) for r in res for i in r["issues"] if i.startswith("FAIL")]
warns = [(r, i) for r in res for i in r["issues"] if i.startswith("WARN")]
cases = sorted({(r["screen"], r["scale"]) for r in res}, key=lambda c: (int(c[0].split("x")[0]), c[1]))
forms = []
for r in res:
    if r["form"] not in forms:
        forms.append(r["form"])
print(f"{'':22}" + "".join(f"{s.split('x')[1]}p@{p}".rjust(9) for s, p in cases))
for f in forms:
    row = f"{f:22}"
    for s, p in cases:
        r = next((x for x in res if x["form"] == f and x["screen"] == s and x["scale"] == p), None)
        mark = "-" if r is None else ("FAIL" if any(i.startswith("FAIL") for i in r["issues"]) else ("warn" if r["issues"] else "ok"))
        row += mark.rjust(9)
    print(row)
print()
groups = {}
for r, i in fails + warns:
    key = (i[:4], r["form"], re.sub(r"\d+", "#", i[5:])[:150])
    g = groups.setdefault(key, {"example": i[5:], "cases": set()})
    g["cases"].add(f"{r['screen'].split('x')[1]}p@{r['scale']}")
def case_order(c): return (int(c.split("p@")[0]), int(c.split("@")[1]))
for (lvl, form, _), g in sorted(groups.items(), key=lambda kv: (kv[0][0] != "FAIL", kv[0][1])):
    print(f"{lvl} {form}: {g['example'][:170]}   [{', '.join(sorted(g['cases'], key=case_order))}]")
ui_logs = sorted((dest / "ui_log").rglob("*-uitest.log")) if (dest / "ui_log").exists() else []
if ui_logs:
    ul = ui_logs[-1].read_text(errors="replace")
    n_case = len(re.findall(r"\] (INFO |WARN |ERROR) case ", ul))
    print(f"UI log {ui_logs[-1].name}: {n_case} case lines, {len(re.findall(r'\] ERROR', ul))} ERROR lines (the same findings as above; an unhandled exception would be here too)")
print(f"\nui_matrix: {len(res)} renders, {len(fails)} FAIL, {len(warns)} warnings; PNGs in {dest}")
# the translations: a finding the same page in English does not have (texts and numbers aside: they differ by nature)
def norm(i): return re.sub(r"\d+", "#", re.sub(r"\{[^}]*\}", "{}", re.sub(r"'[^']*'", "''", i)))
lang_bad = 0
for c in langs:
    f = dest.parent / f"out_{c}" / "results.json"
    if not f.exists():
        print(f"{c:8} BLOCKED: no results.json"); lang_bad += 1; continue
    new = []
    for r in json.loads(f.read_text(), strict=False):
        e = next((x for x in res if x["form"] == r["form"] and x["screen"] == r["screen"] and x["scale"] == r["scale"]), None)
        known = {norm(i) for i in (e["issues"] if e else [])}
        new += [(r["form"], i) for i in r["issues"] if norm(i) not in known]
    ov = []
    i18n_audit.overlaps(dest, f.parent, ov)   # controls that overlap here and not in English (across a table's cells, which the audit above does not see)
    new += [(o.split(":")[0][8:], o.split(":", 1)[1].strip()) for o in ov]
    print(f"{c:8} {'ok' if not new else 'FAIL'}: {len(new)} finding(s) the English pages do not have ({ONE}; PNGs in {f.parent})")
    for form, i in new:
        print(f"         {form}: {i[:200]}")
    lang_bad += bool(new)
sys.exit(1 if fails or warns or lang_bad else 0)   # a warning (a sideways scroll bar) fails the run too: the matrix is meant to stay at 0 / 0
