#!/usr/bin/env python3
"""build.ps1 against the build manifest (harness/build_manifest.json), locally, no builder.

    python3 harness/build_manifest_check.py          # CHECK PASS / FAIL lines, exit 0 / 1

build.ps1 builds inside a Windows checkout without Python, so it keeps its own list of what the build stages read from _tmp (its `Put` lines), while
harness/run.py and harness/live.py read the manifest. This check expands both lists on this checkout and fails when they differ: a file the manifest
stages that build.ps1 does not (1.5.3: OpenComposite, licenses.txt, fovgrid.bat and the scene's music were missing, so `build.ps1 package` could not
pass), a file build.ps1 stages that the manifest does not know, a generated file build.ps1 does not write, and the GUI resources of harness/run.py
against build.ps1's. It also checks the Cargo workspace (alvr/Cargo.toml): every member exists, tools/host and tools/mock_client point at it, and the
manifest's `workspace` target uploads every member (a crate added to the workspace and not to the manifest would build here and not on the builder).
"""
import re, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import buildmanifest

ROOT = buildmanifest.ROOT
REPO = r'"\$repo\\([^"]*)"'          # "$repo\<path>" in build.ps1


def rel(p):
    return p.replace("\\", "/")


def expand(pattern, files_only_dir=False):
    """Repository files of a build.ps1 Get-ChildItem argument: a pattern, a file, or (with -File) a folder's files."""
    p = ROOT / rel(pattern)
    if files_only_dir:
        return sorted(x for x in p.iterdir() if x.is_file())
    if any(c in pattern for c in "*?["):
        return sorted(x for x in ROOT.glob(rel(pattern)) if x.is_file())
    return [p]


def ps1_pairs(text):
    """build.ps1's staging as {(source, destination)}, both relative to the checkout, and the Put lines this reader does not understand."""
    pairs = set()

    def take(rx, fn, text, flags=0):
        for m in re.finditer(rx, text, flags):
            fn(m)
        return re.sub(rx, "", text, flags=flags)
    # foreach ($f in 'a', 'b') { Put "$repo\src\$f" "$repo\dst\$f" }
    text = take(r"foreach \(\$f in ([^)]*)\)\s*\{\s*Put \"\$repo\\([^\"]*)\\\$f\" \"\$repo\\([^\"]*)\\\$f\"\s*\}",
                lambda m: pairs.update((f"{rel(m.group(2))}/{n}", f"{rel(m.group(3))}/{n}") for n in re.findall(r"'([^']+)'", m.group(1))), text)
    # Get-ChildItem "$repo\a\*.x", "$repo\b" [-File] | ForEach-Object { Put $_.FullName "$repo\dst\$($_.Name)" }
    def gci(m):
        for pat in re.findall(REPO, m.group(1)):
            for f in expand(pat, files_only_dir="-File" in m.group(1)):
                pairs.add((f.relative_to(ROOT).as_posix(), f"{rel(m.group(2))}/{f.name}"))
    text = take(r"Get-ChildItem ([^|\n]*)\|\s*ForEach-Object \{ Put \$_\.FullName \"\$repo\\([^\"]*)\\\$\(\$_\.Name\)\" \}", gci, text)
    # Put "$repo\src" "$repo\dst"
    text = take(r"^Put " + REPO + " " + REPO + r"[ \t]*(#.*)?$", lambda m: pairs.add((rel(m.group(1)), rel(m.group(2)))), text, re.M)
    unread = [l.strip() for l in text.splitlines() if re.search(r"\bPut\b", l) and not l.lstrip().startswith(("function Put", "#"))]
    return pairs, unread


def main():
    text = (ROOT / "build.ps1").read_text()
    man = buildmanifest.load()
    ok = True

    def chk(name, good, detail=""):
        nonlocal ok
        ok &= bool(good)
        print("CHECK", "PASS" if good else "FAIL", name + (f": {detail}" if detail else ""))

    m_all, m_known = re.search(r"^\$all = @\(([^)]*)\)", text, re.M), re.search(r"^\$known = \$all \+ @\(([^)]*)\)", text, re.M)
    targets = re.findall(r"'([^']+)'", (m_all.group(1) if m_all else "") + "," + (m_known.group(1) if m_known else ""))
    chk("build.ps1 targets are in the manifest", targets and all(t in man["targets"] for t in targets), ", ".join(t for t in targets if t not in man["targets"]) or " ".join(targets))
    targets = ["setup", "workspace"] + [t for t in targets if t in man["targets"]]

    actual, unread = ps1_pairs(text)
    chk("every Put line of build.ps1 is read", not unread, "; ".join(unread[:3]))
    expected, scene = set(), False
    for t in targets:
        for src, dst, flags in buildmanifest.files(t):
            s = src.relative_to(ROOT).as_posix()
            if s == dst:
                continue                         # a checkout build reads it where it is (nvenc\, ovrshim\, third_party\, tools\common, ...)
            elif s == "build/bench/littlest_tokyo.vab":
                scene = True                     # build.ps1 has its own block for the scene (the converted file, else the published one, verified)
            else:
                expected.add((s, dst))
    if scene:
        chk("build.ps1 takes the scene from build\\bench", 'Copy-Item "$repo\\build\\bench\\littlest_tokyo.vab" $vab' in text)
    res_ps1 = {p for p in actual if p[1].startswith("_tmp/gui/res/")}     # the GUI's resources: not in the manifest, compared with run.py's list below
    missing, extra = sorted(expected - actual), sorted(actual - expected - res_ps1)
    chk(f"build.ps1 stages what the manifest lists ({len(expected)} files of {' '.join(targets)})", not missing, "missing " + ", ".join(f"{s} -> {d}" for s, d in missing) if missing else "")
    chk("build.ps1 stages nothing the manifest does not list", not extra, "only in build.ps1: " + ", ".join(f"{s} -> {d}" for s, d in extra) if extra else "")
    gen = man["generated"]["all"] + [g for t in targets for g in man["generated"].get(t, [])]
    lost = [g for g in gen if not re.search(r"Set-Content -Path \"\$repo\\" + re.escape(g.replace("/", "\\")) + '"', text)]
    chk(f"build.ps1 writes the generated files ({len(gen)})", not lost, "not written: " + ", ".join(lost) if lost else "")

    m = re.search(r'for f in \(([^)]*)\):\s*\n\s*lib\.b_put\(lib\.ROOT / "tools/gui/res" / f', (ROOT / "harness" / "run.py").read_text())
    if m:
        res_run = set(re.findall(r'"([^"]+)"', m.group(1)))
        chk("GUI resources: harness/run.py and build.ps1 list the same files", res_run == {d.rsplit("/", 1)[1] for _, d in res_ps1},
            f"run.py {sorted(res_run)}, build.ps1 {sorted(d.rsplit('/', 1)[1] for _, d in res_ps1)}")
    else:
        print("SKIP  GUI resources: the list in harness/run.py (build gui) is not in the form this check reads; compare it with build.ps1 by hand")

    # the Cargo workspace: alvr/ (the ALVR crates this repository carries) with tools/host and tools/mock_client as members, built in place
    ws = ROOT / "alvr"
    m = re.search(r"^members\s*=\s*\[(.*?)\]", (ws / "Cargo.toml").read_text(), re.M | re.S)
    members = re.findall(r'"([^"]+)"', m.group(1)) if m else []
    absent = [x for x in members if not (ws / x / "Cargo.toml").is_file()]
    chk(f"alvr/Cargo.toml: every workspace member exists ({len(members)})", members and not absent, ", ".join(absent))
    outside = [x for x in members if x.startswith("../")]
    chk("alvr/Cargo.toml: tools/host and tools/mock_client are members", sorted(outside) == ["../tools/host", "../tools/mock_client"], ", ".join(outside))
    stray = [x for x in ("tools/host", "tools/mock_client") if not re.search(r'^workspace\s*=\s*"\.\./\.\./alvr"\s*$', (ROOT / x / "Cargo.toml").read_text(), re.M)]
    chk('tools/host and tools/mock_client name the workspace (workspace = "../../alvr")', not stray, ", ".join(stray))
    up = buildmanifest.files("workspace")
    trees = {s.relative_to(ROOT).as_posix() for s, _d, fl in up if "tree" in fl}
    single = {s.relative_to(ROOT).as_posix() for s, _d, fl in up if "tree" not in fl}
    moved = [f"{s.relative_to(ROOT).as_posix()} -> {d}" for s, d, _fl in up if s.relative_to(ROOT).as_posix() != d]
    chk("the manifest's workspace target keeps the repository's paths (built in place)", not moved, ", ".join(moved[:3]))
    lost = [f"alvr/{x}" for x in members if not x.startswith("../") and f"alvr/{x}" not in trees]
    lost += [f for x in outside for f in sorted(p.relative_to(ROOT).as_posix() for p in (ws / x).resolve().rglob("*") if p.is_file()) if f not in single]
    lost += [f for f in ("alvr/Cargo.toml", "alvr/Cargo.lock") if f not in single]
    chk(f"the manifest's workspace target uploads the whole workspace ({len(trees)} trees, {len(single)} files)", not lost, ", ".join(lost[:5]))

    # the helpers: a stage script runs from the builder's _tmp, where tools/builder.sh `ps` copies it with a fixed list of helpers; a script it calls from
    # $PSScriptRoot that is not in the list exists only in a checkout (2.0.2's i18n_resources.ps1: the GUI built on the laptop, failed over ssh)
    m = re.search(r"for helper in ([^;]+);", (ROOT / "tools/builder.sh").read_text())
    shipped = set(m.group(1).split()) if m else set()
    called = set()
    for ps in sorted((ROOT / "tools/remote").glob("*.ps1")):
        called |= set(re.findall(r"\$PSScriptRoot\\([A-Za-z0-9_]+\.ps1)", ps.read_text(errors="replace")))
    missing = sorted(called - shipped)
    chk(f"tools/builder.sh copies every helper the stage scripts call from their folder ({len(called)}: {', '.join(sorted(called))})", m is not None and not missing, ", ".join(missing))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
